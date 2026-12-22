use super::*;

// What CPython 3.15.0's json.loads decodes bytes to, or its error.
#[test]
fn json_bytes_decode_as_json_loads_does() {
    let cases: &[(&[u8], Result<&str, &str>)] = &[
        (b"\x00\x00\xfe\xff\x00\x00\x00\x7b\x00\x00\x00\x22\x00\x00\x00\x61\x00\x00\x00\x22\x00\x00\x00\x3a\x00\x00\x00\x20\x00\x00\x00\x22\x00\x00\x00\xe9\x00\x01\xf6\x00\x00\x00\x00\x22\x00\x00\x00\x7d", Ok("{\"a\": \"\u{e9}\u{1f600}\"}")),
        (b"\xff\xfe\x00\x00\x7b\x00\x00\x00\x22\x00\x00\x00\x61\x00\x00\x00\x22\x00\x00\x00\x3a\x00\x00\x00\x20\x00\x00\x00\x22\x00\x00\x00\xe9\x00\x00\x00\x00\xf6\x01\x00\x22\x00\x00\x00\x7d\x00\x00\x00", Ok("{\"a\": \"\u{e9}\u{1f600}\"}")),
        (b"\xfe\xff\x00\x7b\x00\x22\x00\x61\x00\x22\x00\x3a\x00\x20\x00\x22\x00\xe9\xd8\x3d\xde\x00\x00\x22\x00\x7d", Ok("{\"a\": \"\u{e9}\u{1f600}\"}")),
        (b"\xff\xfe\x7b\x00\x22\x00\x61\x00\x22\x00\x3a\x00\x20\x00\x22\x00\xe9\x00\x3d\xd8\x00\xde\x22\x00\x7d\x00", Ok("{\"a\": \"\u{e9}\u{1f600}\"}")),
        (b"\xef\xbb\xbf\x7b\x22\x61\x22\x3a\x20\x22\xc3\xa9\xf0\x9f\x98\x80\x22\x7d", Ok("{\"a\": \"\u{e9}\u{1f600}\"}")),
        (b"\x00\x7b\x00\x22\x00\x61\x00\x22\x00\x3a\x00\x20\x00\x22\x00\xe9\xd8\x3d\xde\x00\x00\x22\x00\x7d", Ok("{\"a\": \"\u{e9}\u{1f600}\"}")),
        (b"\x7b\x00\x22\x00\x61\x00\x22\x00\x3a\x00\x20\x00\x22\x00\xe9\x00\x3d\xd8\x00\xde\x22\x00\x7d\x00", Ok("{\"a\": \"\u{e9}\u{1f600}\"}")),
        (b"\x00\x00\x00\x7b\x00\x00\x00\x22\x00\x00\x00\x61\x00\x00\x00\x22\x00\x00\x00\x3a\x00\x00\x00\x20\x00\x00\x00\x22\x00\x00\x00\xe9\x00\x01\xf6\x00\x00\x00\x00\x22\x00\x00\x00\x7d", Ok("{\"a\": \"\u{e9}\u{1f600}\"}")),
        (b"\x7b\x00\x00\x00\x22\x00\x00\x00\x61\x00\x00\x00\x22\x00\x00\x00\x3a\x00\x00\x00\x20\x00\x00\x00\x22\x00\x00\x00\xe9\x00\x00\x00\x00\xf6\x01\x00\x22\x00\x00\x00\x7d\x00\x00\x00", Ok("{\"a\": \"\u{e9}\u{1f600}\"}")),
        (b"\x00\x31", Ok("1")),
        (b"\x31\x00", Ok("1")),
        (b"\x31\x32", Ok("12")),
        (b"\x31", Ok("1")),
        (b"\x00\x00\x11\x00", Ok("\u{1100}")),
        (b"\x7b\x00\x00\x00\x7d\x00\x00\x00\x00\x00\x11\x00", Err("'utf-32-le' codec can't decode bytes in position 8-11: code point not in range(0x110000)")),
        (b"\x7b\x00\x00\x00\x7d\x00\x00\x00\x00\x00", Err("'utf-32-le' codec can't decode bytes in position 8-9: truncated data")),
    ];
    for &(bytes, expected) in cases {
        assert_eq!(
            decode_json_bytes(bytes),
            expected.map(String::from).map_err(String::from),
            "{bytes:?}"
        );
    }
}

