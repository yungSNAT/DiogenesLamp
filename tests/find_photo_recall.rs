// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Reproducible untruncated recall and false-positive evaluation across
//! diverse, near-identical, shared-background/watermarked and unrelated covers,
//! plus `docs/images/viewer.png`.

mod common;
#[path = "find_photo_recall/fixtures.rs"]
mod fixtures;

use fixtures::{
    crop_img, match_ids, near_identical_pair, pad_img, save_jpeg, shared_backdrop_cover,
    stamp_watermark, synthetic_cover, ui_bar_watermark_screenshot,
};
use image::{DynamicImage, ImageFormat, RgbImage};
use lamp::maintenance::{find_photo, find_photo_crop, prepare_covers};
use lamp::pyjson::Value;
use lamp::storage::atomic_write_json;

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
