// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Serve the viewer and the data directory on localhost, as Python's
//! `ThreadingHTTPServer` with `SimpleHTTPRequestHandler` (HTTP/1.0, one
//! request per connection) and DiogenesLamp's handler overrides.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::pyerr;
use crate::pystr;
use crate::pyurl;
use crate::viewer;

mod handler;
mod paths;
mod request;
mod socket;
use handler::Handler;
#[cfg(test)]
use handler::hash_shard;
pub(crate) use paths::data_target;
pub use paths::http_date;
#[cfg(test)]
use paths::posix_normpath;
use paths::{Resolved, guess_type, kept_words, parse_http_date, unquote_path};
use request::{handle, latin1};
use socket::{
    Deadline, SOCKET_READ_TIMEOUT, configure_stream, status_text, stream_by_deadline,
    valid_host_header, write_by_deadline,
};
#[cfg(test)]
use socket::{MIN_WRITE_RATE, SOCKET_WRITE_TIMEOUT, write_allowance};

/// A name the scraper never writes, under the data directory: refused
/// requests are pointed at it so they 404 by not existing.
pub const REFUSED: &str = ".refused-traversal";
const SERVER_VERSION: &str = "SimpleHTTP/0.6 DiogenesLamp/0.1";
pub const CSP: &str = "default-src 'none'; img-src 'self' data:; script-src 'self'; style-src 'self'; connect-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'none'";

const ERROR_TEMPLATE: &str = "<!DOCTYPE HTML>
<html lang=\"en\">
    <head>
        <meta charset=\"utf-8\">
        <style type=\"text/css\">
            :root {
                color-scheme: light dark;
            }
        </style>
        <title>Error response</title>
    </head>
    <body>
        <h1>Error response</h1>
        <p>Error code: %(code)d</p>
        <p>Message: %(message)s.</p>
        <p>Error code explanation: %(code)s - %(explain)s.</p>
    </body>
</html>
";

/// `http.server`'s phrases for the codes this server sends.
const STATUS_TEXT: [(u16, &str, &str); 12] = [
    (200, "OK", "Request fulfilled, document follows"),
    (
        301,
        "Moved Permanently",
        "Object moved permanently -- see URI list",
    ),
    (
        304,
        "Not Modified",
        "Document has not changed since given time",
    ),
    (
        400,
        "Bad Request",
        "Bad request syntax or unsupported method",
    ),
    (
        403,
        "Forbidden",
        "Request forbidden -- authorization will not help",
    ),
    (404, "Not Found", "Nothing matches the given URI"),
    (411, "Length Required", "Client must specify Content-Length"),
    (413, "Content Too Large", "Content is too large"),
    (
        415,
        "Unsupported Media Type",
        "Server does not support this media type",
    ),
    (
        431,
        "Request Header Fields Too Large",
        "The server refused this request because the request header fields are too large",
    ),
    (500, "Internal Server Error", "Server got itself in trouble"),
    (
        501,
        "Not Implemented",
        "Server does not support this operation",
    ),
];

/// The viewer's photo search: `lamp find-photo` over an image it sends.
pub const FIND_PHOTO: &str = "/find-photo";
/// What `lamp find-photo` reads, and so all the photo search accepts.
const PHOTO_TYPES: [&str; 3] = ["image/jpeg", "image/png", "image/webp"];
/// `lamp find-photo --limit`'s ceiling.
const PHOTO_MATCHES: usize = 20;

/// Where viewer files come from: a directory, or the copies in the binary.
#[derive(Clone, Debug)]
pub enum Viewer {
    Dir(PathBuf),
    Embedded,
}

struct ShardTag {
    len: u64,
    modified: SystemTime,
    etag: String,
}

type ShardCache = Arc<Mutex<HashMap<PathBuf, ShardTag>>>;

pub struct Server {
    listener: TcpListener,
    viewer: Viewer,
    data_dir: PathBuf,
    shutdown: Arc<AtomicBool>,
    shard_cache: ShardCache,
    shard_hashes: Arc<AtomicUsize>,
}

