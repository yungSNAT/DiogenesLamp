// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Doctor, snapshot and restore checks.

use super::*;

#[test]
fn doctor_is_read_only_and_reports_coverage() {
    let dir = common::tmp();
    catalogue(dir.path());
    let before = tree(dir.path());
    let result = diagnose(dir.path());
    assert_eq!(result["issues"].py_str(), "[]");
    for key in ["albums", "missing_covers", "unpriced"] {
        assert!(matches!(result[key], Value::Int(1)), "{key}");
    }
    assert_eq!(before, tree(dir.path()));
    let (code, _, _) = lamp(&["--data", &dir.path().to_string_lossy(), "doctor"], None);
    assert_eq!(code, 0);
}

/// The current UTC time as a snapshot name writes it, `YYYYMMDDTHHMMSS`.
fn utc_stamp() -> String {
    const UNIX_EPOCH_ORDINAL: i64 = 719_163; // 1970-01-01 as a proleptic Gregorian ordinal.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let (y, m, d) = Date::from_ordinal(UNIX_EPOCH_ORDINAL + secs / 86_400)
        .unwrap()
        .ymd();
    let t = secs % 86_400;
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}",
        t / 3600,
        t / 60 % 60,
        t % 60
    )
}

#[test]
fn snapshot_names_carry_the_utc_time() {
    let dir = common::tmp();
    catalogue(dir.path());
    let before = utc_stamp();
    let archive = snapshot(dir.path()).unwrap();
    let after = utc_stamp();
    let name = archive.file_name().unwrap().to_str().unwrap();
    let shape = regex::Regex::new(r"^\d{8}T\d{6}-[a-z0-9_]{8}\.zip$").unwrap();
    assert!(shape.is_match(name), "{name}");
    let stamp = &name[..15];
    assert!(
        before.as_str() <= stamp && stamp <= after.as_str(),
        "{before} {name} {after}"
    );
}

#[test]
fn snapshot_restores_corrupt_metadata_and_keeps_previous_bytes() {
    let dir = common::tmp();
    catalogue(dir.path());
    let archive = snapshot(dir.path()).unwrap();
    let shard = dir.path().join("catalog/example.json");
    let original = std::fs::read(&shard).unwrap();
    write(&shard, "corrupt");
    let previous = restore(dir.path(), &archive).unwrap().unwrap();
    assert_eq!(std::fs::read(&shard).unwrap(), original);
    assert_eq!(zip_member(&previous, "catalog/example.json"), b"corrupt");
    assert_eq!(diagnose(dir.path())["issues"].py_str(), "[]");
}

#[test]
fn restore_rejects_a_snapshot_with_a_duplicate_member() {
    let dir = common::tmp();
    catalogue(dir.path());
    let archive = snapshot(dir.path()).unwrap();
    let index = zip_member(&archive, "index.json");
    let shard = zip_member(&archive, "catalog/example.json");
    // The zip writer refuses a repeated name, so write a placeholder of the
    // same length and rename it in the local and central headers. Both
    // copies are valid, so only the repeated name can make restore refuse.
    let bad = dir.path().join("bad.zip");
    make_zip(
        &bad,
        &[
            ("index.json", index),
            ("catalog/example.json", shard.clone()),
            ("catalog/examplX.json", shard),
        ],
    );
    let bytes = std::fs::read(&bad).unwrap();
    let (from, to) = (b"catalog/examplX.json", b"catalog/example.json");
    let mut renamed = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(from) {
            renamed.extend_from_slice(to);
            i += from.len();
        } else {
            renamed.push(bytes[i]);
            i += 1;
        }
    }
    assert_ne!(renamed, bytes);
    std::fs::write(&bad, renamed).unwrap();
    let before = tree(dir.path());
    assert!(restore(dir.path(), &bad).is_err());
    assert_eq!(tree(dir.path()), before);
}

#[test]
fn restore_restores_multiple_sellers_and_backs_up_previous() {
    let dir = common::tmp();
    several_sellers(dir.path());
    let archive = snapshot(dir.path()).unwrap();
    let files = [
        "index.json",
        "catalog/first.json",
        "catalog/second.json",
        "catalog/third.json",
    ];
    let originals: Vec<Vec<u8>> = files
        .iter()
        .map(|rel| std::fs::read(dir.path().join(rel)).unwrap())
        .collect();
    write(&dir.path().join("catalog/first.json"), "corrupt-first");
    write(&dir.path().join("catalog/third.json"), "corrupt-third");
    let previous = restore(dir.path(), &archive).unwrap().unwrap();
    for (rel, original) in files.iter().zip(&originals) {
        assert_eq!(std::fs::read(dir.path().join(rel)).unwrap(), *original);
    }
    assert_eq!(
        zip_member(&previous, "catalog/first.json"),
        b"corrupt-first"
    );
    assert_eq!(
        zip_member(&previous, "catalog/third.json"),
        b"corrupt-third"
    );
    assert_eq!(diagnose(dir.path())["issues"].py_str(), "[]");
}

