//! In-app before/after preview. Screen recorders can't capture gamma ramps or NVIDIA vibrance,
//! so this renders the profile's effect into the app itself, where OBS can record it.

use crate::engine::{self, Profile};
use eframe::egui::{Color32, ColorImage};

/// Largest preview we keep in memory (fits a 16:9 1280x720 image).
const MAX_W: usize = 1280;
const MAX_H: usize = 720;

pub struct Source {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<[u8; 3]>,
}

impl Source {
    pub fn to_image(&self) -> ColorImage {
        ColorImage { size: [self.w, self.h], pixels: self.rgb.iter().map(|p| Color32::from_rgb(p[0], p[1], p[2])).collect() }
    }
}

/// Applies the profile exactly the way Windows would: colour matrix first, then the tone curve.
pub fn render(src: &Source, p: &Profile) -> ColorImage {
    let (m, lut) = engine::preview_pipeline(p);
    let identity = engine::is_identity(&m);
    let f = |v: f64| -> usize { (v * 255.0).round().clamp(0.0, 255.0) as usize };
    let sharpened = sharpen_pixels(src, p.sharpen);
    let pixels = src.rgb.iter().enumerate().map(|(index, original)| {
        let px = sharpened.as_ref().map_or(*original, |pixels| pixels[index]);
        if identity {
            Color32::from_rgb(lut[px[0] as usize], lut[px[1] as usize], lut[px[2] as usize])
        } else {
            let (r, g, b) = (px[0] as f64 / 255.0, px[1] as f64 / 255.0, px[2] as f64 / 255.0);
            Color32::from_rgb(
                lut[f(m[0][0] * r + m[0][1] * g + m[0][2] * b)],
                lut[f(m[1][0] * r + m[1][1] * g + m[1][2] * b)],
                lut[f(m[2][0] * r + m[2][1] * g + m[2][2] * b)],
            )
        }
    }).collect();
    ColorImage { size: [src.w, src.h], pixels }
}

/// Spatial sharpening for Visualize images. Windows' global colour APIs cannot sharpen the live desktop.
fn sharpen_pixels(src: &Source, amount: i32) -> Option<Vec<[u8; 3]>> {
    if amount <= 0 { return None; }
    let strength = amount.clamp(0, 100) as f32 / 100.0 * 1.35;
    let mut out = Vec::with_capacity(src.rgb.len());
    for y in 0..src.h {
        for x in 0..src.w {
            let at = |x: usize, y: usize| src.rgb[y * src.w + x];
            let c = at(x, y);
            let left = at(x.saturating_sub(1), y);
            let right = at((x + 1).min(src.w - 1), y);
            let up = at(x, y.saturating_sub(1));
            let down = at(x, (y + 1).min(src.h - 1));
            let mut sharpened = [0; 3];
            for channel in 0..3 {
                let blur = (c[channel] as f32 * 4.0 + left[channel] as f32 + right[channel] as f32
                    + up[channel] as f32 + down[channel] as f32) / 8.0;
                sharpened[channel] = (c[channel] as f32 + (c[channel] as f32 - blur) * strength)
                    .round().clamp(0.0, 255.0) as u8;
            }
            out.push(sharpened);
        }
    }
    Some(out)
}

/// One colour through the same pipeline (for the swatch strip).
pub fn process_color(c: [u8; 3], p: &Profile) -> Color32 {
    let src = Source { w: 1, h: 1, rgb: vec![c] };
    render(&src, p).pixels[0]
}

/// Loads a screenshot (PNG/JPEG) and scales it down to preview size.
pub fn load_file(path: &std::path::Path) -> Option<Source> {
    let img = image::open(path).ok()?.to_rgb8();
    Some(fit(img))
}

/// Loads game artwork as a small thumbnail: cover art is only ever drawn a few hundred pixels
/// wide, so there's no reason to keep a 1280 px copy of it in memory.
pub fn load_thumb(path: &std::path::Path) -> Option<ColorImage> {
    let img = image::open(path).ok()?;
    let img = if img.width() > THUMB_W || img.height() > THUMB_H {
        img.resize(THUMB_W, THUMB_H, image::imageops::FilterType::Triangle)
    } else { img };
    let rgba = img.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}
const THUMB_W: u32 = 480;
const THUMB_H: u32 = 480;

pub fn from_png_bytes(bytes: &[u8]) -> Option<Source> {
    Some(fit(image::load_from_memory(bytes).ok()?.to_rgb8()))
}

fn fit(img: image::RgbImage) -> Source {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let scale = (MAX_W as f64 / w as f64).min(MAX_H as f64 / h as f64).min(1.0);
    let img = if scale < 1.0 {
        let nw = ((w as f64 * scale).round() as u32).max(1);
        let nh = ((h as f64 * scale).round() as u32).max(1);
        image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Triangle)
    } else { img };
    let (w, h) = (img.width() as usize, img.height() as usize);
    Source { w, h, rgb: img.pixels().map(|p| p.0).collect() }
}

