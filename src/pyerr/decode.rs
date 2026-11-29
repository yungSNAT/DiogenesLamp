//! Strict UTF-8, UTF-16 and UTF-32 decoding with Python's error texts, and
//! `json.loads(bytes)`'s encoding detection.

/// Python's text for a failed decode, as `str(UnicodeDecodeError)`.
pub fn decode_error(codec: &str, data: &[u8], start: usize, end: usize, reason: &str) -> String {
    if end - start == 1 {
        format!(
            "'{codec}' codec can't decode byte 0x{:02x} in position {start}: {reason}",
            data[start]
        )
    } else {
        format!(
            "'{codec}' codec can't decode bytes in position {start}-{}: {reason}",
            end - 1
        )
    }
}

/// A decode failure with the fields `_cmd_import` reports.
pub struct DecodeFailure {
    pub message: String,
    pub reason: String,
    pub start: usize,
}

/// Strict UTF-8 decoding with Python's error text.
pub fn decode_utf8(data: &[u8]) -> Result<String, DecodeFailure> {
    match std::str::from_utf8(data) {
        Ok(text) => Ok(text.to_string()),
        Err(err) => {
            let start = err.valid_up_to();
            let (end, reason) = match err.error_len() {
                None => (data.len(), "unexpected end of data"),
                Some(len) => {
                    let lead = data[start];
                    let reason = if (0xc2..=0xf4).contains(&lead) {
                        "invalid continuation byte"
                    } else {
                        "invalid start byte"
                    };
                    (start + len, reason)
                }
            };
            Err(DecodeFailure {
                message: decode_error("utf-8", data, start, end, reason),
                reason: reason.into(),
                start,
            })
        }
    }
}

/// Strict UTF-16 decoding with Python's error text.
pub fn decode_utf16(data: &[u8], big_endian: bool, codec: &str) -> Result<String, DecodeFailure> {
    let fail = |start: usize, end: usize, reason: &str| DecodeFailure {
        message: decode_error(codec, data, start, end, reason),
        reason: reason.into(),
        start,
    };
    let unit = |i: usize| {
        let pair = [data[i], data[i + 1]];
        if big_endian {
            u16::from_be_bytes(pair)
        } else {
            u16::from_le_bytes(pair)
        }
    };
    let mut out = String::with_capacity(data.len() / 2);
    let mut i = 0;
    while i + 1 < data.len() {
        let u = unit(i);
        if !(0xd800..=0xdfff).contains(&u) {
            out.push(char::from_u32(u32::from(u)).unwrap_or('\u{fffd}'));
            i += 2;
            continue;
        }
        if u >= 0xdc00 {
            return Err(fail(i, i + 2, "illegal encoding"));
        }
        if i + 3 >= data.len() {
            return Err(fail(i, data.len(), "unexpected end of data"));
        }
        let low = unit(i + 2);
        if !(0xdc00..=0xdfff).contains(&low) {
            return Err(fail(i, i + 2, "illegal UTF-16 surrogate"));
        }
        let cp = 0x10000 + ((u32::from(u) - 0xd800) << 10) + (u32::from(low) - 0xdc00);
        out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
        i += 4;
    }
    if i < data.len() {
        return Err(fail(i, data.len(), "truncated data"));
    }
    Ok(out)
}

fn decode_utf32(data: &[u8], big_endian: bool, codec: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut i = 0;
    while i + 3 < data.len() {
        let bytes = [data[i], data[i + 1], data[i + 2], data[i + 3]];
        let cp = if big_endian {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        };
        match char::from_u32(cp) {
            Some(c) => out.push(c),
            None => {
                return Err(decode_error(
                    codec,
                    data,
                    i,
                    i + 4,
                    "code point not in range(0x110000)",
                ));
            }
        }
        i += 4;
    }
    if i < data.len() {
        return Err(decode_error(codec, data, i, data.len(), "truncated data"));
    }
    Ok(out)
}

/// `json.loads(bytes)` decoding: `detect_encoding`, then decode.
pub fn decode_json_bytes(b: &[u8]) -> Result<String, String> {
    let encoding = if b.starts_with(&[0, 0, 0xfe, 0xff]) || b.starts_with(&[0xff, 0xfe, 0, 0]) {
        "utf-32"
    } else if b.starts_with(&[0xfe, 0xff]) || b.starts_with(&[0xff, 0xfe]) {
        "utf-16"
    } else if b.starts_with(&[0xef, 0xbb, 0xbf]) {
        "utf-8-sig"
    } else if b.len() >= 4 {
        if b[0] == 0 {
            if b[1] != 0 { "utf-16-be" } else { "utf-32-be" }
        } else if b[1] == 0 {
            if b[2] != 0 || b[3] != 0 {
                "utf-16-le"
            } else {
                "utf-32-le"
            }
        } else {
            "utf-8"
        }
    } else if b.len() == 2 {
        if b[0] == 0 {
            "utf-16-be"
        } else if b[1] == 0 {
            "utf-16-le"
        } else {
            "utf-8"
        }
    } else {
        "utf-8"
    };
    match encoding {
        "utf-8" => decode_utf8(b).map_err(|f| f.message),
        "utf-8-sig" => decode_utf8(&b[3..]).map_err(|f| f.message),
        "utf-16" => {
            let big = b.starts_with(&[0xfe, 0xff]);
            decode_utf16(&b[2..], big, "utf-16").map_err(|f| f.message)
        }
        "utf-16-be" => decode_utf16(b, true, "utf-16-be").map_err(|f| f.message),
        "utf-16-le" => decode_utf16(b, false, "utf-16-le").map_err(|f| f.message),
        "utf-32" => {
            let big = b.starts_with(&[0, 0, 0xfe, 0xff]);
            decode_utf32(&b[4..], big, "utf-32")
        }
        "utf-32-be" => decode_utf32(b, true, "utf-32-be"),
        _ => decode_utf32(b, false, "utf-32-le"),
    }
}
