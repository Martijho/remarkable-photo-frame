//! Popup overlay UI for the reMarkable 2 (1404×1872, e-ink).
//!
//! The popup is a full-screen RGBA image with a centered dialog; transparent
//! pixels leave the background image visible. It has three views:
//!
//! ```text
//!   Main                          Choose source / folder browser
//!   ┌──────── Options ────────┐   ┌──── jotta (Archive): Photos ────┐
//!   │ Source: [jotta: Remark…]│   │ ↑  Up                           │
//!   │ Every:  [1 hour ▼]      │   │ 2023/                           │
//!   │ [Next Image] [Close App]│   │ 2024/                           │
//!   └─────────────────────────┘   │ [◀ Prev]   1/3   [Next ▶]       │
//!                                 │ [Use this folder]   [Back]      │
//!                                 └─────────────────────────────────┘
//! ```
//!
//! The popup never talks to rclone itself: when it needs a listing it returns
//! [`TapResult::LoadRemotes`] / [`TapResult::LoadDirs`], and the caller fetches
//! and hands the result back via [`Popup::set_remotes`] / [`Popup::set_dirs`].

use std::sync::OnceLock;

use ab_glyph::{Font, FontArc, PxScale, PxScaleFont, ScaleFont};
use image::{RgbImage, Rgba, RgbaImage};

use crate::display::{HEIGHT as SCREEN_H, WIDTH as SCREEN_W};
use crate::rclone::{self, Source};

const SW: i32 = SCREEN_W as i32;
const SH: i32 = SCREEN_H as i32;

// --- main view geometry ---
pub const POPUP_W: i32 = 800;
pub const POPUP_X: i32 = (SW - POPUP_W) / 2;
const TITLE_H: i32 = 64;
const ROW_H: i32 = 80;
const DROP_ITEM_H: i32 = 50;
const SEP_H: i32 = 8;
const BTN_H: i32 = 100;
const PAD: i32 = 24;

/// Choices for how often the photo changes, in minutes.
pub const INTERVAL_OPTIONS: [u32; 7] = [15, 30, 60, 120, 180, 240, DAY_MINUTES];
/// Once a day (at the end of the quiet hours, or at midnight without them).
pub const DAY_MINUTES: u32 = 24 * 60;
const DROP_H: i32 = INTERVAL_OPTIONS.len() as i32 * DROP_ITEM_H;
const BASE_H: i32 = TITLE_H + 2 * ROW_H + SEP_H + BTN_H + PAD;
const OPEN_H: i32 = BASE_H + DROP_H;

// --- list view geometry ---
const LIST_W: i32 = 1000;
const LIST_X: i32 = (SW - LIST_W) / 2;
const LIST_ROW_H: i32 = 72;
pub const LIST_ROWS: usize = 12;
const NAV_H: i32 = 90;
const GAP: i32 = 10;
const LIST_H: i32 = TITLE_H + LIST_ROWS as i32 * LIST_ROW_H + GAP + NAV_H + GAP + BTN_H + 16;
const LIST_Y: i32 = (SH - LIST_H) / 2;

const TRANSPARENT: Rgba<u8> = Rgba([0, 0, 0, 0]);
const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);
const BLACK: Rgba<u8> = Rgba([0, 0, 0, 255]);
const GRAY_DARK: Rgba<u8> = Rgba([110, 110, 110, 255]);
const GRAY_LIGHT: Rgba<u8> = Rgba([230, 230, 230, 255]);
const GRAY_MED: Rgba<u8> = Rgba([190, 190, 190, 255]);
const SHADOW: Rgba<u8> = Rgba([60, 60, 60, 160]);
const BORDER: Rgba<u8> = Rgba([50, 50, 50, 255]);

const UP_LABEL: &str = "↑  Up";

static FONT_BYTES: &[u8] = include_bytes!("../assets/DejaVuSans.ttf");

fn font() -> &'static FontArc {
    static FONT: OnceLock<FontArc> = OnceLock::new();
    FONT.get_or_init(|| FontArc::try_from_slice(FONT_BYTES).expect("embedded font is valid"))
}

/// `15 min`, `1 hour`, `3 hours`, `1 day`.
pub fn interval_label(minutes: u32) -> String {
    match minutes {
        DAY_MINUTES => "1 day".into(),
        60 => "1 hour".into(),
        m if m % 60 == 0 => format!("{} hours", m / 60),
        m => format!("{m} min"),
    }
}

/// Hidden tap zones along the left/right edges while no popup is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Previous,
    Next,
}

