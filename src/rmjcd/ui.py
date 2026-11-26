"""
Popup overlay UI rendered with PIL for the reMarkable 2 (1404×1872, e-ink).

The popup is a 1404×1872 RGBA image with a centered dialog drawn on it.
Transparent pixels leave the background image visible.

Layout (closed):
  ┌──────────────────────────────┐
  │            Options           │  title bar
  ├──────────────────────────────┤
  │  Sleep:  [ 10 min  ▼ ]       │  dropdown button
  ├──────────────────────────────┤
  │   [ Next Image ] [Close App] │  action buttons
  └──────────────────────────────┘

When dropdown is open the option list is inserted between the sleep row
and the action buttons; the popup re-centers vertically for the larger height.
"""

from __future__ import annotations

from pathlib import Path
from typing import List, Optional, Union

from PIL import Image, ImageDraw, ImageFont

SCREEN_W = 1404
SCREEN_H = 1872

POPUP_W = 700
POPUP_X = (SCREEN_W - POPUP_W) // 2  # 352

# Row heights
_TITLE_H = 64
_SLEEP_ROW_H = 80
_DROP_ITEM_H = 50
_SEP_H = 8
_BTN_H = 100
_PAD = 24

SLEEP_OPTIONS: List[int] = [5, 10, 15, 20, 30, 60]
_DROP_H = len(SLEEP_OPTIONS) * _DROP_ITEM_H  # 300

_BASE_H = _TITLE_H + _SLEEP_ROW_H + _SEP_H + _BTN_H + _PAD   # 276
_OPEN_H = _TITLE_H + _SLEEP_ROW_H + _DROP_H + _SEP_H + _BTN_H + _PAD  # 576

# Center vertically for each state
_POPUP_Y_CLOSED = (SCREEN_H - _BASE_H) // 2  # 798
_POPUP_Y_OPEN = (SCREEN_H - _OPEN_H) // 2    # 648

# Colors (RGBA, grayscale palette — e-ink)
_TRANSPARENT = (0, 0, 0, 0)
_WHITE = (255, 255, 255, 255)
_BLACK = (0, 0, 0, 255)
_GRAY_LIGHT = (230, 230, 230, 255)
_GRAY_MED = (190, 190, 190, 255)
_SHADOW = (60, 60, 60, 160)
_BORDER = (50, 50, 50, 255)


def _load_font(size: int) -> ImageFont.ImageFont:
    for path in [
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
        "/usr/share/fonts/ttf/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/ttf/LiberationSans-Regular.ttf",
    ]:
        if Path(path).exists():
            try:
                return ImageFont.truetype(path, size)
            except OSError:
                pass
    try:
        return ImageFont.load_default(size=size)  # Pillow >= 10.1
    except TypeError:
        return ImageFont.load_default()


class _Rect:
    __slots__ = ("x", "y", "w", "h")

    def __init__(self, x: int, y: int, w: int, h: int) -> None:
        self.x, self.y, self.w, self.h = x, y, w, h

    def contains(self, px: int, py: int) -> bool:
        return self.x <= px < self.x + self.w and self.y <= py < self.y + self.h

    @property
    def x2(self) -> int:
        return self.x + self.w

    @property
    def y2(self) -> int:
        return self.y + self.h

    @property
    def cx(self) -> int:
        return self.x + self.w // 2

    @property
    def cy(self) -> int:
        return self.y + self.h // 2


