// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! One connection: read the request, check it and answer.

use super::*;

pub(super) fn latin1(b: u8) -> u8 {
    b
}

pub(super) fn handle(
    stream: &TcpStream,
    viewer: &Viewer,
    data_dir: &Path,
    port: u16,
    shard_cache: &ShardCache,
    shard_hashes: &AtomicUsize,
) {
    // The request line and headers share one deadline: the per-read timeout
    // alone restarts on every byte.
    let mut reader = BufReader::new(Deadline {
        stream,
        deadline: Instant::now() + SOCKET_READ_TIMEOUT,
    });
    let mut raw = Vec::new();
    if reader
        .by_ref()
        .take(65537)
        .read_until(b'\n', &mut raw)
        .is_err()
    {
        return;
    }
    let mut handler = Handler {
        viewer,
        data_dir,
        stream,
        path: String::new(),
        command: String::new(),
        request_version: "HTTP/0.9".into(),
        headers: Vec::new(),
        status: 0,
        shard_etag: None,
        shard_cache,
        shard_hashes,
        buffer: Vec::new(),
        write_failed: false,
    };
    // Python's end_headers override reads self.path, which is unset until
    // the request line parses: those error replies die before a byte is
    // sent, and the connection just closes.
    if raw.len() > 65536 {
        return;
    }
    if raw.is_empty() {
        return;
    }
    let line: String = raw.iter().map(|&b| b as char).collect();
    let line = line.trim_end_matches(['\r', '\n']);
    let words: Vec<&str> = line
        .split(pystr::is_space)
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return;
    }
    if words.len() >= 3 {
        let version = words[words.len() - 1];
        let parsed = version.strip_prefix("HTTP/").and_then(|v| {
            let parts: Vec<&str> = v.split('.').collect();
            if parts.len() != 2
                || parts
                    .iter()
                    .any(|p| !pystr::all_digits(p) || p.chars().count() > 10)
            {
                return None;
            }
            Some((
                pystr::parse_int(parts[0])?,
                pystr::parse_int(parts[1])?,
                v.to_string(),
            ))
        });
        let Some((major, _minor, _base)) = parsed else {
            return;
        };
        handler.request_version = version.to_string();
        if major >= 2 {
            return;
        }
    }
    if !(2..=3).contains(&words.len()) {
        return;
    }
    let (command, path) = (words[0].to_string(), words[1].to_string());
    if words.len() == 2 && command != "GET" {
        return;
    }
    handler.command = command;
    handler.path = if path.starts_with("//") {
        format!("/{}", path.trim_start_matches('/'))
    } else {
        path
    };
    if words.len() == 3 {
        let mut count = 0;
        loop {
            let mut header_line = Vec::new();
            if reader
                .by_ref()
                .take(65537)
                .read_until(b'\n', &mut header_line)
                .is_err()
            {
                return;
            }
            if header_line.len() > 65536 {
                handler.send_error(
                    431,
                    Some("Line too long"),
                    Some("got more than 65536 bytes when reading header line"),
                );
                return;
            }
            if header_line.is_empty() || header_line == b"\r\n" || header_line == b"\n" {
                break;
            }
            count += 1;
            if count > 100 {
                handler.send_error(
                    431,
                    Some("Too many headers"),
                    Some("got more than 100 headers"),
                );
                return;
            }
            let text: String = header_line.iter().map(|&b| b as char).collect();
            if let Some((name, value)) = text.split_once(':') {
                handler
                    .headers
                    .push((name.trim().to_string(), value.trim().to_string()));
            }
        }
        let hosts: Vec<&str> = handler
            .headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("host"))
            .map(|(_, v)| v.as_str())
            .collect();
        if hosts.len() > 1 || (hosts.is_empty() && handler.request_version == "HTTP/1.1") {
            handler.send_error(400, Some("Bad Request"), Some("Invalid Host header"));
            let _ = handler.stream.flush();
            return;
        }
        if let Some(&host) = hosts.first()
            && !valid_host_header(host, port)
        {
            handler.send_error(403, Some("Forbidden"), Some("Host header is not allowed"));
            let _ = handler.stream.flush();
            return;
        }
    }
    match handler.command.as_str() {
        "GET" | "HEAD" => handler.send_head(),
        "POST" if handler.path == FIND_PHOTO => handler.find_photo(&mut reader),
        other => {
            let message = format!("Unsupported method ({})", pystr::repr(other));
            handler.send_error(501, Some(&message), None);
        }
    }
    let _ = handler.stream.flush();
}
