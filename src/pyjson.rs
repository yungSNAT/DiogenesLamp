//! JSON with Python's semantics: `json.loads` (the C scanner, including its
//! error messages), `json.dumps(..., ensure_ascii=False)`, dict ordering,
//! arbitrary-size integers and Python's cross-type equality.

use indexmap::IndexMap;
use std::fmt::Write as _;

use crate::pystr;

mod parse;
pub use parse::{DecodeError, loads, loads_bytes};

pub type Map = IndexMap<String, Value>;

#[derive(Clone, Debug)]
pub enum Value {
    Null,
    Bool(bool),
    /// An integer that fits i128.
    Int(i128),
    /// A larger integer, as canonical decimal text.
    BigInt(String),
    Float(f64),
    Str(String),
    Array(Vec<Value>),
    Object(Map),
}

impl Value {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&Vec<Value>> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_array_mut(&mut self) -> Option<&mut Vec<Value>> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i128> {
        let Value::Int(i) = self else { return None };
        Some(*i)
    }

    pub fn as_object(&self) -> Option<&Map> {
        match self {
            Value::Object(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_object_mut(&mut self) -> Option<&mut Map> {
        match self {
            Value::Object(map) => Some(map),
            _ => None,
        }
    }

    /// Python truthiness.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::BigInt(_) => true,
            Value::Float(f) => *f != 0.0,
            Value::Str(s) => !s.is_empty(),
            Value::Array(items) => !items.is_empty(),
            Value::Object(map) => !map.is_empty(),
        }
    }

    /// `str(value)` for the scalar types the port inspects that way.
    pub fn py_str(&self) -> String {
        match self {
            Value::Null => "None".into(),
            Value::Bool(true) => "True".into(),
            Value::Bool(false) => "False".into(),
            Value::Int(i) => i.to_string(),
            Value::BigInt(s) => s.clone(),
            Value::Float(f) => pystr::repr_float(*f),
            Value::Str(s) => s.clone(),
            other => dumps(other, Style::Default),
        }
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Str(s.to_string())
    }
}

impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::Str(s)
    }
}

impl From<i64> for Value {
    fn from(i: i64) -> Self {
        Value::Int(i128::from(i))
    }
}

impl From<usize> for Value {
    fn from(i: usize) -> Self {
        Value::Int(i as i128)
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}

impl From<Map> for Value {
    fn from(map: Map) -> Self {
        Value::Object(map)
    }
}

impl From<Vec<Value>> for Value {
    fn from(items: Vec<Value>) -> Self {
        Value::Array(items)
    }
}

/// Exact numeric value of an int or bool, as a sign and decimal magnitude.
fn exact_int(value: &Value) -> Option<(bool, String)> {
    match value {
        Value::Bool(b) => Some((false, if *b { "1" } else { "0" }.into())),
        Value::Int(i) => Some((*i < 0, i.unsigned_abs().to_string())),
        Value::BigInt(s) => Some(match s.strip_prefix('-') {
            Some(rest) => (true, rest.to_string()),
            None => (false, s.clone()),
        }),
        _ => None,
    }
}

fn float_equals_int(f: f64, int: &(bool, String)) -> bool {
    if !f.is_finite() || f.fract() != 0.0 {
        return false;
    }
    let text = format!("{:.0}", f.abs());
    let negative = f < 0.0 && text != "0";
    let (int_negative, digits) = int;
    let int_negative = *int_negative && digits != "0";
    negative == int_negative && text == *digits
}

/// Python `==` between two JSON-derived values.
pub fn py_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| py_eq(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| py_eq(v, w)))
        }
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::Float(f), other) | (other, Value::Float(f)) => {
            exact_int(other).is_some_and(|int| float_equals_int(*f, &int))
        }
        _ => match (exact_int(a), exact_int(b)) {
            (Some((sa, da)), Some((sb, db))) => {
                let za = da == "0";
                (za && db == "0") || (sa == sb && da == db)
            }
            _ => false,
        },
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Style {
    /// `separators=(",", ":")`.
    Compact,
    /// The default `(", ", ": ")`.
    Default,
    /// `indent=n`.
    Indent(usize),
}

/// `json.dumps(value, ensure_ascii=False, ...)`.
pub fn dumps(value: &Value, style: Style) -> String {
    let mut out = String::new();
    write_value(&mut out, value, style, 0);
    out
}

pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    write_str(&mut out, s);
    out
}

pub(crate) fn write_str(out: &mut String, s: &str) {
    out.push('"');
    let mut start = 0;
    for (i, &b) in s.as_bytes().iter().enumerate() {
        let escaped = match b {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0x08 => "\\b",
            0x0c => "\\f",
            0..=0x1f => {
                out.push_str(&s[start..i]);
                let _ = write!(out, "\\u{b:04x}");
                start = i + 1;
                continue;
            }
            _ => continue,
        };
        out.push_str(&s[start..i]);
        out.push_str(escaped);
        start = i + 1;
    }
    out.push_str(&s[start..]);
    out.push('"');
}

pub(crate) fn write_map_compact(out: &mut String, map: &Map) {
    write_object(out, map, Style::Compact, 0);
}

fn float_text(f: f64) -> String {
    if f.is_nan() {
        "NaN".into()
    } else if f.is_infinite() {
        if f > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        }
    } else {
        pystr::repr_float(f)
    }
}

fn write_value(out: &mut String, value: &Value, style: Style, level: usize) {
    let item_sep = match style {
        Style::Compact => ",",
        Style::Default => ", ",
        Style::Indent(_) => ",",
    };
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Int(i) => {
            let _ = write!(out, "{i}");
        }
        Value::BigInt(s) => out.push_str(s),
        Value::Float(f) => out.push_str(&float_text(*f)),
        Value::Str(s) => write_str(out, s),
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(item_sep);
                }
                newline_indent(out, style, level + 1);
                write_value(out, item, style, level + 1);
            }
            newline_indent(out, style, level);
            out.push(']');
        }
        Value::Object(map) => write_object(out, map, style, level),
    }
}

fn write_object(out: &mut String, map: &Map, style: Style, level: usize) {
    let (item_sep, key_sep) = match style {
        Style::Compact => (",", ":"),
        Style::Default => (", ", ": "),
        Style::Indent(_) => (",", ": "),
    };
    if map.is_empty() {
        out.push_str("{}");
        return;
    }
    out.push('{');
    for (i, (key, item)) in map.iter().enumerate() {
        if i > 0 {
            out.push_str(item_sep);
        }
        newline_indent(out, style, level + 1);
        write_str(out, key);
        out.push_str(key_sep);
        write_value(out, item, style, level + 1);
    }
    newline_indent(out, style, level);
    out.push('}');
}

fn newline_indent(out: &mut String, style: Style, level: usize) {
    if let Style::Indent(n) = style {
        out.push('\n');
        out.push_str(&" ".repeat(n * level));
    }
}

/// Build an object from key/value pairs, Python-dict style.
#[macro_export]
macro_rules! obj {
    ($($key:expr => $value:expr),* $(,)?) => {{
        let mut map = $crate::pyjson::Map::new();
        $(map.insert(($key).to_string(), $crate::pyjson::Value::from($value));)*
        map
    }};
}

#[cfg(test)]
mod tests;
