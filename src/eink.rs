//! Prepare photos for the e-ink panel: grayscale, contrast stretch and
//! Floyd–Steinberg dithering down to the panel's gray levels.
//!
//! The rM2 shows roughly 16 gray levels. Sending smooth 8-bit gradients (skies,
//! skin) lets the driver round them to the nearest level, which shows up as
//! bands. Error-diffusion dithering spreads that rounding error to neighbouring
//! pixels instead, so gradients come out as fine grain.

use image::{Rgb, RgbImage};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// Dither to `levels` grays; off = plain grayscale.
    pub dither: bool,
    /// Gray levels to dither to (2–256).
    pub levels: u16,
    /// Stretch the darkest/brightest 1% to black/white.
    pub auto_contrast: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            dither: true,
            levels: 16,
            auto_contrast: true,
        }
    }
}

/// Rec. 601 luma, 0–255.
fn luma(p: &Rgb<u8>) -> f32 {
    0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])
}

/// Brightness values at the `lo`/`hi` fractions of the histogram.
fn percentiles(gray: &[f32], lo: f64, hi: f64) -> (f32, f32) {
    let mut hist = [0u64; 256];
    for &v in gray {
        hist[v.clamp(0.0, 255.0) as usize] += 1;
    }
    let total = gray.len() as f64;
    let find = |frac: f64| {
        let target = (total * frac) as u64;
        let mut acc = 0;
        for (i, &n) in hist.iter().enumerate() {
            acc += n;
            if acc > target {
                return i as f32;
            }
        }
        255.0
    };
    (find(lo), find(hi))
}

/// Nearest of `levels` evenly spaced grays.
fn quantize(v: f32, levels: u16) -> f32 {
    let steps = f32::from(levels.clamp(2, 256) - 1);
    ((v / 255.0 * steps).round() / steps * 255.0).clamp(0.0, 255.0)
}

