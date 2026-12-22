// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! The CDP driver behind the browser qualification, Unix only.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use regex::Regex;
use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};
use serde_json::{Map, Value, json};
use tungstenite::{Message, WebSocket};

#[path = "cdp.rs"]
mod cdp;
#[path = "checks.rs"]
mod checks;
#[path = "process.rs"]
mod process;
#[path = "qualify.rs"]
mod qualify;
use cdp::Cdp;
use checks::{
    ensure, ensure_entries, ensure_eq, fail_late, finite, last_run, remove_run, summarize, text,
};
use process::{Memory, append_tail, exit_code, forward, receive_chunk, sample_memory, tail};
use qualify::qualify;

const ALLOWED: [&str; 6] = [
    "--benchmark",
    "--lamp",
    "--generator",
    "--browser",
    "--output",
    "--runs",
];
const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);
const WAIT_TIMEOUT: Duration = Duration::from_secs(30);
const LOAD_TIMEOUT: Duration = Duration::from_secs(45);
const SOCKET_POLL: Duration = Duration::from_millis(10);
const PIPE_CHUNKS: usize = 16;
const UNRESOLVED: &str = "999999999999999";
const NONE_IMPORTED: &str = "Imported 0 saved fields. Existing values were kept.";

enum Failure {
    Deadline,
    Error(String),
}
type Outcome<T> = Result<T, Failure>;

fn fail(message: impl Into<String>) -> Failure {
    Failure::Error(message.into())
}

fn time_left(deadline: Instant) -> Outcome<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
        .ok_or(Failure::Deadline)
}
impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        fail(error.to_string())
    }
}
impl From<serde_json::Error> for Failure {
    fn from(error: serde_json::Error) -> Self {
        fail(error.to_string())
    }
}
impl From<tungstenite::Error> for Failure {
    fn from(error: tungstenite::Error) -> Self {
        fail(error.to_string())
    }
}

struct Options {
    benchmark: bool,
    repeats: u32,
    lamp: PathBuf,
    generator: PathBuf,
    browser: OsString,
    output: Option<PathBuf>,
}

fn option<'a>(args: &'a [String], name: &str) -> Result<Option<&'a str>, String> {
    let Some(i) = args.iter().position(|arg| arg == name) else {
        return Ok(None);
    };
    match args.get(i + 1) {
        Some(value) if !value.is_empty() && !value.starts_with("--") => Ok(Some(value)),
        _ => Err(format!("Missing value: {name}")),
    }
}

fn parse(args: &[String]) -> Result<Options, String> {
    let benchmark = args.iter().any(|arg| arg == "--benchmark");
    let mut i = 0;
    while i < args.len() {
        if !ALLOWED.contains(&args[i].as_str()) {
            return Err(format!("Unknown option: {}", args[i]));
        }
        i += if args[i] == "--benchmark" { 1 } else { 2 };
    }
    let repeats = match option(args, "--runs")? {
        None if benchmark => 5,
        None => 1,
        Some(value) => value
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| n.fract() == 0.0 && (1.0..=10.0).contains(n))
            .ok_or("--runs must be an integer from 1 to 10")? as u32,
    };
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let target_dir = std::env::var_os("CARGO_TARGET_DIR").filter(|dir| !dir.is_empty());
    let target = repo
        .join(target_dir.unwrap_or_else(|| "target".into()))
        .join("release");
    let absolute = |path: &str| std::path::absolute(path).map_err(|error| error.to_string());
    let lamp = match option(args, "--lamp")? {
        Some(path) => absolute(path)?,
        None => target.join("lamp"),
    };
    let generator = match option(args, "--generator")? {
        Some(path) => absolute(path)?,
        None => target.join("examples").join("make_demo_data"),
    };
    let browser = match option(args, "--browser")? {
        Some(path) => path.into(),
        None => std::env::var_os("BROWSER_BIN")
            .filter(|path| !path.is_empty())
            .ok_or("Set BROWSER_BIN or pass --browser with an installed Chromium-compatible executable")?,
    };
    let output = option(args, "--output")?.map(absolute).transpose()?;
    Ok(Options {
        benchmark,
        repeats,
        lamp,
        generator,
        browser,
        output,
    })
}

struct Driver {
    repo: &'static Path,
    run: PathBuf,
    downloads: PathBuf,
    env: Vec<(OsString, OsString)>,
    deadline: Instant,
    owned: Vec<Child>,
    groups: Arc<Mutex<Vec<i32>>>,
    cdp: Option<Cdp>,
}

impl Driver {
    fn check_deadline(&self) -> Outcome<()> {
        time_left(self.deadline).map(drop)
    }