/// Bind 127.0.0.1:port (0 picks a free port).
pub fn make_server(viewer: Viewer, data_dir: &Path, port: u16) -> std::io::Result<Server> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    listener.set_nonblocking(true)?;
    Ok(Server {
        listener,
        viewer,
        data_dir: data_dir.to_path_buf(),
        shutdown: Arc::new(AtomicBool::new(false)),
        shard_cache: Arc::new(Mutex::new(HashMap::new())),
        shard_hashes: Arc::new(AtomicUsize::new(0)),
    })
}

impl Server {
    pub fn port(&self) -> u16 {
        self.listener.local_addr().map_or(0, |a| a.port())
    }

    pub fn shutdown_handle(&self) -> Arc<AtomicBool> {
        self.shutdown.clone()
    }

    pub fn shard_hash_count(&self) -> usize {
        self.shard_hashes.load(Ordering::Relaxed)
    }

    /// Serve until the shutdown flag is set; each request on its own thread.
    pub fn serve_forever(&self) {
        while !self.shutdown.load(Ordering::SeqCst) {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    configure_stream(&stream);
                    let port = self.port();
                    let viewer = self.viewer.clone();
                    let data_dir = self.data_dir.clone();
                    let shard_cache = Arc::clone(&self.shard_cache);
                    let shard_hashes = Arc::clone(&self.shard_hashes);
                    std::thread::spawn(move || {
                        handle(
                            &stream,
                            &viewer,
                            &data_dir,
                            port,
                            &shard_cache,
                            &shard_hashes,
                        );
                        let _ = stream.shutdown(std::net::Shutdown::Both);
                    });
                }
                // Nothing waiting (WouldBlock), or a failed accept: try again.
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }
}

/// The program and leading arguments that open a URL in the default browser.
#[cfg(windows)]
const OPENER: (&str, &[&str]) = ("rundll32", &["url.dll,FileProtocolHandler"]);
#[cfg(target_os = "macos")]
const OPENER: (&str, &[&str]) = ("open", &[]);
#[cfg(all(unix, not(target_os = "macos")))]
const OPENER: (&str, &[&str]) = ("xdg-open", &[]);

/// Open the default browser at `url`, as `webbrowser.open` does.
fn open_browser(url: &str) {
    let _ = std::process::Command::new(OPENER.0)
        .args(OPENER.1)
        .arg(url)
        .spawn();
}

