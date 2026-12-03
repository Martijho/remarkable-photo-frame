//! Picks, downloads and prepares random images, one step ahead of the screen.
//!
//! Each rclone call re-authenticates and a phone photo takes a while to decode
//! and scale, so while one image is on screen the next is already being
//! fetched on a background thread, and "next" just swaps it in. Nothing here
//! blocks the caller: results are collected with [`Loader::poll`]. The folder
//! listing is cached too.
//!
//! The tablet stands upright, so portrait photos are preferred: a downloaded
//! photo that turns out to be landscape (seen from its header, before the
//! costly decode) is remembered and passed over for another, up to a few
//! times. A landscape photo is shown — center-cropped — only when no portrait
//! one turns up.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use image::{GrayImage, Luma, RgbImage};

use crate::display;
use crate::eink;
use crate::rclone::{self, Source};
use crate::shapes::Shapes;

/// Re-list the folder after this long, to pick up new photos.
const LIST_TTL: Duration = Duration::from_secs(10 * 60);
/// Failed files to try before giving up (some may fail to download or decode).
const ATTEMPTS: usize = 3;
/// How long a fetch waits for the network to come up (after waking).
const NET_WAIT: Duration = Duration::from_secs(60);
/// Landscape photos to download and pass over, looking for a portrait one,
/// before settling for (the first of) them.
const PORTRAIT_TRIES: usize = 4;

pub struct Fetched {
    frame: RgbImage,
    name: String,
    /// The listing used, to cache.
    list: Vec<String>,
}

struct Listing {
    source: Source,
    at: Instant,
    names: Vec<String>,
}

/// Images shown so far (newest last), for going back and forward.
/// Frames are stored as grayscale — they are gray after e-ink processing — at
/// ~2.6 MB each.
pub struct History {
    items: std::collections::VecDeque<(String, GrayImage)>,
    cursor: usize,
    source: Option<Source>,
}

/// How many images "previous" can go back.
pub const HISTORY_LEN: usize = 20;

fn to_gray(f: &RgbImage) -> GrayImage {
    let px = f.as_raw().chunks_exact(3).map(|p| p[0]).collect();
    GrayImage::from_raw(f.width(), f.height(), px)
        .unwrap_or_else(|| GrayImage::from_pixel(1, 1, Luma([255])))
}

fn to_rgb(g: &GrayImage) -> RgbImage {
    let px = g.as_raw().iter().flat_map(|&v| [v, v, v]).collect();
    RgbImage::from_raw(g.width(), g.height(), px)
        .unwrap_or_else(|| RgbImage::from_pixel(1, 1, image::Rgb([255; 3])))
}

impl History {
    pub fn new() -> Self {
        Self {
            items: Default::default(),
            cursor: 0,
            source: None,
        }
    }

    /// Forget everything when the source changes.
    pub fn set_source(&mut self, src: &Source) {
        if self.source.as_ref() != Some(src) {
            self.items.clear();
            self.cursor = 0;
            self.source = Some(src.clone());
        }
    }

    /// Step forward to an image seen before (after going back), if any.
    pub fn forward(&mut self) -> Option<RgbImage> {
        (self.cursor + 1 < self.items.len()).then(|| {
            self.cursor += 1;
            to_rgb(&self.items[self.cursor].1)
        })
    }

    pub fn back(&mut self) -> Option<RgbImage> {
        (self.cursor > 0 && !self.items.is_empty()).then(|| {
            self.cursor -= 1;
            to_rgb(&self.items[self.cursor].1)
        })
    }

    /// Add a newly shown image at the end and make it current.
    pub fn push(&mut self, name: String, frame: &RgbImage) {
        self.items.push_back((name, to_gray(frame)));
        while self.items.len() > HISTORY_LEN {
            self.items.pop_front();
        }
        self.cursor = self.items.len() - 1;
    }

    pub fn current_name(&self) -> Option<&str> {
        self.items.get(self.cursor).map(|(n, _)| n.as_str())
    }
}

