"""
Raw Linux input event reader for the reMarkable 2 touchscreen.

The rM2 multitouch screen sends MT (multitouch) events via the standard Linux
input event protocol. We read ABS_MT_TRACKING_ID to detect finger down/up and
ABS_MT_POSITION_X/Y for coordinates, dispatching one tap per new contact.

Touch coordinate range may differ from screen pixels depending on firmware.
Adjust RMJCD_TOUCH_X_MAX / RMJCD_TOUCH_Y_MAX env vars to calibrate.
"""

from __future__ import annotations

import os
import select
import struct
from typing import List, Tuple

# struct input_event: timeval (2×long) + type, code (uint16) + value (int32)
# On 32-bit ARM: 16 bytes; on 64-bit x86: 24 bytes — calcsize handles both.
_EVENT_FMT = "llHHi"
_EVENT_SIZE = struct.calcsize(_EVENT_FMT)

_EV_SYN = 0
_EV_ABS = 3
_ABS_MT_TRACKING_ID = 57
_ABS_MT_POSITION_X = 53
_ABS_MT_POSITION_Y = 54
_SYN_REPORT = 0

SCREEN_W = 1404
SCREEN_H = 1872

TOUCH_DEV: str = os.environ.get("RMJCD_TOUCH_DEV", "/dev/input/event2")
_TOUCH_X_MAX: int = int(os.environ.get("RMJCD_TOUCH_X_MAX", "1403"))
_TOUCH_Y_MAX: int = int(os.environ.get("RMJCD_TOUCH_Y_MAX", "1871"))


class TouchReader:
    """Stream touch tap events from the reMarkable 2 multitouch input device."""

    def __init__(self, dev: str = TOUCH_DEV) -> None:
        self._fd = open(dev, "rb", buffering=0)
        self._tracking_id: int = -1
        self._prev_tracking_id: int = -1
        self._raw_x: int = 0
        self._raw_y: int = 0

    def fileno(self) -> int:
        return self._fd.fileno()

    def close(self) -> None:
        self._fd.close()

    def __enter__(self) -> "TouchReader":
        return self

    def __exit__(self, *_: object) -> None:
        self.close()

    def drain(self) -> List[Tuple[int, int]]:
        """
        Read all currently available events.
        Returns a list of (screen_x, screen_y) for each new finger contact.
        """
        taps: List[Tuple[int, int]] = []
        while True:
            r, _, _ = select.select([self._fd], [], [], 0)
            if not r:
                break
            raw = self._fd.read(_EVENT_SIZE)
            if len(raw) < _EVENT_SIZE:
                break
            _, _, etype, code, value = struct.unpack(_EVENT_FMT, raw)

            if etype == _EV_ABS:
                if code == _ABS_MT_TRACKING_ID:
                    self._prev_tracking_id = self._tracking_id
                    self._tracking_id = value
                elif code == _ABS_MT_POSITION_X:
                    self._raw_x = value
                elif code == _ABS_MT_POSITION_Y:
                    self._raw_y = value
            elif etype == _EV_SYN and code == _SYN_REPORT:
                # Fire tap when a new finger makes contact (tracking_id goes >=0)
                if self._tracking_id >= 0 and self._prev_tracking_id < 0:
                    sx = int(self._raw_x * SCREEN_W / max(_TOUCH_X_MAX, 1))
                    sy = int(self._raw_y * SCREEN_H / max(_TOUCH_Y_MAX, 1))
                    taps.append((
                        min(max(sx, 0), SCREEN_W - 1),
                        min(max(sy, 0), SCREEN_H - 1),
                    ))
                self._prev_tracking_id = self._tracking_id

        return taps
