// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Catalogue storage: per-seller shards plus an index manifest, all atomic
//! writes.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use indexmap::IndexMap;

use std::borrow::Cow;
use std::collections::HashSet;

use crate::dedup::newest_listings_with_preferred;
use crate::errors::{Error, Result, value};
use crate::locking::CatalogueLock;
use crate::pyerr::{self, Call};
use crate::pyjson::{self, Map, Style, Value};
use crate::schema::{data_path, validate_metadata};

/// Shards keyed by album id, in file order.
pub type Shard = IndexMap<String, Map>;

const TEMP_CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_";

/// A fresh name in `dir` like `tempfile.NamedTemporaryFile(prefix, suffix)`.
/// Without random bytes it fails: the name would be one anybody could predict.
pub fn temp_name(prefix: &str, suffix: &str) -> Result<String> {
    temp_name_from(getrandom::fill, prefix, suffix)
}

/// The source of random bytes; tests pass one that fails or repeats.
type Fill = fn(&mut [u8]) -> std::result::Result<(), getrandom::Error>;

fn temp_name_from(fill: Fill, prefix: &str, suffix: &str) -> Result<String> {
    let mut bytes = [0u8; 8];
    fill(&mut bytes)
        .map_err(|e| Error::Os(format!("No random bytes for a temporary name: {e}")))?;
    let middle: String = bytes
        .iter()
        .map(|b| TEMP_CHARS[usize::from(*b) % TEMP_CHARS.len()] as char)
        .collect();
    Ok(format!("{prefix}{middle}{suffix}"))
}

/// Create a new temporary file beside `dest`, as NamedTemporaryFile does.
pub fn create_temp(dir: &Path, prefix: &str, suffix: &str) -> Result<(PathBuf, std::fs::File)> {
    create_temp_from(getrandom::fill, dir, prefix, suffix)
}

fn create_temp_from(
    fill: Fill,
    dir: &Path,
    prefix: &str,
    suffix: &str,
) -> Result<(PathBuf, std::fs::File)> {
    // 100 names, as tempfile tries, before giving up.
    for _ in 0..100 {
        let path = dir.join(temp_name_from(fill, prefix, suffix)?);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(Error::Os(pyerr::os_error(&e, Call::Open, &path))),
        }
    }
    Err(Error::Os("No usable temporary file name found".into()))
}

pub(crate) fn serialize_json(obj: &Value) -> String {
    pyerr::native_newlines(&pyjson::dumps(obj, Style::Compact))
}

/// Write JSON through a temporary file and a replace, so readers never see
/// a partial file. The replace is retried: on Windows it can lose briefly
/// against a reader holding the destination open.
pub fn atomic_write_json(path: &Path, obj: &Value) -> Result<()> {
    let body = serialize_json(obj);
    atomic_write_str(path, &body)
}

