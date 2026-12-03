//! The screen: the reMarkable 2 via AppLoad's qtfb server, or — with the
//! `desktop` feature — a window on a PC for trying the app without a tablet.
//!
//! Either way the screen is 1404×1872 and taps arrive in screen pixels.

use std::path::Path;
use std::time::Duration;

use image::imageops::{self, FilterType};
use image::{Rgb, RgbImage, RgbaImage};

pub const WIDTH: u32 = 1404;
pub const HEIGHT: u32 = 1872;
#[cfg_attr(feature = "desktop", allow(dead_code))]
pub const FB_SIZE: usize = (WIDTH * HEIGHT * 2) as usize;

/// How the e-ink panel should refresh (ignored on the desktop).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    /// Best quality, for photos.
    Photo,
    /// Fast, for UI.
    Ui,
}

pub enum Input {
    Taps(Vec<(i32, i32)>),
    /// The window was closed (AppLoad or desktop).
    Closed,
}

/// A rectangle of the screen, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Region {
    pub const FULL: Region = Region {
        x: 0,
        y: 0,
        w: WIDTH,
        h: HEIGHT,
    };
}

/// A place to draw full-screen frames and read taps from.
pub trait Screen {
    /// Show `img`; only `region` changed since the last call, so only that
    /// part needs to be refreshed.
    fn present(&mut self, img: &RgbImage, refresh: Refresh, region: Region);
    /// Wait up to `timeout` for input.
    fn wait_input(&mut self, timeout: Duration) -> Input;
}

/// Pack an RGB pixel as little-endian RGB565.
#[cfg_attr(feature = "desktop", allow(dead_code))]
pub fn rgb565(r: u8, g: u8, b: u8) -> [u8; 2] {
    let px = (u16::from(r >> 3) << 11) | (u16::from(g >> 2) << 5) | u16::from(b >> 3);
    px.to_le_bytes()
}

/// Write `region` of a full-screen RGB image into an RGB565 buffer of the
/// same size.
#[cfg_attr(feature = "desktop", allow(dead_code))]
pub fn to_rgb565(img: &RgbImage, out: &mut [u8], region: Region) {
    let w = img.width() as usize;
    let (x0, x1) = (region.x as usize, (region.x + region.w) as usize);
    for y in region.y as usize..(region.y + region.h) as usize {
        let row = y * w;
        let src = &img.as_raw()[(row + x0) * 3..(row + x1) * 3];
        let dst = &mut out[(row + x0) * 2..(row + x1) * 2];
        for (px, d) in src.chunks_exact(3).zip(dst.chunks_exact_mut(2)) {
            d.copy_from_slice(&rgb565(px[0], px[1], px[2]));
        }
    }
}

/// The bounding box of the pixels that differ between two frames.
pub fn changed_region(a: &RgbImage, b: &RgbImage) -> Option<Region> {
    if a.dimensions() != b.dimensions() {
        return Some(Region::FULL);
    }
    let stride = a.width() as usize * 3;
    let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0, usize::MAX, 0);
    let rows = a
        .as_raw()
        .chunks_exact(stride)
        .zip(b.as_raw().chunks_exact(stride));
    for (y, (ra, rb)) in rows.enumerate() {
        if ra == rb {
            continue;
        }
        let first = ra.iter().zip(rb).position(|(p, q)| p != q).unwrap_or(0);
        let last = stride
            - 1
            - ra.iter()
                .rev()
                .zip(rb.iter().rev())
                .position(|(p, q)| p != q)
                .unwrap_or(0);
        x0 = x0.min(first / 3);
        x1 = x1.max(last / 3);
        y0 = y0.min(y);
        y1 = y;
    }
    (y0 != usize::MAX).then(|| Region {
        x: x0 as u32,
        y: y0 as u32,
        w: (x1 - x0 + 1) as u32,
        h: (y1 - y0 + 1) as u32,
    })
}

/// Whether an image of this (upright) size is landscape, i.e. the other way
/// round from the portrait screen, so only a middle slice of it would show.
pub fn is_landscape(w: u32, h: u32) -> bool {
    (w > h) != (WIDTH > HEIGHT) && w != h
}

