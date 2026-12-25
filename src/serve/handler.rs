// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! The request handler: SimpleHTTPRequestHandler with DiogenesLamp's overrides.

use super::*;

pub(super) struct Handler<'a> {
    pub(super) viewer: &'a Viewer,
    pub(super) data_dir: &'a Path,
    pub(super) stream: &'a TcpStream,
    pub(super) path: String,
    pub(super) command: String,
    pub(super) request_version: String,
    pub(super) headers: Vec<(String, String)>,
    pub(super) status: u16,
    pub(super) shard_etag: Option<String>,
    pub(super) shard_cache: &'a ShardCache,
    pub(super) shard_hashes: &'a AtomicUsize,
    pub(super) buffer: Vec<u8>,
    /// A failed header write leaves the socket unusable, so no body follows.
    pub(super) write_failed: bool,
}

impl Handler<'_> {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn send_response(&mut self, code: u16, message: Option<&str>) {
        self.status = code;
        if self.request_version != "HTTP/0.9" {
            let message = message.unwrap_or(status_text(code).0);
            self.buffer
                .extend(format!("HTTP/1.0 {code} {message}\r\n").bytes().map(latin1));
        }
        self.send_header("Server", SERVER_VERSION);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        self.send_header("Date", &http_date(now));
    }

    fn send_header(&mut self, key: &str, value: &str) {
        if self.request_version != "HTTP/0.9" {
            self.buffer.extend(
                format!("{key}: {value}\r\n")
                    .chars()
                    .map(|c| c as u32 as u8),
            );
        }
    }

    fn end_headers(&mut self) {
        let cache_ok = matches!(self.status, 200 | 304);
        if self.path.starts_with("/data/thumbs/") && cache_ok {
            self.send_header("Cache-Control", "public, max-age=86400");
        } else if let Some(etag) = self.shard_etag.clone().filter(|_| cache_ok) {
            self.send_header("Cache-Control", "no-cache");
            self.send_header("ETag", &etag);
        } else {
            self.send_header("Cache-Control", "no-store");
        }
        self.send_header("Content-Security-Policy", CSP);
        self.send_header("X-Content-Type-Options", "nosniff");
        if self.request_version != "HTTP/0.9" {
            self.buffer.extend_from_slice(b"\r\n");
            let data = std::mem::take(&mut self.buffer);
            self.write_failed = write_by_deadline(self.stream, &data).is_err();
        }
    }

    pub(super) fn send_error(&mut self, code: u16, message: Option<&str>, explain: Option<&str>) {
        let (short, long) = status_text(code);
        let message = message.unwrap_or(short).to_string();
        let explain = explain.unwrap_or(long).to_string();
        self.send_response(code, Some(&message));
        self.send_header("Connection", "close");
        // Every code sent here is 400 or above, so each error has a body.
        let escape = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        let content = ERROR_TEMPLATE
            .replace("%(code)d", &code.to_string())
            .replace("%(code)s", &code.to_string())
            .replace("%(message)s", &escape(&message))
            .replace("%(explain)s", &escape(&explain));
        self.send_header("Content-Type", "text/html;charset=utf-8");
        self.send_header("Content-Length", &content.len().to_string());
        self.end_headers();
        self.write_body(content.as_bytes());
    }

    fn translate_path(&self, path: &str) -> Resolved {
        let clean = unquote_path(path);
        let refused = || Resolved::Disk(self.data_dir.join(REFUSED), false);
        if clean.contains('\0') {
            return refused();
        }
        if clean.starts_with("/data/") {
            let Some(joined) = data_target(self.data_dir, path) else {
                return refused();
            };
            let candidate = pyerr::resolve(&joined);
            if candidate.starts_with(pyerr::resolve(self.data_dir)) {
                return Resolved::Disk(candidate, false);
            }
            return refused();
        }
        let (words, trailing) = kept_words(path);
        match self.viewer {
            Viewer::Dir(dir) => {
                let mut target = dir.clone();
                for word in &words {
                    target.push(word);
                }
                Resolved::Disk(target, trailing)
            }
            Viewer::Embedded => Resolved::Embedded(words, trailing),
        }
    }

    fn write_body(&mut self, body: &[u8]) {
        if self.command != "HEAD" && !self.write_failed {
            let _ = write_by_deadline(self.stream, body);
        }
    }

    fn own_origin(&self, origin: &str) -> bool {
        self.header("Host")
            .is_some_and(|host| origin.strip_prefix("http://") == Some(host))
    }

    fn own_referer(&self, referer: &str) -> bool {
        self.header("Host").is_some_and(|host| {
            referer
                .strip_prefix("http://")
                .and_then(|rest| rest.strip_prefix(host))
                .is_some_and(|tail| tail.is_empty() || tail.starts_with(['/', '?', '#']))
        })
    }

    fn cross_site_data_request(&self) -> bool {
        let mut origins = 0usize;
        let mut referers = 0usize;
        for (key, value) in &self.headers {
            let value = value.trim();
            if key.eq_ignore_ascii_case("Sec-Fetch-Site")
                && !matches!(value.to_ascii_lowercase().as_str(), "same-origin" | "none")
            {
                return true;
            }
            if key.eq_ignore_ascii_case("Origin") {
                origins += 1;
                if origins > 1 || !self.own_origin(value) {
                    return true;
                }
            }
            if key.eq_ignore_ascii_case("Referer") {
                referers += 1;
                if referers > 1 || !self.own_referer(value) {
                    return true;
                }
            }
        }
        false
    }

    fn shard_etag_for(
        &self,
        shard: PathBuf,
        file: &mut std::fs::File,
        len: u64,
        modified: SystemTime,
    ) -> Option<String> {
        let cached = self
            .shard_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&shard)
            .filter(|tag| tag.len == len && tag.modified == modified)
            .map(|tag| tag.etag.clone());
        if let Some(etag) = cached {
            return Some(etag);
        }
        let (etag, hashed) = hash_shard(file).ok()?;
        file.rewind().ok()?;
        self.shard_hashes.fetch_add(1, Ordering::Relaxed);
        let unchanged = hashed == len
            && file
                .metadata()
                .is_ok_and(|m| m.len() == len && m.modified().ok() == Some(modified));
        if unchanged {
            let mut cache = self
                .shard_cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if cache.get(&shard).is_none_or(|old| old.modified <= modified) {
                cache.insert(
                    shard,
                    ShardTag {
                        len,
                        modified,
                        etag: etag.clone(),
                    },
                );
            }
        }
        Some(etag)
    }

    /// `POST /find-photo`. Any page open in the browser can reach this
    /// server, so only the viewer's own origin may ask, and every header is
    /// checked before a byte of the image is read. The image, bounded by the
    /// request deadline and `MAX_IMAGE_BYTES`, stays in memory.
    pub(super) fn find_photo(&mut self, body: &mut impl Read) {
        // `handle` has already refused a Host that is not this server's.
        let own_page = self.header("Origin").is_some_and(|o| self.own_origin(o));
        let media = self
            .header("Content-Type")
            .and_then(|t| t.split(';').next());
        let image_type =
            media.is_some_and(|t| PHOTO_TYPES.contains(&t.trim().to_ascii_lowercase().as_str()));
        let length = self
            .header("Content-Length")
            .and_then(|n| n.parse::<u64>().ok());
        let length = match length {
            _ if !own_page => return self.send_error(403, None, None),
            _ if !image_type => return self.send_error(415, None, None),
            None => return self.send_error(411, None, None),
            Some(n) if n > crate::http::MAX_IMAGE_BYTES => return self.send_error(413, None, None),
            Some(n) => n,
        };
        let mut image = Vec::new();
        if body.take(length).read_to_end(&mut image).is_err() || image.len() as u64 != length {
            return;
        }
        match crate::maintenance::find_photo_bytes(self.data_dir, image, PHOTO_MATCHES) {
            Ok(report) => {
                let json = crate::pyjson::dumps(&report.into(), crate::pyjson::Style::Compact);
                self.send_response(200, None);
                self.send_header("Content-Type", "application/json");
                self.send_header("Content-Length", &json.len().to_string());
                self.end_headers();
                self.write_body(json.as_bytes());
            }
            Err(e) => {
                let reason = e.to_string();
                if reason.starts_with("cannot fingerprint ") {
                    self.send_error(400, Some(&reason.replace(['\r', '\n'], " ")), None);
                } else {
                    self.send_error(500, Some("cannot read the catalogue"), None);
                }
            }
        }
    }

    /// DiogenesLamp's override: shards are served with a cached content ETag.
    pub(super) fn send_head(&mut self) {
        self.shard_etag = None;
        let request_path = unquote_path(&self.path);
        if request_path.starts_with("/data/") && self.cross_site_data_request() {
            self.send_error(
                403,
                Some("Forbidden"),
                Some("Cross-site data request is not allowed"),
            );
            return;
        }
        if request_path.starts_with("/data/catalog/")
            && request_path.ends_with(".json")
            && let Resolved::Disk(target, _) = self.translate_path(&self.path)
        {
            let shard = pyerr::resolve(&target);
            if shard.starts_with(pyerr::resolve(&self.data_dir.join("catalog")))
                && std::fs::metadata(&shard).is_ok_and(|m| m.is_file())
                && let Ok(mut file) = std::fs::File::open(&shard)
                && let Ok(meta) = file.metadata()
                && let Ok(modified) = meta.modified()
            {
                let len = meta.len();
                if let Some(etag) = self.shard_etag_for(shard, &mut file, len, modified) {
                    self.shard_etag = Some(etag.clone());
                    let validators = self.header("If-None-Match").unwrap_or("").to_string();
                    let matched = validators.split(',').any(|v| {
                        let v = pystr::strip(v);
                        let v = v.strip_prefix("W/").unwrap_or(v);
                        v == "*" || v == etag
                    });
                    if matched {
                        self.send_response(304, None);
                        self.end_headers();
                        return;
                    }
                    self.send_response(200, None);
                    self.send_header("Content-Type", "application/json");
                    self.send_header("Content-Length", &len.to_string());
                    self.end_headers();
                    if self.command != "HEAD" && !self.write_failed {
                        let _ = stream_by_deadline(self.stream, &mut file, len);
                    }
                    return;
                }
            }
        }
        self.simple_send_head();
    }

    /// `SimpleHTTPRequestHandler.send_head`.
    fn simple_send_head(&mut self) {
        let path = self.path.clone();
        let resolved = self.translate_path(&path);
        let is_dir = match &resolved {
            Resolved::Disk(p, _) => p.is_dir(),
            Resolved::Embedded(words, _) => words.is_empty(),
        };
        let mut resolved = resolved;
        if is_dir {
            let Ok(parts) = pyurl::urlsplit(&self.path) else {
                return;
            };
            if !(parts.path.ends_with('/')
                || parts.path.ends_with("%2f")
                || parts.path.ends_with("%2F"))
            {
                self.send_response(301, None);
                let location = pyurl::urlunsplit(
                    &parts.scheme,
                    parts.netloc_str(),
                    &format!("{}/", parts.path),
                    parts.query_str(),
                    parts.fragment.as_deref().unwrap_or(""),
                );
                self.send_header("Location", &location);
                self.send_header("Content-Length", "0");
                self.end_headers();
                return;
            }
            let index = match &resolved {
                Resolved::Disk(p, _) => ["index.html", "index.htm"]
                    .iter()
                    .map(|n| p.join(n))
                    .find(|p| p.is_file())
                    .map(|p| Resolved::Disk(p, false)),
                Resolved::Embedded(..) => viewer::get("index.html")
                    .map(|_| Resolved::Embedded(vec!["index.html".into()], false)),
            };
            match index {
                Some(index) => resolved = index,
                None => {
                    self.send_error(404, Some("No permission to list directory"), None);
                    return;
                }
            }
        }
        let display = resolved.display();
        let ctype = guess_type(&display);
        if display.ends_with('/') {
            self.send_error(404, Some("File not found"), None);
            return;
        }
        match resolved {
            Resolved::Embedded(words, _) => {
                let data = (words.len() == 1).then(|| viewer::get(&words[0])).flatten();
                let Some(data) = data else {
                    self.send_error(404, Some("File not found"), None);
                    return;
                };
                self.send_response(200, None);
                self.send_header("Content-type", ctype);
                self.send_header("Content-Length", &data.len().to_string());
                self.end_headers();
                self.write_body(data);
            }
            Resolved::Disk(path, _) => {
                // Python cannot open a directory; Rust can on Unix.
                let opened = (!path.is_dir())
                    .then(|| std::fs::File::open(&path).ok())
                    .flatten();
                let Some(mut file) = opened else {
                    self.send_error(404, Some("File not found"), None);
                    return;
                };
                let meta = file.metadata().ok();
                let mtime = meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs() as i64);
                if self.header("If-Modified-Since").is_some()
                    && self.header("If-None-Match").is_none()
                    && let Some(ims) = self.header("If-Modified-Since").and_then(parse_http_date)
                    && mtime <= ims
                {
                    self.send_response(304, None);
                    self.end_headers();
                    return;
                }
                let mut data = Vec::new();
                if file.read_to_end(&mut data).is_err() {
                    return;
                }
                self.send_response(200, None);
                self.send_header("Content-type", ctype);
                self.send_header(
                    "Content-Length",
                    &meta.map_or(data.len() as u64, |m| m.len()).to_string(),
                );
                self.send_header("Last-Modified", &http_date(mtime));
                self.end_headers();
                self.write_body(&data);
            }
        }
    }
}

struct HashWriter(Sha256);

impl Write for HashWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(super) fn hash_shard(reader: &mut impl Read) -> std::io::Result<(String, u64)> {
    let mut sink = HashWriter(Sha256::new());
    let hashed = std::io::copy(reader, &mut sink)?;
    sink.flush()?;
    let digest = sink.0.finalize();
    Ok((
        format!(
            "\"{}\"",
            digest
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        ),
        hashed,
    ))
}