fn atomic_write_str(path: &Path, body: &str) -> Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    pyerr::mkdir_parents(parent).map_err(Error::Os)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (tmp, mut file) = create_temp(parent, &format!("{name}."), ".tmp")?;
    let result = (|| {
        file.write_all(body.as_bytes())
            .map_err(|e| Error::Os(pyerr::os_error(&e, Call::Open, &tmp)))?;
        drop(file);
        let mut attempt = 0;
        loop {
            match std::fs::rename(&tmp, path) {
                Ok(()) => return Ok(()),
                Err(e) if attempt == 4 => {
                    return Err(Error::Os(pyerr::os_error2(&e, Call::Os, &tmp, path)));
                }
                Err(_) => std::thread::sleep(Duration::from_secs_f64(0.1 * 2f64.powi(attempt))),
            }
            attempt += 1;
        }
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn shard_path(data_dir: &Path, seller: &str) -> Result<PathBuf> {
    data_path(data_dir, &format!("catalog/{seller}.json"), false)
}

/// A seller's shard keyed by album id; missing means empty. A corrupt or
/// unreadable shard is a ValueError naming the file.
pub fn load_shard(data_dir: &Path, seller: &str) -> Result<Shard> {
    let path = shard_path(data_dir, seller)?;
    if !path.exists() {
        return Ok(Shard::new());
    }
    let corrupt =
        |e: String| Error::Value(format!("corrupt shard {}: {e}", pyerr::path_str(&path)));
    let text = pyerr::read_text(&path).map_err(|f| corrupt(f.message))?;
    let payload = pyjson::loads(&text).map_err(|e| corrupt(e.0))?;
    validate_metadata(&payload, &format!("catalog/{seller}.json"))
        .map_err(|e| corrupt(e.to_string()))?;
    let mut shard = Shard::new();
    let albums = payload
        .as_object()
        .and_then(|p| p.get("albums"))
        .and_then(Value::as_array);
    for map in albums.into_iter().flatten().filter_map(Value::as_object) {
        let id = map
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        shard.insert(id, map.clone());
    }
    Ok(shard)
}

fn int_order(id: &str) -> (usize, &str) {
    let trimmed = id.trim_start_matches('0');
    (trimmed.len(), trimmed)
}

/// Write a seller's shard, newest (highest) album id first.
pub fn write_shard(data_dir: &Path, seller: &str, albums: &Shard) -> Result<()> {
    let mut keyed: Vec<(Cow<'_, str>, &Map)> = albums
        .values()
        .map(|a| {
            let id = match a.get("id") {
                Some(Value::Str(s)) => Cow::Borrowed(s.as_str()),
                Some(v) => Cow::Owned(v.py_str()),
                None => Cow::Borrowed(""),
            };
            (id, a)
        })
        .collect();
    keyed.sort_by(|a, b| int_order(&b.0).cmp(&int_order(&a.0)));
    let mut out = String::new();
    out.push_str(r#"{"schema_version":1,"seller":"#);
    pyjson::write_str(&mut out, seller);
    out.push_str(r#","albums":["#);
    for (i, (_, album)) in keyed.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        pyjson::write_map_compact(&mut out, album);
    }
    out.push_str("]}");
    let body = pyerr::native_newlines(&out);
    atomic_write_str(&shard_path(data_dir, seller)?, &body)
}

/// Facts about the album itself: once captured they stay captured.
const STICKY_FIELDS: [&str; 2] = ["date_published", "date_modified"];

pub fn record_change(album: &mut Map, field: &str, before: Value, after: Value, run_ts: &str) {
    if pyjson::py_eq(&before, &after) {
        return;
    }
    let mut history = match album.get("history") {
        Some(Value::Array(items)) => items.clone(),
        _ => Vec::new(),
    };
    history.push(Value::Object(crate::obj! {
        "at" => run_ts,
        "field" => field,
        "before" => before,
        "after" => after,
    }));
    let start = history.len().saturating_sub(50);
    album.insert("history".into(), Value::Array(history.split_off(start)));
}

pub(crate) fn truthy(map: &Map, key: &str) -> bool {
    map.get(key).is_some_and(Value::truthy)
}

/// Merge a freshly scraped record with the prior one, keeping first_seen.
pub fn merge_album(old: Option<&Map>, new: &Map, run_ts: &str) -> Map {
    let mut merged = new.clone();
    let old = old.filter(|o| !o.is_empty());
    if let Some(old) = old {
        let history = match old.get("history") {
            Some(Value::Array(items)) => items.clone(),
            _ => Vec::new(),
        };
        merged.insert("history".into(), Value::Array(history));
        if truthy(old, "gone_since") {
            merged.insert("gone_since".into(), old["gone_since"].clone());
        }
        for key in [
            "thumb_version",
            "cover_hash",
            "cover_crop_hash",
            "cover_prepared",
            "list_photo_count",
        ] {
            if !merged.contains_key(key)
                && let Some(v) = old.get(key)
            {
                merged.insert(key.into(), v.clone());
            }
        }
        let old_price = truthy(old, "price");
        let new_price = truthy(new, "price");
        if old_price && new_price {
            record_change(
                &mut merged,
                "price",
                old["price"].clone(),
                new["price"].clone(),
                run_ts,
            );
        } else if old_price != new_price {
            let label = |known: bool| if known { "known" } else { "unknown" };
            record_change(
                &mut merged,
                "price availability",
                label(old_price).into(),
                label(new_price).into(),
                run_ts,
            );
        }
        let links = |m: &Map| m.get("links").cloned().unwrap_or(Value::Array(Vec::new()));
        record_change(
            &mut merged,
            "purchase links",
            links(old),
            links(new),
            run_ts,
        );
    }
    let first_seen = match old {
        Some(old) => old
            .get("first_seen")
            .cloned()
            .unwrap_or_else(|| run_ts.into()),
        None => run_ts.into(),
    };
    merged.insert("first_seen".into(), first_seen);
    merged.insert("updated_at".into(), run_ts.into());
    if let Some(old) = old {
        for field in STICKY_FIELDS {
            if !truthy(&merged, field) && truthy(old, field) {
                merged.insert(field.into(), old[field].clone());
            }
        }
    }
    merged
}

fn seller_id_of(seller: &Map) -> String {
    seller.get("id").map(Value::py_str).unwrap_or_default()
}

/// Index only the newest duplicate listing; retain captures for refresh and
/// recovery.
pub fn write_index(
    data_dir: &Path,
    sellers: &[Map],
    shops: &Value,
    run_ts: &str,
    strict: bool,
) -> Result<()> {
    let mut captures: Vec<Map> = Vec::new();
    let mut readable: Vec<String> = Vec::new();
    for seller in sellers {
        let id = seller_id_of(seller);
        let attempt = (|| -> Result<Shard> {
            if !shard_path(data_dir, &id)?.is_file() {
                return value(format!("missing shard for {id}"));
            }
            load_shard(data_dir, &id)
        })();
        match attempt {
            Ok(shard) => {
                captures.extend(shard.into_values());
                readable.push(id);
            }
            // A refused shard is skipped unless strict; anything else stops.
            Err(error) if strict || !matches!(error, Error::Value(_)) => return Err(error),
            Err(_) => {}
        }
    }
    let mut ids: Vec<String> = captures
        .iter()
        .map(|a| a.get("id").map(Value::py_str).unwrap_or_default())
        .collect();
    let total = ids.len();
    ids.sort();
    ids.dedup();
    if ids.len() != total {
        return value("duplicate album ID across shards");
    }
    let preferred: HashSet<String> = sellers
        .iter()
        .filter(|s| truthy(s, "preferred"))
        .map(seller_id_of)
        .collect();
    let (selected, aliases) = newest_listings_with_preferred(&captures, &preferred);
    let mut by_seller: std::collections::HashMap<String, Vec<&Map>> =
        std::collections::HashMap::new();
    for album in &selected {
        if let Some(seller) = album.get("seller") {
            by_seller.entry(seller.py_str()).or_default().push(album);
        }
    }
    let mut indexed = Vec::new();
    for seller in sellers {
        let id = seller_id_of(seller);
        if !readable.contains(&id) {
            indexed.push(Value::Object(seller.clone()));
            continue;
        }
        let albums = by_seller.get(&id).map_or(&[][..], Vec::as_slice);
        let mut entry = seller.clone();
        entry.insert(
            "album_ids".into(),
            Value::Array(
                albums
                    .iter()
                    .map(|a| a.get("id").cloned().unwrap_or(Value::Null))
                    .collect(),
            ),
        );
        let count = albums.iter().filter(|a| !truthy(a, "gone_since")).count();
        entry.insert("album_count".into(), count.into());
        indexed.push(Value::Object(entry));
    }
    let selected_ids: std::collections::HashSet<String> = selected
        .iter()
        .map(|a| a.get("id").map(Value::py_str).unwrap_or_default())
        .collect();
    let mut alias_map = Map::new();
    for (old, new) in aliases {
        if !selected_ids.contains(&old) {
            alias_map.insert(old, new.into());
        }
    }
    let mut index = crate::obj! { "schema_version" => 1i64 };
    if readable.len() == sellers.len() {
        index.insert("selection_version".into(), 1i64.into());
    }
    index.insert("generated_at".into(), run_ts.into());
    index.insert("sellers".into(), Value::Array(indexed));
    index.insert("shops".into(), shops.clone());
    index.insert("album_aliases".into(), Value::Object(alias_map));
    atomic_write_json(&data_dir.join("index.json"), &Value::Object(index))
}

fn read_json(path: &Path) -> Result<Value> {
    let text = pyerr::read_text(path).map_err(|f| Error::Os(f.message))?;
    pyjson::loads(&text).map_err(|e| Error::Value(e.0))
}

/// Rebuild the manifest from local captures, without fetching or rewriting
/// shards. Returns (indexed, duplicates).
pub fn reindex(data_dir: &Path) -> Result<(i128, usize)> {
    let _lock = CatalogueLock::acquire(data_dir)?;
    let path = data_path(data_dir, "index.json", false)?;
    let index = read_json(&path)?;
    validate_metadata(&index, "index.json")?;
    let map = index.as_object().cloned().unwrap_or_default();
    let Some(Value::Str(generated)) = map.get("generated_at") else {
        return value("index generated_at must be text");
    };
    let sellers: Vec<Map> = map
        .get("sellers")
        .and_then(Value::as_array)
        .map(|s| s.iter().filter_map(|v| v.as_object().cloned()).collect())
        .unwrap_or_default();
    let shops = map
        .get("shops")
        .cloned()
        .unwrap_or(Value::Array(Vec::new()));
    write_index(data_dir, &sellers, &shops, generated, true)?;
    let rebuilt = read_json(&path)?;
    let rebuilt = rebuilt.as_object().cloned().unwrap_or_default();
    let indexed = rebuilt
        .get("sellers")
        .and_then(Value::as_array)
        .map(|s| {
            s.iter()
                // Strict, so write_index has just counted every seller.
                .filter_map(|seller| seller.as_object()?.get("album_count")?.as_int())
                .sum()
        })
        .unwrap_or(0);
    let duplicates = rebuilt
        .get("album_aliases")
        .and_then(Value::as_object)
        .map_or(0, Map::len);
    Ok((indexed, duplicates))
}

pub fn read_run(data_dir: &Path, seller: &str) -> Result<Map> {
    let relative = format!("runs/{seller}.json");
    let path = data_path(data_dir, &relative, false)?;
    let unreadable = |e: String| {
        Error::Value(format!(
            "unreadable run summary {}: {e}",
            pyerr::path_str(&path)
        ))
    };
    let text = match pyerr::read_text(&path) {
        Ok(text) => text,
        Err(fail) if fail.not_found => return Ok(Map::new()),
        Err(fail) => return Err(unreadable(fail.message)),
    };
    let value_read = pyjson::loads(&text).map_err(|e| unreadable(e.0))?;
    validate_metadata(&value_read, &relative).map_err(|e| unreadable(e.to_string()))?;
    Ok(value_read.as_object().cloned().unwrap_or_default())
}

fn string_list(map: &Map, key: &str) -> Vec<String> {
    match map.get(key) {
        Some(Value::Array(items)) => items.iter().map(Value::py_str).collect(),
        _ => Vec::new(),
    }
}

pub fn write_run(data_dir: &Path, seller: &str, run_ts: &str, mut summary: Map) -> Result<()> {
    let previous = read_run(data_dir, seller)?;
    summary.insert("schema_version".into(), 1i64.into());
    let resolved = string_list(&summary, "resolved_ids");
    summary.shift_remove("resolved_ids");
    let mut failed: std::collections::BTreeSet<String> = string_list(&previous, "failed_ids")
        .into_iter()
        .filter(|id| !resolved.contains(id))
        .collect();
    failed.extend(string_list(&summary, "failed_ids"));
    summary.insert(
        "failed_ids".into(),
        Value::Array(failed.iter().map(|s| Value::Str(s.clone())).collect()),
    );
    summary.insert("last_attempt".into(), run_ts.into());
    let last_success = previous
        .get("last_success")
        .cloned()
        .unwrap_or_else(|| "".into());
    summary.insert("last_success".into(), last_success);
    let complete = truthy(&summary, "listing_complete");
    let last_listing = if complete {
        run_ts.into()
    } else {
        previous
            .get("last_listing")
            .cloned()
            .unwrap_or_else(|| "".into())
    };
    summary.insert("last_listing".into(), last_listing);
    if complete && !truthy(&summary, "error") && failed.is_empty() {
        summary.insert("last_success".into(), run_ts.into());
    }
    atomic_write_json(
        &data_path(data_dir, &format!("runs/{seller}.json"), false)?,
        &Value::Object(summary),
    )
}

/// `--notify` runs whose rows no command has been given yet, such as a run
/// stopped with Ctrl+C: each run's timestamp maps each seller to the albums
/// that run stored for the first time.
const PENDING: &str = "notify-pending.json";

/// The runs `notify-pending.json` holds; none when it does not exist.
pub fn read_pending(data_dir: &Path) -> Result<Map> {
    let path = data_dir.join(PENDING);
    let unreadable =
        |e: String| Error::Value(format!("unreadable {}: {e}", pyerr::path_str(&path)));
    let text = match pyerr::read_text(&path) {
        Ok(text) => text,
        Err(fail) if fail.not_found => return Ok(Map::new()),
        Err(fail) => return Err(unreadable(fail.message)),
    };
    let payload = pyjson::loads(&text).map_err(|e| unreadable(e.0))?;
    let runs = payload
        .as_object()
        .filter(|p| matches!(p.get("schema_version"), Some(Value::Int(1))))
        .and_then(|p| p.get("runs"))
        .and_then(Value::as_object)
        .filter(|runs| {
            runs.values().all(|sellers| {
                sellers.as_object().is_some_and(|sellers| {
                    sellers.values().all(|ids| {
                        ids.as_array()
                            .is_some_and(|ids| ids.iter().all(|id| id.as_str().is_some()))
                    })
                })
            })
        })
        .ok_or_else(|| unreadable("unsupported shape or schema version".into()))?;
    Ok(runs.clone())
}

/// Replace `notify-pending.json` with `runs`, or remove it when there are none.
pub fn write_pending(data_dir: &Path, runs: &Map) -> Result<()> {
    let path = data_dir.join(PENDING);
    if runs.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(Error::Os(pyerr::os_error(&e, Call::Os, &path)))
            }
            _ => Ok(()),
        };
    }
    atomic_write_json(
        &path,
        &Value::Object(
            crate::obj! { "schema_version" => 1i64, "runs" => Value::Object(runs.clone()) },
        ),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn temp_name_refuses_without_random_bytes() {
        let name = super::temp_name_from(|_| Err(getrandom::Error::UNSUPPORTED), "lamp-demo-", "");
        let error = name.expect_err("a name with no random bytes is predictable");
        assert!(
            error
                .to_string()
                .starts_with("No random bytes for a temporary name"),
            "{error}"
        );
    }

    #[test]
    fn create_temp_gives_up_when_every_name_is_taken() {
        // Bytes that never change give the same name each time.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tmpaaaaaaaa.tmp"), "taken").unwrap();
        let error = super::create_temp_from(|_| Ok(()), dir.path(), "tmp", ".tmp")
            .expect_err("the only name is taken");
        assert_eq!(error.to_string(), "No usable temporary file name found");
    }

    #[test]
    fn write_shard_orders_borrowed_and_fallback_ids_without_cloning() {
        let dir = tempfile::tempdir().unwrap();
        let mut shard = super::Shard::new();
        shard.insert(
            "009".into(),
            crate::obj! { "id" => "009", "title" => "nine" },
        );
        shard.insert(
            "42".into(),
            crate::obj! { "id" => 42i64, "title" => "forty-two" },
        );
        shard.insert("missing".into(), crate::obj! { "title" => "none" });
        super::write_shard(dir.path(), "sx", &shard).unwrap();
        let text = std::fs::read_to_string(dir.path().join("catalog/sx.json")).unwrap();
        assert_eq!(
            text,
            r#"{"schema_version":1,"seller":"sx","albums":[{"id":42,"title":"forty-two"},{"id":"009","title":"nine"},{"title":"none"}]}"#
        );
    }
}
