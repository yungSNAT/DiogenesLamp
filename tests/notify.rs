// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! `lamp scrape --notify`: the run's new and changed albums, as JSON on the
//! stdin of the user's command.
mod common;

use std::collections::HashSet;
use std::io::Read;
use std::path::Path;

use common::{json, obj};
use lamp::cli::notify;
use lamp::maintenance::{EXPORT_COLUMNS, run_rows};
use lamp::pyjson::{self, Map, Style, Value};
use lamp::storage::atomic_write_json;

const RUN: &str = "2026-11-17T03:47:00+11:00";
const EARLIER: &str = "2026-11-16T03:47:00+11:00";

/// Not a test of lamp. The notify tests run this test binary as their
/// command, with `NOTIFY_COPY_TO` set, and it copies its stdin to that file.
#[test]
fn copy_stdin_helper() {
    if let Some(path) = std::env::var_os("NOTIFY_COPY_TO") {
        let mut input = Vec::new();
        std::io::stdin().read_to_end(&mut input).unwrap();
        std::fs::write(path, input).unwrap();
    }
}

/// Not a test of lamp. Writes stdin to `NOTIFY_HOLD_STARTED` and waits until
/// `NOTIFY_HOLD_RELEASE` exists, so a test can hold `--notify` open.
#[test]
fn hold_notify_helper() {
    if let (Some(started), Some(release)) = (
        std::env::var_os("NOTIFY_HOLD_STARTED"),
        std::env::var_os("NOTIFY_HOLD_RELEASE"),
    ) {
        let mut input = Vec::new();
        std::io::stdin().read_to_end(&mut input).unwrap();
        std::fs::write(started, input).unwrap();
        while !Path::new(&release).exists() {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

/// A shell command that runs `hold_notify_helper`, holding open until `release` exists.
fn hold_until(started: &Path, release: &Path) -> String {
    let exe = std::env::current_exe().unwrap();
    let (exe, started, release) = (exe.display(), started.display(), release.display());
    if cfg!(windows) {
        format!(
            r#"set "NOTIFY_HOLD_STARTED={started}" && set "NOTIFY_HOLD_RELEASE={release}" && "{exe}" hold_notify_helper --exact --quiet > NUL"#
        )
    } else {
        format!(
            "NOTIFY_HOLD_STARTED='{started}' NOTIFY_HOLD_RELEASE='{release}' '{exe}' hold_notify_helper --exact --quiet > /dev/null"
        )
    }
}

/// A shell command that runs `copy_stdin_helper`, copying its stdin to `to`.
fn copy_to(to: &Path) -> String {
    let exe = std::env::current_exe().unwrap();
    let (exe, to) = (exe.display(), to.display());
    if cfg!(windows) {
        format!(r#"set "NOTIFY_COPY_TO={to}" && "{exe}" copy_stdin_helper --exact --quiet > NUL"#)
    } else {
        format!("NOTIFY_COPY_TO='{to}' '{exe}' copy_stdin_helper --exact --quiet > /dev/null")
    }
}

fn album(id: &str, title: &str, extra: &str) -> String {
    format!(
        r#"{{"id": "{id}", "seller": "one", "title": {}, "album_url": "https://one.x.yupoo.com/albums/{id}", "thumb": "", "links": []{extra}}}"#,
        pyjson::dumps(&Value::from(title), Style::Default)
    )
}

/// Seller `one` indexes albums 2 to 5; album 1 is a duplicate the index
/// leaves out. Seller `two` has no `album_ids` and no shard: the index could
/// not read it.
fn catalogue(root: &Path, title: &str) {
    let albums = [
        album(
            "1",
            title,
            &format!(r#", "price": 99, "first_seen": "{RUN}""#),
        ),
        album(
            "2",
            "Price rise",
            &format!(
                r#", "price": 120, "first_seen": "{EARLIER}", "history": [
                {{"at": "{EARLIER}", "field": "purchase links", "before": [], "after": []}},
                {{"at": "{RUN}", "field": "price", "before": 100, "after": 120}}]"#
            ),
        ),
        album(
            "3",
            "Unchanged",
            &format!(
                r#", "first_seen": "{EARLIER}", "history": [
                {{"at": "{EARLIER}", "field": "price", "before": 1, "after": 2}}]"#
            ),
        ),
        // Stored before first_seen was recorded: this run filled it in, but
        // the album is not new and did not change.
        album("5", "Backfilled", &format!(r#", "first_seen": "{RUN}""#)),
        album(
            "4",
            "Gone",
            &format!(
                r#", "first_seen": "{EARLIER}", "gone_since": "{RUN}", "history": [
                {{"at": "{RUN}", "field": "availability", "before": "listed", "after": "gone"}}]"#
            ),
        ),
    ];
    atomic_write_json(
        &root.join("index.json"),
        &json(
            r#"{"schema_version": 1, "sellers": [
            {"id": "one", "shard": "catalog/one.json", "album_ids": ["2", "3", "4", "5"]},
            {"id": "two", "shard": "catalog/two.json"}]}"#,
        ),
    )
    .unwrap();
    atomic_write_json(
        &root.join("catalog/one.json"),
        &json(&format!(
            r#"{{"seller": "one", "albums": [{}]}}"#,
            albums.join(",")
        )),
    )
    .unwrap();
}

/// The albums the run reported as new: album 1 only.
fn new_ids() -> HashSet<(String, String)> {
    HashSet::from([("one".to_string(), "1".to_string())])
}

fn ids(rows: &[Map]) -> Vec<String> {
    rows.iter().map(|r| r["album_id"].py_str()).collect()
}

fn runs(timestamps: &[&str]) -> HashSet<String> {
    timestamps.iter().map(|t| t.to_string()).collect()
}

#[test]
fn rows_are_the_albums_the_run_stored_or_changed_with_its_changes() {
    let dir = common::tmp();
    catalogue(dir.path(), "New hoodie");
    let rows = run_rows(dir.path(), &runs(&[RUN]), &new_ids()).unwrap();
    assert_eq!(ids(&rows), ["1", "2", "4"]);
    let keys: Vec<&str> = rows[0].keys().map(String::as_str).collect();
    let mut want = EXPORT_COLUMNS.to_vec();
    want.extend(["new", "changes"]);
    assert_eq!(keys, want);
    let shown = |row: &Map, key: &str| pyjson::dumps(&row[key], Style::Default);
    assert_eq!(shown(&rows[0], "new"), "true");
    assert_eq!(shown(&rows[0], "changes"), "[]");
    assert_eq!(shown(&rows[0], "price"), "99");
    assert_eq!(shown(&rows[1], "new"), "false");
    assert_eq!(
        shown(&rows[1], "changes"),
        r#"[{"field": "price", "before": 100, "after": 120}]"#
    );
    assert_eq!(
        shown(&rows[2], "changes"),
        r#"[{"field": "availability", "before": "listed", "after": "gone"}]"#
    );
    assert_eq!(rows[2]["gone_since"].as_str(), Some(RUN));
    // Another run's timestamp matches nothing.
    assert!(
        run_rows(
            dir.path(),
            &runs(&["2026-11-18T03:47:00+11:00"]),
            &HashSet::new()
        )
        .unwrap()
        .is_empty()
    );
}

/// Rows for several runs, as when a notifying run also reports an earlier
/// one that never gave its rows to a command: each album once, with the
/// changes of every one of those runs.
#[test]
fn rows_for_several_runs_carry_each_runs_changes() {
    let dir = common::tmp();
    catalogue(dir.path(), "New hoodie");
    let rows = run_rows(dir.path(), &runs(&[EARLIER, RUN]), &new_ids()).unwrap();
    assert_eq!(ids(&rows), ["1", "2", "3", "4"]);
    let shown = |row: &Map| pyjson::dumps(&row["changes"], Style::Default);
    assert_eq!(
        shown(&rows[1]),
        r#"[{"field": "purchase links", "before": [], "after": []}, {"field": "price", "before": 100, "after": 120}]"#
    );
    assert_eq!(
        shown(&rows[2]),
        r#"[{"field": "price", "before": 1, "after": 2}]"#
    );
}

#[test]
fn the_command_gets_the_rows_on_stdin_and_never_in_its_command_line() {
    let dir = common::tmp();
    let marker = dir.path().join("pwned");
    let m = marker.display();
    let title =
        format!(r#"x"; touch '{m}'; $(touch '{m}') `touch '{m}'` & echo>"{m}" | %PATH% ^& "#);
    catalogue(dir.path(), &title);
    let rows = run_rows(dir.path(), &runs(&[RUN]), &new_ids()).unwrap();
    let want = pyjson::dumps(
        &Value::Array(rows.iter().cloned().map(Value::Object).collect()),
        Style::Indent(2),
    ) + "\n";
    let copy = dir.path().join("stdin.json");
    notify(&copy_to(&copy), rows).unwrap();
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), want);
    assert_eq!(
        obj(&json(&want).as_array().unwrap()[0])["title"].as_str(),
        Some(title.as_str())
    );
    assert!(!marker.exists(), "scraped text ran as a command");
}

#[test]
fn no_rows_run_no_command() {
    let dir = common::tmp();
    let copy = dir.path().join("stdin.json");
    notify(&copy_to(&copy), Vec::new()).unwrap();
    assert!(!copy.exists());
}

#[test]
fn a_failing_command_is_an_error_with_its_status() {
    let dir = common::tmp();
    catalogue(dir.path(), "x");
    let rows = run_rows(dir.path(), &runs(&[RUN]), &new_ids()).unwrap();
    let error = notify("exit 3", rows).unwrap_err();
    assert!(
        error.starts_with("the command failed (") && error.contains('3'),
        "{error}"
    );
}

/// A command may ignore its input; more than a pipe buffer of rows must not
/// turn that into an error.
#[test]
fn a_command_that_reads_nothing_succeeds() {
    let dir = common::tmp();
    catalogue(dir.path(), &"long title ".repeat(100));
    let rows = run_rows(dir.path(), &runs(&[RUN]), &new_ids()).unwrap();
    let many: Vec<Map> = (0..300).flat_map(|_| rows.clone()).collect();
    notify("exit 0", many).unwrap();
}

/// End to end without fetching: the only seller is skipped, so the run
/// stores nothing and the command does not run.
#[test]
fn scrape_runs_no_command_when_nothing_changed() {
    let dir = common::tmp();
    let sources = dir.path().join("sources.toml");
    common::write(
        &sources,
        "[yupoo.one]\nurl = \"https://one.x.yupoo.com\"\nname = \"one\"\nskip = true\n",
    );
    let data = dir.path().join("data");
    catalogue(&data, "x");
    let copy = dir.path().join("stdin.json");
    let command = copy_to(&copy);
    let (code, out, err) = common::lamp(
        &[
            "--sources",
            sources.to_str().unwrap(),
            "--data",
            data.to_str().unwrap(),
            "scrape",
            "--notify",
            &command,
        ],
        None,
    );
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    assert!(!copy.exists());
}

#[test]
fn concurrent_scrape_is_refused_while_notify_holds_the_lock() {
    let dir = common::tmp();
    let sources = dir.path().join("sources.toml");
    common::write(
        &sources,
        "[yupoo.one]\nurl = \"https://one.x.yupoo.com\"\nname = \"one\"\nskip = true\n",
    );
    let data = dir.path().join("data");
    catalogue(&data, "x");
    let pending = lamp::obj! {
        RUN => Value::Object(lamp::obj! {
            "one" => Value::Array(vec![Value::from("2")])
        })
    };
    lamp::storage::write_pending(&data, &pending).unwrap();

    let started = dir.path().join("started.json");
    let release = dir.path().join("release");
    let command = hold_until(&started, &release);
    let first = std::process::Command::new(env!("CARGO_BIN_EXE_lamp"))
        .args([
            "--sources",
            sources.to_str().unwrap(),
            "--data",
            data.to_str().unwrap(),
            "scrape",
            "--notify",
            &command,
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();

    let ready = (0..250).any(|_| {
        if started.exists() && std::fs::metadata(&started).is_ok_and(|m| m.len() > 0) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        false
    });
    assert!(ready, "first --notify command did not start");
    assert!(!lamp::storage::read_pending(&data).unwrap().is_empty());

    let (code, _out, err) = common::lamp(
        &[
            "--sources",
            sources.to_str().unwrap(),
            "--data",
            data.to_str().unwrap(),
            "scrape",
            "--notify",
            "exit 0",
        ],
        None,
    );
    assert_eq!(code, 1);
    assert!(err.contains("already in use"), "{err}");
    assert!(!lamp::storage::read_pending(&data).unwrap().is_empty());

    std::fs::write(&release, b"go").unwrap();
    let output = first.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(lamp::storage::read_pending(&data).unwrap().is_empty());
    std::thread::sleep(std::time::Duration::from_millis(1100));

    let (code, out, err) = common::lamp(
        &[
            "--sources",
            sources.to_str().unwrap(),
            "--data",
            data.to_str().unwrap(),
            "scrape",
            "--notify",
            "exit 0",
        ],
        None,
    );
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
}
