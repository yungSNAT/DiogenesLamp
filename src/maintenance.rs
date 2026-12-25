// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Read-only diagnosis and explicit local metadata recovery.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::covers::{cover_facts, resize_cover};
use crate::errors::{Error, Result, value};
use crate::locking::CatalogueLock;
use crate::pyerr::{self, Call};
use crate::pyjson::{self, Map, Value};
use crate::schema::{canonical_album, data_path, validate_metadata};
use crate::storage::{atomic_write_json, create_temp, truthy};

mod covers;
mod export;
mod snapshot;
pub use covers::{find_photo, find_photo_bytes, find_photo_crop, prepare_covers};
pub use export::{EXPORT_COLUMNS, Site, export_csv, export_rows, export_site, run_rows};
use snapshot::snapshot_inner;
pub use snapshot::{restore, snapshot};

pub const MAX_METADATA_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_METADATA_FILES: usize = 10000;

fn stat_len(path: &Path) -> Result<u64> {
    std::fs::metadata(path)
        .map(|m| m.len())
        .map_err(|e| Error::Os(pyerr::os_error(&e, Call::Os, path)))
}

pub fn read_metadata(path: &Path, relative: &str) -> Result<Value> {
    if stat_len(path)? > MAX_METADATA_BYTES {
        return value("metadata file exceeds 256 MB");
    }
    let text = pyerr::read_text(path).map_err(|f| Error::Os(f.message))?;
    let parsed = pyjson::loads(&text).map_err(|e| Error::Value(e.0))?;
    validate_metadata(&parsed, relative)?;
    Ok(parsed)
}

/// `sorted(dir.glob("*.json"))`: case-insensitive matching and ordering on
/// Windows, as pathlib does there. A missing folder holds none; one that
/// cannot be listed is an error, so no caller takes part of it for the whole.
fn json_files(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let entries = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries.and_then(Iterator::collect::<std::io::Result<Vec<_>>>),
    };
    let mut names: Vec<String> = entries
        .map_err(|e| Error::Os(pyerr::os_error(&e, Call::Os, dir)))?
        .into_iter()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| {
            if cfg!(windows) {
                name.to_lowercase().ends_with(".json")
            } else {
                name.ends_with(".json")
            }
        })
        .collect();
    if cfg!(windows) {
        names.sort_by_key(|n| n.to_lowercase());
    } else {
        names.sort();
    }
    Ok(names
        .into_iter()
        .map(|n| (n.clone(), dir.join(n)))
        .collect())
}

/// Metadata files as (relative posix path, path), plus total byte size.
pub(super) fn metadata_files_sized(root: &Path) -> Result<(Vec<(String, PathBuf)>, u64)> {
    let mut files = Vec::new();
    let index = root.join("index.json");
    if index.exists() {
        files.push(("index.json".to_string(), index));
    }
    for dir in ["catalog", "runs"] {
        for (name, path) in json_files(&root.join(dir))? {
            files.push((format!("{dir}/{name}"), path));
        }
    }
    if files.len() > MAX_METADATA_FILES {
        return value("too many metadata files");
    }
    for (relative, _) in &files {
        data_path(root, relative, false)?;
    }
    let mut total = 0u64;
    for (_, path) in &files {
        total += stat_len(path)?;
    }
    if total > MAX_METADATA_BYTES {
        return value("metadata exceeds 256 MB");
    }
    Ok((files, total))
}

/// Metadata files as (relative posix path, path).
pub fn metadata_files(root: &Path) -> Result<Vec<(String, PathBuf)>> {
    Ok(metadata_files_sized(root)?.0)
}

fn sellers_of(index: &Value) -> Vec<Map> {
    index
        .as_object()
        .and_then(|m| m.get("sellers"))
        .and_then(Value::as_array)
        .map(|s| s.iter().filter_map(|v| v.as_object().cloned()).collect())
        .unwrap_or_default()
}

fn albums_of(shard: &Value) -> Vec<Map> {
    shard
        .as_object()
        .and_then(|m| m.get("albums"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_object().cloned()).collect())
        .unwrap_or_default()
}

fn id_of(album: &Map) -> String {
    album.get("id").map(Value::py_str).unwrap_or_default()
}

/// The albums the index selects, seller by seller in index and shard order:
/// those in a seller's `album_ids`, or all of its shard's albums in an
/// older index without them. A missing or invalid index or shard, or an
/// indexed album missing from its shard, is an error, so a reader never
/// works from part of the catalogue.
pub fn selected_albums(root: &Path) -> Result<Vec<Map>> {
    let index = read_metadata(&data_path(root, "index.json", false)?, "index.json")?;
    let mut selected = Vec::new();
    for seller in sellers_of(&index) {
        let relative = seller.get("shard").map(Value::py_str).unwrap_or_default();
        let albums = albums_of(&read_metadata(
            &data_path(root, &relative, false)?,
            &relative,
        )?);
        let Some(Value::Array(ids)) = seller.get("album_ids") else {
            selected.extend(albums);
            continue;
        };
        let ids: std::collections::HashSet<String> = ids.iter().map(Value::py_str).collect();
        let before = selected.len();
        selected.extend(albums.into_iter().filter(|a| ids.contains(&id_of(a))));
        if selected.len() - before != ids.len() {
            return value(format!("{relative}: indexed album missing from shard"));
        }
    }
    Ok(selected)
}

