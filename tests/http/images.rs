// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Download bounds on MIME type, dimensions and truncation.

use super::*;

#[test]
fn download_bounds_mime_dimensions_and_truncation() {
    let dir = common::tmp();
    let payload = png_bytes();
    let length = payload.len().to_string();
    // No temporary file fits beside a 250-byte name, so nothing is written.
    let long_name = format!("{}.png", "n".repeat(246));
    assert!(!download_into(
        dir.path(),
        FakeResponse::new(200, &payload, &[("Content-Type", "image/png")]),
        &long_name
    ));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    assert!(download_into(
        dir.path(),
        FakeResponse::new(
            200,
            &payload,
            &[("Content-Type", "image/png"), ("Content-Length", &length)]
        ),
        "thumb.png"
    ));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    assert!(download_into(
        dir.path(),
        FakeResponse::new(
            200,
            &payload,
            &[("Content-Type", "Image/PNG; charset=binary")]
        ),
        "b.png"
    ));

    let dir = common::tmp();
    let dest = dir.path().join("thumb.png");
    common::write(&dest, b"old-image");
    let too_long = (MAX_IMAGE_BYTES + 1).to_string();
    assert!(!download_into(
        dir.path(),
        FakeResponse::new(
            200,
            &payload,
            &[("Content-Type", "image/png"), ("Content-Length", &too_long)]
        ),
        "thumb.png"
    ));
    assert_eq!(std::fs::read(&dest).unwrap(), b"old-image");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

    for response in [
        FakeResponse::new(200, b"", &[("Content-Type", "image/png")]).chunks(vec![
            Ok(vec![b'x'; (MAX_IMAGE_BYTES / 2 + 1) as usize]),
            Ok(vec![b'y'; (MAX_IMAGE_BYTES / 2 + 1) as usize]),
        ]),
        FakeResponse::new(200, &payload, &[("Content-Type", "image/jpeg")]),
        FakeResponse::new(
            200,
            &png_with_dimensions(8193, 1),
            &[("Content-Type", "image/png")],
        ),
        FakeResponse::new(
            200,
            &png_with_dimensions(4473, 4473),
            &[("Content-Type", "image/png")],
        ),
        FakeResponse::new(
            200,
            &payload[..payload.len() - 12],
            &[("Content-Type", "image/png")],
        ),
    ] {
        let dir = common::tmp();
        assert!(!download_into(dir.path(), response, "thumb.png"));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
