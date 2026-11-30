//! `json.loads` with the C scanner's semantics: the parser, its error texts
//! and positions, and Python's integer digit limit.

use super::{Map, Value};

/// A `json.loads` failure: `JSONDecodeError`, or the `ValueError` Python
/// raises for an integer beyond its digit limit.
#[derive(Debug, Clone)]
pub struct DecodeError(pub String);

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

struct Parser<'a> {
    s: &'a str,
    b: &'a [u8],
    depth: usize,
}

enum Fail {
    /// StopIteration(idx): no value starts here.
    Stop(usize),
    Error(DecodeError),
}

/// Deepest nesting `loads` accepts. Measured on a 2 MiB thread, a level costs
/// up to about 4 KiB of stack in a debug build and 700 B in release; the
/// smallest stack `loads` runs on is Windows' 1 MiB main thread, where 128
/// levels keep a 2x margin. 4000 overflowed a 2 MiB thread in release.
pub(super) const MAX_DEPTH: usize = 128;

impl<'a> Parser<'a> {
    fn error(&self, msg: &str, pos: usize) -> Fail {
        Fail::Error(decode_error(msg, self.s, pos))
    }

    fn skip_ws(&self, mut i: usize) -> usize {
        while i < self.b.len() && matches!(self.b[i], b' ' | b'\t' | b'\n' | b'\r') {
            i += 1;
        }
        i
    }

    fn scan_once(&mut self, idx: usize) -> Result<(Value, usize), Fail> {
        let b = self.b;
        let Some(&c) = b.get(idx) else {
            return Err(Fail::Stop(idx));
        };
        match c {
            b'"' => {
                let (s, end) = self.scan_string(idx + 1)?;
                Ok((Value::Str(s), end))
            }
            b'{' => self.nested(|p| p.parse_object(idx + 1)),
            b'[' => self.nested(|p| p.parse_array(idx + 1)),
            b'n' if b[idx..].starts_with(b"null") => Ok((Value::Null, idx + 4)),
            b't' if b[idx..].starts_with(b"true") => Ok((Value::Bool(true), idx + 4)),
            b'f' if b[idx..].starts_with(b"false") => Ok((Value::Bool(false), idx + 5)),
            b'N' if b[idx..].starts_with(b"NaN") => Ok((Value::Float(f64::NAN), idx + 3)),
            b'I' if b[idx..].starts_with(b"Infinity") => Ok((Value::Float(f64::INFINITY), idx + 8)),
            b'-' if b[idx..].starts_with(b"-Infinity") => {
                Ok((Value::Float(f64::NEG_INFINITY), idx + 9))
            }
            _ => self.match_number(idx),
        }
    }

    fn nested(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<(Value, usize), Fail>,
    ) -> Result<(Value, usize), Fail> {
        // shortcut: Python raises RecursionError near its C stack limit; a
        // fixed nesting bound keeps the native stack safe instead.
        // Switch to an iterative parser if a real document reaches it.
        if self.depth >= MAX_DEPTH {
            return Err(Fail::Error(DecodeError(
                "maximum recursion depth exceeded while decoding a JSON document".into(),
            )));
        }
        self.depth += 1;
        let result = f(self);
        self.depth -= 1;
        result
    }

    fn match_number(&self, start: usize) -> Result<(Value, usize), Fail> {
        let b = self.b;
        let end_idx = b.len().wrapping_sub(1);
        let mut idx = start;
        if b[idx] == b'-' {
            idx += 1;
            if idx > end_idx || b.is_empty() {
                return Err(Fail::Stop(start));
            }
        }
        match b[idx] {
            b'1'..=b'9' => {
                idx += 1;
                while idx <= end_idx && b[idx].is_ascii_digit() {
                    idx += 1;
                }
            }
            b'0' => idx += 1,
            _ => return Err(Fail::Stop(start)),
        }
        let mut is_float = false;
        if idx < end_idx && b[idx] == b'.' && b[idx + 1].is_ascii_digit() {
            is_float = true;
            idx += 2;
            while idx <= end_idx && b[idx].is_ascii_digit() {
                idx += 1;
            }
        }
        if idx < end_idx && (b[idx] == b'e' || b[idx] == b'E') {
            let e_start = idx;
            idx += 1;
            if idx < end_idx && (b[idx] == b'-' || b[idx] == b'+') {
                idx += 1;
            }
            while idx <= end_idx && b[idx].is_ascii_digit() {
                idx += 1;
            }
            if b[idx - 1].is_ascii_digit() {
                is_float = true;
            } else {
                idx = e_start;
            }
        }
        let text = &self.s[start..idx];
        if is_float {
            let value: f64 = text.parse().unwrap_or(f64::NAN);
            return Ok((Value::Float(value), idx));
        }
        Ok((parse_int_text(text).map_err(Fail::Error)?, idx))
    }

