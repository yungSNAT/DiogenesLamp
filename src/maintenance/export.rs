// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! CSV and static-site export.

use super::*;

/// `lamp export` columns, in the viewer's CSV order where the CLI has the
/// data; the viewer's kind and agent links are computed in the browser.
pub const EXPORT_COLUMNS: [&str; 11] = [
    "seller",
    "album_id",
    "title",
    "currency",
    "price",
    "details_checked",
    "album_url",
    "purchase_links",
    "description",
    "first_seen",
    "gone_since",
];

/// `lamp export`: one row per selected album, in index and shard order, with
/// the `EXPORT_COLUMNS` fields. `since` (YYYY-MM-DD) keeps the albums whose
/// `first_seen` date, the local date of the run that first stored them, is
/// that day or later; a `first_seen` with no readable date leaves the album
/// out. An unknown price, date or text is null.
pub fn export_rows(root: &Path, since: Option<&str>) -> Result<Vec<Map>> {
    let since = match since.map(|day| (day, crate::isodate::parse_date(day))) {
        None => None,
        Some((_, Some(date))) => Some(date.ordinal),
        Some((day, None)) => return value(format!("not a date: {day}")),
    };
    let mut rows = Vec::new();
    for album in selected_albums(root)? {
        if let Some(since) = since {
            let first_day = match album.get("first_seen") {
                Some(Value::Str(text)) => crate::isodate::parse_datetime(text)
                    .map(|(local, _)| local.div_euclid(86_400_000_000)),
                _ => None,
            };
            if first_day.is_none_or(|day| day < since) {
                continue;
            }
        }
        rows.push(export_row(&album));
    }
    Ok(rows)
}

/// One `lamp export` row for an album.
fn export_row(album: &Map) -> Map {
    let field = |key: &str| album.get(key).cloned().unwrap_or(Value::Null);
    let price = match album.get("price") {
        Some(p) if p.truthy() => p.clone(),
        _ => Value::Null,
    };
    let links: Vec<Value> = album
        .get("links")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|l| l.as_object().and_then(|l| l.get("url")).cloned())
        .collect();
    let values = [
        field("seller"),
        id_of(album).into(),
        field("title"),
        "CNY".into(),
        price,
        field("updated_at"),
        field("album_url"),
        Value::Array(links),
        field("description"),
        field("first_seen"),
        field("gone_since"),
    ];
    EXPORT_COLUMNS
        .iter()
        .map(|c| c.to_string())
        .zip(values)
        .collect()
}

/// `lamp scrape --notify`: the albums the runs at `runs` (their timestamps)
/// stored for the first time (`new_ids`, the (seller, album id) pairs they
/// reported as new) or changed, as `export_rows` rows plus `new` and
/// `changes`, the field, before and after of each history entry those runs
/// recorded. Every album in the shards
/// the index read counts, duplicates of another listing included: each is a
/// seller's own copy, with its own price. A seller whose shard the index
/// could not read has no `album_ids` and is left out.
pub fn run_rows(
    root: &Path,
    runs: &std::collections::HashSet<String>,
    new_ids: &std::collections::HashSet<(String, String)>,
) -> Result<Vec<Map>> {
    let index = read_metadata(&data_path(root, "index.json", false)?, "index.json")?;
    let mut rows = Vec::new();
    for seller in sellers_of(&index) {
        if !matches!(seller.get("album_ids"), Some(Value::Array(_))) {
            continue;
        }
        let id = seller.get("id").map(Value::py_str).unwrap_or_default();
        let relative = seller.get("shard").map(Value::py_str).unwrap_or_default();
        let shard = read_metadata(&data_path(root, &relative, false)?, &relative)?;
        for album in albums_of(&shard) {
            let new = new_ids.contains(&(id.clone(), id_of(&album)));
            let changes: Vec<Value> = album
                .get("history")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_object)
                .filter(|entry| {
                    entry
                        .get("at")
                        .and_then(Value::as_str)
                        .is_some_and(|at| runs.contains(at))
                })
                .map(|entry| {
                    let field = |key: &str| entry.get(key).cloned().unwrap_or(Value::Null);
                    Value::Object(crate::obj! {
                        "field" => field("field"),
                        "before" => field("before"),
                        "after" => field("after"),
                    })
                })
                .collect();
            if !new && changes.is_empty() {
                continue;
            }
            let mut row = export_row(&album);
            row.insert("new".into(), new.into());
            row.insert("changes".into(), Value::Array(changes));
            rows.push(row);
        }
    }
    Ok(rows)
}

