// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Edge cases, CLI contracts and threshold bounds for `lamp find-photo --crop-tolerant`.

mod common;

use std::path::{Path, PathBuf};

use common::{json, lamp, obj, read_json, write};
use image::metadata::Orientation;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use lamp::covers::crop::{
    CROP_HASH_DISTANCE, CROP_HASH_HEX_LEN, CROP_WINDOW_COUNT, MIN_CROP_EDGE, min_crop_score,
    parse_crop_hashes,
};
use lamp::covers::{cover_facts, image_crop_fingerprint, image_hash};
use lamp::maintenance::prepare_covers;
use lamp::pyjson::Value;
use lamp::schema::validate_metadata;
use lamp::storage::{atomic_write_json, merge_album};

fn patterned(w: u32, h: u32) -> RgbImage {
    RgbImage::from_fn(w, h, |x, y| {
        let v = ((x * 37 + y * 11 + (x * y) % 23) % 256) as u8;
        Rgb([v, v / 2, 255 - v])
    })
}

fn save_png(path: &Path, img: &RgbImage) {
    write(
        path,
        common::encode(&DynamicImage::ImageRgb8(img.clone()), ImageFormat::Png),
    );
}

fn find(root: &Path, args: &[&str]) -> (i32, String, String) {
    let data = root.join("data");
    let mut full = vec!["--data", data.to_str().unwrap(), "find-photo"];
    full.extend_from_slice(args);
    lamp(&full, None)
}

fn ids(report: &Value) -> Vec<(String, i128)> {
    obj(report)["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            let m = obj(m);
            let Value::Int(d) = m["distance"] else {
                panic!("distance not int");
            };
            (m["id"].py_str(), d)
        })
        .collect()
}

