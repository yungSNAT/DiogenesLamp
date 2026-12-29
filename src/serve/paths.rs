// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! HTTP dates, content types and request paths mapped to files.

use super::*;

/// `email.utils.formatdate(timestamp, usegmt=True)`.
pub fn http_date(timestamp: i64) -> String {
    let days = timestamp.div_euclid(86_400);
    let secs = timestamp.rem_euclid(86_400);
    let date = crate::isodate::Date {
        ordinal: days + 719_163,
    };
    let (y, m, d) = date.ymd();
    let weekday = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
        [(date.ordinal - 1).rem_euclid(7) as usize];
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][(m - 1) as usize];
    format!(
        "{weekday}, {d:02} {month} {y:04} {:02}:{:02}:{:02} GMT",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

/// `email.utils.parsedate_to_datetime`, kept to a UTC timestamp; None for
/// dates Python ignores or would not compare (non-UTC offsets). Where RFC 9110
/// section 5.6.7 differs, Python wins: a leap second is ignored, and a 2-digit
/// year of 69 to 99 is 19xx and 00 to 68 is 20xx, not the RFC's 50-year rule.
pub(super) fn parse_http_date(text: &str) -> Option<i64> {
    let mut words: Vec<&str> = text.split_whitespace().collect();
    if words
        .first()
        .is_some_and(|w| w.ends_with(',') || w.len() == 3 && w.chars().all(char::is_alphabetic))
    {
        words.remove(0);
    }
    // An RFC 850 date: `06-Nov-94 08:49:37 GMT`.
    if words.len() == 3 && words[0].split('-').count() == 3 {
        let date = words[0];
        words.splice(0..1, date.split('-'));
    }
    if words.len() < 4 {
        return None;
    }
    let (day, month) = if words[0].chars().all(|c| c.is_ascii_digit()) {
        (words[0], words[1])
    } else {
        (words[1], words[0])
    };
    // An asctime date puts the year after the time: `Nov  6 08:49:37 1994`.
    let (year, time) = if words[2].contains(':') {
        (words[3], words[2])
    } else {
        (words[2], words[3])
    };
    let month = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ]
    .iter()
    .position(|m| month.to_lowercase().starts_with(m))?
        + 1;
    let day: i64 = day.parse().ok()?;
    let mut year: i64 = year.parse().ok()?;
    if year < 100 {
        year += if year > 68 { 1900 } else { 2000 };
    }
    let time: Vec<i64> = time.split(':').map(|p| p.parse().unwrap_or(-1)).collect();
    let (h, mi, s) = match time.as_slice() {
        [h, m] => (*h, *m, 0),
        [h, m, s] => (*h, *m, *s),
        _ => return None,
    };
    // Python's datetime refuses a leap second, which RFC 9110 allows.
    if !(0..24).contains(&h) || !(0..60).contains(&mi) || !(0..60).contains(&s) {
        return None;
    }
    match words.get(4).map(|z| z.to_uppercase()) {
        None => {}
        Some(z) if matches!(z.as_str(), "GMT" | "UT" | "UTC" | "Z" | "+0000" | "-0000") => {}
        Some(_) => return None,
    }
    let date = crate::isodate::Date::from_ymd(year, month as i64, day)?;
    Some((date.ordinal - 719_163) * 86_400 + h * 3600 + mi * 60 + s)
}

/// The Content-Type of a file lamp writes or embeds, by its extension. As in
/// Python's `splitext`, either slash ends a directory and leading dots are
/// part of the name, so `..json` has no extension.
pub(super) fn guess_type(path: &str) -> &'static str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    let ext = name
        .trim_start_matches('.')
        .rsplit_once('.')
        .map(|(_, e)| e);
    match ext.map(str::to_ascii_lowercase).as_deref() {
        Some("html" | "htm") => "text/html",
        Some("css") => "text/css",
        Some("js") => "text/javascript",
        Some("json") => "application/json",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("zip") => "application/zip",
        _ => "application/octet-stream",
    }
}

/// `posixpath.normpath`.
pub(super) fn posix_normpath(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let initial = if path.starts_with("//") && !path.starts_with("///") {
        2
    } else {
        usize::from(path.starts_with('/'))
    };
    let mut parts: Vec<&str> = Vec::new();
    for comp in path.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        if comp != ".." || (initial == 0 && parts.is_empty()) || parts.last() == Some(&"..") {
            parts.push(comp);
        } else if !parts.is_empty() {
            parts.pop();
        }
    }
    let joined = format!("{}{}", "/".repeat(initial), parts.join("/"));
    if joined.is_empty() {
        ".".into()
    } else {
        joined
    }
}

/// Strip query and fragment components and percent-decode a request path.
pub(super) fn unquote_path(path: &str) -> String {
    pyurl::unquote(
        path.split('?')
            .next()
            .unwrap_or("")
            .split('#')
            .next()
            .unwrap_or(""),
    )
}

/// Build a path under `data_dir` from a `/data/` request without joining
/// attacker-controlled roots, drives, backslashes or escaping `..` segments.
pub(crate) fn data_target(data_dir: &Path, path: &str) -> Option<PathBuf> {
    let clean = unquote_path(path);
    let relative = clean.strip_prefix("/data/")?;
    if relative.starts_with('/') || relative.contains(['\\', ':', '\0']) {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for comp in relative.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        if comp == ".." {
            parts.pop()?;
        } else {
            parts.push(comp);
        }
    }
    let mut target = data_dir.to_path_buf();
    for part in parts {
        target.push(part);
    }
    Some(target)
}

/// The words `translate_path` keeps: no drive, separator, `.` or `..`.
pub(super) fn kept_words(path: &str) -> (Vec<String>, bool) {
    let path = path.split('#').next().unwrap_or("");
    let path = path.split('?').next().unwrap_or("");
    let path = pyurl::unquote(path);
    let trailing = path.ends_with('/');
    let normal = posix_normpath(&path);
    let words = normal
        .split('/')
        .filter(|w| !w.is_empty())
        .filter(|w| {
            let has_dir = if cfg!(windows) {
                w.contains('\\') || w.contains(':')
            } else {
                false
            };
            !has_dir && *w != "." && *w != ".."
        })
        .map(str::to_string)
        .collect();
    (words, trailing)
}

/// A resolved request target.
#[derive(Clone, Debug)]
pub(super) enum Resolved {
    Disk(PathBuf, bool),
    Embedded(Vec<String>, bool),
}

impl Resolved {
    pub(super) fn display(&self) -> String {
        match self {
            Resolved::Disk(path, trailing) => {
                let mut s = pyerr::path_str(path);
                if *trailing {
                    s.push('/');
                }
                s
            }
            Resolved::Embedded(words, trailing) => {
                let mut s = words.join("/");
                if *trailing {
                    s.push('/');
                }
                s
            }
        }
    }
}
