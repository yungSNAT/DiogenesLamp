// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Polite, rebinding-safe HTTP client with bounded atomic image downloads.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::covers;
use crate::ipaddr::{self, Ip};
use crate::pyerr;
use crate::pystr;
use crate::pyurl;

mod client;
mod target;
mod transport;
pub use client::{Client, verify_image};
#[cfg(test)]
use target::getaddrinfo_error;
pub use target::{default_resolver, host_header, normalise_url, validated_target};
pub use transport::{Lru, MAX_AGENTS_PER_THREAD, agent_config};
use transport::{UreqResponse, open_pinned_to};

pub const USER_AGENT: &str = "DiogenesLamp/0.1 (+https://github.com/yungSNAT/DiogenesLamp)";
pub const RETRIES: u32 = 3;
pub const MAX_REDIRECTS: u32 = 5;
pub const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_HTML_BYTES: usize = 8 * 1024 * 1024;
/// The longest one `Retry-After` header can hold up a request.
pub const MAX_RETRY_AFTER_SECS: f64 = 60.0;
const MAX_RATE_GAP_SECS: f64 = 1e18;
const TIMEOUT: Duration = Duration::from_secs(30);
const IMAGE_MIMES: [(&str, &[&str]); 3] = [
    ("JPEG", &["image/jpeg", "image/jpg"]),
    ("PNG", &["image/png"]),
    ("WEBP", &["image/webp"]),
];

/// FetchError, or its BlockedError subclass.
#[derive(Clone, Debug, PartialEq)]
pub enum FetchError {
    Fetch(String),
    Blocked(u16),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::Fetch(m) => f.write_str(m),
            FetchError::Blocked(status) => write!(f, "blocked with HTTP {status}"),
        }
    }
}

enum Failure {
    Final(FetchError),
    /// The message, and how long the server asked us to wait, if it said.
    Retryable(String, Option<f64>),
}

/// The clock and sleep a limiter and client use; tests substitute them.
pub trait Clock: Send + Sync {
    fn now(&self) -> f64;
    fn sleep(&self, seconds: f64);
}

pub struct SystemClock {
    start: Instant,
}

impl Default for SystemClock {
    fn default() -> Self {
        SystemClock {
            start: Instant::now(),
        }
    }
}

fn sleep_duration(seconds: f64) -> Duration {
    if seconds.is_nan() || seconds <= 0.0 {
        Duration::ZERO
    } else {
        Duration::try_from_secs_f64(seconds).unwrap_or(Duration::MAX)
    }
}

fn gap_secs(rps: f64) -> f64 {
    if rps.is_nan() || rps <= 0.0 {
        MAX_RATE_GAP_SECS
    } else {
        (1.0 / rps).min(MAX_RATE_GAP_SECS)
    }
}

impl Clock for SystemClock {
    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    fn sleep(&self, seconds: f64) {
        // Differential builds answer from local fixtures and never wait.
        if seconds > 0.0 && !cfg!(feature = "fixture-transport") {
            std::thread::sleep(sleep_duration(seconds));
        }
    }
}

pub struct RateLimiter {
    global_gap: f64,
    host_gap: f64,
    overrides: HashMap<String, f64>,
    clock: Arc<dyn Clock>,
    state: Mutex<(f64, HashMap<String, f64>)>,
}

impl RateLimiter {
    pub fn new(
        global_rps: f64,
        host_rps: f64,
        overrides: &[(&str, f64)],
        clock: Arc<dyn Clock>,
    ) -> RateLimiter {
        RateLimiter {
            global_gap: gap_secs(global_rps),
            host_gap: gap_secs(host_rps),
            overrides: overrides
                .iter()
                .map(|(h, rps)| ((*h).to_string(), gap_secs(*rps)))
                .collect(),
            clock,
            state: Mutex::new((f64::NEG_INFINITY, HashMap::new())),
        }
    }

