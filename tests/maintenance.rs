// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Ported from tests/test_maintenance.py.
mod common;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use common::{json, lamp, obj, read_json, write};
use lamp::covers::{cover_facts, resize_cover};
use lamp::isodate::Date;
use lamp::maintenance::{diagnose, prepare_covers, restore, snapshot};
use lamp::pyjson::{self, Style, Value};
use lamp::schema::{data_path, validate_metadata};
use lamp::storage::{atomic_write_json, load_shard};

#[path = "maintenance/batches.rs"]
mod batches;
#[path = "maintenance/covers.rs"]
mod covers;
#[path = "maintenance/edges.rs"]
mod edges;
#[path = "maintenance/prices.rs"]
mod prices;
#[path = "maintenance/snapshots.rs"]
mod snapshots;

fn catalogue(root: &Path) {
    atomic_write_json(&root.join("index.json"), &json(r#"{"schema_version": 1, "sellers": [{"id": "example", "shard": "catalog/example.json", "album_count": 1}]}"#)).unwrap();
    atomic_write_json(
        &root.join("catalog/example.json"),
        &json(r#"{"seller": "example", "albums": [{"id": "123", "seller": "example", "title": "Example", "price": 0,
            "album_url": "https://example.x.yupoo.com/albums/123", "links": [], "thumb": "thumbs/example/123.jpg"}]}"#),
    )
    .unwrap();
}

fn tree(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.map(|e| e.unwrap().path()).collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                walk(&path, out);
            } else {
                out.push((path.clone(), std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

fn zip_member(path: &Path, name: &str) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut data = Vec::new();
    archive
        .by_name(name)
        .unwrap()
        .read_to_end(&mut data)
        .unwrap();
    data
}

fn make_zip(path: &Path, members: &[(&str, Vec<u8>)]) {
    let mut writer = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, data) in members {
        writer
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap();
}

fn several_sellers(root: &Path) {
    let sellers = ["first", "second", "third"];
    let list: Vec<String> = sellers
        .iter()
        .map(|s| format!(r#"{{"id": "{s}", "shard": "catalog/{s}.json"}}"#))
        .collect();
    atomic_write_json(
        &root.join("index.json"),
        &json(&format!(r#"{{"sellers": [{}]}}"#, list.join(","))),
    )
    .unwrap();
    for (position, seller) in sellers.iter().enumerate() {
        let mut albums = Vec::new();
        for number in 0..2 {
            let id = position * 10 + number + 1;
            let thumb = format!("thumbs/{seller}/{id}.png");
            write(&root.join(&thumb), common::png(8, 8, [255, 0, 0]));
            albums.push(format!(r#"{{"id": "{id}", "seller": "{seller}", "title": "Synthetic", "album_url": "https://{seller}.x.yupoo.com/albums/{id}", "links": [], "thumb": "{thumb}"}}"#));
        }
        atomic_write_json(
            &root.join(format!("catalog/{seller}.json")),
            &json(&format!(
                r#"{{"seller": "{seller}", "albums": [{}]}}"#,
                albums.join(",")
            )),
        )
        .unwrap();
    }
}
