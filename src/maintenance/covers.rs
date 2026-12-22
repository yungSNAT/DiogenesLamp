// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Cover preparation and photo search.

use super::*;

fn has_valid_crop_hash(album: &Map) -> bool {
    matches!(
        album.get("cover_crop_hash"),
        Some(Value::Str(s)) if s.is_empty() || parse_crop_hashes(s).is_some()
    )
}

/// Resize and fingerprint cached covers, at most `limit` per run.
pub fn prepare_covers(root: &Path, limit: i128) -> Result<Map> {
    prepare_covers_within(root, limit, MAX_METADATA_BYTES)
}

fn prepare_covers_within(root: &Path, limit: i128, max_metadata_bytes: u64) -> Result<Map> {
    let mut processed: i128 = 0;
    let mut resized: i128 = 0;
    let mut before_bytes: i128 = 0;
    let mut after_bytes: i128 = 0;
    let mut missing_covers: i128 = 0;
    let mut errors: Vec<String> = Vec::new();
    let _lock = CatalogueLock::acquire(root)?;
    // Taken before the first cover is touched, so a batch with nothing to
    // prepare writes no snapshot.
    let mut snapshot_path: Option<PathBuf> = None;
    let mut total_bytes: u64 = 0;
    let index = read_metadata(&data_path(root, "index.json", false)?, "index.json")?;
    for seller in sellers_of(&index) {
        if processed >= limit {
            break;
        }
        let relative = seller.get("shard").map(Value::py_str).unwrap_or_default();
        let shard_path = data_path(root, &relative, false)?;
        let before_shard_len = stat_len(&shard_path)?;
        let mut shard = read_metadata(&shard_path, &relative)?;
        let mut changed = false;
        // read_metadata has checked the shard: its albums are objects.
        let albums = shard
            .as_object_mut()
            .and_then(|m| m.get_mut("albums"))
            .and_then(Value::as_array_mut);
        for album in albums
            .into_iter()
            .flatten()
            .filter_map(Value::as_object_mut)
        {
            if processed >= limit {
                break;
            }
            let thumb = match album.get("thumb") {
                Some(Value::Str(t)) if !t.is_empty() => t.clone(),
                _ => continue,
            };
            let path = data_path(root, &thumb, true)?;
            // A cover missing from disk is the next scrape's to fetch, so
            // it neither takes a snapshot nor counts against the limit.
            if !path.is_file() {
                missing_covers += 1;
                continue;
            }
            if album
                .get("cover_prepared")
                .is_some_and(|v| pyjson::py_eq(v, &Value::Int(1)))
                && has_valid_crop_hash(album)
            {
                continue;
            }
            if snapshot_path.is_none() {
                snapshot_path = Some(snapshot_inner(root, true)?);
                total_bytes = metadata_files_sized(root)?.1;
            }
            processed += 1;
            let attempt = (|| -> Result<()> {
                let size = stat_len(&path)?;
                if size > 8 * 1024 * 1024 {
                    return value("cover exceeds 8 MB");
                }
                before_bytes += i128::from(size);
                resized += i128::from(resize_cover(&path)?);
                after_bytes += i128::from(stat_len(&path)?);
                for (k, v) in cover_facts(&path) {
                    album.insert(k, v);
                }
                album.insert("cover_prepared".into(), Value::Int(1));
                Ok(())
            })();
            match attempt {
                Ok(()) => changed = true,
                Err(e) => errors.push(format!("{}: {e}", id_of(album))),
            }
        }
        if changed {
            if let Some(map) = shard.as_object_mut() {
                map.insert("schema_version".into(), Value::Int(1));
            }
            let after_len = crate::storage::serialize_json(&shard).len() as u64;
            let next_total = total_bytes.saturating_sub(before_shard_len) + after_len;
            if after_len > max_metadata_bytes || next_total > max_metadata_bytes {
                return value("metadata exceeds 256 MB");
            }
            total_bytes = next_total;
            atomic_write_json(&shard_path, &shard)?;
        }
    }
    let mut result = crate::obj! {
        "processed" => Value::Int(processed),
        "resized" => Value::Int(resized),
        "before_bytes" => Value::Int(before_bytes),
        "after_bytes" => Value::Int(after_bytes),
        "missing_covers" => Value::Int(missing_covers),
    };
    result.insert(
        "errors".into(),
        Value::Array(errors.into_iter().map(Value::Str).collect()),
    );
    result.insert(
        "snapshot".into(),
        snapshot_path.map_or(Value::Null, |p| pyerr::path_str(&p).into()),
    );
    Ok(result)
}