pub fn diagnose(root: &Path) -> Map {
    let mut counts: Vec<(&str, i128)> = vec![
        ("albums", 0),
        ("unadmitted", 0),
        ("missing_covers", 0),
        ("unpriced", 0),
        ("without_detail_date", 0),
        ("without_description", 0),
        ("links_truncated", 0),
        ("gone", 0),
        ("detail_failures", 0),
    ];
    let mut issues: Vec<String> = Vec::new();
    let add = |counts: &mut Vec<(&str, i128)>, key: &str, n: i128| {
        if let Some(entry) = counts.iter_mut().find(|(k, _)| *k == key) {
            entry.1 += n;
        }
    };
    let index = data_path(root, "index.json", false).and_then(|p| read_metadata(&p, "index.json"));
    match index {
        Err(e) => issues.push(format!("index.json: {e}")),
        Ok(index) => {
            let selected_index = matches!(
                index.as_object().and_then(|m| m.get("selection_version")),
                Some(Value::Int(1))
            );
            let mut ids: std::collections::HashSet<String> = Default::default();
            for seller in sellers_of(&index) {
                let relative = seller.get("shard").map(Value::py_str).unwrap_or_default();
                let outcome = (|| -> Result<()> {
                    let shard = read_metadata(&data_path(root, &relative, false)?, &relative)?;
                    let albums = albums_of(&shard);
                    let selected: std::collections::HashSet<String> = match seller.get("album_ids")
                    {
                        Some(Value::Array(items)) => items.iter().map(Value::py_str).collect(),
                        _ => albums.iter().map(id_of).collect(),
                    };
                    let present: std::collections::HashSet<String> =
                        albums.iter().map(id_of).collect();
                    if !selected.is_subset(&present) {
                        issues.push(format!("{relative}: indexed album missing from shard"));
                    }
                    let count = albums
                        .iter()
                        .filter(|a| selected.contains(&id_of(a)) && !truthy(a, "gone_since"))
                        .count();
                    if let Some(listed) = seller.get("album_count")
                        && !pyjson::py_eq(listed, &Value::from(count))
                    {
                        issues.push(format!("{relative}: index count differs from shard"));
                    }
                    for album in &albums {
                        add(&mut counts, "albums", 1);
                        let admitted = canonical_album(album);
                        add(&mut counts, "unadmitted", i128::from(!admitted));
                        let id = id_of(album);
                        if selected_index && selected.contains(&id) && !admitted {
                            issues
                                .push(format!("{relative}: selected album is inadmissible: {id}"));
                        }
                        if ids.contains(&id) {
                            issues.push(format!(
                                "{relative}: duplicate album ID across shards: {id}"
                            ));
                        }
                        ids.insert(id);
                        add(&mut counts, "unpriced", i128::from(!truthy(album, "price")));
                        add(&mut counts, "gone", i128::from(truthy(album, "gone_since")));
                        add(
                            &mut counts,
                            "without_detail_date",
                            i128::from(!truthy(album, "updated_at")),
                        );
                        add(
                            &mut counts,
                            "without_description",
                            i128::from(!album.contains_key("description")),
                        );
                        add(
                            &mut counts,
                            "links_truncated",
                            i128::from(truthy(album, "links_truncated")),
                        );
                        if let Some(Value::Str(thumb)) = album.get("thumb")
                            && !thumb.is_empty()
                            && !data_path(root, thumb, true)?.is_file()
                        {
                            add(&mut counts, "missing_covers", 1);
                        }
                    }
                    let run_relative = format!(
                        "runs/{}.json",
                        seller.get("id").map(Value::py_str).unwrap_or_default()
                    );
                    let run_path = data_path(root, &run_relative, false)?;
                    if run_path.exists() {
                        let run = read_metadata(&run_path, &run_relative)?;
                        let failed = run
                            .as_object()
                            .and_then(|m| m.get("failed_ids"))
                            .and_then(Value::as_array)
                            .map_or(0, Vec::len);
                        add(&mut counts, "detail_failures", failed as i128);
                    }
                    Ok(())
                })();
                if let Err(e) = outcome {
                    issues.push(format!("{relative}: {e}"));
                }
            }
        }
    }
    let mut report = crate::obj! { "schema_version" => 1i64 };
    for (key, n) in counts {
        report.insert(key.into(), Value::Int(n));
    }
    report.insert(
        "issues".into(),
        Value::Array(issues.into_iter().map(Value::Str).collect()),
    );
    report
}

