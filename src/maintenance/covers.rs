// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Cover preparation and photo search.

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::covers::{PreparedCover, prepare_cover};

const MAX_COVER_WORKERS: usize = 4;
const MAX_COVER_WAVE: usize = 64;

fn run_cover_batch_with<T: Send>(
    paths: &[PathBuf],
    f: impl Fn(&Path) -> T + Sync,
) -> Vec<Option<T>> {
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(MAX_COVER_WORKERS)
        .min(paths.len());
    if workers <= 1 {
        return paths.iter().map(|p| Some(f(p))).collect();
    }
    let next = AtomicUsize::new(0);
    let mut results: Vec<Option<T>> = (0..paths.len()).map(|_| None).collect();
    let mut panic_payload: Option<Box<dyn std::any::Any + Send>> = None;
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                let f = &f;
                scope.spawn(move || {
                    let mut local = Vec::new();
                    loop {
                        let idx = next.fetch_add(1, Ordering::Relaxed);
                        if idx >= paths.len() {
                            break;
                        }
                        local.push((idx, f(&paths[idx])));
                    }
                    local
                })
            })
            .collect();
        for handle in handles {
            match handle.join() {
                Ok(local) => {
                    for (idx, res) in local {
                        results[idx] = Some(res);
                    }
                }
                Err(payload) => {
                    panic_payload.get_or_insert(payload);
                }
            }
        }
    });
    if let Some(payload) = panic_payload {
        std::panic::resume_unwind(payload);
    }
    results
}

fn run_cover_batch(paths: &[PathBuf]) -> Vec<Option<Result<PreparedCover>>> {
    run_cover_batch_with(paths, prepare_cover)
}

struct BatchCounters {
    processed: i128,
    resized: i128,
    before_bytes: i128,
    after_bytes: i128,
    missing_covers: i128,
    errors: Vec<String>,
}

fn process_shard_covers(
    root: &Path,
    shard: &mut Value,
    remaining: i128,
    counters: &mut BatchCounters,
    on_first_touch: &mut dyn FnMut() -> Result<()>,
) -> Result<bool> {
    let Some(albums) = shard
        .as_object_mut()
        .and_then(|m| m.get_mut("albums"))
        .and_then(Value::as_array_mut)
    else {
        return Ok(false);
    };
    let mut changed = false;
    let mut batch_indices: Vec<usize> = Vec::new();
    let mut batch_paths: Vec<PathBuf> = Vec::new();
    let mut seen_paths: HashSet<PathBuf> = HashSet::new();
    let mut left = remaining;
    for idx in 0..albums.len() {
        if left <= 0 {
            break;
        }
        let thumb = match albums[idx].as_object().and_then(|a| a.get("thumb")) {
            Some(Value::Str(t)) if !t.is_empty() => t.clone(),
            _ => continue,
        };
        let path = data_path(root, &thumb, true)?;
        if !path.is_file() {
            counters.missing_covers += 1;
            continue;
        }
        if albums[idx].as_object().is_some_and(|album| {
            album
                .get("cover_prepared")
                .is_some_and(|v| pyjson::py_eq(v, &Value::Int(1)))
                && has_valid_crop_hash(album)
        }) {
            continue;
        }
        let canonical = pyerr::resolve(&path);
        if batch_indices.len() >= MAX_COVER_WAVE || !seen_paths.insert(canonical.clone()) {
            // Flush prior unique wave so duplicate thumb paths (and symlink
            // aliases) stay ordered and buffered facts stay bounded.
            changed |= flush_cover_wave(albums, &batch_indices, &batch_paths, counters);
            batch_indices.clear();
            batch_paths.clear();
            seen_paths.clear();
            seen_paths.insert(canonical);
        }
        on_first_touch()?;
        left -= 1;
        batch_indices.push(idx);
        batch_paths.push(path);
    }
    changed |= flush_cover_wave(albums, &batch_indices, &batch_paths, counters);
    Ok(changed)
}

