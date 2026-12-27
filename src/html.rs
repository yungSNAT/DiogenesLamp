//! A port of what `BeautifulSoup(html, "html.parser")` does with a page:
//! CPython 3.15's `html.parser` tokenizer (with `convert_charrefs=False`, as
//! bs4 sets it), bs4's tree construction, `get_text`, and the few CSS
//! selectors the parsers use.

use crate::pystr;
use crate::pytables;
use indexmap::IndexMap;
use std::borrow::Cow;
use std::collections::HashMap;

mod builder;
mod charref;
mod tokenizer;

use builder::Builder;
#[cfg(test)]
use charref::unescape;
use charref::{big_number, lookup, numeric_character_reference, unescape_attr};
use tokenizer::Tokenizer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrKind {
    Navigable,
    CData,
    Comment,
    Doctype,
    Declaration,
    Pi,
    Script,
    Stylesheet,
    Template,
    RubyText,
    RubyParen,
}

#[derive(Debug)]
enum Kind {
    Element {
        name: String,
        attrs: Vec<(String, String)>,
    },
    Text {
        text: String,
        kind: StrKind,
    },
}

impl Kind {
    fn element(&self) -> Option<(&str, &[(String, String)])> {
        match self {
            Kind::Element { name, attrs } => Some((name, attrs)),
            Kind::Text { .. } => None,
        }
    }
}

#[derive(Debug)]
struct Node {
    kind: Kind,
    children: Vec<usize>,
}

pub struct Document {
    nodes: Vec<Node>,
}

pub type NodeId = usize;

const VOID: [&str; 24] = [
    "area", "base", "basefont", "bgsound", "br", "col", "command", "embed", "frame", "hr", "image",
    "img", "input", "isindex", "keygen", "link", "menuitem", "meta", "nextid", "param", "source",
    "spacer", "track", "wbr",
];
const CDATA_CONTENT: [&str; 6] = ["script", "style", "xmp", "iframe", "noembed", "noframes"];
const RCDATA_CONTENT: [&str; 2] = ["textarea", "title"];

fn string_container(name: &str) -> Option<StrKind> {
    Some(match name {
        "rt" => StrKind::RubyText,
        "rp" => StrKind::RubyParen,
        "style" => StrKind::Stylesheet,
        "script" => StrKind::Script,
        "template" => StrKind::Template,
        _ => return None,
    })
}

fn is_tag_ws(b: u8) -> bool {
    matches!(b, b'\t' | b'\n' | b'\r' | b'\x0c' | b' ')
}

fn doctype_text(decl: &str) -> String {
    // bs4: decl[len("DOCTYPE "):]
    decl.chars().skip(8).collect()
}

pub fn parse(html: &str) -> Document {
    let mut builder = Builder {
        nodes: vec![Node {
            kind: Kind::Element {
                name: "[document]".into(),
                attrs: Vec::new(),
            },
            children: Vec::new(),
        }],
        stack: vec![0],
        open_counts: HashMap::new(),
        current_data: Vec::new(),
        preserve_stack: Vec::new(),
        container_stack: Vec::new(),
        already_closed_empty: HashMap::new(),
    };
    let mut tokenizer = Tokenizer {
        raw: html,
        b: html.as_bytes(),
        cdata_elem: None,
        escapable: true,
    };
    let stopped = if html.is_empty() {
        0
    } else {
        tokenizer.goahead(0, false, &mut builder)
    };
    tokenizer.goahead(stopped, true, &mut builder);
    builder.end_data(None);
    Document {
        nodes: builder.nodes,
    }
}

fn lowercase_cow(s: &str) -> Cow<'_, str> {
    if s.bytes().all(|b| b.is_ascii() && !b.is_ascii_uppercase()) {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(s.to_lowercase())
    }
}

/// One compound selector: optional tag, classes, attribute equalities.
#[derive(Debug, Default)]
struct Compound<'a> {
    tag: Option<Cow<'a, str>>,
    classes: Vec<&'a str>,
    attrs: Vec<(Cow<'a, str>, &'a str)>,
}