/// A CSV cell as the viewer writes one: quoted, with a leading `'` before a
/// value a spreadsheet would read as a formula, by its full-width signs too.
fn csv_cell(value: &Value) -> String {
    let text = match value {
        Value::Null => String::new(),
        Value::Array(items) => items
            .iter()
            .map(Value::py_str)
            .collect::<Vec<_>>()
            .join(" "),
        other => other.py_str(),
    };
    // JavaScript's \s: Unicode White_Space without U+0085, plus U+FEFF.
    let formula = text
        .trim_start_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
        .starts_with([
            '=', '+', '@', '-', '\u{ff1d}', '\u{ff0b}', '\u{ff20}', '\u{ff0d}',
        ])
        || text.starts_with(['\t', '\r', '\n']);
    let text = if formula { format!("'{text}") } else { text };
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// Rows as the viewer's CSV export writes them: a byte order mark, a header
/// row, then one line per row, each ending in CRLF.
pub fn export_csv(rows: &[Map]) -> String {
    let header: Vec<Value> = EXPORT_COLUMNS.iter().map(|c| Value::from(*c)).collect();
    let mut csv = String::from("\u{feff}");
    let row = |r: &Map| {
        EXPORT_COLUMNS
            .iter()
            .map(|c| r.get(*c).cloned().unwrap_or(Value::Null))
            .collect()
    };
    for cells in std::iter::once(header).chain(rows.iter().map(row)) {
        let line: Vec<String> = cells.iter().map(csv_cell).collect();
        csv.push_str(&line.join(","));
        csv.push_str("\r\n");
    }
    csv
}

/// What `lamp export --site` wrote.
pub struct Site {
    pub sellers: usize,
    pub covers: usize,
    /// Covers the shards name that are not cached; the viewer shows none.
    pub missing_covers: usize,
}

/// `lamp export --site`: the viewer and the catalogue it reads as static
/// files for a web host, such as one a phone can reach. `dir` gets the
/// bundled viewer, its index.html carrying the policy `lamp serve` sends as
/// a header, and under data/ the index, every indexed shard, the cached
/// covers the shards name and the operator's aliases.json when there is one;
/// snapshots, run summaries and sources stay behind. The catalogue is locked
/// and checked before anything is written. `dir` must be new or empty and
/// outside the data directory.
pub fn export_site(root: &Path, dir: &Path) -> Result<Site> {
    let _lock = CatalogueLock::acquire(root)?;
    let os = |e: std::io::Error, path: &Path| Error::Os(pyerr::os_error(&e, Call::Os, path));
    // Checked and written by one resolved path, so `missing/../site` neither
    // fails nor makes `missing`. A relative path without a readable working
    // folder is an error, not a folder at the filesystem root.
    let dir = &pyerr::resolve(&std::path::absolute(dir).map_err(|e| os(e, dir))?);
    if pyerr::is_relative_to(dir, &pyerr::resolve(root)) {
        return value("the site folder must be outside the data directory");
    }
    match std::fs::read_dir(dir) {
        Ok(mut entries) => {
            if let Some(entry) = entries.next() {
                entry.map_err(|e| os(e, dir))?;
                return value(format!("{}: folder is not empty", pyerr::path_str(dir)));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(os(e, dir)),
    }
    let index = data_path(root, "index.json", false)?;
    let sellers = sellers_of(&read_metadata(&index, "index.json")?);
    let mut copies = vec![(index, "index.json".to_string())];
    let mut covers = std::collections::BTreeSet::new();
    let mut missing = std::collections::BTreeSet::new();
    for seller in &sellers {
        let relative = seller.get("shard").map(Value::py_str).unwrap_or_default();
        let shard = data_path(root, &relative, false)?;
        for album in albums_of(&read_metadata(&shard, &relative)?) {
            if let Some(Value::Str(thumb)) = album.get("thumb")
                && !thumb.is_empty()
            {
                if data_path(root, thumb, true)?.is_file() {
                    covers.insert(thumb.clone());
                } else {
                    missing.insert(thumb.clone());
                }
            }
        }
        copies.push((shard, relative));
    }
    // Not followed through a link: the site may carry only the data
    // directory's own file.
    let aliases = root.join("aliases.json");
    let found = match std::fs::symlink_metadata(&aliases) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        other => Some(other.map_err(|e| os(e, &aliases))?),
    };
    if let Some(meta) = found {
        if !meta.is_file() {
            return value("aliases.json is not a regular file");
        }
        if meta.len() > MAX_METADATA_BYTES {
            return value("aliases.json exceeds 256 MB");
        }
        copies.push((aliases, "aliases.json".into()));
    }
    for cover in &covers {
        copies.push((data_path(root, cover, true)?, cover.clone()));
    }
    // A failure partway removes exactly what this export made, so a file
    // another program puts in the folder meanwhile stays.
    let mut made = Made::default();
    write_site(dir, &copies, &mut made).inspect_err(|_| made.undo())?;
    Ok(Site {
        sellers: sellers.len(),
        covers: covers.len(),
        missing_covers: missing.len(),
    })
}