    /// Admit against the clock after every sleep: other hosts can proceed
    /// while this host waits, so a reserved global slot may no longer fit.
    /// Fixture responses never wait.
    pub fn wait(&self, host: &str) {
        while !cfg!(feature = "fixture-transport") {
            let delay = {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let now = self.clock.now();
                let host_gap = self.overrides.get(host).copied().unwrap_or(self.host_gap);
                let last_host = state.1.get(host).copied().unwrap_or(f64::NEG_INFINITY);
                let ready = (state.0 + self.global_gap).max(last_host + host_gap);
                let delay = ready - now;
                if delay <= 0.0 {
                    state.0 = now;
                    state.1.insert(host.to_string(), now);
                    return;
                }
                delay
            };
            self.clock.sleep(delay);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub url: String,
    pub hostname: String,
    /// Every validated address, in resolution order.
    pub connect_ips: Vec<String>,
    pub port: u16,
}

pub type Headers = Vec<(String, String)>;

/// A response whose body is read in decoded chunks.
pub trait Response: Send {
    fn status(&self) -> u16;
    fn header(&self, name: &str) -> Option<String>;
    /// Ok(None) at the end; Err is a broken stream (RequestException).
    fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, String>;
}

#[derive(Debug)]
pub enum TransportError {
    /// ProxyError: refused by design, never retried on another address.
    Proxy(String),
    /// RequestException or OSError.
    Request(String),
}

pub type Resolver = dyn Fn(&str, u16) -> Result<Vec<String>, String> + Send + Sync;
pub type Transport =
    dyn Fn(&Target, &Headers) -> Result<Box<dyn Response>, TransportError> + Send + Sync;

fn content_type(response: &dyn Response) -> String {
    response
        .header("Content-Type")
        .unwrap_or_default()
        .split(';')
        .next()
        .map(|s| pystr::strip(s).to_lowercase())
        .unwrap_or_default()
}

/// A buffered page: `response.status_code`, `.content` and `.text`.
pub struct Page {
    pub status: u16,
    pub content: Vec<u8>,
    pub content_type: Option<String>,
}

impl Page {
    /// requests' `Response.text`: the declared charset, ISO-8859-1 for text/*
    /// without one, otherwise UTF-8 (standing in for charset detection).
    pub fn text(&self) -> String {
        let declared = self.content_type.as_deref().and_then(|ct| {
            let mut parts = ct.split(';');
            let main = parts.next().unwrap_or("").trim().to_lowercase();
            for param in parts {
                if let Some((k, v)) = param.split_once('=')
                    && k.trim().eq_ignore_ascii_case("charset")
                {
                    return Some(v.trim().trim_matches(['\'', '"']).to_string());
                }
            }
            if main.contains("text") {
                Some("ISO-8859-1".into())
            } else if main.contains("application/json") {
                Some("utf-8".into())
            } else {
                None
            }
        });
        let codec = declared
            .map(|c| c.to_lowercase().replace('_', "-"))
            .unwrap_or_else(|| "utf-8".into());
        match codec.as_str() {
            "iso-8859-1" | "iso8859-1" | "latin-1" | "latin1" | "l1" | "8859" | "iso8859"
            | "cp819" | "iso-ir-100" => self.content.iter().map(|&b| b as char).collect(),
            "ascii" | "us-ascii" | "646" => self
                .content
                .iter()
                .map(|&b| if b < 128 { b as char } else { '\u{fffd}' })
                .collect(),
            _ => String::from_utf8_lossy(&self.content).into_owned(),
        }
    }
}

/// The capped wait a `Retry-After` value asks for: delta-seconds, or any of the three
/// HTTP-date formats relative to `now`. None if it is neither.
pub fn retry_after_seconds(value: &str, now: jiff::Timestamp) -> Option<f64> {
    use jiff::civil::DateTime;

    let value = value.trim();
    let seconds = if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
        value.parse::<f64>().ok()?
    } else {
        // Dates are compared as UTC wall time: jiff's instants end at 9999-12-31T11:59:59Z, and
        // a later IMF-fixdate still asks for the longest wait.
        let utc = jiff::tz::TimeZone::UTC;
        let now = utc.to_datetime(now);
        let date = jiff::fmt::rfc2822::parse(value)
            .map(|date| utc.to_datetime(date.timestamp()))
            .ok()
            .or_else(|| DateTime::strptime("%a, %d %b %Y %H:%M:%S GMT", value).ok())
            .or_else(|| parse_rfc850(value, now))
            .or_else(|| DateTime::strptime("%a %b %e %H:%M:%S %Y", value).ok())?;
        date.duration_since(now).as_millis() as f64 / 1000.0
    };
    Some(seconds.clamp(0.0, MAX_RETRY_AFTER_SECS))
}

/// An rfc850-date, whose two-digit year RFC 9110 reads as the latest such year no more than
/// 50 years after `now` (UTC wall time). The weekday is dropped because jiff would check it
/// against its own fixed century.
fn parse_rfc850(value: &str, now: jiff::civil::DateTime) -> Option<jiff::civil::DateTime> {
    use jiff::ToSpan;

    let (_, rest) = value.split_once(", ")?;
    let date = jiff::civil::DateTime::strptime("%d-%b-%y %H:%M:%S GMT", rest).ok()?;
    let limit = now.checked_add(50.years()).ok()?;
    let year = limit.year() - (limit.year() - date.year()).rem_euclid(100);
    let dated = date.with().year(year).build().ok()?;
    if dated > limit {
        date.with().year(year - 100).build().ok()
    } else {
        Some(dated)
    }
}

/// The status, headers (as Latin-1) and decoded body of a ureq response.
fn ureq_response(response: ureq::http::Response<ureq::Body>) -> Box<dyn Response> {
    let status = response.status().as_u16();
    let headers: Vec<(String, String)> = response
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_string(),
                v.as_bytes().iter().map(|&b| b as char).collect(),
            )
        })
        .collect();
    let encoding = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("Content-Encoding"))
        .map(|(_, v)| v.trim().to_lowercase())
        .unwrap_or_default();
    let raw: Box<dyn Read + Send> = Box::new(
        response
            .into_body()
            .into_with_config()
            .limit(u64::MAX)
            .reader(),
    );
    let reader: Box<dyn Read + Send> = match encoding.as_str() {
        "gzip" | "x-gzip" => Box::new(flate2::read::MultiGzDecoder::new(raw)),
        // shortcut: urllib3 also accepts a raw deflate stream here; zlib is
        // what servers send in practice.
        // Accept raw deflate if a server is found sending it.
        "deflate" => Box::new(flate2::read::ZlibDecoder::new(raw)),
        _ => raw,
    };
    Box::new(UreqResponse {
        status,
        headers,
        reader,
    })
}