type Done = (Source, Result<Fetched, String>);

pub struct Loader {
    dir: PathBuf,
    listing: Option<Listing>,
    /// The prepared next image, waiting to be shown.
    ready: Option<(Source, Fetched)>,
    /// Sources with a fetch running in the background.
    inflight: Vec<Source>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    current: Option<String>,
    eink: eink::Options,
    history: History,
    shapes: Shapes,
}

fn random_u64() -> u64 {
    let mut buf = [0u8; 8];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .map(|()| u64::from_ne_bytes(buf))
        .unwrap_or_else(|_| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64)
        })
}

/// The next file to try: a random one not tried yet — when `prefer_portrait`,
/// one not known to be landscape if any are left. The `bool` says whether it
/// came from those (so it may well be portrait).
pub fn pick_next(
    names: &[String],
    tried: &HashSet<String>,
    known_landscape: impl Fn(&str) -> bool,
    prefer_portrait: bool,
    rand: u64,
) -> Option<(String, bool)> {
    let fresh: Vec<&String> = names.iter().filter(|n| !tried.contains(*n)).collect();
    let choose = |pool: &[&String]| pool[(rand % pool.len() as u64) as usize].clone();
    if prefer_portrait {
        let good: Vec<&String> = fresh
            .iter()
            .copied()
            .filter(|n| !known_landscape(n))
            .collect();
        if !good.is_empty() {
            return Some((choose(&good), true));
        }
    }
    (!fresh.is_empty()).then(|| (choose(&fresh), false))
}

