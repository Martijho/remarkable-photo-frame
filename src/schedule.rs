//! When to show the next photo: on the clock every N minutes (e.g. on the
//! hour), never during quiet hours (e.g. 00:00–06:00).
//!
//! Times are unix seconds. Local time comes from the C library, which uses
//! `$TZ` (settable in `.env`, e.g. `TZ="CET-1CEST,M3.5.0,M10.5.0/3"`) or the
//! system's `/etc/localtime`.

use std::time::{SystemTime, UNIX_EPOCH};

const DAY: i64 = 24 * 3600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    /// Minutes between photos; changes are aligned to the end of the quiet
    /// hours (local midnight without them), so 60 means on the hour and a
    /// day means once a day when the quiet hours end.
    pub interval_minutes: u32,
    /// No changes from `start` o'clock until `end` o'clock (local; may wrap
    /// past midnight, e.g. 22–7).
    pub quiet: Option<(u32, u32)>,
}

/// Parse quiet hours like `0-6` or `22-7`; `off`/empty disables them.
pub fn parse_quiet(s: &str) -> Result<Option<(u32, u32)>, String> {
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("off") {
        return Ok(None);
    }
    let parse = |h: &str| {
        h.trim()
            .parse::<u32>()
            .ok()
            .filter(|h| *h <= 24)
            .map(|h| h % 24)
    };
    match s.split_once('-').map(|(a, b)| (parse(a), parse(b))) {
        Some((Some(a), Some(b))) if a != b => Ok(Some((a, b))),
        Some((Some(_), Some(_))) => Ok(None),
        _ => Err(format!("{s:?} is not like \"0-6\"")),
    }
}

fn in_quiet((start, end): (u32, u32), second_of_day: i64) -> bool {
    let h = (second_of_day / 3600) as u32;
    if start < end {
        (start..end).contains(&h)
    } else {
        h >= start || h < end
    }
}

impl Schedule {
    /// `t`, or the end of the quiet hours if `t` falls inside them.
    pub fn first_allowed(&self, t: i64, offset: impl Fn(i64) -> i64) -> i64 {
        let Some(quiet) = self.quiet else { return t };
        let sod = (t + offset(t)).rem_euclid(DAY);
        if !in_quiet(quiet, sod) {
            return t;
        }
        t + (i64::from(quiet.1) * 3600 - sod).rem_euclid(DAY)
    }

    /// When the photo shown at `now` should be replaced: the next multiple
    /// of the interval after `now` (local time, counted from the end of the
    /// quiet hours), outside quiet hours.
    pub fn next_change(&self, now: i64, offset: impl Fn(i64) -> i64 + Copy) -> i64 {
        let step = i64::from(self.interval_minutes.max(1)) * 60;
        let anchor = self.quiet.map_or(0, |(_, end)| i64::from(end) * 3600);
        let off = offset(now);
        let next_local = ((now + off - anchor).div_euclid(step) + 1) * step + anchor;
        self.first_allowed(next_local - off, offset)
    }