fn write_single_seller_catalogue(data: &Path, albums_json: &[String], ids_json: &[&str]) {
    atomic_write_json(
        &data.join("index.json"),
        &json(&format!(
            r#"{{"schema_version": 1, "sellers": [{{"id": "one", "shard": "catalog/one.json", "album_ids": [{}]}}]}}"#,
            ids_json
                .iter()
                .map(|id| format!(r#""{id}""#))
                .collect::<Vec<_>>()
                .join(",")
        )),
    )
    .unwrap();
    atomic_write_json(
        &data.join("catalog/one.json"),
        &json(&format!(
            r#"{{"seller": "one", "albums": [{}]}}"#,
            albums_json.join(",")
        )),
    )
    .unwrap();
}

fn album_entry(
    id: &str,
    cover_hash: Option<&str>,
    crop_hash: Option<&str>,
    prepared: bool,
) -> String {
    let ch = cover_hash.map_or(String::new(), |h| format!(r#", "cover_hash": "{h}""#));
    let cch = crop_hash.map_or(String::new(), |h| format!(r#", "cover_crop_hash": "{h}""#));
    let prep = if prepared {
        r#", "cover_prepared": 1"#
    } else {
        ""
    };
    format!(
        r#"{{"id": "{id}", "seller": "one", "title": "Album {id}", "album_url": "https://one.x.yupoo.com/albums/{id}", "thumb": "thumbs/one/{id}.png", "links": []{ch}{cch}{prep}}}"#
    )
}

fn macro_cover(w: u32, h: u32) -> RgbImage {
    RgbImage::from_fn(w, h, |x, y| {
        if x < w / 3 && y < h / 2 {
            Rgb([210, 60, 50])
        } else if x >= w / 3 && x < (w * 2) / 3 && y >= h / 4 && y < (h * 3) / 4 {
            Rgb([40, 90, 185])
        } else if y >= (h * 2) / 3 {
            Rgb([35, 45, 55])
        } else {
            let v = ((x * 3 + y * 5) % 40) as u8;
            Rgb([220 - v, 215 - v, 210 - v])
        }
    })
}

#[test]
fn default_find_photo_behaviour_is_unchanged_whilst_crop_flag_opts_in() {
    let dir = common::tmp();
    let root = dir.path();
    let data = root.join("data");
    let full = macro_cover(160, 160);
    let cover_path = data.join("thumbs/one/10.png");
    save_png(&cover_path, &full);
    write_single_seller_catalogue(&data, &[album_entry("10", None, None, false)], &["10"]);
    prepare_covers(&data, 10).unwrap();

    // A 70% top-left crop fails default find-photo, succeeds with --crop-tolerant.
    let cropped = image::imageops::crop_imm(&full, 0, 0, 112, 112).to_image();
    let query: PathBuf = root.join("crop.png");
    save_png(&query, &cropped);

    let (code, stdout, stderr) = find(root, &[query.to_str().unwrap()]);
    assert_eq!(code, 0, "{stderr}");
    let base_rep = json(&stdout);
    assert!(ids(&base_rep).is_empty());
    assert!(!obj(&base_rep).contains_key("image_crop_hash"));

    let (code, stdout, stderr) = find(root, &[query.to_str().unwrap(), "--crop-tolerant"]);
    assert_eq!(code, 0, "{stderr}");
    let crop_rep = json(&stdout);
    assert_eq!(
        obj(&crop_rep)["image_crop_hash"].py_str().len(),
        CROP_WINDOW_COUNT * 16
    );
    assert_eq!(ids(&crop_rep).len(), 1);
    assert_eq!(ids(&crop_rep)[0].0, "10");
}

#[test]
fn small_degenerate_and_solid_images_are_handled_cleanly() {
    let dir = common::tmp();
    let root = dir.path();
    let data = root.join("data");
    let ref_img = patterned(64, 64);
    let ref_path = root.join("ref.png");
    save_png(&ref_path, &ref_img);
    let facts = cover_facts(&ref_path);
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

    // Sub-minimum images yield empty cover_crop_hash without panicking, and
    // find-photo --crop-tolerant refuses them clearly.
    for (name, w, h) in [
        ("tiny1x1.png", 1u32, 1u32),
        ("tiny8x8.png", 8, 8),
        ("narrow15x24.png", 15, 24),
        ("short24x15.png", 24, 15),
    ] {
        let img = patterned(w, h);
        let p = root.join(name);
        save_png(&p, &img);
        assert_eq!(cover_facts(&p)["cover_crop_hash"].py_str(), "", "{name}");
        let (code, stdout, stderr) = find(root, &[p.to_str().unwrap(), "--crop-tolerant"]);
        assert_eq!(code, 1, "{name}: {stderr}");
        assert!(stdout.is_empty());
        assert!(
            stderr.contains(&format!(
                "smaller than {MIN_CROP_EDGE}x{MIN_CROP_EDGE} pixels for crop matching"
            )),
            "{name}: {stderr}"
        );
    }

    // Solid PNG and solid JPEG are rejected as blank/single-colour.
    let solid_png = root.join("solid.png");
    write(&solid_png, common::png(64, 64, [120, 120, 120]));
    assert_eq!(cover_facts(&solid_png)["cover_crop_hash"].py_str(), "");
    let solid_jpg = root.join("solid.jpg");
    let mut jpg_bytes = Vec::new();
    DynamicImage::ImageRgb8(RgbImage::from_pixel(64, 64, Rgb([200, 50, 90])))
        .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut jpg_bytes,
            80,
        ))
        .unwrap();
    write(&solid_jpg, jpg_bytes);
    for p in [&solid_png, &solid_jpg] {
        let (code, stdout, stderr) = find(root, &[p.to_str().unwrap(), "--crop-tolerant"]);
        assert_eq!(code, 1, "{stderr}");
        assert!(stdout.is_empty());
        assert!(
            stderr.contains("it is a blank or single-colour picture"),
            "{stderr}"
        );
    }

    // Exact 16x16 minimum and extreme aspect ratio (240x16) work without panicking.
    let min_sq = root.join("min16.png");
    save_png(&min_sq, &patterned(16, 16));
    assert_eq!(
        cover_facts(&min_sq)["cover_crop_hash"].py_str().len(),
        CROP_WINDOW_COUNT * 16
    );
    let (code, _, stderr) = find(root, &[min_sq.to_str().unwrap(), "--crop-tolerant"]);
    assert_eq!(code, 0, "{stderr}");

    let strip = root.join("strip.png");
    save_png(&strip, &patterned(240, 16));
    assert_eq!(
        cover_facts(&strip)["cover_crop_hash"].py_str().len(),
        CROP_WINDOW_COUNT * 16
    );
    let (code, _, stderr) = find(root, &[strip.to_str().unwrap(), "--crop-tolerant"]);
    assert_eq!(code, 0, "{stderr}");
}

#[test]
fn horizontal_bands_revert_trimming_and_solid_corners_never_false_match() {
    let dir = common::tmp();
    let root = dir.path();
    let data = root.join("data");

    // Top 30% red, middle 40% white, bottom 30% blue: trimming outer flat bands
    // leaves only the flat white centre, so trim_borders must revert.
    let bands = RgbImage::from_fn(120, 120, |_, y| {
        if y < 36 {
            Rgb([220, 30, 30])
        } else if y < 84 {
            Rgb([255, 255, 255])
        } else {
            Rgb([30, 30, 220])
        }
    });
    let bands_path = root.join("bands.png");
    save_png(&bands_path, &bands);
    let bands_facts = cover_facts(&bands_path);
    assert_eq!(
        bands_facts["cover_crop_hash"].py_str().len(),
        CROP_WINDOW_COUNT * 16
    );

    // Two distinct covers that share a solid white top-left 60% corner must not match.
    let make_corner = || {
        RgbImage::from_fn(120, 120, |x, y| {
            if x >= 72 && y >= 72 {
                let v = ((x * 29 + y * 17) % 255) as u8;
                Rgb([v, 40, 255 - v])
            } else {
                Rgb([255, 255, 255])
            }
        })
    };
    let c1 = make_corner();
    let c1_path = root.join("c1.png");
    let c2_path = root.join("c2.png");
    save_png(&c1_path, &c1);
    let f1 = cover_facts(&c1_path);
    let c2_distinct = RgbImage::from_fn(120, 120, |x, y| {
        if x < 48 && y >= 72 {
            Rgb([30, 210, 40])
        } else if x >= 72 && y < 48 {
            Rgb([40, 60, 220])
        } else {
            Rgb([255, 255, 255])
        }
    });
    save_png(&c2_path, &c2_distinct);
    let f2_distinct = cover_facts(&c2_path);

    write_single_seller_catalogue(
        &data,
        &[
            album_entry(
                "10",
                Some(&f1["cover_hash"].py_str()),
                Some(&f1["cover_crop_hash"].py_str()),
                true,
            ),
            album_entry(
                "20",
                Some(&f2_distinct["cover_hash"].py_str()),
                Some(&f2_distinct["cover_crop_hash"].py_str()),
                true,
            ),
            album_entry(
                "30",
                Some(&bands_facts["cover_hash"].py_str()),
                Some(&bands_facts["cover_crop_hash"].py_str()),
                true,
            ),
        ],
        &["10", "20", "30"],
    );

    // Searching with c1 matches 10 and does not false-match 20 on its solid white corner.
    let (code, stdout, stderr) = find(root, &[c1_path.to_str().unwrap(), "--crop-tolerant"]);
    assert_eq!(code, 0, "{stderr}");
    let m = ids(&json(&stdout));
    assert!(m.iter().any(|(id, _)| id == "10"), "{m:?}");
    assert!(!m.iter().any(|(id, _)| id == "20"), "{m:?}");

    // Searching with horizontal bands matches album 30 cleanly.
    let (code, stdout, stderr) = find(root, &[bands_path.to_str().unwrap(), "--crop-tolerant"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(ids(&json(&stdout))[0], ("30".into(), 0));
}

#[test]
fn threshold_bounds_and_malformed_crop_hashes_are_enforced() {
    let dir = common::tmp();
    let root = dir.path();
    let data = root.join("data");
    let query = root.join("q.png");
    save_png(&query, &patterned(80, 80));
    let fp = image_crop_fingerprint(&query).unwrap();
    let windows = parse_crop_hashes(&fp.crop_hash).unwrap();
    let base_window = windows[0].unwrap();

    let with_window0 = |bits: u64| -> String {
        let mut s = format!("{bits:016x}");
        for _ in 1..CROP_WINDOW_COUNT {
            s.push_str("0000000000000000");
        }
        s
    };
    let flip = |n: u32| base_window ^ (((1u128 << n) - 1) as u64);

    let at_limit = with_window0(flip(CROP_HASH_DISTANCE));
    let over_limit = with_window0(flip(CROP_HASH_DISTANCE + 1));
    let short = "0".repeat(CROP_WINDOW_COUNT * 16 - 1);
    let upper = fp.crop_hash.to_uppercase();
    let all_zero = "0000000000000000".repeat(CROP_WINDOW_COUNT);
    let bad_char = format!("z{}", &fp.crop_hash[1..]);

    write_single_seller_catalogue(
        &data,
        &[
            album_entry("11", Some("0000000000000000"), Some(&at_limit), true),
            album_entry("12", Some("0000000000000000"), Some(&over_limit), true),
            album_entry("13", Some("0000000000000000"), Some(&short), true),
            album_entry("14", Some("0000000000000000"), Some(&upper), true),
            album_entry("15", Some("0000000000000000"), Some(&all_zero), true),
            album_entry("16", Some("0000000000000000"), Some(&bad_char), true),
        ],
        &["11", "12", "13", "14", "15", "16"],
    );

    let (code, stdout, stderr) = find(root, &[query.to_str().unwrap(), "--crop-tolerant"]);
    assert_eq!(code, 0, "{stderr}");
    let rep = json(&stdout);
    let fields = obj(&rep);
    assert!(matches!(fields["searched"], Value::Int(2)), "{fields:?}");
    assert!(
        matches!(fields["without_hash"], Value::Int(4)),
        "{fields:?}"
    );
    assert_eq!(ids(&rep), [("11".into(), i128::from(CROP_HASH_DISTANCE))]);

    // --limit bounds still apply with --crop-tolerant.
    for bad in ["0", "21", "abc"] {
        let (code, stdout, stderr) = find(
            root,
            &[query.to_str().unwrap(), "--crop-tolerant", "--limit", bad],
        );
        assert_eq!(code, 2, "{bad}: {stderr}");
        assert!(stdout.is_empty());
    }
}

#[test]
fn invalid_flag_combos_and_help_completions_work_as_expected() {
    let (code, out, err) = lamp(&["find-photo", "--help"], None);
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(out.contains("--crop-tolerant"), "{out}");

    for shell in ["bash", "powershell"] {
        let (code, out, err) = lamp(&["completions", shell], None);
        assert_eq!((code, err.as_str()), (0, ""));
        assert!(out.contains("crop-tolerant"), "{shell}: {out}");
    }

    for bad_args in [
        &["--crop-tolerant", "find-photo", "x.png"][..],
        &["scrape", "--crop-tolerant"],
        &["find-photo", "--crop-tolerant"],
        &["find-photo", "x.png", "--crop-tolerant=bad"],
        &["find-photo", "x.png", "--crop-tolerant", "--data", "d"],
    ] {
        let (code, out, err) = lamp(bad_args, None);
        assert_eq!(code, 2, "{bad_args:?}: {err}");
        assert!(out.is_empty());
        assert!(err.starts_with("error: "), "{bad_args:?}: {err}");
    }
}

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
    let query = root.join("tiny_center.png");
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