/// `lamp serve`: print the URL, optionally open a browser, serve until Ctrl+C.
pub fn serve(server: &Server, open: bool, stop: Arc<AtomicBool>) {
    let url = format!("http://127.0.0.1:{}/", server.port());
    crate::out::out_flush(&format!("serving on {url} (Ctrl+C to stop)"))
        .unwrap_or_else(|e| crate::out::uncaught(&e));
    if open {
        open_browser(&url);
    }
    let flag = server.shutdown_handle();
    std::thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(50));
        }
        flag.store(true, Ordering::SeqCst);
    });
    server.serve_forever();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_types() {
        assert_eq!(http_date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(
            parse_http_date("Fri, 01 Jan 2100 00:00:00 GMT"),
            Some(4_102_444_800)
        );
        assert_eq!(guess_type("x/app.js"), "text/javascript");
        assert_eq!(guess_type("x/a.json"), "application/json");
        assert_eq!(guess_type("x/1.jpg"), "image/jpeg");
        assert_eq!(guess_type("x/noext"), "application/octet-stream");
        assert_eq!(posix_normpath("/data/../x"), "/x");
        assert_eq!(posix_normpath("/../x"), "/x");
    }

    // Files lamp never writes are served as bytes, compressed ones included.
    #[test]
    fn other_names_are_octet_streams() {
        for path in [
            "x/a.tgz",
            "x/a.js.br",
            "x/a.tar.gz",
            "x/.json",
            "x/a.",
            "x.d/noext",
            "x/..json",
            "x/y\\.html",
        ] {
            assert_eq!(guess_type(path), "application/octet-stream", "{path}");
        }
        assert_eq!(guess_type("x/A.JPEG"), "image/jpeg");
    }

    // What CPython 3.15's posixpath.normpath returns.
    #[test]
    fn normpath_matches_posixpath() {
        for (path, expected) in [
            ("", "."),
            ("a/..", "."),
            ("//a//b", "//a/b"),
            ("///a", "/a"),
            ("/a/./b/", "/a/b"),
        ] {
            assert_eq!(posix_normpath(path), expected, "{path}");
        }
    }

    const NOV_6_1994: i64 = 784_111_777;

    // RFC 9110 section 5.6.7: a recipient must accept all 3 HTTP-date formats.
    #[test]
    fn rfc850_dates_are_read() {
        assert_eq!(
            parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT"),
            Some(NOV_6_1994)
        );
    }

    #[test]
    fn asctime_dates_are_read() {
        assert_eq!(
            parse_http_date("Sun Nov  6 08:49:37 1994"),
            Some(NOV_6_1994)
        );
    }

    // Section 13.1.3: a value that is not a valid HTTP-date is ignored.
    #[test]
    fn times_out_of_range_are_ignored() {
        for text in [
            "Sun, 06 Nov 1994 25:49:37 GMT",
            "Sun, 06 Nov 1994 24:00:00 GMT",
            "Sun, 06 Nov 1994 08:60:37 GMT",
            "Sun, 06 Nov 1994 08:49:60 GMT",
        ] {
            assert_eq!(parse_http_date(text), None, "{text}");
        }
    }

    // What CPython 3.15's http.server compares a file's mtime against.
    #[test]
    fn other_forms_match_http_server() {
        for (text, expected) in [
            ("Sun, 06 Nov 1994 08:49:37 GMT", Some(NOV_6_1994)),
            ("Sunday, 06 Nov 1994 08:49:37 GMT", Some(NOV_6_1994)),
            ("06 Nov 1994 08:49:37 GMT", Some(NOV_6_1994)),
            ("06 Nov 1994 08:49:37", Some(NOV_6_1994)),
            ("06 Nov 1994 08:49", Some(784_111_740)),
            ("Sun, 06 Nov 94 08:49:37 GMT", Some(NOV_6_1994)),
            ("Sun, 06 Nov 69 08:49:37 GMT", Some(-4_806_623)),
            ("Sun, 06 Nov 68 08:49:37 GMT", Some(3_119_417_377)),
            ("Sun, Nov 06 1994 08:49:37 GMT", Some(NOV_6_1994)),
            ("Sun, 06 november 1994 08:49:37 UT", Some(NOV_6_1994)),
            ("Sun, 06 Nov 1994 08:49:37 UTC", Some(NOV_6_1994)),
            ("Sun, 06 Nov 1994 08:49:37 Z", Some(NOV_6_1994)),
            ("Sun, 06 Nov 1994 08:49:37 +0000", Some(NOV_6_1994)),
            ("Sun, 06 Nov 1994 08:49:37 -0000", Some(NOV_6_1994)),
            ("Sun, 06 Nov 1994 08:49:37 gmt", Some(NOV_6_1994)),
            ("Sun, 06 Nov 1994 08:49:37 +0100", None),
            ("Sun, 06 Nov 1994 08:49:37 EST", None),
            ("Sun, 06 Nov 1994", None),
            ("Sun, 06 Nov 1994 08:49:x GMT", None),
            ("Sun, 06 Nov 1994 08 GMT", None),
            ("Sun, 06 Nov 1994 08:-1:37 GMT", None),
            ("Sun, 06 Foo 1994 08:49:37 GMT", None),
            ("Sun, xx Nov 1994 08:49:37 GMT", None),
            ("Sun, 31 Feb 1994 08:49:37 GMT", None),
            ("garbage", None),
            ("", None),
        ] {
            assert_eq!(parse_http_date(text), expected, "{text}");
        }
    }

    #[test]
    fn host_header_allowlist_and_stream_timeouts() {
        for valid in [
            "127.0.0.1",
            "127.0.0.1:8080",
            "localhost",
            "LOCALHOST",
            "LocalHost:8080",
            "[::1]",
            "[::1]:8080",
        ] {
            assert!(valid_host_header(valid, 8080), "{valid}");
        }
        for invalid in [
            "",
            "evil.example",
            "evil.example:8080",
            "localhost.evil.example:8080",
            "127.0.0.2:8080",
            "127.0.0.1:9090",
            "127.0.0.1:",
            "localhost:08080",
            "[::1]:9090",
            "[::1]extra",
            "[::1",
            "[::2]:8080",
            "user@localhost:8080",
        ] {
            assert!(!valid_host_header(invalid, 8080), "{invalid}");
        }
        let (server_stream, client) = connected_pair();
        configure_stream(&server_stream);
        assert_eq!(
            server_stream.read_timeout().unwrap(),
            Some(SOCKET_READ_TIMEOUT)
        );
        assert_eq!(
            server_stream.write_timeout().unwrap(),
            Some(SOCKET_WRITE_TIMEOUT)
        );
        drop(client);
    }

    fn connected_pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        (server, client)
    }

    #[test]
    fn a_response_gets_time_in_proportion_to_its_size() {
        let rate = MIN_WRITE_RATE as usize;
        assert_eq!(write_allowance(0), SOCKET_WRITE_TIMEOUT);
        assert_eq!(write_allowance(rate - 1), SOCKET_WRITE_TIMEOUT);
        assert_eq!(
            write_allowance(rate * 10 + 1),
            SOCKET_WRITE_TIMEOUT + Duration::from_secs(10)
        );
        // A shard at the 256 MiB snapshot limit has over an hour.
        assert_eq!(
            write_allowance(256 << 20),
            SOCKET_WRITE_TIMEOUT + Duration::from_secs(4096)
        );
    }

    #[test]
    fn a_reader_trickling_a_response_is_cut_off_at_the_deadline() {
        let (server, mut client) = connected_pair();
        let done = Arc::new(AtomicBool::new(false));
        let reading = Arc::clone(&done);
        // Slow but steady: every read makes room for more, so each write call
        // progresses and only a deadline on the whole response stops it.
        let reader = std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let started = Instant::now();
            let mut open = true;
            while open
                && !reading.load(Ordering::SeqCst)
                && started.elapsed() < Duration::from_secs(8)
            {
                open = !matches!(client.read(&mut buf), Ok(0) | Err(_));
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let started = Instant::now();
        let written = Deadline {
            stream: &server,
            deadline: started + Duration::from_secs(1),
        }
        .write_all(&vec![0u8; 64 << 20]);
        let held = started.elapsed();
        done.store(true, Ordering::SeqCst);
        drop(server);
        reader.join().unwrap();
        // Windows' send can take the whole buffer at once, so nothing waits;
        // elsewhere the write is stopped at the deadline. Either way the
        // thread is free by then.
        assert!(cfg!(windows) || written.is_err(), "{written:?}");
        if let Err(error) = written {
            let kind = error.kind();
            assert!(
                kind == std::io::ErrorKind::TimedOut || kind == std::io::ErrorKind::WouldBlock,
                "{error:?}"
            );
            assert!(held >= Duration::from_millis(900), "stopped after {held:?}");
        }
        assert!(
            held < Duration::from_secs(4),
            "the write held its thread for {held:?}, past the 1 s deadline"
        );
    }

    #[test]
    fn a_reader_keeping_up_gets_the_whole_response() {
        let (server, mut client) = connected_pair();
        let data: Vec<u8> = (0..8u32 << 20).map(|i| i as u8).collect();
        let reader = std::thread::spawn(move || {
            let mut got = Vec::new();
            client.read_to_end(&mut got).unwrap();
            got
        });
        write_by_deadline(&server, &data).unwrap();
        drop(server);
        assert!(
            reader.join().unwrap() == data,
            "the response arrived changed"
        );
    }

    #[test]
    fn a_passed_deadline_writes_nothing() {
        let (server, mut client) = connected_pair();
        let written = Deadline {
            stream: &server,
            deadline: Instant::now(),
        }
        .write(b"late");
        assert_eq!(written.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
        drop(server);
        let mut got = Vec::new();
        client.read_to_end(&mut got).unwrap();
        assert!(got.is_empty(), "{got:?}");
    }

    // A client that stops reading is still dropped after the old 30 s of no
    // progress, however long the whole response may take.
    #[test]
    fn each_write_call_still_stalls_out_at_the_socket_timeout() {
        let (server, _client) = connected_pair();
        Deadline {
            stream: &server,
            deadline: Instant::now() + Duration::from_secs(3600),
        }
        .write_all(b"ok")
        .unwrap();
        let timeout = server.write_timeout().unwrap().unwrap();
        assert!(timeout <= SOCKET_WRITE_TIMEOUT, "{timeout:?}");
    }

    // Responses go through the deadline: it replaces whatever write timeout
    // the socket had with at most the per-call 30 s.
    #[test]
    fn responses_are_written_by_the_deadline() {
        let (server, mut client) = connected_pair();
        server
            .set_write_timeout(Some(Duration::from_secs(3600)))
            .unwrap();
        let port = server.local_addr().unwrap().port();
        let request = format!("GET /nope HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n\r\n");
        client.write_all(request.as_bytes()).unwrap();
        let shard_cache = ShardCache::default();
        let shard_hashes = AtomicUsize::new(0);
        handle(
            &server,
            &Viewer::Embedded,
            Path::new("."),
            port,
            &shard_cache,
            &shard_hashes,
        );
        let timeout = server.write_timeout().unwrap().unwrap();
        assert!(timeout <= SOCKET_WRITE_TIMEOUT, "{timeout:?}");
        drop(server);
        let mut reply = String::new();
        client.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.0 404"), "{reply}");
    }

    #[test]
    fn data_target_rejects_roots_drives_separators_and_escapes() {
        let base = Path::new("data-root");
        for rejected in [
            "/data/%5C%5Ch%5Cs%5Cx",
            "/data/%5C%5C.%5CD%5CT",
            "/data/C:%5CW%5Cf",
            "/data/C:foo",
            "/data//etc/passwd",
            "/data/..%2fx",
            "/data/sub/../../outside.txt",
            "/data/%00x",
            "/other/x.json",
        ] {
            assert_eq!(data_target(base, rejected), None, "{rejected}");
        }
        assert_eq!(
            data_target(base, "/data/catalog/x.json"),
            Some(base.join("catalog").join("x.json"))
        );
        assert_eq!(
            data_target(base, "/data/./catalog/x.json"),
            Some(base.join("catalog").join("x.json"))
        );
        assert_eq!(
            data_target(base, "/data/catalog//x.json"),
            Some(base.join("catalog").join("x.json"))
        );
        assert_eq!(
            data_target(base, "/data/catalog/../index.json"),
            Some(base.join("index.json"))
        );
    }

    #[test]
    fn hash_shard_propagates_read_error() {
        struct FailRead;
        impl Read for FailRead {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("read failed"))
            }
        }
        assert!(hash_shard(&mut FailRead).is_err());
    }

    #[test]
    fn shard_etag_for_skips_caching_changed_or_older_entries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("seller.json");
        std::fs::write(&path, br#"{"v":1}"#).unwrap();
        let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
        let len = 7u64;
        let (server, _client) = connected_pair();
        let shard_cache = ShardCache::default();
        let shard_hashes = AtomicUsize::new(0);
        let handler = Handler {
            viewer: &Viewer::Embedded,
            data_dir: dir.path(),
            stream: &server,
            path: String::new(),
            command: "GET".into(),
            request_version: "HTTP/1.0".into(),
            headers: Vec::new(),
            status: 0,
            shard_etag: None,
            shard_cache: &shard_cache,
            shard_hashes: &shard_hashes,
            buffer: Vec::new(),
            write_failed: false,
        };
        let mut file = std::fs::File::open(&path).unwrap();
        assert!(
            handler
                .shard_etag_for(&path, &mut file, len + 1, mtime)
                .is_some()
        );
        assert!(shard_cache.lock().unwrap().is_empty());
        let expected = handler
            .shard_etag_for(&path, &mut file, len, mtime)
            .unwrap();
        assert_eq!(shard_cache.lock().unwrap().len(), 1);
        let older = mtime - Duration::from_secs(10);
        assert!(
            handler
                .shard_etag_for(&path, &mut file, len, older)
                .is_some()
        );
        let kept = shard_cache.lock().unwrap();
        assert_eq!(kept.get(&path).unwrap().modified, mtime);
        assert_eq!(kept.get(&path).unwrap().etag, expected);
    }
}
