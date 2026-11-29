// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! `lamp find-photo`: albums whose cover fingerprint is near an image's.
mod common;

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};

use common::{json, lamp, write};
use lamp::covers::{cover_facts, image_hash};
use lamp::pyjson::Value;
use lamp::serve::{FIND_PHOTO, Viewer, make_server};
use lamp::storage::atomic_write_json;

/// A patterned PNG whose fingerprint is neither uniform nor near it.
fn photo(dir: &Path) -> PathBuf {
    let image = image::RgbImage::from_fn(90, 80, |x, y| {
        let v = ((x * 37 + y * 11 + (x * y) % 23) % 256) as u8;
        image::Rgb([v, v / 2, 255 - v])
    });
    let path = dir.join("photo.png");
    write(
        &path,
        common::encode(
            &image::DynamicImage::ImageRgb8(image),
            image::ImageFormat::Png,
        ),
    );
    path
}

/// `hash` with its lowest `n` bits flipped.
fn flipped(hash: u64, n: u32) -> String {
    format!("{:016x}", hash ^ ((1u128 << n) - 1) as u64)
}

fn album(id: &str, seller: &str, cover_hash: Option<&str>, gone: bool) -> String {
    let hash = cover_hash.map_or(String::new(), |h| format!(r#", "cover_hash": "{h}""#));
    let gone = if gone {
        r#", "gone_since": "2026-11-01T00:00:00Z""#
    } else {
        ""
    };
    format!(
        r#"{{"id": "{id}", "seller": "{seller}", "title": "Album {id}", "album_url": "https://{seller}.x.yupoo.com/albums/{id}", "thumb": "thumbs/{seller}/{id}.jpg", "links": []{hash}{gone}}}"#
    )
}

/// 2 sellers: `one` selects 9 of its 10 albums, `two` has an older index entry
/// without `album_ids`, so all of its albums count.
fn catalogue(root: &Path, hash: u64) {
    let one = [
        album("11", "one", Some(&flipped(hash, 0)), false),
        album("14", "one", Some(&flipped(hash, 3)), false),
        album("12", "one", Some(&flipped(hash, 3)), false),
        album("13", "one", Some(&flipped(hash, 8)), false),
        album("15", "one", Some(&flipped(hash, 9)), false),
        album("16", "one", Some("0000000000000000"), false),
        album("17", "one", None, false),
        album("18", "one", Some(&flipped(hash, 0)), false),
        album("19", "one", Some(&flipped(hash, 0).to_uppercase()), false),
        album(
            "20",
            "one",
            Some(&format!("+{}", &flipped(hash, 0)[1..])),
            false,
        ),
    ];
    let two = [
        album("21", "two", Some(&flipped(hash, 1)), true),
        album("22", "two", Some("not-a-hash"), false),
    ];
    atomic_write_json(
        &root.join("index.json"),
        &json(
            r#"{"schema_version": 1, "sellers": [
            {"id": "one", "shard": "catalog/one.json", "album_ids": ["11", "14", "12", "13", "15", "16", "17", "19", "20"]},
            {"id": "two", "shard": "catalog/two.json"}]}"#,
        ),
    )
    .unwrap();
    for (seller, albums) in [("one", &one[..]), ("two", &two[..])] {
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

fn find(root: &Path, args: &[&str]) -> (i32, String, String) {
    let data = root.join("data");
    let mut full = vec!["--data", data.to_str().unwrap(), "find-photo"];
    full.extend_from_slice(args);
    lamp(&full, None)
}

fn ids(report: &Value) -> Vec<(String, i128)> {
    common::obj(report)["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            let m = common::obj(m);
            let Value::Int(distance) = m["distance"] else {
                panic!("distance is not an integer")
            };
            (m["id"].py_str(), distance)
        })
        .collect()
}

#[test]
fn the_image_is_fingerprinted_as_prepare_covers_fingerprints_a_cover() {
    let dir = common::tmp();
    let path = photo(dir.path());
    assert_eq!(
        image_hash(&path).unwrap(),
        cover_facts(&path)["cover_hash"].py_str()
    );
}

#[test]
fn selected_albums_within_8_bits_are_listed_nearest_first_then_by_id() {
    let dir = common::tmp();
    let path = photo(dir.path());
    let hash = u64::from_str_radix(&image_hash(&path).unwrap(), 16).unwrap();
    catalogue(&dir.path().join("data"), hash);

    let (code, stdout, stderr) = find(dir.path(), &[path.to_str().unwrap()]);
    assert_eq!(code, 0, "{stderr}");
    let report = json(&stdout);
    let fields = common::obj(&report);
    assert_eq!(fields["image_hash"].py_str(), format!("{hash:016x}"));
    // Album 18 is not selected. 16, 17, 22 and, as in the viewer, the upper
    // case 19 and the signed 20 have no usable fingerprint.
    assert!(matches!(fields["searched"], Value::Int(6)));
    assert!(matches!(fields["without_hash"], Value::Int(5)));
    assert_eq!(
        ids(&report),
        [
            ("11".to_string(), 0),
            ("21".to_string(), 1),
            ("12".to_string(), 3),
            ("14".to_string(), 3),
            ("13".to_string(), 8),
        ]
    );
    let gone = common::obj(&fields["matches"].as_array().unwrap()[1]);
    assert_eq!(gone["seller"].py_str(), "two");
    assert_eq!(gone["title"].py_str(), "Album 21");
    assert_eq!(
        gone["album_url"].py_str(),
        "https://two.x.yupoo.com/albums/21"
    );
    assert_eq!(gone["gone_since"].py_str(), "2026-11-01T00:00:00Z");

    let (code, stdout, _) = find(dir.path(), &[path.to_str().unwrap(), "--limit", "2"]);
    assert_eq!(code, 0);
    assert_eq!(
        ids(&json(&stdout)),
        [("11".to_string(), 0), ("21".to_string(), 1)]
    );
}

#[test]
fn a_limit_outside_1_to_20_is_a_usage_error() {
    let dir = common::tmp();
    let path = photo(dir.path());
    for limit in ["0", "21", "x"] {
        let (code, stdout, stderr) = find(dir.path(), &[path.to_str().unwrap(), "--limit", limit]);
        assert_eq!(code, 2, "{limit}: {stderr}");
        assert!(stdout.is_empty());
    }
}

#[test]
fn an_image_that_cannot_be_fingerprinted_is_named_with_the_reason() {
    let dir = common::tmp();
    let root = dir.path();
    catalogue(&root.join("data"), 0x0123_4567_89ab_cdef);
    let solid = root.join("solid.png");
    write(&solid, common::png(64, 64, [40, 90, 200]));
    let gif = root.join("photo.gif");
    write(&gif, b"GIF89a\x01\x00\x01\x00\x00\x00\x00;");
    let big = root.join("big.jpg");
    write(&big, vec![0u8; 8 * 1024 * 1024 + 1]);
    let text = root.join("notes.jpg");
    write(&text, b"not an image");
    let missing = root.join("missing.png");
    for (path, reason) in [
        (&solid, "it is a blank or single-colour picture"),
        (&gif, "a GIF image; only JPEG, PNG and WebP are read"),
        (&big, "larger than 8 MiB"),
        (&text, "cannot identify image file"),
        (&missing, ""),
    ] {
        let (code, stdout, stderr) = find(root, &[path.to_str().unwrap()]);
        assert_eq!(code, 1, "{stderr}");
        assert!(stdout.is_empty(), "{stdout}");
        let shown = lamp::pyerr::path_str(path);
        assert!(
            stderr.starts_with(&format!("error: cannot fingerprint {shown}: {reason}")),
            "{stderr}"
        );
    }
}

#[test]
fn a_missing_index_or_shard_is_an_error_not_a_partial_search() {
    let dir = common::tmp();
    let root = dir.path();
    let path = photo(root);
    let (code, stdout, stderr) = find(root, &[path.to_str().unwrap()]);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stdout.is_empty() && stderr.starts_with("error: "),
        "{stderr}"
    );

    catalogue(&root.join("data"), 1);
    std::fs::remove_file(root.join("data/catalog/two.json")).unwrap();
    let (code, stdout, stderr) = find(root, &[path.to_str().unwrap()]);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stdout.is_empty() && stderr.starts_with("error: "),
        "{stderr}"
    );

    catalogue(&root.join("data"), 1);
    let index = root.join("data/index.json");
    let text = std::fs::read_to_string(&index)
        .unwrap()
        .replace(r#""17""#, r#""17", "30""#);
    std::fs::write(&index, text).unwrap();
    let (code, stdout, stderr) = find(root, &[path.to_str().unwrap()]);
    assert_eq!(code, 1, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(
        stderr.contains("catalog/one.json: indexed album missing from shard"),
        "{stderr}"
    );
}

#[test]
fn malformed_index_or_shard_json_is_an_error_not_a_partial_search() {
    let dir = common::tmp();
    let root = dir.path();
    let path = photo(root);
    for broken in ["index.json", "catalog/two.json"] {
        catalogue(&root.join("data"), 1);
        std::fs::write(root.join("data").join(broken), "{not json").unwrap();
        let (code, stdout, stderr) = find(root, &[path.to_str().unwrap()]);
        assert_eq!(code, 1, "{broken}: {stderr}");
        assert!(
            stdout.is_empty() && stderr.starts_with("error: "),
            "{broken}: {stderr}"
        );
    }
}

/// `lamp serve` over `data` for the rest of the test run; its port.
fn serve(data: &Path) -> u16 {
    let server = make_server(Viewer::Embedded, data, 0).unwrap();
    let port = server.port();
    std::thread::spawn(move || server.serve_forever());
    port
}

/// POSTs `body` to the photo search with the headers the viewer sends, each
/// of `changed` replacing its namesake (an empty value drops it), and returns
/// the status line and the body of the reply.
fn post(port: u16, changed: &[(&str, &str)], body: &[u8]) -> (String, Vec<u8>) {
    let (host, origin) = (
        format!("127.0.0.1:{port}"),
        format!("http://127.0.0.1:{port}"),
    );
    let length = body.len().to_string();
    let mut headers = vec![
        ("Host", host.as_str()),
        ("Origin", origin.as_str()),
        ("Content-Type", "image/png"),
        ("Content-Length", length.as_str()),
    ];
    for &(name, value) in changed {
        headers.retain(|&(n, _)| n != name);
        if !value.is_empty() {
            headers.push((name, value));
        }
    }
    let mut raw = format!("POST {FIND_PHOTO} HTTP/1.0\r\n").into_bytes();
    for (name, value) in headers {
        raw.extend(format!("{name}: {value}\r\n").bytes());
    }
    raw.extend(b"\r\n");
    raw.extend(body);
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.write_all(&raw).unwrap();
    stream.shutdown(Shutdown::Write).unwrap();
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).unwrap();
    let split = reply
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(reply.len(), |at| at + 4);
    let head = String::from_utf8_lossy(&reply[..split]);
    let status = head.lines().next().unwrap_or("").to_string();
    (status, reply[split..].to_vec())
}

