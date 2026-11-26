"""
reMarkable 2 Jottacloud slideshow — main entry point.

Usage (on device):
    cp .env.example .env        # fill in your values
    source .env
    python3 -m rmjcd.main

Touch interaction:
  - Tap anywhere on the image to open the Options popup.
  - In the popup: select sleep duration, jump to the next image, or close the app.
  - Tap outside the popup to dismiss it.
  - After N minutes of no interaction the device hibernates; it wakes
    automatically and loads a new image.
"""

from __future__ import annotations

import logging
import os
import random
import select
import signal
import subprocess
import sys
import time
from typing import Optional, Tuple

from rmjcd.display import Display
from rmjcd.input import TOUCH_DEV, TouchReader
from rmjcd.jottacloud import download_image, list_images
from rmjcd.sleep import hibernate
from rmjcd.ui import Popup

logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")
log = logging.getLogger(__name__)

TEMP_DIR = "/tmp/rmjcd"
RETRY_DELAY = 60


def _xochitl(action: str) -> None:
    subprocess.run(["systemctl", action, "xochitl"], check=False)


def _run_event_loop(
    display: Display,
    touch: TouchReader,
    sleep_minutes: int,
) -> Tuple[str, int]:
    """
    Watch for touch input while the current image is on screen.

    Returns (action, sleep_minutes) where action is one of:
      "timeout" — N minutes elapsed with no interaction; caller should hibernate
      "next"    — user requested next image immediately
      "quit"    — user requested app exit
    """
    popup: Optional[Popup] = None
    deadline = time.monotonic() + sleep_minutes * 60

    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            if popup:
                display.hide_popup()
            return "timeout", sleep_minutes

        r, _, _ = select.select([touch.fileno()], [], [], min(remaining, 1.0))
        if not r:
            continue

        for tap_x, tap_y in touch.drain():
            deadline = time.monotonic() + sleep_minutes * 60  # reset on any touch

            if popup is None:
                popup = Popup(sleep_minutes)
                display.show_popup(popup.render())
            else:
                result = popup.handle_tap(tap_x, tap_y)
                if result == "outside":
                    display.hide_popup()
                    popup = None
                elif result == "next":
                    display.hide_popup()
                    return "next", popup.sleep_minutes
                elif result == "quit":
                    display.hide_popup()
                    return "quit", popup.sleep_minutes
                else:
                    # None (dropdown toggled) or int (sleep minutes changed)
                    if isinstance(result, int):
                        sleep_minutes = result
                    display.show_popup(popup.render())


def main() -> None:
    remote = os.environ.get("JOTTA_REMOTE", "jotta")
    folder = os.environ.get("JOTTA_FOLDER", "")
    sleep_minutes = int(os.environ.get("SLEEP_MINUTES", "10"))

    if not folder:
        log.error("JOTTA_FOLDER is not set. Copy .env.example to .env and fill it in.")
        sys.exit(1)

    display = Display()

    touch: Optional[TouchReader] = None
    if os.path.exists(TOUCH_DEV):
        touch = TouchReader()
    else:
        log.warning("Touch device %s not found — touch input disabled.", TOUCH_DEV)

    def _cleanup() -> None:
        display.close()
        if touch:
            touch.close()
        _xochitl("start")

    def _handle_term(signum: int, _frame: object) -> None:
        log.info("Signal %d — exiting.", signum)
        _cleanup()
        sys.exit(0)

    signal.signal(signal.SIGTERM, _handle_term)
    signal.signal(signal.SIGINT, _handle_term)

    _xochitl("stop")

    while True:
        try:
            images = list_images(remote, folder)
        except Exception as exc:
            log.warning("Failed to list images: %s — retrying in %ds.", exc, RETRY_DELAY)
            time.sleep(RETRY_DELAY)
            continue

        if not images:
            log.warning("No images in %s:%s — retrying in %ds.", remote, folder, RETRY_DELAY)
            time.sleep(RETRY_DELAY)
            continue

        filename = random.choice(images)
        log.info("Selected: %s", filename)

        try:
            local_path = download_image(remote, folder, filename, TEMP_DIR)
        except Exception as exc:
            log.warning("Download failed for %s: %s", filename, exc)
            time.sleep(RETRY_DELAY)
            continue

        display.show_image(local_path)
        try:
            os.unlink(local_path)
        except OSError:
            pass

        if touch:
            action, sleep_minutes = _run_event_loop(display, touch, sleep_minutes)
        else:
            action = "timeout"
            time.sleep(sleep_minutes * 60)

        if action == "quit":
            log.info("Closing app.")
            break
        elif action == "next":
            log.info("Next image.")
            continue
        else:  # timeout
            log.info("Hibernating for %d minutes.", sleep_minutes)
            hibernate(sleep_minutes)

    _cleanup()


if __name__ == "__main__":
    main()
