// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Atomic downloads and broken-stream retries.

use super::*;

#[test]
fn download_writes_atomically_and_reports_failures() {
    let dir = common::tmp();
    let payload = png_bytes();
    let (client, _, _) = make_client(
        global,
        vec![Ok(FakeResponse::new(
            200,
            &payload,
            &[("Content-Type", "image/png")],
        ))],
    );
    let dest = dir.path().join("thumbs/s/1.jpg");
    assert!(
        client
            .download("https://photo.yupoo.com/x/small.jpg", &dest, None)
            .unwrap()
    );
    assert_eq!(std::fs::read(&dest).unwrap(), payload);
    assert_eq!(
        std::fs::read_dir(dest.parent().unwrap()).unwrap().count(),
        1
    );
    let (client, _, _) = make_client(global, vec![Ok(FakeResponse::new(404, b"", &[]))]);
    assert!(
        !client
            .download(
                "https://photo.yupoo.com/x.jpg",
                &dir.path().join("t.jpg"),
                None
            )
            .unwrap()
    );
}

fn broken_stream() -> FakeResponse {
    FakeResponse::new(200, b"", &[("Content-Type", "image/png")])
        .chunks(vec![Ok(b"partial".to_vec()), Err("died mid-body".into())])
}

#[test]
fn download_retries_broken_streams_then_cleans_up_or_succeeds() {
    let dir = common::tmp();
    let (client, calls, _) = make_client(
        global,
        vec![
            Ok(broken_stream()),
            Ok(broken_stream()),
            Ok(broken_stream()),
        ],
    );
    let dest = dir.path().join("thumbs/1.jpg");
    assert!(
        !client
            .download("https://photo.yupoo.com/x.jpg", &dest, None)
            .unwrap()
    );
    assert!(!dest.exists());
    assert_eq!(
        std::fs::read_dir(dest.parent().unwrap()).unwrap().count(),
        0
    );
    assert_eq!(calls.lock().unwrap().len(), 3);
    let payload = png_bytes();
    let (client, _, _) = make_client(
        global,
        vec![
            Ok(broken_stream()),
            Ok(FakeResponse::new(
                200,
                &payload,
                &[("Content-Type", "image/png")],
            )),
        ],
    );
    let dest = dir.path().join("2.jpg");
    assert!(
        client
            .download("https://photo.yupoo.com/x.jpg", &dest, None)
            .unwrap()
    );
    assert_eq!(std::fs::read(&dest).unwrap(), payload);
}