#[test]
fn a_photo_sent_from_the_viewer_lists_the_albums_find_photo_lists() {
    let dir = common::tmp();
    let path = photo(dir.path());
    let hash = u64::from_str_radix(&image_hash(&path).unwrap(), 16).unwrap();
    let data = dir.path().join("data");
    catalogue(&data, hash);
    let port = serve(&data);
    let origin = format!("http://localhost:{port}");
    let host = format!("localhost:{port}");
    let (status, body) = post(
        port,
        &[
            ("Origin", &origin),
            ("Host", &host),
            ("Content-Type", "IMAGE/PNG; name=photo"),
        ],
        &std::fs::read(&path).unwrap(),
    );
    assert_eq!(status, "HTTP/1.0 200 OK");
    let report = json(std::str::from_utf8(&body).unwrap());
    let (_, stdout, _) = find(dir.path(), &[path.to_str().unwrap(), "--limit", "20"]);
    let compact = |v: &Value| lamp::pyjson::dumps(v, lamp::pyjson::Style::Compact);
    assert_eq!(compact(&report), compact(&json(&stdout)));
    assert_eq!(ids(&report)[0], ("11".to_string(), 0));
}

#[test]
fn the_photo_search_answers_only_the_viewers_own_page_and_reads_nothing_else() {
    let dir = common::tmp();
    let data = dir.path().join("data");
    catalogue(&data, 1);
    let port = serve(&data);
    let https = format!("https://127.0.0.1:{port}");
    let other_port = format!("http://127.0.0.1:{}", port.wrapping_add(1));
    let rebound = format!("http://attacker.example:{port}");
    let alias = format!("http://localhost:{port}");
    let ipv6 = format!("http://[::1]:{port}");
    let too_large = (lamp::http::MAX_IMAGE_BYTES + 1).to_string();
    for (changed, expected) in [
        (vec![("Origin", "http://attacker.example")], "403"),
        (vec![("Origin", rebound.as_str())], "403"),
        (vec![("Origin", "")], "403"),
        (vec![("Origin", "null")], "403"),
        (vec![("Origin", https.as_str())], "403"),
        (vec![("Origin", other_port.as_str())], "403"),
        (vec![("Origin", "http://127.0.0.1")], "403"),
        (vec![("Origin", alias.as_str())], "403"),
        (vec![("Origin", ipv6.as_str())], "403"),
        (vec![("Host", "")], "403"),
        (vec![("Content-Type", "")], "415"),
        (vec![("Content-Type", "image/gif")], "415"),
        (vec![("Content-Type", "text/plain")], "415"),
        (
            vec![("Content-Type", "multipart/form-data; boundary=x")],
            "415",
        ),
        (vec![("Content-Length", "")], "411"),
        (vec![("Content-Length", "-1")], "411"),
        (vec![("Content-Length", too_large.as_str())], "413"),
    ] {
        let (status, _) = post(port, &changed, b"");
        assert!(
            status.starts_with(&format!("HTTP/1.0 {expected} ")),
            "{changed:?}: {status}"
        );
    }
}