/// Scale and center-crop to the screen's aspect ratio so it fills the whole
/// screen (no black bars). The tablet stands upright, so images are never
/// rotated: a landscape photo shows its middle part.
pub fn fit_image(src: &RgbImage) -> RgbImage {
    let (w, h) = (u64::from(src.width()), u64::from(src.height()));
    let (sw, sh) = (u64::from(WIDTH), u64::from(HEIGHT));
    // Largest region of the source with the screen's aspect ratio, centered.
    let (cw, ch) = if w * sh > h * sw {
        ((h * sw / sh).max(1), h) // too wide: trim the sides
    } else {
        (w, (w * sh / sw).max(1)) // too tall: trim top and bottom
    };
    let cropped = imageops::crop_imm(
        src,
        ((w - cw) / 2) as u32,
        ((h - ch) / 2) as u32,
        cw as u32,
        ch as u32,
    )
    .to_image();
    if cropped.dimensions() == (WIDTH, HEIGHT) {
        return cropped;
    }
    // Triangle is several times faster than Lanczos3 and looks the same after
    // RGB565 on e-ink.
    imageops::resize(&cropped, WIDTH, HEIGHT, FilterType::Triangle)
}

/// An image file's upright size (after its EXIF orientation), read from the
/// header only — much cheaper than decoding it.
pub fn upright_size(path: &Path) -> image::ImageResult<(u32, u32)> {
    use image::metadata::Orientation::*;
    use image::{ImageDecoder, ImageReader};
    let mut decoder = ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let (w, h) = decoder.dimensions();
    Ok(match decoder.orientation().unwrap_or(NoTransforms) {
        Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH => (h, w),
        _ => (w, h),
    })
}

/// Decode an image file, honour its EXIF orientation (phones store portrait
/// photos sideways plus a tag), and fit it to the screen.
pub fn load_frame(path: &Path) -> image::ImageResult<RgbImage> {
    use image::{ImageDecoder, ImageReader};
    let mut decoder = ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    Ok(fit_image(&img.into_rgb8()))
}

/// Alpha-blend `overlay` onto `bg` (same size). Integer math, and fully
/// transparent pixels are skipped: this runs on every popup redraw.
pub fn composite(bg: &RgbImage, overlay: &RgbaImage) -> RgbImage {
    let mut out = bg.clone();
    let pixels = out
        .as_mut()
        .chunks_exact_mut(3)
        .zip(overlay.as_raw().chunks_exact(4));
    for (d, s) in pixels {
        match s[3] {
            0 => {}
            255 => d.copy_from_slice(&s[..3]),
            a => {
                let a = u32::from(a);
                for c in 0..3 {
                    d[c] = ((u32::from(s[c]) * a + u32::from(d[c]) * (255 - a) + 127) / 255) as u8;
                }
            }
        }
    }
    out
}

/// Used when no screen is available: logs only, input never arrives.
struct Headless;

impl Screen for Headless {
    fn present(&mut self, _: &RgbImage, _: Refresh, _: Region) {}
    fn wait_input(&mut self, timeout: Duration) -> Input {
        std::thread::sleep(timeout);
        Input::Taps(Vec::new())
    }
}

/// The current background, plus an optional popup overlay and busy
/// indicator, on some [`Screen`]. UI changes refresh only the pixels that
/// changed, which on e-ink is much quicker than redrawing the whole screen.
pub struct Display {
    screen: Box<dyn Screen>,
    bg: RgbImage,
    popup: Option<RgbaImage>,
    busy: bool,
    /// What is on the screen now.
    shown: RgbImage,
}

impl Display {
    /// The reMarkable screen (via `$QTFB_KEY`), or the desktop window when
    /// built with `--features desktop`.
    pub fn new() -> Self {
        let white = RgbImage::from_pixel(WIDTH, HEIGHT, Rgb([255, 255, 255]));
        let mut d = Self {
            screen: open_screen().unwrap_or_else(|| Box::new(Headless)),
            bg: white.clone(),
            popup: None,
            busy: false,
            shown: white,
        };
        d.present_all(Refresh::Ui);
        d
    }

    fn compose(&self) -> RgbImage {
        let mut img = match &self.popup {
            Some(p) => composite(&self.bg, p),
            None => self.bg.clone(),
        };
        if self.busy {
            crate::ui::draw_busy(&mut img);
        }
        img
    }

    fn present_all(&mut self, refresh: Refresh) {
        let img = self.compose();
        self.screen.present(&img, refresh, Region::FULL);
        self.shown = img;
    }

    fn present_changes(&mut self) {
        let img = self.compose();
        if let Some(region) = changed_region(&self.shown, &img) {
            self.screen.present(&img, Refresh::Ui, region);
        }
        self.shown = img;
    }

    /// Show a frame prepared by [`load_frame`]. Clears the busy indicator.
    pub fn show_frame(&mut self, frame: RgbImage) {
        self.bg = frame;
        self.busy = false;
        self.present_all(Refresh::Photo);
    }