use crate::covers::crop::{
    CropFingerprint, CropScore, layout_hash, min_crop_score, parse_crop_hashes,
};

/// Most bits in which a cover's fingerprint may differ from the image's and
/// still be suggested; the viewer's Similar covers uses the same threshold.
const FIND_PHOTO_DISTANCE: u32 = 8;

/// `lamp find-photo`: the selected albums whose cover fingerprint is within
/// `FIND_PHOTO_DISTANCE` bits of the image's, nearest first, then by ID, at
/// most `limit` of them. Suggestions only: nothing is merged or written.
pub fn find_photo(root: &Path, image: &Path, limit: usize) -> Result<Map> {
    let hash = crate::covers::image_hash(image);
    nearest_covers(root, hash, &pyerr::path_str(image), limit)
}

/// `lamp find-photo --crop-tolerant`: match cropped and bordered covers using
/// `cover_crop_hash` (and `cover_hash` for full/trimmed exact covers).
pub fn find_photo_crop(root: &Path, image: &Path, limit: usize) -> Result<Map> {
    let name = pyerr::path_str(image);
    let fp = crate::covers::image_crop_fingerprint(image)
        .map_err(|reason| Error::Value(format!("cannot fingerprint {name}: {reason}")))?;
    nearest_crop_covers(root, fp, limit)
}

/// `find_photo` for an image sent to `lamp serve`, never written to disk.
pub fn find_photo_bytes(root: &Path, image: Vec<u8>, limit: usize) -> Result<Map> {
    nearest_covers(root, crate::covers::bytes_hash(image), "the image", limit)
}

fn format_matches(matches: Vec<(u32, String, Map)>) -> Vec<Value> {
    let field = |album: &Map, key: &str| album.get(key).cloned().unwrap_or(Value::Null);
    matches
        .into_iter()
        .map(|(distance, id, album)| {
            Value::Object(crate::obj! {
                "id" => id,
                "seller" => field(&album, "seller"),
                "distance" => Value::Int(i128::from(distance)),
                "title" => field(&album, "title"),
                "album_url" => field(&album, "album_url"),
                "gone_since" => field(&album, "gone_since"),
            })
        })
        .collect()
}

fn nearest_covers(
    root: &Path,
    hash: std::result::Result<String, String>,
    name: &str,
    limit: usize,
) -> Result<Map> {
    let unusable = |reason: String| Error::Value(format!("cannot fingerprint {name}: {reason}"));
    let hash = hash.map_err(unusable)?;
    let Some(bits) = layout_hash(&hash) else {
        return Err(unusable("it is a blank or single-colour picture".into()));
    };
    let (mut searched, mut without_hash) = (0usize, 0usize);
    let mut matches: Vec<(u32, String, Map)> = Vec::new();
    for album in selected_albums(root)? {
        let Some(cover) = album
            .get("cover_hash")
            .and_then(|h| layout_hash(&h.py_str()))
        else {
            without_hash += 1;
            continue;
        };
        searched += 1;
        let distance = (bits ^ cover).count_ones();
        if distance <= FIND_PHOTO_DISTANCE {
            matches.push((distance, id_of(&album), album));
        }
    }
    matches.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    matches.truncate(limit);
    Ok(crate::obj! {
        "image_hash" => hash,
        "searched" => searched,
        "without_hash" => without_hash,
        "matches" => Value::Array(format_matches(matches)),
    })
}

