// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! DNS validation, address pinning and redirects.

use super::*;

#[test]
fn get_rejects_empty_or_non_global_dns_answers() {
    let sets: Vec<Vec<&str>> = vec![
        vec![],
        vec!["127.0.0.1"],
        vec!["10.0.0.8"],
        vec!["169.254.10.20"],
        vec!["::1"],
        vec!["fe80::1"],
        vec!["8.8.8.8", "127.0.0.1"],
        vec!["2001:4860:4860::8888", "fc00::1"],
        vec!["2002:7f00:0001::"],
        vec!["64:ff9b::7f00:1"],
        vec!["64:ff9b:1::808:808"],
        vec!["2001:0000:4136:e378:8000:63bf:3fff:fdd2"],
    ];
    for answers in sets {
        let (client, calls, _) = make_client(
            static_answers(&answers),
            vec![Ok(FakeResponse::new(200, b"ok", &[]))],
        );
        assert!(
            matches!(
                client.get("https://catalogue.example/albums", None),
                Err(FetchError::Fetch(_))
            ),
            "{answers:?}"
        );
        assert!(calls.lock().unwrap().is_empty());
    }
}

#[test]
fn get_rejects_unsafe_url_forms() {
    for (url, answer) in [
        ("http://catalogue.example/", "8.8.8.8"),
        ("https://user@catalogue.example/", "8.8.8.8"),
        ("https://catalogue.example:8443/", "8.8.8.8"),
        ("https://localhost/", "127.0.0.1"),
        ("https://127.0.0.1/", "127.0.0.1"),
        ("https://[::ffff:127.0.0.1]/", "::ffff:127.0.0.1"),
        ("https://[fe80::1%25ethernet]/", "fe80::1"),
    ] {
        let (client, calls, _) = make_client(
            static_answers(&[answer]),
            vec![Ok(FakeResponse::new(200, b"ok", &[]))],
        );
        assert!(client.get(url, None).is_err(), "{url}");
        assert!(calls.lock().unwrap().is_empty());
    }
    for url in ["https://[::1", "https://[abc", "https://[::1]:80]/x"] {
        assert!(normalise_url(url).is_err(), "{url}");
    }
}

#[test]
fn get_pins_the_validated_address_and_keeps_the_host() {
    let (client, calls, _) = make_client(global, vec![Ok(FakeResponse::new(200, b"ok", &[]))]);
    assert_eq!(
        client
            .get("https://catalogue.example/albums", None)
            .unwrap()
            .status,
        200
    );
    let (target, headers) = calls.lock().unwrap()[0].clone();
    assert_eq!(target.connect_ips, ["8.8.8.8"]);
    assert_eq!(target.hostname, "catalogue.example");
    assert_eq!(header(&headers, "Host"), Some("catalogue.example"));
}

#[test]
fn pinned_agents_refuse_proxies_and_redirects() {
    let config = http::agent_config();
    assert!(config.proxy().is_none());
    assert_eq!(config.max_redirects(), 0);
    assert!(config.https_only());
}

#[test]
fn agent_cache_reuses_per_host_and_address_and_evicts_the_oldest() {
    let mut cache: Lru<u32> = Lru::new(http::MAX_AGENTS_PER_THREAD);
    assert!(cache.is_empty());
    let key = |h: &str, ip: &str| (h.to_string(), ip.to_string(), 443u16);
    let mut made = 0;
    for _ in 0..3 {
        cache
            .get_or_insert::<()>(key("catalogue.example", "8.8.8.8"), || {
                made += 1;
                Ok(made)
            })
            .unwrap();
    }
    cache
        .get_or_insert::<()>(key("catalogue.example", "1.1.1.1"), || {
            made += 1;
            Ok(made)
        })
        .unwrap();
    assert_eq!(made, 2);
    let mut evicted = Vec::new();
    for i in 0..4 {
        let (_, gone) = cache
            .get_or_insert::<()>(key(&format!("host{i}.example"), "8.8.8.8"), || Ok(100 + i))
            .unwrap();
        evicted.extend(gone);
    }
    assert_eq!(evicted, [1, 2]);
    assert_eq!(cache.len(), 4);
    assert!(cache.remove(&key("host3.example", "8.8.8.8")).is_some());
    assert!(cache.remove(&key("host3.example", "8.8.8.8")).is_none());
}

#[test]
fn redirects_are_resolved_again_and_pinned_independently() {
    let resolver = |host: &str, _: u16| -> Result<Vec<String>, String> {
        Ok(vec![
            if host == "catalogue.example" {
                "8.8.8.8"
            } else {
                "1.1.1.1"
            }
            .into(),
        ])
    };
    let (client, calls, _) = make_client(
        resolver,
        vec![
            Ok(FakeResponse::new(
                302,
                b"",
                &[("Location", "https://images.example/thumb.png")],
            )),
            Ok(FakeResponse::new(200, b"ok", &[])),
        ],
    );
    client.get("https://catalogue.example/start", None).unwrap();
    let calls = calls.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .map(|c| c.0.connect_ips.clone())
            .collect::<Vec<_>>(),
        [vec!["8.8.8.8".to_string()], vec!["1.1.1.1".to_string()]]
    );
    assert_eq!(
        calls
            .iter()
            .map(|c| header(&c.1, "Host").unwrap().to_string())
            .collect::<Vec<_>>(),
        ["catalogue.example", "images.example"]
    );
}

#[test]
fn redirect_rebinding_downgrades_missing_location_and_hop_limit() {
    let answers = Arc::new(Mutex::new(VecDeque::from([
        vec!["8.8.8.8".to_string()],
        vec!["127.0.0.1".to_string()],
    ])));
    let resolver = move |_: &str, _: u16| Ok(answers.lock().unwrap().pop_front().unwrap());
    let (client, calls, _) = make_client(
        resolver,
        vec![
            Ok(FakeResponse::new(302, b"", &[("Location", "/again")])),
            Ok(FakeResponse::new(200, b"ok", &[])),
        ],
    );
    assert!(client.get("https://catalogue.example/start", None).is_err());
    assert_eq!(calls.lock().unwrap().len(), 1);
    let (client, calls, _) = make_client(
        global,
        vec![Ok(FakeResponse::new(
            302,
            b"",
            &[("Location", "http://catalogue.example/plain")],
        ))],
    );
    assert!(client.get("https://catalogue.example/start", None).is_err());
    assert_eq!(calls.lock().unwrap().len(), 1);
    let redirect = FakeResponse::new(302, b"", &[]);
    let closed = redirect.closed.clone();
    let (client, _, _) = make_client(global, vec![Ok(redirect)]);
    assert!(client.get("https://catalogue.example/start", None).is_err());
    assert!(closed.load(Ordering::SeqCst));
    let (client, calls, _) = make_client(
        global,
        (0..=MAX_REDIRECTS)
            .map(|_| Ok(FakeResponse::new(302, b"", &[("Location", "/again")])))
            .collect(),
    );
    assert!(client.get("https://catalogue.example/start", None).is_err());
    assert_eq!(calls.lock().unwrap().len() as u32, MAX_REDIRECTS + 1);
}
