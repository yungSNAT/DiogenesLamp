// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Browser and lamp processes: memory sampling and output capture.

use super::*;

#[derive(Default)]
pub(super) struct Memory {
    pub(super) samples: u64,
    pub(super) peak_bytes: Option<u64>,
    pub(super) error: Option<String>,
}

/// Aggregate RSS of every process whose group is one of `groups`.
fn resident_bytes(groups: &[i32]) -> io::Result<u64> {
    let mut total = 0;
    for entry in fs::read_dir("/proc")? {
        let name = entry?.file_name();
        let Some(pid) = name
            .to_str()
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        // A child may exit between the metadata reads.
        let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let group = stat
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().nth(2))
            .and_then(|field| field.parse::<i32>().ok());
        if !group.is_some_and(|group| groups.contains(&group)) {
            continue;
        }
        let Ok(status) = fs::read_to_string(format!("/proc/{pid}/status")) else {
            continue;
        };
        let kilobytes = status
            .lines()
            .find_map(|line| line.strip_prefix("VmRSS:"))
            .and_then(|value| value.trim().strip_suffix(" kB"))
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(0);
        total += kilobytes * 1024;
    }
    Ok(total)
}

pub(super) fn sample_memory(
    groups: Arc<Mutex<Vec<i32>>>,
    memory: Arc<Mutex<Memory>>,
    stop: Arc<AtomicBool>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_millis(250));
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let owned = groups.lock().expect("group list").clone();
            let sampled = resident_bytes(&owned);
            let mut memory = memory.lock().expect("memory record");
            match sampled {
                Ok(total) => {
                    memory.samples += 1;
                    memory.peak_bytes = Some(memory.peak_bytes.unwrap_or(0).max(total));
                }
                Err(error) => memory.error = Some(error.to_string()),
            }
        }
    })
}

/// The last `n` characters of `text`.
pub(super) fn tail(text: &str, n: usize) -> &str {
    let count = text.chars().count();
    match text.char_indices().nth(count.saturating_sub(n)) {
        Some((start, _)) if count > n => &text[start..],
        _ => text,
    }
}

pub(super) fn exit_code(status: ExitStatus) -> String {
    status
        .code()
        .map_or_else(|| "null".to_string(), |code| code.to_string())
}

pub(super) fn append_tail(output: &mut Vec<u8>, bytes: &[u8], limit: usize) {
    let bytes = &bytes[bytes.len().saturating_sub(limit)..];
    output.drain(..(output.len() + bytes.len()).saturating_sub(limit));
    output.extend_from_slice(bytes);
}

pub(super) fn receive_chunk(
    chunks: &mpsc::Receiver<Vec<u8>>,
    timeout: Duration,
) -> Option<Vec<u8>> {
    match chunks.recv_timeout(timeout) {
        Ok(bytes) => Some(bytes),
        Err(mpsc::RecvTimeoutError::Timeout) => None,
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            thread::sleep(timeout);
            None
        }
    }
}

pub(super) fn forward(mut stream: impl Read + Send + 'static, sink: mpsc::SyncSender<Vec<u8>>) {
    thread::spawn(move || {
        let mut buffer = [0; 8192];
        let mut forwarding = true;
        loop {
            match stream.read(&mut buffer) {
                Ok(0) => return,
                // Keep draining after readiness so the child never blocks on a full pipe.
                Ok(n) => {
                    if forwarding {
                        forwarding = sink.send(buffer[..n].to_vec()).is_ok();
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return,
            }
        }
    });
}
