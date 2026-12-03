//! reMarkable 2 cloud photo slideshow.
//!
//! Shows a random image from an rclone remote folder (Jottacloud, Google Drive,
//! …) fullscreen and changes it on a schedule (e.g. every hour, not at night),
//! keeping the tablet suspended in between.
//! Runs as an AppLoad app on the tablet, or in a window on a PC with
//! `--features desktop`.
//!
//! Touch interaction:
//!   - Tap the right/left edge for the next/previous image.
//!   - Tap anywhere else to open the Options popup: change the source (remote +
//!     folder), how often the photo changes, jump to the next image, or close the app. Tap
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
mod net;
#[cfg(not(feature = "desktop"))]
mod qtfb;
mod rclone;
mod schedule;
mod shapes;
mod sleep;
mod sleepscreen;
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

/// After a failed photo change, try again this soon; the delay doubles with
/// each failure in a row (each retry wakes the tablet), up to
/// `MAX_RETRY_DELAY`.
const RETRY_DELAY: Duration = Duration::from_secs(60);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(3600);
/// After a failed background download, try again this soon.
const PREFETCH_RETRY: Duration = Duration::from_secs(30);
/// How long suspending may wait for a download in progress to finish, so the
/// next image is ready (no network needed) when the tablet wakes. Covers
/// Wi-Fi reconnecting after a wake-up (~20 s, up to a minute) plus downloads.
const MAX_SLEEP_HOLD: Duration = Duration::from_secs(180);
/// Stay awake this long after a tap, so the app can be used.
const AWAKE_AFTER_TAP: Duration = Duration::from_secs(120);
/// Don't suspend for less than this; just wait.
const MIN_SUSPEND_SECS: i64 = 60;
/// Waking this close to the scheduled change counts as on time.
const WAKE_SLACK_SECS: i64 = 30;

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
    interval_minutes: u32,
    quiet: Option<(u32, u32)>,
}

impl Settings {
    /// `.env` defaults, overridden by previously saved choices.
    fn load() -> Self {
        let saved = state::load();
        let quiet_env = env_or("QUIET_HOURS", "0-6");
        let quiet = schedule::parse_quiet(&quiet_env).unwrap_or_else(|e| {
            log!("WARNING QUIET_HOURS {e}; using 0-6");
            Some((0, 6))
        });
        Self {
            source: Source {
                remote: saved
                    .remote
                    .unwrap_or_else(|| env_or("JOTTA_REMOTE", "jotta")),
                folder: saved.folder.unwrap_or_else(|| env_or("JOTTA_FOLDER", "")),
            },
            interval_minutes: saved
                .interval_minutes
                .unwrap_or_else(|| env_num("INTERVAL_MINUTES", ui::DAY_MINUTES))
                .max(1),
            quiet,
        }
    }

    fn save(&self) {
        state::save(&state::State::from_settings(
            &self.source,
            self.interval_minutes,
        ));
    }

    fn schedule(&self) -> schedule::Schedule {
        schedule::Schedule {
            interval_minutes: self.interval_minutes,
            quiet: self.quiet,
        }
    }
}

fn temp_dir() -> PathBuf {
    std::env::temp_dir().join("rmjcd")
}

/// Log xochitl's own sleep settings: if its idle timer fires while the app
/// runs, it suspends the tablet with its sleep screen over the photo.
fn log_xochitl_sleep_settings() {
    let conf = "/home/root/.config/remarkable/xochitl.conf";
    let Ok(text) = std::fs::read_to_string(conf) else {
        return;
    };
    for line in text.lines() {
        let l = line.to_ascii_lowercase();
        if l.contains("suspend") || l.contains("sleep") || l.contains("idle") {
            log!("xochitl.conf: {}", line.trim());
        }
    }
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
    /// The next image was asked for (by a tap, the schedule or at startup)
    /// and is shown as soon as it's ready.
    waiting: bool,
    /// When the photo changes next (unix seconds).
    next_change: i64,
    /// Stay awake (don't suspend) until then: after a tap, so the app can be
    /// used.
    awake_until: Instant,
    /// When suspending was first held back for a download to finish.
    hold_since: Option<Instant>,
    /// Don't start another download before this (after a failure).
    retry_at: Option<Instant>,
    /// The next image was asked for by a tap (show errors), not the schedule.
    user_asked: bool,
    /// A photo (not a message) is on screen.
    photo_shown: bool,
    /// Failed photo changes in a row, for the retry back-off.
    failures: u32,
    /// Keeps xochitl's sleep screen showing the current photo.
    sleep_screen: Option<sleepscreen::SleepScreen>,
}

impl App {
    fn schedule_next_change(&mut self) {
        let now = schedule::now();
        let next = self
            .settings
            .schedule()
            .next_change(now, schedule::local_offset);
        self.set_next_change(next);
        log!("Next photo at {}.", schedule::local_hhmm(self.next_change));
    }

    /// Change the photo at `t`, and have the RTC wake the tablet then even if
    /// xochitl suspends it in the meantime.
    fn set_next_change(&mut self, t: i64) {
        self.next_change = t;
        if cfg!(feature = "desktop") {
            return;
        }
        let secs = (t - schedule::now()).max(1) as u64;
        if let Err(e) = sleep::arm_wakealarm(secs) {
            log!("WARNING could not set wake alarm: {e}");
        }
    }

    /// Put a new photo on screen (and on the sleep screen). A photo picked by
    /// a tap doesn't move the scheduled change (e.g. tomorrow 06:00).
    fn show_photo(&mut self, frame: image::RgbImage, by_tap: bool) {
        if let Some(s) = self.sleep_screen.as_mut() {
            self.display.show_frame(frame.clone());
            s.set(&frame);
        } else {
            self.display.show_frame(frame);
        }
        self.photo_shown = true;
        self.waiting = false;
        self.user_asked = false;
        self.failures = 0;
        let scheduled = self.next_change != i64::MAX && self.next_change > schedule::now();
        if by_tap && scheduled {
            log!(
                "Next photo still at {}.",
                schedule::local_hhmm(self.next_change)
            );
        } else {
            self.schedule_next_change();
        }
    }