/// Try each validated address; a proxy refusal stops at once.
pub fn open_pinned(
    target: &Target,
    headers: &Headers,
) -> Result<Box<dyn Response>, TransportError> {
    open_each_address(target, headers, open_pinned_to)
}

/// One attempt per validated address, in resolution order.
pub fn open_each_address(
    target: &Target,
    headers: &Headers,
    open: impl Fn(&Target, &str, &Headers) -> Result<Box<dyn Response>, TransportError>,
) -> Result<Box<dyn Response>, TransportError> {
    let mut last = None;
    for ip in &target.connect_ips {
        match open(target, ip, headers) {
            Ok(response) => return Ok(response),
            Err(TransportError::Proxy(m)) => return Err(TransportError::Proxy(m)),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| TransportError::Request("no validated address".into())))
}

#[cfg(not(feature = "fixture-transport"))]
pub fn default_transport() -> Arc<Transport> {
    Arc::new(open_pinned)
}

#[cfg(feature = "fixture-transport")]
pub fn default_transport() -> Arc<Transport> {
    Arc::new(fixture::open)
}

/// Differential harness only: answers from `$LAMP_FIXTURE_DIR/responses.json`,
/// `{url: {"status": 200, "headers": {...}, "body": "file"}}`.
#[cfg(feature = "fixture-transport")]
pub mod fixture {
    use super::*;

    struct Fixed {
        status: u16,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
    }

    impl Response for Fixed {
        fn status(&self) -> u16 {
            self.status
        }
        fn header(&self, name: &str) -> Option<String> {
            self.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.clone())
        }
        fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, String> {
            Ok(self.body.take().filter(|b| !b.is_empty()))
        }
    }

    pub fn resolver(_host: &str, _port: u16) -> Result<Vec<String>, String> {
        Ok(vec!["93.184.216.34".into()])
    }

    pub fn open(target: &Target, _headers: &Headers) -> Result<Box<dyn Response>, TransportError> {
        let dir = std::env::var("LAMP_FIXTURE_DIR").unwrap_or_default();
        let dir = std::path::PathBuf::from(dir);
        let manifest = std::fs::read_to_string(dir.join("responses.json")).unwrap_or_default();
        let manifest = crate::pyjson::loads(&manifest).unwrap_or(crate::pyjson::Value::Null);
        let entry = manifest
            .as_object()
            .and_then(|m| m.get(&target.url))
            .and_then(|e| e.as_object());
        let Some(entry) = entry else {
            return Ok(Box::new(Fixed {
                status: 404,
                headers: Vec::new(),
                body: Some(Vec::new()),
            }));
        };
        let status = match entry.get("status") {
            Some(crate::pyjson::Value::Int(n)) => *n as u16,
            _ => 200,
        };
        let headers = entry
            .get("headers")
            .and_then(|h| h.as_object())
            .map(|h| h.iter().map(|(k, v)| (k.clone(), v.py_str())).collect())
            .unwrap_or_default();
        let body = entry
            .get("body")
            .and_then(|b| b.as_str())
            .map(|name| std::fs::read(dir.join(name)).unwrap_or_default())
            .unwrap_or_default();
        Ok(Box::new(Fixed {
            status,
            headers,
            body: Some(body),
        }))
    }
}

