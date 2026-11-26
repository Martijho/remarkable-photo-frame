from __future__ import annotations

import struct
from pathlib import Path
from unittest.mock import patch

from PIL import Image

from rmjcd.display import FB_SIZE, HEIGHT, WIDTH, Display, _fit_image, _to_rgb565


def _make_image(tmp_path: Path, color=(128, 64, 32), size=(800, 600)) -> Path:
    img = Image.new("RGB", size, color)
    p = tmp_path / "test.png"
    img.save(p)
    return p


# --- _fit_image ---

def test_fit_image_output_size(tmp_path):
    p = _make_image(tmp_path)
    result = _fit_image(str(p))
    assert result.size == (WIDTH, HEIGHT)


def test_fit_image_landscape_adds_black_bars(tmp_path):
    p = _make_image(tmp_path, color=(255, 0, 0), size=(2000, 100))
    result = _fit_image(str(p))
    assert result.size == (WIDTH, HEIGHT)
    assert result.getpixel((0, 0)) == (0, 0, 0)  # letterbox bar is black


# --- _to_rgb565 ---

def test_to_rgb565_length(tmp_path):
    p = _make_image(tmp_path)
    img = _fit_image(str(p))
    assert len(_to_rgb565(img)) == FB_SIZE


def test_to_rgb565_white():
    img = Image.new("RGB", (WIDTH, HEIGHT), (255, 255, 255))
    px = struct.unpack_from("<H", _to_rgb565(img), 0)[0]
    assert px == 0xFFFF


def test_to_rgb565_black():
    img = Image.new("RGB", (WIDTH, HEIGHT), (0, 0, 0))
    px = struct.unpack_from("<H", _to_rgb565(img), 0)[0]
    assert px == 0x0000


# --- Display ---

def _make_disconnected_display() -> Display:
    with patch("rmjcd.display.Path") as mock_path:
        mock_path.return_value.exists.return_value = False
        d = Display.__new__(Display)
        d._bg = None
        d._sock = None
        d._shm_fd = None
        d._fb = None
        d._connected = False
        return d


def test_display_no_socket_does_not_crash(tmp_path, caplog):
    import logging
    with caplog.at_level(logging.WARNING, logger="rmjcd.display"):
        with patch("rmjcd.display.Path") as mock_path:
            mock_path.return_value.exists.return_value = False
            d = Display()
    assert not d._connected


def test_display_show_image_stores_bg(tmp_path):
    p = _make_image(tmp_path)
    d = _make_disconnected_display()
    d.show_image(str(p))
    assert d._bg is not None
    assert d._bg.size == (WIDTH, HEIGHT)


def test_display_show_popup_composites(tmp_path):
    p = _make_image(tmp_path)
    d = _make_disconnected_display()
    d.show_image(str(p))

    overlay = Image.new("RGBA", (WIDTH, HEIGHT), (255, 0, 0, 128))
    flushed = []
    d._flush = lambda img: flushed.append(img)
    d.show_popup(overlay)

    assert flushed, "show_popup must call _flush"
    assert flushed[0].size == (WIDTH, HEIGHT)


def test_display_hide_popup_restores_bg(tmp_path):
    p = _make_image(tmp_path)
    d = _make_disconnected_display()
    d.show_image(str(p))

    flushed = []
    d._flush = lambda img: flushed.append(img)
    d.hide_popup()

    assert flushed
    assert flushed[0] is d._bg


def test_display_close_is_safe():
    d = _make_disconnected_display()
    d.close()  # must not raise
