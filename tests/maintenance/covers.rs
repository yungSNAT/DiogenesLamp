// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Schema refusals, cover conversion and cover fingerprints.

use super::*;

#[test]
fn schema_rejects_duplicate_ids_unsafe_covers_and_links() {
    let dir = common::tmp();
    catalogue(dir.path());
    let shard = read_json(&dir.path().join("catalog/example.json"));
    let original = obj(&shard)["albums"].as_array().unwrap()[0].clone();
    for (key, value) in [
        ("thumb", r#""../outside.jpg""#),
        ("price", "NaN"),
        (
            "links",
            r#"[{"platform": "shop", "url": "javascript:alert(1)"}]"#,
        ),
    ] {
        let mut album = original.clone();
        album
            .as_object_mut()
            .unwrap()
            .insert(key.into(), json(value));
        let value = Value::Object(lamp::obj! { "seller" => "example", "albums" => vec![album] });
        assert!(
            validate_metadata(&value, "catalog/example.json").is_err(),
            "{key}"
        );
    }
    let value = Value::Object(
        lamp::obj! { "seller" => "example", "albums" => vec![original.clone(), original] },
    );
    assert!(validate_metadata(&value, "catalog/example.json").is_err());
    assert!(data_path(dir.path(), "runs/../index.json", false).is_err());
}

#[test]
fn cover_conversion_is_bounded_oriented_and_resumable() {
    let dir = common::tmp();
    catalogue(dir.path());
    let cover = dir.path().join("thumbs/example/123.jpg");
    // Use a textured oriented JPEG so cover_hash and cover_crop_hash are non-trivial.
    let img = image::RgbImage::from_fn(1600, 800, |x, y| {
        image::Rgb([
            ((x * 3 + y * 5) % 256) as u8,
            (((x * 7) ^ (y * 11)) % 256) as u8,
            (((x / 32 + y / 32) % 2) * 200) as u8,
        ])
    });
    let jpeg = common::with_orientation(
        &common::encode(
            &image::DynamicImage::ImageRgb8(img),
            image::ImageFormat::Jpeg,
        ),
        6,
    );
    write(&cover, &jpeg);
    let result = prepare_covers(dir.path(), 1).unwrap();
    assert!(
        matches!(result["resized"], Value::Int(1)) && matches!(result["processed"], Value::Int(1))
    );
    let after = match result["after_bytes"] {
        Value::Int(n) => n,
        _ => 0,
    };
    assert!(after < jpeg.len() as i128);
    let opened = lamp::covers::open(&cover).unwrap();
    assert_eq!(
        (opened.width, opened.height, opened.orientation),
        (320, 640, 1)
    );
    assert!(matches!(
        prepare_covers(dir.path(), 1).unwrap()["processed"],
        Value::Int(0)
    ));
    let facts = cover_facts(&cover);
    assert!(pyjson::py_eq(
        &Value::Object(facts.clone()),
        &Value::Object(cover_facts(&cover))
    ));
    assert_eq!(facts["thumb_version"].py_str().len(), 24);
    let stored = read_json(&dir.path().join("catalog/example.json"));
    let stored_album = obj(&obj(&stored)["albums"].as_array().unwrap()[0]);
    let cover_hash = facts["cover_hash"].py_str();
    let crop_hash = facts["cover_crop_hash"].py_str();
    assert_eq!(cover_hash.len(), 16);
    assert_ne!(cover_hash, "0000000000000000");
    assert!(
        !crop_hash.is_empty() && crop_hash.bytes().any(|b| b != b'0'),
        "expected non-zero crop hash for textured cover"
    );
    for key in ["thumb_version", "cover_hash", "cover_crop_hash"] {
        assert_eq!(stored_album[key].py_str(), facts[key].py_str(), "{key}");
    }
}

#[test]
fn transparency_survives_and_failed_conversion_preserves_original() {
    let dir = common::tmp();
    let png = dir.path().join("alpha.png");
    let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        1000,
        800,
        image::Rgba([20, 40, 60, 80]),
    ));
    write(&png, common::encode(&image, image::ImageFormat::Png));
    resize_cover(&png).unwrap();
    let decoded = image::open(&png).unwrap();
    assert!(matches!(decoded, image::DynamicImage::ImageRgba8(_)));
    assert_eq!(decoded.to_rgba8().get_pixel(0, 0).0[3], 80);
    write(&png, b"not an image");
    assert!(matches!(
        resize_cover(&png),
        Err(lamp::errors::Error::Os(_))
    ));
    assert_eq!(std::fs::read(&png).unwrap(), b"not an image");
}

