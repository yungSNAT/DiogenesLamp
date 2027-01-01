// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Parsers for Yupoo album list pages and album pages.

use std::sync::LazyLock;

use regex::Regex;

use crate::html::{self, Document, NodeId};
use crate::pyjson::{self, Map, Value};
use crate::pystr;
use crate::schema::is_album_id;

/// Python's `\s` as a class body.
const PY_SPACE: &str = r"\t\n\x0b\x0c\r\x1c-\x20\x{85}\x{a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}";
const AMOUNT: &str = r"(?:[0-9]{1,3}(?:,[0-9]{3})+|[0-9]+)(?:\.[0-9]+)?";

enum Marker {
    Symbol,
    CodeBefore,
    CodeAfter,
    LeadingP,
    TrailingP,
}

static PRICE_PATTERNS: LazyLock<[(Marker, Regex); 6]> = LazyLock::new(|| {
    use Marker::{CodeAfter, CodeBefore, LeadingP, Symbol, TrailingP};

    let code = "(?:[rR][mM][bB]|[yY][uU][aA][nN])";
    [
        (Symbol, format!("(?:¥|￥)[{PY_SPACE}]*({AMOUNT})")),
        (CodeBefore, format!("{code}[{PY_SPACE}]*({AMOUNT})")),
        (Symbol, format!("({AMOUNT})[{PY_SPACE}]*(?:元|块)")),
        (CodeAfter, format!("({AMOUNT})[{PY_SPACE}]*{code}")),
        (LeadingP, "[pP]([0-9]{2,4})".into()),
        (TrailingP, "([0-9]{2,4})[pP]".into()),
    ]
    .map(|(marker, re)| (marker, Regex::new(&re).expect("price pattern compiles")))
});

/// Whole yuan, rounded half up, within the catalogue range 10..=99999.
fn cny_amount(raw: &str) -> Option<i64> {
    let raw = raw.replace(',', "");
    let (int_part, frac) = raw.split_once('.').unwrap_or((&raw, ""));
    let int_part = int_part.trim_start_matches('0');
    if int_part.len() > 6 {
        return None;
    }
    let mut amount: i64 = if int_part.is_empty() {
        0
    } else {
        int_part.parse().ok()?
    };
    if frac.bytes().next().is_some_and(|d| d >= b'5') {
        amount += 1;
    }
    (10..=99999).contains(&amount).then_some(amount)
}

struct Price<'a> {
    amount: i64,
    token: &'a str,
    rule: &'static str,
}

/// Pattern priority precedes position in the text. A rejected prefix cannot
/// recur inside its amount, and a suffix inside a digit run has no word break.
fn prices(text: &str) -> impl Iterator<Item = Price<'_>> {
    PRICE_PATTERNS.iter().flat_map(move |(marker, re)| {
        re.captures_iter(text).filter_map(move |caps| {
            let token = caps.get(0)?;
            let before = text[..token.start()].chars().next_back();
            let after = text[token.end()..].chars().next();
            let start = !before.is_some_and(pystr::is_word);
            let end = !after.is_some_and(pystr::is_word);
            let rule = match marker {
                Marker::Symbol => Some("currency"),
                Marker::CodeBefore => start.then_some("currency"),
                Marker::CodeAfter => end.then_some("currency"),
                Marker::LeadingP => {
                    (start && !after.is_some_and(|c| c.is_ascii_digit())).then_some("shorthand")
                }
                Marker::TrailingP => (start && end).then_some("shorthand"),
            }?;
            Some(Price {
                amount: cny_amount(&caps[1])?,
                token: token.as_str(),
                rule,
            })
        })
    })
}

/// The matched token and rule, with competing amounts made explicit.
pub fn price_evidence(text: &str) -> Map {
    let mut prices = prices(text);
    let Some(first) = prices.next() else {
        return Map::new();
    };
    let mut candidates = vec![first.amount];
    for price in prices {
        if !candidates.contains(&price.amount) {
            candidates.push(price.amount);
            if candidates.len() == 10 {
                break;
            }
        }
    }
    Map::from([
        ("amount".into(), first.amount.into()),
        ("token".into(), pystr::prefix_chars(first.token, 100).into()),
        ("rule".into(), first.rule.into()),
        (
            "candidates".into(),
            Value::Array(candidates.into_iter().map(Value::from).collect()),
        ),
    ])
}

/// Price in CNY from title or description text, or 0.
pub fn parse_price(text: &str) -> i64 {
    prices(text).next().map_or(0, |price| price.amount)
}