    fn scan_string(&self, mut end: usize) -> Result<(String, usize), Fail> {
        let b = self.b;
        let begin = end - 1;
        let mut out = String::new();
        loop {
            let chunk_start = end;
            while end < b.len() && b[end] != b'"' && b[end] != b'\\' && b[end] >= 0x20 {
                end += 1;
            }
            out.push_str(&self.s[chunk_start..end]);
            if end >= b.len() {
                return Err(self.error("Unterminated string starting at", begin));
            }
            match b[end] {
                b'"' => return Ok((out, end + 1)),
                b'\\' => {}
                _ => return Err(self.error("Invalid control character at", end)),
            }
            let backslash = end;
            end += 1;
            if end >= b.len() {
                return Err(self.error("Unterminated string starting at", begin));
            }
            let esc = b[end];
            if esc != b'u' {
                let c = match esc {
                    b'"' => '"',
                    b'\\' => '\\',
                    b'/' => '/',
                    b'b' => '\u{8}',
                    b'f' => '\u{c}',
                    b'n' => '\n',
                    b'r' => '\r',
                    b't' => '\t',
                    _ => return Err(self.error("Invalid \\escape", backslash)),
                };
                out.push(c);
                end += 1;
                continue;
            }
            // \uXXXX, with the C scanner's bounds and positions.
            let mut next = end + 1;
            let mut stop = next + 4;
            if stop >= b.len() {
                return Err(self.error("Invalid \\uXXXX escape", next - 1));
            }
            let mut c = 0u32;
            while next < stop {
                let Some(d) = (b[next] as char).to_digit(16) else {
                    return Err(self.error("Invalid \\uXXXX escape", stop - 5));
                };
                c = (c << 4) | d;
                next += 1;
            }
            if (0xd800..=0xdbff).contains(&c) && stop + 6 < b.len() {
                let first = b[next];
                next += 1;
                let second = b[next];
                next += 1;
                if first == b'\\' && second == b'u' {
                    stop += 6;
                    let mut c2 = 0u32;
                    while next < stop {
                        let Some(d) = (b[next] as char).to_digit(16) else {
                            return Err(self.error("Invalid \\uXXXX escape", stop - 5));
                        };
                        c2 = (c2 << 4) | d;
                        next += 1;
                    }
                    if (0xdc00..=0xdfff).contains(&c2) {
                        c = 0x10000 + (((c - 0xd800) << 10) | (c2 - 0xdc00));
                    } else {
                        stop -= 6;
                    }
                }
            }
            end = stop;
            match char::from_u32(c) {
                Some(ch) => out.push(ch),
                None => {
                    // shortcut: Python keeps a lone surrogate in the str; a
                    // Rust String cannot hold one, so such a document is refused.
                    // Use a surrogate-preserving string type if a real input carries one.
                    return Err(Fail::Error(DecodeError(format!(
                        "lone surrogate \\u{c:04x} is not supported: line {} column {} (char {})",
                        line_col(self.s, backslash).0,
                        line_col(self.s, backslash).1,
                        char_index(self.s, backslash)
                    ))));
                }
            }
        }
    }

    fn parse_object(&mut self, start: usize) -> Result<(Value, usize), Fail> {
        let b = self.b;
        let ws = |c: Option<&u8>| matches!(c, Some(b' ' | b'\t' | b'\n' | b'\r'));
        let mut end = start;
        let mut map = Map::new();
        let mut nextchar = b.get(end);
        if nextchar != Some(&b'"') {
            if ws(nextchar) || nextchar.is_none() {
                end = self.skip_ws(end);
                nextchar = b.get(end);
            }
            if nextchar == Some(&b'}') {
                return Ok((Value::Object(map), end + 1));
            } else if nextchar != Some(&b'"') {
                return Err(self.error("Expecting property name enclosed in double quotes", end));
            }
        }
        end += 1;
        loop {
            let (key, after_key) = self.scan_string(end)?;
            end = after_key;
            if b.get(end) != Some(&b':') {
                end = self.skip_ws(end);
                if b.get(end) != Some(&b':') {
                    return Err(self.error("Expecting ':' delimiter", end));
                }
            }
            end += 1;
            end = self.skip_ws(end);
            let (value, after_value) = match self.scan_once(end) {
                Ok(found) => found,
                Err(Fail::Stop(at)) => return Err(self.error("Expecting value", at)),
                Err(error) => return Err(error),
            };
            end = after_value;
            map.insert(key, value);
            end = self.skip_ws(end);
            let nextchar = b.get(end).copied();
            end += 1;
            match nextchar {
                Some(b'}') => break,
                Some(b',') => {}
                _ => return Err(self.error("Expecting ',' delimiter", end - 1)),
            }
            let comma = end - 1;
            end = self.skip_ws(end);
            let nextchar = b.get(end).copied();
            end += 1;
            if nextchar != Some(b'"') {
                if nextchar == Some(b'}') {
                    return Err(self.error("Illegal trailing comma before end of object", comma));
                }
                return Err(
                    self.error("Expecting property name enclosed in double quotes", end - 1)
                );
            }
        }
        Ok((Value::Object(map), end))
    }

