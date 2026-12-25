// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! HTTP client retries, status handling and Retry-After.

use super::*;

#[test]
fn get_retries_a_broken_body_and_returns_the_decoded_text() {
    let broken = FakeResponse::new(200, b"", &[])
        .chunks(vec![Ok(b"partial".to_vec()), Err("broken stream".into())]);
    let closed = broken.closed.clone();
    let good = FakeResponse::new(
        200,
        "catalogue café".as_bytes(),
        &[("Content-Type", "text/plain; charset=utf-8")],
    );
    let (client, calls, _) = make_client(global, vec![Ok(broken), Ok(good)]);
    let page = client.get("https://example.test/", None).unwrap();
    assert_eq!(page.content, "catalogue café".as_bytes());
    assert_eq!(page.text(), "catalogue café");
    assert!(closed.load(Ordering::SeqCst));
    assert_eq!(calls.lock().unwrap().len(), 2);
}

#[test]
fn get_bounds_the_stream_and_closes_an_oversized_response() {
    let chunk = vec![b'x'; http::MAX_HTML_BYTES / 2 + 1];
    let large = FakeResponse::new(200, b"", &[]).chunks(vec![
        Ok(chunk.clone()),
        Ok(chunk),
        Err("read beyond limit".into()),
    ]);
    let closed = large.closed.clone();
    let (client, calls, _) = make_client(global, vec![Ok(large)]);
    let err = client
        .get("https://example.test/", None)
        .err()
        .unwrap()
        .to_string();
    assert!(err.contains("HTML") && err.contains("limit"), "{err}");
    assert!(closed.load(Ordering::SeqCst));
    assert_eq!(calls.lock().unwrap().len(), 1);
}

#[test]
fn get_sets_headers_and_referer() {
    let (client, calls, _) = make_client(global, vec![Ok(FakeResponse::new(200, b"ok", &[]))]);
    client
        .get(
            "https://sellerx.x.yupoo.com/albums?page=1",
            Some("https://sellerx.x.yupoo.com"),
        )
        .unwrap();
    let headers = calls.lock().unwrap()[0].1.clone();
    assert!(
        header(&headers, "User-Agent")
            .unwrap()
            .contains("DiogenesLamp")
    );
    assert_eq!(
        header(&headers, "Referer"),
        Some("https://sellerx.x.yupoo.com")
    );
}

#[test]
fn get_retries_5xx_blocks_on_429_and_gives_up() {
    let (client, calls, _) = make_client(
        global,
        vec![
            Ok(FakeResponse::new(500, b"", &[])),
            Ok(FakeResponse::new(502, b"", &[])),
            Ok(FakeResponse::new(200, b"ok", &[])),
        ],
    );
    assert_eq!(client.get("https://x.example/", None).unwrap().status, 200);
    assert_eq!(calls.lock().unwrap().len(), 3);
    let (client, calls, _) = make_client(global, vec![Ok(FakeResponse::new(429, b"", &[]))]);
    assert_eq!(
        client.get("https://x.example/", None).err(),
        Some(FetchError::Blocked(429))
    );
    assert_eq!(calls.lock().unwrap().len(), 1);
    let (client, _, clock) = make_client(global, (0..RETRIES).map(|_| Err(conn_error())).collect());
    assert!(matches!(
        client.get("https://x.example/", None),
        Err(FetchError::Fetch(_))
    ));
    assert_eq!(clock.sleeps(), [1.0, 2.0]);
}

fn with_retry_after(status: u16, value: &str) -> Result<FakeResponse, TransportError> {
    Ok(FakeResponse::new(status, b"", &[("Retry-After", value)]))
}

fn ok() -> Result<FakeResponse, TransportError> {
    Ok(FakeResponse::new(200, b"ok", &[]))
}

#[test]
fn a_429_waits_once_for_retry_after_then_retries() {
    let (client, calls, clock) = make_client(global, vec![with_retry_after(429, "7"), ok()]);
    assert_eq!(client.get("https://x.example/", None).unwrap().status, 200);
    assert_eq!(calls.lock().unwrap().len(), 2);
    assert_eq!(clock.sleeps(), [7.0]);
}