/// The leftmost/rightmost 10% of the screen go back/forward.
pub fn edge_zone(x: i32) -> Option<Edge> {
    if x < SW / 10 {
        Some(Edge::Previous)
    } else if x >= SW - SW / 10 {
        Some(Edge::Next)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, px: i32, py: i32) -> bool {
        self.x <= px && px < self.x + self.w && self.y <= py && py < self.y + self.h
    }
    fn x2(&self) -> i32 {
        self.x + self.w
    }
    fn y2(&self) -> i32 {
        self.y + self.h
    }
    pub fn cx(&self) -> i32 {
        self.x + self.w / 2
    }
    pub fn cy(&self) -> i32 {
        self.y + self.h / 2
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TapResult {
    /// Tap outside the popup: dismiss it.
    Outside,
    Next,
    Quit,
    /// A new photo interval was picked (minutes); re-render.
    IntervalChanged(u32),
    /// Internal state changed or nothing hit; re-render.
    Redraw,
    /// Fetch the remote list, then call [`Popup::set_remotes`].
    LoadRemotes,
    /// List folders in `remote:folder`, then call [`Popup::set_dirs`].
    LoadDirs {
        remote: String,
        folder: String,
    },
    /// The user picked a new image folder.
    SourceChanged(Source),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Status {
    Loading,
    Ready,
    Error(String),
}

#[derive(Debug, Clone)]
struct ListView {
    items: Vec<String>,
    page: usize,
    status: Status,
}

impl ListView {
    fn loading() -> Self {
        Self {
            items: Vec::new(),
            page: 0,
            status: Status::Loading,
        }
    }
    fn pages(&self) -> usize {
        self.items.len().div_ceil(LIST_ROWS).max(1)
    }
    fn visible(&self) -> impl Iterator<Item = (usize, &String)> {
        self.items
            .iter()
            .enumerate()
            .skip(self.page * LIST_ROWS)
            .take(LIST_ROWS)
    }
}

#[derive(Debug, Clone)]
enum View {
    Main {
        dropdown_open: bool,
    },
    Remotes(ListView),
    /// Browsing `remote:folder`; items start with the "Up" entry.
    Folders {
        remote: String,
        folder: String,
        list: ListView,
    },
}

struct ListLayout {
    title: Rect,
    rows: Vec<Rect>,
    prev: Rect,
    next: Rect,
    page_label: Rect,
    /// "Use this folder" (folders) — absent in the remote list.
    primary: Option<Rect>,
    back: Rect,
}

fn list_layout(with_primary: bool) -> ListLayout {
    let (x, y, w) = (LIST_X, LIST_Y, LIST_W);
    let rows_top = y + TITLE_H;
    let rows = (0..LIST_ROWS as i32)
        .map(|i| Rect::new(x + 10, rows_top + i * LIST_ROW_H, w - 20, LIST_ROW_H))
        .collect();
    let nav_y = rows_top + LIST_ROWS as i32 * LIST_ROW_H + GAP;
    let nav_w = 220;
    let act_y = nav_y + NAV_H + GAP;
    let half = (w - 30) / 2;
    let (primary, back) = if with_primary {
        (
            Some(Rect::new(x + 10, act_y, half, BTN_H)),
            Rect::new(x + 20 + half, act_y, half, BTN_H),
        )
    } else {
        (None, Rect::new(x + 20 + half, act_y, half, BTN_H))
    };
    ListLayout {
        title: Rect::new(x, y, w, TITLE_H),
        rows,
        prev: Rect::new(x + 10, nav_y, nav_w, NAV_H),
        next: Rect::new(x + w - 10 - nav_w, nav_y, nav_w, NAV_H),
        page_label: Rect::new(x + 10 + nav_w, nav_y, w - 20 - 2 * nav_w, NAV_H),
        primary,
        back,
    }
}

struct MainLayout {
    popup: Rect,
    title: Rect,
    source_btn: Rect,
    drop_btn: Rect,
    drop_items: Vec<Rect>,
    next_btn: Rect,
    close_btn: Rect,
}

fn main_layout(dropdown_open: bool) -> MainLayout {
    let (x, w) = (POPUP_X, POPUP_W);
    let h = if dropdown_open { OPEN_H } else { BASE_H };
    let y = (SH - h) / 2;

    let source_mid = y + TITLE_H + ROW_H / 2;
    let sleep_mid = source_mid + ROW_H;
    let db_x = x + 170;
    let db_w = 280;
    let drop_top = y + TITLE_H + 2 * ROW_H;
    let drop_items = if dropdown_open {
        (0..INTERVAL_OPTIONS.len() as i32)
            .map(|i| Rect::new(db_x, drop_top + i * DROP_ITEM_H, db_w, DROP_ITEM_H))
            .collect()
    } else {
        Vec::new()
    };
    let btn_y = drop_top + if dropdown_open { DROP_H } else { 0 } + SEP_H;
    let half = (w - 30) / 2;
    MainLayout {
        popup: Rect::new(x, y, w, h),
        title: Rect::new(x, y, w, TITLE_H),
        source_btn: Rect::new(db_x, source_mid - 26, w - 170 - 20, 52),
        drop_btn: Rect::new(db_x, sleep_mid - 26, db_w, 52),
        drop_items,
        next_btn: Rect::new(x + 10, btn_y, half, BTN_H),
        close_btn: Rect::new(x + 20 + half, btn_y, half, BTN_H),
    }
}

fn list_popup_rect() -> Rect {
    Rect::new(LIST_X, LIST_Y, LIST_W, LIST_H)
}

pub struct Popup {
    pub interval_minutes: u32,
    pub source: Source,
    view: View,
    remotes_cache: Option<Vec<String>>,
}

impl Popup {
    pub fn new(interval_minutes: u32, source: Source) -> Self {
        Self {
            interval_minutes,
            source,
            view: View::Main {
                dropdown_open: false,
            },
            remotes_cache: None,
        }
    }

    /// Hand back the result of [`TapResult::LoadRemotes`].
    pub fn set_remotes(&mut self, result: Result<Vec<String>, String>) {
        if let View::Remotes(list) = &mut self.view {
            match result {
                Ok(remotes) if remotes.is_empty() => {
                    list.status = Status::Error("No rclone remotes. Run `rclone config`.".into())
                }
                Ok(remotes) => {
                    self.remotes_cache = Some(remotes.clone());
                    list.items = remotes;
                    list.status = Status::Ready;
                }
                Err(e) => list.status = Status::Error(e),
            }
        }
    }

    /// Hand back the result of [`TapResult::LoadDirs`].
    pub fn set_dirs(&mut self, remote: &str, folder: &str, result: Result<Vec<String>, String>) {
        if let View::Folders {
            remote: r,
            folder: f,
            list,
        } = &mut self.view
        {
            if r != remote || f != folder {
                return; // stale result
            }
            match result {
                Ok(dirs) => {
                    list.items = std::iter::once(UP_LABEL.to_string())
                        .chain(dirs.into_iter().map(|d| format!("{d}/")))
                        .collect();
                    list.status = Status::Ready;
                }
                Err(e) => {
                    list.items = vec![UP_LABEL.to_string()];
                    list.status = Status::Error(e);
                }
            }
        }
    }

    fn open_folder(&mut self, remote: String, folder: String) -> TapResult {
        self.view = View::Folders {
            remote: remote.clone(),
            folder: folder.clone(),
            list: ListView::loading(),
        };
        TapResult::LoadDirs { remote, folder }
    }

    fn open_remotes(&mut self) -> TapResult {
        match &self.remotes_cache {
            Some(r) => {
                self.view = View::Remotes(ListView {
                    items: r.clone(),
                    page: 0,
                    status: Status::Ready,
                });
                TapResult::Redraw
            }
            None => {
                self.view = View::Remotes(ListView::loading());
                TapResult::LoadRemotes
            }
        }
    }

    pub fn handle_tap(&mut self, x: i32, y: i32) -> TapResult {
        match self.view.clone() {
            View::Main { dropdown_open } => self.tap_main(dropdown_open, x, y),
            View::Remotes(list) => self.tap_list(None, list, x, y),
            View::Folders {
                remote,
                folder,
                list,
            } => self.tap_list(Some((remote, folder)), list, x, y),
        }
    }

    fn tap_main(&mut self, dropdown_open: bool, x: i32, y: i32) -> TapResult {
        let l = main_layout(dropdown_open);
        if !l.popup.contains(x, y) {
            return TapResult::Outside;
        }
        if let Some(i) = l.drop_items.iter().position(|r| r.contains(x, y)) {
            self.interval_minutes = INTERVAL_OPTIONS[i];
            self.view = View::Main {
                dropdown_open: false,
            };
            return TapResult::IntervalChanged(self.interval_minutes);
        }
        if l.drop_btn.contains(x, y) {
            self.view = View::Main {
                dropdown_open: !dropdown_open,
            };
            return TapResult::Redraw;
        }
        if dropdown_open {
            // Everything below is hidden behind the open dropdown.
            return TapResult::Redraw;
        }
        if l.source_btn.contains(x, y) {
            return self.open_remotes();
        }
        if l.next_btn.contains(x, y) {
            return TapResult::Next;
        }
        if l.close_btn.contains(x, y) {
            return TapResult::Quit;
        }
        TapResult::Redraw
    }

    fn tap_list(
        &mut self,
        browsing: Option<(String, String)>,
        mut list: ListView,
        x: i32,
        y: i32,
    ) -> TapResult {
        if !list_popup_rect().contains(x, y) {
            return TapResult::Outside;
        }
        let l = list_layout(browsing.is_some());
        if l.back.contains(x, y) {
            return match browsing {
                Some(_) => self.open_remotes(),
                None => {
                    self.view = View::Main {
                        dropdown_open: false,
                    };
                    TapResult::Redraw
                }
            };
        }
        if list.status == Status::Loading {
            return TapResult::Redraw;
        }
        if l.prev.contains(x, y) || l.next.contains(x, y) {
            let forward = l.next.contains(x, y);
            list.page = if forward {
                (list.page + 1).min(list.pages() - 1)
            } else {
                list.page.saturating_sub(1)
            };
            self.set_list(list);
            return TapResult::Redraw;
        }
        if let (Some(p), Some((remote, folder))) = (l.primary, &browsing) {
            if p.contains(x, y) {
                return TapResult::SourceChanged(Source {
                    remote: remote.clone(),
                    folder: folder.clone(),
                });
            }
        }
        let Some(row) = l.rows.iter().position(|r| r.contains(x, y)) else {
            return TapResult::Redraw;
        };
        let Some(item) = list.items.get(list.page * LIST_ROWS + row).cloned() else {
            return TapResult::Redraw;
        };
        match browsing {
            None => self.open_folder(item, String::new()),
            Some((remote, folder)) if item == UP_LABEL => match rclone::parent(&folder) {
                Some(p) => self.open_folder(remote, p),
                None => self.open_remotes(),
            },
            Some((remote, folder)) => {
                let next = rclone::child(&folder, &item);
                self.open_folder(remote, next)
            }
        }
    }

    fn set_list(&mut self, list: ListView) {
        match &mut self.view {
            View::Remotes(l) => *l = list,
            View::Folders { list: l, .. } => *l = list,
            View::Main { .. } => {}
        }
    }

    /// A full-screen RGBA image with the popup drawn on a transparent background.
    pub fn render(&self) -> RgbaImage {
        let mut img = RgbaImage::from_pixel(SCREEN_W, SCREEN_H, TRANSPARENT);
        match &self.view {
            View::Main { dropdown_open } => self.render_main(&mut img, *dropdown_open),
            View::Remotes(list) => render_list(&mut img, "Choose source", list, false),
            View::Folders {
                remote,
                folder,
                list,
            } => {
                let title = Source {
                    remote: remote.clone(),
                    folder: folder.clone(),
                }
                .label();
                render_list(&mut img, &title, list, true);
            }
        }
        img
    }

    fn render_main(&self, c: &mut RgbaImage, dropdown_open: bool) {
        let l = main_layout(dropdown_open);
        let p = l.popup;
        frame(c, p);

        let t = l.title;
        fill(c, t.x, t.y, t.x2(), t.y2(), GRAY_LIGHT);
        hline(c, t.x, t.x2(), t.y2(), 2, BORDER);
        text(c, t.cx(), t.cy(), "Options", 38.0, Anchor::Middle);

        // Source row
        let sb = l.source_btn;
        text(c, p.x + 20, sb.cy(), "Source:", 30.0, Anchor::Left);
        rect(c, sb, GRAY_LIGHT, BORDER, 2);
        let label = fit_text(&format!("{}  ›", self.source.label()), 26.0, sb.w - 24);
        text(c, sb.x + 12, sb.cy(), &label, 26.0, Anchor::Left);

        // Interval row
        let db = l.drop_btn;
        text(c, p.x + 20, db.cy(), "Every:", 30.0, Anchor::Left);
        rect(
            c,
            db,
            if dropdown_open { GRAY_MED } else { GRAY_LIGHT },
            BORDER,
            2,
        );
        let arrow = if dropdown_open { "▲" } else { "▼" };
        let label = format!("{}  {arrow}", interval_label(self.interval_minutes));
        text(c, db.cx(), db.cy(), &label, 30.0, Anchor::Middle);

        let mut sep_y = p.y + TITLE_H + 2 * ROW_H;
        for (r, &opt) in l.drop_items.iter().zip(INTERVAL_OPTIONS.iter()) {
            let selected = opt == self.interval_minutes;
            rect(c, *r, if selected { GRAY_MED } else { WHITE }, GRAY_MED, 1);
            let check = if selected { "✓  " } else { "    " };
            let label = format!("{check}{}", interval_label(opt));
            text(c, r.x + 16, r.cy(), &label, 26.0, Anchor::Left);
            sep_y = r.y2();
        }
        hline(c, p.x, p.x2(), sep_y, 1, GRAY_MED);

        for (btn, label) in [(l.next_btn, "Next Image"), (l.close_btn, "Close App")] {
            button(c, btn, label, true);
        }
    }
}

fn render_list(c: &mut RgbaImage, title: &str, list: &ListView, folders: bool) {
    let p = list_popup_rect();
    frame(c, p);
    let l = list_layout(folders);

    let t = l.title;
    fill(c, t.x, t.y, t.x2(), t.y2(), GRAY_LIGHT);
    hline(c, t.x, t.x2(), t.y2(), 2, BORDER);
    let title = fit_text(title, 34.0, t.w - 40);
    text(c, t.cx(), t.cy(), &title, 34.0, Anchor::Middle);

    match &list.status {
        Status::Loading => {
            let r = l.rows[0];
            text(c, r.x + 16, r.cy(), "Loading…", 30.0, Anchor::Left);
        }
        Status::Error(_) | Status::Ready => {
            let mut used = 0;
            for (row, (_, item)) in l.rows.iter().zip(list.visible()) {
                hline(c, row.x, row.x2(), row.y2(), 1, GRAY_MED);
                let label = if folders {
                    item.clone()
                } else {
                    rclone::remote_label(item)
                };
                let label = fit_text(&label, 30.0, row.w - 32);
                text(c, row.x + 16, row.cy(), &label, 30.0, Anchor::Left);
                used += 1;
            }
            if let Status::Error(e) = &list.status {
                let r = l.rows[used.min(LIST_ROWS - 1)];
                let msg = fit_text(&format!("Error: {e}"), 26.0, r.w - 32);
                text(c, r.x + 16, r.cy(), &msg, 26.0, Anchor::Left);
            } else if folders && list.items.len() == 1 {
                let r = l.rows[1];
                text_color(
                    c,
                    r.x + 16,
                    r.cy(),
                    "(no subfolders)",
                    26.0,
                    Anchor::Left,
                    GRAY_DARK,
                );
            }
        }
    }

    let pages = list.pages();
    button(c, l.prev, "◀ Prev", list.page > 0);
    button(c, l.next, "Next ▶", list.page + 1 < pages);
    let pl = l.page_label;
    text(
        c,
        pl.cx(),
        pl.cy(),
        &format!("{} / {pages}", list.page + 1),
        28.0,
        Anchor::Middle,
    );
    if let Some(pr) = l.primary {
        button(c, pr, "Use this folder", list.status != Status::Loading);
    }
    button(c, l.back, "Back", true);
}

/// A white full-screen image with centered text lines (status messages).
pub fn message_screen(msg: &str) -> RgbImage {
    let mut img = RgbaImage::from_pixel(SCREEN_W, SCREEN_H, WHITE);
    let lines: Vec<&str> = msg.lines().collect();
    let line_h = 56;
    let top = SH / 2 - (lines.len() as i32 * line_h) / 2;
    for (i, line) in lines.iter().enumerate() {
        let line = fit_text(line, 34.0, SW - 120);
        text(
            &mut img,
            SW / 2,
            top + i as i32 * line_h + line_h / 2,
            &line,
            34.0,
            Anchor::Middle,
        );
    }
    image::DynamicImage::ImageRgba8(img).into_rgb8()
}

/// Where the busy indicator sits: a circle in the top-right corner.
pub const BUSY_CX: i32 = SW - 72;
pub const BUSY_CY: i32 = 72;
pub const BUSY_R: i32 = 44;

/// Draw the busy indicator: a white disc with a dark outline and a
/// three-quarter ring (a "loading" spinner, frozen — e-ink can't animate).
pub fn draw_busy(img: &mut RgbImage) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let ring = (BUSY_R - 22) as f32..=(BUSY_R - 10) as f32;
    for y in (BUSY_CY - BUSY_R).max(0)..=(BUSY_CY + BUSY_R).min(h - 1) {
        for x in (BUSY_CX - BUSY_R).max(0)..=(BUSY_CX + BUSY_R).min(w - 1) {
            let (dx, dy) = (x - BUSY_CX, y - BUSY_CY);
            let d = ((dx * dx + dy * dy) as f32).sqrt();
            if d > BUSY_R as f32 {
                continue;
            }
            let outline = d > (BUSY_R - 3) as f32;
            // Leave a gap in the top-right quarter of the ring.
            let spinner = ring.contains(&d) && !(dx > 0 && dy < 0);
            let v = if outline || spinner { 0 } else { 255 };
            img.put_pixel(x as u32, y as u32, image::Rgb([v, v, v]));
        }
    }
}

// --- drawing primitives (inclusive coordinates, like Pillow's ImageDraw) ---

fn fill(img: &mut RgbaImage, x0: i32, y0: i32, x1: i32, y1: i32, color: Rgba<u8>) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    for y in y0.max(0)..=y1.min(h - 1) {
        for x in x0.max(0)..=x1.min(w - 1) {
            img.put_pixel(x as u32, y as u32, color);
        }
    }
}

/// Filled rectangle with an outline `width` px wide drawn on the inside.
fn rect(img: &mut RgbaImage, r: Rect, fill_c: Rgba<u8>, outline: Rgba<u8>, width: i32) {
    let (x0, y0, x1, y1) = (r.x, r.y, r.x2(), r.y2());
    fill(img, x0, y0, x1, y1, outline);
    fill(img, x0 + width, y0 + width, x1 - width, y1 - width, fill_c);
}

fn hline(img: &mut RgbaImage, x0: i32, x1: i32, y: i32, width: i32, color: Rgba<u8>) {
    let top = y - (width - 1) / 2;
    fill(img, x0, top, x1, top + width - 1, color);
}

/// Drop shadow plus white popup body.
fn frame(c: &mut RgbaImage, p: Rect) {
    fill(c, p.x + 7, p.y + 7, p.x2() + 7, p.y2() + 7, SHADOW);
    rect(c, p, WHITE, BORDER, 3);
}

fn button(c: &mut RgbaImage, r: Rect, label: &str, enabled: bool) {
    if enabled {
        rect(c, r, GRAY_LIGHT, BORDER, 2);
        text(c, r.cx(), r.cy(), label, 30.0, Anchor::Middle);
    } else {
        rect(c, r, WHITE, GRAY_MED, 2);
        text_color(c, r.cx(), r.cy(), label, 30.0, Anchor::Middle, GRAY_MED);
    }
}

#[derive(Clone, Copy)]
enum Anchor {
    /// Text starts at x.
    Left,
    /// Text is centered on x.
    Middle,
}

fn scaled_font(size_px: f32) -> PxScaleFont<&'static FontArc> {
    let font = font();
    // Pillow sizes fonts by em height; ab_glyph's PxScale is ascent−descent.
    let em = font.units_per_em().unwrap_or(2048.0);
    font.as_scaled(PxScale::from(size_px * font.height_unscaled() / em))
}

