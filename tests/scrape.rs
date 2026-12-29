// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Ported from tests/test_scrape.py.
mod common;

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use common::{json, obj, read_json, write};
use lamp::http::FetchError;
use lamp::ingest::{Source, Sources};
use lamp::pyjson::{Map, Value};
use lamp::scrape::{
    ClientFactory, Interrupt, Options, Pool, RefreshBudget, ScrapeClient, SellerSummary,
    scrape_all, scrape_seller,
};
use lamp::storage::{Shard, load_shard, read_run, write_shard};

const EMPTY_PAGE: &str = "<html><body></body></html>";

fn list_item(aid: &str, title: &str) -> String {
    format!(
        "\n<a class=\"album__main\" href=\"/albums/{aid}?uid=1\" title=\"{title}\">\n  <img class=\"album__img\" data-src=\"//photo.yupoo.com/s/{aid}/small.jpg\">\n  <span class=\"album__count\">3</span>\n  <div class=\"album__title\">{title}</div>\n</a>\n"
    )
}

fn no_cover_item(aid: &str, title: &str) -> String {
    format!(
        "<a class=\"album__main\" href=\"/albums/{aid}?uid=1\" title=\"{title}\"><img class=\"album__img\" data-src=\"https://cdn.example.com/yupoo/album/im_photo_album.png\"><span class=\"album__count\">3</span><div class=\"album__title\">{title}</div></a>"
    )
}

fn album_page(title: &str, desc: &str) -> String {
    format!(
        "\n<span class=\"showalbumheader__gallerytitle\" data-name=\"{title}\">{title}</span>\n<div class=\"showalbumheader__gallerysubtitle\">{desc}</div>\n<span class=\"showalbumheader__gallerycount\">3</span>\n"
    )
}

type Hook = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
struct Inner {
    pages: Mutex<Vec<(String, String)>>,
    blocked: Mutex<Vec<String>>,
    fetch_errors: Mutex<Vec<String>>,
    download_errors: Mutex<Vec<String>>,
    calls: Mutex<Vec<String>>,
    downloads: Mutex<Vec<String>>,
    block_pattern: Mutex<Vec<bool>>,
    panic_on: Mutex<Option<String>>,
    hang_on: Mutex<Option<(String, Arc<AtomicBool>)>>,
    hook: Mutex<Option<Hook>>,
}

/// URL substrings mapped to pages; downloads succeed unless the block
/// pattern (indexed by download order) says otherwise.
#[derive(Clone, Default)]
struct FakeClient(Arc<Inner>);

impl FakeClient {
    fn new(pages: &[(&str, String)]) -> FakeClient {
        let client = FakeClient::default();
        for (marker, text) in pages {
            client.set(marker, text.clone());
        }
        client
    }
    fn set(&self, marker: &str, text: String) {
        let mut pages = self.0.pages.lock().unwrap();
        match pages.iter_mut().find(|(m, _)| m == marker) {
            Some(entry) => entry.1 = text,
            None => pages.push((marker.to_string(), text)),
        }
    }
    fn blocked(self, markers: &[&str]) -> Self {
        *self.0.blocked.lock().unwrap() = markers.iter().map(|s| s.to_string()).collect();
        self
    }
    fn fetch_errors(self, markers: &[&str]) -> Self {
        *self.0.fetch_errors.lock().unwrap() = markers.iter().map(|s| s.to_string()).collect();
        self
    }
    fn block_downloads(self, pattern: &[bool]) -> Self {
        *self.0.block_pattern.lock().unwrap() = pattern.to_vec();
        self
    }
    fn calls(&self) -> Vec<String> {
        self.0.calls.lock().unwrap().clone()
    }
    fn downloads(&self) -> Vec<String> {
        self.0.downloads.lock().unwrap().clone()
    }
    fn called(&self, needle: &str) -> bool {
        self.calls().iter().any(|u| u.contains(needle))
    }
    fn factory(&self) -> ClientFactory {
        let client = self.clone();
        Arc::new(move || Box::new(client.clone()) as Box<dyn ScrapeClient>)
    }
}

