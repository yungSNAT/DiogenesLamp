// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Socket deadlines, timeouts, the Host check and status lines.

use super::*;

pub(super) const SOCKET_READ_TIMEOUT: Duration = Duration::from_secs(10);
pub(super) const SOCKET_WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// After its first `SOCKET_WRITE_TIMEOUT`, a response must keep this average
/// rate in bytes a second: a reader taking a little at a time cannot hold
/// its thread, and a large catalogue shard still has time to arrive.
pub(super) const MIN_WRITE_RATE: u64 = 64 * 1024;

/// Reads or writes with each call bounded by what is left of one deadline,
/// so a client trickling bytes cannot hold its thread past it.
pub(super) struct Deadline<'a> {
    pub(super) stream: &'a TcpStream,
    pub(super) deadline: Instant,
}

impl Deadline<'_> {
    fn left(&self) -> std::io::Result<Duration> {
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .ok_or_else(|| std::io::ErrorKind::TimedOut.into())
    }
}

impl Read for Deadline<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.stream.set_read_timeout(Some(self.left()?))?;
        let mut stream = self.stream;
        stream.read(buf)
    }
}

impl Write for Deadline<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        // Still no longer than the old per-call limit, so a reader that
        // stops altogether is dropped as soon as before.
        self.stream
            .set_write_timeout(Some(self.left()?.min(SOCKET_WRITE_TIMEOUT)))?;
        let mut stream = self.stream;
        stream.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let mut stream = self.stream;
        stream.flush()
    }
}

/// The time a response of `len` bytes has to be written.
pub(super) fn write_allowance(len: usize) -> Duration {
    SOCKET_WRITE_TIMEOUT + Duration::from_secs(len as u64 / MIN_WRITE_RATE)
}

pub(super) fn write_by_deadline(stream: &TcpStream, data: &[u8]) -> std::io::Result<()> {
    let deadline = Instant::now() + write_allowance(data.len());
    let mut writer = Deadline { stream, deadline };
    writer.write_all(data)?;
    writer.flush()
}

pub(super) fn stream_by_deadline(
    stream: &TcpStream,
    reader: &mut impl Read,
    len: u64,
) -> std::io::Result<()> {
    let deadline = Instant::now() + write_allowance(usize::try_from(len).unwrap_or(usize::MAX));
    let mut writer = Deadline { stream, deadline };
    std::io::copy(&mut reader.take(len), &mut writer)?;
    writer.flush()
}

pub(super) fn configure_stream(stream: &TcpStream) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(SOCKET_READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SOCKET_WRITE_TIMEOUT));
}

pub(super) fn valid_host_header(value: &str, expected_port: u16) -> bool {
    let (host, port) = if let Some(rest) = value.strip_prefix('[') {
        let Some((ipv6, tail)) = rest.split_once(']') else {
            return false;
        };
        if ipv6 != "::1" {
            return false;
        }
        if tail.is_empty() {
            ("::1", None)
        } else if let Some(p) = tail.strip_prefix(':') {
            ("::1", Some(p))
        } else {
            return false;
        }
    } else if let Some((h, p)) = value.split_once(':') {
        (h, Some(p))
    } else {
        (value, None)
    };
    let host_ok = host == "127.0.0.1" || host == "::1" || host.eq_ignore_ascii_case("localhost");
    let port_ok = port.is_none_or(|p| p == expected_port.to_string());
    host_ok && port_ok
}

pub(super) fn status_text(code: u16) -> (&'static str, &'static str) {
    STATUS_TEXT
        .iter()
        .find(|(known, _, _)| *known == code)
        .map_or(("???", "???"), |(_, short, long)| (short, long))
}