fn flush_cover_wave(
    albums: &mut [Value],
    indices: &[usize],
    paths: &[PathBuf],
    counters: &mut BatchCounters,
) -> bool {
    if indices.is_empty() {
        return false;
    }
    let mut changed = false;
    let results = run_cover_batch(paths);
    counters.processed += indices.len() as i128;
    for (idx, res) in indices.iter().copied().zip(results) {
        if let (Some(res), Some(album)) = (res, albums.get_mut(idx).and_then(Value::as_object_mut))
        {
            match res {
                Ok(prep) => {
                    counters.before_bytes += i128::from(prep.before_bytes);
                    counters.after_bytes += i128::from(prep.after_bytes);
                    counters.resized += i128::from(prep.resized);
                    for (k, v) in prep.facts {
                        album.insert(k, v);
                    }
                    album.insert("cover_prepared".into(), Value::Int(1));
                    changed = true;
                }
                Err(e) => counters.errors.push(format!("{}: {e}", id_of(album))),
            }
        }
    }
    changed
}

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
    let mut counters = BatchCounters {
        processed: 0,
        resized: 0,
        before_bytes: 0,
        after_bytes: 0,
        missing_covers: 0,
        errors: Vec::new(),
    };
    let _lock = CatalogueLock::acquire(root)?;
    // Taken before the first cover is touched, so a batch with nothing to
    // prepare writes no snapshot.
    let mut snapshot_path: Option<PathBuf> = None;
    let mut total_bytes: u64 = 0;
    let index = read_metadata(&data_path(root, "index.json", false)?, "index.json")?;
    for seller in sellers_of(&index) {
        if counters.processed >= limit {
            break;
        }
        let relative = seller.get("shard").map(Value::py_str).unwrap_or_default();
        let shard_path = data_path(root, &relative, false)?;
        let before_shard_len = stat_len(&shard_path)?;
        let mut shard = read_metadata(&shard_path, &relative)?;
        let remaining = limit - counters.processed;
        let mut ensure_snapshot = || -> Result<()> {
            if snapshot_path.is_none() {
                snapshot_path = Some(snapshot_inner(root, true)?);
                total_bytes = metadata_files_sized(root)?.1;
            }
            Ok(())
        };
        let changed = process_shard_covers(
            root,
            &mut shard,
            remaining,
            &mut counters,
            &mut ensure_snapshot,
        )?;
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
        "processed" => Value::Int(counters.processed),
        "resized" => Value::Int(counters.resized),
        "before_bytes" => Value::Int(counters.before_bytes),
        "after_bytes" => Value::Int(counters.after_bytes),
        "missing_covers" => Value::Int(counters.missing_covers),
    };
    result.insert(
        "errors".into(),
        Value::Array(counters.errors.into_iter().map(Value::Str).collect()),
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

    #[test]
    fn prepare_covers_handles_parallel_batch_failures_and_duplicate_paths_deterministically() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path();
        let thumbs = data.join("thumbs/one");
        std::fs::create_dir_all(&thumbs).unwrap();
        let img = RgbImage::from_fn(700, 500, |x, y| {
            Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
        });
        let mut png = Vec::new();
        DynamicImage::ImageRgb8(img)
            .write_with_encoder(image::codecs::png::PngEncoder::new(&mut png))
            .unwrap();
        std::fs::write(thumbs.join("1.png"), &png).unwrap();
        std::fs::write(thumbs.join("2.jpg"), b"not an image").unwrap();

        let index = pyjson::loads(
            r#"{"schema_version": 1, "sellers": [
                {"id": "one", "shard": "catalog/one.json", "album_ids": ["1", "2", "3"]}
            ]}"#,
        )
        .unwrap();
        let shard = pyjson::loads(
            r#"{"schema_version": 1, "seller": "one", "albums": [
                {"id": "1", "seller": "one", "title": "A", "album_url": "https://one.x.yupoo.com/albums/1", "thumb": "thumbs/one/1.png", "links": []},
                {"id": "2", "seller": "one", "title": "B", "album_url": "https://one.x.yupoo.com/albums/2", "thumb": "thumbs/one/2.jpg", "links": []},
                {"id": "3", "seller": "one", "title": "C", "album_url": "https://one.x.yupoo.com/albums/3", "thumb": "thumbs/one/1.png", "links": []}
            ]}"#,
        )
        .unwrap();
        atomic_write_json(&data.join("index.json"), &index).unwrap();
        atomic_write_json(&data.join("catalog/one.json"), &shard).unwrap();

        let report = prepare_covers(data, 10).unwrap();
        let resized_len = std::fs::metadata(thumbs.join("1.png")).unwrap().len() as i128;
        assert_eq!(report["processed"].as_int(), Some(3));
        assert_eq!(report["resized"].as_int(), Some(1));
        assert_eq!(
            report["before_bytes"].as_int(),
            Some(png.len() as i128 + resized_len)
        );
        assert_eq!(report["after_bytes"].as_int(), Some(resized_len * 2));
        assert_eq!(report["errors"].as_array().unwrap().len(), 1);
        assert!(
            report["errors"].as_array().unwrap()[0]
                .py_str()
                .starts_with("2: ")
        );
        let stored = read_metadata(&data.join("catalog/one.json"), "catalog/one.json").unwrap();
        let albums = stored.as_object().unwrap()["albums"].as_array().unwrap();
        assert_eq!(
            albums[0].as_object().unwrap()["thumb_version"].py_str(),
            albums[2].as_object().unwrap()["thumb_version"].py_str()
        );
    }

    #[test]
    fn flush_cover_wave_skips_non_object_entries() {
        let mut counters = BatchCounters {
            processed: 0,
            resized: 0,
            before_bytes: 0,
            after_bytes: 0,
            missing_covers: 0,
            errors: Vec::new(),
        };
        let mut albums = [Value::Null];
        assert!(
            !flush_cover_wave(
                &mut albums,
                &[0],
                &[PathBuf::from("nonexistent")],
                &mut counters,
            ),
            "non-object entry should report no shard change"
        );
        assert_eq!(counters.processed, 1);
        assert_eq!(counters.resized, 0);
        assert_eq!(counters.before_bytes, 0);
        assert_eq!(counters.after_bytes, 0);
        assert_eq!(counters.missing_covers, 0);
        assert!(
            counters.errors.is_empty(),
            "non-object entry should not record cover errors"
        );
        assert!(
            matches!(albums[0], Value::Null),
            "non-object entry should remain unchanged"
        );
        let mut empty_shard = Value::Null;
        let mut noop = || Ok(());
        let changed = process_shard_covers(
            Path::new("."),
            &mut empty_shard,
            1,
            &mut counters,
            &mut noop,
        )
        .expect("shard without albums array should return Ok(false)");
        assert!(!changed, "shard without albums array should be a no-op");
    }

    #[test]
    #[should_panic(expected = "boom")]
    fn run_cover_batch_propagates_worker_panic() {
        let paths = vec![PathBuf::from("a"), PathBuf::from("b")];
        let _ = run_cover_batch_with(&paths, |p| {
            if p == Path::new("b") {
                panic!("boom");
            }
        });
    }
}
