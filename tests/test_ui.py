from __future__ import annotations

from rmjcd.ui import POPUP_W, POPUP_X, SCREEN_H, SCREEN_W, SLEEP_OPTIONS, Popup


def _make_popup(minutes: int = 10) -> Popup:
    return Popup(minutes)


# --- render ---

def test_render_returns_correct_size():
    p = _make_popup()
    img = p.render()
    assert img.size == (SCREEN_W, SCREEN_H)
    assert img.mode == "RGBA"


def test_render_has_opaque_pixels_in_popup_area():
    p = _make_popup()
    img = p.render()
    # Center of popup should be non-transparent (white background)
    cx = POPUP_X + POPUP_W // 2
    cy = SCREEN_H // 2
    _, _, _, a = img.getpixel((cx, cy))
    assert a == 255


def test_render_transparent_outside_popup():
    p = _make_popup()
    img = p.render()
    # Top-left corner is outside the popup
    _, _, _, a = img.getpixel((0, 0))
    assert a == 0


# --- handle_tap: outside ---

def test_tap_outside_returns_outside():
    p = _make_popup()
    result = p.handle_tap(0, 0)
    assert result == "outside"


def test_tap_outside_right_edge():
    p = _make_popup()
    result = p.handle_tap(SCREEN_W - 1, SCREEN_H - 1)
    assert result == "outside"


# --- handle_tap: buttons ---

def test_tap_next_button():
    p = _make_popup()
    nb = p._next_btn
    result = p.handle_tap(nb.cx, nb.cy)
    assert result == "next"


def test_tap_close_button():
    p = _make_popup()
    cb = p._close_btn
    result = p.handle_tap(cb.cx, cb.cy)
    assert result == "quit"


# --- handle_tap: dropdown ---

def test_tap_dropdown_opens():
    p = _make_popup()
    assert not p.dropdown_open
    db = p._drop_btn
    result = p.handle_tap(db.cx, db.cy)
    assert p.dropdown_open
    assert result is None  # state changed, needs re-render


def test_tap_dropdown_closes_on_second_tap():
    p = _make_popup()
    db = p._drop_btn
    p.handle_tap(db.cx, db.cy)   # open
    p.handle_tap(db.cx, db.cy)   # close
    assert not p.dropdown_open


def test_tap_dropdown_selects_option():
    p = _make_popup()
    p.handle_tap(p._drop_btn.cx, p._drop_btn.cy)  # open
    # Tap the third option
    target_minutes = SLEEP_OPTIONS[2]
    item_rect = p._drop_items[2]
    result = p.handle_tap(item_rect.cx, item_rect.cy)
    assert result == target_minutes
    assert p.sleep_minutes == target_minutes
    assert not p.dropdown_open


def test_tap_dropdown_all_options_selectable():
    for i, opt in enumerate(SLEEP_OPTIONS):
        p = _make_popup()
        p.handle_tap(p._drop_btn.cx, p._drop_btn.cy)
        result = p.handle_tap(p._drop_items[i].cx, p._drop_items[i].cy)
        assert result == opt
        assert p.sleep_minutes == opt


def test_buttons_blocked_when_dropdown_open():
    p = _make_popup()
    p.handle_tap(p._drop_btn.cx, p._drop_btn.cy)  # open dropdown
    # Tapping where buttons are should not trigger them
    nb = p._next_btn
    result = p.handle_tap(nb.cx, nb.cy)
    # Either None (inside popup but no action) or a dropdown item was hit
    assert result != "next"


# --- re-layout after open/close ---

def test_popup_recenters_when_dropdown_opens():
    p = _make_popup()
    y_closed = p._popup.y
    p.handle_tap(p._drop_btn.cx, p._drop_btn.cy)
    y_open = p._popup.y
    assert y_open < y_closed  # popup shifts up to stay centered


def test_popup_reverts_position_when_dropdown_closes():
    p = _make_popup()
    y_closed = p._popup.y
    p.handle_tap(p._drop_btn.cx, p._drop_btn.cy)  # open
    # Close by selecting an option
    p.handle_tap(p._drop_items[0].cx, p._drop_items[0].cy)
    assert p._popup.y == y_closed


# --- render with dropdown open ---

def test_render_with_dropdown_open():
    p = _make_popup()
    p.handle_tap(p._drop_btn.cx, p._drop_btn.cy)
    img = p.render()
    assert img.size == (SCREEN_W, SCREEN_H)