fn zip_time(path: &Path) -> zip::DateTime {
    let local = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|modified| jiff::ZonedDateTime::try_from(modified).ok())
        .unwrap_or_else(jiff::ZonedDateTime::now);
    zip::DateTime::from_date_and_time(
        local.year().clamp(1980, 2107) as u16,
        local.month() as u8,
        local.day() as u8,
        local.hour() as u8,
        local.minute() as u8,
        local.second() as u8,
    )
    .unwrap_or_default()
}

/// The folders and files `lamp export --site` created, in order.
#[derive(Default)]
struct Made {
    dirs: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

impl Made {
    /// `path` and any missing ancestors, each recorded as it is made.
    fn dir(&mut self, path: &Path) -> Result<()> {
        let mut missing = Vec::new();
        let mut next = Some(path);
        while let Some(p) = next.filter(|p| !p.as_os_str().is_empty() && !p.exists()) {
            missing.push(p.to_path_buf());
            next = p.parent();
        }
        for p in missing.into_iter().rev() {
            std::fs::create_dir(&p).map_err(|e| Error::Os(pyerr::os_error(&e, Call::Os, &p)))?;
            self.dirs.push(p);
        }
        Ok(())
    }

    /// A new file at `target` holding `bytes`; one already there is an error.
    fn file(&mut self, target: &Path, bytes: &mut dyn Read) -> Result<()> {
        target.parent().map_or(Ok(()), |parent| self.dir(parent))?;
        let error = |e: std::io::Error| Error::Os(pyerr::os_error(&e, Call::Open, target));
        let mut out = std::fs::File::create_new(target).map_err(error)?;
        self.files.push(target.to_path_buf());
        std::io::copy(bytes, &mut out).map_err(error)?;
        Ok(())
    }

    /// Removes the files, then each folder left empty, newest first.
    fn undo(&self) {
        for file in self.files.iter().rev() {
            let _ = std::fs::remove_file(file);
        }
        for dir in self.dirs.iter().rev() {
            let _ = std::fs::remove_dir(dir);
        }
    }
}

/// The viewer, its index.html carrying the policy, and `copies` under data/.
fn write_site(dir: &Path, copies: &[(PathBuf, String)], made: &mut Made) -> Result<()> {
    made.dir(dir)?;
    const CHARSET: &str = "<meta charset=\"utf-8\">";
    for (name, bytes) in crate::viewer::FILES {
        let policy;
        let bytes = if *name == "index.html" {
            let html = std::str::from_utf8(bytes)
                .ok()
                .filter(|html| html.contains(CHARSET))
                .ok_or_else(|| Error::Value("viewer index.html has no charset tag".into()))?;
            policy = html.replacen(
                CHARSET,
                &format!(
                    "{CHARSET}\n<meta http-equiv=\"Content-Security-Policy\" content=\"{}\">",
                    crate::serve::CSP
                ),
                1,
            );
            policy.as_bytes()
        } else {
            bytes
        };
        made.file(&dir.join(name), &mut &bytes[..])?;
    }
    for (source, relative) in copies {
        let mut file = std::fs::File::open(source)
            .map_err(|e| Error::Os(pyerr::os_error(&e, Call::Open, source)))?;
        made.file(&dir.join("data").join(relative), &mut file)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zip member carries its file's modified time as local wall time.
    #[test]
    fn zip_time_is_the_local_modified_time() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("a.json");
        let file = std::fs::File::create(&path).unwrap();
        // 2027-01-15T08:00:00Z.
        let modified = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000);
        file.set_modified(modified).unwrap();
        let time = zip_time(&path);
        assert_eq!((time.year(), time.month()), (2027, 1));
        assert!((14..=16).contains(&time.day()), "{time:?}");
        #[cfg(unix)]
        if crate::cli::tests::rerun_in_utc_plus_0530(
            "maintenance::tests::zip_time_is_the_local_modified_time",
        ) {
            let fields = (time.day(), time.hour(), time.minute(), time.second());
            assert_eq!(fields, (15, 13, 30, 0));
        }
    }

    /// A failed site export removes only what it made: a file another
    /// program put in the folder meanwhile stays, with the folders holding it.
    #[test]
    fn undo_removes_only_what_the_export_made() {
        let tmp = tempfile::tempdir().unwrap();
        let site = tmp.path().join("site");
        let mut made = Made::default();
        made.file(&site.join("data/catalog/one.json"), &mut &b"{}"[..])
            .unwrap();
        made.file(&site.join("index.html"), &mut &b"x"[..]).unwrap();
        std::fs::write(site.join("data/theirs.txt"), b"keep").unwrap();
        assert!(
            made.file(&site.join("data/theirs.txt"), &mut &b"y"[..])
                .is_err()
        );
        made.undo();
        assert_eq!(
            std::fs::read(site.join("data/theirs.txt")).unwrap(),
            b"keep"
        );
        assert!(!site.join("index.html").exists());
        assert!(!site.join("data/catalog").exists());
    }
}