#[derive(Clone, Debug, PartialEq)]
pub struct AlbumStub {
    pub id: String,
    pub title: String,
    pub thumb_url: String,
    pub photo_count: i128,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AlbumDetail {
    pub title: String,
    pub description: String,
    pub category: String,
    pub photo_count: i128,
    pub date_published: String,
    pub date_modified: String,
    pub price: i64,
}

fn absolute(url: &str) -> String {
    match url.strip_prefix("//") {
        Some(rest) => format!("https://{rest}"),
        None => url.to_string(),
    }
}

/// `re.search(r"\d+", text)` with Unicode digits, as an int.
fn first_int(text: &str) -> i128 {
    let mut digits = String::new();
    for c in text.chars() {
        if pystr::decimal_value(c).is_some() {
            digits.push(c);
        } else if !digits.is_empty() {
            break;
        }
    }
    pystr::parse_int(&digits).unwrap_or(0)
}

/// `/albums/(\d+)` searched anywhere, with Unicode digits.
pub fn album_href_id(href: &str) -> Option<String> {
    let mut search = href;
    while let Some(pos) = search.find("/albums/") {
        let rest = &search[pos + 8..];
        let id: String = rest
            .chars()
            .take_while(|&c| pystr::decimal_value(c).is_some())
            .collect();
        if !id.is_empty() {
            return Some(id);
        }
        search = &search[pos + 1..];
    }
    None
}

fn is_placeholder(url: &str) -> bool {
    url.rsplit('/').next() == Some("im_photo_album.png")
}

fn card_thumb(doc: &Document, card: NodeId) -> String {
    for selector in ["img.album__img", "img.album3__img", "img"] {
        for img in doc.select(card, selector) {
            for attr in ["data-src", "data-origin-src", "src"] {
                let value = pystr::strip(doc.attr(img, attr).unwrap_or(""));
                if value.is_empty() || value.starts_with("data:") || is_placeholder(value) {
                    continue;
                }
                return absolute(value);
            }
        }
    }
    String::new()
}

pub fn parse_album_list(html_text: &str) -> Vec<AlbumStub> {
    let doc = html::parse(html_text);
    let mut stubs = Vec::new();
    for card in doc.select(doc.root(), "a.album__main, a.album3__main") {
        // One ID the catalogue refuses would make the seller's shard unreadable.
        let id = album_href_id(doc.attr(card, "href").unwrap_or(""));
        let Some(id) = id.filter(|id| is_album_id(id)) else {
            continue;
        };
        let title_attr = doc.attr(card, "title").unwrap_or("");
        let title = if title_attr.is_empty() {
            doc.select_one(card, ".album__title")
                .map(|el| doc.get_text(el, "", true))
                .unwrap_or_default()
        } else {
            title_attr.to_string()
        };
        let count = doc
            .select_one(card, ".album__count, .album__photonumber")
            .map(|el| doc.get_text(el, "", false))
            .unwrap_or_default();
        stubs.push(AlbumStub {
            id,
            title: pystr::strip(&title).to_string(),
            thumb_url: card_thumb(&doc, card),
            photo_count: first_int(&count),
        });
    }
    stubs
}

fn ld_json_objects(doc: &Document) -> Vec<Map> {
    let mut objects = Vec::new();
    for script in doc.select(doc.root(), "script[type=\"application/ld+json\"]") {
        let Ok(payload) = pyjson::loads(&doc.get_text(script, "", false)) else {
            continue;
        };
        let mut queue = std::collections::VecDeque::from([payload]);
        while let Some(node) = queue.pop_front() {
            match node {
                Value::Array(items) => queue.extend(items),
                Value::Object(map) => {
                    if let Some(graph @ (Value::Array(_) | Value::Object(_))) = map.get("@graph") {
                        queue.push_back(graph.clone());
                    }
                    objects.push(map);
                }
                _ => {}
            }
        }
    }
    objects
}

/// `^\d{4}-\d{2}-\d{2}` with Unicode digits.
fn date_shaped(value: &str) -> bool {
    let chars: Vec<char> = value.chars().take(10).collect();
    chars.len() == 10
        && chars.iter().enumerate().all(|(i, &c)| {
            if i == 4 || i == 7 {
                c == '-'
            } else {
                pystr::decimal_value(c).is_some()
            }
        })
}

fn dates_from_ld_json(doc: &Document) -> (String, String) {
    let (mut published, mut modified) = (String::new(), String::new());
    for node in ld_json_objects(doc) {
        for (key, slot) in [
            ("datePublished", &mut published),
            ("dateModified", &mut modified),
        ] {
            if slot.is_empty() {
                let value = match node.get(key) {
                    Some(v) if v.truthy() => v.py_str(),
                    _ => String::new(),
                };
                if date_shaped(&value) {
                    *slot = value;
                }
            }
        }
        if !published.is_empty() && !modified.is_empty() {
            break;
        }
    }
    (published, modified)
}

pub fn parse_album_page(html_text: &str) -> AlbumDetail {
    let doc = html::parse(html_text);
    let root = doc.root();
    let title = match doc.select_one(root, ".showalbumheader__gallerytitle") {
        Some(el) => {
            let name = doc.attr(el, "data-name").unwrap_or("");
            if name.is_empty() {
                doc.get_text(el, "", true)
            } else {
                name.to_string()
            }
        }
        None => String::new(),
    };
    let description = doc
        .select_one(root, ".showalbumheader__gallerysubtitle")
        .map(|el| doc.get_text(el, "\n", true))
        .unwrap_or_default();
    let category = doc
        .select_one(root, ".showalbumheader__categorieslink")
        .map(|el| doc.get_text(el, "", true))
        .unwrap_or_default();
    let count = doc
        .select_one(root, ".showalbumheader__gallerycount")
        .map(|el| doc.get_text(el, "", false))
        .unwrap_or_default();
    let (published, modified) = dates_from_ld_json(&doc);
    let price = parse_price(&format!("{title} {description}"));
    AlbumDetail {
        title: pystr::strip(&title).to_string(),
        description,
        category,
        photo_count: first_int(&count),
        date_published: published,
        date_modified: modified,
        price,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // What the Python parser this was ported from (55dc447^, CPython 3.15.0) gives.
    #[test]
    fn price_evidence_matches_python() {
        for (text, expected) in [
            ("xRMB120", "{}"),
            (
                "ap120 p130",
                "{\"amount\": 130, \"token\": \"p130\", \"rule\": \"shorthand\", \"candidates\": [130]}",
            ),
            ("\u{e9}180p", "{}"),
            ("\u{a5}1234567", "{}"),
            ("\u{a5}0.5", "{}"),
            (
                "\u{a5}0009.5",
                "{\"amount\": 10, \"token\": \"\u{a5}0009.5\", \"rule\": \"currency\", \"candidates\": [10]}",
            ),
            ("\u{a5}99999.5", "{}"),
            (
                "180rmbx 190rmb",
                "{\"amount\": 190, \"token\": \"190rmb\", \"rule\": \"currency\", \"candidates\": [190]}",
            ),
            ("p12345", "{}"),
            (
                "\u{a5}\u{a0}180",
                "{\"amount\": 180, \"token\": \"\u{a5}\u{a0}180\", \"rule\": \"currency\", \"candidates\": [180]}",
            ),
            (
                "180\u{3000}\u{5143}",
                "{\"amount\": 180, \"token\": \"180\u{3000}\u{5143}\", \"rule\": \"currency\", \"candidates\": [180]}",
            ),
            (
                "RMB 1,280.49",
                "{\"amount\": 1280, \"token\": \"RMB 1,280.49\", \"rule\": \"currency\", \"candidates\": [1280]}",
            ),
            (
                "\u{a5}180 220\u{5143} P300",
                "{\"amount\": 180, \"token\": \"\u{a5}180\", \"rule\": \"currency\", \"candidates\": [180, 220, 300]}",
            ),
            (
                "70P P60 50yuan 40元 RMB30 ¥20 ¥20",
                r#"{"amount": 20, "token": "¥20", "rule": "currency", "candidates": [20, 30, 40, 50, 60, 70]}"#,
            ),
            (
                "P10 P11 P12 P13 P14 P15 P16 P17 P18 P19 P20",
                r#"{"amount": 10, "token": "P10", "rule": "shorthand", "candidates": [10, 11, 12, 13, 14, 15, 16, 17, 18, 19]}"#,
            ),
        ] {
            let evidence = pyjson::dumps(&price_evidence(text).into(), pyjson::Style::Default);
            assert_eq!(evidence, expected, "{text}");
        }
    }

    #[test]
    fn album_links_match_python() {
        for (href, expected) in [
            ("/albums/123?uid=1", Some("123")),
            ("/albums/abc/albums/45", Some("45")),
            ("/albums/", None),
            (
                "https://x.yupoo.com/albums/\u{661}\u{662}\u{663}",
                Some("\u{661}\u{662}\u{663}"),
            ),
            ("/category/1", None),
        ] {
            assert_eq!(album_href_id(href).as_deref(), expected, "{href}");
        }
    }

    #[test]
    fn photo_counts_match_python() {
        for (text, expected) in [
            ("12 photos", 12),
            ("ab12cd34", 12),
            ("", 0),
            ("x", 0),
            ("\u{663} photos", 3),
        ] {
            assert_eq!(first_int(text), expected, "{text}");
        }
    }

    #[test]
    fn prices_match_python() {
        for (text, amount) in [
            ("Nike Tech Fleece ¥180 Black", 180),
            ("Stussy Tee ￥150 White", 150),
            ("Bape Hoodie 220元 M-XXL", 220),
            ("Balenciaga Shoes P350 40-45", 350),
            ("Prada Jacket 420P New", 420),
            ("Arcteryx 380 RMB", 380),
            ("Plain Title No Price", 0),
            ("Size 180cm height", 0),
            ("Micro price 5", 0),
            ("Nike Tech Fleece ¥180.50 Black", 181),
            ("180.50 yuan", 181),
            ("Jacket ¥1,280", 1280),
            ("¥180黑色", 180),
            ("黑色180元新款", 180),
            ("¥5 ¥180", 180),
            ("¥8.8 ¥180", 180),
            ("¥100000 then ¥180", 180),
            ("xP123 P40", 40),
            ("P12345 P31", 31),
            ("a220P 72P", 72),
            ("125P中 72P", 72),
            ("aRMB50 76yuan", 76),
            ("75yuanx 98 RMB", 98),
            ("P58中", 58),
            ("P70 85元 RMB40 ¥30", 30),
        ] {
            assert_eq!(parse_price(text), amount, "{text}");
        }
    }
}
