// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Metadata snapshots and their restore.

use super::*;

pub(super) fn snapshot_inner(root: &Path, validate: bool) -> Result<PathBuf> {
    let files = metadata_files(root)?;
    if validate {
        let index = read_metadata(&data_path(root, "index.json", false)?, "index.json")?;
        for seller in sellers_of(&index) {
            let shard = seller.get("shard").map(Value::py_str).unwrap_or_default();
            if !data_path(root, &shard, false)?.is_file() {
                return value(format!("{shard}: missing indexed shard"));
            }
        }
        for (relative, path) in &files {
            read_metadata(path, relative)?;
        }
    }
    let directory = root.join("snapshots");
    if let Err(e) = std::fs::create_dir(&directory)
        && !(e.kind() == std::io::ErrorKind::AlreadyExists && directory.is_dir())
    {
        return Err(Error::Os(pyerr::os_error(&e, Call::Os, &directory)));
    }
    if !pyerr::resolve(&directory).starts_with(pyerr::resolve(root)) {
        return value("snapshot directory escapes data directory");
    }
    let name = format!(
        "{}-{}.zip",
        jiff::Timestamp::now().strftime("%Y%m%dT%H%M%S"),
        random_hex(8)
    );
    let path = directory.join(name);
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| Error::Os(pyerr::os_error(&e, Call::Open, &path)))?;
    let written = (|| -> Result<()> {
        let mut archive = zip::ZipWriter::new(file);
        for (relative, source) in &files {
            let data = pyerr::read_bytes(source).map_err(|f| Error::Os(f.message))?;
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .last_modified_time(zip_time(source));
            archive
                .start_file(relative.as_str(), options)
                .map_err(|e| Error::Os(e.to_string()))?;
            archive
                .write_all(&data)
                .map_err(|e| Error::Os(e.to_string()))?;
        }
        archive.finish().map_err(|e| Error::Os(e.to_string()))?;
        Ok(())
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}

/// Save a bounded metadata snapshot (covers excluded).
pub fn snapshot(root: &Path) -> Result<PathBuf> {
    let _lock = CatalogueLock::acquire(root)?;
    snapshot_inner(root, true)
}

/// Restore metadata from a snapshot; returns where the previous files went.
pub fn restore(root: &Path, archive_path: &Path) -> Result<Option<PathBuf>> {
    let _lock = CatalogueLock::acquire(root)?;
    let file = std::fs::File::open(archive_path)
        .map_err(|e| Error::Os(pyerr::os_error(&e, Call::Open, archive_path)))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|_| Error::BadZip("File is not a zip file".into()))?;
    let mut total = 0u64;
    let mut names = Vec::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index_raw(i)
            .map_err(|_| Error::BadZip("File is not a zip file".into()))?;
        total += entry.size();
        names.push(entry.name().map(|n| n.into_owned()).unwrap_or_default());
    }
    if names.len() > MAX_METADATA_FILES || total > MAX_METADATA_BYTES {
        return value("snapshot exceeds recovery limits");
    }
    let has_duplicate_names = archive.has_duplicate_names();
    let mut records: Vec<(String, Value)> = Vec::with_capacity(names.len());
    let mut by_name: std::collections::HashMap<&str, usize> =
        std::collections::HashMap::with_capacity(names.len());
    for (i, name) in names.iter().enumerate() {
        data_path(root, name, false)?;
        if has_duplicate_names || by_name.insert(name.as_str(), records.len()).is_some() {
            return value("duplicate snapshot member");
        }
        let mut entry = archive
            .by_index(i)
            .map_err(|e| Error::BadZip(e.to_string()))?;
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(|_| {
            Error::BadZip(format!("Bad CRC-32 for file {}", crate::pystr::repr(name)))
        })?;
        let parsed = pyjson::loads_bytes(&data).map_err(Error::Value)?;
        validate_metadata(&parsed, name)?;
        records.push((name.clone(), parsed));
    }
    let Some(&index_pos) = by_name.get("index.json") else {
        return value("snapshot has no index");
    };
    let index = &records[index_pos].1;
    for seller in sellers_of(index) {
        let shard = seller.get("shard").map(Value::py_str).unwrap_or_default();
        if !by_name.contains_key(shard.as_str()) {
            return value("snapshot is missing an indexed shard");
        }
    }
    let previous = if metadata_files(root)?.is_empty() {
        None
    } else {
        Some(snapshot_inner(root, false)?)
    };
    for (relative, payload) in &records {
        if relative != "index.json" {
            atomic_write_json(&data_path(root, relative, false)?, payload)?;
        }
    }
    atomic_write_json(&data_path(root, "index.json", false)?, index)?;
    Ok(previous)
}
