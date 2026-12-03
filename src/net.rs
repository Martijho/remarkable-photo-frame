//! Wait for the network after waking up.
//!
//! After a suspend, Wi-Fi takes ~20 s to come back (driver rebind, connect,
//! DHCP). rclone started before then fails on DNS, so downloads wait until
//! there is a default route first.

use std::time::{Duration, Instant};

/// Whether `/proc/net/route` text has a default route (destination 0.0.0.0)
/// on some interface other than loopback.
pub fn has_default_route(proc_net_route: &str) -> bool {
    proc_net_route.lines().skip(1).any(|l| {
        let mut f = l.split_whitespace();
        matches!((f.next(), f.next()), (Some(iface), Some("00000000")) if iface != "lo")
    })
}

/// Wait up to `max` for a default route. Returns whether there is one.
pub fn wait_online(max: Duration) -> bool {
    let start = Instant::now();
    loop {
        let online = std::fs::read_to_string("/proc/net/route")
            .map(|t| has_default_route(&t))
            // No /proc (not Linux): just try.
            .unwrap_or(true);
        if online {
            if start.elapsed() > Duration::from_secs(1) {
                crate::log!("Network up after {}s.", start.elapsed().as_secs());
            }
            return true;
        }
        if start.elapsed() >= max {
            crate::log!("WARNING no network after {}s; trying anyway", max.as_secs());
            return false;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str =
        "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n";

    #[test]
    fn finds_default_route() {
        let t = format!(
            "{HEADER}wlan0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n\
             wlan0\t0001A8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n"
        );
        assert!(has_default_route(&t));
    }

    #[test]
    fn usb_link_alone_is_not_online() {
        let t = format!("{HEADER}usb1\t00630B0A\t00000000\t0001\t0\t0\t0\tF8FFFFFF\t0\t0\t0\n");
        assert!(!has_default_route(&t));
        assert!(!has_default_route(HEADER));
    }
}
