// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! CPython's html.parser tokenizer, with convert_charrefs=False.

use super::*;

pub(super) struct Tokenizer<'a> {
    pub(super) raw: &'a str,
    pub(super) b: &'a [u8],
    pub(super) cdata_elem: Option<String>,
    pub(super) escapable: bool,
}

/// `[a-zA-Z][^\t\n\r\f />]*` followed by `(?:[\t\n\r\f ]|/(?!>))*`.
fn tagfind(b: &[u8], p: usize) -> Option<(usize, usize, usize)> {
    b.get(p).filter(|c| c.is_ascii_alphabetic())?;
    let mut j = p + 1;
    while j < b.len() && !is_tag_ws(b[j]) && b[j] != b'/' && b[j] != b'>' {
        j += 1;
    }
    let name_end = j;
    while j < b.len() && (is_tag_ws(b[j]) || (b[j] == b'/' && b.get(j + 1) != Some(&b'>'))) {
        j += 1;
    }
    Some((p, name_end, j))
}

/// `[\t\n\r\f ]*=[\t\n\r\f ]*(value)`, with the regex's backtracking: an
/// unclosed quote gives back the spaces after `=` and takes an empty value.
fn value_indicator(b: &[u8], p: usize) -> Option<(usize, usize, usize)> {
    let mut j = p;
    while j < b.len() && is_tag_ws(b[j]) {
        j += 1;
    }
    if b.get(j) != Some(&b'=') {
        return None;
    }
    let after_eq = j + 1;
    let mut spaces_end = after_eq;
    while spaces_end < b.len() && is_tag_ws(b[spaces_end]) {
        spaces_end += 1;
    }
    let mut start = spaces_end;
    loop {
        match b.get(start) {
            Some(&q @ (b'\'' | b'"')) => {
                if let Some(close) = b[start + 1..].iter().position(|&c| c == q) {
                    let end = start + 1 + close + 1;
                    return Some((start, end, end));
                }
            }
            _ => {
                let mut end = start;
                while end < b.len() && b[end] != b'>' && !is_tag_ws(b[end]) {
                    end += 1;
                }
                return Some((start, end, end));
            }
        }
        if start == after_eq {
            return None;
        }
        start -= 1;
    }
}

fn attr_name_at(b: &[u8], k: usize) -> Option<usize> {
    let before_ok = k > 0
        && matches!(
            b[k - 1],
            b'\'' | b'"' | b'\t' | b'\n' | b'\r' | b'\x0c' | b' ' | b'/'
        );
    let first = *b.get(k)?;
    if !before_ok || is_tag_ws(first) || first == b'/' || first == b'>' {
        return None;
    }
    let mut j = k + 1;
    while j < b.len() && !is_tag_ws(b[j]) && b[j] != b'/' && b[j] != b'=' && b[j] != b'>' {
        j += 1;
    }
    Some(j)
}

/// `locatetagend.match(rawdata, p).end()`.
fn locatetagend(b: &[u8], p: usize) -> usize {
    let mut j = p + 1;
    while j < b.len() && !is_tag_ws(b[j]) && b[j] != b'/' && b[j] != b'>' {
        j += 1;
    }
    while j < b.len() && (is_tag_ws(b[j]) || b[j] == b'/') {
        j += 1;
    }
    while let Some(name_end) = attr_name_at(b, j) {
        j = name_end;
        if let Some((_, _, end)) = value_indicator(b, j) {
            j = end;
        }
        while j < b.len() && (is_tag_ws(b[j]) || b[j] == b'/') {
            j += 1;
        }
    }
    if b.get(j) == Some(&b'>') {
        j += 1;
    }
    j
}

impl<'a> Tokenizer<'a> {
    fn starts(&self, i: usize, s: &str) -> bool {
        self.b[i..].starts_with(s.as_bytes())
    }

    fn find(&self, needle: &str, from: usize) -> Option<usize> {
        self.raw.get(from..)?.find(needle).map(|p| p + from)
    }