class Popup:
    """
    Interactive popup overlay. Call render() to get the RGBA Image to display.
    Call handle_tap(x, y) with screen coordinates when a touch event arrives.

    handle_tap() returns:
      "outside"  — tap was outside popup, caller should dismiss
      "next"     — user wants next image
      "quit"     — user wants to close the app
      int        — user selected a new sleep duration (minutes)
      None       — popup state changed internally (dropdown toggled), re-render
    """

    def __init__(self, sleep_minutes: int) -> None:
        self.sleep_minutes = sleep_minutes
        self.dropdown_open = False
        self._layout()

    def _layout(self) -> None:
        x = POPUP_X
        y = _POPUP_Y_OPEN if self.dropdown_open else _POPUP_Y_CLOSED
        w = POPUP_W
        h = _OPEN_H if self.dropdown_open else _BASE_H

        self._popup = _Rect(x, y, w, h)
        self._title = _Rect(x, y, w, _TITLE_H)

        sleep_mid_y = y + _TITLE_H + _SLEEP_ROW_H // 2
        db_x = x + w // 2
        db_w = w // 2 - 20
        self._drop_btn = _Rect(db_x, sleep_mid_y - 26, db_w, 52)

        btn_y: int
        if self.dropdown_open:
            drop_top = y + _TITLE_H + _SLEEP_ROW_H
            self._drop_items = [
                _Rect(db_x, drop_top + i * _DROP_ITEM_H, db_w, _DROP_ITEM_H)
                for i in range(len(SLEEP_OPTIONS))
            ]
            btn_y = drop_top + _DROP_H + _SEP_H
        else:
            self._drop_items = []
            btn_y = y + _TITLE_H + _SLEEP_ROW_H + _SEP_H

        half = (w - 30) // 2
        self._next_btn = _Rect(x + 10, btn_y, half, _BTN_H)
        self._close_btn = _Rect(x + 20 + half, btn_y, half, _BTN_H)

    def handle_tap(self, x: int, y: int) -> Optional[Union[str, int]]:
        if not self._popup.contains(x, y):
            return "outside"

        # Dropdown list items (only when open)
        if self.dropdown_open:
            for i, rect in enumerate(self._drop_items):
                if rect.contains(x, y):
                    self.sleep_minutes = SLEEP_OPTIONS[i]
                    self.dropdown_open = False
                    self._layout()
                    return self.sleep_minutes

        # Dropdown toggle button
        if self._drop_btn.contains(x, y):
            self.dropdown_open = not self.dropdown_open
            self._layout()
            return None

        # Action buttons (not while dropdown is open — they're behind it)
        if not self.dropdown_open:
            if self._next_btn.contains(x, y):
                return "next"
            if self._close_btn.contains(x, y):
                return "quit"

        return None

    def render(self) -> Image.Image:
        """Return a 1404×1872 RGBA image with the popup drawn on a transparent background."""
        overlay = Image.new("RGBA", (SCREEN_W, SCREEN_H), _TRANSPARENT)
        draw = ImageDraw.Draw(overlay)

        f_lg = _load_font(38)
        f_md = _load_font(30)
        f_sm = _load_font(26)

        p = self._popup

        # Drop shadow
        draw.rectangle([p.x + 7, p.y + 7, p.x2 + 7, p.y2 + 7], fill=_SHADOW)
        # Popup background
        draw.rectangle([p.x, p.y, p.x2, p.y2], fill=_WHITE, outline=_BORDER, width=3)

        # Title bar
        t = self._title
        draw.rectangle([t.x, t.y, t.x2, t.y2], fill=_GRAY_LIGHT)
        draw.line([t.x, t.y2, t.x2, t.y2], fill=_BORDER, width=2)
        draw.text((t.cx, t.cy), "Options", fill=_BLACK, font=f_lg, anchor="mm")

        # Sleep row
        sleep_mid = p.y + _TITLE_H + _SLEEP_ROW_H // 2
        draw.text((p.x + 20, sleep_mid), "Sleep:", fill=_BLACK, font=f_md, anchor="lm")

        db = self._drop_btn
        db_fill = _GRAY_MED if self.dropdown_open else _GRAY_LIGHT
        draw.rectangle([db.x, db.y, db.x2, db.y2], fill=db_fill, outline=_BORDER, width=2)
        arrow = "▲" if self.dropdown_open else "▼"
        draw.text((db.cx, db.cy), f"{self.sleep_minutes} min  {arrow}", fill=_BLACK, font=f_md, anchor="mm")

        # Dropdown list (when open)
        sep_y = p.y + _TITLE_H + _SLEEP_ROW_H
        if self.dropdown_open:
            for i, (rect, opt) in enumerate(zip(self._drop_items, SLEEP_OPTIONS)):
                bg = _GRAY_MED if opt == self.sleep_minutes else _WHITE
                draw.rectangle([rect.x, rect.y, rect.x2, rect.y2], fill=bg, outline=_GRAY_MED, width=1)
                check = "✓  " if opt == self.sleep_minutes else "    "
                draw.text(
                    (rect.x + 16, rect.cy),
                    f"{check}{opt} minutes",
                    fill=_BLACK,
                    font=f_sm,
                    anchor="lm",
                )
            sep_y = self._drop_items[-1].y2

        draw.line([p.x, sep_y, p.x2, sep_y], fill=_GRAY_MED, width=1)

        # Action buttons
        nb, cb = self._next_btn, self._close_btn
        for btn, label in ((nb, "Next Image"), (cb, "Close App")):
            draw.rectangle([btn.x, btn.y, btn.x2, btn.y2], fill=_GRAY_LIGHT, outline=_BORDER, width=2)
            draw.text((btn.cx, btn.cy), label, fill=_BLACK, font=f_md, anchor="mm")

        return overlay
