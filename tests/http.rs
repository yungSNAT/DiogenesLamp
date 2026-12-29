// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Ported from tests/test_http.py and tests/test_safe_fetch.py.
mod common;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use lamp::http::{
    self, Client, Clock, FetchError, Headers, Lru, MAX_IMAGE_BYTES, MAX_REDIRECTS,
    MAX_RETRY_AFTER_SECS, RETRIES, RateLimiter, Response, Target, TransportError, normalise_url,
    open_each_address,
};

#[path = "http/download.rs"]
mod download;
#[path = "http/edges.rs"]
mod edges;
#[path = "http/images.rs"]
mod images;
#[path = "http/pinning.rs"]
mod pinning;
#[path = "http/retry.rs"]
mod retry;

#[derive(Default)]
struct FakeClock {
    state: Mutex<(f64, Vec<f64>)>,
}

impl Clock for FakeClock {
    fn now(&self) -> f64 {
        self.state.lock().unwrap().0
    }
    fn sleep(&self, seconds: f64) {
        let mut s = self.state.lock().unwrap();
        s.1.push(seconds);
        s.0 += seconds;
    }
}

impl FakeClock {
    fn sleeps(&self) -> Vec<f64> {
        self.state.lock().unwrap().1.clone()
    }
}

#[derive(Default)]
struct Flag(Mutex<bool>, Condvar);

impl Flag {
    fn set(&self) {
        *self.0.lock().unwrap() = true;
        self.1.notify_all();
    }
    fn wait(&self) -> bool {
        let guard = self.0.lock().unwrap();
        let (guard, _) = self
            .1
            .wait_timeout_while(guard, std::time::Duration::from_secs(5), |set| !*set)
            .unwrap();
        *guard
    }
}

/// Blocks one sleeper while other workers advance the shared clock.
#[derive(Default)]
struct GatedClock {
    now: Mutex<f64>,
    sleeps: Mutex<Vec<f64>>,
    gate_next: AtomicBool,
    reserved: Flag,
    release: Flag,
}

impl Clock for GatedClock {
    fn now(&self) -> f64 {
        *self.now.lock().unwrap()
    }
    fn sleep(&self, seconds: f64) {
        let deadline = *self.now.lock().unwrap() + seconds;
        if self.gate_next.swap(false, Ordering::SeqCst) {
            self.reserved.set();
            assert!(self.release.wait(), "test deadlocked waiting for release");
        }
        self.sleeps.lock().unwrap().push(seconds);
        let mut now = self.now.lock().unwrap();
        *now = now.max(deadline);
    }
}

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn rate_limiter_enforces_global_and_host_gaps() {
    let clock = Arc::new(FakeClock::default());
    let limiter = RateLimiter::new(4.0, 1.0, &[], clock.clone());
    limiter.wait("a.example");
    limiter.wait("b.example");
    assert!(approx(clock.now(), 0.25));
    limiter.wait("a.example");
    assert!(approx(clock.now(), 1.0));
}

#[test]
fn rate_limiter_host_override_uses_global_gap() {
    let clock = Arc::new(FakeClock::default());
    let limiter = RateLimiter::new(4.0, 1.0, &[("photo.example", 4.0)], clock.clone());
    limiter.wait("photo.example");
    limiter.wait("photo.example");
    assert!(approx(clock.now(), 0.25));
}

#[test]
fn host_delay_does_not_drag_back_the_global_slot() {
    let clock = Arc::new(GatedClock::default());
    let limiter = Arc::new(RateLimiter::new(4.0, 1.0, &[], clock.clone()));
    limiter.wait("a");
    clock.gate_next.store(true, Ordering::SeqCst);
    let worker = {
        let limiter = limiter.clone();
        std::thread::spawn(move || limiter.wait("a"))
    };
    assert!(clock.reserved.wait(), "worker never reached its sleep");
    limiter.wait("b");
    assert!(approx(clock.now(), 0.25));
    assert_eq!(clock.sleeps.lock().unwrap().len(), 1);
    clock.release.set();
    worker.join().unwrap();
    assert!(approx(clock.now(), 1.0));
    let sleeps = clock.sleeps.lock().unwrap().clone();
    assert!(approx(sleeps[0], 0.25) && approx(sleeps[1], 1.0));
}

