//! reMarkable 2 cloud photo slideshow.
//!
//! Shows a random image from an rclone remote folder (Jottacloud, Google Drive,
//! …) fullscreen, waits N minutes, suspends the device for N minutes and repeats.
//! Runs as an AppLoad app on the tablet, or in a window on a PC with
//! `--features desktop`.
//!
//! Touch interaction:
//!   - Tap the right/left edge for the next/previous image.
//!   - Tap anywhere else to open the Options popup: change the source (remote +
//!     folder), the sleep time, jump to the next image, or close the app. Tap
//!     outside the popup to dismiss it.
//!
//! The screen never waits on the network: downloads and folder listings run
//! on background threads (the next image is prepared while the current one is
//! shown), and a busy indicator in the top-right corner shows while the user
//! is waiting for one.
//!
//! Defaults come from environment variables, loaded from (first found):
//! `$RMJCD_ENV`, `.env` next to the binary, `.env` in the working directory.
//! Choices made in the popup are saved to `rmjcd.state` and win over `.env`.

#[cfg(feature = "desktop")]
mod desktop;
mod display;
mod eink;
mod loader;
#[cfg(not(feature = "desktop"))]
mod qtfb;
mod rclone;
mod sleep;
mod state;
mod ui;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use display::{Display, Input};
use rclone::Source;
use ui::{Popup, TapResult};

/// After an error screen, try again this soon.
const RETRY_DELAY: Duration = Duration::from_secs(60);
/// After a failed background download, try again this soon.
const PREFETCH_RETRY: Duration = Duration::from_secs(30);
/// How long suspending may wait for a download in progress to finish, so the
/// next image is ready (no network needed) when the tablet wakes.
const MAX_SLEEP_HOLD: Duration = Duration::from_secs(120);

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {
        $crate::write_log(&format!($($arg)*))
    };
}

static LOG_FILE: std::sync::OnceLock<std::sync::Mutex<std::fs::File>> = std::sync::OnceLock::new();

/// Log to stderr and, once opened, to `rmjcd.log` next to the binary (AppLoad
/// shows no console, so the file is how to see what happened on the tablet).
pub fn write_log(msg: &str) {
    let line = format!("{} {msg}", timestamp());
    eprintln!("{line}");
    if let Some(f) = LOG_FILE.get() {
        if let Ok(mut f) = f.lock() {
            use std::io::Write;
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Start `rmjcd.log` (or `$RMJCD_LOG`), keeping the previous run as `.old`.
fn open_log_file() {
    let path = std::env::var_os("RMJCD_LOG")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("rmjcd.log")))
        });
    let Some(path) = path else { return };
    let _ = std::fs::rename(&path, path.with_extension("log.old"));
    if let Ok(f) = std::fs::File::create(&path) {
        let _ = LOG_FILE.set(std::sync::Mutex::new(f));
    }
}

/// `HH:MM:SS` (UTC) for log lines.
pub fn timestamp() -> String {
    let s = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format!("{:02}:{:02}:{:02}", (s / 3600) % 24, (s / 60) % 60, s % 60)
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

fn env_num(key: &str, default: u32) -> u32 {
    match std::env::var(key) {
        Ok(v) => v.trim().parse().unwrap_or_else(|_| {
            log!("WARNING {key}={v:?} is not a number, using {default}");
            default
        }),
        Err(_) => default,
    }
}

fn env_bool(key: &str, default: bool) -> bool {
    match std::env::var(key) {
        Ok(v) => match v.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => true,
            "0" | "false" | "no" | "off" => false,
            _ => {
                log!("WARNING {key}={v:?} is not on/off, using {default}");
                default
            }
        },
        Err(_) => default,
    }
}

fn eink_options() -> eink::Options {
    let d = eink::Options::default();
    eink::Options {
        dither: env_bool("DITHER", d.dither),
        levels: env_num("GRAY_LEVELS", u32::from(d.levels)).clamp(2, 256) as u16,
        auto_contrast: env_bool("AUTO_CONTRAST", d.auto_contrast),
    }
}

fn load_env_file() {
    let beside_exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(".env")));
    let candidates = std::env::var_os("RMJCD_ENV")
        .map(PathBuf::from)
        .into_iter()
        .chain(beside_exe)
        .chain([PathBuf::from(".env")]);
    for path in candidates {
        if path.is_file() {
            match dotenvy::from_path(&path) {
                Ok(()) => log!("Loaded config from {}", path.display()),
                Err(e) => log!("WARNING could not parse {}: {e}", path.display()),
            }
            return;
        }
    }
}

/// What the popup can change; saved to the state file.
struct Settings {
    source: Source,
    sleep_minutes: u32,
}