fn parse_selector(selector: &str) -> Vec<Compound<'_>> {
    selector
        .split(',')
        .map(|part| {
            let mut rest = part.trim();
            let mut compound = Compound::default();
            let tag_len = rest.find(['.', '[']).unwrap_or(rest.len());
            if tag_len > 0 {
                compound.tag = Some(lowercase_cow(&rest[..tag_len]));
            }
            rest = &rest[tag_len..];
            while !rest.is_empty() {
                if let Some(after) = rest.strip_prefix('.') {
                    let len = after.find(['.', '[']).unwrap_or(after.len());
                    compound.classes.push(&after[..len]);
                    rest = &after[len..];
                } else if let Some(after) = rest.strip_prefix('[') {
                    let close = after.find(']').unwrap_or(after.len());
                    let (name, value) = after[..close]
                        .split_once('=')
                        .unwrap_or((&after[..close], ""));
                    compound
                        .attrs
                        .push((lowercase_cow(name), value.trim_matches('"')));
                    rest = after.get(close + 1..).unwrap_or("");
                } else {
                    break;
                }
            }
            compound
        })
        .collect()
}

/// Python IGNORECASE equality for an attribute value against an ASCII
/// pattern, with `$` allowing one trailing newline.
fn type_value_matches(value: &str, pattern: &str) -> bool {
    let ci_eq = |value: &str| {
        let mut vc = value.chars();
        for p in pattern.chars() {
            let Some(v) = vc.next() else { return false };
            let ok = v == p
                || (v.is_ascii() && v.eq_ignore_ascii_case(&p))
                || matches!(
                    (p.to_ascii_lowercase(), v),
                    ('i', '\u{130}' | '\u{131}') | ('s', '\u{17f}') | ('k', '\u{212a}')
                );
            if !ok {
                return false;
            }
        }
        vc.next().is_none()
    };
    ci_eq(value) || value.strip_suffix('\n').is_some_and(ci_eq)
}

impl Document {
    pub fn root(&self) -> NodeId {
        0
    }

    fn element(&self, id: NodeId) -> Option<(&str, &[(String, String)])> {
        self.nodes[id].kind.element()
    }

