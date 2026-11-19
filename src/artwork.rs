use crate::config::Rgb;

pub const DEFAULT_ADAPTIVE_ACCENT: Rgb = Rgb::new(138, 164, 255);

const DARK_CHANNEL_THRESHOLD: u8 = 14;
const MAX_CROP_RATIO_PER_SIDE: f32 = 0.18;
const MIN_REMAINING_RATIO: f32 = 0.64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn is_valid_image(img: &RgbaImage) -> bool {
    let expected = (img.width as usize)
        .checked_mul(img.height as usize)
        .and_then(|n| n.checked_mul(4));
    img.width > 0 && img.height > 0 && expected.is_some_and(|n| img.pixels.len() >= n)
}

fn pixel_is_dark(pixels: &[u8], idx: usize) -> bool {
    let r = pixels[idx];
    let g = pixels[idx + 1];
    let b = pixels[idx + 2];
    r.max(g).max(b) <= DARK_CHANNEL_THRESHOLD
}

fn row_is_dark(img: &RgbaImage, y: u32) -> bool {
    let w = img.width as usize;
    let row_start = (y as usize) * w * 4;
    let mut dark = 0usize;
    for x in 0..w {
        if pixel_is_dark(&img.pixels, row_start + x * 4) {
            dark += 1;
        }
    }
    dark * 100 >= w * 96
}

fn col_is_dark(img: &RgbaImage, x: u32) -> bool {
    let w = img.width as usize;
    let h = img.height as usize;
    let mut dark = 0usize;
    for y in 0..h {
        let idx = (y * w + x as usize) * 4;
        if pixel_is_dark(&img.pixels, idx) {
            dark += 1;
        }
    }
    dark * 100 >= h * 96
}