#[test]
fn restore_preserves_orphaned_shards_when_index_is_missing() {
    let dir = common::tmp();
    catalogue(dir.path());
    let archive = snapshot(dir.path()).unwrap();
    std::fs::remove_file(dir.path().join("index.json")).unwrap();
    write(&dir.path().join("catalog/example.json"), "orphaned bytes");
    let previous = restore(dir.path(), &archive).unwrap().unwrap();
    assert_eq!(
        zip_member(&previous, "catalog/example.json"),
        b"orphaned bytes"
    );
}

#[test]
fn cover_fingerprints_tolerate_brightness_but_distinguish_geometry() {
    let dir = common::tmp();
    let mut base = image::RgbImage::from_pixel(256, 256, image::Rgb([255, 255, 255]));
    for y in 22..=178 {
        for x in 12..=83 {
            base.put_pixel(x, y, image::Rgb([0, 0, 0]));
        }
    }
    for y in 73..=221u32 {
        for x in 107..=236u32 {
            let (cx, cy, rx, ry) = (171.5f64, 147.0f64, 64.5f64, 74.0f64);
            if ((f64::from(x) - cx) / rx).powi(2) + ((f64::from(y) - cy) / ry).powi(2) <= 1.0 {
                base.put_pixel(x, y, image::Rgb([128, 128, 128]));
            }
        }
    }
    let darker = image::RgbImage::from_fn(256, 256, |x, y| {
        let p = base.get_pixel(x, y).0;
        image::Rgb(p.map(|v| (f64::from(v) * 0.85) as u8))
    });
    let mirrored = image::imageops::flip_horizontal(&base);
    let hashes: Vec<u64> = [base, darker, mirrored]
        .into_iter()
        .enumerate()
        .map(|(i, img)| {
            let path = dir.path().join(format!("sample{i}.png"));
            write(
                &path,
                common::encode(
                    &image::DynamicImage::ImageRgb8(img),
                    image::ImageFormat::Png,
                ),
            );
            u64::from_str_radix(&cover_facts(&path)["cover_hash"].py_str(), 16).unwrap()
        })
        .collect();
    assert!((hashes[0] ^ hashes[1]).count_ones() <= 8);
    assert!((hashes[0] ^ hashes[2]).count_ones() > 8);
}

#[test]
fn oversized_dimensions_do_not_abort_local_preparation() {
    let dir = common::tmp();
    catalogue(dir.path());
    // A PNG header claiming 9000 x 10 pixels: past the edge limit.
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = b"IHDR".to_vec();
    ihdr.extend_from_slice(&9000u32.to_be_bytes());
    ihdr.extend_from_slice(&10u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    png.extend_from_slice(&13u32.to_be_bytes());
    png.extend_from_slice(&ihdr);
    png.extend_from_slice(&crc32(&ihdr).to_be_bytes());
    for (kind, data) in [
        (
            &b"IDAT"[..],
            &[0x78u8, 0x9c, 0x63, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01][..],
        ),
        (&b"IEND"[..], &[][..]),
    ] {
        let mut chunk = kind.to_vec();
        chunk.extend_from_slice(data);
        png.extend_from_slice(&(data.len() as u32).to_be_bytes());
        png.extend_from_slice(&chunk);
        png.extend_from_slice(&crc32(&chunk).to_be_bytes());
    }
    write(&dir.path().join("thumbs/example/123.jpg"), &png);
    let result = prepare_covers(dir.path(), 1).unwrap();
    assert!(matches!(result["resized"], Value::Int(0)));
    assert!(
        result["errors"].as_array().unwrap()[0]
            .py_str()
            .contains("cover dimensions exceed limits")
    );
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}