    /// `tag.get(key)` when it is a plain string (class-like attributes are lists).
    pub fn attr(&self, id: NodeId, key: &str) -> Option<&str> {
        let (name, attrs) = self.element(id)?;
        if is_multi_valued(name, key) {
            return None;
        }
        attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    fn matches(&self, id: NodeId, compound: &Compound<'_>) -> bool {
        let Some((name, attrs)) = self.element(id) else {
            return false;
        };
        if compound.tag.as_deref().is_some_and(|t| t != name) {
            return false;
        }
        if !compound.classes.is_empty() {
            let Some((_, class_value)) = attrs.iter().find(|(k, _)| k == "class") else {
                return false;
            };
            let has_all_classes = compound.classes.iter().all(|&wanted| {
                !wanted.is_empty() && class_value.split(pystr::is_space).any(|tok| tok == wanted)
            });
            if !has_all_classes {
                return false;
            }
        }
        compound.attrs.iter().all(|(key, want)| {
            let key: &str = key;
            let want: &str = want;
            attrs
                .iter()
                .find(|(k, _)| k.as_str() == key)
                .is_some_and(|(_, v)| {
                    if key == "type" {
                        type_value_matches(v, want)
                    } else {
                        v.as_str() == want
                    }
                })
        })
    }

    /// Calls `visit` on every node below `id` in document order, stopping early
    /// when `visit` returns `true`. Iterative, because scraped pages choose the
    /// nesting depth.
    fn find_descendant(&self, id: NodeId, mut visit: impl FnMut(NodeId) -> bool) -> Option<NodeId> {
        let mut pending: Vec<NodeId> = self.nodes[id].children.iter().rev().copied().collect();
        while let Some(node) = pending.pop() {
            if visit(node) {
                return Some(node);
            }
            pending.extend(self.nodes[node].children.iter().rev());
        }
        None
    }

    /// Every node below `id` in document order. Iterative, because scraped
    /// pages choose the nesting depth.
    fn descendants(&self, id: NodeId, out: &mut Vec<NodeId>) {
        let mut pending: Vec<NodeId> = self.nodes[id].children.iter().rev().copied().collect();
        while let Some(node) = pending.pop() {
            out.push(node);
            pending.extend(self.nodes[node].children.iter().rev());
        }
    }

    /// `scope.select(selector)`.
    pub fn select(&self, scope: NodeId, selector: &str) -> Vec<NodeId> {
        let compounds = parse_selector(selector);
        let mut out = Vec::new();
        self.find_descendant(scope, |id| {
            if compounds.iter().any(|c| self.matches(id, c)) {
                out.push(id);
            }
            false
        });
        out
    }

    /// `scope.select_one(selector)`, stopping at the first match in document order.
    pub fn select_one(&self, scope: NodeId, selector: &str) -> Option<NodeId> {
        let compounds = parse_selector(selector);
        self.find_descendant(scope, |id| compounds.iter().any(|c| self.matches(id, c)))
    }

    /// `tag.get_text(separator, strip=strip)`.
    pub fn get_text(&self, id: NodeId, separator: &str, strip: bool) -> String {
        let wanted: &[StrKind] = match self
            .element(id)
            .and_then(|(name, _)| string_container(name))
        {
            Some(StrKind::Script) => &[StrKind::Script],
            Some(StrKind::Stylesheet) => &[StrKind::Stylesheet],
            Some(StrKind::Template) => &[StrKind::Template],
            Some(StrKind::RubyText) => &[StrKind::RubyText],
            Some(StrKind::RubyParen) => &[StrKind::RubyParen],
            _ => &[StrKind::Navigable, StrKind::CData],
        };
        let mut all = Vec::new();
        self.descendants(id, &mut all);
        let mut parts: Vec<&str> = Vec::new();
        for node in all {
            if let Kind::Text { text, kind } = &self.nodes[node].kind
                && wanted.contains(kind)
            {
                let piece = if strip {
                    pystr::strip(text)
                } else {
                    text.as_str()
                };
                if strip && piece.is_empty() {
                    continue;
                }
                parts.push(piece);
            }
        }
        parts.join(separator)
    }
}

fn is_multi_valued(tag: &str, key: &str) -> bool {
    matches!(key, "class" | "accesskey" | "dropzone")
        || matches!(
            (tag, key),
            ("a" | "link", "rel" | "rev")
                | ("td" | "th", "headers")
                | ("form", "accept-charset")
                | ("object", "archive")
                | ("area", "rel")
                | ("icon", "sizes")
                | ("iframe", "sandbox")
                | ("output", "for")
        )
}

#[cfg(test)]
mod tests {
    // Every start tag of up to 6 characters after `<a` from the characters
    // the attribute grammar turns on, checked by parse_starttag's assertion.
    #[test]
    fn start_tags_end_at_their_closing_bracket() {
        const ALPHABET: &[u8] = b"a =/>'\"\t";
        let mut tail = Vec::new();
        for len in 0..=6u32 {
            for mut n in 0..ALPHABET.len().pow(len) {
                tail.clear();
                for _ in 0..len {
                    tail.push(ALPHABET[n % ALPHABET.len()]);
                    n /= ALPHABET.len();
                }
                let text = format!("<a{}", String::from_utf8_lossy(&tail));
                super::parse(&text);
            }
        }
    }

    use super::*;

    fn text(html: &str) -> String {
        let doc = parse(html);
        doc.get_text(doc.root(), "", false)
    }

    #[test]
    fn quirks_match_bs4() {
        assert_eq!(text("<p>a&#12b\nc d<b>x</b>"), "a\u{c}b");
        assert_eq!(text("<p>&#xAZ q"), "\nZ q");
        assert_eq!(
            text("<p>x &amp. y &amp;z &copy &notarealentity; &#150; &#0; &#x110000;"),
            "x &amp. y &z \u{a9} &notarealentity \u{2013} \u{fffd} \u{fffd}"
        );
        assert_eq!(
            text("<div>a<script>b</script><template>c<i>d</i></template><rt>e</rt>f</div>"),
            "af"
        );
        assert_eq!(text("<img src=x>after</img>tail<br/>end"), "aftertailend");
        assert_eq!(text("<p>  \n  </p><pre>  </pre>"), "\n  ");
        assert_eq!(
            text("<!-- c --><!DOCTYPE html><![CDATA[cd]]><?pi x?>text"),
            "cdtext"
        );
        assert_eq!(text("<a href=\"/albums/1\" title=\"t <b>\">x</a"), "x");
        assert_eq!(text("<p>&#x41;&#65;&#65x&lt;&ltx</p>"), "AAAx<&ltx");
    }