    fn generate(&mut self, generator: &Path, data: &Path) -> Outcome<()> {
        let mut child = Command::new(generator)
            .arg(data)
            .args(["10", "10000", "100"])
            .current_dir(self.repo)
            .env_clear()
            .envs(self.env.iter().cloned())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|error| fail(format!("{}: {error}", generator.display())))?;
        let (sink, chunks) = mpsc::sync_channel(PIPE_CHUNKS);
        forward(child.stderr.take().expect("piped stderr"), sink);
        let mut output = Vec::new();
        let status: Outcome<ExitStatus> = (|| loop {
            let wait = time_left(self.deadline)?.min(Duration::from_millis(50));
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            if let Some(bytes) = receive_chunk(&chunks, wait) {
                append_tail(&mut output, &bytes, 16_000);
            }
        })();
        // End anything the generator left running, so nothing outlives it.
        if let Some(group) = Pid::from_raw(child.id() as i32) {
            let _ = kill_process_group(group, Signal::KILL);
        }
        let _ = child.wait();
        let status = status?;
        self.check_deadline()?;
        if status.success() {
            return Ok(());
        }
        // Report what stderr held at exit, reading for at most a second: a process
        // outside the group may keep it open, and keep writing.
        let until = (Instant::now() + Duration::from_secs(1)).min(self.deadline);
        while let Ok(left) = time_left(until)
            && let Ok(chunk) = chunks.recv_timeout(left)
        {
            append_tail(&mut output, &chunk, 16_000);
        }
        self.check_deadline()?;
        Err(fail(format!(
            "Fixture generator exit {}: {}",
            exit_code(status),
            tail(&String::from_utf8_lossy(&output), 4000)
        )))
    }

    /// Start an owned process group and return the first capture of `pattern` in its output.
    fn launch<S: AsRef<OsStr>>(
        &mut self,
        executable: &OsStr,
        args: &[S],
        pattern: &Regex,
    ) -> Outcome<String> {
        let label = Path::new(executable).display().to_string();
        let mut child = Command::new(executable)
            .args(args)
            .current_dir(self.repo)
            .env_clear()
            .envs(self.env.iter().cloned())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|error| fail(format!("{label}: {error}")))?;
        let (sink, chunks) = mpsc::sync_channel(PIPE_CHUNKS);
        forward(child.stdout.take().expect("piped stdout"), sink.clone());
        forward(child.stderr.take().expect("piped stderr"), sink);
        self.groups
            .lock()
            .expect("group list")
            .push(child.id() as i32);
        self.owned.push(child);
        let child = self.owned.len() - 1;
        let started = Instant::now();
        let mut output = Vec::new();
        loop {
            let wait = time_left(self.deadline)?.min(Duration::from_millis(50));
            if let Some(bytes) = receive_chunk(&chunks, wait) {
                append_tail(&mut output, &bytes, 100_000);
                if let Some(found) = pattern.captures(&String::from_utf8_lossy(&output)) {
                    self.check_deadline()?;
                    return Ok(found[1].to_string());
                }
            }
            if let Some(status) = self.owned[child].try_wait()? {
                for bytes in chunks.try_iter().take(PIPE_CHUNKS) {
                    append_tail(&mut output, &bytes, 100_000);
                }
                self.check_deadline()?;
                return Err(fail(format!(
                    "Child exited {}: {}",
                    exit_code(status),
                    tail(&String::from_utf8_lossy(&output), 1000)
                )));
            }
            if started.elapsed() >= COMMAND_TIMEOUT {
                return Err(fail(format!(
                    "Child readiness timed out: {label}: {}",
                    tail(&String::from_utf8_lossy(&output), 2000)
                )));
            }
        }
    }

    fn cleanup(&mut self) {
        if let Some(mut cdp) = self.cdp.take() {
            let _ = cdp.call("Browser.close", json!({}), None);
            let _ = cdp.socket.close(None);
            let _ = cdp.socket.flush();
        }
        for child in &mut self.owned {
            let Some(group) = Pid::from_raw(child.id() as i32) else {
                continue;
            };
            // The leader may have exited while descendants still own the group.
            let _ = kill_process_group(group, Signal::TERM);
            let until = Instant::now() + Duration::from_secs(3);
            while Instant::now() < until {
                // Reap the leader, or its zombie keeps the group alive.
                let _ = child.try_wait();
                if test_kill_process_group(group).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            let _ = kill_process_group(group, Signal::KILL);
            let _ = child.wait();
        }
    }
}