#[test]
fn restore_rejects_a_snapshot_missing_an_indexed_shard() {
    let dir = common::tmp();
    several_sellers(dir.path());
    let archive = snapshot(dir.path()).unwrap();
    let bad = dir.path().join("missing-shard.zip");
    make_zip(
        &bad,
        &[
            ("index.json", zip_member(&archive, "index.json")),
            (
                "catalog/first.json",
                zip_member(&archive, "catalog/first.json"),
            ),
            (
                "catalog/second.json",
                zip_member(&archive, "catalog/second.json"),
            ),
        ],
    );
    let before = tree(dir.path());
    let err = restore(dir.path(), &bad).unwrap_err();
    assert!(matches!(err, lamp::errors::Error::Value(_)), "{err}");
    assert_eq!(err.to_string(), "snapshot is missing an indexed shard");
    assert_eq!(tree(dir.path()), before);
}

#[test]
fn restore_rejects_a_snapshot_with_no_index() {
    let dir = common::tmp();
    catalogue(dir.path());
    let index = std::fs::read(dir.path().join("index.json")).unwrap();
    let shard = std::fs::read(dir.path().join("catalog/example.json")).unwrap();
    let bad = dir.path().join("no-index.zip");
    make_zip(&bad, &[("catalog/example.json", shard.clone())]);
    let err = restore(dir.path(), &bad).unwrap_err();
    assert!(matches!(err, lamp::errors::Error::Value(_)), "{err}");
    assert_eq!(err.to_string(), "snapshot has no index");
    assert_eq!(std::fs::read(dir.path().join("index.json")).unwrap(), index);
    assert_eq!(
        std::fs::read(dir.path().join("catalog/example.json")).unwrap(),
        shard
    );
    assert!(!dir.path().join("snapshots").exists());
}

#[test]
fn snapshot_rejects_a_missing_indexed_shard() {
    let dir = common::tmp();
    catalogue(dir.path());
    std::fs::remove_file(dir.path().join("catalog/example.json")).unwrap();
    assert!(
        snapshot(dir.path())
            .unwrap_err()
            .to_string()
            .contains("catalog/example.json: missing indexed shard")
    );
    assert!(!dir.path().join("snapshots").exists());
}

#[test]
fn unsafe_or_incomplete_snapshot_never_changes_metadata() {
    for (name, payload) in [
        ("../outside.json", "{}"),
        ("catalog/../../outside.json", "{}"),
        ("catalog/C:bad.json", "{}"),
        ("index.json", r#"{"schema_version": 99}"#),
        (
            "index.json",
            r#"{"sellers": [{"id": "example", "shard": "catalog/example.json"}]}"#,
        ),
    ] {
        let dir = common::tmp();
        catalogue(dir.path());
        let before = std::fs::read(dir.path().join("index.json")).unwrap();
        let bad = dir.path().join("bad.zip");
        make_zip(&bad, &[(name, payload.as_bytes().to_vec())]);
        assert!(
            matches!(
                restore(dir.path(), &bad),
                Err(lamp::errors::Error::Value(_))
            ),
            "{name}"
        );
        assert_eq!(
            std::fs::read(dir.path().join("index.json")).unwrap(),
            before
        );
        assert!(!dir.path().join("snapshots").exists());
    }
}

#[test]
fn restore_rejects_metadata_the_viewer_cannot_use() {
    let cases: Vec<(&str, &str, Option<&str>)> = vec![
        ("shard", "seller", Some(r#""other""#)),
        ("shard", "seller", None),
        ("album", "seller", Some(r#""other""#)),
        ("album", "seller", None),
        ("album", "title", None),
        ("album", "album_url", None),
        ("album", "thumb", None),
        ("album", "links", None),
        (
            "album",
            "links",
            Some(r#"[{"url": "https://example.com/item"}]"#),
        ),
        (
            "album",
            "links",
            Some(r#"[{"platform": "shop", "url": ""}]"#),
        ),
        ("album", "price_evidence", Some(r#"{"candidates": {}}"#)),
        ("shard", "schema_version", Some("true")),
    ];
    for (target, field, value) in cases {
        let dir = common::tmp();
        catalogue(dir.path());
        let files = [
            dir.path().join("index.json"),
            dir.path().join("catalog/example.json"),
        ];
        let before: Vec<Vec<u8>> = files.iter().map(|p| std::fs::read(p).unwrap()).collect();
        let mut shard = read_json(&files[1]);
        let record = if target == "shard" {
            shard.as_object_mut().unwrap()
        } else {
            shard
                .as_object_mut()
                .unwrap()
                .get_mut("albums")
                .unwrap()
                .as_array_mut()
                .unwrap()[0]
                .as_object_mut()
                .unwrap()
        };
        match value {
            None => {
                record.shift_remove(field);
            }
            Some(v) => {
                record.insert(field.into(), json(v));
            }
        }
        let bad = dir.path().join("bad.zip");
        make_zip(
            &bad,
            &[
                ("index.json", before[0].clone()),
                (
                    "catalog/example.json",
                    pyjson::dumps(&shard, Style::Default).into_bytes(),
                ),
            ],
        );
        assert!(restore(dir.path(), &bad).is_err(), "{target} {field}");
        let after: Vec<Vec<u8>> = files.iter().map(|p| std::fs::read(p).unwrap()).collect();
        assert_eq!(before, after);
        assert!(!dir.path().join("snapshots").exists());
    }
}
