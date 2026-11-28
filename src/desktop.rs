//! A desktop window standing in for the reMarkable screen (`--features desktop`).
//!
//! Shows the same 1404×1872 frames scaled to fit the window; a left click is a tap.

use std::io;
use std::time::{Duration, Instant};

use image::RgbImage;
use minifb::{MouseButton, MouseMode, Scale, ScaleMode, WindowOptions};

use crate::display::{Input, Refresh, Region, Screen, HEIGHT, WIDTH};

pub struct Window {
    win: minifb::Window,
    buf: Vec<u32>,
    mouse_was_down: bool,
}

impl Window {
    pub fn open() -> io::Result<Self> {
        let mut win = minifb::Window::new(
            "rmjcd — reMarkable slideshow (desktop)",
            WIDTH as usize,
            HEIGHT as usize,
            WindowOptions {
                resize: true,
                scale: Scale::FitScreen,
                scale_mode: ScaleMode::AspectRatioStretch,
                ..WindowOptions::default()
            },
        )
        .map_err(|e| io::Error::other(e.to_string()))?;
        win.set_target_fps(30);
        let buf = vec![0x00FF_FFFF; (WIDTH * HEIGHT) as usize];
        Ok(Self {
            win,
            buf,
            mouse_was_down: false,
        })
    }

    fn refresh(&mut self) {
        let _ = self
            .win
            .update_with_buffer(&self.buf, WIDTH as usize, HEIGHT as usize);
    }

    /// Window coordinates → screen pixels, undoing the aspect-ratio letterbox.
    fn to_screen(&self, (mx, my): (f32, f32)) -> Option<(i32, i32)> {
        let (ww, wh) = self.win.get_size();
        let scale = f32::min(ww as f32 / WIDTH as f32, wh as f32 / HEIGHT as f32);
        if scale <= 0.0 {
            return None;
        }
        let ox = (ww as f32 - WIDTH as f32 * scale) / 2.0;
        let oy = (wh as f32 - HEIGHT as f32 * scale) / 2.0;
        let x = ((mx - ox) / scale) as i32;
        let y = ((my - oy) / scale) as i32;
        ((0..WIDTH as i32).contains(&x) && (0..HEIGHT as i32).contains(&y)).then_some((x, y))
    }
}

impl Screen for Window {
    fn present(&mut self, img: &RgbImage, _: Refresh, _: Region) {
        for (dst, px) in self.buf.iter_mut().zip(img.pixels()) {
            *dst = (u32::from(px[0]) << 16) | (u32::from(px[1]) << 8) | u32::from(px[2]);
        }
        self.refresh();
    }

    fn wait_input(&mut self, timeout: Duration) -> Input {
        let end = Instant::now() + timeout;
        loop {
            if !self.win.is_open() {
                return Input::Closed;
            }
            self.refresh(); // pumps window events; paced by the target FPS
            let down = self.win.get_mouse_down(MouseButton::Left);
            let pressed = down && !self.mouse_was_down;
            self.mouse_was_down = down;
            if pressed {
                if let Some(p) = self
                    .win
                    .get_unscaled_mouse_pos(MouseMode::Discard)
                    .and_then(|m| self.to_screen(m))
                {
                    return Input::Taps(vec![p]);
                }
            }
            if Instant::now() >= end {
                return Input::Taps(Vec::new());
            }
        }
    }
}
