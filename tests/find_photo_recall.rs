// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Reproducible recall and false-positive measurement on synthetic covers and
//! an in-repo image (`docs/images/viewer.png`), running end-to-end through
//! `prepare_covers`, `find_photo` (baseline) and `find_photo_crop` (`--crop-tolerant`).

mod common;

use std::path::Path;

use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use lamp::maintenance::{find_photo, find_photo_crop, prepare_covers};
use lamp::pyjson::Value;
use lamp::storage::atomic_write_json;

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

fn synthetic_cover(seed: u64) -> RgbImage {
    let mut rng = Rng(seed.wrapping_mul(0x517c_c1b7_2722_0a95) ^ 0x1234_5678);
    let (w, h) = match seed % 3 {
        0 => (240u32, 240u32),
        1 => (216u32, 288u32),
        _ => (288u32, 216u32),
    };
    let bg_top = rng.color(180, 245);
    let bg_bot = rng.color(40, 210);
    let split_y = rng.range(h / 3, (h * 2) / 3);
    let mut img = RgbImage::from_fn(w, h, |x, y| {
        let base = if y < split_y { bg_top } else { bg_bot };
        let grain = (((x * 17 + y * 31 + (seed as u32) * 13) % 19) as i16) - 9;
        Rgb(base.map(|c| (i16::from(c) + grain).clamp(0, 255) as u8))
    });

    let primary = rng.color(20, 220);
    let accent = rng.color(15, 240);
    let trim = rng.color(10, 245);
    match seed % 4 {
        0 => {
            let bx = rng.range(w / 6, w / 4);
            let by = rng.range(h / 7, h / 4);
            let bw = rng.range(w / 2, (w * 3) / 5);
            let bh = rng.range(h / 2, (h * 2) / 3);
            fill_rect(&mut img, bx, by, bw, bh, primary);
            fill_rect(
                &mut img,
                bx.saturating_sub(w / 10),
                by + 10,
                w / 8,
                bh / 2,
                primary,
            );
            fill_rect(&mut img, bx + bw - 4, by + 14, w / 8, bh * 3 / 5, primary);
            let side = if rng.next().is_multiple_of(2) {
                bx + 10
            } else {
                bx + bw - 34
            };
            fill_rect(&mut img, side, by + bh / 4, 24, 20, accent);
            fill_rect(&mut img, bx + bw / 3, by, bw / 3, 14, trim);
            fill_rect(&mut img, bx, by + bh - 12, bw, 12, trim);
        }
        1 => {
            let sx = rng.range(w / 10, w / 5);
            let sy = rng.range(h / 3, h / 2);
            let sw = rng.range((w * 3) / 5, (w * 4) / 5);
            let sh = rng.range(h / 4, h / 3);
            fill_rect(&mut img, sx, sy + sh - 20, sw, 20, trim);
            fill_ellipse(
                &mut img,
                f64::from(sx + sw / 2),
                f64::from(sy + sh / 2),
                f64::from(sw) * 0.45,
                f64::from(sh) * 0.42,
                primary,
            );
            fill_rect(&mut img, sx + sw / 5, sy, sw / 3, sh / 2, accent);
            for i in 0..5u32 {
                fill_rect(&mut img, sx + sw / 3 + i * 10, sy + i * 6, 9, sh / 2, trim);
            }
        }
        2 => {
            let bx = rng.range(w / 5, w / 3);
            let by = rng.range(h / 5, h / 3);
            let bw = rng.range(w / 3, w / 2);
            let bh = rng.range(h / 3, h / 2);
            fill_rect(
                &mut img,
                bx + bw / 4,
                by.saturating_sub(h / 8),
                bw / 2,
                h / 8,
                trim,
            );
            fill_rect(&mut img, bx, by, bw, bh, primary);
            let flap_h = rng.range(bh / 4, bh / 2);
            fill_rect(&mut img, bx, by, bw, flap_h, accent);
            fill_rect(
                &mut img,
                bx + (bw * 2) / 3,
                by + flap_h + 8,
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
                &mut img,
                (cx - r * 0.35) as u32,
                8,
                (r * 0.7) as u32,
                h - 16,
                trim,
            );
            fill_ellipse(&mut img, cx, cy, r, r, primary);
            fill_ellipse(&mut img, cx, cy, r * 0.65, r * 0.65, accent);
            let angle_x = if rng.next().is_multiple_of(2) {
                10
            } else {
                -28
            };
            fill_rect(
                &mut img,
                (cx as i32 + angle_x).max(0) as u32,
                cy as u32 - 6,
                24,
                12,
                bg_top,
            );
        }
    }

    for _ in 0..3 {
        let rx = rng.range(6, w - 36);
        let ry = rng.range(6, h - 36);
        let rw = rng.range(14, 42);
        let rh = rng.range(12, 36);
        fill_rect(&mut img, rx, ry, rw, rh, rng.color(10, 250));
    }
    img
}