    #[test]
    fn attributes_match_html_parser() {
        let doc = parse("<p a=\"1\" a=\"2\" b c='x' d= e=\"&amp;&lt=&#65;\">t</p>");
        let p = doc.select_one(doc.root(), "p").unwrap();
        assert_eq!(doc.attr(p, "a"), Some("2"));
        assert_eq!(doc.attr(p, "b"), Some(""));
        assert_eq!(doc.attr(p, "c"), Some("x"));
        assert_eq!(doc.attr(p, "d"), Some("e=\"&&lt=A\""));
    }

    #[test]
    fn type_attribute_is_case_insensitive() {
        let doc = parse(
            "<script type=\"application/ld+json\n\">1</script><script type=\"APPLICATION/LD+JSON\">2</script>\
             <script type=\"appl\u{131}cation/ld+json\">3</script><script type=\"x\">4</script>",
        );
        let found: Vec<String> = doc
            .select(doc.root(), "script[type=\"application/ld+json\"]")
            .into_iter()
            .map(|id| doc.get_text(id, "", false))
            .collect();
        assert_eq!(found, ["1", "2", "3"]);
    }

    // What CPython 3.15's html.unescape returns for each input.
    #[test]
    fn unescape_matches_html_unescape() {
        for (input, expected) in [
            ("plain", "plain"),
            ("a&amp;b&lt", "a&b<"),
            ("&#1;x", "x"),
            ("&#128;&#x41;", "\u{20ac}A"),
            ("&notit;", "\u{ac}it;"),
            ("&zzzz;", "&zzzz;"),
            ("&#;", "&#;"),
            ("&#x;", "&#x;"),
            ("&;", "&;"),
            ("&", "&"),
            ("&amp", "&"),
        ] {
            assert_eq!(unescape(input), expected, "{input:?}");
        }
    }

    #[test]
    fn selectors_match_tags_classes_and_attributes() {
        let doc = parse(
            "<a class='x y' href='/1' rel='next' title='t'>1</a>\
             <a class='x' href='/2'>2</a><td headers='h'>3</td>",
        );
        let texts = |selector: &str| -> Vec<String> {
            doc.select(doc.root(), selector)
                .into_iter()
                .map(|id| doc.get_text(id, "", false))
                .collect()
        };
        assert_eq!(texts("a.x"), ["1", "2"]);
        assert_eq!(texts("a.x.y"), ["1"]);
        assert_eq!(texts("a[href=\"/2\"]"), ["2"]);
        assert_eq!(texts("a[href=/3]"), Vec::<String>::new());
        assert_eq!(texts("A.y, td"), ["1", "3"]);
        // Not bs4 parity: SoupSieve rejects this selector and the one with
        // an unquoted "/3" above. The subset only ever gets parse.rs's fixed
        // selectors, and this pins that it ignores trailing text rather than
        // looping or panicking.
        assert_eq!(texts("a[href=\"/1\"]junk"), ["1"]);
        let first = doc.select_one(doc.root(), "a").unwrap();
        assert_eq!(doc.attr(first, "title"), Some("t"));
        assert_eq!(doc.attr(first, "missing"), None);
        // bs4 keeps multi-valued attributes as lists, so they are not strings.
        assert_eq!(doc.attr(first, "rel"), None);
        assert_eq!(doc.attr(first, "class"), None);
        let td = doc.select_one(doc.root(), "td").unwrap();
        assert_eq!(doc.attr(td, "headers"), None);
    }