#[test]
fn delayed_host_rechecks_the_global_gap_when_other_hosts_overtake() {
    let clock = Arc::new(GatedClock::default());
    let limiter = Arc::new(RateLimiter::new(4.0, 1.0, &[], clock.clone()));
    limiter.wait("a");
    clock.gate_next.store(true, Ordering::SeqCst);
    let admitted = Arc::new(Mutex::new(Vec::new()));
    let worker = {
        let (limiter, clock, admitted) = (limiter.clone(), clock.clone(), admitted.clone());
        std::thread::spawn(move || {
            limiter.wait("a");
            admitted.lock().unwrap().push(clock.now());
        })
    };
    assert!(clock.reserved.wait());
    *clock.now.lock().unwrap() = 1.0;
    limiter.wait("b");
    clock.release.set();
    worker.join().unwrap();
    assert_eq!(admitted.lock().unwrap().len(), 1);
    assert!(approx(admitted.lock().unwrap()[0], 1.25));
}

struct FakeResponse {
    status: u16,
    headers: Vec<(String, String)>,
    chunks: VecDeque<Result<Vec<u8>, String>>,
    closed: Arc<AtomicBool>,
}

impl FakeResponse {
    fn new(status: u16, body: &[u8], headers: &[(&str, &str)]) -> FakeResponse {
        FakeResponse {
            status,
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            chunks: VecDeque::from([Ok(body.to_vec())]),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    fn chunks(mut self, chunks: Vec<Result<Vec<u8>, String>>) -> FakeResponse {
        self.chunks = chunks.into();
        self
    }
}

impl Drop for FakeResponse {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

impl Response for FakeResponse {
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
        match self.chunks.pop_front() {
            None => Ok(None),
            Some(Ok(c)) => Ok(Some(c)),
            Some(Err(e)) => Err(e),
        }
    }
}

type Calls = Arc<Mutex<Vec<(Target, Headers)>>>;

fn make_client(
    resolver: impl Fn(&str, u16) -> Result<Vec<String>, String> + Send + Sync + 'static,
    responses: Vec<Result<FakeResponse, TransportError>>,
) -> (Client, Calls, Arc<FakeClock>) {
    let clock = Arc::new(FakeClock::default());
    let calls: Calls = Arc::default();
    let queue = Arc::new(Mutex::new(VecDeque::from(responses)));
    let recorded = calls.clone();
    let transport =
        move |target: &Target, headers: &Headers| -> Result<Box<dyn Response>, TransportError> {
            recorded
                .lock()
                .unwrap()
                .push((target.clone(), headers.clone()));
            match queue
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected request")
            {
                Ok(response) => Ok(Box::new(response)),
                Err(e) => Err(e),
            }
        };
    let limiter = Arc::new(RateLimiter::new(4.0, 1.0, &[], clock.clone()));
    (
        Client::with_parts(
            limiter,
            Arc::new(resolver),
            Arc::new(transport),
            clock.clone(),
        ),
        calls,
        clock,
    )
}

fn global(_: &str, _: u16) -> Result<Vec<String>, String> {
    Ok(vec!["8.8.8.8".into()])
}

fn static_answers(
    answers: &[&str],
) -> impl Fn(&str, u16) -> Result<Vec<String>, String> + Send + Sync + 'static {
    let answers: Vec<String> = answers.iter().map(|s| s.to_string()).collect();
    move |_, _| Ok(answers.clone())
}

fn header<'a>(headers: &'a Headers, name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

fn conn_error() -> TransportError {
    TransportError::Request("connection error".into())
}

fn png_bytes() -> Vec<u8> {
    common::png(2, 2, [255, 0, 0])
}

fn png_with_dimensions(width: u32, height: u32) -> Vec<u8> {
    fn chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        let mut out = (data.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(&body);
        let mut crc = 0xffff_ffffu32;
        for &b in &body {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        out.extend_from_slice(&(!crc).to_be_bytes());
        out
    }
    let mut header = width.to_be_bytes().to_vec();
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend(chunk(b"IHDR", &header));
    out.extend(chunk(
        b"IDAT",
        &[
            0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0x60, 0x00, 0x00, 0x00, 0x05, 0x00, 0x01,
        ],
    ));
    out.extend(chunk(b"IEND", b""));
    out
}

fn download_into(dir: &std::path::Path, response: FakeResponse, name: &str) -> bool {
    let (client, _, _) = make_client(global, vec![Ok(response)]);
    client
        .download("https://images.example/thumb.png", &dir.join(name), None)
        .unwrap()
}

#[test]
fn rate_limiter_clamps_tiny_rps_without_panicking() {
    let clock = Arc::new(FakeClock::default());
    let limiter = RateLimiter::new(1e-20, 1.0, &[], clock.clone());
    limiter.wait("h");
    limiter.wait("h");
    let sleeps = clock.sleeps();
    assert_eq!(sleeps.len(), 1);
    assert!(sleeps[0].is_finite() && sleeps[0] > 0.0 && sleeps[0] <= 1e18);
}
