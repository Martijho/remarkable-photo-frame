"""
Display images and UI overlays on the reMarkable 2 via the qtfb socket.

The rM2 has no kernel /dev/fb0. The display is driven by SWTCON via xochitl,
exposed through the qtfb Unix socket (/tmp/qtfb.sock, SOCK_SEQPACKET).

Protocol:
  1. Connect to qtfb socket
  2. Send 24-byte INIT packet → receive shared-memory key
  3. mmap the shm region (1404×1872 RGB565)
  4. Write pixel data, then send UPDATE packet
"""

from __future__ import annotations

import logging
import mmap
import os
import socket
import struct
from pathlib import Path
from typing import Optional

from PIL import Image

log = logging.getLogger(__name__)

WIDTH = 1404
HEIGHT = 1872
BYTES_PER_PIXEL = 2
FB_SIZE = WIDTH * HEIGHT * BYTES_PER_PIXEL

QTFB_SOCK = "/tmp/qtfb.sock"
_PKT_INIT = 1
_PKT_UPDATE = 2


def _to_rgb565(img: Image.Image) -> bytes:
    img = img.convert("RGB")
    if img.size != (WIDTH, HEIGHT):
        img = img.resize((WIDTH, HEIGHT), Image.LANCZOS)
    r_arr, g_arr, b_arr = img.split()[0].tobytes(), img.split()[1].tobytes(), img.split()[2].tobytes()
    out = bytearray(FB_SIZE)
    for i in range(WIDTH * HEIGHT):
        rv = r_arr[i] >> 3
        gv = g_arr[i] >> 2
        bv = b_arr[i] >> 3
        px = (rv << 11) | (gv << 5) | bv
        out[i * 2] = px & 0xFF
        out[i * 2 + 1] = (px >> 8) & 0xFF
    return bytes(out)


def _fit_image(path: str) -> Image.Image:
    """Fit image into 1404×1872, letterboxed with black bars."""
    src = Image.open(path).convert("RGB")
    canvas = Image.new("RGB", (WIDTH, HEIGHT), (0, 0, 0))
    src.thumbnail((WIDTH, HEIGHT), Image.LANCZOS)
    x = (WIDTH - src.width) // 2
    y = (HEIGHT - src.height) // 2
    canvas.paste(src, (x, y))
    return canvas


class Display:
    """Manages the reMarkable 2 framebuffer: images and popup overlays."""

    def __init__(self) -> None:
        self._bg: Optional[Image.Image] = None
        self._sock: Optional[socket.socket] = None
        self._shm_fd: Optional[int] = None
        self._fb: Optional[mmap.mmap] = None
        self._connected = self._connect()

    def _connect(self) -> bool:
        if not Path(QTFB_SOCK).exists():
            log.warning("qtfb socket not found — display disabled (not on rM2?)")
            return False
        try:
            self._sock = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
            self._sock.connect(QTFB_SOCK)
            self._sock.sendall(struct.pack("<I20x", _PKT_INIT))
            raw = self._sock.recv(8)
            (shm_key,) = struct.unpack_from("<I", raw)
            shm_path = f"/dev/shm/qtfb.{shm_key:08x}"
            self._shm_fd = os.open(shm_path, os.O_RDWR)
            self._fb = mmap.mmap(self._shm_fd, FB_SIZE, access=mmap.ACCESS_WRITE)
            return True
        except Exception as exc:
            log.warning("Failed to connect to qtfb: %s", exc)
            return False

    def show_image(self, path: str) -> None:
        self._bg = _fit_image(path)
        self._flush(self._bg)

    def show_popup(self, overlay: Image.Image) -> None:
        """Composite an RGBA overlay on top of the background and flush."""
        if self._bg is None:
            return
        combined = Image.alpha_composite(self._bg.convert("RGBA"), overlay).convert("RGB")
        self._flush(combined)

    def hide_popup(self) -> None:
        if self._bg is not None:
            self._flush(self._bg)

    def _flush(self, img: Image.Image) -> None:
        if not self._connected or self._fb is None or self._sock is None:
            return
        data = _to_rgb565(img)
        self._fb.seek(0)
        self._fb.write(data)
        self._sock.sendall(struct.pack("<I4I", _PKT_UPDATE, 0, 0, WIDTH, HEIGHT))

    def close(self) -> None:
        if self._fb:
            self._fb.close()
        if self._shm_fd is not None:
            try:
                os.close(self._shm_fd)
            except OSError:
                pass
        if self._sock:
            self._sock.close()

    def __enter__(self) -> "Display":
        return self

    def __exit__(self, *_: object) -> None:
        self.close()
