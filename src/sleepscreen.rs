//! Make xochitl's sleep screen show the current photo.
//!
//! If the stock software's own idle timer ever suspends the tablet while the
//! app runs, it draws its sleep image (`suspended.png`) over the photo. We
//! bind-mount a file holding the current photo over that image (a bind mount
//! needs no writable root filesystem and is gone after a reboot), and rewrite
//! the file in place whenever the photo changes, so the "sleep screen" is
//! simply the photo. The mount is removed when the app closes.

use std::path::{Path, PathBuf};

use image::{DynamicImage, RgbImage};

/// xochitl's sleep screen image (overridable with `SLEEP_SCREEN_PATH`).
const DEFAULT_TARGET: &str = "/usr/share/remarkable/suspended.png";

pub struct SleepScreen {
    target: PathBuf,
    file: PathBuf,
    mounted: bool,
}

fn is_mounted(target: &Path) -> bool {
    let Ok(mounts) = std::fs::read_to_string("/proc/self/mounts") else {
        return false;
    };
    let t = target.to_string_lossy();
    mounts
        .lines()
        .any(|l| l.split_whitespace().nth(1) == Some(&*t))
}

#[cfg(not(feature = "desktop"))]
fn bind_mount(src: &Path, target: &Path) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let s = CString::new(src.as_os_str().as_bytes())?;
    let t = CString::new(target.as_os_str().as_bytes())?;
    // SAFETY: valid NUL-terminated paths; null fstype/data are allowed for MS_BIND.
    let r = unsafe {
        libc::mount(
            s.as_ptr(),
            t.as_ptr(),
            std::ptr::null(),
            libc::MS_BIND,
            std::ptr::null(),
        )
    };
    if r == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(feature = "desktop"))]
fn unmount(target: &Path) {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    if let Ok(t) = CString::new(target.as_os_str().as_bytes()) {
        // SAFETY: valid NUL-terminated path.
        unsafe { libc::umount2(t.as_ptr(), libc::MNT_DETACH) };
    }
}

impl SleepScreen {
    /// `None` if disabled (`SLEEP_SCREEN=off`), on the desktop, or if
    /// xochitl's sleep image isn't where we expect it.
    pub fn new(enabled: bool) -> Option<Self> {
        if cfg!(feature = "desktop") || !enabled {
            return None;
        }
        let target = std::env::var_os("SLEEP_SCREEN_PATH")
            .map_or_else(|| PathBuf::from(DEFAULT_TARGET), PathBuf::from);
        if !target.is_file() {
            crate::log!(
                "WARNING sleep screen {} not found; it won't show the photo",
                target.display()
            );
            return None;
        }
        let file = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("rmjcd-sleep.png")))
            .unwrap_or_else(|| std::env::temp_dir().join("rmjcd-sleep.png"));
        Some(Self {
            target,
            file,
            mounted: false,
        })
    }

    /// Make the sleep screen show `frame`.
    pub fn set(&mut self, frame: &RgbImage) {
        // Rewrite in place (same inode), so an existing bind mount shows it.
        let gray = DynamicImage::ImageRgb8(frame.clone()).into_luma8();
        let mut png = Vec::new();
        if let Err(e) = gray.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        {
            crate::log!("WARNING could not encode sleep screen: {e}");
            return;
        }
        if let Err(e) = std::fs::write(&self.file, &png) {
            crate::log!("WARNING could not write {}: {e}", self.file.display());
            return;
        }
        if self.mounted {
            return;
        }
        self.mount();
    }

    #[cfg(not(feature = "desktop"))]
    fn mount(&mut self) {
        // Left over from a run that didn't exit cleanly: start fresh.
        if is_mounted(&self.target) {
            unmount(&self.target);
        }
        match bind_mount(&self.file, &self.target) {
            Ok(()) => {
                self.mounted = true;
                crate::log!("Sleep screen now shows the photo.");
            }
            Err(e) => crate::log!(
                "WARNING could not replace sleep screen {}: {e}",
                self.target.display()
            ),
        }
    }

    #[cfg(feature = "desktop")]
    fn mount(&mut self) {
        let _ = is_mounted(&self.target);
    }
}

impl Drop for SleepScreen {
    fn drop(&mut self) {
        #[cfg(not(feature = "desktop"))]
        if self.mounted {
            unmount(&self.target);
            crate::log!("Restored the stock sleep screen.");
        }
    }
}
