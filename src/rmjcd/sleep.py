"""Suspend the reMarkable 2 to RAM and wake after N minutes via rtcwake."""

import logging
import subprocess

log = logging.getLogger(__name__)


def hibernate(minutes: int) -> None:
    """Suspend to RAM; return only after the RTC wakes the device."""
    seconds = minutes * 60
    log.info("Sleeping for %d minutes (%d seconds)…", minutes, seconds)
    subprocess.run(["rtcwake", "-m", "mem", "-s", str(seconds)], check=True)
    log.info("Woke up after %d minutes.", minutes)