impl Settings {
    /// `.env` defaults, overridden by previously saved choices.
    fn load() -> Self {
        let saved = state::load();
        Self {
            source: Source {
                remote: saved
                    .remote
                    .unwrap_or_else(|| env_or("JOTTA_REMOTE", "jotta")),
                folder: saved.folder.unwrap_or_else(|| env_or("JOTTA_FOLDER", "")),
            },
            sleep_minutes: saved
                .sleep_minutes
                .unwrap_or_else(|| env_num("SLEEP_MINUTES", 10))
                .max(1),
        }
    }

    fn save(&self) {
        state::save(&state::State::from_settings(
            &self.source,
            self.sleep_minutes,
        ));
    }
}

fn temp_dir() -> PathBuf {
    std::env::temp_dir().join("rmjcd")
}

/// A popup listing finished on a background thread.
enum Listed {
    Remotes(Result<Vec<String>, String>),
    Dirs {
        remote: String,
        folder: String,
        result: Result<Vec<String>, String>,
    },
}

struct App {
    display: Display,
    settings: Settings,
    loader: loader::Loader,
    popup: Option<Popup>,
    listed_tx: Sender<Listed>,
    listed_rx: Receiver<Listed>,
    /// Popup listings still running.
    listings: usize,
    /// The next image was asked for (by a tap, the timer or at startup) and
    /// is shown as soon as it's ready.
    waiting: bool,
    /// A photo (not an error message) is on screen.
    shown: bool,
    /// When to move on: suspend after a photo, retry after an error.
    deadline: Instant,
    /// Don't start another download before this (after a failure).
    retry_at: Option<Instant>,
}

impl App {
    fn period(&self) -> Duration {
        if self.shown {
            Duration::from_secs(u64::from(self.settings.sleep_minutes) * 60)
        } else {
            RETRY_DELAY
        }
    }

    /// Pick up finished downloads and listings.
    fn collect(&mut self) {
        if let Some(msg) = self.loader.poll(&self.settings.source) {
            log!("WARNING {}", msg.replace('\n', " "));
            if self.waiting {
                // The user is waiting for it: say what went wrong.
                self.waiting = false;
                self.shown = false;
                self.display.show_message(&format!(
                    "{msg}\n\nTap the screen to change the source.\nRetrying in a minute."
                ));
                self.deadline = Instant::now() + RETRY_DELAY;
                self.retry_at = Some(self.deadline);
            } else {
                // A background download for later: just try again soon.
                self.retry_at = Some(Instant::now() + PREFETCH_RETRY);
            }
        }
        while let Ok(listed) = self.listed_rx.try_recv() {
            self.listings = self.listings.saturating_sub(1);
            let Some(p) = self.popup.as_mut() else {
                continue; // popup was closed meanwhile
            };
            match listed {
                Listed::Remotes(r) => p.set_remotes(r),
                Listed::Dirs {
                    remote,
                    folder,
                    result,
                } => p.set_dirs(&remote, &folder, result),
            }
            self.display.show_popup(p.render());
        }
    }

    /// Show the next image if it was asked for and is ready.
    fn show_next_if_ready(&mut self) {
        // Don't yank the screen away while the user is in the popup.
        if !self.waiting || self.popup.is_some() {
            return;
        }
        if let Some(frame) = self.loader.next(&self.settings.source) {
            self.display.show_frame(frame);
            self.waiting = false;
            self.shown = true;
            self.deadline = Instant::now() + self.period();
        }
    }

    /// Keep the next image downloading in the background.
    fn keep_prefetching(&mut self) {
        if matches!(self.retry_at, Some(t) if Instant::now() < t) {
            return;
        }
        self.retry_at = None;
        self.loader.prefetch(&self.settings.source);
    }

    fn update_busy(&mut self) {
        let fetching = self.loader.is_fetching(&self.settings.source);
        self.display
            .set_busy((self.waiting && fetching) || self.listings > 0);
    }

    fn request_next(&mut self) {
        self.waiting = true;
        self.retry_at = None; // the user asked: try right away
    }

    fn close_popup(&mut self) {
        self.popup = None;
        self.display.hide_popup();
    }

    fn list_in_background(&mut self, job: impl FnOnce() -> Listed + Send + 'static) {
        let tx = self.listed_tx.clone();
        self.listings += 1;
        std::thread::spawn(move || {
            let _ = tx.send(job());
        });
    }

