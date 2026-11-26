"""
reMarkable 2 Jottacloud slideshow — main entry point.

Usage (on device):
    cp .env.example .env        # fill in your values
    source .env
    python3 -m rmjcd.main
"""

import logging
import os
import random
import signal
import subprocess
import sys
import time

from rmjcd.display import show_image
from rmjcd.jottacloud import download_image, list_images
from rmjcd.sleep import hibernate

logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")
log = logging.getLogger(__name__)

TEMP_DIR = "/tmp/rmjcd"
RETRY_DELAY_SECONDS = 60


def _stop_xochitl() -> None:
    subprocess.run(["systemctl", "stop", "xochitl"], check=False)


def _start_xochitl() -> None:
    subprocess.run(["systemctl", "start", "xochitl"], check=False)


def _setup_signal_handlers() -> None:
    def _handle_term(signum, frame):  # noqa: ANN001
        log.info("Received signal %d, restarting xochitl and exiting.", signum)
        _start_xochitl()
        sys.exit(0)

    signal.signal(signal.SIGTERM, _handle_term)
    signal.signal(signal.SIGINT, _handle_term)


def main() -> None:
    remote = os.environ.get("JOTTA_REMOTE", "jotta")
    folder = os.environ.get("JOTTA_FOLDER", "")
    sleep_minutes = int(os.environ.get("SLEEP_MINUTES", "10"))

    if not folder:
        log.error("JOTTA_FOLDER is not set. Copy .env.example to .env and fill it in.")
        sys.exit(1)

    _setup_signal_handlers()

    while True:
        try:
            images = list_images(remote, folder)
        except Exception as exc:
            log.warning("Failed to list images: %s — retrying in %ds", exc, RETRY_DELAY_SECONDS)
            time.sleep(RETRY_DELAY_SECONDS)
            continue

        if not images:
            log.warning("No images found in %s:%s — retrying in %ds", remote, folder, RETRY_DELAY_SECONDS)
            time.sleep(RETRY_DELAY_SECONDS)
            continue

        filename = random.choice(images)
        log.info("Selected image: %s", filename)

        try:
            local_path = download_image(remote, folder, filename, TEMP_DIR)
        except Exception as exc:
            log.warning("Download failed for %s: %s — retrying", filename, exc)
            time.sleep(RETRY_DELAY_SECONDS)
            continue

        _stop_xochitl()
        try:
            show_image(local_path)
        except Exception as exc:
            log.error("Display failed: %s", exc)
        finally:
            try:
                os.unlink(local_path)
            except OSError:
                pass

        hibernate(sleep_minutes)
        _start_xochitl()


if __name__ == "__main__":
    main()