#[test]
fn a_repeated_429_is_blocked_after_one_wait() {
    let (client, calls, clock) = make_client(
        global,
        vec![with_retry_after(429, "5"), with_retry_after(429, "5")],
    );
    assert_eq!(
        client.get("https://x.example/", None).err(),
        Some(FetchError::Blocked(429))
    );
    assert_eq!(calls.lock().unwrap().len(), 2);
    assert_eq!(clock.sleeps(), [5.0]);
}

#[test]
fn a_hostile_retry_after_is_capped() {
    for value in ["999999999", "99999999999999999999999999999"] {
        let (client, _, clock) = make_client(global, vec![with_retry_after(429, value), ok()]);
        assert_eq!(client.get("https://x.example/", None).unwrap().status, 200);
        assert_eq!(clock.sleeps(), [MAX_RETRY_AFTER_SECS]);
    }
    let (client, calls, clock) = make_client(
        global,
        (0..RETRIES)
            .map(|_| with_retry_after(503, "999999999"))
            .collect(),
    );
    assert!(matches!(
        client.get("https://x.example/", None),
        Err(FetchError::Fetch(_))
    ));
    assert_eq!(calls.lock().unwrap().len(), RETRIES as usize);
    assert_eq!(clock.sleeps(), [MAX_RETRY_AFTER_SECS, MAX_RETRY_AFTER_SECS]);
}

#[test]
fn retry_after_is_final_or_ignored_where_it_does_not_apply() {
    for (status, value) in [(429, "soon"), (429, "-5"), (403, "7"), (567, "7")] {
        let (client, calls, clock) = make_client(global, vec![with_retry_after(status, value)]);
        assert_eq!(
            client.get("https://x.example/", None).err(),
            Some(FetchError::Blocked(status))
        );
        assert_eq!(calls.lock().unwrap().len(), 1);
        assert!(clock.sleeps().is_empty());
    }
    let (client, calls, clock) = make_client(global, vec![Ok(FakeResponse::new(567, b"", &[]))]);
    assert_eq!(
        client.get("https://x.example/", None).err(),
        Some(FetchError::Blocked(567))
    );
    assert_eq!(calls.lock().unwrap().len(), 1);
    assert!(clock.sleeps().is_empty());
    let (client, _, clock) = make_client(global, vec![with_retry_after(500, "7"), ok()]);
    assert_eq!(client.get("https://x.example/", None).unwrap().status, 200);
    assert_eq!(clock.sleeps(), [1.0]);
}

#[test]
fn a_503_retry_after_replaces_only_a_shorter_backoff() {
    let (client, _, clock) = make_client(global, vec![with_retry_after(503, "9"), ok()]);
    assert_eq!(client.get("https://x.example/", None).unwrap().status, 200);
    assert_eq!(clock.sleeps(), [9.0]);
    let (client, _, clock) = make_client(global, vec![with_retry_after(503, "0"), ok()]);
    assert_eq!(client.get("https://x.example/", None).unwrap().status, 200);
    assert_eq!(clock.sleeps(), [1.0]);
}

#[test]
fn downloads_honour_retry_after_too() {
    let dir = common::tmp();
    let dest = dir.path().join("cover.png");
    let png = png_bytes();
    let (client, calls, clock) = make_client(
        global,
        vec![
            with_retry_after(429, "7"),
            with_retry_after(503, "9"),
            Ok(FakeResponse::new(
                200,
                &png,
                &[("Content-Type", "image/png")],
            )),
        ],
    );
    assert!(client.download("https://x.example/a", &dest, None).unwrap());
    assert_eq!(calls.lock().unwrap().len(), 3);
    assert_eq!(clock.sleeps(), [7.0, 9.0]);
}

#[test]
fn an_http_date_retry_after_waits_until_that_time() {
    let date = (jiff::Timestamp::now() + jiff::SignedDuration::from_secs(30))
        .strftime("%a, %d %b %Y %H:%M:%S GMT")
        .to_string();
    let (client, _, clock) = make_client(global, vec![with_retry_after(429, &date), ok()]);
    assert_eq!(client.get("https://x.example/", None).unwrap().status, 200);
    let sleeps = clock.sleeps();
    assert_eq!(sleeps.len(), 1);
    assert!((25.0..=30.0).contains(&sleeps[0]), "{sleeps:?}");
}