// A Windows error code as errno: open()'s own table, then UCRT's _dosmaperr.
#[cfg(windows)]
#[test]
fn windows_codes_map_to_c_runtime_errnos() {
    for (code, open) in [
        (2, 2),
        (5, 13),
        (4, 24),
        (6, 9),
        (183, 17),
        (112, 28),
        (145, 41),
        (1, 22),
    ] {
        assert_eq!(windows_errno(code), open, "{code}");
    }
    for (code, crt) in [
        (206, 2),
        (4, 24),
        (36, 13),
        (130, 9),
        (1816, 12),
        (10, 7),
        (200, 8),
        (17, 18),
        (80, 17),
        (215, 11),
        (109, 32),
        (112, 28),
        (129, 10),
        (145, 41),
        (1113, 42),
        (1, 22),
    ] {
        assert_eq!(crt_errno(code), crt, "{code}");
    }
}

// Verbatim prefixes go only where the plain form names the same path.
#[cfg(windows)]
#[test]
fn verbatim_paths_lose_only_the_prefixes_a_plain_path_can_spell() {
    for (path, plain) in [
        (r"\\?\UNC\server\share\x", r"\\server\share\x"),
        (r"\\?\C:\x", r"C:\x"),
        (r"\\?\Volume{0}\x", r"\\?\Volume{0}\x"),
        (r"C:\x", r"C:\x"),
    ] {
        assert_eq!(strip_verbatim(PathBuf::from(path)), PathBuf::from(plain));
    }
}

// Nothing on a missing drive resolves, so the path comes back as it was.
#[cfg(windows)]
#[test]
fn resolve_keeps_a_path_on_a_missing_drive() {
    let drive = ('D'..='Z')
        .rev()
        .map(|letter| format!("{letter}:\\"))
        .find(|root| !Path::new(root).exists())
        .expect("a free drive letter");
    let path = PathBuf::from(format!("{drive}lamp\\x"));
    assert_eq!(resolve(&path), path);
}

// The table's shared texts are glibc's strerror wording; musl words
// several differently, so this holds only against glibc.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn errno_texts_match_the_system_on_linux() {
    for errno in [
        1, 2, 5, 9, 13, 16, 17, 20, 21, 22, 24, 27, 28, 30, 32, 36, 39, 40,
    ] {
        assert_eq!(
            io::Error::from_raw_os_error(errno).to_string(),
            format!("{} (os error {errno})", errno_text(errno))
        );
    }
}

#[test]
fn utf_errors_match_python() {
    assert_eq!(
        decode_utf8(b"ab\xff").err().unwrap().message,
        "'utf-8' codec can't decode byte 0xff in position 2: invalid start byte"
    );
    assert_eq!(
        decode_utf8(b"ab\xe2\x82").err().unwrap().message,
        "'utf-8' codec can't decode bytes in position 2-3: unexpected end of data"
    );
    assert_eq!(
        decode_utf8(b"ab\xe2\x28").err().unwrap().message,
        "'utf-8' codec can't decode byte 0xe2 in position 2: invalid continuation byte"
    );
    assert_eq!(
        decode_utf16(b"a\x00b", false, "utf-16-le")
            .err()
            .unwrap()
            .message,
        "'utf-16-le' codec can't decode byte 0x62 in position 2: truncated data"
    );
    assert_eq!(
        decode_utf16(b"\x00\xd8a\x00", false, "utf-16-le")
            .err()
            .unwrap()
            .message,
        "'utf-16-le' codec can't decode bytes in position 0-1: illegal UTF-16 surrogate"
    );
    assert_eq!(
        decode_utf16(b"\x00\xdca\x00", false, "utf-16-le")
            .err()
            .unwrap()
            .message,
        "'utf-16-le' codec can't decode bytes in position 0-1: illegal encoding"
    );
    assert_eq!(
        decode_utf16(b"a\x00\x00\xd8", false, "utf-16-le")
            .err()
            .unwrap()
            .message,
        "'utf-16-le' codec can't decode bytes in position 2-3: unexpected end of data"
    );
}

