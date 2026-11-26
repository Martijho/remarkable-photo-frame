"""
Display images fullscreen on the reMarkable 2 via the qtfb socket interface.

The rM2 has no kernel framebuffer (/dev/fb0). Instead, the display is driven
by xochitl via SWTCON. The qtfb socket (/tmp/qtfb.sock) exposes a shared-memory
framebuffer that custom apps can write to without fragile address-based hooks.

Protocol (SOCK_SEQPACKET):
  1. Connect to /tmp/qtfb.sock
  2. Send 24-byte INIT packet  → receive shmem key
  3. mmap the shared memory region (1404 * 1872 * 2 bytes, RGB565)
  4. Write pixel data
  5. Send UPDATE packet to trigger e-ink refresh
"""

import logging
import mmap
import os
import socket
import struct
from pathlib import Path

from PIL import Image

log = logging.getLogger(__name__)

WIDTH = 1404
HEIGHT = 1872
BYTES_PER_PIXEL = 2
FB_SIZE = WIDTH * HEIGHT * BYTES_PER_PIXEL

QTFB_SOCK = "/tmp/qtfb.sock"

# Packet types (little-endian u32 in first 4 bytes of each message)
_PKT_INIT = 1
_PKT_UPDATE = 2


def _to_rgb565(img: Image.Image) -> bytes:
    """Convert a PIL image to raw RGB565 bytes (1404x1872)."""
    img = img.convert("RGB").resize((WIDTH, HEIGHT), Image.LANCZOS)
    r, g, b = img.split()
    r_arr = r.tobytes()
    g_arr = g.tobytes()
    b_arr = b.tobytes()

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
    """Fit image into 1404x1872, letterboxed with black bars."""
    src = Image.open(path).convert("RGB")
    canvas = Image.new("RGB", (WIDTH, HEIGHT), (0, 0, 0))
    src.thumbnail((WIDTH, HEIGHT), Image.LANCZOS)
    x = (WIDTH - src.width) // 2
    y = (HEIGHT - src.height) // 2
    canvas.paste(src, (x, y))
    return canvas


def show_image(path: str) -> None:
    """Display image at *path* fullscreen on the reMarkable 2."""
    if not Path(QTFB_SOCK).exists():
        log.warning("qtfb socket not found (%s) — skipping display (not on device?)", QTFB_SOCK)
        return

    img = _fit_image(path)
    pixel_data = _to_rgb565(img)

    sock = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
    sock.connect(QTFB_SOCK)
    try:
        # Send INIT packet (24 bytes: type + padding)
        init_pkt = struct.pack("<I20x", _PKT_INIT)
        sock.sendall(init_pkt)

        # Receive shmem key (4-byte int)
        raw = sock.recv(8)
        (shm_key,) = struct.unpack_from("<I", raw)

        shm_path = f"/dev/shm/qtfb.{shm_key:08x}"
        fd = os.open(shm_path, os.O_RDWR)
        try:
            with mmap.mmap(fd, FB_SIZE, access=mmap.ACCESS_WRITE) as fb:
                fb.seek(0)
                fb.write(pixel_data)
        finally:
            os.close(fd)

        # Send UPDATE packet
        update_pkt = struct.pack("<I4I", _PKT_UPDATE, 0, 0, WIDTH, HEIGHT)
        sock.sendall(update_pkt)
    finally:
        sock.close()
