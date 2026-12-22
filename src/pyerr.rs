//! Python's error texts and file conventions: `str(OSError)`, codec errors,
//! `Path.read_text` newline handling, `pathlib` path strings and `resolve()`.

use std::io;
use std::path::{Component, Path, PathBuf};

use crate::pystr::repr;

mod decode;
pub use decode::{DecodeFailure, decode_error, decode_json_bytes, decode_utf8, decode_utf16};

/// Which Python call raised the error decides its text on Windows: `open()`
/// goes through the C runtime and reports errno values, while `os.stat`,
/// `os.replace`, `os.mkdir` and friends report Windows error codes.
#[derive(Clone, Copy, PartialEq)]
pub enum Call {
    Open,
    Os,
}

pub(crate) fn errno_text(errno: i32) -> &'static str {
    match errno {
        1 => "Operation not permitted",
        2 => "No such file or directory",
        5 => "Input/output error",
        // The `cfg!(windows)` arms are the Windows C runtime's texts
        // (UCRT misc/syserr.cpp) where they differ from or are missing here.
        7 if cfg!(windows) => "Arg list too long",
        8 if cfg!(windows) => "Exec format error",
        9 => "Bad file descriptor",
        10 if cfg!(windows) => "No child processes",
        11 if cfg!(windows) => "Resource temporarily unavailable",
        12 if cfg!(windows) => "Not enough space",
        13 => "Permission denied",
        16 => "Device or resource busy",
        17 => "File exists",
        18 if cfg!(windows) => "Improper link",
        20 => "Not a directory",
        21 => "Is a directory",
        22 => "Invalid argument",
        24 => "Too many open files",
        27 => "File too large",
        28 => "No space left on device",
        30 => "Read-only file system",
        32 => "Broken pipe",
        36 => "File name too long",
        39 => "Directory not empty",
        40 => "Too many levels of symbolic links",
        41 if cfg!(windows) => "Directory not empty",
        42 if cfg!(windows) => "Illegal byte sequence",
        _ => "Unknown error",
    }
}

#[cfg(windows)]
fn windows_errno(code: i32) -> i32 {
    // The C runtime's _dosmaperr table, for the codes open() can meet.
    match code {
        2 | 3 | 15 | 18 | 53 | 161 => 2,
        5 | 19 | 32 | 33 | 65 | 82 | 108 | 132 | 267 => 13,
        4 => 24,
        6 => 9,
        80 | 183 => 17,
        112 => 28,
        145 => 41,
        _ => 22,
    }
}

/// The errno the C runtime's _dosmaperr sets for a Windows error code: its
/// table in UCRT misc/errno.cpp, then 19 to 36 as EACCES, 188 to 202 as
/// ENOEXEC, and EINVAL for the rest.
#[cfg(windows)]
pub(crate) fn crt_errno(code: i32) -> i32 {
    match code {
        2 | 3 | 15 | 18 | 53 | 67 | 161 | 206 => 2,
        4 => 24,
        5 | 16 | 19..=36 | 65 | 82 | 83 | 108 | 132 | 158 | 167 => 13,
        6 | 114 | 130 => 9,
        7..=9 | 1816 => 12,
        10 => 7,
        11 | 188..=202 => 8,
        17 => 18,
        80 | 183 => 17,
        89 | 164 | 215 => 11,
        109 => 32,
        112 => 28,
        128 | 129 => 10,
        145 => 41,
        1113 => 42,
        _ => 22,
    }
}

#[cfg(windows)]
fn windows_message(code: i32) -> String {
    let full = io::Error::from_raw_os_error(code).to_string();
    let text = full
        .rsplit_once(" (os error ")
        .map_or(full.as_str(), |(head, _)| head);
    text.trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string()
}

/// The `[Errno n] text` part, or None for an error without an OS code.
fn prefix(err: &io::Error, call: Call) -> Option<String> {
    let code = err.raw_os_error()?;
    #[cfg(windows)]
    {
        if call == Call::Open {
            let errno = windows_errno(code);
            return Some(format!("[Errno {errno}] {}", errno_text(errno)));
        }
        Some(format!("[WinError {code}] {}", windows_message(code)))
    }
    #[cfg(not(windows))]
    {
        // Python prints the C library's own strerror text, which differs
        // between glibc and musl, so take the system's rather than a table's.
        let _ = call;
        let full = err.to_string();
        let text = full
            .rsplit_once(" (os error ")
            .map_or(full.as_str(), |(head, _)| head);
        Some(format!("[Errno {code}] {text}"))
    }
}

