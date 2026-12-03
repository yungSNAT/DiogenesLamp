// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Backfill, EXIF, golden determinism, ranking tiers and repair tests for `lamp find-photo --crop-tolerant`.

use std::path::PathBuf;

use image::metadata::Orientation;
use image::{DynamicImage, Rgb, RgbImage};
use lamp::covers::crop::{
    CROP_HASH_DISTANCE, CROP_HASH_HEX_LEN, CROP_WINDOW_COUNT, min_crop_score, parse_crop_hashes,
};
use lamp::covers::{cover_facts, image_crop_fingerprint, image_hash};
use lamp::maintenance::prepare_covers;
use lamp::pyjson::Value;
use lamp::schema::validate_metadata;
use lamp::storage::merge_album;

use super::{
    album_entry, common, find, ids, macro_cover, patterned, save_png, write_single_seller_catalogue,
};
use common::{json, lamp, obj, read_json, write};

#[test]
fn legacy_backfill_dhash_fallback_exif_and_schema_merge_are_preserved() {
    let dir = common::tmp();
    let root = dir.path();
    let data = root.join("data");
    let full = macro_cover(120, 120);
    let thumb = data.join("thumbs/one/10.png");
    save_png(&thumb, &full);
    let legacy_dhash = image_hash(&thumb).unwrap();

    // Legacy album: cover_prepared = 1, cover_hash set, cover_crop_hash missing.
    write_single_seller_catalogue(
        &data,
        &[album_entry("10", Some(&legacy_dhash), None, true)],
        &["10"],
    );

    // Even before backfill, a letterboxed query matches legacy cover_hash via trim_borders!
    let mut padded = RgbImage::from_pixel(120, 200, Rgb([250, 250, 250]));
    image::imageops::replace(&mut padded, &full, 0, 40);
    let padded_path = root.join("padded.png");
    save_png(&padded_path, &padded);
    let (code, stdout, stderr) = find(root, &[padded_path.to_str().unwrap(), "--crop-tolerant"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(
        ids(&json(&stdout)).first().map(|x| x.0.as_str()),
        Some("10")
    );

    // Running prepare_covers backfills cover_crop_hash and then skips on repeat.
    let res = prepare_covers(&data, 10).unwrap();
    assert!(matches!(res["processed"], Value::Int(1)));
    let again = prepare_covers(&data, 10).unwrap();
    assert!(matches!(again["processed"], Value::Int(0)));

    let shard = read_json(&data.join("catalog/one.json"));
    let album_obj = obj(&obj(&shard)["albums"].as_array().unwrap()[0]);
    assert_eq!(
        album_obj["cover_crop_hash"].py_str().len(),
        CROP_WINDOW_COUNT * 16
    );

    // EXIF orientation 6 on a cropped query still matches upright cover.
    let cropped = image::imageops::crop_imm(&full, 0, 0, 90, 90).to_image();
    let mut oriented = DynamicImage::ImageRgb8(cropped);
    oriented.apply_orientation(Orientation::Rotate270);
    let mut jpg = Vec::new();
    oriented
        .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut jpg, 95,
        ))
        .unwrap();
    let exif_path = root.join("exif6.jpg");
    write(&exif_path, common::with_orientation(&jpg, 6));
    let (code, stdout, stderr) = find(root, &[exif_path.to_str().unwrap(), "--crop-tolerant"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(
        ids(&json(&stdout)).first().map(|x| x.0.as_str()),
        Some("10")
    );

    // Schema rejects non-string cover_crop_hash and merge_album preserves it.
    let mut bad_album = album_obj.clone();
    bad_album.insert("cover_crop_hash".into(), Value::Int(123));
    let bad_shard =
        Value::Object(lamp::obj! { "seller" => "one", "albums" => vec![Value::Object(bad_album)] });
    assert!(validate_metadata(&bad_shard, "catalog/one.json").is_err());

    let mut fresh = album_obj.clone();
    fresh.shift_remove("cover_crop_hash");
    fresh.shift_remove("cover_hash");
    let merged = merge_album(Some(album_obj), &fresh, "2026-12-01T00:00:00Z");
    assert_eq!(
        merged["cover_crop_hash"].py_str(),
        album_obj["cover_crop_hash"].py_str()
    );
}

#[test]
fn bordered_low_contrast_content_with_uniform_full_dhash_still_searches() {
    // Small patterned 32x32 core inside a large uniform 128x128 white canvas:
    // the full 9x8 dHash can collapse while trimmed content keeps layout bits.
    let dir = common::tmp();
    let root = dir.path();
    let data = root.join("data");
    let mut canvas = RgbImage::from_pixel(128, 128, Rgb([255, 255, 255]));
    for y in 44..84 {
        for x in 44..84 {
            let v = if (x + y) % 2 == 0 { 255 } else { 250 };
            canvas.put_pixel(x, y, Rgb([v, v, v]));
        }
    }
    let query: PathBuf = root.join("tiny_center.png");
    save_png(&query, &canvas);
    let facts = cover_facts(&query);
    write_single_seller_catalogue(
        &data,
        &[album_entry(
            "10",
            Some(&facts["cover_hash"].py_str()),
            Some(&facts["cover_crop_hash"].py_str()),
            true,
        )],
        &["10"],
    );
    let (code, stdout, stderr) = find(root, &[query.to_str().unwrap(), "--crop-tolerant"]);
    assert_eq!(code, 0, "{stderr}");
    let rep = json(&stdout);
    assert_eq!(ids(&rep).first().map(|x| x.0.as_str()), Some("10"));
}

#[test]
fn crop_hashes_are_bit_exact_across_platforms() {
    let dir = common::tmp();
    let macro_p = dir.path().join("macro.png");
    save_png(&macro_p, &macro_cover(160, 160));
    let pattern_p = dir.path().join("pattern.png");
    save_png(&pattern_p, &patterned(80, 80));
    let two_tone_p = dir.path().join("two_tone.png");
    let two_tone = RgbImage::from_fn(128, 128, |_, y| {
        let v = if y < 64 { 100 } else { 180 };
        Rgb([v, v, v])
    });
    save_png(&two_tone_p, &two_tone);
    for (name, p, expected) in [
        (
            "macro",
            &macro_p,
            "368e4dc9b20e30f3368e4dc9b20e30f3258f5bdaa10fa1702a9995ea19ea159933c04cbf40bf4c876aaa1915e6ee151933b30044bfbf4c4529a902fc1783f8d636b6c949c936c9322a9cf16a639cd50a24c8db363fc0db241ce3e31c1ce3e3184936b69236c936c96a9c95d51ce2156a36c0c9db40bf49361ce3e3e26398639849c936b2c93636c96aea1c95e3150cea36b640cbbf4980b61c9c63e39c63c49c49c9c9363636c9c96aeaea1c1c1c6aaa37b7b64040c0b6b71c9c9c6363639c9c368e49b20ef30d8e369e4dc9b20cb27136b60e4df1f10d0c2a9915d5ea1962ea258f4adae50f24f0338040ccbf013fbf",
        ),
        (
            "pattern",
            &pattern_p,
            "722b15af15f21155722b15af15f21155744f104f0055ff8d2117a815a0347fef18cc943d0015ffeb215514e71457ff18186d04db007fff28365f8aff4c10103b4d50cd4032bbc39f21201026bf6f3f6b53bcc2be4f14c8166f81bf4500fa216e45be52bfcd40c4913d5d8e4f00341d6b5345fe0482bae91e277200bafe01b3674565cf5012bf509d7d301120be4f1e6b13da80fb7f05da102f673b4d007a226744be11bfef40ca907f4f826f0128912f7345df4580dbca900f320672fe0d2667721b35111015bffa620deb8fefaa5004706951c30547ef6a215f84ef14e3a0757609b3007b10ffaa1aae9cbf04db0075",
        ),
        (
            "two_tone",
            &two_tone_p,
            "000000800000008000000080000000800000008000000080000080800080800000008080008080000000008080800000000000808080000000008080000080800000800080008000000080008000800000008000800080000000800080008000000080800080800000008080008080000000808000808000000080800080800000000080808000000000008080800000000000808080000000000080808000000000000000000000000000000000000000000000000000000000000000000000000080800080800000000080000000800000008080800000000000800000008000000080000000800000008000000080",
        ),
    ] {
        let h = cover_facts(p)["cover_crop_hash"].py_str();
        assert_eq!(h.len(), CROP_HASH_HEX_LEN, "{name}");
        assert_eq!(h, expected, "{name}");
    }
}

#[test]
fn shared_template_cannot_outrank_full_cover_and_tiers_order_matches() {
    let dir = common::tmp();
    let root = dir.path();
    let data = root.join("data");
    let full = macro_cover(160, 160);
    // "01" shares the non-uniform 55% bottom-right window (x>=72, y>=72) with "99",
    // whilst the rest of the image is a distinct striped canvas.
    let mut shared_partial = RgbImage::from_fn(160, 160, |x, y| {
        let v = if (x / 10 + y / 7) % 2 == 0 { 25 } else { 235 };
        Rgb([v, 255 - v, (x % 200) as u8])
    });
    let corner = image::imageops::crop_imm(&full, 72, 72, 88, 88).to_image();
    image::imageops::replace(&mut shared_partial, &corner, 72, 72);

    let p01 = data.join("thumbs/one/01.png");
    let p99 = data.join("thumbs/one/99.png");
    save_png(&p01, &shared_partial);
    save_png(&p99, &full);
    write_single_seller_catalogue(
        &data,
        &[
            album_entry("01", None, None, false),
            album_entry("99", None, None, false),
        ],
        &["01", "99"],
    );
    prepare_covers(&data, 10).unwrap();

    // Direct CropScore unit checks covering dHash tier 1 -> pHash tier 0 upgrade & tie retention.
    let fp = image_crop_fingerprint(&p99).unwrap();
    let dh = fp.full_dhash.unwrap();
    let c99 = parse_crop_hashes(&cover_facts(&p99)["cover_crop_hash"].py_str()).unwrap();
    let c01 = parse_crop_hashes(&cover_facts(&p01)["cover_crop_hash"].py_str()).unwrap();
    let score_99 = min_crop_score(&fp, Some(dh), Some(&c99), 8).unwrap();
    let score_01 = min_crop_score(&fp, Some(!dh), Some(&c01), 8).unwrap();
    assert_eq!(score_99.tier, 0);
    assert!(
        score_01.tier > score_99.tier,
        "01={} 99={}",
        score_01.tier,
        score_99.tier
    );

    let mut noisy_heads = vec![None; CROP_WINDOW_COUNT];
    noisy_heads[0] = fp.query_windows.first().copied();
    noisy_heads[1] = fp.query_windows.get(1).map(|h| h ^ 3);
    let upgraded = min_crop_score(&fp, Some(dh ^ 0x1f), Some(&noisy_heads), 8).unwrap();
    assert_eq!((upgraded.tier, upgraded.distance), (0, 0));
    let legacy_mid = min_crop_score(&fp, Some(dh ^ 0x3f), None, 8).unwrap();
    assert_eq!((legacy_mid.tier, legacy_mid.distance), (1, 6));

    // Exact full query and darkened JPEG query both rank "99" first ahead of "01".
    let (code, stdout, stderr) = find(root, &[p99.to_str().unwrap(), "--crop-tolerant"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(ids(&json(&stdout))[0].0, "99");

    let darkened = RgbImage::from_fn(160, 160, |x, y| {
        let p = full.get_pixel(x, y).0;
        Rgb(p.map(|v| (f64::from(v) * 0.85) as u8))
    });
    let jpg_query = root.join("q99_dark.jpg");
    let mut jpg = Vec::new();
    DynamicImage::ImageRgb8(darkened)
        .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut jpg, 70,
        ))
        .unwrap();
    write(&jpg_query, jpg);
    let (code, stdout, stderr) = find(root, &[jpg_query.to_str().unwrap(), "--crop-tolerant"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(ids(&json(&stdout))[0].0, "99");
}

#[test]
fn prepare_covers_repairs_malformed_non_empty_crop_hash_and_keeps_empty() {
    let dir = common::tmp();
    let root = dir.path();
    let data = root.join("data");
    save_png(&data.join("thumbs/one/10.png"), &patterned(24, 24));
    save_png(&data.join("thumbs/one/11.png"), &patterned(24, 24));
    save_png(&data.join("thumbs/one/12.png"), &patterned(8, 8));
    let valid_path = data.join("thumbs/one/13.png");
    save_png(&valid_path, &patterned(24, 24));
    let valid = cover_facts(&valid_path);
    let all_zero = "0000000000000000".repeat(CROP_WINDOW_COUNT);
    write_single_seller_catalogue(
        &data,
        &[
            album_entry("10", Some("0123456789abcdef"), Some("bad-crop"), true),
            album_entry("11", Some("0123456789abcdef"), Some(&all_zero), true),
            album_entry("12", Some("0123456789abcdef"), Some(""), true),
            album_entry(
                "13",
                Some(&valid["cover_hash"].py_str()),
                Some(&valid["cover_crop_hash"].py_str()),
                true,
            ),
        ],
        &["10", "11", "12", "13"],
    );

    let first = prepare_covers(&data, 10).unwrap();
    assert!(matches!(first["processed"], Value::Int(2)), "{first:?}");
    let again = prepare_covers(&data, 10).unwrap();
    assert!(matches!(again["processed"], Value::Int(0)), "{again:?}");
    assert!(matches!(again["snapshot"], Value::Null), "{again:?}");

    let shard = read_json(&data.join("catalog/one.json"));
    let albums = obj(&shard)["albums"].as_array().unwrap();
    assert_eq!(
        obj(&albums[0])["cover_crop_hash"].py_str().len(),
        CROP_HASH_HEX_LEN
    );
    assert_eq!(
        obj(&albums[1])["cover_crop_hash"].py_str().len(),
        CROP_HASH_HEX_LEN
    );
    assert_eq!(obj(&albums[2])["cover_crop_hash"].py_str(), "");

    let (code, out, err) = lamp(&["prepare-covers", "--help"], None);
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(
        out.contains("most cached covers to prepare in one run"),
        "{out}"
    );
}

#[test]
fn crop_threshold_is_the_measured_8_bits_and_light_crops_match() {
    assert_eq!(CROP_HASH_DISTANCE, 8);
    let dir = common::tmp();
    let full = macro_cover(160, 160);
    let path = dir.path().join("full.png");
    save_png(&path, &full);
    let cover = parse_crop_hashes(&cover_facts(&path)["cover_crop_hash"].py_str()).unwrap();

    // One window differing by exactly 8 bits matches; 9 bits does not.
    let probe = |bits: u32| {
        let mut wins = vec![None; CROP_WINDOW_COUNT];
        wins[0] = cover[0].map(|w| w ^ ((1u64 << bits) - 1));
        let fp = image_crop_fingerprint(&path).unwrap();
        min_crop_score(&fp, None, Some(&wins), 8).map(|s| s.distance)
    };
    assert_eq!(probe(8), Some(8));
    assert_eq!(probe(9), None);

    // 10% off the right edge and 5% off every edge still find the cover.
    for (name, x, y, w, h) in [("edge", 0, 0, 144, 160), ("all", 8, 8, 144, 144)] {
        let query = dir.path().join(format!("{name}.png"));
        save_png(
            &query,
            &image::imageops::crop_imm(&full, x, y, w, h).to_image(),
        );
        let fp = image_crop_fingerprint(&query).unwrap();
        assert!(
            min_crop_score(&fp, None, Some(&cover), 8).is_some(),
            "{name}"
        );
    }
}