#[test]
fn a_viewer_on_the_default_http_port_may_search() {
    let dir = common::tmp();
    let port = serve(dir.path());
    let (status, _) = post(
        port,
        &[("Host", "127.0.0.1"), ("Origin", "http://127.0.0.1")],
        b"",
    );
    assert!(
        status.starts_with("HTTP/1.0 400 cannot fingerprint the image: "),
        "{status}"
    );
}

#[test]
fn an_image_the_photo_search_cannot_fingerprint_is_refused_with_the_reason() {
    let dir = common::tmp();
    let data = dir.path().join("data");
    catalogue(&data, 1);
    let port = serve(&data);
    let wide = common::png(8193, 1, [40, 90, 200]);
    for (body, reason) in [
        (&b"not an image"[..], "cannot identify image file"),
        (&b"GIF89a\x01\x00\x01\x00\x00\x00\x00;"[..], "a GIF image"),
        (&wide[..], "over 20 megapixels or 8192 pixels on an edge"),
        (
            &common::png(64, 64, [40, 90, 200])[..],
            "it is a blank or single-colour picture",
        ),
    ] {
        let (status, _) = post(port, &[], body);
        assert!(
            status.starts_with(&format!(
                "HTTP/1.0 400 cannot fingerprint the image: {reason}"
            )),
            "{status}"
        );
    }
}

#[test]
fn a_photo_shorter_than_its_length_closes_without_a_reply() {
    let dir = common::tmp();
    let port = serve(dir.path());
    let (status, body) = post(port, &[("Content-Length", "100")], b"short");
    assert_eq!((status.as_str(), body.len()), ("", 0));
}

#[test]
fn a_photo_search_without_a_catalogue_is_a_server_error() {
    let dir = common::tmp();
    let path = photo(dir.path());
    let data = dir.path().join("data");
    let port = serve(&data);
    let (status, _) = post(port, &[], &std::fs::read(&path).unwrap());
    assert_eq!(status, "HTTP/1.0 500 cannot read the catalogue");
}

#[test]
fn a_photo_search_over_a_broken_catalogue_is_a_server_error() {
    let dir = common::tmp();
    let path = photo(dir.path());
    let data = dir.path().join("data");
    catalogue(&data, 1);
    std::fs::write(data.join("index.json"), "{").unwrap();
    let port = serve(&data);
    let (status, _) = post(port, &[], &std::fs::read(&path).unwrap());
    assert_eq!(status, "HTTP/1.0 500 cannot read the catalogue");
}