/// `str(OSError)` with one filename.
pub fn os_error(err: &io::Error, call: Call, path: &Path) -> String {
    match prefix(err, call) {
        Some(prefix) => format!("{prefix}: {}", repr(&path_str(path))),
        None => err.to_string(),
    }
}

/// `str(OSError)` with two filenames, as `os.replace` raises.
pub fn os_error2(err: &io::Error, call: Call, src: &Path, dst: &Path) -> String {
    match prefix(err, call) {
        Some(prefix) => format!(
            "{prefix}: {} -> {}",
            repr(&path_str(src)),
            repr(&path_str(dst))
        ),
        None => err.to_string(),
    }
}

/// The error Python's `open()` gives for a directory.
pub fn directory_open_error(path: &Path) -> String {
    let errno = if cfg!(windows) { 13 } else { 21 };
    format!(
        "[Errno {errno}] {}: {}",
        errno_text(errno),
        repr(&path_str(path))
    )
}

/// Universal-newline translation, as text-mode reads apply.
pub fn universal_newlines(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_string();
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Text-mode write translation: `\n` becomes the platform line separator.
pub fn native_newlines(text: &str) -> String {
    text.replace('\n', if cfg!(windows) { "\r\n" } else { "\n" })
}

/// A failed read: Python's error text, and whether it was FileNotFoundError.
#[derive(Debug, Clone)]
pub struct ReadFail {
    pub not_found: bool,
    pub message: String,
}

impl From<ReadFail> for String {
    fn from(fail: ReadFail) -> String {
        fail.message
    }
}

/// `path.read_text(encoding="utf-8")`, with Python's error text.
pub fn read_text(path: &Path) -> Result<String, ReadFail> {
    let data = read_bytes(path)?;
    decode_utf8(&data)
        .map(|text| universal_newlines(&text))
        .map_err(|f| ReadFail {
            not_found: false,
            message: f.message,
        })
}

/// `path.read_bytes()`, with Python's error text.
pub fn read_bytes(path: &Path) -> Result<Vec<u8>, ReadFail> {
    if path.is_dir() {
        return Err(ReadFail {
            not_found: false,
            message: directory_open_error(path),
        });
    }
    std::fs::read(path).map_err(|e| ReadFail {
        not_found: e.kind() == io::ErrorKind::NotFound,
        message: os_error(&e, Call::Open, path),
    })
}

/// `path.mkdir(parents=True, exist_ok=True)`, with Python's error text.
pub fn mkdir_parents(path: &Path) -> Result<(), String> {
    match std::fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let parent = path
                .parent()
                .filter(|p| *p != path && !p.as_os_str().is_empty());
            match parent {
                Some(parent) => {
                    mkdir_parents(parent)?;
                    match std::fs::create_dir(path) {
                        Ok(()) => Ok(()),
                        Err(e) if path.is_dir() && e.kind() == io::ErrorKind::AlreadyExists => {
                            Ok(())
                        }
                        Err(e) => Err(os_error(&e, Call::Os, path)),
                    }
                }
                None => Err(os_error(&e, Call::Os, path)),
            }
        }
        Err(_) if path.is_dir() => Ok(()),
        Err(e) => Err(os_error(&e, Call::Os, path)),
    }
}

