from __future__ import annotations

import io
import struct
from unittest.mock import MagicMock, patch

from rmjcd.input import (
    _ABS_MT_POSITION_X,
    _ABS_MT_POSITION_Y,
    _ABS_MT_TRACKING_ID,
    _EV_ABS,
    _EV_SYN,
    _EVENT_FMT,
    _SYN_REPORT,
    SCREEN_H,
    SCREEN_W,
    TouchReader,
)


def _pack_event(etype: int, code: int, value: int) -> bytes:
    return struct.pack(_EVENT_FMT, 0, 0, etype, code, value)


def _make_tap_events(raw_x: int, raw_y: int) -> bytes:
    """Build a minimal event sequence for a single-finger tap."""
    return (
        _pack_event(_EV_ABS, _ABS_MT_TRACKING_ID, 1)   # finger down
        + _pack_event(_EV_ABS, _ABS_MT_POSITION_X, raw_x)
        + _pack_event(_EV_ABS, _ABS_MT_POSITION_Y, raw_y)
        + _pack_event(_EV_SYN, _SYN_REPORT, 0)          # commit
        + _pack_event(_EV_ABS, _ABS_MT_TRACKING_ID, -1) # finger up
        + _pack_event(_EV_SYN, _SYN_REPORT, 0)
    )


def _reader_with_data(data: bytes) -> TouchReader:
    buf = io.BytesIO(data)
    buf.fileno = MagicMock(return_value=5)  # type: ignore[method-assign]
    reader = TouchReader.__new__(TouchReader)
    reader._fd = buf
    reader._tracking_id = -1
    reader._prev_tracking_id = -1
    reader._raw_x = 0
    reader._raw_y = 0
    return reader


def test_drain_returns_one_tap():
    data = _make_tap_events(700, 900)
    reader = _reader_with_data(data)
    with patch("rmjcd.input.select.select", return_value=([reader._fd], [], [])):
        taps = reader.drain()
    assert len(taps) == 1


def test_drain_tap_coordinates_identity():
    """With X_MAX/Y_MAX matching screen size, coordinates pass through 1:1."""
    with patch("rmjcd.input._TOUCH_X_MAX", SCREEN_W - 1), \
         patch("rmjcd.input._TOUCH_Y_MAX", SCREEN_H - 1):
        data = _make_tap_events(702, 936)
        reader = _reader_with_data(data)
        with patch("rmjcd.input.select.select", return_value=([reader._fd], [], [])):
            taps = reader.drain()
    assert taps == [(702, 936)]


def test_drain_clamps_to_screen():
    with patch("rmjcd.input._TOUCH_X_MAX", 100), patch("rmjcd.input._TOUCH_Y_MAX", 100):
        data = _make_tap_events(200, 200)  # out of range
        reader = _reader_with_data(data)
        with patch("rmjcd.input.select.select", return_value=([reader._fd], [], [])):
            taps = reader.drain()
    x, y = taps[0]
    assert 0 <= x <= SCREEN_W - 1
    assert 0 <= y <= SCREEN_H - 1


def test_drain_no_events():
    reader = _reader_with_data(b"")
    with patch("rmjcd.input.select.select", return_value=([], [], [])):
        taps = reader.drain()
    assert taps == []


def test_drain_ignores_lift_without_prior_tap():
    # Only a finger-up event — should not emit a tap
    data = (
        _pack_event(_EV_ABS, _ABS_MT_TRACKING_ID, -1)
        + _pack_event(_EV_SYN, _SYN_REPORT, 0)
    )
    reader = _reader_with_data(data)
    with patch("rmjcd.input.select.select", return_value=([reader._fd], [], [])):
        taps = reader.drain()
    assert taps == []