    /// Replace the background with a full-screen text message.
    pub fn show_message(&mut self, text: &str) {
        self.bg = crate::ui::message_screen(text);
        self.busy = false;
        self.present_all(Refresh::Ui);
    }

    /// Show `overlay` (full-screen RGBA) over the background.
    pub fn show_popup(&mut self, overlay: RgbaImage) {
        self.popup = Some(overlay);
        self.present_changes();
    }

    pub fn hide_popup(&mut self) {
        if self.popup.take().is_some() {
            self.present_changes();
        }
    }

    /// Show or hide the "working on it" indicator in the top-right corner.
    pub fn set_busy(&mut self, busy: bool) {
        if self.busy != busy {
            self.busy = busy;
            self.present_changes();
        }
    }

    pub fn wait_input(&mut self, timeout: Duration) -> Input {
        self.screen.wait_input(timeout)
    }
}

#[cfg(not(feature = "desktop"))]
fn open_screen() -> Option<Box<dyn Screen>> {
    let key = std::env::var("QTFB_KEY")
        .ok()
        .and_then(|k| k.trim().parse().ok());
    let Some(key) = key else {
        crate::log!("WARNING $QTFB_KEY not set — start rmjcd from AppLoad. Display disabled.");
        return None;
    };
    match qtfb_screen::QtfbScreen::connect(key) {
        Ok(s) => Some(Box::new(s)),
        Err(e) => {
            crate::log!("WARNING failed to connect to qtfb: {e}");
            None
        }
    }
}

#[cfg(feature = "desktop")]
fn open_screen() -> Option<Box<dyn Screen>> {
    match crate::desktop::Window::open() {
        Ok(w) => Some(Box::new(w)),
        Err(e) => {
            crate::log!("WARNING could not open window: {e}");
            None
        }
    }
}

#[cfg(not(feature = "desktop"))]
mod qtfb_screen {
    use std::fs::OpenOptions;
    use std::io;
    use std::os::fd::{AsFd, AsRawFd, OwnedFd};
    use std::time::Duration;

    use image::RgbImage;
    use memmap2::MmapMut;
    use nix::errno::Errno;
    use nix::poll::{poll, PollFd, PollFlags, PollTimeout};
    use nix::sys::socket::{self, AddressFamily, MsgFlags, SockFlag, SockType, UnixAddr};

    use super::{to_rgb565, Input, Refresh, Region, Screen, FB_SIZE};
    use crate::qtfb::{self, RefreshMode};

    fn send(sock: &OwnedFd, msg: &[u8]) -> io::Result<()> {
        socket::send(sock.as_raw_fd(), msg, MsgFlags::empty())?;
        Ok(())
    }

    pub struct QtfbScreen {
        sock: OwnedFd,
        fb: MmapMut,
        mode: Option<RefreshMode>,
    }

    impl QtfbScreen {
        pub fn connect(framebuffer_key: i32) -> io::Result<Self> {
            let sock = socket::socket(
                AddressFamily::Unix,
                SockType::SeqPacket,
                SockFlag::SOCK_CLOEXEC,
                None,
            )?;
            socket::connect(sock.as_raw_fd(), &UnixAddr::new(qtfb::SOCKET_PATH)?)?;
            send(&sock, &qtfb::init_msg(framebuffer_key))?;

            // Skip any non-INIT messages (e.g. device state) until the INIT reply.
            let mut buf = [0u8; 256];
            let (shm_key, shm_size) = loop {
                let n = socket::recv(sock.as_raw_fd(), &mut buf, MsgFlags::empty())?;
                if n == 0 {
                    return Err(io::Error::other("qtfb closed the connection during INIT"));
                }
                if let Some(r) = qtfb::parse_init_response(&buf[..n]) {
                    break r;
                }
            };
            if (shm_size as usize) < FB_SIZE {
                return Err(io::Error::other(format!(
                    "qtfb framebuffer is {shm_size} bytes, expected {FB_SIZE}"
                )));
            }
            let shm = OpenOptions::new()
                .read(true)
                .write(true)
                .open(qtfb::shm_path(shm_key))?;
            // SAFETY: the shm region is owned by the qtfb server for the lifetime
            // of our connection; we only write pixel data into it.
            let fb = unsafe { memmap2::MmapOptions::new().len(FB_SIZE).map_mut(&shm)? };
            Ok(Self {
                sock,
                fb,
                mode: None,
            })
        }

