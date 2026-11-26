"""Jottacloud access via rclone subprocess calls."""

import logging
import os
import subprocess
from pathlib import Path

log = logging.getLogger(__name__)

IMAGE_EXTENSIONS = {".jpg", ".jpeg", ".png", ".gif", ".bmp", ".webp"}


def list_images(remote: str, folder: str) -> list[str]:
    """Return a list of image filenames in the given rclone remote:folder."""
    result = subprocess.run(
        ["rclone", "lsf", f"{remote}:{folder}"],
        capture_output=True,
        text=True,
        check=True,
    )
    files = [line.strip() for line in result.stdout.splitlines() if line.strip()]
    return [f for f in files if Path(f).suffix.lower() in IMAGE_EXTENSIONS]


def download_image(remote: str, folder: str, filename: str, dest_dir: str) -> str:
    """Download *filename* from remote:folder into dest_dir. Returns local path."""
    os.makedirs(dest_dir, exist_ok=True)
    subprocess.run(
        ["rclone", "copy", f"{remote}:{folder}/{filename}", dest_dir],
        check=True,
    )
    return str(Path(dest_dir) / filename)
