//! Suspend the reMarkable 2 to RAM and wake after N seconds.
//!
//! Does what `rtcwake -m mem` does, directly through sysfs (the stock firmware
//! has no rtcwake binary): arm the RTC wake alarm, then write "mem" to
//! /sys/power/state, which blocks until the device wakes.

use std::fs;
use std::io;
use std::path::Path;

const WAKEALARM: &str = "/sys/class/rtc/rtc0/wakealarm";
const POWER_STATE: &str = "/sys/power/state";

/// The wakealarm value for "N seconds from now" (kernel accepts a `+` offset).
pub fn wakealarm_value(secs: u64) -> String {
    format!("+{secs}")
}

fn write(path: &str, value: &str) -> io::Result<()> {
    fs::write(path, value).map_err(|e| io::Error::new(e.kind(), format!("write {path}: {e}")))
}

/// Set the RTC to wake the device `secs` from now, whoever suspends it. Kept
/// set while the app is awake too, so that if xochitl's own idle timer puts
/// the tablet to sleep, it still wakes up for the next photo.
pub fn arm_wakealarm(secs: u64) -> io::Result<()> {
    if !Path::new(WAKEALARM).exists() {
        return Err(io::Error::other(format!("{WAKEALARM} not found")));
    }
    // Clear any previous alarm first; the kernel refuses to overwrite an armed one.
    write(WAKEALARM, "0")?;
    write(WAKEALARM, &wakealarm_value(secs.max(1)))
}

/// Suspend to RAM; returns once the RTC has woken the device.
pub fn hibernate(secs: u64) -> io::Result<()> {
    arm_wakealarm(secs)?;
    write(POWER_STATE, "mem")?;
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