        fn try_present(&mut self, img: &RgbImage, refresh: Refresh, r: Region) -> io::Result<()> {
            let mode = match refresh {
                Refresh::Photo => RefreshMode::Content,
                Refresh::Ui => RefreshMode::Ui,
            };
            if self.mode != Some(mode) {
                send(&self.sock, &qtfb::refresh_mode_msg(mode))?;
                self.mode = Some(mode);
            }
            to_rgb565(img, &mut self.fb[..], r);
            let msg = if r == Region::FULL {
                qtfb::update_all_msg()
            } else {
                qtfb::update_region_msg(r.x as i32, r.y as i32, r.w as i32, r.h as i32)
            };
            send(&self.sock, &msg)
        }

        /// Drain pending messages without blocking; returns presses.
        fn read_pending(&mut self) -> Input {
            let mut taps = Vec::new();
            let mut buf = [0u8; 256];
            loop {
                match socket::recv(self.sock.as_raw_fd(), &mut buf, MsgFlags::MSG_DONTWAIT) {
                    Ok(0) => return Input::Closed,
                    Ok(n) => taps.extend(qtfb::parse_press(&buf[..n])),
                    Err(Errno::EAGAIN) | Err(Errno::EINTR) => break,
                    Err(e) => {
                        crate::log!("WARNING qtfb read failed: {e}");
                        return Input::Closed;
                    }
                }
            }
            Input::Taps(taps)
        }
    }

    impl Screen for QtfbScreen {
        fn present(&mut self, img: &RgbImage, refresh: Refresh, region: Region) {
            if let Err(e) = self.try_present(img, refresh, region) {
                crate::log!("WARNING display update failed: {e}");
            }
        }