/// Colours used for the colour-check swatches and the test scene.
pub const SWATCHES: [([u8; 3], &str); 12] = [
    ([214, 40, 40], "Red"), ([240, 128, 30], "Orange"), ([238, 210, 40], "Yellow"), ([150, 205, 50], "Lime"),
    ([40, 160, 70], "Green"), ([30, 150, 140], "Teal"), ([40, 190, 220], "Cyan"), ([45, 90, 210], "Blue"),
    ([130, 70, 200], "Purple"), ([210, 60, 180], "Magenta"), ([240, 150, 180], "Pink"), ([130, 85, 45], "Brown"),
];

/// Where the labelled regions of the test scene are (fractions of width/height), for UI labels.
pub const SCENE_LABELS: [(f32, f32, &str); 3] = [(0.045, 0.12, "Shadow detail"), (0.60, 0.085, "Colour check"), (0.045, 0.80, "Gray steps")];

/// A dark "room" with barely-visible figures (what gamma reveals), colour swatches
/// (for colour-blind settings) and a gray step wedge.
pub fn test_scene() -> Source {
    let (w, h) = (MAX_W, MAX_H);
    let mut rgb = vec![[0u8; 3]; w * h];
    let doorway = (0.30f32, 0.18f32, 0.42f32, 0.72f32); // x0, y0, x1, y1 (fractions)
    let figures: [(f32, f32, f32); 3] = [(0.12, 0.52, 1.0), (0.48, 0.50, 0.85), (0.24, 0.47, 0.7)];
    for y in 0..h {
        let fy = y as f32 / h as f32;
        for x in 0..w {
            let fx = x as f32 / w as f32;
            // Room: very dark, slightly blue, darker toward the floor.
            let mut v = 15.0 - 7.0 * fy;
            let mut col = [v * 0.95, v, v * 1.2];
            // Warm light spilling from a doorway.
            let (dx0, dy0, dx1, dy1) = doorway;
            if fx > dx0 && fx < dx1 && fy > dy0 && fy < dy1 {
                let t = 1.0 - (fy - dy0) / (dy1 - dy0) * 0.35;
                col = [150.0 * t + 40.0, 120.0 * t + 30.0, 85.0 * t + 20.0];
            } else {
                let cx = (dx0 + dx1) / 2.0;
                let d = ((fx - cx) * 1.6).powi(2) + ((fy - 0.62) * 2.2).powi(2);
                let glow = 38.0 * (-d * 5.0).exp();
                col = [col[0] + glow, col[1] + glow * 0.8, col[2] + glow * 0.55];
                v = col[1];
            }
            // Figures hiding in the shadows, only a few levels brighter than the room.
            let (px, py) = (x as f32, y as f32);
            for (gx, gy, s) in figures {
                let (cx, cy) = (gx * w as f32, gy * h as f32);
                let head_r = 17.0 * s;
                let head = (px - cx).powi(2) + (py - (cy - 62.0 * s)).powi(2) < head_r * head_r;
                let shoulders = (px - cx).abs() < 30.0 * s && py > cy - 42.0 * s && py < cy + 40.0 * s;
                let legs = (px - cx).abs() < 21.0 * s && py >= cy + 40.0 * s && py < cy + 150.0 * s;
                if head || shoulders || legs { col = [v + 9.0, v + 10.0, v + 11.0]; }
            }
            rgb[y * w + x] = [col[0].clamp(0.0, 255.0) as u8, col[1].clamp(0.0, 255.0) as u8, col[2].clamp(0.0, 255.0) as u8];
        }
    }
    // Colour swatches, 4 x 3 grid on the right.
    let (gx0, gy0, sw, sh, gap) = (w * 60 / 100, h * 13 / 100, w * 8 / 100, h * 13 / 100, w / 100);
    for (i, (c, _)) in SWATCHES.iter().enumerate() {
        let (cx, cy) = (gx0 + (i % 4) * (sw + gap), gy0 + (i / 4) * (sh + gap));
        for y in cy..(cy + sh).min(h) { for x in cx..(cx + sw).min(w) { rgb[y * w + x] = *c; } }
    }
    // Gray wedge along the bottom: 16 steps, darkest first.
    let (wy0, wy1) = (h * 86 / 100, h * 96 / 100);
    let (wx0, wx1) = (w * 45 / 1000, w * 955 / 1000);
    for y in wy0..wy1 {
        for x in wx0..wx1 {
            let step = ((x - wx0) * 16 / (wx1 - wx0)).min(15);
            let g = (step * 17) as u8;
            rgb[y * w + x] = [g, g, g];
        }
    }
    Source { w, h, rgb }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn neutral_profile_changes_nothing() {
        let src = test_scene();
        let out = render(&src, &Profile::neutral());
        assert!(src.rgb.iter().zip(out.pixels.iter()).all(|(a, b)| a[0] == b.r() && a[1] == b.g() && a[2] == b.b()));
    }
    #[test]
    fn gamma_lift_brightens_shadows() {
        let mut p = Profile::neutral();
        p.gamma = 1.6;
        let dark = process_color([12, 12, 12], &p);
        assert!(dark.r() > 30, "shadow should lift, got {}", dark.r());
        assert_eq!(process_color([255, 255, 255], &p), Color32::WHITE);
    }
}