pub fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let options = match parse(&args) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("Error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let temporary = match tempfile::Builder::new().prefix("lamp-browser-").tempdir() {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("Error: {error}");
            return ExitCode::FAILURE;
        }
    };
    let run = temporary.path().to_path_buf();
    let mut env: Vec<(OsString, OsString)> = ["PATH", "LANG", "LC_ALL", "LD_LIBRARY_PATH"]
        .into_iter()
        .filter_map(|name| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(|value| (name.into(), value))
        })
        .collect();
    for name in ["HOME", "TMPDIR", "TEMP", "TMP"] {
        env.push((name.into(), run.clone().into()));
    }
    // lamp keeps Python's stdout buffering; unbuffered, its readiness line arrives at once.
    env.push(("PYTHONUNBUFFERED".into(), "1".into()));
    let mut result = json!({
        "scope": "Fabricated release-build catalogue, 100000 raw records; fresh contexts and warm reloads, not OS-cache-cold or mobile hardware",
        "repeats": options.repeats,
        "runs": [],
        "memory": {"scope": "Linux sampled aggregate RSS of owned child process groups; shared pages counted per process; not physical memory or an unsampled peak", "interval_ms": 250, "samples": 0, "peak_bytes": null},
    });
    let groups = Arc::new(Mutex::new(Vec::new()));
    let memory = Arc::new(Mutex::new(Memory::default()));
    let stop = Arc::new(AtomicBool::new(false));
    let sampler = cfg!(target_os = "linux")
        .then(|| sample_memory(groups.clone(), memory.clone(), stop.clone()));
    let limit = Duration::from_secs(if options.benchmark { 600 } else { 180 });
    let mut driver = Driver {
        repo: Path::new(env!("CARGO_MANIFEST_DIR")),
        downloads: run.join("browser-downloads"),
        run,
        env,
        deadline: Instant::now() + limit,
        owned: Vec::new(),
        groups,
        cdp: None,
    };
    let outcome = fs::create_dir(&driver.downloads)
        .map_err(Failure::from)
        .and_then(|()| qualify(&mut driver, &options, &mut result));
    let outcome = driver.check_deadline().and(outcome);

    // One finalisation path for pass, failure and the overall deadline.
    stop.store(true, Ordering::Relaxed);
    if let Some(sampler) = sampler {
        let _ = sampler.join();
    }
    let memory = memory.lock().expect("memory record");
    result["memory"]["samples"] = json!(memory.samples);
    result["memory"]["peak_bytes"] = json!(memory.peak_bytes);
    if let Some(error) = &memory.error {
        result["memory"]["error"] = json!(error);
    }
    driver.cleanup();
    let removed = remove_run(temporary.path());
    let outcome = outcome.and_then(|()| driver.check_deadline());
    let code = match outcome {
        Ok(()) => {
            result["status"] = json!("pass");
            0
        }
        Err(Failure::Deadline) => {
            result["status"] = json!("fail");
            result["error"] = json!("Overall deadline exceeded");
            124
        }
        Err(Failure::Error(message)) => {
            result["status"] = json!("fail");
            result["error"] = json!(message);
            1
        }
    };
    let mut code = match removed {
        Ok(()) => code,
        Err(error) => fail_late(
            &mut result,
            code,
            format!("temporary folder not removed: {error}"),
        ),
    };
    let mut json = serde_json::to_string_pretty(&result).expect("JSON values serialise");
    if let Some(output) = &options.output
        && let Err(error) = fs::write(output, format!("{json}\n"))
    {
        code = fail_late(&mut result, code, format!("{}: {error}", output.display()));
        json = serde_json::to_string_pretty(&result).expect("JSON values serialise");
    }
    println!("{json}");
    ExitCode::from(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn cdp_handshake_obeys_deadline_with_a_dripping_header() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!(
            "ws://{}/devtools/browser/test",
            listener.local_addr().unwrap()
        );
        listener.set_nonblocking(true).unwrap();
        let (finished, driver_done) = mpsc::channel();
        let peer = thread::spawn(move || {
            let accept_deadline = Instant::now() + Duration::from_secs(1);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        if Instant::now() >= accept_deadline {
                            return false;
                        }
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err(error) => panic!("accept: {error}"),
                }
            };
            if stream
                .write_all(b"HTTP/1.1 101 Switching Protocols\r\nX-Drip: ")
                .is_err()
            {
                return true;
            }
            // Keep the handshake incomplete until the driver returns. The
            // watchdog makes a missing I/O deadline fail without hanging the test.
            (0..100).any(|_| {
                driver_done.recv_timeout(Duration::from_millis(10)).is_ok()
                    || stream.write_all(b"a").is_err()
            })
        });
        let deadline = Instant::now() + Duration::from_millis(60);
        let outcome = Cdp::connect(&endpoint, String::new(), deadline);
        let _ = finished.send(());
        assert!(matches!(outcome, Err(Failure::Deadline)));
        assert!(peer.join().unwrap(), "driver waited for the peer to close");
    }
}
