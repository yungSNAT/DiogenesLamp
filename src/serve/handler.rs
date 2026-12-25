// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! The request handler: SimpleHTTPRequestHandler with DiogenesLamp's overrides.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::*;

const ETAG_CACHE_LIMIT: usize = 2048;
/// Skip caching small shards so same-size edits preserving mtime re-hash content.
const ETAG_CACHE_MIN_BYTES: u64 = 64 * 1024;

#[derive(Clone, Eq, PartialEq)]
struct FileStamp {
    len: u64,
    modified: SystemTime,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    ctime: i64,
    #[cfg(unix)]
    ctime_nsec: i64,
}

fn file_stamp(meta: &std::fs::Metadata) -> Option<FileStamp> {
    file_stamp_min(meta, ETAG_CACHE_MIN_BYTES)
}

fn file_stamp_min(meta: &std::fs::Metadata, min_bytes: u64) -> Option<FileStamp> {
    if meta.len() < min_bytes {
        return None;
    }
    let modified = meta.modified().ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(FileStamp {
            len: meta.len(),
            modified,
            dev: meta.dev(),
            ino: meta.ino(),
            ctime: meta.ctime(),
            ctime_nsec: meta.ctime_nsec(),
        })
    }
    #[cfg(not(unix))]
    Some(FileStamp {
        len: meta.len(),
        modified,
    })
}

type EtagCache = HashMap<PathBuf, (FileStamp, String)>;

fn etag_cache() -> &'static Mutex<EtagCache> {
    static CACHE: OnceLock<Mutex<EtagCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached_etag(path: &Path, stamp: &FileStamp) -> Option<String> {
    let cache = etag_cache().lock().ok()?;
    cache
        .get(path)
        .filter(|(saved, _)| saved == stamp)
        .map(|(_, etag)| etag.clone())
}

fn store_etag_in(cache: &mut EtagCache, path: &Path, stamp: FileStamp, etag: String, limit: usize) {
    if cache.len() >= limit && !cache.contains_key(path) {
        cache.clear();
    }
    cache.insert(path.to_path_buf(), (stamp, etag));
}

fn store_etag(path: &Path, stamp: FileStamp, etag: String) {
    if let Ok(mut cache) = etag_cache().lock() {
        store_etag_in(&mut cache, path, stamp, etag, ETAG_CACHE_LIMIT);
    }
}

fn quoted_sha256_etag(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut buf = [0u8; 66];
    buf[0] = b'"';
    for (i, &b) in digest.iter().enumerate() {
        buf[1 + i * 2] = HEX[usize::from(b >> 4)];
        buf[2 + i * 2] = HEX[usize::from(b & 0x0f)];
    }
    buf[65] = b'"';
    std::str::from_utf8(&buf)
        .map(str::to_owned)
        .unwrap_or_default()
}