/// Unique scratch directory per fetch, so a background download never
/// collides with a foreground one.
fn scratch_dir(base: &Path) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    base.join(format!(
        "{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ))
}

/// Decode, fit to the screen and convert for e-ink.
fn prepare(name: &str, path: &Path, eink: eink::Options) -> Result<RgbImage, String> {
    display::load_frame(path)
        .map(|f| eink::process(&f, eink))
        .map_err(|e| format!("Could not open image:\n{name}\n{e}"))
}

fn fetch(
    src: &Source,
    list: Option<Vec<String>>,
    avoid: Option<&str>,
    base: &Path,
    eink: eink::Options,
    shapes: &Shapes,
) -> Result<Fetched, String> {
    // Right after waking, Wi-Fi is still reconnecting.
    crate::net::wait_online(NET_WAIT);
    let list = match list {
        Some(l) => l,
        None => rclone::list_images(src).map_err(|e| format!("Could not list images:\n{e}"))?,
    };
    if list.is_empty() {
        return Err(format!("No images in\n{}", src.label()));
    }
    let mut tried = HashSet::new();
    if let Some(a) = avoid.filter(|_| list.len() > 1) {
        tried.insert(a.to_string()); // don't show the same one again
    }
    let mut last_err = format!("No usable images in\n{}", src.label());
    let (mut errors, mut skipped) = (0, 0);
    // The first landscape photo passed over, in case no portrait one turns up.
    let mut fallback: Option<(String, PathBuf, PathBuf)> = None;
    let done = |name: String, frame: RgbImage, fallback: Option<(String, PathBuf, PathBuf)>| {
        if let Some((_, _, dir)) = fallback {
            let _ = std::fs::remove_dir_all(dir);
        }
        Ok(Fetched {
            frame,
            name,
            list: list.clone(),
        })
    };
    while errors < ATTEMPTS {
        let prefer_portrait = skipped < PORTRAIT_TRIES;
        let known = |n: &str| shapes.is_landscape(src, n);
        let Some((name, maybe_portrait)) =
            pick_next(&list, &tried, known, prefer_portrait, random_u64())
        else {
            break;
        };
        if !maybe_portrait && fallback.is_some() {
            break; // only landscape photos left: use the one we have
        }
        tried.insert(name.clone());
        let dir = scratch_dir(base);
        let path = match rclone::download_image(src, &name, &dir) {
            Ok(p) => p,
            Err(e) => {
                last_err = format!("Download failed:\n{name}\n{e}");
                crate::log!("WARNING {}", last_err.replace('\n', " "));
                let _ = std::fs::remove_dir_all(&dir);
                errors += 1;
                continue;
            }
        };
        // A header that can't be read is reported by the decode below.
        let landscape =
            display::upright_size(&path).is_ok_and(|(w, h)| display::is_landscape(w, h));
        if landscape {
            shapes.mark_landscape(src, &name);
            if maybe_portrait {
                skipped += 1;
                crate::log!("Passing over landscape photo {name}");
                if fallback.is_none() {
                    fallback = Some((name, path, dir));
                } else {
                    let _ = std::fs::remove_dir_all(&dir);
                }
                continue;
            }
        }
        let result = prepare(&name, &path, eink);
        let _ = std::fs::remove_dir_all(&dir);
        match result {
            Ok(frame) => return done(name, frame, fallback),
            Err(e) => {
                crate::log!("WARNING {}", e.replace('\n', " "));
                last_err = e;
                errors += 1;
            }
        }
    }
    if let Some((name, path, dir)) = fallback {
        crate::log!("No portrait photo found; using landscape {name}");
        let result = prepare(&name, &path, eink);
        let _ = std::fs::remove_dir_all(&dir);
        match result {
            Ok(frame) => return done(name, frame, None),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

impl Loader {
    pub fn new(base: PathBuf, eink: eink::Options) -> Self {
        let (tx, rx) = channel();
        Self {
            eink,
            history: History::new(),
            shapes: Shapes::load(Shapes::default_path()),
            dir: base,
            listing: None,
            ready: None,
            inflight: Vec::new(),
            tx,
            rx,
            current: None,
        }
    }

    fn cached_list(&self, src: &Source) -> Option<Vec<String>> {
        self.listing
            .as_ref()
            .filter(|l| &l.source == src && l.at.elapsed() < LIST_TTL)
            .map(|l| l.names.clone())
    }

    /// The next frame for `src`, if one is at hand: forward through history
    /// if the user went back, else the prepared one. `None` means it isn't
    /// ready yet: keep calling [`Self::prefetch`] and [`Self::poll`].
    pub fn next(&mut self, src: &Source) -> Option<RgbImage> {
        self.history.set_source(src);
        if let Some(frame) = self.history.forward() {
            crate::log!("Forward to: {}", self.history.current_name().unwrap_or("?"));
            return Some(frame);
        }
        let (s, fetched) = self.ready.take()?;
        if &s != src {
            return None; // prepared for a source no longer in use
        }
        crate::log!("Showing: {} (of {})", fetched.name, fetched.list.len());
        self.history.push(fetched.name.clone(), &fetched.frame);
        self.current = Some(fetched.name);
        Some(fetched.frame)
    }

    /// Whether an image for `src` is being fetched right now.
    pub fn is_fetching(&self, src: &Source) -> bool {
        self.inflight.contains(src)
    }

    /// Collect finished background fetches. Returns the error if a fetch
    /// for `src` failed.
    pub fn poll(&mut self, src: &Source) -> Option<String> {
        let mut error = None;
        while let Ok((s, result)) = self.rx.try_recv() {
            if let Some(i) = self.inflight.iter().position(|x| x == &s) {
                self.inflight.remove(i);
            }
            if &s != src {
                continue;
            }
            match result {
                Ok(fetched) => {
                    crate::log!("Prepared: {}", fetched.name);
                    if self.cached_list(src).is_none() {
                        self.listing = Some(Listing {
                            source: s.clone(),
                            at: Instant::now(),
                            names: fetched.list.clone(),
                        });
                    }
                    self.ready = Some((s, fetched));
                }
                Err(e) => error = Some(e),
            }
        }
        error
    }

    /// The image before the current one, if any is remembered.
    pub fn previous(&mut self) -> Option<RgbImage> {
        let frame = self.history.back()?;
        crate::log!("Back to: {}", self.history.current_name().unwrap_or("?"));
        Some(frame)
    }

    /// Start preparing the image after the current one in the background,
    /// unless one is already prepared or on its way.
    pub fn prefetch(&mut self, src: &Source) {
        let have_ready = matches!(&self.ready, Some((s, _)) if s == src);
        if have_ready || self.is_fetching(src) {
            return;
        }
        let src2 = src.clone();
        let list = self.cached_list(src);
        let avoid = self.current.clone();
        let dir = self.dir.clone();
        let eink = self.eink;
        let tx = self.tx.clone();
        let shapes = self.shapes.clone();
        std::thread::spawn(move || {
            let result = fetch(&src2, list, avoid.as_deref(), &dir, eink, &shapes);
            let _ = tx.send((src2, result));
        });
        // A fetch for a previous source is simply left to finish and ignored.
        self.inflight.push(src.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("{i}.jpg")).collect()
    }

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn pick_skips_tried_and_prefers_unknown_over_landscape() {
        let l = names(4);
        let landscape = |n: &str| n == "0.jpg" || n == "1.jpg";
        for r in 0..40 {
            let (n, good) = pick_next(&l, &set(&["2.jpg"]), landscape, true, r).unwrap();
            assert_eq!((n.as_str(), good), ("3.jpg", true));
        }
        // Once the portrait-or-unknown ones are tried, landscape ones remain.
        let (n, good) = pick_next(&l, &set(&["2.jpg", "3.jpg"]), landscape, true, 5).unwrap();
        assert!(landscape(&n) && !good);
        // Not preferring portrait: anything not tried.
        let hits: HashSet<_> = (0..40)
            .map(|r| {
                pick_next(&l, &set(&["2.jpg"]), landscape, false, r)
                    .unwrap()
                    .0
            })
            .collect();
        assert_eq!(hits, set(&["0.jpg", "1.jpg", "3.jpg"]));
        assert!(pick_next(
            &l,
            &set(&["0.jpg", "1.jpg", "2.jpg", "3.jpg"]),
            landscape,
            true,
            1
        )
        .is_none());
    }

    fn frame(v: u8) -> RgbImage {
        RgbImage::from_pixel(2, 2, image::Rgb([v, v, v]))
    }

    fn src(folder: &str) -> Source {
        Source {
            remote: "r".into(),
            folder: folder.into(),
        }
    }

    #[test]
    fn history_back_and_forward() {
        let mut h = History::new();
        h.set_source(&src("a"));
        assert!(h.back().is_none());
        for v in [1, 2, 3] {
            h.push(format!("{v}.jpg"), &frame(v));
        }
        assert!(h.forward().is_none()); // at the newest
        assert_eq!(h.back().unwrap().get_pixel(0, 0)[0], 2);
        assert_eq!(h.back().unwrap().get_pixel(0, 0)[0], 1);
        assert!(h.back().is_none()); // oldest
        assert_eq!(h.forward().unwrap().get_pixel(0, 0)[0], 2);
        assert_eq!(h.current_name(), Some("2.jpg"));
        // A new image after going back is appended at the end.
        assert_eq!(h.forward().unwrap().get_pixel(0, 0)[0], 3);
        h.push("4.jpg".into(), &frame(4));
        assert_eq!(h.back().unwrap().get_pixel(0, 0)[0], 3);
    }

    #[test]
    fn history_is_bounded_and_per_source() {
        let mut h = History::new();
        h.set_source(&src("a"));
        for v in 0..(HISTORY_LEN as u8 + 5) {
            h.push(format!("{v}"), &frame(v));
        }
        let mut steps = 0;
        while h.back().is_some() {
            steps += 1;
        }
        assert_eq!(steps, HISTORY_LEN - 1);
        h.set_source(&src("b"));
        assert!(h.back().is_none());
        assert!(h.forward().is_none());
    }
}