impl ScrapeClient for FakeClient {
    fn get(&self, url: &str, _referer: Option<&str>) -> Result<String, FetchError> {
        self.0.calls.lock().unwrap().push(url.to_string());
        if let Some(hook) = self.0.hook.lock().unwrap().clone() {
            hook(url);
        }
        let panic_on = self.0.panic_on.lock().unwrap().clone();
        if panic_on.is_some_and(|marker| url.contains(&marker)) {
            panic!("parser bug");
        }
        let hang_on = self.0.hang_on.lock().unwrap().clone();
        if let Some((marker, release)) = hang_on
            && url.contains(&marker)
        {
            for _ in 0..1000 {
                if release.load(std::sync::atomic::Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        if self
            .0
            .blocked
            .lock()
            .unwrap()
            .iter()
            .any(|m| url.contains(m.as_str()))
        {
            return Err(FetchError::Blocked(429));
        }
        if self
            .0
            .fetch_errors
            .lock()
            .unwrap()
            .iter()
            .any(|m| url.contains(m.as_str()))
        {
            return Err(FetchError::Fetch(format!("fake fetch error for {url}")));
        }
        let pages = self.0.pages.lock().unwrap();
        Ok(pages
            .iter()
            .find(|(m, _)| url.contains(m.as_str()))
            .map_or(EMPTY_PAGE.to_string(), |(_, t)| t.clone()))
    }

    fn download(&self, url: &str, dest: &Path, _referer: Option<&str>) -> Result<bool, FetchError> {
        let index = {
            let mut downloads = self.0.downloads.lock().unwrap();
            downloads.push(url.to_string());
            downloads.len() - 1
        };
        if self
            .0
            .block_pattern
            .lock()
            .unwrap()
            .get(index)
            .copied()
            .unwrap_or(false)
        {
            return Err(FetchError::Blocked(403));
        }
        if self
            .0
            .download_errors
            .lock()
            .unwrap()
            .iter()
            .any(|m| url.contains(m.as_str()))
        {
            return Err(FetchError::Fetch(format!("fake download error for {url}")));
        }
        write(dest, b"jpg");
        Ok(true)
    }
}

fn source(id: &str, skip: bool) -> Source {
    let mut s = Source::new(
        "yupoo",
        id,
        "yupoo",
        &format!("https://{id}.x.yupoo.com"),
        id,
    );
    s.skip = skip;
    s
}

fn seller() -> Source {
    source("sellerx", false)
}

fn sources(list: &[Source]) -> Sources {
    list.iter()
        .map(|s| (format!("{}:{}", s.kind, s.id), s.clone()))
        .collect()
}

fn make_client() -> FakeClient {
    let list_html = list_item("101", "Item A")
        + &list_item("102", "Item B https://item.taobao.com/item.htm?id=7");
    let mut pages: Vec<(String, String)> = Vec::new();
    for (name, first, second) in [("sellery", "201", "202"), ("skipme", "301", "302")] {
        pages.push((
            format!("{name}.x.yupoo.com/albums?page=1"),
            list_html.replace("101", first).replace("102", second),
        ));
    }
    for (aid, title, desc) in [
        ("201", "Item A", "weidian.com/item.html?itemID=5"),
        ("202", "Item B", "plain text"),
        ("301", "Item A", "weidian.com/item.html?itemID=5"),
        ("302", "Item B", "plain text"),
    ] {
        pages.push((format!("/albums/{aid}"), album_page(title, desc)));
    }
    pages.push(("albums?page=1".into(), list_html));
    pages.push(("albums?page=2".into(), EMPTY_PAGE.into()));
    pages.push((
        "/albums/101".into(),
        album_page("Item A", "weidian.com/item.html?itemID=5"),
    ));
    pages.push(("/albums/102".into(), album_page("Item B", "plain text")));
    let refs: Vec<(&str, String)> = pages.iter().map(|(m, t)| (m.as_str(), t.clone())).collect();
    FakeClient::new(&refs)
}

fn run(client: &FakeClient, dir: &Path, run_ts: &str, options: Options) -> SellerSummary {
    run_source(client, &seller(), dir, run_ts, options)
}

fn run_source(
    client: &FakeClient,
    source: &Source,
    dir: &Path,
    run_ts: &str,
    options: Options,
) -> SellerSummary {
    let budget = RefreshBudget::new(options.refresh_limit);
    scrape_seller(
        client,
        source,
        dir,
        run_ts,
        &options,
        &AtomicBool::new(false),
        &budget,
    )
    .unwrap()
}

fn opts() -> Options {
    Options::default()
}

fn all(
    list: &[Source],
    dir: &Path,
    run_ts: &str,
    client: &FakeClient,
    options: Options,
    workers: i128,
    only: Option<&[&str]>,
) -> Vec<SellerSummary> {
    let only: Option<HashSet<String>> = only.map(|o| o.iter().map(|s| s.to_string()).collect());
    let interrupt = Interrupt::default();
    scrape_all(
        &sources(list),
        dir,
        run_ts,
        &options,
        Pool {
            workers,
            rps: 8.0,
            client_factory: Some(client.factory()),
        },
        only.as_ref(),
        &mut |_| {},
        &interrupt,
    )
    .unwrap()
    .summaries
}

fn shard(dir: &Path) -> Shard {
    load_shard(dir, "sellerx").unwrap()
}

fn get<'a>(shard: &'a Shard, id: &str, key: &str) -> &'a Value {
    &shard[id][key]
}

fn index(dir: &Path) -> Map {
    obj(&read_json(&dir.join("index.json"))).clone()
}

fn index_sellers(dir: &Path) -> Vec<(String, String)> {
    index(dir)["sellers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (obj(s)["id"].py_str(), obj(s)["album_count"].py_str()))
        .collect()
}

const T1: &str = "2026-08-17T12:00:00+10:00";
const T2: &str = "2026-08-18T12:00:00+10:00";
const T3: &str = "2026-08-19T12:00:00+10:00";
const T4: &str = "2026-08-20T12:00:00+10:00";
const T5: &str = "2026-08-21T12:00:00+10:00";

#[test]
fn unchanged_details_refresh_with_a_shared_budget() {
    let dir = common::tmp();
    run(
        &make_client(),
        dir.path(),
        "2026-08-01T00:00:00+00:00",
        opts(),
    );
    let mut saved = shard(dir.path());
    for album in saved.values_mut() {
        album.insert("price".into(), Value::Int(180));
    }
    write_shard(dir.path(), "sellerx", &saved).unwrap();
    let client = make_client();
    client.set("/albums/101", album_page("Item A", "CNY price: ¥280"));
    let result = run(
        &client,
        dir.path(),
        "2026-09-26T00:00:00+00:00",
        Options {
            refresh_days: 14,
            refresh_limit: 1,
            ..opts()
        },
    );
    assert_eq!((result.refreshed, result.deferred), (1, 1));
    let saved = shard(dir.path());
    assert!(matches!(get(&saved, "101", "price"), Value::Int(280)));
    assert_eq!(
        obj(get(&saved, "101", "price_evidence"))["token"].py_str(),
        "¥280"
    );
    assert!(matches!(get(&saved, "102", "price"), Value::Int(180)));
    assert_eq!(
        get(&saved, "102", "updated_at").py_str(),
        "2026-08-01T00:00:00+00:00"
    );
    assert_eq!(
        get(&saved, "102", "last_seen").py_str(),
        "2026-09-26T00:00:00+00:00"
    );
}

#[test]
fn refresh_dry_run_counts_without_writing() {
    let dir = common::tmp();
    run(
        &make_client(),
        dir.path(),
        "2026-08-01T00:00:00+00:00",
        opts(),
    );
    let before = std::fs::read(dir.path().join("catalog/sellerx.json")).unwrap();
    let client = make_client();
    let result = run(
        &client,
        dir.path(),
        "2026-09-26T00:00:00+00:00",
        Options {
            refresh_days: 14,
            refresh_limit: 1,
            dry_run: true,
            ..opts()
        },
    );
    assert_eq!((result.refreshed, result.deferred), (1, 1));
    assert!(client.calls().iter().all(|u| u.contains("albums?page=")));
    assert_eq!(
        std::fs::read(dir.path().join("catalog/sellerx.json")).unwrap(),
        before
    );
}

#[test]
fn failed_retry_is_persisted_and_targeted() {
    let dir = common::tmp();
    let broken = make_client().fetch_errors(&["/albums/101"]);
    all(
        &[seller()],
        dir.path(),
        "2026-09-01T00:00:00+00:00",
        &broken,
        opts(),
        4,
        None,
    );
    let first = read_run(dir.path(), "sellerx").unwrap();
    assert_eq!(first["failed_ids"].py_str(), r#"["101"]"#);
    assert!(!first["last_success"].truthy());
    let client = make_client();
    all(
        &[seller()],
        dir.path(),
        "2026-09-26T00:00:00+00:00",
        &client,
        Options {
            retry_failed: true,
            ..opts()
        },
        4,
        None,
    );
    let latest = read_run(dir.path(), "sellerx").unwrap();
    assert_eq!(latest["failed_ids"].py_str(), "[]");
    assert_eq!(latest["last_success"].py_str(), "2026-09-26T00:00:00+00:00");
    assert!(!client.called("/albums/102?"));
}

#[test]
fn delisted_failure_clears_only_after_a_complete_listing() {
    for complete in [true, false] {
        let dir = common::tmp();
        let broken = make_client().fetch_errors(&["/albums/101"]);
        all(
            &[seller()],
            dir.path(),
            "2026-09-01T00:00:00+00:00",
            &broken,
            opts(),
            4,
            None,
        );
        assert_eq!(
            read_run(dir.path(), "sellerx").unwrap()["failed_ids"].py_str(),
            r#"["101"]"#
        );
        let mut client = make_client();
        client.set("albums?page=1", list_item("102", "Item B"));
        if !complete {
            client = client.fetch_errors(&["albums?page=2"]);
        }
        all(
            &[seller()],
            dir.path(),
            "2026-09-26T00:00:00+00:00",
            &client,
            Options {
                retry_failed: true,
                ..opts()
            },
            4,
            None,
        );
        let latest = read_run(dir.path(), "sellerx").unwrap();
        assert_eq!(
            latest["failed_ids"].py_str(),
            if complete { "[]" } else { r#"["101"]"# }
        );
        assert_eq!(
            latest["last_success"].py_str(),
            if complete {
                "2026-09-26T00:00:00+00:00"
            } else {
                ""
            }
        );
        assert_eq!(
            latest["last_listing"].py_str(),
            if complete {
                "2026-09-26T00:00:00+00:00"
            } else {
                "2026-09-01T00:00:00+00:00"
            }
        );
        assert!(!client.called("/albums/101?"));
    }
}

#[test]
fn empty_detail_response_keeps_last_usable_record() {
    let dir = common::tmp();
    run(
        &make_client(),
        dir.path(),
        "2026-08-01T00:00:00+00:00",
        opts(),
    );
    let before = get(&shard(dir.path()), "101", "updated_at").py_str();
    let client = make_client();
    client.set("/albums/101", EMPTY_PAGE.into());
    let summary = run(
        &client,
        dir.path(),
        "2026-09-26T00:00:00+00:00",
        Options {
            full: true,
            ..opts()
        },
    );
    assert!(summary.failed_ids.contains(&"101".to_string()));
    assert_eq!(
        get(&shard(dir.path()), "101", "updated_at").py_str(),
        before
    );
}

#[test]
fn full_pass_records_titles_links_and_covers() {
    let dir = common::tmp();
    let summary = run(&make_client(), dir.path(), T1, opts());
    assert_eq!(
        (
            summary.scraped,
            summary.skipped,
            summary.failed,
            summary.error.as_str()
        ),
        (2, 0, 0, "")
    );
    let s = shard(dir.path());
    assert_eq!(
        s.keys().cloned().collect::<HashSet<_>>(),
        ["101", "102"].iter().map(|x| x.to_string()).collect()
    );
    assert_eq!(get(&s, "101", "title").py_str(), "Item A");
    assert_eq!(get(&s, "101", "list_title").py_str(), "Item A");
    assert_eq!(get(&s, "102", "title").py_str(), "Item B");
    assert_eq!(
        get(&s, "102", "list_title").py_str(),
        "Item B https://item.taobao.com/item.htm?id=7"
    );
    assert_eq!(
        get(&s, "101", "links").py_str(),
        r#"[{"platform": "weidian", "url": "https://weidian.com/item.html?itemID=5"}]"#
    );
    assert_eq!(
        get(&s, "102", "links").py_str(),
        r#"[{"platform": "taobao", "url": "https://item.taobao.com/item.htm?id=7"}]"#
    );
    assert_eq!(get(&s, "101", "thumb").py_str(), "thumbs/sellerx/101.jpg");
    assert_eq!(
        get(&s, "101", "album_url").py_str(),
        "https://sellerx.x.yupoo.com/albums/101?uid=1"
    );
    assert_eq!(get(&s, "101", "first_seen").py_str(), T1);
    assert!(dir.path().join("thumbs/sellerx/101.jpg").exists());
}

/// A listing whose pages carry the given (first, last) album ID ranges, with a
/// detail page for each.
fn paged(pages: &[(u32, u32)]) -> FakeClient {
    let client = FakeClient::default();
    for (number, &(first, last)) in pages.iter().enumerate() {
        let items = (first..=last)
            .map(|id| list_item(&id.to_string(), &format!("Item {id}")))
            .collect();
        client.set(&format!("albums?page={}", number + 1), items);
        for id in first..=last {
            client.set(
                &format!("/albums/{id}"),
                album_page(&format!("Item {id}"), ""),
            );
        }
    }
    client
}

fn run_once(client: &FakeClient, dir: &Path, run_ts: &str, options: Options) -> SellerSummary {
    all(&[seller()], dir, run_ts, client, options, 4, None).remove(0)
}

#[test]
fn short_listing_marks_nothing_gone_until_a_second_run_confirms_it() {
    let dir = common::tmp();
    let mut client = paged(&[(101, 106), (107, 112)]);
    client = client.fetch_errors(&["/albums/112?"]);
    let first = "2026-09-01T00:00:00+00:00";
    all(&[seller()], dir.path(), first, &client, opts(), 4, None);
    assert_eq!(
        read_run(dir.path(), "sellerx").unwrap()["failed_ids"].py_str(),
        r#"["112"]"#
    );

    // Page 2 now answers with no albums, as a soft block would.
    let short = paged(&[(101, 106)]);
    let second = "2026-09-02T00:00:00+00:00";
    let summary = &all(&[seller()], dir.path(), second, &short, opts(), 4, None)[0];
    assert!(!summary.listing_complete);
    assert!(
        summary.error.contains("not marked gone"),
        "{}",
        summary.error
    );
    assert!(
        shard(dir.path())
            .values()
            .all(|a| !a.contains_key("gone_since"))
    );
    let run = read_run(dir.path(), "sellerx").unwrap();
    assert_eq!(run["failed_ids"].py_str(), r#"["112"]"#);
    assert_eq!(run["last_listing"].py_str(), first);
    assert_eq!(get(&shard(dir.path()), "101", "last_seen").py_str(), second);

    let third = "2026-09-03T00:00:00+00:00";
    let summary = &all(&[seller()], dir.path(), third, &short, opts(), 4, None)[0];
    assert!(summary.listing_complete);
    assert_eq!(summary.error, "");
    let s = shard(dir.path());
    for id in 107..=111 {
        assert_eq!(get(&s, &id.to_string(), "gone_since").py_str(), third);
    }
    assert!(!s["101"].contains_key("gone_since"));
    let run = read_run(dir.path(), "sellerx").unwrap();
    assert_eq!(run["failed_ids"].py_str(), "[]");
    assert_eq!(run["last_listing"].py_str(), third);
}

#[test]
fn failed_albums_without_records_count_towards_a_short_listing() {
    let dir = common::tmp();
    let client = paged(&[(101, 106), (107, 112)]).fetch_errors(&[
        "/albums/11",
        "/albums/107",
        "/albums/108",
        "/albums/109",
    ]);
    let first = "2026-09-01T00:00:00+00:00";
    run_once(&client, dir.path(), first, opts());
    let failed = r#"["107", "108", "109", "110", "111", "112"]"#;
    assert_eq!(
        read_run(dir.path(), "sellerx").unwrap()["failed_ids"].py_str(),
        failed
    );
    assert_eq!(shard(dir.path()).len(), 6);

    let summary = run_once(
        &paged(&[(101, 106)]),
        dir.path(),
        "2026-09-02T00:00:00+00:00",
        opts(),
    );
    assert!(!summary.listing_complete);
    let run = read_run(dir.path(), "sellerx").unwrap();
    assert_eq!(run["failed_ids"].py_str(), failed);
    assert_eq!(run["last_listing"].py_str(), first);
}

/// IDs from `first` to `last` as strings.
fn ids(first: u32, last: u32) -> Vec<String> {
    (first..=last).map(|id| id.to_string()).collect()
}

fn gone(dir: &Path) -> Vec<String> {
    let mut ids: Vec<String> = shard(dir)
        .iter()
        .filter(|(_, a)| a.contains_key("gone_since"))
        .map(|(id, _)| id.clone())
        .collect();
    ids.sort();
    ids
}

#[test]
fn only_albums_missing_from_both_short_listings_are_marked_gone() {
    let dir = common::tmp();
    let all_three = paged(&[(101, 106), (107, 112), (113, 118)]);
    run_once(&all_three, dir.path(), T1, opts());
    let summary = run_once(&paged(&[(101, 106), (107, 112)]), dir.path(), T2, opts());
    assert_eq!(summary.short_missing, ids(113, 118));

    // A shorter listing confirms only what the last one also missed.
    let third = "2026-08-19T12:00:00+10:00";
    let summary = run_once(&paged(&[(101, 106)]), dir.path(), third, opts());
    assert!(!summary.listing_complete);
    assert_eq!(summary.short_missing, ids(107, 112));
    assert_eq!(gone(dir.path()), ids(113, 118));

    // A listing as long but shifted confirms none of the albums it misses.
    let dir = common::tmp();
    run_once(&all_three, dir.path(), T1, opts());
    run_once(&paged(&[(101, 106), (107, 112)]), dir.path(), T2, opts());
    let shifted = paged(&[(107, 112), (113, 118)]);
    let summary = run_once(&shifted, dir.path(), third, opts());
    assert_eq!(summary.short_missing, ids(101, 106));
    assert!(gone(dir.path()).is_empty());
}

#[test]
fn a_stale_failure_for_a_gone_album_keeps_its_gone_record() {
    let dir = common::tmp();
    run_once(&paged(&[(101, 106), (107, 107)]), dir.path(), T1, opts());
    run_once(&paged(&[(101, 106)]), dir.path(), T2, opts());
    let record = |dir: &Path| Value::Object(shard(dir)["107"].clone()).py_str();
    let before = record(dir.path());
    assert!(before.contains(T2));
    // A run summary left behind by an interrupted write still lists 107.
    write(
        &dir.path().join("runs/sellerx.json"),
        r#"{"failed_ids":["107"]}"#,
    );
    run_once(
        &paged(&[(101, 106)]),
        dir.path(),
        "2026-08-19T12:00:00+10:00",
        opts(),
    );
    assert_eq!(record(dir.path()), before);
    assert_eq!(
        read_run(dir.path(), "sellerx").unwrap()["failed_ids"].py_str(),
        "[]"
    );
}

#[test]
fn each_run_reports_the_albums_it_stored_first_and_those_listed_again() {
    let dir = common::tmp();
    let none: Vec<String> = Vec::new();
    // A seller's first run stores every album for the first time.
    let summary = run_once(&paged(&[(101, 106), (107, 112)]), dir.path(), T1, opts());
    assert_eq!(
        (summary.new_ids, summary.returned_ids),
        (ids(101, 112), none.clone())
    );

    // A short listing, as from a soft block, reports nothing new or returned
    // and marks nothing gone; the full listing after it reports only 113.
    let summary = run_once(&paged(&[(101, 106)]), dir.path(), T2, opts());
    assert!(!summary.listing_complete);
    assert_eq!(
        (summary.new_ids, summary.returned_ids),
        (none.clone(), none.clone())
    );
    let third = "2026-08-19T12:00:00+10:00";
    let summary = run_once(&paged(&[(101, 106), (107, 113)]), dir.path(), third, opts());
    assert_eq!(
        (summary.new_ids, summary.returned_ids),
        (ids(113, 113), none.clone())
    );
    assert!(gone(dir.path()).is_empty());

    // An album whose fetch failed is new on the run that first stores it.
    let fourth = "2026-08-20T12:00:00+10:00";
    let failing = paged(&[(101, 106), (107, 114)]).fetch_errors(&["/albums/114?"]);
    let summary = run_once(&failing, dir.path(), fourth, opts());
    assert_eq!(
        (summary.new_ids, summary.failed_ids),
        (none.clone(), ids(114, 114))
    );
    let fifth = "2026-08-21T12:00:00+10:00";
    let summary = run_once(&paged(&[(101, 106), (107, 114)]), dir.path(), fifth, opts());
    assert_eq!(summary.new_ids, ids(114, 114));

    // An album marked gone and then listed again is returned, not new.
    let sixth = "2026-08-22T12:00:00+10:00";
    run_once(&paged(&[(101, 106), (107, 113)]), dir.path(), sixth, opts());
    assert_eq!(gone(dir.path()), ids(114, 114));
    let seventh = "2026-08-23T12:00:00+10:00";
    let summary = run_once(
        &paged(&[(101, 106), (107, 114)]),
        dir.path(),
        seventh,
        opts(),
    );
    assert_eq!(
        (summary.new_ids, summary.returned_ids),
        (none, ids(114, 114))
    );
}

#[test]
fn a_listing_photo_count_change_is_recorded_without_a_detail_fetch() {
    let dir = common::tmp();
    let none: Vec<String> = Vec::new();
    let summary = run_once(&paged(&[(101, 106)]), dir.path(), T1, opts());
    assert_eq!(summary.recounted_ids, none);

    // 103 gains photos, 104's card loses its count, 105 is retitled and
    // loses photos; the rest are unchanged.
    let client = paged(&[(101, 106)]);
    let listing = (101..=106)
        .map(|id| {
            let item = match id {
                105 => list_item("105", "Item 105 restocked"),
                _ => list_item(&id.to_string(), &format!("Item {id}")),
            };
            match id {
                103 => item.replace(">3</span>", ">5</span>"),
                104 => item.replace("<span class=\"album__count\">3</span>", ""),
                105 => item.replace(">3</span>", ">2</span>"),
                _ => item,
            }
        })
        .collect();
    client.set("albums?page=1", listing);
    client.set("/albums/105", album_page("Item 105 restocked", ""));
    let mut summary = run_once(&client, dir.path(), T2, opts());
    summary.recounted_ids.sort();
    assert_eq!(summary.recounted_ids, vec!["103", "105"]);
    assert!(!client.called("/albums/103?"));
    assert!(client.called("/albums/105?"));
    let albums = shard(dir.path());
    let change = |id: &str| match albums[id].get("history") {
        Some(Value::Array(items)) => items.iter().map(Value::py_str).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    let event = |before: i64, after: i64| {
        json(&format!(
            r#"{{"at": "{T2}", "field": "photo count", "before": {before}, "after": {after}}}"#
        ))
        .py_str()
    };
    assert_eq!(change("103"), vec![event(3, 5)]);
    assert_eq!(change("105"), vec![event(3, 2)]);
    assert_eq!(change("104"), Vec::<String>::new());
    assert_eq!(get(&albums, "103", "photo_count").py_str(), "5");
    assert_eq!(get(&albums, "105", "photo_count").py_str(), "2");
    assert_eq!(get(&albums, "104", "photo_count").py_str(), "3");

    // A later run with the same counts records nothing more.
    let summary = run_once(&client, dir.path(), "2026-08-19T12:00:00+10:00", opts());
    assert_eq!(summary.recounted_ids, none);
    assert_eq!(
        shard(dir.path())["103"]["history"].py_str(),
        albums["103"]["history"].py_str()
    );
}

/// Albums 101 to 106 as listed, with (id, title, count) replacing the
/// default "Item {id}" and 3 photos.
fn recounted_listing(changes: &[(u32, &str, u32)]) -> FakeClient {
    let client = paged(&[(101, 106)]);
    let listing = (101..=106)
        .map(|id| match changes.iter().find(|(c, _, _)| *c == id) {
            Some(&(_, title, count)) => {
                list_item(&id.to_string(), title).replace(">3</span>", &format!(">{count}</span>"))
            }
            None => list_item(&id.to_string(), &format!("Item {id}")),
        })
        .collect();
    client.set("albums?page=1", listing);
    client
}

fn photo_count_events(dir: &Path, id: &str) -> Vec<String> {
    match shard(dir)[id].get("history") {
        Some(Value::Array(items)) => items
            .iter()
            .filter(|h| h.as_object().unwrap()["field"].py_str() == "photo count")
            .map(Value::py_str)
            .collect(),
        _ => Vec::new(),
    }
}

#[test]
fn a_recount_beside_a_failed_fetch_is_recorded_once() {
    let dir = common::tmp();
    run_once(&paged(&[(101, 106)]), dir.path(), T1, opts());
    // 103 is retitled and gains photos, but its album fetch fails: the old
    // record stays and the count change is still recorded.
    let failing =
        recounted_listing(&[(103, "Item 103 restocked", 5)]).fetch_errors(&["/albums/103?"]);
    let summary = run_once(&failing, dir.path(), T2, opts());
    assert_eq!(
        (summary.failed_ids.clone(), summary.recounted_ids),
        (ids(103, 103), ids(103, 103))
    );
    assert_eq!(get(&shard(dir.path()), "103", "title").py_str(), "Item 103");
    assert_eq!(photo_count_events(dir.path(), "103").len(), 1);
    // Retrying the failure stores the new title and records nothing more.
    let retry = recounted_listing(&[(103, "Item 103 restocked", 5)]);
    retry.set("/albums/103", album_page("Item 103 restocked", ""));
    let third = "2026-08-19T12:00:00+10:00";
    let options = Options {
        retry_failed: true,
        ..opts()
    };
    let summary = run_once(&retry, dir.path(), third, options);
    assert_eq!(
        (summary.resolved_ids, summary.recounted_ids),
        (ids(103, 103), vec![])
    );
    let albums = shard(dir.path());
    assert_eq!(get(&albums, "103", "title").py_str(), "Item 103 restocked");
    assert_eq!(get(&albums, "103", "photo_count").py_str(), "5");
    assert_eq!(photo_count_events(dir.path(), "103").len(), 1);
}

#[test]
fn a_record_without_a_listed_count_takes_its_first_as_the_baseline() {
    let dir = common::tmp();
    run_once(&paged(&[(101, 106)]), dir.path(), T1, opts());
    // A record written before the listed count was stored.
    let mut saved = shard(dir.path());
    for album in saved.values_mut() {
        album.shift_remove("list_photo_count");
    }
    write_shard(dir.path(), "sellerx", &saved).unwrap();
    let summary = run_once(
        &recounted_listing(&[(103, "Item 103", 5)]),
        dir.path(),
        T2,
        opts(),
    );
    assert_eq!(summary.recounted_ids, Vec::<String>::new());
    assert!(photo_count_events(dir.path(), "103").is_empty());
    let third = "2026-08-19T12:00:00+10:00";
    let summary = run_once(
        &recounted_listing(&[(103, "Item 103", 6)]),
        dir.path(),
        third,
        opts(),
    );
    assert_eq!(summary.recounted_ids, ids(103, 103));
    assert_eq!(
        photo_count_events(dir.path(), "103"),
        vec![
            json(&format!(
                r#"{{"at": "{third}", "field": "photo count", "before": 5, "after": 6}}"#
            ))
            .py_str()
        ]
    );
}

#[test]
fn a_blocked_run_does_not_confirm_a_short_listing() {
    let dir = common::tmp();
    run_once(&paged(&[(101, 106), (107, 112)]), dir.path(), T1, opts());
    run_once(&paged(&[(101, 106)]), dir.path(), T2, opts());
    let blocked = paged(&[(101, 106)]).blocked(&["/albums/10"]);
    let summary = run_once(
        &blocked,
        dir.path(),
        "2026-08-19T12:00:00+10:00",
        Options {
            full: true,
            ..opts()
        },
    );
    assert!(
        summary.error.starts_with("blocked: aborted"),
        "{}",
        summary.error
    );
    assert!(summary.error.contains("not marked gone"));
    assert!(!summary.listing_complete);
    assert_eq!(summary.short_missing, ids(107, 112));
    assert!(
        shard(dir.path())
            .values()
            .all(|a| !a.contains_key("gone_since"))
    );
}

#[test]
fn incremental_skips_unchanged_and_retains_delisted() {
    let dir = common::tmp();
    run(&make_client(), dir.path(), T1, opts());
    let client = make_client();
    let summary = run(&client, dir.path(), T2, opts());
    assert_eq!((summary.skipped, summary.scraped), (2, 0));
    assert!(!client.called("/albums/101"));
    assert_eq!(get(&shard(dir.path()), "101", "first_seen").py_str(), T1);
    let only_102 = FakeClient::new(&[
        (
            "albums?page=1",
            list_item("102", "Item B https://item.taobao.com/item.htm?id=7"),
        ),
        ("albums?page=2", EMPTY_PAGE.into()),
    ]);
    run(&only_102, dir.path(), T2, opts());
    assert_eq!(shard(dir.path()).len(), 2);
}

#[test]
fn layout_change_guard_preserves_the_shard() {
    let dir = common::tmp();
    run(&make_client(), dir.path(), T1, opts());
    let summary = run(
        &FakeClient::new(&[("albums?page=1", EMPTY_PAGE.into())]),
        dir.path(),
        T2,
        opts(),
    );
    assert!(!summary.error.is_empty());
    assert!(dir.path().join("debug/sellerx-page1.html").exists());
    assert_eq!(shard(dir.path()).len(), 2);
}

#[test]
fn pagination_stops_on_a_repeated_page() {
    let dir = common::tmp();
    let list = list_item("101", "Item A")
        + &list_item("102", "Item B https://item.taobao.com/item.htm?id=7");
    let client = FakeClient::new(&[
        ("albums?page=1", list.clone()),
        ("albums?page=2", list),
        ("albums?page=3", EMPTY_PAGE.into()),
        (
            "/albums/101",
            album_page("Item A", "weidian.com/item.html?itemID=5"),
        ),
        ("/albums/102", album_page("Item B", "plain text")),
    ]);
    let summary = run(&client, dir.path(), T1, opts());
    assert_eq!((summary.error.as_str(), summary.scraped), ("", 2));
    assert!(!client.called("page=3"));
}

#[test]
fn blocked_streaks_abort_the_seller() {
    let dir = common::tmp();
    let summary = run(
        &FakeClient::default().blocked(&["sellerx"]),
        dir.path(),
        T1,
        opts(),
    );
    assert!(summary.error.contains("blocked"));
    let dir = common::tmp();
    let kept = json(
        r#"{"999": {"id": "999", "seller": "sellerx", "title": "kept", "list_title": "kept", "thumb": "thumbs/sellerx/999.jpg", "album_url": "https://sellerx.x.yupoo.com/albums/999", "links": [], "category": "", "photo_count": 1, "first_seen": "2026-08-01T00:00:00+10:00", "updated_at": "2026-08-01T00:00:00+10:00"}}"#,
    );
    let kept: Shard = obj(&kept)
        .iter()
        .map(|(k, v)| (k.clone(), obj(v).clone()))
        .collect();
    write_shard(dir.path(), "sellerx", &kept).unwrap();
    let list: String = ["101", "102", "103", "104"]
        .iter()
        .map(|a| list_item(a, &format!("Item {a}")))
        .collect();
    let client = FakeClient::new(&[
        ("albums?page=1", list),
        ("albums?page=2", EMPTY_PAGE.into()),
    ])
    .blocked(&["/albums/"]);
    let summary = run(&client, dir.path(), T1, opts());
    assert!(summary.error.contains("blocked"));
    assert_eq!(summary.failed, 3);
    let s = shard(dir.path());
    assert_eq!(s.keys().cloned().collect::<Vec<_>>(), ["999"]);
    assert_eq!(get(&s, "999", "title").py_str(), "kept");
}

fn seller_of(aids: &[&str]) -> Vec<(String, String)> {
    let list: String = aids
        .iter()
        .map(|a| list_item(a, &format!("Item {a}")))
        .collect();
    let mut pages = vec![
        ("albums?page=1".to_string(), list),
        ("albums?page=2".to_string(), EMPTY_PAGE.to_string()),
    ];
    for a in aids {
        pages.push((
            format!("/albums/{a}"),
            album_page(&format!("Item {a}"), "plain text"),
        ));
    }
    pages
}

fn client_of(pages: &[(String, String)]) -> FakeClient {
    let refs: Vec<(&str, String)> = pages.iter().map(|(m, t)| (m.as_str(), t.clone())).collect();
    FakeClient::new(&refs)
}

#[test]
fn all_failed_fetches_report_an_error_but_partial_failures_do_not() {
    let dir = common::tmp();
    let list: String = ["101", "102", "103"]
        .iter()
        .map(|a| list_item(a, &format!("Item {a}")))
        .collect();
    let client = FakeClient::new(&[
        ("albums?page=1", list),
        ("albums?page=2", EMPTY_PAGE.into()),
    ])
    .fetch_errors(&["/albums/"]);
    let summary = run(&client, dir.path(), T1, opts());
    assert_eq!(
        (summary.scraped, summary.failed, summary.error.as_str()),
        (0, 3, "all 3 album fetches failed")
    );
    let dir = common::tmp();
    let mut pages = seller_of(&["101", "102", "103"]);
    pages.retain(|(m, _)| m != "/albums/103");
    let summary = run(
        &client_of(&pages).fetch_errors(&["/albums/103"]),
        dir.path(),
        T1,
        opts(),
    );
    assert_eq!(
        (summary.scraped, summary.failed, summary.error.as_str()),
        (2, 1, "")
    );
}

#[test]
fn consecutive_fetch_failures_abort_the_seller_and_reset_on_success() {
    let twelve = [
        "101", "102", "103", "104", "105", "106", "107", "108", "109", "110", "111", "112",
    ];
    let list: String = twelve
        .iter()
        .map(|a| list_item(a, &format!("Item {a}")))
        .collect();
    let dir = common::tmp();
    let client = FakeClient::new(&[
        ("albums?page=1", list.clone()),
        ("albums?page=2", EMPTY_PAGE.into()),
    ])
    .fetch_errors(&["/albums/"]);
    let summary = run(&client, dir.path(), T1, opts());
    assert_eq!(summary.failed, 10);
    assert!(summary.error.contains("aborted after 10 consecutive"));
    assert!(!client.called("/albums/111"));

    let dir = common::tmp();
    let mut pages = seller_of(&twelve[..11]);
    pages.retain(|(m, _)| m == "albums?page=1" || m == "albums?page=2" || m == "/albums/110");
    let first_nine_and_eleventh = [
        "/albums/101",
        "/albums/102",
        "/albums/103",
        "/albums/104",
        "/albums/105",
        "/albums/106",
        "/albums/107",
        "/albums/108",
        "/albums/109",
        "/albums/111",
    ];
    let client = client_of(&pages).fetch_errors(&first_nine_and_eleventh);
    let summary = run(&client, dir.path(), T1, opts());
    assert_eq!(
        (summary.scraped, summary.failed, summary.error.as_str()),
        (1, 10, "")
    );
    assert!(client.called("/albums/111"));

    let dir = common::tmp();
    let client = FakeClient::new(&[
        ("albums?page=1", list),
        ("albums?page=2", EMPTY_PAGE.into()),
    ])
    .fetch_errors(&first_nine_and_eleventh)
    .blocked(&["/albums/110"]);
    let summary = run(&client, dir.path(), T1, opts());
    assert_eq!(summary.failed, 10);
    assert!(!summary.error.starts_with("blocked: aborted"));
    assert!(summary.error.contains("aborted after 10 consecutive"));
    assert!(summary.error.contains("blocked with HTTP 429"));
    assert!(!client.called("/albums/111"));
}

#[test]
fn a_fetch_failure_abort_does_not_confirm_a_short_listing() {
    let dir = common::tmp();
    run_once(&paged(&[(101, 112), (201, 206)]), dir.path(), T1, opts());
    run_once(&paged(&[(101, 112)]), dir.path(), T2, opts());
    let failing = paged(&[(101, 112)]).fetch_errors(&["/albums/1"]);
    let summary = run_once(
        &failing,
        dir.path(),
        "2026-08-19T12:00:00+10:00",
        Options {
            full: true,
            ..opts()
        },
    );
    assert_eq!(summary.failed, 10);
    assert!(summary.error.starts_with("aborted after 10 consecutive"));
    assert!(summary.error.contains("not marked gone"));
    assert!(!summary.listing_complete);
    assert_eq!(summary.short_missing, ids(201, 206));
    assert!(
        shard(dir.path())
            .values()
            .all(|a| !a.contains_key("gone_since"))
    );
}

#[test]
fn thumb_blocks_disable_covers_after_three_in_a_row_and_reset_on_success() {
    let dir = common::tmp();
    let client =
        client_of(&seller_of(&["101", "102", "103", "104", "105"])).block_downloads(&[true; 5]);
    let summary = run(&client, dir.path(), T1, opts());
    assert_eq!(
        (
            summary.error.as_str(),
            summary.scraped,
            summary.failed,
            summary.thumbs_blocked
        ),
        ("", 5, 0, true)
    );
    assert_eq!(client.downloads().len(), 3);
    let s = shard(dir.path());
    assert_eq!(s.len(), 5);
    assert_eq!(get(&s, "105", "thumb").py_str(), "thumbs/sellerx/105.jpg");
    let dir = common::tmp();
    let client = client_of(&seller_of(&["101", "102", "103", "104", "105"]))
        .block_downloads(&[true, true, false, true, true]);
    let summary = run(&client, dir.path(), T1, opts());
    assert_eq!(
        (
            summary.error.as_str(),
            summary.scraped,
            summary.thumbs_blocked
        ),
        ("", 5, false)
    );
    assert_eq!(client.downloads().len(), 5);
}

#[test]
fn an_album_with_no_cover_records_no_thumb_path() {
    let dir = common::tmp();
    let client = FakeClient::new(&[
        ("albums?page=1", no_cover_item("501", "No cover")),
        ("albums?page=2", EMPTY_PAGE.into()),
        ("/albums/501", album_page("No cover", "plain text")),
    ]);
    let summary = run(&client, dir.path(), T1, opts());
    assert_eq!(summary.scraped, 1);
    assert!(client.downloads().is_empty());
    assert_eq!(get(&shard(dir.path()), "501", "thumb").py_str(), "");
    assert!(!dir.path().join("thumbs").exists());
}

#[test]
fn scrape_all_writes_the_index_and_keeps_scoped_sellers() {
    let dir = common::tmp();
    let mut list = sources(&[seller()]);
    list.insert(
        "shop:weidian-7".into(),
        Source::new(
            "shop",
            "weidian-7",
            "weidian",
            "https://weidian.com/?userid=7",
            "weidian 7",
        ),
    );
    let interrupt = Interrupt::default();
    let summaries = scrape_all(
        &list,
        dir.path(),
        T1,
        &opts(),
        Pool {
            workers: 4,
            rps: 8.0,
            client_factory: Some(make_client().factory()),
        },
        None,
        &mut |_| {},
        &interrupt,
    )
    .unwrap()
    .summaries;
    assert_eq!(
        summaries
            .iter()
            .map(|s| s.seller.as_str())
            .collect::<Vec<_>>(),
        ["sellerx"]
    );
    let i = index(dir.path());
    assert_eq!(i["generated_at"].py_str(), T1);
    assert_eq!(
        index_sellers(dir.path()),
        [("sellerx".to_string(), "2".to_string())]
    );
    assert_eq!(
        obj(&i["sellers"].as_array().unwrap()[0])["shard"].py_str(),
        "catalog/sellerx.json"
    );
    assert_eq!(
        obj(&i["shops"].as_array().unwrap()[0])["id"].py_str(),
        "weidian-7"
    );

    let dir = common::tmp();
    let other = json(
        r#"{"7": {"id": "7", "seller": "othersella", "title": "kept", "list_title": "kept", "thumb": "thumbs/othersella/7.jpg", "album_url": "https://othersella.x.yupoo.com/albums/7", "links": [], "category": "", "photo_count": 1, "first_seen": "2026-08-01T00:00:00+10:00", "updated_at": "2026-08-01T00:00:00+10:00"}}"#,
    );
    write_shard(
        dir.path(),
        "othersella",
        &obj(&other)
            .iter()
            .map(|(k, v)| (k.clone(), obj(v).clone()))
            .collect(),
    )
    .unwrap();
    let summaries = all(
        &[seller(), source("othersella", false)],
        dir.path(),
        T1,
        &make_client(),
        opts(),
        4,
        Some(&["sellerx"]),
    );
    assert_eq!(
        summaries
            .iter()
            .map(|s| s.seller.as_str())
            .collect::<Vec<_>>(),
        ["sellerx"]
    );
    assert_eq!(
        index_sellers(dir.path())[0],
        ("othersella".to_string(), "1".to_string())
    );
    assert_eq!(index_sellers(dir.path())[1].0, "sellerx");
}

fn aged_client() -> FakeClient {
    FakeClient::new(&[
        (
            "albums?page=1",
            list_item("250700000", "Fresh") + &list_item("9000000", "Ancient"),
        ),
        ("albums?page=2", EMPTY_PAGE.into()),
        ("/albums/250700000", album_page("Fresh", "")),
        ("/albums/9000000", album_page("Ancient", "")),
    ])
}

#[test]
fn max_age_days_skips_trusts_stored_dates_and_keeps_old_records() {
    let dir = common::tmp();
    let client = aged_client();
    let summary = run(
        &client,
        dir.path(),
        T2,
        Options {
            max_age_days: 180,
            ..opts()
        },
    );
    assert_eq!((summary.scraped, summary.skipped_old), (1, 1));
    assert!(!client.called("/albums/9000000"));
    assert!(!client.downloads().iter().any(|u| u.contains("9000000")));
    assert_eq!(
        shard(dir.path()).keys().cloned().collect::<Vec<_>>(),
        ["250700000"]
    );

    let dir = common::tmp();
    let summary = run(&aged_client(), dir.path(), T2, opts());
    assert_eq!((summary.scraped, summary.skipped_old), (2, 0));
    run(
        &aged_client(),
        dir.path(),
        T2,
        Options {
            max_age_days: 180,
            full: true,
            ..opts()
        },
    );
    assert_eq!(shard(dir.path()).len(), 2);

    let path = dir.path().join("catalog/sellerx.json");
    let mut payload = read_json(&path);
    for album in payload
        .as_object_mut()
        .unwrap()
        .get_mut("albums")
        .unwrap()
        .as_array_mut()
        .unwrap()
    {
        let album = album.as_object_mut().unwrap();
        if album["id"].py_str() == "9000000" {
            album.insert("date_published".into(), "2026-08-01".into());
        }
    }
    write(
        &path,
        lamp::pyjson::dumps(&payload, lamp::pyjson::Style::Default),
    );
    let client = aged_client();
    let summary = run(
        &client,
        dir.path(),
        T2,
        Options {
            max_age_days: 180,
            full: true,
            ..opts()
        },
    );
    assert_eq!(summary.skipped_old, 0);
    assert!(client.called("/albums/9000000"));
}

fn unreadable_cards(ids: &[&str]) -> String {
    ids.iter()
        .map(|a| format!("<a class=\"mystery__main\" href=\"/albums/{a}\">x</a>"))
        .collect()
}

#[test]
fn unreadable_pages_report_a_layout_change_and_mark_nothing_gone() {
    let dir = common::tmp();
    let summary = run(
        &FakeClient::new(&[(
            "albums?page=1",
            format!(
                "<html><body>{}</body></html>",
                unreadable_cards(&["901", "902", "903"])
            ),
        )]),
        dir.path(),
        T2,
        opts(),
    );
    assert!(summary.error.contains("layout change"));
    assert!(dir.path().join("debug/sellerx-page1.html").exists());
    for page2 in [
        unreadable_cards(&["102", "103", "104"]),
        list_item("105", "Item E") + &unreadable_cards(&["102", "103", "104"]),
    ] {
        let dir = common::tmp();
        run(&make_client(), dir.path(), T1, opts());
        let client = FakeClient::new(&[
            ("albums?page=1", list_item("101", "Item A")),
            ("albums?page=2", page2),
        ]);
        let summary = run(&client, dir.path(), T2, opts());
        assert!(summary.error.contains("layout change"));
        assert!(!summary.listing_complete);
        assert!(dir.path().join("debug/sellerx-page2.html").exists());
        let s = shard(dir.path());
        assert_eq!(s.len(), 2);
        assert!(s.values().all(|a| !a.contains_key("gone_since")));
    }
}

#[test]
fn empty_pages_report_an_empty_seller_not_a_layout_change() {
    for html in [
        "<html><body><a href=\"/albums/12345\">featured</a></body></html>",
        EMPTY_PAGE,
    ] {
        let dir = common::tmp();
        let summary = run(
            &FakeClient::new(&[("albums?page=1", html.into())]),
            dir.path(),
            T2,
            opts(),
        );
        assert!(summary.error.contains("empty or closed seller"));
        assert!(!summary.error.contains("layout change"));
    }
    let dir = common::tmp();
    let summary = run(
        &FakeClient::new(&[("albums?page=1", EMPTY_PAGE.into())]),
        dir.path(),
        T2,
        Options {
            dry_run: true,
            ..opts()
        },
    );
    assert!(summary.error.contains("empty or closed seller"));
    assert!(!dir.path().join("debug").exists());
}

#[test]
fn skip_is_honoured_except_for_an_explicit_seller_and_the_index_follows() {
    let dir = common::tmp();
    let list = [seller(), source("skipme", true)];
    let summaries = all(&list, dir.path(), T2, &make_client(), opts(), 4, None);
    assert_eq!(
        summaries
            .iter()
            .map(|s| s.seller.as_str())
            .collect::<Vec<_>>(),
        ["sellerx"]
    );
    assert_eq!(
        index_sellers(dir.path())
            .iter()
            .map(|s| s.0.as_str())
            .collect::<Vec<_>>(),
        ["sellerx"]
    );
    let summaries = all(
        &list,
        dir.path(),
        T2,
        &make_client(),
        opts(),
        4,
        Some(&["skipme"]),
    );
    assert_eq!(
        summaries
            .iter()
            .map(|s| s.seller.as_str())
            .collect::<Vec<_>>(),
        ["skipme"]
    );

    let dir = common::tmp();
    all(&[seller()], dir.path(), T1, &make_client(), opts(), 4, None);
    all(
        &[source("sellerx", true)],
        dir.path(),
        T2,
        &make_client(),
        opts(),
        4,
        None,
    );
    assert_eq!(
        index_sellers(dir.path()),
        [("sellerx".to_string(), "2".to_string())]
    );
}

#[test]
fn the_default_limiter_keeps_the_politeness_floor() {
    let (global, host, overrides) = lamp::scrape::limiter_settings(12.0);
    assert_eq!((global, host), (12.0, 1.0));
    assert_eq!(overrides, [("photo.yupoo.com", 12.0)]);
}

#[test]
fn several_sellers_are_scraped_and_indexed_once_per_item() {
    let dir = common::tmp();
    let summaries = all(
        &[seller(), source("sellery", false)],
        dir.path(),
        T1,
        &make_client(),
        opts(),
        2,
        None,
    );
    assert_eq!(
        summaries
            .iter()
            .map(|s| s.seller.as_str())
            .collect::<Vec<_>>(),
        ["sellerx", "sellery"]
    );
    assert!(summaries.iter().all(|s| s.scraped == 2));
    assert_eq!(load_shard(dir.path(), "sellery").unwrap().len(), 2);
    let i = index(dir.path());
    let list = i["sellers"].as_array().unwrap();
    let count: i128 = list
        .iter()
        .map(|s| match obj(s)["album_count"] {
            Value::Int(n) => n,
            _ => 0,
        })
        .sum();
    let ids: usize = list
        .iter()
        .map(|s| obj(s)["album_ids"].as_array().unwrap().len())
        .sum();
    assert_eq!((count, ids), (2, 2));
}

#[test]
fn a_corrupt_shard_errors_its_seller_not_the_run() {
    let dir = common::tmp();
    write(&dir.path().join("catalog/sellerx.json"), "{broken");
    let summaries = all(
        &[seller(), source("sellery", false)],
        dir.path(),
        T2,
        &make_client(),
        opts(),
        4,
        None,
    );
    assert!(summaries[0].error.contains("corrupt shard"));
    assert_eq!(summaries[1].scraped, 2);
    assert_eq!(
        index_sellers(dir.path()),
        [
            ("sellerx".to_string(), "0".to_string()),
            ("sellery".to_string(), "2".to_string())
        ]
    );
}

#[test]
fn the_shard_is_flushed_every_hundred_albums() {
    let dir = common::tmp();
    let ids: Vec<String> = (101..251).map(|a| a.to_string()).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let client = client_of(&seller_of(&refs));
    let seen = Arc::new(Mutex::new(None));
    let (seen_hook, root) = (seen.clone(), dir.path().to_path_buf());
    *client.0.hook.lock().unwrap() = Some(Arc::new(move |url: &str| {
        if url.contains("/albums/201?") {
            *seen_hook.lock().unwrap() = Some(load_shard(&root, "sellerx").unwrap().len());
        }
    }));
    let summary = run(&client, dir.path(), T1, opts());
    assert_eq!(summary.scraped, 150);
    assert_eq!(*seen.lock().unwrap(), Some(100));
    assert_eq!(shard(dir.path()).len(), 150);
}

#[test]
fn dry_run_previews_without_album_fetches_or_writes() {
    let dir = common::tmp();
    let client = make_client();
    let summary = run(
        &client,
        dir.path(),
        T1,
        Options {
            dry_run: true,
            ..opts()
        },
    );
    assert_eq!(
        (summary.scraped, summary.skipped, summary.failed),
        (2, 0, 0)
    );
    assert!(client.called("albums?page=1"));
    assert!(!client.called("/albums/101") && !client.called("/albums/102"));
    assert!(client.downloads().is_empty());
    assert!(!dir.path().join("catalog/sellerx.json").exists());
    let summaries = all(
        &[seller()],
        dir.path(),
        T1,
        &make_client(),
        Options {
            dry_run: true,
            ..opts()
        },
        4,
        None,
    );
    assert_eq!(summaries[0].scraped, 2);
    assert!(!dir.path().join("index.json").exists());
}

fn pre_price_record(extra: &str) -> Shard {
    let mut record = obj(&json(r#"{"id": "101", "seller": "sellerx", "title": "Item A", "list_title": "Item A", "thumb": "thumbs/sellerx/101.jpg", "album_url": "https://sellerx.x.yupoo.com/albums/101?uid=1", "links": [], "category": "", "photo_count": 3, "first_seen": "2026-08-01T00:00:00+10:00", "updated_at": "2026-08-01T00:00:00+10:00"}"#)).clone();
    if !extra.is_empty() {
        for (k, v) in obj(&json(extra)) {
            record.insert(k.clone(), v.clone());
        }
    }
    [("101".to_string(), record)].into_iter().collect()
}

fn one_album_client(desc: &str) -> FakeClient {
    FakeClient::new(&[
        ("albums?page=1", list_item("101", "Item A")),
        ("albums?page=2", EMPTY_PAGE.into()),
        ("/albums/101", album_page("Item A", desc)),
    ])
}

fn write_thumb(dir: &Path) {
    write(&dir.join("thumbs/sellerx/101.jpg"), b"old cover");
}

#[test]
fn price_backfill_fetches_pre_price_records_but_skips_priced_ones() {
    let dir = common::tmp();
    write_shard(dir.path(), "sellerx", &pre_price_record("")).unwrap();
    let client = one_album_client("Nike Tech Fleece ¥180 Black");
    let summary = run(&client, dir.path(), T2, opts());
    assert_eq!((summary.skipped, summary.scraped), (0, 1));
    assert!(client.called("/albums/101"));
    let s = shard(dir.path());
    assert!(matches!(get(&s, "101", "price"), Value::Int(180)));
    assert_eq!(
        get(&s, "101", "first_seen").py_str(),
        "2026-08-01T00:00:00+10:00"
    );
    let dir = common::tmp();
    write_shard(dir.path(), "sellerx", &pre_price_record(r#"{"price": 0}"#)).unwrap();
    let client = one_album_client("¥180");
    let summary = run(&client, dir.path(), T2, opts());
    assert_eq!((summary.skipped, summary.scraped), (1, 0));
    assert!(!client.called("/albums/101"));
}

#[test]
fn cover_refetch_rules() {
    let dir = common::tmp();
    write_shard(dir.path(), "sellerx", &pre_price_record("")).unwrap();
    write_thumb(dir.path());
    let client = one_album_client("¥180");
    assert_eq!(run(&client, dir.path(), T2, opts()).scraped, 1);
    assert!(client.downloads().is_empty());
    let s = shard(dir.path());
    assert_eq!(
        get(&s, "101", "thumb_url").py_str(),
        "https://photo.yupoo.com/s/101/small.jpg"
    );
    assert!(!s["101"].get("cover_prepared").is_some_and(Value::truthy));

    let dir = common::tmp();
    write_thumb(dir.path());
    write_shard(
        dir.path(),
        "sellerx",
        &pre_price_record(r#"{"thumb_url": "https://photo.yupoo.com/s/101/older.jpg"}"#),
    )
    .unwrap();
    let client = one_album_client("¥180");
    run(&client, dir.path(), T2, opts());
    assert_eq!(client.downloads().len(), 1);
    let client = one_album_client("¥180");
    run(
        &client,
        dir.path(),
        "2026-08-19T12:00:00+10:00",
        Options {
            full: true,
            ..opts()
        },
    );
    assert_eq!(client.downloads().len(), 1);

    let dir = common::tmp();
    write_shard(
        dir.path(),
        "sellerx",
        &pre_price_record(r#"{"price": 0, "thumb": ""}"#),
    )
    .unwrap();
    let client = one_album_client("¥180");
    let summary = run(&client, dir.path(), T2, opts());
    assert_eq!(
        (summary.skipped, summary.scraped, summary.thumbs_refetched),
        (1, 0, 1)
    );
    assert!(!client.called("/albums/101"));
    assert_eq!(client.downloads().len(), 1);
    assert_eq!(
        get(&shard(dir.path()), "101", "thumb").py_str(),
        "thumbs/sellerx/101.jpg"
    );
    let client = one_album_client("¥180");
    let summary = run(&client, dir.path(), "2026-08-19T12:00:00+10:00", opts());
    assert_eq!(summary.thumbs_refetched, 0);
    assert!(client.downloads().is_empty());

    let dir = common::tmp();
    write_thumb(dir.path());
    write_shard(
        dir.path(),
        "sellerx",
        &pre_price_record(
            r#"{"price": 0, "thumb_url": "https://photo.yupoo.com/s/101/older.jpg"}"#,
        ),
    )
    .unwrap();
    let client = one_album_client("¥180");
    let summary = run(&client, dir.path(), T2, opts());
    assert_eq!((summary.skipped, summary.thumbs_refetched), (1, 1));
    assert!(!client.called("/albums/101"));
    assert_eq!(
        get(&shard(dir.path()), "101", "thumb_url").py_str(),
        "https://photo.yupoo.com/s/101/small.jpg"
    );
}

#[test]
fn a_failed_cover_download_keeps_the_old_url_so_it_is_retried() {
    let dir = common::tmp();
    write_thumb(dir.path());
    let older = "https://photo.yupoo.com/s/101/older.jpg";
    write_shard(
        dir.path(),
        "sellerx",
        &pre_price_record(&format!(r#"{{"thumb_url": "{older}"}}"#)),
    )
    .unwrap();
    let client = one_album_client("¥180").block_downloads(&[true]);
    assert_eq!(run(&client, dir.path(), T2, opts()).scraped, 1);
    assert_eq!(get(&shard(dir.path()), "101", "thumb_url").py_str(), older);
    let summary = run(
        &one_album_client("¥180"),
        dir.path(),
        "2026-08-19T12:00:00+10:00",
        opts(),
    );
    assert_eq!(summary.thumbs_refetched, 1);
    assert_ne!(get(&shard(dir.path()), "101", "thumb_url").py_str(), older);
}

#[test]
fn listing_stamps_last_seen_and_marks_delisted_albums_gone() {
    let dir = common::tmp();
    run(&make_client(), dir.path(), T1, opts());
    let only_102 = FakeClient::new(&[
        (
            "albums?page=1",
            list_item("102", "Item B https://item.taobao.com/item.htm?id=7"),
        ),
        ("albums?page=2", EMPTY_PAGE.into()),
    ]);
    run(&only_102, dir.path(), T2, opts());
    let s = shard(dir.path());
    assert_eq!(get(&s, "101", "gone_since").py_str(), T2);
    assert_eq!(get(&s, "101", "last_seen").py_str(), T1);
    assert_eq!(get(&s, "102", "last_seen").py_str(), T2);
    assert!(!s["102"].contains_key("gone_since"));
    all(
        &[seller()],
        dir.path(),
        "2026-08-19T12:00:00+10:00",
        &only_102,
        opts(),
        4,
        None,
    );
    assert_eq!(index_sellers(dir.path())[0].1, "1");
    run(
        &make_client(),
        dir.path(),
        "2026-08-20T12:00:00+10:00",
        opts(),
    );
    assert!(!shard(dir.path())["101"].contains_key("gone_since"));
}

#[test]
fn a_stopped_seller_saves_nothing_it_has_not_listed() {
    let dir = common::tmp();
    let client = make_client();
    let options = opts();
    let summary = scrape_seller(
        &client,
        &seller(),
        dir.path(),
        T2,
        &options,
        &AtomicBool::new(true),
        &RefreshBudget::new(100),
    )
    .unwrap();
    assert_eq!(summary.error, "interrupted before the listing finished");
    assert!(client.calls().is_empty());
    assert!(!dir.path().join("catalog/sellerx.json").exists());
}

/// `scrape_all` for sellerx with these options; its `--notify` rows as
/// (album_id, new) pairs in id order.
fn scrape_rows(
    dir: &Path,
    run_ts: &str,
    options: Options,
) -> lamp::errors::Result<Vec<(String, bool)>> {
    Ok(notify_run(make_client().factory(), dir, run_ts, options)?.1)
}

/// `scrape_all` for sellerx with clients from `factory`: its summary and its
/// `--notify` rows as (album_id, new) pairs in id order.
fn notify_run(
    factory: ClientFactory,
    dir: &Path,
    run_ts: &str,
    options: Options,
) -> lamp::errors::Result<(SellerSummary, Vec<(String, bool)>)> {
    let mut outcome = scrape_all(
        &sources(&[seller()]),
        dir,
        run_ts,
        &options,
        Pool {
            workers: 1,
            rps: 8.0,
            client_factory: Some(factory),
        },
        None,
        &mut |_| {},
        &Interrupt::default(),
    )?;
    let rows: std::collections::BTreeSet<(String, bool)> = outcome
        .rows?
        .iter()
        .map(|row| {
            (
                row["album_id"].py_str(),
                matches!(row["new"], Value::Bool(true)),
            )
        })
        .collect();
    Ok((outcome.summaries.remove(0), rows.into_iter().collect()))
}

fn notifying() -> Options {
    Options {
        run_rows: true,
        ..opts()
    }
}

#[test]
fn a_run_asked_for_its_rows_returns_the_albums_it_stored_or_changed() {
    let dir = common::tmp();
    assert_eq!(scrape_rows(dir.path(), T1, opts()).unwrap(), []);
    let dry = Options {
        dry_run: true,
        ..notifying()
    };
    assert_eq!(
        scrape_rows(common::tmp().path(), T1, dry).unwrap(),
        [],
        "a dry run stores nothing"
    );
    let fresh = common::tmp();
    assert_eq!(
        scrape_rows(fresh.path(), T1, notifying()).unwrap(),
        [("101".to_string(), true), ("102".to_string(), true)]
    );
    assert_eq!(
        scrape_rows(fresh.path(), T2, notifying()).unwrap(),
        [],
        "a run that changes nothing"
    );
}

/// A seller that fails after a periodic save has stored albums for the first
/// time: this run reports exactly those as new, and the next run reports
/// only the albums the failure kept from being saved.
#[test]
fn a_seller_that_fails_after_a_periodic_save_reports_the_albums_it_saved_as_new() {
    let dir = common::tmp();
    let ids: Vec<String> = (101..351).map(|a| a.to_string()).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let client = client_of(&seller_of(&refs));
    // The shard is saved after albums 200 and 300; album 301 is stored only
    // in memory.
    *client.0.panic_on.lock().unwrap() = Some("/albums/302?".into());
    let (summary, rows) = notify_run(client.factory(), dir.path(), T1, notifying()).unwrap();
    assert!(summary.error.contains("parser bug"), "{}", summary.error);
    let saved: Vec<(String, bool)> = (101..301).map(|a| (a.to_string(), true)).collect();
    assert_eq!(rows, saved);
    assert_eq!(
        summary.new_ids,
        ids[..200],
        "the unsaved album 301 is not new"
    );
    *client.0.panic_on.lock().unwrap() = None;
    let (summary, rows) = notify_run(client.factory(), dir.path(), T2, notifying()).unwrap();
    let rest: Vec<(String, bool)> = (301..351).map(|a| (a.to_string(), true)).collect();
    assert_eq!(rows, rest);
    assert_eq!(summary.new_ids, ids[200..]);
}

/// A client that panics when dropped, after its seller has finished.
struct PanicsOnDrop(FakeClient);

impl ScrapeClient for PanicsOnDrop {
    fn get(&self, url: &str, referer: Option<&str>) -> Result<String, FetchError> {
        self.0.get(url, referer)
    }

    fn download(&self, url: &str, dest: &Path, referer: Option<&str>) -> Result<bool, FetchError> {
        self.0.download(url, dest, referer)
    }
}

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        panic!("client drop");
    }
}

/// A seller that fails after its final save has stored every album: all of
/// them are new in this run.
#[test]
fn a_seller_that_fails_after_its_final_save_reports_every_album_it_saved_as_new() {
    let dir = common::tmp();
    let ids: Vec<String> = (101..251).map(|a| a.to_string()).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let client = client_of(&seller_of(&refs));
    let factory: ClientFactory =
        Arc::new(move || Box::new(PanicsOnDrop(client.clone())) as Box<dyn ScrapeClient>);
    let (summary, rows) = notify_run(factory, dir.path(), T1, notifying()).unwrap();
    assert!(summary.error.contains("client drop"), "{}", summary.error);
    let all: Vec<(String, bool)> = ids.iter().map(|a| (a.clone(), true)).collect();
    assert_eq!(rows, all);
    assert_eq!(summary.new_ids, ids);
}

/// A seller that fails part-way still records the album fetches that failed
/// before it stopped, beside the failures earlier runs recorded, so
/// `--retry-failed` targets both.
#[test]
fn a_seller_that_fails_part_way_records_its_failed_fetches() {
    let dir = common::tmp();
    let first = client_of(&seller_of(&["104"])).fetch_errors(&["/albums/104?"]);
    notify_run(first.factory(), dir.path(), T1, opts()).unwrap();
    let second =
        client_of(&seller_of(&["101", "102", "103", "104"])).fetch_errors(&["/albums/101?"]);
    *second.0.panic_on.lock().unwrap() = Some("/albums/103?".into());
    let (summary, _) = notify_run(second.factory(), dir.path(), T2, opts()).unwrap();
    assert!(summary.error.contains("parser bug"), "{}", summary.error);
    assert_eq!(
        (summary.failed, summary.failed_ids),
        (1, vec!["101".into()])
    );
    assert_eq!(
        read_run(dir.path(), "sellerx").unwrap()["failed_ids"].py_str(),
        r#"["101", "104"]"#
    );
}

/// An album stored before `first_seen` was recorded gets the timestamp of
/// the run that next stores it, but that run did not find it: not new.
#[test]
fn an_album_stored_without_first_seen_is_not_reported_new() {
    let dir = common::tmp();
    scrape_rows(dir.path(), T1, opts()).unwrap();
    let path = dir.path().join("catalog/sellerx.json");
    let mut stored = obj(&read_json(&path)).clone();
    if let Some(Value::Array(albums)) = stored.get_mut("albums") {
        for album in albums {
            if let Value::Object(album) = album {
                album.shift_remove("first_seen");
            }
        }
    }
    lamp::storage::atomic_write_json(&path, &Value::Object(stored)).unwrap();
    let full = Options {
        full: true,
        ..notifying()
    };
    assert_eq!(scrape_rows(dir.path(), T2, full).unwrap(), []);
    assert_eq!(get(&shard(dir.path()), "101", "first_seen").py_str(), T2);
}

/// History entries are matched by the run's timestamp, so a notifying run
/// that would share its second with the scrape before it is refused rather
/// than given that scrape's changes; without `--notify` it runs as before.
#[test]
fn a_notify_run_in_the_same_second_as_the_last_scrape_is_refused() {
    let dir = common::tmp();
    scrape_rows(dir.path(), T1, notifying()).unwrap();
    let error = scrape_rows(dir.path(), T1, notifying()).unwrap_err();
    assert!(
        matches!(&error, lamp::errors::Error::Busy(m) if m.contains("already ran at")),
        "{error}"
    );
    assert_eq!(scrape_rows(dir.path(), T1, opts()).unwrap(), []);
}

/// A scrape that saved shards but failed before writing the index leaves
/// records stamped with its second whilst the index names the run before:
/// a notifying run in that second is refused as well.
#[test]
fn a_notify_run_in_the_second_of_a_scrape_that_never_wrote_its_index_is_refused() {
    let dir = common::tmp();
    scrape_rows(dir.path(), T1, opts()).unwrap();
    let full = Options {
        full: true,
        ..opts()
    };
    scrape_rows(dir.path(), T2, full).unwrap();
    assert_eq!(get(&shard(dir.path()), "101", "updated_at").py_str(), T2);
    let index = dir.path().join("index.json");
    let mut stored = obj(&read_json(&index)).clone();
    stored.insert("generated_at".into(), T1.into());
    lamp::storage::atomic_write_json(&index, &Value::Object(stored)).unwrap();
    let error = scrape_rows(dir.path(), T2, notifying()).unwrap_err();
    assert!(
        matches!(&error, lamp::errors::Error::Busy(m) if m.contains("already ran at")),
        "{error}"
    );
}

/// A failed run that only marked albums gone or recounted leaves history
/// entries at its second without touching `updated_at`: refused as well.
#[test]
fn a_notify_run_in_the_second_of_history_a_failed_scrape_left_is_refused() {
    let dir = common::tmp();
    scrape_rows(dir.path(), T1, opts()).unwrap();
    let path = dir.path().join("catalog/sellerx.json");
    let mut stored = obj(&read_json(&path)).clone();
    if let Some(Value::Array(albums)) = stored.get_mut("albums")
        && let Some(Value::Object(album)) = albums.first_mut()
    {
        lamp::storage::record_change(album, "availability", "listed".into(), "gone".into(), T2);
    }
    lamp::storage::atomic_write_json(&path, &Value::Object(stored)).unwrap();
    assert_eq!(get(&shard(dir.path()), "102", "updated_at").py_str(), T1);
    let error = scrape_rows(dir.path(), T2, notifying()).unwrap_err();
    assert!(
        matches!(&error, lamp::errors::Error::Busy(m) if m.contains("already ran at")),
        "{error}"
    );
}

/// A run with `--notify` stopped by Ctrl+C as sellerx finishes: it gives no
/// rows, so it runs no command.
fn interrupted_notify_run(client: &FakeClient, dir: &Path, run_ts: &str) {
    let interrupt = Interrupt::default();
    let outcome = scrape_all(
        &sources(&[seller()]),
        dir,
        run_ts,
        &notifying(),
        Pool {
            workers: 1,
            rps: 8.0,
            client_factory: Some(client.factory()),
        },
        None,
        &mut |_| interrupt.press(),
        &interrupt,
    )
    .unwrap();
    assert!(outcome.interrupted);
    assert!(outcome.rows.unwrap().is_empty());
}

/// What a notifying run stopped by Ctrl+C stored and changed is reported by
/// the next notifying run, even after a run without `--notify`, and only
/// once.
#[test]
fn the_next_notify_run_reports_what_an_interrupted_one_stored_and_changed() {
    let dir = common::tmp();
    scrape_rows(dir.path(), T1, opts()).unwrap();
    let mut pages = seller_of(&["101", "102", "103"]);
    pages[0].1 = pages[0].1.replace("count\">3<", "count\">5<");
    let client = client_of(&pages);
    interrupted_notify_run(&client, dir.path(), T2);
    assert_eq!(get(&shard(dir.path()), "101", "photo_count").py_str(), "5");
    notify_run(client.factory(), dir.path(), T3, opts()).unwrap();
    let (_, rows) = notify_run(client.factory(), dir.path(), T4, notifying()).unwrap();
    assert_eq!(
        rows,
        [
            ("101".to_string(), false),
            ("102".to_string(), false),
            ("103".to_string(), true)
        ]
    );
    let (_, rows) = notify_run(client.factory(), dir.path(), T5, notifying()).unwrap();
    assert_eq!(rows, [], "reported once");
}

/// `scrape_rows` with `--notify`, once the failed run before it has let go
/// of the catalogue lock: its workers release it on their own thread, as a
/// process that exits would.
fn rows_after_a_failed_run(dir: &Path, run_ts: &str) -> Vec<(String, bool)> {
    for _ in 0..100 {
        match scrape_rows(dir, run_ts, notifying()) {
            Err(lamp::errors::Error::Busy(m)) if m.contains("already in use") => {
                std::thread::sleep(std::time::Duration::from_millis(50))
            }
            rows => return rows.unwrap(),
        }
    }
    panic!("the catalogue lock was never released");
}

/// A notifying run that stores albums and then fails before writing the
/// index leaves them for the next notifying run to report as new.
#[test]
fn the_next_notify_run_reports_what_a_failed_one_stored() {
    let dir = common::tmp();
    write(&dir.path().join("runs/sellerz.json"), b"{");
    let error = scrape_all(
        &sources(&[seller(), source("sellerz", false)]),
        dir.path(),
        T1,
        &notifying(),
        Pool {
            workers: 1,
            rps: 8.0,
            client_factory: Some(make_client().factory()),
        },
        None,
        &mut |_| {},
        &Interrupt::default(),
    )
    .err()
    .expect("the unreadable run summary stops the run");
    assert!(
        error.to_string().contains("unreadable run summary"),
        "{error}"
    );
    assert!(!dir.path().join("index.json").exists());
    assert_eq!(
        rows_after_a_failed_run(dir.path(), T2),
        [("101".to_string(), true), ("102".to_string(), true)]
    );
}

/// A seller whose run summary cannot be written after it saved its albums
/// still leaves them for the next notifying run to report as new.
#[test]
fn the_next_notify_run_reports_what_a_seller_saved_before_its_summary_failed() {
    let dir = common::tmp();
    let client = make_client();
    let runs = dir.path().join("runs/sellerx.json");
    // The summary becomes unreadable once the listing is read, so the run
    // stores both albums and then fails to write its summary.
    let damaged = runs.clone();
    *client.0.hook.lock().unwrap() = Some(Arc::new(move |url: &str| {
        if url.contains("/albums/101") {
            write(&damaged, b"{");
        }
    }));
    let error = notify_run(client.factory(), dir.path(), T1, notifying())
        .expect_err("the unreadable run summary stops the run");
    assert!(
        error.to_string().contains("unreadable run summary"),
        "{error}"
    );
    assert_eq!(shard(dir.path()).len(), 2);
    *client.0.hook.lock().unwrap() = None;
    std::fs::remove_file(&runs).unwrap();
    assert_eq!(
        rows_after_a_failed_run(dir.path(), T2),
        [("101".to_string(), true), ("102".to_string(), true)]
    );
}

/// The record of runs still to report is checked before anything is
/// fetched: a damaged one stops the run rather than losing what it holds.
#[test]
fn a_notify_run_with_an_unreadable_record_of_unreported_runs_fetches_nothing() {
    let dir = common::tmp();
    write(&dir.path().join("notify-pending.json"), b"[]");
    let client = make_client();
    let error = notify_run(client.factory(), dir.path(), T1, notifying()).unwrap_err();
    assert!(error.to_string().contains("notify-pending.json"), "{error}");
    assert!(client.calls().is_empty());
}

#[test]
fn each_seller_is_reported_as_it_finishes() {
    let dir = common::tmp();
    let seen = Mutex::new(Vec::new());
    let interrupt = Interrupt::default();
    let outcome = scrape_all(
        &sources(&[seller(), source("sellery", false)]),
        dir.path(),
        T1,
        &opts(),
        Pool {
            workers: 2,
            rps: 8.0,
            client_factory: Some(make_client().factory()),
        },
        None,
        &mut |s| seen.lock().unwrap().push(s.seller.clone()),
        &interrupt,
    )
    .unwrap();
    let mut seen = seen.into_inner().unwrap();
    seen.sort();
    assert_eq!(seen, ["sellerx", "sellery"]);
    assert_eq!(
        outcome
            .summaries
            .iter()
            .map(|s| s.seller.as_str())
            .collect::<Vec<_>>(),
        ["sellerx", "sellery"]
    );
}

#[test]
fn ctrl_c_writes_the_index_then_reports_the_interrupt() {
    let dir = common::tmp();
    let interrupt = Interrupt::default();
    let pressed = Mutex::new(false);
    let outcome = scrape_all(
        &sources(&[seller(), source("sellery", false)]),
        dir.path(),
        T1,
        &opts(),
        Pool {
            workers: 1,
            rps: 8.0,
            client_factory: Some(make_client().factory()),
        },
        None,
        &mut |_| {
            let mut pressed = pressed.lock().unwrap();
            if !*pressed {
                *pressed = true;
                interrupt.press();
            }
        },
        &interrupt,
    )
    .unwrap();
    assert!(outcome.interrupted);
    assert!(index_sellers(dir.path()).iter().any(|s| s.0 == "sellerx"));
}

#[test]
fn an_unexpected_error_fails_its_seller_and_the_run_carries_on() {
    let dir = common::tmp();
    let client = make_client();
    *client.0.panic_on.lock().unwrap() = Some("sellery".into());
    let summaries = all(
        &[seller(), source("sellery", false)],
        dir.path(),
        T1,
        &client,
        opts(),
        2,
        None,
    );
    assert_eq!(summaries[0].scraped, 2);
    assert!(
        summaries[1].error.contains("unexpected error")
            && summaries[1].error.contains("parser bug")
    );
    assert!(dir.path().join("index.json").exists());
}

#[test]
fn a_second_ctrl_c_abandons_running_sellers_but_still_writes_the_index() {
    let dir = common::tmp();
    let client = make_client();
    let release = Arc::new(AtomicBool::new(false));
    *client.0.hang_on.lock().unwrap() = Some(("sellery".into(), release.clone()));
    let interrupt = Arc::new(Interrupt::default());
    let presses = Mutex::new(0);
    let started = std::time::Instant::now();
    let second = interrupt.clone();
    let outcome = scrape_all(
        &sources(&[seller(), source("sellery", false)]),
        dir.path(),
        T1,
        &opts(),
        Pool {
            workers: 2,
            rps: 8.0,
            client_factory: Some(client.factory()),
        },
        None,
        &mut |_| {
            let mut presses = presses.lock().unwrap();
            if *presses == 0 {
                *presses = 1;
                interrupt.press();
                let second = second.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    second.press();
                });
            }
        },
        &interrupt,
    )
    .unwrap();
    assert!(outcome.interrupted);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert!(dir.path().join("index.json").exists());
    release.store(true, std::sync::atomic::Ordering::SeqCst);
}

#[test]
fn descriptions_are_stored_bounded_after_the_full_text_is_used() {
    let dir = common::tmp();
    let long = format!(
        "{} tail https://weidian.com/item.html?itemID=9090",
        "x".repeat(500)
    );
    let client = FakeClient::new(&[
        ("albums?page=1", list_item("301", "Item C")),
        ("albums?page=2", EMPTY_PAGE.into()),
        ("/albums/301", album_page("Item C", &long)),
    ]);
    run(&client, dir.path(), T1, opts());
    let s = shard(dir.path());
    assert_eq!(get(&s, "301", "description").py_str(), "x".repeat(500));
    assert!(matches!(
        get(&s, "301", "description_truncated"),
        Value::Bool(true)
    ));
    assert_eq!(
        get(&s, "301", "links").py_str(),
        r#"[{"platform": "weidian", "url": "https://weidian.com/item.html?itemID=9090"}]"#
    );
    let plain = dir.path().join("plain");
    run(&make_client(), &plain, T1, opts());
    let p = load_shard(&plain, "sellerx").unwrap();
    assert_eq!(
        get(&p, "101", "description").py_str(),
        "weidian.com/item.html?itemID=5"
    );
    assert!(!p["101"].contains_key("description_truncated"));
}

#[test]
fn an_album_whose_link_scan_stopped_early_is_reported() {
    let dir = common::tmp();
    let text = format!(
        "https://weidian.com/item.html?itemID=1 {} https://item.taobao.com/item.htm?id=2",
        "a.".repeat(400)
    );
    let client = FakeClient::new(&[
        (
            "albums?page=1",
            list_item("301", "Item C") + &list_item("302", "Item D"),
        ),
        ("albums?page=2", EMPTY_PAGE.into()),
        ("/albums/301", album_page("Item C", &text)),
        ("/albums/302", album_page("Item D", "plain")),
    ]);
    let summary = run(&client, dir.path(), T1, opts());
    assert_eq!(summary.partly_scanned_ids, ["301"]);
    assert_eq!(
        summary.as_map()["partly_scanned_ids"].py_str(),
        r#"["301"]"#
    );
    assert_eq!(
        get(&shard(dir.path()), "301", "links").py_str(),
        r#"[{"platform": "weidian", "url": "https://weidian.com/item.html?itemID=1"}, {"platform": "taobao", "url": "https://item.taobao.com/item.htm?id=2"}]"#
    );
    let marked = |id: &str| {
        matches!(
            shard(dir.path())[id].get("links_truncated"),
            Some(Value::Bool(true))
        )
    };
    assert!(marked("301"));
    assert!(!shard(dir.path())["302"].contains_key("links_truncated"));
    // The next run skips the unchanged album, so only its record still says so.
    let again = run(&client, dir.path(), T2, opts());
    assert_eq!((again.skipped, again.partly_scanned_ids.len()), (2, 0));
    assert!(marked("301"));
    // A fetch that scans every word clears the mark.
    client.set("/albums/301", album_page("Item C", "plain"));
    let full = Options {
        full: true,
        ..opts()
    };
    run(&client, dir.path(), T2, full);
    assert!(!shard(dir.path())["301"].contains_key("links_truncated"));
}

#[test]
fn scrape_lock_precedes_any_fetch_and_dry_runs_create_nothing() {
    let dir = common::tmp();
    let _lock = lamp::locking::CatalogueLock::acquire(dir.path()).unwrap();
    let interrupt = Interrupt::default();
    let result = scrape_all(
        &Sources::new(),
        dir.path(),
        "2026-09-26T00:00:00+00:00",
        &opts(),
        Pool {
            workers: 4,
            rps: 8.0,
            client_factory: None,
        },
        None,
        &mut |_| {},
        &interrupt,
    );
    assert!(matches!(result, Err(lamp::errors::Error::Busy(_))));
    let target = dir.path().join("absent");
    let outcome = scrape_all(
        &Sources::new(),
        &target,
        "2026-09-26T00:00:00+00:00",
        &Options {
            dry_run: true,
            ..opts()
        },
        Pool {
            workers: 4,
            rps: 8.0,
            client_factory: None,
        },
        None,
        &mut |_| {},
        &interrupt,
    )
    .unwrap();
    assert!(outcome.summaries.is_empty());
    assert!(!target.exists());
}

#[test]
fn a_detail_without_a_readable_date_is_due() {
    let due = |album: &str, run_ts: &str| lamp::scrape::detail_due(obj(&json(album)), run_ts, 7);
    assert!(due("{}", T2));
    assert!(due(r#"{"updated_at": 5}"#, T2));
    assert!(due(r#"{"updated_at": "not a date"}"#, T2));
    assert!(due(
        r#"{"updated_at": "2026-08-17T12:00:00+10:00"}"#,
        "not a date"
    ));
    assert!(!due(r#"{"updated_at": "2026-08-17T12:00:00+10:00"}"#, T2));
    assert!(due(
        r#"{"updated_at": "2026-08-17T12:00:00+10:00"}"#,
        "2026-08-24T12:00:00+10:00"
    ));
}

#[test]
fn a_run_time_that_is_not_a_date_is_refused_before_fetching() {
    let dir = common::tmp();
    let client = make_client();
    let error = scrape_seller(
        &client,
        &seller(),
        dir.path(),
        "garbage-time",
        &opts(),
        &AtomicBool::new(false),
        &RefreshBudget::new(100),
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "Invalid isoformat string: 'garbage-ti'");
    assert!(client.calls().is_empty());
    assert!(!dir.path().join("catalog/sellerx.json").exists());
}

#[test]
fn a_stop_between_albums_keeps_the_albums_already_scraped() {
    let dir = common::tmp();
    let client = make_client();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    *client.0.hook.lock().unwrap() = Some(Arc::new(move |url: &str| {
        if url.contains("/albums/101?") {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }));
    let summary = scrape_seller(
        &client,
        &seller(),
        dir.path(),
        T2,
        &opts(),
        &stop,
        &RefreshBudget::new(100),
    )
    .unwrap();
    assert_eq!(summary.error, "interrupted; progress so far is saved");
    assert!(!client.called("/albums/102?"));
    assert_eq!(shard(dir.path()).keys().collect::<Vec<_>>(), ["101"]);
}

#[test]
fn an_album_page_without_a_title_keeps_the_listing_title() {
    let dir = common::tmp();
    let client = make_client();
    client.set("/albums/101", album_page("", "plain text"));
    run(&client, dir.path(), T2, opts());
    assert_eq!(shard(dir.path())["101"]["title"].py_str(), "Item A");
}

#[test]
fn album_links_without_an_id_are_not_a_layout_change() {
    let dir = common::tmp();
    let client = make_client();
    let page = list_item("101", "Item A")
        + &list_item("102", "Item B")
        + &["new", "hot", "old", "all"]
            .map(|tab| format!("<a href=\"/albums/?tab={tab}\">{tab}</a>"))
            .concat();
    client.set("albums?page=1", page);
    let summary = run(&client, dir.path(), T2, opts());
    assert_eq!(summary.error, "");
    assert_eq!(shard(dir.path()).len(), 2);
}

// One listing link the catalogue cannot hold once made the seller's next
// shard read fail, and with it every later run.
#[test]
fn a_malformed_album_id_does_not_corrupt_the_shard() {
    let dir = common::tmp();
    let client = make_client();
    client.set(
        "albums?page=1",
        list_item(&"9".repeat(25), "Bad") + &list_item("101", "Item A"),
    );
    client.set("/albums/999", album_page("Bad", ""));
    for ts in [T1, T2] {
        assert_eq!(run(&client, dir.path(), ts, opts()).error, "");
    }
    assert!(!client.called("/albums/999"));
    assert_eq!(shard(dir.path()).keys().collect::<Vec<_>>(), ["101"]);
}

// Albums that failed last time are fetched last, so a run of them at the
// head of a listing cannot abort every scrape before the rest is reached.
#[test]
fn known_failures_do_not_keep_later_albums_from_being_scraped() {
    for refresh_days in [0, 14] {
        let dir = common::tmp();
        let client = paged(&[(101, 112)]).fetch_errors(&["/albums/10", "/albums/110"]);
        let first = run_once(&client, dir.path(), T1, opts());
        assert_eq!((first.scraped, first.failed), (0, 10));
        let second = run_once(
            &client,
            dir.path(),
            T2,
            Options {
                refresh_days,
                ..opts()
            },
        );
        assert_eq!((second.scraped, second.failed), (2, 10));
        assert_eq!(shard(dir.path()).keys().collect::<Vec<_>>(), ["112", "111"]);
    }
}

#[test]
fn a_retry_abort_keeps_unreached_failures_for_the_next_run() {
    let dir = common::tmp();
    let broken = paged(&[(101, 112)]).fetch_errors(&["/albums/1"]);
    // The second attempt reaches 111 and 112 before the first 10 failures.
    for ts in [T1, T2] {
        run_once(&broken, dir.path(), ts, opts());
    }
    let retry = || Options {
        retry_failed: true,
        ..opts()
    };
    let stopped = run_once(&broken, dir.path(), T3, retry());
    assert_eq!(stopped.failed, 10);
    assert!(stopped.error.starts_with("aborted after 10 consecutive"));
    let recovered = run_once(&paged(&[(101, 113)]), dir.path(), T4, retry());
    assert_eq!(recovered.resolved_ids, ids(101, 112));
    assert_eq!(recovered.skipped, 1);
    assert_eq!(
        read_run(dir.path(), "sellerx").unwrap()["failed_ids"].py_str(),
        "[]"
    );
}

// The error names a debug copy only when one was written.
#[test]
fn a_debug_page_that_cannot_be_written_is_not_reported_as_saved() {
    let dir = common::tmp();
    common::write(&dir.path().join("debug"), "not a folder");
    let client = FakeClient::new(&[("albums?page=1", EMPTY_PAGE.into())]);
    assert_eq!(
        run(&client, dir.path(), T1, opts()).error,
        "page 1 of sellerx contains no albums - empty or closed seller?"
    );
}

#[test]
fn a_failed_cover_download_is_not_a_block() {
    let dir = common::tmp();
    let client = make_client();
    *client.0.download_errors.lock().unwrap() = vec!["/s/101/".into()];
    let result = run(&client, dir.path(), T1, opts());
    assert_eq!(result.scraped, 2);
    assert!(!result.thumbs_blocked);
    let thumbs = dir.path().join("thumbs").join("sellerx");
    assert!(!thumbs.join("101.jpg").exists());
    assert!(thumbs.join("102.jpg").exists());
}

// Python sorted by `album.get("updated_at", "")`: an album without one is
// the most overdue.
#[test]
fn an_album_without_updated_at_is_refreshed_first() {
    let dir = common::tmp();
    run(
        &make_client(),
        dir.path(),
        "2026-08-01T00:00:00+00:00",
        opts(),
    );
    let mut saved = shard(dir.path());
    for album in saved.values_mut() {
        album.insert("price".into(), Value::Int(180));
    }
    saved.get_mut("102").unwrap().shift_remove("updated_at");
    write_shard(dir.path(), "sellerx", &saved).unwrap();
    let result = run(
        &make_client(),
        dir.path(),
        "2026-09-26T00:00:00+00:00",
        Options {
            refresh_days: 14,
            refresh_limit: 1,
            ..opts()
        },
    );
    assert_eq!((result.refreshed, result.deferred), (1, 1));
    let saved = shard(dir.path());
    assert_eq!(
        get(&saved, "102", "updated_at").py_str(),
        "2026-09-26T00:00:00+00:00"
    );
    assert_eq!(
        get(&saved, "101", "updated_at").py_str(),
        "2026-08-01T00:00:00+00:00"
    );
}

// A seller whose shard cannot be saved fails with the OS error; the run
// still writes the index.
#[test]
fn a_shard_that_cannot_be_saved_fails_its_seller() {
    let dir = common::tmp();
    let client = make_client();
    let blocker = dir.path().join("catalog").join("sellerx.json");
    *client.0.hook.lock().unwrap() = Some(Arc::new(move |url: &str| {
        if url.contains("/albums/101") {
            std::fs::create_dir_all(&blocker).unwrap();
        }
    }));
    let summaries = all(&[seller()], dir.path(), T1, &client, opts(), 1, None);
    assert!(
        summaries[0].error.starts_with("unexpected error: "),
        "{}",
        summaries[0].error
    );
    assert!(dir.path().join("index.json").exists());
}
