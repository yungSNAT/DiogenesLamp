// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Synthetic catalogue cover generators and query transforms for `find_photo_recall`.

use std::path::Path;

use image::{DynamicImage, Rgb, RgbImage};

use super::common;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn range(&mut self, lo: u32, hi: u32) -> u32 {
        lo + (self.next() % u64::from(hi - lo + 1)) as u32
    }

    fn color(&mut self, lo: u8, hi: u8) -> [u8; 3] {
        [0, 1, 2].map(|_| self.range(u32::from(lo), u32::from(hi)) as u8)
    }
}

fn fill_rect(img: &mut RgbImage, x0: u32, y0: u32, rw: u32, rh: u32, rgb: [u8; 3]) {
    let (w, h) = img.dimensions();
    let x1 = (x0 + rw).min(w);
    let y1 = (y0 + rh).min(h);
    for y in y0.min(h)..y1 {
        for x in x0.min(w)..x1 {
            img.put_pixel(x, y, Rgb(rgb));
        }
    }
}

fn fill_ellipse(img: &mut RgbImage, cx: f64, cy: f64, rx: f64, ry: f64, rgb: [u8; 3]) {
    let (w, h) = img.dimensions();
    for y in 0..h {
        for x in 0..w {
            let dx = (f64::from(x) - cx) / rx;
            let dy = (f64::from(y) - cy) / ry;
            if dx * dx + dy * dy <= 1.0 {
                img.put_pixel(x, y, Rgb(rgb));
            }
        }
    }
}

pub(super) fn stamp_watermark(img: &mut RgbImage, seed: u64) {
    let (w, h) = img.dimensions();
    let c1 = [245, 245, 245];
    let c2 = [
        30 + ((seed * 37) % 190) as u8,
        40,
        200 - ((seed * 23) % 150) as u8,
    ];
    let bx = w.saturating_sub(42);
    let by = h.saturating_sub(24);
    fill_rect(img, bx, by, 38, 20, c1);
    fill_rect(img, bx + 4, by + 4, 14, 12, c2);
    fill_rect(img, bx + 22, by + 6, 12, 8, [30, 30, 35]);
}

fn draw_subject(img: &mut RgbImage, seed: u64, rng: &mut Rng) {
    let (w, h) = img.dimensions();
    let primary = rng.color(20, 220);
    let accent = rng.color(15, 240);
    let trim = rng.color(10, 245);
    match seed % 4 {
        0 => {
            let bx = rng.range(w / 6, w / 4);
            let by = rng.range(h / 7, h / 4);
            let bw = rng.range(w / 2, (w * 3) / 5);
            let bh = rng.range(h / 2, (h * 2) / 3);
            fill_rect(img, bx, by, bw, bh, primary);
            fill_rect(
                img,
                bx.saturating_sub(w / 10),
                by + 8,
                w / 8,
                bh / 2,
                primary,
            );
            fill_rect(&mut *img, bx + bw - 4, by + 10, w / 8, bh * 3 / 5, primary);
            let side = if rng.next().is_multiple_of(2) {
                bx + 8
            } else {
                bx + bw - 26
            };
            fill_rect(img, side, by + bh / 4, 18, 16, accent);
            fill_rect(img, bx + bw / 3, by, bw / 3, 10, trim);
            fill_rect(img, bx, by + bh - 10, bw, 10, trim);
        }
        1 => {
            let sx = rng.range(w / 10, w / 5);
            let sy = rng.range(h / 3, h / 2);
            let sw = rng.range((w * 3) / 5, (w * 4) / 5);
            let sh = rng.range(h / 4, h / 3);
            fill_rect(img, sx, sy + sh - 16, sw, 16, trim);
            fill_ellipse(
                img,
                f64::from(sx + sw / 2),
                f64::from(sy + sh / 2),
                f64::from(sw) * 0.45,
                f64::from(sh) * 0.42,
                primary,
            );
            fill_rect(img, sx + sw / 5, sy, sw / 3, sh / 2, accent);
            for i in 0..4u32 {
                fill_rect(img, sx + sw / 3 + i * 8, sy + i * 5, 7, sh / 2, trim);
            }
        }
        2 => {
            let bx = rng.range(w / 5, w / 3);
            let by = rng.range(h / 5, h / 3);
            let bw = rng.range(w / 3, w / 2);
            let bh = rng.range(h / 3, h / 2);
            fill_rect(
                img,
                bx + bw / 4,
                by.saturating_sub(h / 8),
                bw / 2,
                h / 8,
                trim,
            );
            fill_rect(img, bx, by, bw, bh, primary);
            let flap_h = rng.range(bh / 4, bh / 2);
            fill_rect(img, bx, by, bw, flap_h, accent);
            fill_rect(
                img,
                bx + (bw * 2) / 3,
                by + flap_h + 6,
                bw / 5,
                bh / 5,
                trim,
            );
        }
        _ => {
            let cx = f64::from(rng.range((w * 2) / 5, (w * 3) / 5));
            let cy = f64::from(rng.range((h * 2) / 5, (h * 3) / 5));
            let r = f64::from(w.min(h)) * 0.34;
            fill_rect(
                img,
                (cx - r * 0.35) as u32,
                6,
                (r * 0.7) as u32,
                h - 12,
                trim,
            );
            fill_ellipse(img, cx, cy, r, r, primary);
            fill_ellipse(img, cx, cy, r * 0.65, r * 0.65, accent);
            let angle_x = if rng.next().is_multiple_of(2) { 8 } else { -22 };
            fill_rect(
                img,
                (cx as i32 + angle_x).max(0) as u32,
                cy as u32 - 5,
                18,
                10,
                trim,
            );
        }
    }
    for _ in 0..3 {
        let rx = rng.range(4, w - 28);
        let ry = rng.range(4, h - 28);
        let rw = rng.range(10, 30);
        let rh = rng.range(10, 26);
        fill_rect(img, rx, ry, rw, rh, rng.color(10, 250));
    }
}

