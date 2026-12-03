//! Suspend the reMarkable 2 to RAM and wake after N seconds.
//!
//! Does what `rtcwake -m mem` does, directly through sysfs (the stock firmware
//! has no rtcwake binary): arm the RTC wake alarm, then write "mem" to
//! /sys/power/state, which blocks until the device wakes.
//!
//! Around that it runs the system's sleep hooks, like `systemd-sleep` does
//! when the stock software suspends: on the rM2, `sleep-wifi.sh` takes Wi-Fi
//! down and unbinds its driver before suspend, and rebinds it after. Without
//! that the Wi-Fi chip doesn't survive suspend (the driver logs SDIO errors
//! and halts), and the network stays dead until a reboot.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

const WAKEALARM: &str = "/sys/class/rtc/rtc0/wakealarm";
const POWER_STATE: &str = "/sys/power/state";
/// Where systemd looks for sleep hooks (`/lib` is the same directory on the
/// tablet, so only the first that exists is used).
const HOOK_DIRS: [&str; 2] = ["/usr/lib/systemd/system-sleep", "/lib/systemd/system-sleep"];

/// The wakealarm value for "N seconds from now" (kernel accepts a `+` offset).
pub fn wakealarm_value(secs: u64) -> String {
    format!("+{secs}")
}

fn write(path: &str, value: &str) -> io::Result<()> {
    fs::write(path, value).map_err(|e| io::Error::new(e.kind(), format!("write {path}: {e}")))
}

/// Set the RTC to wake the device `secs` from now, whoever suspends it. Kept
/// set while the app is awake too, so that if xochitl puts the tablet to
/// sleep, it still wakes up for the next photo.
pub fn arm_wakealarm(secs: u64) -> io::Result<()> {
    if !Path::new(WAKEALARM).exists() {
        return Err(io::Error::other(format!("{WAKEALARM} not found")));
    }
    // Clear any previous alarm first; the kernel refuses to overwrite an armed one.
    write(WAKEALARM, "0")?;
    write(WAKEALARM, &wakealarm_value(secs.max(1)))
}

/// The executables in the first sleep hook directory that exists, sorted.
fn hooks() -> Vec<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let Some(dir) = HOOK_DIRS.iter().map(Path::new).find(|d| d.is_dir()) else {
        return Vec::new();
    };
    let mut hooks: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
        .collect();
    hooks.sort();
    hooks
}

/// Run every sleep hook with `phase` ("pre"/"post") and "suspend", as
/// systemd-sleep does.
fn run_hooks(phase: &str) {
    for hook in hooks() {
        match Command::new(&hook).args([phase, "suspend"]).output() {
            Ok(out) if out.status.success() => {
                crate::log!("Sleep hook {} {phase}: ok", hook.display())
            }
            Ok(out) => crate::log!(
                "WARNING sleep hook {} {phase} failed ({}): {}",
                hook.display(),
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ),
            Err(e) => crate::log!("WARNING could not run sleep hook {}: {e}", hook.display()),
        }
    }
}

/// Suspend to RAM; returns once the device has woken (by the RTC or the
/// power button), with Wi-Fi coming back up.
pub fn hibernate(secs: u64) -> io::Result<()> {
    arm_wakealarm(secs)?;
    run_hooks("pre");
    let result = write(POWER_STATE, "mem");
    // Always bring Wi-Fi back, even if suspending failed.
    run_hooks("post");
    result?;
    crate::log!("Woke up.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wakealarm_in_seconds() {
        assert_eq!(wakealarm_value(600), "+600");
    }
}