fn etag_matches(validators: &str, etag: &str) -> bool {
    validators.split(',').any(|v| {
        let v = pystr::strip(v);
        let v = v.strip_prefix("W/").unwrap_or(v);
        v == "*" || v == etag
    })
}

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
        let clean = pyurl::unquote(
            path.split('?')
                .next()
                .unwrap_or("")
                .split('#')
                .next()
                .unwrap_or(""),
        );
        let refused = || Resolved::Disk(self.data_dir.join(REFUSED), false);
        if clean.contains('\0') {
            return refused();
        }
        if let Some(relative) = clean.strip_prefix("/data/") {
            let candidate = pyerr::resolve(&self.data_dir.join(relative));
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

    /// `POST /find-photo`. Any page open in the browser can reach this
    /// server, so only the viewer's own origin may ask, and every header is
    /// checked before a byte of the image is read. The image, bounded by the
    /// request deadline and `MAX_IMAGE_BYTES`, stays in memory.
    pub(super) fn find_photo(&mut self, body: &mut impl Read) {
        // `handle` has already refused a Host that is not this server's.
        let own_page = self.header("Host").is_some_and(|host| {
            self.header("Origin")
                .and_then(|o| o.strip_prefix("http://"))
                == Some(host)
        });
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

    /// DiogenesLamp's override: shards are served with a content ETag.
    pub(super) fn send_head(&mut self) {
        self.shard_etag = None;
        let request_path = pyurl::unquote(self.path.split('?').next().unwrap_or(""));
        if request_path.starts_with("/data/catalog/")
            && request_path.ends_with(".json")
            && let Resolved::Disk(target, _) = self.translate_path(&self.path)
        {
            let shard = pyerr::resolve(&target);
            if shard.starts_with(pyerr::resolve(&self.data_dir.join("catalog")))
                && self.try_serve_shard(&shard)
            {
                return;
            }
        }
        self.simple_send_head();
    }

    fn try_serve_shard(&mut self, shard: &Path) -> bool {
        let stamp = std::fs::metadata(shard).ok().and_then(|m| file_stamp(&m));
        let hit = stamp.as_ref().and_then(|s| cached_etag(shard, s));
        let validators = self.header("If-None-Match").unwrap_or("").to_string();
        if let Some(etag) = &hit
            && etag_matches(&validators, etag)
        {
            self.shard_etag = Some(etag.clone());
            self.send_response(304, None);
            self.end_headers();
            return true;
        }
        let Ok(body) = std::fs::read(shard) else {
            return false;
        };
        let stamp_after = std::fs::metadata(shard).ok().and_then(|m| file_stamp(&m));
        let stable = stamp.is_some()
            && stamp_after == stamp
            && stamp.as_ref().is_some_and(|s| s.len == body.len() as u64);
        let etag = match (hit, stable) {
            (Some(etag), true) => etag,
            _ => {
                let etag = quoted_sha256_etag(&body);
                if stable && let Some(s) = stamp {
                    store_etag(shard, s, etag.clone());
                }
                etag
            }
        };
        self.shard_etag = Some(etag.clone());
        if etag_matches(&validators, &etag) {
            self.send_response(304, None);
            self.end_headers();
            return true;
        }
        self.send_response(200, None);
        self.send_header("Content-Type", "application/json");
        self.send_header("Content-Length", &body.len().to_string());
        self.end_headers();
        self.write_body(&body);
        true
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_sha256_etag_matches_digest_and_cache_bounds_entries() {
        assert_eq!(
            quoted_sha256_etag(b""),
            "\"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\""
        );
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("big.json");
        std::fs::write(&path, vec![b'a'; 64 * 1024]).unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        assert!(file_stamp_min(&meta, 64 * 1024 + 1).is_none());
        let stamp = file_stamp(&meta).unwrap();
        let mut cache = EtagCache::new();
        let p1 = PathBuf::from("one.json");
        let p2 = PathBuf::from("two.json");
        let p3 = PathBuf::from("three.json");
        store_etag_in(&mut cache, &p1, stamp.clone(), "\"1\"".into(), 2);
        store_etag_in(&mut cache, &p2, stamp.clone(), "\"2\"".into(), 2);
        store_etag_in(&mut cache, &p1, stamp.clone(), "\"1b\"".into(), 2);
        assert_eq!(cache.len(), 2);
        store_etag_in(&mut cache, &p3, stamp, "\"3\"".into(), 2);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.get(&p3).map(|(_, e)| e.as_str()), Some("\"3\""));
    }

    #[test]
    fn large_shard_uses_etag_cache_and_invalidates_on_size_or_mtime_change() {
        let tmp = tempfile::tempdir().unwrap();
        let catalog = tmp.path().join("catalog");
        std::fs::create_dir_all(&catalog).unwrap();
        let shard = catalog.join("large.json");
        let body_a = vec![b'x'; 70 * 1024];
        std::fs::write(&shard, &body_a).unwrap();
        let server = make_server(Viewer::Embedded, tmp.path(), 0).unwrap();
        let port = server.port();
        let stop = server.shutdown_handle();
        let handle = std::thread::spawn(move || server.serve_forever());
        let send = |headers: &[(&str, &str)]| {
            use std::fmt::Write as _;
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let mut req =
                format!("GET /data/catalog/large.json HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n");
            for (k, v) in headers {
                let _ = write!(req, "{k}: {v}\r\n");
            }
            req.push_str("\r\n");
            s.write_all(req.as_bytes()).unwrap();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).unwrap();
            String::from_utf8_lossy(&buf).into_owned()
        };
        let first = send(&[]);
        assert!(first.starts_with("HTTP/1.0 200 OK"));
        let etag_a = quoted_sha256_etag(&body_a);
        assert!(first.contains(&format!("ETag: {etag_a}")));
        let hit_304 = send(&[("If-None-Match", &etag_a)]);
        assert!(hit_304.starts_with("HTTP/1.0 304 Not Modified"));
        let hit_200 = send(&[("If-None-Match", "\"other\"")]);
        assert!(hit_200.starts_with("HTTP/1.0 200 OK"));
        assert!(hit_200.contains(&format!("ETag: {etag_a}")));
        // Size change invalidates cache.
        let body_b = vec![b'y'; 71 * 1024];
        std::fs::write(&shard, &body_b).unwrap();
        let etag_b = quoted_sha256_etag(&body_b);
        let after_size = send(&[("If-None-Match", &etag_a)]);
        assert!(after_size.starts_with("HTTP/1.0 200 OK"));
        assert!(after_size.contains(&format!("ETag: {etag_b}")));
        // Same-size overwrite with distinct mtime invalidates cache.
        let body_c = vec![b'z'; 71 * 1024];
        let old_mtime = std::fs::metadata(&shard).unwrap().modified().unwrap();
        std::fs::write(&shard, &body_c).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&shard)
            .unwrap()
            .set_modified(old_mtime + Duration::from_secs(2))
            .unwrap();
        let etag_c = quoted_sha256_etag(&body_c);
        let after_mtime = send(&[("If-None-Match", &etag_b)]);
        assert!(after_mtime.starts_with("HTTP/1.0 200 OK"));
        assert!(after_mtime.contains(&format!("ETag: {etag_c}")));
        stop.store(true, Ordering::SeqCst);
        let _ = handle.join();
    }
}