    /// Pick up finished downloads and listings.
    fn collect(&mut self) {
        if let Some(msg) = self.loader.poll(&self.settings.source) {
            log!("WARNING {}", msg.replace('\n', " "));
            if self.waiting {
                self.waiting = false;
                let delay = (RETRY_DELAY * 2u32.saturating_pow(self.failures)).min(MAX_RETRY_DELAY);
                self.failures = self.failures.saturating_add(1);
                if self.user_asked || !self.photo_shown {
                    // Someone is looking: say what went wrong.
                    self.photo_shown = false;
                    self.display.show_message(&format!(
                        "{msg}\n\nTap the screen to change the source.\nRetrying in {}.",
                        ui::interval_label((delay.as_secs() / 60) as u32)
                    ));
                }
                // Otherwise keep the current photo up and quietly try later.
                self.user_asked = false;
                let retry = self.settings.schedule().retry(
                    schedule::now(),
                    delay.as_secs() as i64,
                    schedule::local_offset,
                );
                // A failed tap never pushes back the scheduled change.
                let pending = self.next_change > schedule::now();
                let retry = if pending {
                    retry.min(self.next_change)
                } else {
                    retry
                };
                self.set_next_change(retry);
                log!("Retrying at {}.", schedule::local_hhmm(retry));
                self.retry_at = Some(Instant::now() + delay);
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
            let by_tap = self.user_asked;
            self.show_photo(frame, by_tap);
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
        self.retry_at = None; // try right away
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
        self.awake_until = Instant::now() + AWAKE_AFTER_TAP;
        let Some(p) = self.popup.as_mut() else {
            match ui::edge_zone(x) {
                Some(ui::Edge::Next) => {
                    log!("Next image.");
                    self.request_next();
                    self.user_asked = true;
                }
                Some(ui::Edge::Previous) => match self.loader.previous() {
                    Some(frame) => self.show_photo(frame, true),
                    None => log!("No earlier image to go back to."),
                },
                None => {
                    let p =
                        Popup::new(self.settings.interval_minutes, self.settings.source.clone());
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
                self.user_asked = true;
            }
            TapResult::Quit => return false,
            TapResult::IntervalChanged(m) => {
                self.display.show_popup(p.render());
                self.settings.interval_minutes = m;
                self.settings.save();
                if !self.waiting {
                    self.schedule_next_change();
                }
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
                self.user_asked = true;
            }
        }
        true
    }

    /// Time for the next photo, or time to suspend until then.
    fn on_timer(&mut self) {
        if self.waiting {
            return; // on its way
        }
        let now = schedule::now();
        if now >= self.next_change {
            log!("Time for the next photo.");
            self.close_popup();
            self.request_next();
            return;
        }
        if cfg!(feature = "desktop") || Instant::now() < self.awake_until {
            return;
        }
        // Let a download in progress (or a retry of a failed one) finish
        // first, so the next photo can be shown straight after waking,
        // before Wi-Fi is back.
        let preparing = self.loader.is_fetching(&self.settings.source) || self.retry_at.is_some();
        let held = self.hold_since.get_or_insert_with(Instant::now).elapsed();
        if preparing && held < MAX_SLEEP_HOLD {
            return;
        }
        let secs = self.next_change - now;
        if secs < MIN_SUSPEND_SECS {
            return; // so soon it's not worth it; just wait
        }
        self.hold_since = None;
        self.close_popup();
        log!(
            "Suspending until {} ({} min).",
            schedule::local_hhmm(self.next_change),
            secs / 60
        );
        match sleep::hibernate(secs as u64) {
            Ok(()) => {
                log!("Woke up at {}.", schedule::local_hhmm(schedule::now()));
                // The alarm is used up (or still set, if woken early): set it again.
                self.set_next_change(self.next_change);
                if schedule::now() + WAKE_SLACK_SECS < self.next_change {
                    // Woken early (power button): the user may want to use it.
                    self.awake_until = Instant::now() + AWAKE_AFTER_TAP;
                }
            }
            Err(e) => {
                log!("WARNING suspend failed ({e}); staying awake");
                self.awake_until = Instant::now() + Duration::from_secs(secs as u64);
            }
        }
    }

    /// How long to wait for input before checking again.
    fn tick(&self) -> Duration {
        let working = self.loader.is_fetching(&self.settings.source) || self.listings > 0;
        if working {
            Duration::from_millis(100)
        } else {
            Duration::from_secs(1)
        }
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
    let now = schedule::now();
    log!(
        "Local time {} (UTC{:+}h, TZ={:?}); new photo every {}, quiet hours {}",
        schedule::local_hhmm(now),
        schedule::local_offset(now) as f64 / 3600.0,
        std::env::var("TZ").unwrap_or_default(),
        ui::interval_label(settings.interval_minutes),
        settings
            .quiet
            .map_or("off".to_string(), |(a, b)| format!("{a:02}:00–{b:02}:00")),
    );
    log_xochitl_sleep_settings();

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
        next_change: i64::MAX,
        awake_until: Instant::now() + AWAKE_AFTER_TAP,
        hold_since: None,
        retry_at: None,
        user_asked: false,
        photo_shown: false,
        failures: 0,
        sleep_screen: sleepscreen::SleepScreen::new(env_bool("SLEEP_SCREEN", true)),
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
        app.on_timer();
    }
    log!("Closing app.");
}
