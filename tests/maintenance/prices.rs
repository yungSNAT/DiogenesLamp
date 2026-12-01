// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Doctor field counts and metadata price rules.

use super::*;

#[test]
fn doctor_counts_missing_descriptions_and_rejects_malformed_fields() {
    let dir = common::tmp();
    catalogue(dir.path());
    assert!(matches!(
        diagnose(dir.path())["without_description"],
        Value::Int(1)
    ));
    let mut shard = read_json(&dir.path().join("catalog/example.json"));
    {
        let album = shard
            .as_object_mut()
            .unwrap()
            .get_mut("albums")
            .unwrap()
            .as_array_mut()
            .unwrap()[0]
            .as_object_mut()
            .unwrap();
        album.insert("description".into(), "kept".into());
        album.insert("description_truncated".into(), true.into());
        album.insert("links_truncated".into(), true.into());
    }
    validate_metadata(&shard, "catalog/example.json").unwrap();
    atomic_write_json(&dir.path().join("catalog/example.json"), &shard).unwrap();
    assert!(matches!(
        diagnose(dir.path()).get("links_truncated"),
        Some(Value::Int(1))
    ));
    for (field, bad) in [
        ("description", "5"),
        ("description_truncated", r#""yes""#),
        ("links_truncated", r#""yes""#),
    ] {
        let mut broken = shard.clone();
        broken
            .as_object_mut()
            .unwrap()
            .get_mut("albums")
            .unwrap()
            .as_array_mut()
            .unwrap()[0]
            .as_object_mut()
            .unwrap()
            .insert(field.into(), json(bad));
        assert!(
            validate_metadata(&broken, "catalog/example.json").is_err(),
            "{field}"
        );
    }
}

fn with_price(root: &Path, price: &str) -> Value {
    let mut shard = read_json(&root.join("catalog/example.json"));
    shard
        .as_object_mut()
        .unwrap()
        .get_mut("albums")
        .unwrap()
        .as_array_mut()
        .unwrap()[0]
        .as_object_mut()
        .unwrap()
        .insert("price".into(), json(price));
    shard
}

#[test]
fn metadata_price_rules() {
    let dir = common::tmp();
    catalogue(dir.path());
    let big = format!("1{}", "0".repeat(308));
    let max_int = format!("{:.0}", f64::MAX);
    let max_int_plus = {
        let mut digits: Vec<u8> = max_int.bytes().collect();
        let last = digits.len() - 1;
        digits[last] += 1;
        String::from_utf8(digits).unwrap()
    };
    for ok in [
        "0",
        "-0.0",
        "1",
        "12.5",
        big.as_str(),
        "1.7976931348623157e308",
        max_int.as_str(),
        max_int_plus.as_str(),
    ] {
        validate_metadata(&with_price(dir.path(), ok), "catalog/example.json")
            .unwrap_or_else(|e| panic!("{ok}: {e}"));
    }
    let huge = format!("1{}", "0".repeat(400));
    for bad in [
        "true",
        "false",
        "null",
        r#""1""#,
        "[]",
        "{}",
        "-1",
        "-0.1",
        "NaN",
        "Infinity",
        "-Infinity",
        huge.as_str(),
        &format!("-{huge}"),
    ] {
        let err = validate_metadata(&with_price(dir.path(), bad), "catalog/example.json")
            .unwrap_err()
            .to_string();
        assert!(err.contains("invalid price"), "{bad}: {err}");
    }
    let mut missing = read_json(&dir.path().join("catalog/example.json"));
    missing
        .as_object_mut()
        .unwrap()
        .get_mut("albums")
        .unwrap()
        .as_array_mut()
        .unwrap()[0]
        .as_object_mut()
        .unwrap()
        .shift_remove("price");
    validate_metadata(&missing, "catalog/example.json").unwrap();
}

#[test]
fn maintenance_reports_invalid_price_without_changing_metadata() {
    let huge = format!("1{}", "0".repeat(400));
    for command in ["doctor", "snapshot", "restore"] {
        for price in [huge.as_str(), "-1"] {
            let dir = common::tmp();
            catalogue(dir.path());
            let files = [
                dir.path().join("index.json"),
                dir.path().join("catalog/example.json"),
            ];
            let shard = with_price(dir.path(), price);
            let data = dir.path().to_string_lossy().into_owned();
            let mut args = vec!["--data".to_string(), data, command.to_string()];
            if command == "restore" {
                let archive = dir.path().join("bad.zip");
                make_zip(
                    &archive,
                    &[
                        ("index.json", std::fs::read(&files[0]).unwrap()),
                        (
                            "catalog/example.json",
                            pyjson::dumps(&shard, Style::Default).into_bytes(),
                        ),
                    ],
                );
                args.push(archive.to_string_lossy().into_owned());
            } else {
                // Written as Python's json.dumps would, so large integers stay integers.
                write(&files[1], pyjson::dumps(&shard, Style::Compact));
            }
            let before: Vec<Vec<u8>> = files.iter().map(|p| std::fs::read(p).unwrap()).collect();
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let (code, out, err) = lamp(&refs, None);
            assert_eq!(code, 1, "{command} {price}");
            assert!(format!("{out}{err}").contains("invalid price"));
            if command == "doctor" {
                assert!(!obj(&json(&out))["issues"].as_array().unwrap().is_empty());
            }
            let after: Vec<Vec<u8>> = files.iter().map(|p| std::fs::read(p).unwrap()).collect();
            assert_eq!(before, after);
            assert!(!dir.path().join("snapshots").exists());
        }
    }
}

#[test]
fn load_shard_reports_oversized_price_as_corrupt() {
    let dir = common::tmp();
    catalogue(dir.path());
    let shard = with_price(dir.path(), &format!("1{}", "0".repeat(400)));
    write(
        &dir.path().join("catalog/example.json"),
        pyjson::dumps(&shard, Style::Compact),
    );
    let err = load_shard(dir.path(), "example").unwrap_err().to_string();
    assert!(
        err.starts_with("corrupt shard") && err.contains("invalid price"),
        "{err}"
    );
}
