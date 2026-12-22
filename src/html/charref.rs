// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Character references: CPython's html.unescape and the attribute-value variant.

use super::*;

/// An integer of arbitrary size, saturated past the Unicode range.
pub(super) fn big_number(digits: &str, radix: u32) -> u64 {
    let mut value: u64 = 0;
    for c in digits.chars() {
        let d = c.to_digit(radix).unwrap_or(0);
        value = value
            .saturating_mul(u64::from(radix))
            .saturating_add(u64::from(d));
    }
    value
}

pub(super) fn lookup(
    table: &'static [(&'static str, &'static str)],
    key: &str,
) -> Option<&'static str> {
    table
        .binary_search_by(|(k, _)| (*k).cmp(key))
        .ok()
        .map(|i| table[i].1)
}

/// `UnicodeDammit.numeric_character_reference`.
pub(super) fn numeric_character_reference(n: u64) -> String {
    if n == 0 || n > 0x10ffff || (0xd800..=0xdfff).contains(&n) {
        return "\u{fffd}".into();
    }
    let n32 = n as u32;
    if (0xfdd0..=0xfdef).contains(&n32) || pytables::NONCHARACTERS.contains(&n32) {
        return char::from_u32(n32).map(String::from).unwrap_or_default();
    }
    if (0x80..=0x9f).contains(&n32)
        && let Some(&(_, c)) = pytables::WINDOWS_1252_C1.iter().find(|(k, _)| *k == n32)
    {
        return c.to_string();
    }
    char::from_u32(n32).map_or_else(|| "\u{fffd}".into(), String::from)
}

/// `html.unescape` applied to one matched reference.
pub(super) fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let b = s.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    let mut last = 0;
    while i < b.len() {
        if b[i] != b'&' {
            i += 1;
            continue;
        }
        // _charref = &(#[0-9]+;?|#[xX][0-9a-fA-F]+;?|[^\t\n\f <&#;]{1,32};?)
        let start = i + 1;
        let mut end = start;
        let mut replacement = None;
        if b.get(start) == Some(&b'#') {
            let hex = matches!(b.get(start + 1), Some(b'x' | b'X'));
            let digits_start = if hex { start + 2 } else { start + 1 };
            let mut j = digits_start;
            while j < b.len()
                && (if hex {
                    b[j].is_ascii_hexdigit()
                } else {
                    b[j].is_ascii_digit()
                })
            {
                j += 1;
            }
            if j > digits_start {
                let num = big_number(&s[digits_start..j], if hex { 16 } else { 10 });
                end = if b.get(j) == Some(&b';') { j + 1 } else { j };
                replacement = Some(
                    if let Some(&(_, v)) = pytables::INVALID_CHARREFS
                        .iter()
                        .find(|(k, _)| u64::from(*k) == num)
                    {
                        v.to_string()
                    } else if (0xd800..=0xdfff).contains(&num) || num > 0x10ffff {
                        "\u{fffd}".to_string()
                    } else if pytables::INVALID_CODEPOINTS.contains(&(num as u32)) {
                        String::new()
                    } else {
                        char::from_u32(num as u32)
                            .map(String::from)
                            .unwrap_or_default()
                    },
                );
            }
        } else {
            let mut count = 0;
            let mut j = start;
            for c in s[start..].chars() {
                if count == 32 || matches!(c, '\t' | '\n' | '\x0c' | ' ' | '<' | '&' | '#' | ';') {
                    break;
                }
                count += 1;
                j += c.len_utf8();
            }
            if count > 0 {
                end = if b.get(j) == Some(&b';') { j + 1 } else { j };
                let name = &s[start..end];
                replacement = Some(match lookup(pytables::HTML5, name) {
                    Some(v) => v.to_string(),
                    None => {
                        let chars: Vec<(usize, char)> = name.char_indices().collect();
                        let mut found = None;
                        for x in (2..chars.len()).rev() {
                            let cut = chars[x].0;
                            if let Some(v) = lookup(pytables::HTML5, &name[..cut]) {
                                found = Some(format!("{v}{}", &name[cut..]));
                                break;
                            }
                        }
                        found.unwrap_or_else(|| format!("&{name}"))
                    }
                });
            }
        }
        match replacement {
            Some(text) => {
                out.push_str(&s[last..i]);
                out.push_str(&text);
                i = end;
                last = end;
            }
            None => i += 1,
        }
    }
    out.push_str(&s[last..]);
    out
}

/// `_unescape_attrvalue`: attr_charref.sub(_replace_attr_charref, s).
pub(super) fn unescape_attr(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    let mut last = 0;
    while i < b.len() {
        if b[i] != b'&' {
            i += 1;
            continue;
        }
        // &(#[0-9]+|#[xX][0-9a-fA-F]+|[a-zA-Z][a-zA-Z0-9]*)[;=]?
        let mut j = i + 1;
        let numeric;
        if b.get(j) == Some(&b'#') {
            numeric = true;
            let digits_at = j + 1;
            let mut k = digits_at;
            while k < b.len() && b[k].is_ascii_digit() {
                k += 1;
            }
            if k > digits_at {
                j = k;
            } else if matches!(b.get(digits_at), Some(b'x' | b'X')) {
                let mut k = digits_at + 1;
                while k < b.len() && b[k].is_ascii_hexdigit() {
                    k += 1;
                }
                if k == digits_at + 1 {
                    i += 1;
                    continue;
                }
                j = k;
            } else {
                i += 1;
                continue;
            }
        } else if b.get(j).is_some_and(u8::is_ascii_alphabetic) {
            numeric = false;
            j += 1;
            while j < b.len() && b[j].is_ascii_alphanumeric() {
                j += 1;
            }
        } else {
            i += 1;
            continue;
        }
        if matches!(b.get(j), Some(b';' | b'=')) {
            j += 1;
        }
        let reference = &s[i..j];
        let exact_named =
            !reference.ends_with('=') && lookup(pytables::HTML5, &reference[1..]).is_some();
        let replaced = if numeric || exact_named {
            unescape(reference)
        } else {
            reference.to_string()
        };
        out.push_str(&s[last..i]);
        out.push_str(&replaced);
        i = j;
        last = j;
    }
    out.push_str(&s[last..]);
    out
}