fn text_width(s: &str, size_px: f32) -> f32 {
    let sf = scaled_font(size_px);
    let mut w = 0.0;
    let mut prev = None;
    for ch in s.chars() {
        let id = sf.glyph_id(ch);
        if let Some(p) = prev {
            w += sf.kern(p, id);
        }
        w += sf.h_advance(id);
        prev = Some(id);
    }
    w
}

/// Truncate `s` with "…" so it fits in `max_w` pixels.
fn fit_text(s: &str, size_px: f32, max_w: i32) -> String {
    if text_width(s, size_px) <= max_w as f32 {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut n = chars.len();
    while n > 0 {
        n -= 1;
        let t: String = chars[..n].iter().collect::<String>() + "…";
        if text_width(&t, size_px) <= max_w as f32 {
            return t;
        }
    }
    "…".to_string()
}

fn text(img: &mut RgbaImage, x: i32, cy: i32, s: &str, size_px: f32, anchor: Anchor) {
    text_color(img, x, cy, s, size_px, anchor, BLACK);
}

/// Draw text vertically centered on `cy` (Pillow's "m" vertical anchor).
fn text_color(
    img: &mut RgbaImage,
    x: i32,
    cy: i32,
    s: &str,
    size_px: f32,
    anchor: Anchor,
    color: Rgba<u8>,
) {
    let font = font();
    let sf = scaled_font(size_px);
    let left = match anchor {
        Anchor::Left => x as f32,
        Anchor::Middle => x as f32 - text_width(s, size_px) / 2.0,
    };
    let baseline = cy as f32 + (sf.ascent() + sf.descent()) / 2.0;

    let mut caret = 0.0f32;
    let mut prev = None;
    for ch in s.chars() {
        let id = sf.glyph_id(ch);
        if let Some(p) = prev {
            caret += sf.kern(p, id);
        }
        let glyph = id.with_scale_and_position(sf.scale(), ab_glyph::point(left + caret, baseline));
        caret += sf.h_advance(id);
        prev = Some(id);
        let Some(outline) = font.outline_glyph(glyph) else {
            continue;
        };
        let bounds = outline.px_bounds();
        outline.draw(|px, py, coverage| {
            let ix = bounds.min.x as i32 + px as i32;
            let iy = bounds.min.y as i32 + py as i32;
            if ix < 0 || iy < 0 || ix >= img.width() as i32 || iy >= img.height() as i32 {
                return;
            }
            let dst = img.get_pixel_mut(ix as u32, iy as u32);
            let a = coverage.clamp(0.0, 1.0);
            for c in 0..3 {
                dst[c] = (f32::from(dst[c]) * (1.0 - a) + f32::from(color[c]) * a).round() as u8;
            }
            dst[3] = dst[3].max((a * 255.0).round() as u8);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src() -> Source {
        Source {
            remote: "jotta,mountpoint=Archive".into(),
            folder: "Remarkable".into(),
        }
    }

    fn popup() -> Popup {
        Popup::new(10, src())
    }

    fn tap(p: &mut Popup, r: Rect) -> TapResult {
        p.handle_tap(r.cx(), r.cy())
    }

    fn open_dropdown(p: &mut Popup) {
        tap(p, main_layout(false).drop_btn);
    }

    #[test]
    fn render_size_and_transparency() {
        let img = popup().render();
        assert_eq!(img.dimensions(), (SCREEN_W, SCREEN_H));
        assert_eq!(img.get_pixel(0, 0)[3], 0);
        let p = main_layout(false).popup;
        assert_eq!(img.get_pixel(p.cx() as u32, (p.y + 5) as u32)[3], 255);
    }

    #[test]
    fn render_draws_title_text() {
        let img = popup().render();
        let t = main_layout(false).title;
        let dark = (t.x..t.x2())
            .flat_map(|x| (t.y..t.y2()).map(move |y| (x, y)))
            .filter(|&(x, y)| img.get_pixel(x as u32, y as u32)[0] < 100)
            .count();
        assert!(
            dark > 100,
            "expected rendered title text, found {dark} dark px"
        );
    }

    #[test]
    fn main_buttons() {
        let mut p = popup();
        let l = main_layout(false);
        assert_eq!(p.handle_tap(0, 0), TapResult::Outside);
        assert_eq!(tap(&mut p, l.next_btn), TapResult::Next);
        assert_eq!(tap(&mut p, l.close_btn), TapResult::Quit);
    }

    #[test]
    fn interval_dropdown() {
        for (i, &opt) in INTERVAL_OPTIONS.iter().enumerate() {
            let mut p = popup();
            open_dropdown(&mut p);
            let item = main_layout(true).drop_items[i];
            assert_eq!(tap(&mut p, item), TapResult::IntervalChanged(opt));
            assert_eq!(p.interval_minutes, opt);
        }
    }

    #[test]
    fn dropdown_blocks_buttons_and_recenters() {
        let mut p = popup();
        open_dropdown(&mut p);
        assert!(main_layout(true).popup.y < main_layout(false).popup.y);
        assert_ne!(tap(&mut p, main_layout(false).next_btn), TapResult::Next);
        p.render();
    }

    fn remotes() -> Vec<String> {
        vec!["jotta,mountpoint=Archive".into(), "gdrive".into()]
    }

    #[test]
    fn source_browse_flow() {
        let mut p = popup();
        assert_eq!(
            tap(&mut p, main_layout(false).source_btn),
            TapResult::LoadRemotes
        );
        p.render(); // loading state
        p.set_remotes(Ok(remotes()));
        let l = list_layout(false);

        // Pick gdrive → lists its root.
        let r = tap(&mut p, l.rows[1]);
        assert_eq!(
            r,
            TapResult::LoadDirs {
                remote: "gdrive".into(),
                folder: "".into()
            }
        );
        p.set_dirs("gdrive", "", Ok(vec!["Photos".into(), "Docs".into()]));
        let l = list_layout(true);

        // Rows: Up, Photos/, Docs/ → enter Photos.
        let r = tap(&mut p, l.rows[1]);
        assert_eq!(
            r,
            TapResult::LoadDirs {
                remote: "gdrive".into(),
                folder: "Photos".into()
            }
        );
        p.set_dirs("gdrive", "Photos", Ok(vec![]));
        p.render();

        // Use this folder.
        assert_eq!(
            tap(&mut p, l.primary.unwrap()),
            TapResult::SourceChanged(Source {
                remote: "gdrive".into(),
                folder: "Photos".into()
            })
        );

        // Up → parent; Up at root → cached remote list (no reload).
        assert_eq!(
            tap(&mut p, l.rows[0]),
            TapResult::LoadDirs {
                remote: "gdrive".into(),
                folder: "".into()
            }
        );
        p.set_dirs("gdrive", "", Ok(vec![]));
        assert_eq!(tap(&mut p, l.rows[0]), TapResult::Redraw);
        assert!(matches!(p.view, View::Remotes(_)));

        // Back from remotes → main.
        tap(&mut p, list_layout(false).back);
        assert!(matches!(p.view, View::Main { .. }));
    }

    #[test]
    fn paging() {
        let mut p = popup();
        tap(&mut p, main_layout(false).source_btn);
        let many: Vec<String> = (0..30).map(|i| format!("r{i}")).collect();
        p.set_remotes(Ok(many));
        let l = list_layout(false);
        tap(&mut p, l.next);
        tap(&mut p, l.next);
        tap(&mut p, l.next); // clamps at last page
        assert_eq!(
            tap(&mut p, l.rows[0]),
            TapResult::LoadDirs {
                remote: "r24".into(),
                folder: "".into()
            }
        );
    }

    #[test]
    fn errors_and_stale_results() {
        let mut p = popup();
        tap(&mut p, main_layout(false).source_btn);
        p.set_remotes(Err("rclone is not installed".into()));
        p.render();
        // Taps on empty rows do nothing.
        assert_eq!(tap(&mut p, list_layout(false).rows[0]), TapResult::Redraw);

        let mut p = popup();
        tap(&mut p, main_layout(false).source_btn);
        p.set_remotes(Ok(remotes()));
        tap(&mut p, list_layout(false).rows[1]);
        p.set_dirs("other", "", Ok(vec!["X".into()])); // stale: ignored
        if let View::Folders { list, .. } = &p.view {
            assert_eq!(list.status, Status::Loading);
        } else {
            panic!("expected folder view");
        }
    }

    #[test]
    fn edge_zones() {
        assert_eq!(edge_zone(0), Some(Edge::Previous));
        assert_eq!(edge_zone(139), Some(Edge::Previous));
        assert_eq!(edge_zone(140), None);
        assert_eq!(edge_zone(SW / 2), None);
        assert_eq!(edge_zone(SW - 141), None);
        assert_eq!(edge_zone(SW - 140), Some(Edge::Next));
        assert_eq!(edge_zone(SW - 1), Some(Edge::Next));
    }

    #[test]
    fn interval_labels() {
        assert_eq!(interval_label(15), "15 min");
        assert_eq!(interval_label(60), "1 hour");
        assert_eq!(interval_label(180), "3 hours");
        assert_eq!(interval_label(90), "90 min");
        assert_eq!(interval_label(DAY_MINUTES), "1 day");
    }

    #[test]
    fn truncates_long_text() {
        let long = "a".repeat(500);
        let t = fit_text(&long, 30.0, 300);
        assert!(t.ends_with('…'));
        assert!(text_width(&t, 30.0) <= 300.0);
        assert_eq!(fit_text("short", 30.0, 300), "short");
    }

    #[test]
    fn busy_indicator_stays_in_its_corner() {
        let white = RgbImage::from_pixel(SCREEN_W, SCREEN_H, image::Rgb([255; 3]));
        let mut img = white.clone();
        draw_busy(&mut img);
        let r = crate::display::changed_region(&white, &img).unwrap();
        assert!(r.x as i32 >= BUSY_CX - BUSY_R && r.x + r.w <= SCREEN_W);
        assert!(r.y as i32 >= BUSY_CY - BUSY_R && (r.y + r.h) as i32 <= BUSY_CY + BUSY_R + 1);
        // Never under the popup.
        assert!(r.y as i32 + (r.h as i32) < LIST_Y);
    }

    #[test]
    fn message_screen_is_full_size() {
        let img = message_screen("No images\nTap for options");
        assert_eq!(img.dimensions(), (SCREEN_W, SCREEN_H));
    }
}

/// `RMJCD_SNAPSHOT_DIR=/some/dir cargo test snapshots -- --ignored` writes PNGs
/// of each popup view, for eyeballing layout changes.
#[cfg(test)]
mod snapshots {
    use super::*;

    #[test]
    #[ignore]
    fn snapshots() {
        let dir = std::path::PathBuf::from(
            std::env::var("RMJCD_SNAPSHOT_DIR").expect("set RMJCD_SNAPSHOT_DIR"),
        );
        let bg = RgbImage::from_pixel(SCREEN_W, SCREEN_H, image::Rgb([120, 140, 160]));
        let save = |name: &str, p: &Popup| {
            crate::display::composite(&bg, &p.render())
                .save(dir.join(format!("{name}.png")))
                .unwrap();
        };
        let src = Source {
            remote: "jotta,mountpoint=Archive".into(),
            folder: "Remarkable".into(),
        };
        let mut p = Popup::new(10, src);
        save("1-main", &p);
        p.handle_tap(
            main_layout(false).drop_btn.cx(),
            main_layout(false).drop_btn.cy(),
        );
        save("2-dropdown", &p);
        let mut p = Popup::new(10, p.source.clone());
        let sb = main_layout(false).source_btn;
        p.handle_tap(sb.cx(), sb.cy());
        save("3-loading", &p);
        p.set_remotes(Ok(vec![
            "jotta,mountpoint=Archive".into(),
            "jotta,mountpoint=Sync".into(),
            "jotta,mountpoint=Shared".into(),
            "gdrive".into(),
        ]));
        save("4-remotes", &p);
        let r = list_layout(false).rows[0];
        p.handle_tap(r.cx(), r.cy());
        let mut dirs: Vec<String> = (2010..2026).map(|y| format!("Photos {y}")).collect();
        dirs.push("Remarkable".into());
        p.set_dirs("jotta,mountpoint=Archive", "", Ok(dirs));
        save("5-folders", &p);
        crate::display::composite(&bg, &RgbaImage::new(SCREEN_W, SCREEN_H));
        message_screen(
            "No images in\njotta (Archive): Empty\n\nTap the screen to change the source.",
        )
        .save(dir.join("6-message.png"))
        .unwrap();
        let mut busy = bg.clone();
        draw_busy(&mut busy);
        imageops_crop(&busy).save(dir.join("7-busy.png")).unwrap();
    }

    /// The top-right corner, where the busy indicator is.
    fn imageops_crop(img: &RgbImage) -> RgbImage {
        image::imageops::crop_imm(img, SCREEN_W - 200, 0, 200, 200).to_image()
    }
}