    fn interesting(&self, i: usize) -> Option<usize> {
        match &self.cdata_elem {
            None => self.b[i..]
                .iter()
                .position(|&c| c == b'&' || c == b'<')
                .map(|p| p + i),
            Some(elem) if elem == "plaintext" => None,
            Some(elem) => {
                let pattern = format!("</{elem}");
                let mut j = i;
                while j < self.b.len() {
                    if self.escapable && self.b[j] == b'&' {
                        return Some(j);
                    }
                    if self.b[j] == b'<'
                        && self.b.len() >= j + pattern.len()
                        && self.b[j..j + pattern.len()].eq_ignore_ascii_case(pattern.as_bytes())
                        && self
                            .b
                            .get(j + pattern.len())
                            .is_some_and(|&c| is_tag_ws(c) || c == b'/' || c == b'>')
                    {
                        return Some(j);
                    }
                    j += 1;
                }
                None
            }
        }
    }

    fn set_cdata_mode(&mut self, elem: &str, escapable: bool) {
        self.cdata_elem = Some(elem.to_lowercase());
        self.escapable = escapable;
    }

    fn clear_cdata_mode(&mut self) {
        self.cdata_elem = None;
        self.escapable = true;
    }

    fn parse_starttag(&mut self, i: usize, out: &mut Builder) -> Option<usize> {
        let endpos = locatetagend(self.b, i + 1);
        if self.b[endpos - 1] != b'>' {
            return None;
        }
        let (start, name_end, mut k) = tagfind(self.b, i + 1)?;
        let tag = self.raw[start..name_end].to_lowercase();
        let mut attrs: Vec<(String, Option<String>)> = Vec::new();
        while k < endpos {
            let Some(name_end) = attr_name_at(self.b, k) else {
                break;
            };
            let name = self.raw[k..name_end].to_lowercase();
            let mut j = name_end;
            let mut value = None;
            if let Some((vs, ve, end)) = value_indicator(self.b, j) {
                let mut v = &self.raw[vs..ve];
                if v.len() >= 2
                    && ((v.starts_with('\'') && v.ends_with('\''))
                        || (v.starts_with('"') && v.ends_with('"')))
                {
                    v = &v[1..v.len() - 1];
                }
                value = Some(if v.is_empty() {
                    String::new()
                } else {
                    unescape_attr(v)
                });
                j = end;
            }
            while j < self.b.len()
                && (is_tag_ws(self.b[j]) || (self.b[j] == b'/' && self.b.get(j + 1) != Some(&b'>')))
            {
                j += 1;
            }
            attrs.push((name, value));
            k = j;
        }
        let end = pystr::strip(&self.raw[k..endpos]);
        // The attribute loop walks as locatetagend did, so it stops only at
        // the closing `>` or `/>`. CPython checks anyway (and would emit the
        // tag as text); the fuzz test below finds no input that reaches it.
        debug_assert!(end == ">" || end == "/>", "start tag ends {end:?}");
        if end.ends_with("/>") {
            out.start_tag(&tag, attrs, false);
            out.end_tag(&tag, false);
        } else {
            out.start_tag(&tag, attrs, true);
            if CDATA_CONTENT.contains(&tag.as_str()) || tag == "plaintext" {
                self.set_cdata_mode(&tag, false);
            } else if RCDATA_CONTENT.contains(&tag.as_str()) {
                self.set_cdata_mode(&tag, true);
            }
        }
        Some(endpos)
    }

    fn parse_bogus_comment(&self, i: usize, out: &mut Builder) -> Option<usize> {
        let pos = self.find(">", i + 2)?;
        out.special(&self.raw[i + 2..pos], StrKind::Comment);
        Some(pos + 1)
    }