#[test]
fn retry_after_values_parse_in_every_form() {
    let now = "2026-10-30T00:00:00Z".parse::<jiff::Timestamp>().unwrap();
    for (value, expected) in [
        ("0", Some(0.0)),
        (" 120 ", Some(MAX_RETRY_AFTER_SECS)),
        ("45", Some(45.0)),
        ("Fri, 30 Oct 2026 00:00:30 GMT", Some(30.0)),
        ("Friday, 30-Oct-26 00:00:30 GMT", Some(30.0)),
        ("Fri Oct 30 00:00:30 2026", Some(30.0)),
        ("Fri Oct  2 00:00:30 2026", Some(0.0)),
        ("Thu, 29 Oct 2026 23:59:00 GMT", Some(0.0)),
        ("Fri, 31 Dec 9999 23:59:59 GMT", Some(MAX_RETRY_AFTER_SECS)),
        ("", None),
        ("soon", None),
        ("-5", None),
        ("1.5", None),
        ("NaN", None),
        ("inf", None),
    ] {
        assert_eq!(http::retry_after_seconds(value, now), expected, "{value:?}");
    }
}

#[test]
fn rfc850_years_roll_within_50_years_of_now() {
    let now = "2026-10-30T00:00:00Z".parse::<jiff::Timestamp>().unwrap();
    for (value, expected) in [
        ("Friday, 30-Oct-26 00:00:30 GMT", 30.0),
        ("Thursday, 29-Oct-26 00:00:30 GMT", 0.0),
        ("Thursday, 30-Oct-69 00:00:00 GMT", MAX_RETRY_AFTER_SECS),
        ("Thursday, 30-Oct-70 00:00:30 GMT", MAX_RETRY_AFTER_SECS),
        ("Friday, 30-Oct-76 00:00:00 GMT", MAX_RETRY_AFTER_SECS),
        ("Friday, 30-Oct-76 00:00:01 GMT", 0.0),
        ("Sunday, 30-Oct-77 00:00:00 GMT", 0.0),
    ] {
        assert_eq!(
            http::retry_after_seconds(value, now),
            Some(expected),
            "{value:?}"
        );
    }
}

#[test]
fn retry_after_dates_parse_at_their_edges() {
    let now = "2026-10-30T00:00:00Z".parse::<jiff::Timestamp>().unwrap();
    for (value, expected) in [
        ("30 Oct 2026 00:00:30 GMT", Some(30.0)),
        ("Fri, 30 Oct 2026 01:00:30 +0100", Some(30.0)),
        ("Fri, 30 Oct 2026 00:00:30 UT", Some(30.0)),
        ("Sat, 30 Oct 2026 00:00:30 GMT", None),
        ("Fri, 30 Oct 2026 24:00:30 GMT", None),
        ("Friday, 30-Oct-27 00:00:00 GMT", Some(MAX_RETRY_AFTER_SECS)),
        ("Friday, 30-Oct-99 00:00:30 GMT", Some(0.0)),
        ("Friday, 30-Oct-00 00:00:30 GMT", Some(0.0)),
        ("Friday, 29-Feb-76 00:00:00 GMT", Some(MAX_RETRY_AFTER_SECS)),
        ("Friday, 29-Feb-00 00:00:00 GMT", Some(0.0)),
        ("Friday, 31-Feb-26 00:00:30 GMT", None),
        ("Friday, 30-Oct-2026 00:00:30 GMT", None),
        ("Fri Oct 2 00:00:30 2026", Some(0.0)),
        ("Fri Oct 30 00:00:45 2026", Some(45.0)),
        ("Sat Oct 30 00:00:30 2026", None),
        ("Fri Oct 30 00:00:30 26", Some(0.0)),
    ] {
        assert_eq!(http::retry_after_seconds(value, now), expected, "{value:?}");
    }
}

#[test]
fn retry_after_counts_whole_milliseconds_from_now() {
    let now = "2026-10-30T00:00:00.2504Z"
        .parse::<jiff::Timestamp>()
        .unwrap();
    assert_eq!(
        http::retry_after_seconds("Fri, 30 Oct 2026 00:00:30 GMT", now),
        Some(29.749)
    );
    assert_eq!(
        http::retry_after_seconds("Fri Oct 30 00:00:00 2026", now),
        Some(0.0)
    );
}