pub(super) fn synthetic_cover(seed: u64) -> RgbImage {
    let mut rng = Rng(seed.wrapping_mul(0x517c_c1b7_2722_0a95) ^ 0x1234_5678);
    let (w, h) = match seed % 3 {
        0 => (160u32, 160u32),
        1 => (144u32, 192u32),
        _ => (192u32, 144u32),
    };
    let bg_top = rng.color(180, 245);
    let bg_bot = rng.color(40, 210);
    let split_y = rng.range(h / 3, (h * 2) / 3);
    let mut img = RgbImage::from_fn(w, h, |x, y| {
        let base = if y < split_y { bg_top } else { bg_bot };
        let grain = (((x * 17 + y * 31 + (seed as u32) * 13) % 19) as i16) - 9;
        Rgb(base.map(|c| (i16::from(c) + grain).clamp(0, 255) as u8))
    });
    draw_subject(&mut img, seed, &mut rng);
    img
}

/// Near-identical pair `(base, variant)` sharing studio backdrop and silhouette,
/// differing in distinct contrasting chest/sleeve/trim panels.
pub(super) fn near_identical_pair(pair_idx: u64) -> (RgbImage, RgbImage) {
    let seed = 500 + pair_idx * 17;
    let base = synthetic_cover(seed);
    let mut alt = base.clone();
    let (w, h) = alt.dimensions();
    let mut rng = Rng(seed ^ 0xfeed_cafe);
    let stripe_col = rng.color(10, 245);
    let badge_col = [255 - stripe_col[0], 255 - stripe_col[1], stripe_col[2]];
    fill_rect(&mut alt, w / 4, h / 5, w / 2, h / 5, stripe_col);
    fill_rect(&mut alt, w / 6, (h * 3) / 5, w / 3, h / 6, badge_col);
    (base, alt)
}

/// Shared studio backdrop + corner watermark with a distinct centre subject.
pub(super) fn shared_backdrop_cover(group: u64, member: u64) -> RgbImage {
    let bg_seed = 800 + group * 13;
    let mut rng_bg = Rng(bg_seed);
    let top = rng_bg.color(195, 245);
    let bot = rng_bg.color(60, 140);
    let mut img = RgbImage::from_fn(160, 160, |x, y| {
        let base = if y < 88 { top } else { bot };
        let tile = (((x / 16 + y / 16) % 2) as i16) * 14 - 7;
        Rgb(base.map(|c| (i16::from(c) + tile).clamp(0, 255) as u8))
    });
    let mut rng_subj = Rng(900 + group * 101 + member * 37);
    draw_subject(&mut img, group + member + 1, &mut rng_subj);
    stamp_watermark(&mut img, group + 1);
    img
}

pub(super) fn crop_img(img: &RgbImage, xp: u32, yp: u32, wp: u32, hp: u32) -> RgbImage {
    let (w, h) = img.dimensions();
    let x0 = (w * xp) / 1000;
    let y0 = (h * yp) / 1000;
    let cw = ((w * wp) / 1000).max(16).min(w - x0);
    let ch = ((h * hp) / 1000).max(16).min(h - y0);
    image::imageops::crop_imm(img, x0, y0, cw, ch).to_image()
}

pub(super) fn pad_img(
    img: &RgbImage,
    left: u32,
    right: u32,
    top: u32,
    bot: u32,
    color: [u8; 3],
) -> RgbImage {
    let (w, h) = img.dimensions();
    let mut out = RgbImage::from_pixel(w + left + right, h + top + bot, Rgb(color));
    image::imageops::replace(&mut out, img, i64::from(left), i64::from(top));
    out
}

pub(super) fn ui_bar_watermark_screenshot(img: &RgbImage, seed: u64) -> RgbImage {
    let (w, h) = img.dimensions();
    let bar_top = (h * 13) / 100;
    let bar_bot = (h * 13) / 100;
    let mut framed = img.clone();
    stamp_watermark(&mut framed, seed + 99);
    let mut out = pad_img(&framed, 0, 0, bar_top, bar_bot, [242, 242, 245]);
    for x in (6..w.saturating_sub(12)).step_by(18) {
        fill_rect(&mut out, x, 3, 8, (bar_top / 2).max(4), [40, 40, 45]);
        fill_rect(
            &mut out,
            x,
            h + bar_top + 3,
            10,
            (bar_bot / 2).max(4),
            [20 + ((seed as u8) % 80), 90, 200],
        );
    }
    out
}

pub(super) fn save_jpeg(path: &Path, img: &RgbImage, brightness: f64, quality: u8) {
    let adjusted = RgbImage::from_fn(img.width(), img.height(), |x, y| {
        let p = img.get_pixel(x, y).0;
        Rgb(p.map(|v| (f64::from(v) * brightness).clamp(0.0, 255.0) as u8))
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgb8(adjusted)
        .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut bytes, quality,
        ))
        .unwrap();
    common::write(path, bytes);
}

pub(super) fn match_ids(report: &lamp::pyjson::Map) -> Vec<String> {
    report["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| common::obj(m)["id"].py_str())
        .collect()
}
