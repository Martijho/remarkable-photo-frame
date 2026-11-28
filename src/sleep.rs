//! Suspend the reMarkable 2 to RAM and wake after N minutes.
//!
//! Does what `rtcwake -m mem` does, directly through sysfs (the stock firmware
//! has no rtcwake binary): arm the RTC wake alarm, then write "mem" to
//! /sys/power/state, which blocks until the device wakes.

use std::fs;
use std::io;
use std::path::Path;

const WAKEALARM: &str = "/sys/class/rtc/rtc0/wakealarm";
const POWER_STATE: &str = "/sys/power/state";

/// The wakealarm value for "N minutes from now" (kernel accepts a `+` offset).
pub fn wakealarm_value(minutes: u32) -> String {
    format!("+{}", u64::from(minutes) * 60)
}

fn write(path: &str, value: &str) -> io::Result<()> {
    fs::write(path, value).map_err(|e| io::Error::new(e.kind(), format!("write {path}: {e}")))
}

/// Suspend to RAM; returns once the RTC has woken the device.
pub fn hibernate(minutes: u32) -> io::Result<()> {
    if !Path::new(WAKEALARM).exists() {
        return Err(io::Error::other(format!("{WAKEALARM} not found")));
    }
    crate::log!("Sleeping for {minutes} minutes…");
    // Clear any previous alarm first; the kernel refuses to overwrite an armed one.
    write(WAKEALARM, "0")?;
    write(WAKEALARM, &wakealarm_value(minutes))?;
    write(POWER_STATE, "mem")?;
    crate::log!("Woke up.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wakealarm_in_seconds() {
        assert_eq!(wakealarm_value(10), "+600");
    }
}