fn nearest_crop_covers(root: &Path, fp: CropFingerprint, limit: usize) -> Result<Map> {
    let (mut searched, mut without_hash) = (0usize, 0usize);
    let mut matches: Vec<(CropScore, String, Map)> = Vec::new();
    for album in selected_albums(root)? {
        let cover_dhash = album
            .get("cover_hash")
            .and_then(|h| layout_hash(&h.py_str()));
        let cover_crop = album
            .get("cover_crop_hash")
            .and_then(|h| parse_crop_hashes(&h.py_str()));
        if cover_dhash.is_none() && cover_crop.is_none() {
            without_hash += 1;
            continue;
        }
        searched += 1;
        if let Some(score) =
            min_crop_score(&fp, cover_dhash, cover_crop.as_deref(), FIND_PHOTO_DISTANCE)
        {
            matches.push((score, id_of(&album), album));
        }
    }
    matches.sort_by(|a, b| {
        (a.0.tier, a.0.distance, std::cmp::Reverse(a.0.hits), &a.1).cmp(&(
            b.0.tier,
            b.0.distance,
            std::cmp::Reverse(b.0.hits),
            &b.1,
        ))
    });
    matches.truncate(limit);
    let ordered = matches
        .into_iter()
        .map(|(score, id, album)| (score.distance, id, album))
        .collect();
    Ok(crate::obj! {
        "image_hash" => fp.image_hash,
        "image_crop_hash" => fp.crop_hash,
        "searched" => searched,
        "without_hash" => without_hash,
        "matches" => Value::Array(format_matches(ordered)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, Rgb, RgbImage};

    #[test]
    fn prepare_covers_refuses_to_exceed_metadata_capacity() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path();
        let img = RgbImage::from_fn(24, 24, |x, y| {
            let v = ((x * 29 + y * 13) % 256) as u8;
            Rgb([v, 255 - v, v / 2])
        });
        let thumb_path = data.join("thumbs/one/1.png");
        std::fs::create_dir_all(thumb_path.parent().unwrap()).unwrap();
        let mut png = Vec::new();
        DynamicImage::ImageRgb8(img)
            .write_with_encoder(image::codecs::png::PngEncoder::new(&mut png))
            .unwrap();
        std::fs::write(&thumb_path, png).unwrap();

        let index = pyjson::loads(
            r#"{"schema_version": 1, "sellers": [
                {"id": "one", "shard": "catalog/one.json", "album_ids": ["1"]},
                {"id": "two", "shard": "catalog/two.json", "album_ids": ["2"]}
            ]}"#,
        )
        .unwrap();
        let shard_one = pyjson::loads(
            r#"{"schema_version": 1, "seller": "one", "albums": [{"id": "1", "seller": "one", "title": "One", "album_url": "https://one.x.yupoo.com/albums/1", "thumb": "thumbs/one/1.png", "links": []}]}"#,
        )
        .unwrap();
        let pad_title = "x".repeat(600);
        let shard_two = pyjson::loads(&format!(
            r#"{{"schema_version": 1, "seller": "two", "albums": [{{"id": "2", "seller": "two", "title": "{pad_title}", "album_url": "https://two.x.yupoo.com/albums/2", "thumb": "", "links": []}}]}}"#
        ))
        .unwrap();
        atomic_write_json(&data.join("index.json"), &index).unwrap();
        atomic_write_json(&data.join("catalog/one.json"), &shard_one).unwrap();
        atomic_write_json(&data.join("catalog/two.json"), &shard_two).unwrap();

        let before_one = std::fs::read(data.join("catalog/one.json")).unwrap();
        let total = metadata_files_sized(data).unwrap().1;

        // First cap below the grown shard alone (tests `after_len > max_metadata_bytes`),
        // then cap above the grown shard but below total catalogue size (tests `next_total > max_metadata_bytes`).
        for cap in [before_one.len() as u64 + 100, total + 100] {
            let err = prepare_covers_within(data, 10, cap).unwrap_err();
            assert_eq!(err.to_string(), "metadata exceeds 256 MB");
            assert_eq!(
                std::fs::read(data.join("catalog/one.json")).unwrap(),
                before_one
            );
            assert!(snapshot(data).is_ok());
        }
    }
}
