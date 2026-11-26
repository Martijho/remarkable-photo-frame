import struct
from pathlib import Path
from unittest.mock import MagicMock, patch

from PIL import Image

from rmjcd.display import FB_SIZE, HEIGHT, WIDTH, _fit_image, _to_rgb565


def _make_test_image(tmp_path: Path, color=(128, 64, 32), size=(800, 600)) -> Path:
    img = Image.new("RGB", size, color)
    p = tmp_path / "test.png"
    img.save(p)
    return p


def test_fit_image_output_size(tmp_path):
    p = _make_test_image(tmp_path)
    result = _fit_image(str(p))
    assert result.size == (WIDTH, HEIGHT)


def test_fit_image_landscape_has_black_bars(tmp_path):
    # Wide image → black bars top/bottom
    p = _make_test_image(tmp_path, color=(255, 0, 0), size=(2000, 100))
    result = _fit_image(str(p))
    assert result.size == (WIDTH, HEIGHT)
    # Top-left pixel should be black (letterbox bar)
    assert result.getpixel((0, 0)) == (0, 0, 0)


def test_to_rgb565_length(tmp_path):
    p = _make_test_image(tmp_path)
    img = _fit_image(str(p))
    data = _to_rgb565(img)
    assert len(data) == FB_SIZE


def test_to_rgb565_white_pixel():
    img = Image.new("RGB", (WIDTH, HEIGHT), (255, 255, 255))
    data = _to_rgb565(img)
    px = struct.unpack_from("<H", data, 0)[0]
    assert px == 0xFFFF


def test_to_rgb565_black_pixel():
    img = Image.new("RGB", (WIDTH, HEIGHT), (0, 0, 0))
    data = _to_rgb565(img)
    px = struct.unpack_from("<H", data, 0)[0]
    assert px == 0x0000


def test_show_image_skips_when_no_socket(tmp_path, caplog):
    p = _make_test_image(tmp_path)
    with patch("rmjcd.display.Path") as mock_path:
        mock_path.return_value.exists.return_value = False
        import rmjcd.display as disp
        with patch.object(disp, "Path", lambda x: MagicMock(exists=lambda: False)):
            import logging

            from rmjcd.display import show_image
            with caplog.at_level(logging.WARNING, logger="rmjcd.display"):
                show_image(str(p))
    assert "not on device" in caplog.text or "skipping" in caplog.text