    fn reference_select(doc: &Document, scope: NodeId, selector: &str) -> Vec<NodeId> {
        let compounds = parse_selector(selector);
        let mut all = Vec::new();
        doc.descendants(scope, &mut all);
        all.into_iter()
            .filter(|&id| {
                let Some((name, attrs)) = doc.element(id) else {
                    return false;
                };
                let classes: Vec<&str> = attrs
                    .iter()
                    .find(|(k, _)| k == "class")
                    .map(|(_, v)| v.split(pystr::is_space).filter(|s| !s.is_empty()).collect())
                    .unwrap_or_default();
                compounds.iter().any(|c| {
                    c.tag.as_deref().is_none_or(|t| t == name)
                        && c.classes.iter().all(|cls| classes.contains(cls))
                        && c.attrs.iter().all(|(key, want)| {
                            let key: &str = key;
                            let want: &str = want;
                            attrs
                                .iter()
                                .find(|(k, _)| k.as_str() == key)
                                .is_some_and(|(_, v)| {
                                    if key == "type" {
                                        type_value_matches(v, want)
                                    } else {
                                        v.as_str() == want
                                    }
                                })
                        })
                })
            })
            .collect()
    }

    #[test]
    fn select_and_select_one_match_reference() {
        let html = concat!(
            "<div id='outer' class='card  alpha'>",
            "<div class='nested'><span id='s1' class='\talpha\n\rbeta\x0cgamma\u{00a0}'>1</span>",
            "<a id='a1' class='  link   beta  ' href='/1'>2</a></div>",
            "<p id='p1' class='empty'></p><p id='p2' class=''></p><p id='p3'>3</p>",
            "<span id='s2' class='alpha delta'>4</span>",
            "<b id='b1' class='dup dup'>5</b>",
            "<script id='sc1' type='APPLICATION/LD+JSON'>{}</script></div>",
            "<section id='none'><em id='e1'>x</em></section><div id='empty'></div>",
        );
        let doc = parse(html);
        let selectors = [
            "span",
            "span.alpha",
            ".beta.alpha",
            ".gamma",
            "a.link.beta",
            "a.link[href=\"/1\"]",
            "script[type=\"application/ld+json\"]",
            "A.LINK, SPAN.DELTA",
            ".delta, .alpha",
            ".dup",
            "p.",
            ".",
            "div.card.",
            ".missing",
            "span.alpha.missing",
            "p.empty",
            "DIV.CARD",
            "em.nope, span.nope",
        ];
        let mut scopes = vec![doc.root()];
        doc.descendants(doc.root(), &mut scopes);
        for scope in scopes {
            for sel in selectors {
                let expected = reference_select(&doc, scope, sel);
                assert_eq!(
                    doc.select(scope, sel),
                    expected,
                    "select mismatch for scope={scope} sel={sel:?}"
                );
                assert_eq!(
                    doc.select_one(scope, sel),
                    expected.first().copied(),
                    "select_one mismatch for scope={scope} sel={sel:?}"
                );
            }
        }
    }

    #[test]
    fn select_one_skips_scope_and_returns_first_in_doc_order() {
        let html = concat!(
            "<div id='outer' class='card'>",
            "<span id='s1' class='\talpha\n\rbeta\x0cgamma\u{00a0}'>1</span>",
            "<span id='s2' class='delta'>2</span></div>",
        );
        let doc = parse(html);
        let id_of = |scope, sel| doc.select_one(scope, sel).and_then(|id| doc.attr(id, "id"));
        assert_eq!(id_of(doc.root(), ".delta, .alpha"), Some("s1"));
        assert_eq!(id_of(doc.root(), ".gamma"), Some("s1"));
        assert_eq!(
            doc.select_one(doc.root(), "div.card")
                .and_then(|outer| doc.select_one(outer, "div.card")),
            None,
            "scope itself must not match"
        );
        assert_eq!(doc.select(doc.root(), "\u{130}"), Vec::<NodeId>::new());
        assert_eq!(doc.select_one(doc.root(), "\u{130}"), None);
        assert_eq!(
            doc.select_one(doc.root(), "DIV.card"),
            doc.select(doc.root(), "div.card").first().copied()
        );
    }

    #[test]
    fn select_handles_uppercase_attribute_names() {
        let doc = parse("<script type='application/ld+json'>1</script>");
        assert_eq!(
            doc.select_one(doc.root(), "SCRIPT[TYPE=\"application/ld+json\"]")
                .map(|id| doc.get_text(id, "", false)),
            Some("1".to_string())
        );
    }
}