/// Convert a frame for the e-ink panel. Output is gray (r = g = b).
pub fn process(img: &RgbImage, opts: Options) -> RgbImage {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let mut gray: Vec<f32> = img.pixels().map(luma).collect();

    if opts.auto_contrast {
        let (lo, hi) = percentiles(&gray, 0.01, 0.99);
        // Leave images that already span the range (or are flat) alone.
        if hi - lo > 16.0 && (lo > 0.0 || hi < 255.0) {
            let scale = 255.0 / (hi - lo);
            for v in &mut gray {
                *v = ((*v - lo) * scale).clamp(0.0, 255.0);
            }
        }
    }

    if opts.dither {
        // Serpentine Floyd–Steinberg: alternate direction each row to avoid
        // the diagonal "worm" artifacts of plain left-to-right scanning.
        for y in 0..h {
            let ltr = y % 2 == 0;
            for i in 0..w {
                let x = if ltr { i } else { w - 1 - i };
                let idx = y * w + x;
                let old = gray[idx];
                let new = quantize(old, opts.levels);
                gray[idx] = new;
                let err = old - new;
                let fwd = |dx: isize| -> Option<usize> {
                    let nx = x as isize + if ltr { dx } else { -dx };
                    (0..w as isize).contains(&nx).then_some(nx as usize)
                };
                if let Some(nx) = fwd(1) {
                    gray[y * w + nx] += err * 7.0 / 16.0;
                }
                if y + 1 < h {
                    let below = (y + 1) * w;
                    if let Some(nx) = fwd(-1) {
                        gray[below + nx] += err * 3.0 / 16.0;
                    }
                    gray[below + x] += err * 5.0 / 16.0;
                    if let Some(nx) = fwd(1) {
                        gray[below + nx] += err * 1.0 / 16.0;
                    }
                }
            }
        }
    }

    let mut out = RgbImage::new(img.width(), img.height());
    for (px, v) in out.pixels_mut().zip(gray) {
        let g = v.round().clamp(0.0, 255.0) as u8;
        *px = Rgb([g, g, g]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFF: Options = Options {
        dither: false,
        levels: 16,
        auto_contrast: false,
    };

    #[test]
    fn grayscale_only() {
        let img = RgbImage::from_pixel(4, 4, Rgb([255, 0, 0]));
        let out = process(&img, OFF);
        assert_eq!(out.get_pixel(0, 0), &Rgb([76, 76, 76]));
    }

    #[test]
    fn dithered_output_uses_only_panel_levels() {
        let mut img = RgbImage::new(256, 32);
        for (x, _, p) in img.enumerate_pixels_mut() {
            *p = Rgb([x as u8; 3]);
        }
        let out = process(
            &img,
            Options {
                auto_contrast: false,
                ..Options::default()
            },
        );
        let allowed: Vec<u8> = (0..16).map(|i| (i * 17) as u8).collect();
        assert!(out.pixels().all(|p| allowed.contains(&p[0])));
    }

    #[test]
    fn dithering_preserves_average_brightness() {
        // A mid-gray between two panel levels: dithered pixels mix the two
        // neighbouring levels so the average stays close to the original.
        let img = RgbImage::from_pixel(64, 64, Rgb([100, 100, 100]));
        let out = process(
            &img,
            Options {
                auto_contrast: false,
                ..Options::default()
            },
        );
        let mean: f64 = out.pixels().map(|p| f64::from(p[0])).sum::<f64>() / (64.0 * 64.0);
        assert!((mean - 100.0).abs() < 1.5, "mean {mean}");
        let distinct: std::collections::HashSet<u8> = out.pixels().map(|p| p[0]).collect();
        assert_eq!(distinct, [85u8, 102].into_iter().collect());
    }

    #[test]
    fn auto_contrast_stretches_dull_images() {
        let mut img = RgbImage::new(100, 1);
        for (x, _, p) in img.enumerate_pixels_mut() {
            *p = Rgb([100 + x as u8; 3]); // 100..199
        }
        let out = process(
            &img,
            Options {
                dither: false,
                ..Options::default()
            },
        );
        assert!(out.get_pixel(0, 0)[0] < 5);
        assert!(out.get_pixel(99, 0)[0] > 250);
    }

    #[test]
    fn auto_contrast_leaves_flat_images() {
        let img = RgbImage::from_pixel(10, 10, Rgb([120; 3]));
        let out = process(
            &img,
            Options {
                dither: false,
                ..Options::default()
            },
        );
        assert_eq!(out.get_pixel(5, 5)[0], 120);
    }
}

/// `RMJCD_SNAPSHOT_DIR=/some/dir cargo test eink_snapshot -- --ignored`
/// writes a sky-like gradient as plain 16-level rounding vs dithered.
#[cfg(test)]
mod snapshot {
    use super::*;

    #[test]
    #[ignore]
    fn eink_snapshot() {
        let dir = std::path::PathBuf::from(std::env::var("RMJCD_SNAPSHOT_DIR").unwrap());
        let mut img = RgbImage::new(600, 300);
        for (x, y, p) in img.enumerate_pixels_mut() {
            // Soft diagonal gradient with a dark "hill" at the bottom.
            let sky = 140.0 + 90.0 * (x as f32 / 600.0) - 40.0 * (y as f32 / 300.0);
            let hill = if y as f32 > 220.0 + 30.0 * (x as f32 / 90.0).sin() {
                60.0
            } else {
                0.0
            };
            let v = (sky - hill).clamp(0.0, 255.0) as u8;
            *p = Rgb([v / 2 + 40, v, v.saturating_add(30)]);
        }
        let banded = process(
            &img,
            Options {
                dither: false,
                auto_contrast: true,
                ..Options::default()
            },
        );
        let banded = RgbImage::from_fn(600, 300, |x, y| {
            let q = quantize(f32::from(banded.get_pixel(x, y)[0]), 16) as u8;
            Rgb([q, q, q])
        });
        let dithered = process(&img, Options::default());
        let mut out = RgbImage::new(600, 900);
        image::imageops::replace(&mut out, &img, 0, 0);
        image::imageops::replace(&mut out, &banded, 0, 300);
        image::imageops::replace(&mut out, &dithered, 0, 600);
        out.save(dir.join("eink.png")).unwrap();
    }
}