// str(PureWindowsPath(text)) and str(PurePosixPath(text)) in CPython 3.15.
#[test]
fn pathlib_strings() {
    for (text, windows, posix) in [
        ("./data/", "data", "data"),
        ("C:/x//y/./z/", "C:\\x\\y\\z", "C:/x/y/z"),
        ("a/../b", "a\\..\\b", "a/../b"),
        (
            "\\\\server\\share\\a",
            "\\\\server\\share\\a",
            "\\\\server\\share\\a",
        ),
        ("C:", "C:", "C:"),
        ("c:x/y", "c:x\\y", "c:x/y"),
        ("/", "\\", "/"),
        (".", ".", "."),
    ] {
        assert_eq!(windows_pathlib(text), windows, "{text:?}");
        assert_eq!(posix_pathlib(text), posix, "{text:?}");
    }
    // Drives as ntpath.splitroot finds them, including incomplete UNC ones.
    for (text, windows) in [
        (r"\\server", r"\\server"),
        (r"\\server\", r"\\server\"),
        (r"\\\a", r"\\\a"),
        (r"\\a\\b", r"\\a\\b"),
        (r"\\server\share", r"\\server\share\"),
        ("//x//y/", r"\\x\\y"),
        (r"\\?\C:\x", r"\\?\C:\x"),
        (r"\\?\UNC\server", r"\\?\UNC\server"),
        (r"\\?\unc\s\h", r"\\?\unc\s\h\"),
        (r"\\?\UNC\server\share\x", r"\\?\UNC\server\share\x"),
        (r"\\.\device\x", r"\\.\device\x"),
        (r"\\?.\x\y", r"\\?.\x\y"),
        (r"\\x\.\y", r"\\x\.\y"),
        (r"\\", r"\\"),
        ("1:/x/", r"1:\x"),
        ("\u{e9}:x", "\u{e9}:x"),
        ("./1:x", r".\1:x"),
        ("./:x", ":x"),
        ("ab:c", "ab:c"),
        (r"\:x", r"\:x"),
    ] {
        assert_eq!(windows_pathlib(text), windows, "{text:?}");
    }
    assert_eq!(posix_pathlib("//x//y/"), "//x/y");
    assert_eq!(posix_pathlib("///a"), "/a");
    assert_eq!(pathlib_normalise(""), ".");
    assert_eq!(pathlib_normalise("./data/"), "data");
}

// os.path.normpath; `.` is dropped and `..` stops at the root.
#[test]
fn normpath_drops_dots_and_stops_at_the_root() {
    let root = if cfg!(windows) { "C:\\" } else { "/" };
    let path = |text: &str| PathBuf::from(format!("{root}{text}"));
    assert_eq!(normpath(&path("a/b/../c")), path("a/c"));
    assert_eq!(normpath(&path("../../x")), path("x"));
    assert_eq!(normpath(Path::new("./a")), PathBuf::from("a"));
}

/// The C library's strerror text for `errno`, as Rust reports it.
#[cfg(target_os = "linux")]
fn system_text(errno: i32) -> String {
    let full = io::Error::from_raw_os_error(errno).to_string();
    full.strip_suffix(&format!(" (os error {errno})"))
        .expect("an OS error's text")
        .to_string()
}

// Python's OSError text on Linux is the C library's strerror, so glibc
// and musl builds each print their own; the literals are glibc's.
#[cfg(target_os = "linux")]
#[test]
fn os_errors_use_the_system_text_on_linux() {
    for errno in 1..=45 {
        assert_eq!(
            os_error(
                &io::Error::from_raw_os_error(errno),
                Call::Open,
                Path::new("p")
            ),
            format!("[Errno {errno}] {}: 'p'", system_text(errno))
        );
    }
    // The table has no text of its own for these outside Windows.
    for errno in [7, 8, 10, 11, 12, 18, 41, 42] {
        assert_eq!(errno_text(errno), "Unknown error");
    }
    #[cfg(target_env = "gnu")]
    for (errno, text) in [
        (5, "Input/output error"),
        (7, "Argument list too long"),
        (8, "Exec format error"),
        (10, "No child processes"),
        (11, "Resource temporarily unavailable"),
        (12, "Cannot allocate memory"),
        (16, "Device or resource busy"),
        (18, "Invalid cross-device link"),
        (24, "Too many open files"),
        (36, "File name too long"),
        (40, "Too many levels of symbolic links"),
        (41, "Unknown error 41"),
        (42, "No message of desired type"),
    ] {
        assert_eq!(system_text(errno), text);
    }
    assert_eq!(
        os_error2(
            &io::Error::from_raw_os_error(18),
            Call::Os,
            Path::new("a"),
            Path::new("b")
        ),
        format!("[Errno 18] {}: 'a' -> 'b'", system_text(18))
    );
}

// An error without an OS code is printed as it is, as str(exc) does.
#[test]
fn errors_without_a_code_keep_their_text() {
    let err = io::Error::other("boom");
    assert_eq!(os_error(&err, Call::Open, Path::new("p")), "boom");
    assert_eq!(
        os_error2(&err, Call::Os, Path::new("a"), Path::new("b")),
        "boom"
    );
}

#[test]
fn newlines_follow_text_mode() {
    assert_eq!(universal_newlines("a\r\nb\rc\nd"), "a\nb\nc\nd");
    assert_eq!(universal_newlines("a\nb"), "a\nb");
    let sep = if cfg!(windows) { "\r\n" } else { "\n" };
    assert_eq!(native_newlines("a\nb"), format!("a{sep}b"));
}

#[test]
fn read_failures_carry_python_text() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    let fail = read_text(&missing).unwrap_err();
    assert!(fail.not_found);
    assert_eq!(
        String::from(fail),
        os_error(&io::Error::from_raw_os_error(2), Call::Open, &missing)
    );
    let bad = dir.path().join("bad");
    std::fs::write(&bad, b"ok\xff").unwrap();
    let fail = read_text(&bad).unwrap_err();
    assert!(!fail.not_found);
    assert_eq!(
        fail.message,
        "'utf-8' codec can't decode byte 0xff in position 2: invalid start byte"
    );
    std::fs::write(&bad, b"a\r\nb").unwrap();
    assert_eq!(read_text(&bad).unwrap(), "a\nb");
}

// Path.mkdir(parents=True, exist_ok=True) through a `..` part: the
// parent is made, then the path names a directory or a file.
#[cfg(unix)]
#[test]
fn mkdir_parents_through_a_parent_reference() {
    let dir = tempfile::tempdir().unwrap();
    let back = dir.path().join("new").join("..");
    assert_eq!(mkdir_parents(&back), Ok(()));
    assert!(dir.path().join("new").is_dir());
    std::fs::write(dir.path().join("file"), "x").unwrap();
    let onto_file = dir.path().join("other").join("..").join("file");
    assert_eq!(
        mkdir_parents(&onto_file),
        Err(format!(
            "[Errno 17] File exists: {}",
            repr(&path_str(&onto_file))
        ))
    );
    assert!(dir.path().join("other").is_dir());
    assert_eq!(
        mkdir_parents(Path::new("")),
        Err("[Errno 2] No such file or directory: ''".into())
    );
}

// os.path.realpath: a link whose target starts with `.`, and a loop,
// which stays unresolved.
#[cfg(unix)]
#[test]
fn resolve_follows_relative_links_and_stops_at_loops() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = resolve(dir.path());
    std::fs::create_dir(root.join("sub")).unwrap();
    symlink("./sub", root.join("dot")).unwrap();
    assert_eq!(resolve(&root.join("dot/f")), root.join("sub/f"));
    symlink("loop2", root.join("loop1")).unwrap();
    symlink("loop1", root.join("loop2")).unwrap();
    assert_eq!(resolve(&root.join("loop1/x")), root.join("loop1/x"));
}