fn crop_img(img: &RgbImage, xp: u32, yp: u32, wp: u32, hp: u32) -> RgbImage {
    let (w, h) = img.dimensions();
    let x0 = (w * xp) / 1000;
    let y0 = (h * yp) / 1000;
    let cw = ((w * wp) / 1000).max(16).min(w - x0);
    let ch = ((h * hp) / 1000).max(16).min(h - y0);
    image::imageops::crop_imm(img, x0, y0, cw, ch).to_image()
}

fn pad_img(img: &RgbImage, left: u32, right: u32, top: u32, bot: u32, color: [u8; 3]) -> RgbImage {
    let (w, h) = img.dimensions();
    let mut out = RgbImage::from_pixel(w + left + right, h + top + bot, Rgb(color));
    image::imageops::replace(&mut out, img, i64::from(left), i64::from(top));
    out
}

fn ui_bar_screenshot(img: &RgbImage, seed: u64) -> RgbImage {
    let (w, h) = img.dimensions();
    let bar_top = (h * 13) / 100;
    let bar_bot = (h * 13) / 100;
    let mut out = pad_img(img, 0, 0, bar_top, bar_bot, [242, 242, 245]);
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

fn save_jpeg(path: &Path, img: &RgbImage, brightness: f64, quality: u8) {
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

fn match_ids(report: &lamp::pyjson::Map) -> Vec<String> {
    report["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| common::obj(m)["id"].py_str())
        .collect()
}

#[test]
fn crop_tolerant_beats_baseline_across_cropped_and_bordered_covers() {
    let dir = common::tmp();
    let data = dir.path().join("data");
    let n_covers = 24usize;
    let covers: Vec<RgbImage> = (0..n_covers as u64).map(synthetic_cover).collect();
    let mut albums = Vec::new();
    let mut ids = Vec::new();
    for (i, cover) in covers.iter().enumerate() {
        let id = format!("{}", 100 + i);
        let rel = format!("thumbs/synth/{id}.png");
        common::write(
            &data.join(&rel),
            common::encode(&DynamicImage::ImageRgb8(cover.clone()), ImageFormat::Png),
        );
        albums.push(format!(
            r#"{{"id": "{id}", "seller": "synth", "title": "Synth {id}", "album_url": "https://synth.x.yupoo.com/albums/{id}", "thumb": "{rel}", "links": []}}"#
        ));
        ids.push(format!(r#""{id}""#));
    }
    atomic_write_json(
        &data.join("index.json"),
        &common::json(&format!(
            r#"{{"schema_version": 1, "sellers": [{{"id": "synth", "shard": "catalog/synth.json", "album_ids": [{}]}}]}}"#,
            ids.join(",")
        )),
    )
    .unwrap();
    atomic_write_json(
        &data.join("catalog/synth.json"),
        &common::json(&format!(
            r#"{{"seller": "synth", "albums": [{}]}}"#,
            albums.join(",")
        )),
    )
    .unwrap();
    let prepared = prepare_covers(&data, 100).unwrap();
    assert!(matches!(prepared["processed"], Value::Int(24)));

    let kinds = [
        "clean_recompressed",
        "border_letterbox",
        "border_pillarbox",
        "centre_crop_75",
        "centre_crop_60",
        "top_left_crop_70",
        "bottom_right_crop_70",
        "aspect_crop",
        "ui_bars_screenshot",
        "shifted_crop_65",
    ];
    let query_path = dir.path().join("query.jpg");
    let mut base_total = 0usize;
    let mut base_fps = 0usize;
    let mut crop_total = 0usize;
    let mut crop_top1 = 0usize;
    let mut crop_fps = 0usize;

    for kind in kinds {
        let mut k_base = 0usize;
        let mut k_crop = 0usize;
        for (i, c) in covers.iter().enumerate() {
            let expected_id = format!("{}", 100 + i);
            match kind {
                "clean_recompressed" => save_jpeg(&query_path, c, 0.88, 80),
                "border_letterbox" => save_jpeg(
                    &query_path,
                    &pad_img(c, 0, 0, c.height() / 4, c.height() / 4, [245, 245, 245]),
                    1.0,
                    80,
                ),
                "border_pillarbox" => save_jpeg(
                    &query_path,
                    &pad_img(
                        c,
                        c.width() / 5,
                        c.width() / 5,
                        c.height() / 10,
                        c.height() / 10,
                        [18, 18, 22],
                    ),
                    1.0,
                    80,
                ),
                "centre_crop_75" => {
                    save_jpeg(&query_path, &crop_img(c, 125, 125, 750, 750), 1.0, 85)
                }
                "centre_crop_60" => {
                    save_jpeg(&query_path, &crop_img(c, 200, 200, 600, 600), 1.0, 85)
                }
                "top_left_crop_70" => save_jpeg(&query_path, &crop_img(c, 0, 0, 700, 700), 1.0, 85),
                "bottom_right_crop_70" => {
                    save_jpeg(&query_path, &crop_img(c, 300, 300, 700, 700), 1.0, 85)
                }
                "aspect_crop" => {
                    let cropped = if c.width() > c.height() {
                        crop_img(c, 125, 0, 750, 1000)
                    } else {
                        crop_img(c, 0, 125, 1000, 750)
                    };
                    save_jpeg(&query_path, &cropped, 0.90, 80);
                }
                "ui_bars_screenshot" => {
                    save_jpeg(&query_path, &ui_bar_screenshot(c, i as u64), 1.0, 80)
                }
                _ => save_jpeg(&query_path, &crop_img(c, 100, 150, 650, 650), 1.0, 85),
            }

            let base_rep = find_photo(&data, &query_path, 20).unwrap();
            let base_m = match_ids(&base_rep);
            if base_m.contains(&expected_id) {
                base_total += 1;
                k_base += 1;
            }
            base_fps += base_m.iter().filter(|id| *id != &expected_id).count();

            let crop_rep = find_photo_crop(&data, &query_path, 20).unwrap();
            let crop_m = match_ids(&crop_rep);
            if crop_m.contains(&expected_id) {
                crop_total += 1;
                k_crop += 1;
            }
            if crop_m.first() == Some(&expected_id) {
                crop_top1 += 1;
            }
            crop_fps += crop_m.iter().filter(|id| *id != &expected_id).count();
        }
        println!("{kind:22}: base={k_base}/{n_covers}, crop={k_crop}/{n_covers}");
    }
    let total = n_covers * kinds.len();
    let neg_pairs = total * (n_covers - 1);
    println!(
        "TOTAL: baseline={base_total}/{total} ({:.1}%), fp={base_fps}/{neg_pairs} | crop_tolerant={crop_total}/{total} ({:.1}%), top1={crop_top1}/{total}, fp={crop_fps}/{neg_pairs} ({:.2}%)",
        100.0 * base_total as f64 / total as f64,
        100.0 * crop_total as f64 / total as f64,
        100.0 * crop_fps as f64 / neg_pairs as f64,
    );
    assert!(
        crop_total > base_total * 3,
        "crop={crop_total} base={base_total}"
    );
    assert!(
        crop_total * 100 >= total * 95,
        "recall too low: {crop_total}/{total}"
    );
    assert!(
        crop_top1 * 100 >= crop_total * 98,
        "top1={crop_top1}/{crop_total}"
    );
    assert!(
        crop_fps * 1000 <= neg_pairs * 5,
        "false-positive rate > 0.5%: {crop_fps}/{neg_pairs}"
    );
}

#[test]
fn crop_tolerant_matches_cropped_and_bordered_repo_viewer_screenshot() {
    let dir = common::tmp();
    let data = dir.path().join("data");
    let viewer_png = common::root().join("docs/images/viewer.png");
    let raw = std::fs::read(&viewer_png).unwrap();
    common::write(&data.join("thumbs/repo/10.png"), &raw);
    atomic_write_json(
        &data.join("index.json"),
        &common::json(
            r#"{"schema_version": 1, "sellers": [{"id": "repo", "shard": "catalog/repo.json", "album_ids": ["10"]}]}"#,
        ),
    )
    .unwrap();
    atomic_write_json(
        &data.join("catalog/repo.json"),
        &common::json(
            r#"{"seller": "repo", "albums": [{"id": "10", "seller": "repo", "title": "Viewer", "album_url": "https://repo.x.yupoo.com/albums/10", "thumb": "thumbs/repo/10.png", "links": []}]}"#,
        ),
    )
    .unwrap();
    prepare_covers(&data, 10).unwrap();

    let decoded = image::load_from_memory(&raw).unwrap().to_rgb8();
    let cropped = dir.path().join("viewer_crop.jpg");
    save_jpeg(&cropped, &crop_img(&decoded, 0, 0, 750, 750), 1.0, 85);
    assert!(match_ids(&find_photo(&data, &cropped, 8).unwrap()).is_empty());
    assert_eq!(
        match_ids(&find_photo_crop(&data, &cropped, 8).unwrap()),
        ["10"]
    );

    let bordered = dir.path().join("viewer_border.jpg");
    save_jpeg(
        &bordered,
        &pad_img(
            &decoded,
            0,
            0,
            decoded.height() / 4,
            decoded.height() / 4,
            [20, 20, 20],
        ),
        1.0,
        85,
    );
    assert!(match_ids(&find_photo(&data, &bordered, 8).unwrap()).is_empty());
    assert_eq!(
        match_ids(&find_photo_crop(&data, &bordered, 8).unwrap()),
        ["10"]
    );
}
