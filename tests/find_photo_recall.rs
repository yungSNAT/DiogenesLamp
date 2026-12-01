// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Reproducible untruncated recall and false-positive evaluation across
//! diverse, near-identical, shared-background/watermarked and unrelated covers,
//! plus `docs/images/viewer.png`.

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

fn stamp_watermark(img: &mut RgbImage, seed: u64) {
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

fn synthetic_cover(seed: u64) -> RgbImage {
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
fn near_identical_pair(pair_idx: u64) -> (RgbImage, RgbImage) {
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
fn shared_backdrop_cover(group: u64, member: u64) -> RgbImage {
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

fn ui_bar_watermark_screenshot(img: &RgbImage, seed: u64) -> RgbImage {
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
fn crop_tolerant_beats_baseline_on_larger_adversarial_untruncated_catalogue() {
    let dir = common::tmp();
    let data = dir.path().join("data");

    // 96-album adversarial catalogue:
    // - 0..32: diverse synthetic covers (0..24 are targets)
    // - 32..48: 8 near-identical studio pairs (even ids 32,34..46 are targets)
    // - 48..64: 4 shared-background/watermarked groups x 4 (all 16 are targets)
    // - 64..96: 32 extra distractor albums
    let mut covers: Vec<RgbImage> = Vec::with_capacity(96);
    for i in 0..32u64 {
        covers.push(synthetic_cover(i));
    }
    for p in 0..8u64 {
        let (a, b) = near_identical_pair(p);
        covers.push(a);
        covers.push(b);
    }
    for g in 0..4u64 {
        for m in 0..4u64 {
            covers.push(shared_backdrop_cover(g, m));
        }
    }
    for i in 64..96u64 {
        covers.push(synthetic_cover(i + 200));
    }
    let n_catalog = covers.len();
    assert_eq!(n_catalog, 96);

    let mut albums = Vec::with_capacity(n_catalog);
    let mut ids = Vec::with_capacity(n_catalog);
    for (i, cover) in covers.iter().enumerate() {
        let id = format!("{:03}", 100 + i);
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
    let prepared = prepare_covers(&data, 200).unwrap();
    assert!(matches!(prepared["processed"], Value::Int(96)));

    let target_indices: Vec<usize> = (0..24).chain((32..48).step_by(2)).chain(48..64).collect();
    let n_targets = target_indices.len();
    assert_eq!(n_targets, 48);

    let kinds = [
        "clean_recompressed",
        "border_letterbox",
        "border_pillarbox",
        "centre_crop_75",
        "centre_crop_60",
        "corner_crop_70",
        "aspect_crop",
        "ui_bars_watermark",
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
        for &idx in &target_indices {
            let c = &covers[idx];
            let expected_id = format!("{:03}", 100 + idx);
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
                "corner_crop_70" if idx % 2 == 0 => {
                    save_jpeg(&query_path, &crop_img(c, 0, 0, 700, 700), 1.0, 85)
                }
                "corner_crop_70" => {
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
                _ => save_jpeg(
                    &query_path,
                    &ui_bar_watermark_screenshot(c, idx as u64),
                    1.0,
                    80,
                ),
            }

            // Pass n_catalog so results are completely untruncated.
            let base_rep = find_photo(&data, &query_path, n_catalog).unwrap();
            let base_m = match_ids(&base_rep);
            if base_m.contains(&expected_id) {
                base_total += 1;
                k_base += 1;
            }
            base_fps += base_m.iter().filter(|id| *id != &expected_id).count();

            let crop_rep = find_photo_crop(&data, &query_path, n_catalog).unwrap();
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
        println!("{kind:22}: base={k_base}/{n_targets}, crop={k_crop}/{n_targets}");
    }

    // 48 unrelated out-of-catalogue queries (half stamped with catalogue watermarks).
    let n_unrelated = 48usize;
    let mut base_unrel_fps = 0usize;
    let mut crop_unrel_fps = 0usize;
    for u in 0..n_unrelated {
        let mut q = synthetic_cover(1000 + u as u64);
        if u % 2 == 0 {
            stamp_watermark(&mut q, (u % 4 + 1) as u64);
        }
        save_jpeg(&query_path, &q, 1.0, 85);
        base_unrel_fps += match_ids(&find_photo(&data, &query_path, n_catalog).unwrap()).len();
        crop_unrel_fps += match_ids(&find_photo_crop(&data, &query_path, n_catalog).unwrap()).len();
    }

    let total = n_targets * kinds.len();
    let pos_neg_pairs = total * (n_catalog - 1);
    let unrel_neg_pairs = n_unrelated * n_catalog;
    println!(
        "POSITIVE (untruncated): base={base_total}/{total} ({:.1}%), fp={base_fps}/{pos_neg_pairs} | crop={crop_total}/{total} ({:.1}%), top1={crop_top1}/{total} ({:.1}%), fp={crop_fps}/{pos_neg_pairs} ({:.3}%)",
        100.0 * base_total as f64 / total as f64,
        100.0 * crop_total as f64 / total as f64,
        100.0 * crop_top1 as f64 / total as f64,
        100.0 * crop_fps as f64 / pos_neg_pairs as f64,
    );
    println!(
        "UNRELATED (untruncated): base_fp={base_unrel_fps}/{unrel_neg_pairs} | crop_fp={crop_unrel_fps}/{unrel_neg_pairs} ({:.3}%)",
        100.0 * crop_unrel_fps as f64 / unrel_neg_pairs as f64,
    );

    assert!(
        crop_total > base_total * 3,
        "crop={crop_total} base={base_total}"
    );
    assert!(
        crop_total * 100 >= total * 95,
        "recall {crop_total}/{total}"
    );
    assert!(
        crop_top1 * 100 >= crop_total * 95,
        "top1 {crop_top1}/{crop_total}"
    );
    assert!(
        crop_fps * 100 <= pos_neg_pairs,
        "pos fp > 1%: {crop_fps}/{pos_neg_pairs}"
    );
    assert!(
        crop_unrel_fps * 100 <= unrel_neg_pairs,
        "unrel fp > 1%: {crop_unrel_fps}/{unrel_neg_pairs}"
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