        fn wait_input(&mut self, timeout: Duration) -> Input {
            let ms = timeout.as_millis().min(u128::from(u16::MAX)) as u16;
            let mut fds = [PollFd::new(self.sock.as_fd(), PollFlags::POLLIN)];
            match poll(&mut fds, PollTimeout::from(ms)) {
                Ok(n) if n > 0 => self.read_pending(),
                Ok(_) | Err(Errno::EINTR) => Input::Taps(Vec::new()),
                Err(e) => {
                    crate::log!("WARNING poll failed: {e}");
                    std::thread::sleep(timeout);
                    Input::Taps(Vec::new())
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn rgb565_values() {
        assert_eq!(rgb565(255, 255, 255), [0xFF, 0xFF]);
        assert_eq!(rgb565(0, 0, 0), [0, 0]);
        assert_eq!(rgb565(255, 0, 0), 0xF800u16.to_le_bytes());
        assert_eq!(rgb565(0, 255, 0), 0x07E0u16.to_le_bytes());
        assert_eq!(rgb565(0, 0, 255), 0x001Fu16.to_le_bytes());
    }

    #[test]
    fn to_rgb565_fills_buffer() {
        let img = RgbImage::from_pixel(WIDTH, HEIGHT, Rgb([255, 255, 255]));
        let mut buf = vec![0u8; FB_SIZE];
        to_rgb565(&img, &mut buf, Region::FULL);
        assert!(buf.iter().all(|&b| b == 0xFF));
    }

    #[test]
    fn to_rgb565_region_only() {
        let img = RgbImage::from_pixel(WIDTH, HEIGHT, Rgb([255, 255, 255]));
        let mut buf = vec![0u8; FB_SIZE];
        let r = Region {
            x: 10,
            y: 20,
            w: 3,
            h: 2,
        };
        to_rgb565(&img, &mut buf, r);
        assert_eq!(buf.iter().filter(|&&b| b == 0xFF).count(), 3 * 2 * 2);
        let at = |x: u32, y: u32| buf[((y * WIDTH + x) * 2) as usize];
        assert_eq!(
            (at(10, 20), at(12, 21), at(13, 21), at(10, 22)),
            (0xFF, 0xFF, 0, 0)
        );
    }

    #[test]
    fn changed_region_bounds() {
        let a = RgbImage::from_pixel(WIDTH, HEIGHT, Rgb([0, 0, 0]));
        assert_eq!(changed_region(&a, &a), None);
        let mut b = a.clone();
        b.put_pixel(100, 50, Rgb([1, 0, 0]));
        b.put_pixel(30, 900, Rgb([0, 0, 1]));
        assert_eq!(
            changed_region(&a, &b),
            Some(Region {
                x: 30,
                y: 50,
                w: 71,
                h: 851
            })
        );
    }

    #[test]
    fn landscape_rule() {
        assert!(is_landscape(4032, 3024)); // landscape photo
        assert!(!is_landscape(3024, 4032)); // portrait photo
        assert!(!is_landscape(1000, 1000)); // square
    }

    #[test]
    fn exact_aspect_fills_without_crop() {
        let src = RgbImage::from_pixel(3024, 4032, Rgb([200, 100, 50]));
        let out = fit_image(&src);
        assert_eq!(out.dimensions(), (WIDTH, HEIGHT));
        for (x, y) in [(0, 0), (WIDTH - 1, HEIGHT - 1), (WIDTH / 2, HEIGHT / 2)] {
            assert_eq!(out.get_pixel(x, y), &Rgb([200, 100, 50]));
        }
    }

    /// Image with a 1-px-wide marker column in a distinct color.
    fn striped(w: u32, h: u32, marker_x: u32) -> RgbImage {
        let mut img = RgbImage::from_pixel(w, h, Rgb([0, 0, 255]));
        for y in 0..h {
            img.put_pixel(marker_x, y, Rgb([255, 0, 0]));
        }
        img
    }

    #[test]
    fn too_wide_portrait_is_cropped_at_the_sides() {
        // 1500×1872 is wider than 3:4 → sides trimmed; edges are cut off.
        let src = striped(1500, 1872, 0);
        let out = fit_image(&src);
        assert_eq!(out.dimensions(), (WIDTH, HEIGHT));
        assert!(
            out.pixels().all(|p| p[0] < 128),
            "left edge should be cropped away"
        );
    }

    #[test]
    fn landscape_is_center_cropped_not_rotated() {
        // 1920×1080: the middle 810 columns (3:4) are kept. A marker at the
        // left of that middle part ends up at the left edge, not rotated to
        // the top.
        let left = (1920 - 810) / 2;
        let src = striped(1920, 1080, left);
        let out = fit_image(&src);
        assert_eq!(out.dimensions(), (WIDTH, HEIGHT));
        for y in [0, HEIGHT / 2, HEIGHT - 1] {
            assert!(out.get_pixel(0, y)[0] > 128, "marker at left edge, y={y}");
            assert!(out.get_pixel(WIDTH / 2, y)[0] < 128);
        }
    }

    #[test]
    fn small_images_are_enlarged_to_fill() {
        let out = fit_image(&RgbImage::from_pixel(30, 40, Rgb([9, 9, 9])));
        assert_eq!(out.dimensions(), (WIDTH, HEIGHT));
        assert_eq!(out.get_pixel(0, 0), &Rgb([9, 9, 9]));
    }

    #[test]
    fn load_frame_applies_exif_orientation() {
        // Upright: 300×400 portrait, red top half, blue bottom half. Stored
        // sideways (400×300) with EXIF orientation 8, like a phone camera. Ignoring
        // the tag would rotate it the wrong way and put blue on top.
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/exif-orientation-8.jpg");
        assert_eq!(upright_size(&p).unwrap(), (300, 400));
        let out = load_frame(&p).unwrap();
        let top = out.get_pixel(WIDTH / 2, HEIGHT / 4);
        let bottom = out.get_pixel(WIDTH / 2, HEIGHT * 3 / 4);
        assert!(
            top[0] > 200 && top[2] < 60,
            "top should be red, got {top:?}"
        );
        assert!(
            bottom[2] > 200 && bottom[0] < 60,
            "bottom should be blue, got {bottom:?}"
        );
    }

    #[test]
    fn load_frame_reads_and_fills() {
        let dir = std::env::temp_dir().join(format!("rmjcd-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("landscape.png");
        RgbImage::from_pixel(400, 300, Rgb([1, 2, 3]))
            .save(&p)
            .unwrap();
        let out = load_frame(&p).unwrap();
        assert_eq!(out.dimensions(), (WIDTH, HEIGHT));
        assert_eq!(out.get_pixel(0, 0), &Rgb([1, 2, 3]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn composite_respects_alpha() {
        let bg = RgbImage::from_pixel(4, 1, Rgb([100, 100, 100]));
        let mut ov = RgbaImage::new(4, 1);
        ov.put_pixel(1, 0, Rgba([255, 255, 255, 255]));
        let out = composite(&bg, &ov);
        assert_eq!(out.get_pixel(0, 0), &Rgb([100, 100, 100]));
        assert_eq!(out.get_pixel(1, 0), &Rgb([255, 255, 255]));
    }
}

#[cfg(test)]
mod bench {
    /// `RMJCD_BENCH_IMAGE=photo.jpg cargo test bench_load_frame -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_load_frame() {
        let p = std::env::var("RMJCD_BENCH_IMAGE").expect("set RMJCD_BENCH_IMAGE");
        let t = std::time::Instant::now();
        super::load_frame(std::path::Path::new(&p)).unwrap();
        eprintln!("load_frame: {:?}", t.elapsed());
    }
}