#[cfg(feature = "fixture-transport")]
pub fn default_resolver_for_build() -> Arc<Resolver> {
    Arc::new(fixture::resolver)
}

#[cfg(not(feature = "fixture-transport"))]
pub fn default_resolver_for_build() -> Arc<Resolver> {
    Arc::new(default_resolver)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_urls_are_refused() {
        for url in [
            "http://catalogue.example/",
            "https://user@catalogue.example/",
            "https://catalogue.example:8443/",
            "https://localhost/",
            "https://[::1",
            "https://[abc",
            "https://[::1]:80]/x",
            "https://a..b/",
        ] {
            assert!(normalise_url(url).is_err(), "{url}");
        }
        assert_eq!(
            normalise_url("https://Catalogue.Example").unwrap(),
            (
                "https://catalogue.example/".to_string(),
                "catalogue.example".to_string(),
                443
            )
        );
    }

    #[test]
    fn resolver_errors_read_as_python_prints_them() {
        let coded = std::io::Error::from_raw_os_error(11001);
        assert_eq!(
            getaddrinfo_error(&coded, true),
            "[Errno 11001] getaddrinfo failed"
        );
        assert_eq!(getaddrinfo_error(&coded, false), coded.to_string());
        let plain = std::io::Error::other("no such host");
        assert_eq!(getaddrinfo_error(&plain, true), "no such host");
        // A NUL cannot reach the system resolver, so this needs no network.
        assert!(default_resolver("bad\0host", 443).is_err());
    }

    fn compressed(encoding: &str, data: &[u8]) -> Vec<u8> {
        use std::io::Write;
        match encoding {
            "gzip" => {
                let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
                e.write_all(data).unwrap();
                e.finish().unwrap()
            }
            "deflate" => {
                let mut e =
                    flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
                e.write_all(data).unwrap();
                e.finish().unwrap()
            }
            _ => data.to_vec(),
        }
    }

    fn read_all(response: &mut dyn Response) -> Result<Vec<u8>, String> {
        let mut body = Vec::new();
        while let Some(chunk) = response.next_chunk()? {
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    #[test]
    fn ureq_responses_decode_their_body_and_headers() {
        for encoding in ["gzip", "x-gzip", "deflate", "identity"] {
            let wire = compressed(encoding.trim_start_matches("x-"), b"<p>caf\xc3\xa9</p>");
            let response = ureq::http::Response::builder()
                .status(203)
                .header("Content-Encoding", format!(" {} ", encoding.to_uppercase()))
                .header("X-Name", &b"caf\xe9"[..])
                .body(ureq::Body::builder().data(wire))
                .unwrap();
            let mut response = ureq_response(response);
            assert_eq!(response.status(), 203);
            assert_eq!(response.header("x-name").as_deref(), Some("caf\u{e9}"));
            assert_eq!(response.header("Missing"), None);
            assert_eq!(read_all(&mut *response).unwrap(), b"<p>caf\xc3\xa9</p>");
        }
    }

    #[test]
    fn ureq_body_read_errors_are_reported() {
        struct Broken;
        impl std::io::Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("connection reset"))
            }
        }
        let response = ureq::http::Response::builder()
            .body(ureq::Body::builder().reader(Broken))
            .unwrap();
        let mut response = ureq_response(response);
        let error = read_all(&mut *response).unwrap_err();
        assert!(error.contains("connection reset"), "{error}");
    }

    #[test]
    fn sleep_duration_and_gap_secs_handle_bounds_and_nan() {
        assert_eq!(sleep_duration(1e20), Duration::MAX);
        assert_eq!(sleep_duration(f64::INFINITY), Duration::MAX);
        assert_eq!(sleep_duration(0.0), Duration::ZERO);
        assert_eq!(sleep_duration(f64::NAN), Duration::ZERO);
        assert_eq!(sleep_duration(1.5), Duration::from_millis(1500));
        assert_eq!(gap_secs(f64::NAN), MAX_RATE_GAP_SECS);
        assert_eq!(gap_secs(0.0), MAX_RATE_GAP_SECS);
        assert_eq!(gap_secs(1e-20), MAX_RATE_GAP_SECS);
        assert_eq!(gap_secs(4.0), 0.25);
    }
}