    /// Handle one tap; `false` = quit.
    fn tap(&mut self, x: i32, y: i32) -> bool {
        self.deadline = Instant::now() + self.period();
        let Some(p) = self.popup.as_mut() else {
            match ui::edge_zone(x) {
                Some(ui::Edge::Next) => {
                    log!("Next image.");
                    self.request_next();
                }
                Some(ui::Edge::Previous) => match self.loader.previous() {
                    Some(frame) => {
                        self.display.show_frame(frame);
                        self.waiting = false;
                        self.shown = true;
                    }
                    None => log!("No earlier image to go back to."),
                },
                None => {
                    let p = Popup::new(self.settings.sleep_minutes, self.settings.source.clone());
                    self.display.show_popup(p.render());
                    self.popup = Some(p);
                }
            }
            return true;
        };
        match p.handle_tap(x, y) {
            TapResult::Outside => self.close_popup(),
            TapResult::Next => {
                self.close_popup();
                log!("Next image.");
                self.request_next();
            }
            TapResult::Quit => return false,
            TapResult::SleepChanged(m) => {
                self.display.show_popup(p.render());
                self.settings.sleep_minutes = m;
                self.settings.save();
                self.deadline = Instant::now() + self.period();
            }
            TapResult::Redraw => self.display.show_popup(p.render()),
            TapResult::LoadRemotes => {
                self.display.show_popup(p.render());
                self.list_in_background(|| {
                    Listed::Remotes(rclone::list_remotes().map_err(|e| e.to_string()))
                });
            }
            TapResult::LoadDirs { remote, folder } => {
                self.display.show_popup(p.render());
                self.list_in_background(move || {
                    let result = rclone::list_dirs(&remote, &folder).map_err(|e| e.to_string());
                    Listed::Dirs {
                        remote,
                        folder,
                        result,
                    }
                });
            }
            TapResult::SourceChanged(src) => {
                log!("Source changed to {}", src.path());
                self.settings.source = src;
                self.settings.save();
                self.close_popup();
                self.request_next();
            }
        }
        true
    }

    /// The timer ran out: suspend (with a photo up) or try again.
    fn on_deadline(&mut self) {
        if self.waiting {
            // Already on its way; nothing to do until it arrives.
            self.deadline = Instant::now() + self.period();
            return;
        }
        if self.popup.is_some() {
            self.close_popup();
        }
        if self.shown && cfg!(not(feature = "desktop")) {
            // Let a download in progress finish first, so the next image can
            // be shown straight after waking, before Wi-Fi is back.
            let overdue = Instant::now().saturating_duration_since(self.deadline);
            if self.loader.is_fetching(&self.settings.source) && overdue < MAX_SLEEP_HOLD {
                return;
            }
            log!("Hibernating for {} minutes.", self.settings.sleep_minutes);
            if let Err(e) = sleep::hibernate(self.settings.sleep_minutes) {
                log!("WARNING suspend failed ({e}) — showing the next image instead");
            }
        }
        self.request_next();
        self.deadline = Instant::now() + self.period();
    }

    /// How long to wait for input before checking on background work.
    fn tick(&self) -> Duration {
        let working = self.loader.is_fetching(&self.settings.source) || self.listings > 0;
        let max = if working {
            Duration::from_millis(100)
        } else {
            Duration::from_secs(1)
        };
        self.deadline
            .saturating_duration_since(Instant::now())
            .clamp(Duration::from_millis(50), max)
    }
}

fn main() {
    open_log_file();
    log!(
        "rmjcd {} starting; PATH={:?} RCLONE_CONFIG={:?}",
        env!("CARGO_PKG_VERSION"),
        std::env::var("PATH").unwrap_or_default(),
        std::env::var("RCLONE_CONFIG").unwrap_or_default()
    );
    load_env_file();
    log!("rclone: {}", rclone::describe_binary());
    let settings = Settings::load();
    log!("Image source: {}", settings.source.path());

    let stop = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        signal_hook::flag::register(sig, Arc::clone(&stop)).expect("register signal handler");
    }

    let eink = eink_options();
    log!(
        "E-ink: dither={} levels={} auto_contrast={}",
        eink.dither,
        eink.levels,
        eink.auto_contrast
    );
    let (listed_tx, listed_rx) = channel();
    let mut app = App {
        display: Display::new(),
        settings,
        loader: loader::Loader::new(temp_dir(), eink),
        popup: None,
        listed_tx,
        listed_rx,
        listings: 0,
        waiting: true,
        shown: false,
        deadline: Instant::now() + RETRY_DELAY,
        retry_at: None,
    };

    'run: while !stop.load(Ordering::Relaxed) {
        app.collect();
        app.show_next_if_ready();
        app.keep_prefetching();
        app.update_busy();

        match app.display.wait_input(app.tick()) {
            Input::Closed => break,
            Input::Taps(taps) => {
                for (x, y) in taps {
                    if !app.tap(x, y) {
                        break 'run;
                    }
                }
            }
        }
        if Instant::now() >= app.deadline {
            app.on_deadline();
        }
    }
    log!("Closing app.");
}