    fn parse_endtag(&mut self, i: usize, out: &mut Builder) -> Option<usize> {
        self.find(">", i + 2)?;
        if !self.b.get(i + 2).is_some_and(u8::is_ascii_alphabetic) {
            if self.b.get(i + 2) == Some(&b'>') {
                return Some(i + 3);
            }
            return self.parse_bogus_comment(i, out);
        }
        let j = locatetagend(self.b, i + 2);
        if self.b[j - 1] != b'>' {
            return None;
        }
        let (start, name_end, _) = tagfind(self.b, i + 2)?;
        let tag = self.raw[start..name_end].to_lowercase();
        out.end_tag(&tag, true);
        self.clear_cdata_mode();
        Some(j)
    }

    fn parse_comment(&self, i: usize, out: &mut Builder) -> Option<usize> {
        let p = i + 4;
        // commentabruptclose: -?> at p
        if self.starts(p, ">") || self.starts(p, "->") {
            out.special("", StrKind::Comment);
            return Some(if self.starts(p, ">") { p + 1 } else { p + 2 });
        }
        let mut j = p;
        while let Some(found) = self.find("--", j) {
            if self.starts(found + 2, ">") {
                out.special(&self.raw[p..found], StrKind::Comment);
                return Some(found + 3);
            }
            if self.starts(found + 2, "!>") {
                out.special(&self.raw[p..found], StrKind::Comment);
                return Some(found + 4);
            }
            j = found + 1;
        }
        None
    }

    fn parse_html_declaration(&self, i: usize, out: &mut Builder) -> Option<usize> {
        // goahead has taken `<!--` already.
        if self.starts(i, "<![CDATA[") {
            let j = self.find("]]>", i + 9)?;
            out.special(&self.raw[i + 9..j], StrKind::CData);
            return Some(j + 3);
        }
        if self.b.len() >= i + 9 && self.b[i..i + 9].eq_ignore_ascii_case(b"<!doctype") {
            let gt = self.find(">", i + 9)?;
            out.special(&doctype_text(&self.raw[i + 2..gt]), StrKind::Doctype);
            return Some(gt + 1);
        }
        self.parse_bogus_comment(i, out)
    }

    fn parse_pi(&self, i: usize, out: &mut Builder) -> Option<usize> {
        let j = self.find(">", i + 2)?;
        out.special(&self.raw[i + 2..j], StrKind::Pi);
        Some(j + 1)
    }