/// `str(path)`: Rust keeps the separators it was given, so a path that came
/// from the command line keeps them too; pathlib has normalised those already.
pub fn path_str(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `str(Path(text))`: separators normalised, `.` parts and trailing
/// separators dropped, as pathlib does on this platform.
pub fn pathlib_normalise(text: &str) -> String {
    if text.is_empty() {
        return ".".into();
    }
    if cfg!(windows) {
        windows_pathlib(text)
    } else {
        posix_pathlib(text)
    }
}

/// `str(PureWindowsPath(text))` for non-empty text.
fn windows_pathlib(text: &str) -> String {
    let text = text.replace('/', "\\");
    let (drive, rest) = split_windows_drive(&text);
    // pathlib gives a whole UNC drive a root: \\server\share is \\server\share\.
    let drive_parts: Vec<&str> = drive.split('\\').collect();
    let unc_root = !drive.ends_with('\\')
        && match drive_parts.len() {
            4 => !["", "?", ".", "?."].contains(&drive_parts[2]),
            n => n == 6,
        };
    let parts: Vec<&str> = rest
        .split('\\')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let mut out = drive.to_string();
    if unc_root || rest.starts_with('\\') {
        out.push('\\');
    }
    // A relative path whose first part reads as a drive keeps a `.` before it.
    if out.is_empty()
        && parts
            .first()
            .is_some_and(|p| !split_windows_drive(p).0.is_empty())
    {
        out.push_str(".\\");
    }
    out.push_str(&parts.join("\\"));
    if out.is_empty() { ".".into() } else { out }
}

/// `str(PurePosixPath(text))` for non-empty text.
fn posix_pathlib(text: &str) -> String {
    let leading = if text.starts_with("//") && !text.starts_with("///") {
        "//"
    } else if text.starts_with('/') {
        "/"
    } else {
        ""
    };
    let parts: Vec<&str> = text
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let out = format!("{leading}{}", parts.join("/"));
    if out.is_empty() { ".".into() } else { out }
}

/// The drive `ntpath.splitroot` finds in text with `\` separators, and the rest.
fn split_windows_drive(text: &str) -> (&str, &str) {
    if text.starts_with("\\\\") {
        // UNC and device drives (\\server\share, \\?\UNC\server\share,
        // \\.\device) run to the separator after the next one, or to the end.
        let unc = text
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("\\\\?\\UNC\\"));
        let start = if unc { 8 } else { 2 };
        let end = text[start..]
            .find('\\')
            .map(|at| start + at + 1)
            .and_then(|share| text[share..].find('\\').map(|at| share + at))
            .unwrap_or(text.len());
        return text.split_at(end);
    }
    // Any first character before a colon, as in X:\ or 1:.
    let mut chars = text.char_indices();
    match (chars.next(), chars.next()) {
        (Some((_, first)), Some((colon, ':'))) if first != '\\' => text.split_at(colon + 1),
        _ => ("", text),
    }
}

/// `base / "a/b"`: each part joined with the platform separator.
pub fn join_rel(base: &Path, relative: &str) -> PathBuf {
    let mut path = base.to_path_buf();
    for part in relative.split('/') {
        if !part.is_empty() && part != "." {
            path.push(part);
        }
    }
    path
}

/// `os.path.normpath` on an absolute path.
pub fn normpath(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                let at_root = matches!(
                    out.components().next_back(),
                    None | Some(Component::RootDir | Component::Prefix(_))
                );
                if !at_root {
                    out.pop();
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

#[cfg(windows)]
fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[1] == b':' {
            return PathBuf::from(rest);
        }
    }
    path
}

/// `Path.resolve()` (non-strict `os.path.realpath`).
pub fn resolve(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let path = normpath(&absolute(path));
        if let Ok(found) = std::fs::canonicalize(&path) {
            return strip_verbatim(found);
        }
        // Resolve the deepest existing ancestor and keep the missing tail.
        let mut tail = Vec::new();
        let mut head = path.clone();
        loop {
            if let Ok(found) = std::fs::canonicalize(&head) {
                let mut out = strip_verbatim(found);
                for part in tail.iter().rev() {
                    out.push(part);
                }
                return out;
            }
            match (head.file_name().map(|n| n.to_os_string()), head.parent()) {
                (Some(name), Some(parent)) => {
                    tail.push(name);
                    head = parent.to_path_buf();
                }
                _ => return path,
            }
        }
    }
    #[cfg(not(windows))]
    {
        posix_realpath(&absolute(path))
    }
}

#[cfg(not(windows))]
fn posix_realpath(path: &Path) -> PathBuf {
    fn walk(path: &Path, resolved: &mut PathBuf, seen: &mut Vec<PathBuf>, depth: usize) {
        for component in path.components() {
            match component {
                Component::RootDir => *resolved = PathBuf::from("/"),
                Component::CurDir | Component::Prefix(_) => {}
                Component::ParentDir => {
                    resolved.pop();
                }
                Component::Normal(name) => {
                    let candidate = resolved.join(name);
                    match std::fs::symlink_metadata(&candidate) {
                        Ok(meta) if meta.file_type().is_symlink() && depth < 40 => {
                            // A loop, or a link gone since the lstat, stays as it is.
                            let target = if seen.contains(&candidate) {
                                None
                            } else {
                                std::fs::read_link(&candidate).ok()
                            };
                            let Some(target) = target else {
                                *resolved = candidate;
                                continue;
                            };
                            seen.push(candidate);
                            if target.is_absolute() {
                                *resolved = PathBuf::from("/");
                            }
                            walk(&target, resolved, seen, depth + 1);
                            seen.pop();
                        }
                        _ => *resolved = candidate,
                    }
                }
            }
        }
    }
    let mut resolved = PathBuf::from("/");
    walk(path, &mut resolved, &mut Vec::new(), 0);
    resolved
}

/// `path.is_relative_to(root)` for resolved paths.
pub fn is_relative_to(path: &Path, root: &Path) -> bool {
    path.starts_with(root)
}

#[cfg(test)]
mod tests;