pub fn crop_letterbox(img: &RgbaImage) -> RgbaImage {
    if !is_valid_image(img) || img.width < 16 || img.height < 16 {
        return img.clone();
    }

    let w = img.width;
    let h = img.height;

    let mut top = 0u32;
    while top < h && row_is_dark(img, top) {
        top += 1;
    }
    if top == h {
        return img.clone();
    }

    let mut bottom = 0u32;
    while bottom < h && row_is_dark(img, h - 1 - bottom) {
        bottom += 1;
    }

    let mut left = 0u32;
    while left < w && col_is_dark(img, left) {
        left += 1;
    }
    if left == w {
        return img.clone();
    }

    let mut right = 0u32;
    while right < w && col_is_dark(img, w - 1 - right) {
        right += 1;
    }

    let max_x = ((w as f32) * MAX_CROP_RATIO_PER_SIDE).floor() as u32;
    let max_y = ((h as f32) * MAX_CROP_RATIO_PER_SIDE).floor() as u32;

    let mut sym_x = left.min(right);
    let mut sym_y = top.min(bottom);

    if sym_x > max_x {
        sym_x = 0;
    }
    if sym_y > max_y {
        sym_y = 0;
    }

    let new_w = w.saturating_sub(sym_x * 2);
    let new_h = h.saturating_sub(sym_y * 2);

    if (sym_x == 0 && sym_y == 0)
        || (new_w as f32) < (w as f32) * MIN_REMAINING_RATIO
        || (new_h as f32) < (h as f32) * MIN_REMAINING_RATIO
    {
        return img.clone();
    }

    let mut out = Vec::with_capacity((new_w as usize) * (new_h as usize) * 4);
    let src_stride = (w as usize) * 4;
    let dst_row_bytes = (new_w as usize) * 4;
    for y in 0..new_h {
        let src_offset = ((sym_y + y) as usize) * src_stride + (sym_x as usize) * 4;
        out.extend_from_slice(&img.pixels[src_offset..src_offset + dst_row_bytes]);
    }

    RgbaImage {
        width: new_w,
        height: new_h,
        pixels: out,
    }
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - rf).abs() < 1e-6 {
        (gf - bf) / d + if gf < bf { 6.0 } else { 0.0 }
    } else if (max - gf).abs() < 1e-6 {
        (bf - rf) / d + 2.0
    } else {
        (rf - gf) / d + 4.0
    };
    h /= 6.0;
    (h.rem_euclid(1.0), s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Rgb {
    if s < 1e-6 {
        let v = (l * 255.0).round().clamp(0.0, 255.0) as u8;
        return Rgb::new(v, v, v);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue_to_rgb = |mut t: f32| -> f32 {
        t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let r = (hue_to_rgb(h + 1.0 / 3.0) * 255.0).round().clamp(0.0, 255.0) as u8;
    let g = (hue_to_rgb(h) * 255.0).round().clamp(0.0, 255.0) as u8;
    let b = (hue_to_rgb(h - 1.0 / 3.0) * 255.0).round().clamp(0.0, 255.0) as u8;
    Rgb::new(r, g, b)
}

pub fn extract_accent_color(img: &RgbaImage) -> Rgb {
    if !is_valid_image(img) {
        return DEFAULT_ADAPTIVE_ACCENT;
    }

    let total_pixels = (img.width as usize) * (img.height as usize);
    let step = (total_pixels / 2048).max(1);

    let mut weights = [0.0f32; 12];
    let mut cos_sum = [0.0f32; 12];
    let mut sin_sum = [0.0f32; 12];
    let mut sat_sum = [0.0f32; 12];
    let mut light_sum = [0.0f32; 12];

    for p in (0..total_pixels).step_by(step) {
        let i = p * 4;
        let r = img.pixels[i];
        let g = img.pixels[i + 1];
        let b = img.pixels[i + 2];
        let a = img.pixels[i + 3];
        if a < 128 {
            continue;
        }
        let luma = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
        if !(28.0..=235.0).contains(&luma) {
            continue;
        }
        let (h, s, l) = rgb_to_hsl(r, g, b);
        if s < 0.16 {
            continue;
        }
        let bucket = ((h * 12.0).floor() as usize).min(11);
        let weight = s * (1.0 - (l - 0.5).abs()).max(0.15);
        let angle = h * std::f32::consts::TAU;
        weights[bucket] += weight;
        cos_sum[bucket] += angle.cos() * weight;
        sin_sum[bucket] += angle.sin() * weight;
        sat_sum[bucket] += s * weight;
        light_sum[bucket] += l * weight;
    }

    let mut best_bucket = None;
    let mut best_weight = 0.0f32;
    for (idx, &w) in weights.iter().enumerate() {
        if w > best_weight {
            best_weight = w;
            best_bucket = Some(idx);
        }
    }

    let Some(idx) = best_bucket else {
        return DEFAULT_ADAPTIVE_ACCENT;
    };

    let avg_angle = sin_sum[idx].atan2(cos_sum[idx]);
    let hue = (avg_angle / std::f32::consts::TAU).rem_euclid(1.0);
    let sat = (sat_sum[idx] / best_weight).clamp(0.48, 0.85);
    let light = (light_sum[idx] / best_weight).clamp(0.54, 0.72);
    hsl_to_rgb(hue, sat, light)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_img(w: u32, h: u32, r: u8, g: u8, b: u8) -> RgbaImage {
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            pixels.extend_from_slice(&[r, g, b, 255]);
        }
        RgbaImage { width: w, height: h, pixels }
    }

    #[test]
    fn strips_spotify_33px_black_border_on_300x300_cover() {
        let mut img = solid_img(300, 300, 2, 2, 2);
        for y in 33..267 {
            for x in 33..267 {
                let i = ((y * 300 + x) * 4) as usize;
                img.pixels[i..i + 4].copy_from_slice(&[210, 80, 45, 255]);
            }
        }
        let cropped = crop_letterbox(&img);
        assert_eq!((cropped.width, cropped.height), (234, 234));
        assert_eq!(&cropped.pixels[0..3], &[210, 80, 45]);
    }

    #[test]
    fn preserves_legitimately_all_black_or_dark_cover_art() {
        let dark = solid_img(300, 300, 5, 5, 6);
        let cropped = crop_letterbox(&dark);
        assert_eq!((cropped.width, cropped.height), (300, 300));
    }

    #[test]
    fn extracts_readable_vibrant_accent_and_falls_back_on_grayscale() {
        let red_cover = solid_img(64, 64, 180, 20, 30);
        let accent = extract_accent_color(&red_cover);
        assert!(accent.r > accent.g && accent.r > accent.b);
        assert!(accent.r >= 160);

        let gray_cover = solid_img(64, 64, 90, 90, 90);
        assert_eq!(extract_accent_color(&gray_cover), DEFAULT_ADAPTIVE_ACCENT);
    }

    #[test]
    fn hash_bytes_is_deterministic_and_distinguishes_inputs() {
        assert_eq!(hash_bytes(b"cover-a"), hash_bytes(b"cover-a"));
        assert_ne!(hash_bytes(b"cover-a"), hash_bytes(b"cover-b"));
    }
}
