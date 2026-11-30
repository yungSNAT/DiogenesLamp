// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Cover preparation and photo search.

use super::*;

/// Resize and fingerprint cached covers, at most `limit` per run.
pub fn prepare_covers(root: &Path, limit: i128) -> Result<Map> {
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
    let index = read_metadata(&data_path(root, "index.json", false)?, "index.json")?;
    for seller in sellers_of(&index) {
        if processed >= limit {
            break;
        }
        let relative = seller.get("shard").map(Value::py_str).unwrap_or_default();
        let mut shard = read_metadata(&data_path(root, &relative, false)?, &relative)?;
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
            {
                continue;
            }
            if snapshot_path.is_none() {
                snapshot_path = Some(snapshot_inner(root, true)?);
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
            atomic_write_json(&data_path(root, &relative, false)?, &shard)?;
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

/// Most bits in which a cover's fingerprint may differ from the image's and
/// still be suggested; the viewer's Similar covers uses the same threshold.
const FIND_PHOTO_DISTANCE: u32 = 8;

/// A fingerprint other than 16 lower-case hex digits, as the viewer reads
/// them, or a uniform one (all 0 or all 1 bits, a blank picture), says
/// nothing about layout.
fn layout_hash(hash: &str) -> Option<u64> {
    let digits = hash.len() == 16 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let bits = u64::from_str_radix(hash, 16).ok().filter(|_| digits)?;
    (bits != 0 && bits != u64::MAX).then_some(bits)
}

/// `lamp find-photo`: the selected albums whose cover fingerprint is within
/// `FIND_PHOTO_DISTANCE` bits of the image's, nearest first, then by ID, at
/// most `limit` of them. Suggestions only: nothing is merged or written.
pub fn find_photo(root: &Path, image: &Path, limit: usize) -> Result<Map> {
    let hash = crate::covers::image_hash(image);
    nearest_covers(root, hash, &pyerr::path_str(image), limit)
}

/// `find_photo` for an image sent to `lamp serve`, never written to disk.
pub fn find_photo_bytes(root: &Path, image: Vec<u8>, limit: usize) -> Result<Map> {
    nearest_covers(root, crate::covers::bytes_hash(image), "the image", limit)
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
    let field = |album: &Map, key: &str| album.get(key).cloned().unwrap_or(Value::Null);
    let matches = matches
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
        .collect();
    Ok(crate::obj! {
        "image_hash" => hash,
        "searched" => searched,
        "without_hash" => without_hash,
        "matches" => Value::Array(matches),
    })
}