    fn parse_array(&mut self, start: usize) -> Result<(Value, usize), Fail> {
        let b = self.b;
        let mut end = self.skip_ws(start);
        let mut items = Vec::new();
        if b.get(end) == Some(&b']') {
            return Ok((Value::Array(items), end + 1));
        }
        loop {
            let (value, after) = match self.scan_once(end) {
                Ok(found) => found,
                Err(Fail::Stop(at)) => return Err(self.error("Expecting value", at)),
                Err(error) => return Err(error),
            };
            items.push(value);
            end = self.skip_ws(after);
            let nextchar = b.get(end).copied();
            end += 1;
            match nextchar {
                Some(b']') => break,
                Some(b',') => {}
                _ => return Err(self.error("Expecting ',' delimiter", end - 1)),
            }
            let comma = end - 1;
            end = self.skip_ws(end);
            if b.get(end) == Some(&b']') {
                return Err(self.error("Illegal trailing comma before end of array", comma));
            }
        }
        Ok((Value::Array(items), end))
    }
}

fn parse_int_text(text: &str) -> Result<Value, DecodeError> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    if digits.len() > 4300 {
        return Err(DecodeError(format!(
            "Exceeds the limit (4300 digits) for integer string conversion: value has {} \
             digits; use sys.set_int_max_str_digits() to increase the limit",
            digits.len()
        )));
    }
    if let Ok(value) = text.parse::<i128>() {
        return Ok(Value::Int(value));
    }
    let digits = digits.trim_start_matches('0');
    Ok(Value::BigInt(if negative {
        format!("-{digits}")
    } else {
        digits.to_string()
    }))
}

fn char_index(s: &str, byte: usize) -> usize {
    s[..byte.min(s.len())].chars().count()
}

fn line_col(s: &str, byte: usize) -> (usize, usize) {
    let before = &s[..byte.min(s.len())];
    let line = before.matches('\n').count() + 1;
    let col = match before.rfind('\n') {
        Some(nl) => before[nl + 1..].chars().count() + 1,
        None => before.chars().count() + 1,
    };
    (line, col)
}

fn decode_error(msg: &str, s: &str, byte: usize) -> DecodeError {
    let (line, col) = line_col(s, byte);
    DecodeError(format!(
        "{msg}: line {line} column {col} (char {})",
        char_index(s, byte)
    ))
}

/// `json.loads(text)` for a `str`.
pub fn loads(text: &str) -> Result<Value, DecodeError> {
    if text.starts_with('\u{feff}') {
        return Err(decode_error(
            "Unexpected UTF-8 BOM (decode using utf-8-sig)",
            text,
            0,
        ));
    }
    let mut parser = Parser {
        s: text,
        b: text.as_bytes(),
        depth: 0,
    };
    let start = parser.skip_ws(0);
    let (value, end) = match parser.scan_once(start) {
        Ok(found) => found,
        Err(Fail::Stop(at)) => return Err(decode_error("Expecting value", text, at)),
        Err(Fail::Error(error)) => return Err(error),
    };
    let end = parser.skip_ws(end);
    if end != text.len() {
        return Err(decode_error("Extra data", text, end));
    }
    Ok(value)
}

/// `json.loads(data)` for `bytes`: encoding detection, then decode with
/// `surrogatepass`.
pub fn loads_bytes(data: &[u8]) -> Result<Value, String> {
    let text = crate::pyerr::decode_json_bytes(data)?;
    loads(&text).map_err(|e| e.0)
}
