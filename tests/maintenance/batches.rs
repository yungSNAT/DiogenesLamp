// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Cover batches across sellers.

use super::*;

fn prepared(root: &Path, seller: &str) -> Vec<String> {
    let shard = read_json(&root.join(format!("catalog/{seller}.json")));
    obj(&shard)["albums"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            obj(a)
                .get("cover_prepared")
                .map_or("0".into(), Value::py_str)
        })
        .collect()
}

#[test]
fn cover_limit_leaves_later_shards_untouched_after_validating_the_snapshot() {
    for (limit, rewritten) in [
        (0, [false, false, false]),
        (1, [true, false, false]),
        (2, [true, false, false]),
        (3, [true, true, false]),
        (9, [true, true, true]),
    ] {
        let dir = common::tmp();
        let root = dir.path();
        several_sellers(root);
        let names = [
            "index.json",
            "catalog/first.json",
            "catalog/second.json",
            "catalog/third.json",
        ];
        let before: Vec<Vec<u8>> = names
            .iter()
            .map(|n| std::fs::read(root.join(n)).unwrap())
            .collect();
        let result = prepare_covers(root, limit).unwrap();
        assert!(pyjson::py_eq(
            &result["processed"],
            &Value::Int(limit.min(6))
        ));
        assert_eq!(result["errors"].py_str(), "[]");
        // A batch that prepares nothing changes nothing, so it has no snapshot.
        if limit == 0 {
            assert!(matches!(result["snapshot"], Value::Null));
        } else {
            let snapshot = PathBuf::from(result["snapshot"].py_str());
            for (name, bytes) in names.iter().zip(&before) {
                assert_eq!(&zip_member(&snapshot, name), bytes);
            }
        }
        let all: Vec<String> = ["first", "second", "third"]
            .iter()
            .flat_map(|s| prepared(root, s))
            .collect();
        let expected: Vec<String> = (0..6)
            .map(|i| if i < limit { "1".into() } else { "0".into() })
            .collect();
        assert_eq!(all, expected, "limit {limit}");
        assert_eq!(std::fs::read(root.join("index.json")).unwrap(), before[0]);
        for (i, changed) in rewritten.iter().enumerate() {
            if !changed {
                assert_eq!(
                    std::fs::read(root.join(names[i + 1])).unwrap(),
                    before[i + 1]
                );
            }
        }
    }
}

#[test]
fn a_cover_batch_with_nothing_left_to_prepare_writes_no_snapshot() {
    let dir = common::tmp();
    several_sellers(dir.path());
    let snapshots = || {
        std::fs::read_dir(dir.path().join("snapshots"))
            .unwrap()
            .count()
    };
    let first = prepare_covers(dir.path(), 9).unwrap();
    assert!(matches!(first["processed"], Value::Int(6)));
    assert_eq!(snapshots(), 1);
    let again = prepare_covers(dir.path(), 9).unwrap();
    assert!(matches!(again["processed"], Value::Int(0)));
    assert!(matches!(again["snapshot"], Value::Null));
    assert_eq!(snapshots(), 1);
}

#[test]
fn cover_batches_resume_across_sellers() {
    let dir = common::tmp();
    several_sellers(dir.path());
    for expected in [["1", "0"], ["1", "1"]] {
        assert!(matches!(
            prepare_covers(dir.path(), 1).unwrap()["processed"],
            Value::Int(1)
        ));
        assert_eq!(prepared(dir.path(), "first"), expected);
    }
    assert!(matches!(
        prepare_covers(dir.path(), 1).unwrap()["processed"],
        Value::Int(1)
    ));
    assert_eq!(prepared(dir.path(), "second"), ["1", "0"]);
}

#[test]
fn failed_cover_attempt_consumes_the_batch_and_remains_retryable() {
    let dir = common::tmp();
    several_sellers(dir.path());
    write(&dir.path().join("thumbs/first/1.png"), "not an image");
    let before: Vec<Vec<u8>> = ["first", "second", "third"]
        .iter()
        .map(|s| std::fs::read(dir.path().join(format!("catalog/{s}.json"))).unwrap())
        .collect();
    for _ in 0..2 {
        let result = prepare_covers(dir.path(), 1).unwrap();
        assert!(matches!(result["processed"], Value::Int(1)));
        assert_eq!(result["errors"].as_array().unwrap().len(), 1);
        let after: Vec<Vec<u8>> = ["first", "second", "third"]
            .iter()
            .map(|s| std::fs::read(dir.path().join(format!("catalog/{s}.json"))).unwrap())
            .collect();
        assert_eq!(before, after);
    }
}

#[test]
fn missing_covers_are_counted_without_using_the_batch_or_a_snapshot() {
    let dir = common::tmp();
    several_sellers(dir.path());
    for id in [1, 2] {
        std::fs::remove_file(dir.path().join(format!("thumbs/first/{id}.png"))).unwrap();
    }
    let first = prepare_covers(dir.path(), 1).unwrap();
    assert!(matches!(first["processed"], Value::Int(1)));
    assert_eq!(first["errors"].py_str(), "[]");
    assert_eq!(prepared(dir.path(), "second"), ["1", "0"]);
    assert!(matches!(first["missing_covers"], Value::Int(2)));
    prepare_covers(dir.path(), 9).unwrap();
    let again = prepare_covers(dir.path(), 9).unwrap();
    assert!(matches!(again["processed"], Value::Int(0)));
    assert!(matches!(again["missing_covers"], Value::Int(2)));
    assert_eq!(again["errors"].py_str(), "[]");
    assert!(matches!(again["snapshot"], Value::Null));
    assert_eq!(
        std::fs::read_dir(dir.path().join("snapshots"))
            .unwrap()
            .count(),
        2
    );
}

#[test]
fn cover_limit_preserves_validation_of_later_shards() {
    let dir = common::tmp();
    several_sellers(dir.path());
    write(&dir.path().join("catalog/third.json"), "invalid");
    let before = tree(dir.path());
    assert!(prepare_covers(dir.path(), 1).is_err());
    for (path, bytes) in &before {
        assert!(
            std::fs::read(path).unwrap() == *bytes,
            "{} changed",
            path.display()
        );
    }
    assert!(!dir.path().join("snapshots").exists());
}