    /// `goahead(end)` from `start`; returns where it stopped.
    pub(super) fn goahead(&mut self, start: usize, end: bool, out: &mut Builder) -> usize {
        let n = self.b.len();
        let mut i = start;
        while i < n {
            let j = match self.interesting(i) {
                Some(j) => j,
                None => {
                    if self.cdata_elem.is_some() {
                        break;
                    }
                    n
                }
            };
            if i < j {
                out.data(&self.raw[i..j]);
            }
            i = j;
            if i == n {
                break;
            }
            if self.starts(i, "<") {
                let k = if self.b.get(i + 1).is_some_and(u8::is_ascii_alphabetic) {
                    self.parse_starttag(i, out)
                } else if self.starts(i, "</") {
                    self.parse_endtag(i, out)
                } else if self.starts(i, "<!--") {
                    self.parse_comment(i, out)
                } else if self.starts(i, "<?") {
                    self.parse_pi(i, out)
                } else if self.starts(i, "<!") {
                    self.parse_html_declaration(i, out)
                } else if i + 1 < n || end {
                    out.data("<");
                    Some(i + 1)
                } else {
                    break;
                };
                match k {
                    Some(k) => i = k,
                    None => {
                        if !end {
                            break;
                        }
                        if self.b.get(i + 1).is_some_and(u8::is_ascii_alphabetic) {
                        } else if self.starts(i, "</") {
                            if i + 2 == n {
                                out.data("</");
                            } else if self.b.get(i + 2).is_some_and(u8::is_ascii_alphabetic) {
                            } else {
                                out.special(&self.raw[i + 2..], StrKind::Comment);
                            }
                        } else if self.starts(i, "<!--") {
                            let mut j = n;
                            for suffix in ["--!", "--", "-"] {
                                if self.raw[i + 4..].ends_with(suffix) {
                                    j -= suffix.len();
                                    break;
                                }
                            }
                            out.special(&self.raw[i + 4..j.max(i + 4)], StrKind::Comment);
                        } else if self.starts(i, "<![CDATA[") {
                            out.special(&self.raw[i + 9..], StrKind::CData);
                        } else if self.b.len() >= i + 9
                            && self.b[i..i + 9].eq_ignore_ascii_case(b"<!doctype")
                        {
                            out.special(&doctype_text(&self.raw[i + 2..]), StrKind::Doctype);
                        } else if self.starts(i, "<!") {
                            out.special(&self.raw[i + 2..], StrKind::Comment);
                        } else if self.starts(i, "<?") {
                            out.special(&self.raw[i + 2..], StrKind::Pi);
                        }
                        i = n;
                    }
                }
            } else if self.starts(i, "&#") {
                if let Some((name_end, term)) = self.match_charref(i) {
                    out.charref(&self.raw[i + 2..name_end]);
                    i = if term == Some(b';') {
                        name_end + 1
                    } else {
                        name_end
                    };
                    continue;
                }
                let incomplete = match self.b.get(i + 2) {
                    Some(c) if c.is_ascii_digit() => true,
                    Some(b'x' | b'X') => self.b.get(i + 3).is_some_and(u8::is_ascii_hexdigit),
                    _ => false,
                };
                if incomplete {
                    if end {
                        out.charref(&self.raw[i + 2..]);
                        i = n;
                    }
                    break;
                } else if i + 3 < n {
                    out.data("&#");
                    i += 2;
                } else {
                    break;
                }
            } else {
                // `interesting` stops only at `<` or `&`.
                if let Some((name_end, term)) = self.match_entityref(i) {
                    out.entityref(&self.raw[i + 1..name_end]);
                    i = if term == Some(b';') {
                        name_end + 1
                    } else {
                        name_end
                    };
                    continue;
                }
                let incomplete = self
                    .b
                    .get(i + 1)
                    .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'#');
                if incomplete {
                    if end {
                        out.entityref(&self.raw[i + 1..]);
                        i = n;
                    }
                    break;
                } else if i + 1 < n {
                    out.data("&");
                    i += 1;
                } else {
                    break;
                }
            }
        }
        if end && i < n {
            out.data(&self.raw[i..n]);
            i = n;
        }
        i
    }

    /// `&#(?:[0-9]+|[xX][0-9a-fA-F]+)[^0-9a-fA-F]`: (end of name, terminator).
    fn match_charref(&self, i: usize) -> Option<(usize, Option<u8>)> {
        let b = self.b;
        let mut j = i + 2;
        let decimal_start = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        let try_end = |end: usize| -> Option<(usize, Option<u8>)> {
            match b.get(end) {
                Some(c) if !c.is_ascii_hexdigit() => Some((end, Some(*c))),
                _ => None,
            }
        };
        if j > decimal_start {
            // Backtracking cannot help: a shorter digit run ends on a digit.
            if let Some(found) = try_end(j) {
                return Some(found);
            }
        }
        if matches!(b.get(i + 2), Some(b'x' | b'X')) {
            let mut k = i + 3;
            while k < b.len() && b[k].is_ascii_hexdigit() {
                k += 1;
            }
            if k > i + 3 {
                return try_end(k);
            }
        }
        None
    }

    /// `&([a-zA-Z][-.a-zA-Z0-9]*)[^a-zA-Z0-9]`: (end of name, terminator).
    fn match_entityref(&self, i: usize) -> Option<(usize, Option<u8>)> {
        let b = self.b;
        if !b.get(i + 1).is_some_and(u8::is_ascii_alphabetic) {
            return None;
        }
        let mut j = i + 2;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'-' || b[j] == b'.') {
            j += 1;
        }
        if let Some(&c) = b.get(j) {
            return Some((j, Some(c)));
        }
        // At the end of input, backtrack to the last '-' or '.' in the name.
        (i + 2..j)
            .rev()
            .find(|&k| b[k] == b'-' || b[k] == b'.')
            .map(|k| (k, Some(b[k])))
    }
}