    /// When to retry after a failure `delay` seconds from now.
    pub fn retry(&self, now: i64, delay: i64, offset: impl Fn(i64) -> i64) -> i64 {
        self.first_allowed(now + delay, offset)
    }
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Seconds the local time zone is ahead of UTC at `t`.
// The libc crate still binds 32-bit-time_t `localtime_r` on 32-bit musl
// (deprecated); musl keeps that symbol working, fine until 2038. `c_long`
// is 32-bit on the tablet and 64-bit on a PC, hence `i64::from`.
#[allow(deprecated, clippy::useless_conversion)]
pub fn local_offset(t: i64) -> i64 {
    let tt = t as libc::time_t;
    // SAFETY: `tm` is plain data; localtime_r only writes into it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&tt, &mut tm).is_null() };
    if ok {
        i64::from(tm.tm_gmtoff)
    } else {
        0
    }
}

/// `HH:MM` local time, for the log.
pub fn local_hhmm(t: i64) -> String {
    let sod = (t + local_offset(t)).rem_euclid(DAY);
    format!("{:02}:{:02}", sod / 3600, sod % 3600 / 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    const UTC: fn(i64) -> i64 = |_| 0;
    /// 2026-11-28 00:00 UTC.
    const MIDNIGHT: i64 = 1_795_824_000;

    fn at(h: i64, m: i64) -> i64 {
        MIDNIGHT + h * 3600 + m * 60
    }

    fn hourly() -> Schedule {
        Schedule {
            interval_minutes: 60,
            quiet: Some((0, 6)),
        }
    }

    #[test]
    fn midnight_constant_is_midnight() {
        assert_eq!(MIDNIGHT % DAY, 0);
    }

    #[test]
    fn on_the_hour() {
        let s = hourly();
        assert_eq!(s.next_change(at(10, 0), UTC), at(11, 0));
        assert_eq!(s.next_change(at(10, 59), UTC), at(11, 0));
        assert_eq!(s.next_change(at(10, 20), UTC), at(11, 0));
    }

    #[test]
    fn skips_quiet_hours() {
        let s = hourly();
        assert_eq!(s.next_change(at(23, 0), UTC), at(30, 0)); // 06:00 next day
        assert_eq!(s.next_change(at(23, 40), UTC), at(30, 0));
        assert_eq!(s.next_change(at(3, 0), UTC), at(6, 0));
        assert_eq!(s.next_change(at(5, 30), UTC), at(6, 0));
        assert_eq!(s.next_change(at(6, 0), UTC), at(7, 0));
    }

    #[test]
    fn wrapping_quiet_hours() {
        let s = Schedule {
            interval_minutes: 30,
            quiet: Some((22, 7)),
        };
        assert_eq!(s.next_change(at(21, 10), UTC), at(21, 30));
        assert_eq!(s.next_change(at(21, 30), UTC), at(31, 0)); // 07:00
        assert_eq!(s.next_change(at(1, 0), UTC), at(7, 0));
    }

    #[test]
    fn uses_local_time() {
        // UTC+1: local 23:00 is 22:00 UTC; next allowed is local 06:00 = 05:00 UTC.
        let cet = |_| 3600;
        assert_eq!(hourly().next_change(at(22, 0), cet), at(29, 0));
        // The hour boundary is local too (same for whole-hour zones).
        assert_eq!(hourly().next_change(at(10, 15), cet), at(11, 0));
        // Half-hour zone: local hours fall on :30 UTC.
        let ist = |_| 5 * 3600 + 1800;
        assert_eq!(hourly().next_change(at(10, 15), ist), at(10, 30));
    }

    #[test]
    fn once_a_day_at_end_of_quiet_hours() {
        let s = Schedule {
            interval_minutes: 24 * 60,
            quiet: Some((0, 6)),
        };
        assert_eq!(s.next_change(at(6, 0), UTC), at(30, 0));
        assert_eq!(s.next_change(at(14, 30), UTC), at(30, 0));
        assert_eq!(s.next_change(at(23, 59), UTC), at(30, 0));
        // Shown (by a tap) during the night: still changes at 06:00.
        assert_eq!(s.next_change(at(3, 0), UTC), at(6, 0));
        assert_eq!(s.next_change(at(5, 59), UTC), at(6, 0));
        // Local time: 06:00 CET is 05:00 UTC.
        assert_eq!(s.next_change(at(12, 0), |_| 3600), at(29, 0));
    }

    #[test]
    fn four_hourly_counts_from_end_of_quiet_hours() {
        let s = Schedule {
            interval_minutes: 240,
            quiet: Some((0, 6)),
        };
        assert_eq!(s.next_change(at(6, 0), UTC), at(10, 0));
        assert_eq!(s.next_change(at(21, 0), UTC), at(22, 0));
        assert_eq!(s.next_change(at(22, 0), UTC), at(30, 0));
    }

    #[test]
    fn no_quiet_hours() {
        let s = Schedule {
            interval_minutes: 60,
            quiet: None,
        };
        assert_eq!(s.next_change(at(2, 5), UTC), at(3, 0));
    }

    #[test]
    fn retry_respects_quiet_hours() {
        assert_eq!(hourly().retry(at(12, 0), 60, UTC), at(12, 1));
        assert_eq!(hourly().retry(at(2, 0), 60, UTC), at(6, 0));
    }

    #[test]
    fn parses_quiet_hours() {
        assert_eq!(parse_quiet("0-6"), Ok(Some((0, 6))));
        assert_eq!(parse_quiet(" 22 - 7 "), Ok(Some((22, 7))));
        assert_eq!(parse_quiet("24-6"), Ok(Some((0, 6))));
        assert_eq!(parse_quiet("off"), Ok(None));
        assert_eq!(parse_quiet(""), Ok(None));
        assert_eq!(parse_quiet("5-5"), Ok(None));
        assert!(parse_quiet("night").is_err());
        assert!(parse_quiet("0-30").is_err());
    }
}
