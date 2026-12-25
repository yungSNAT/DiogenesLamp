use super::parse::MAX_DEPTH;
use super::*;

fn err(text: &str) -> String {
    loads(text).unwrap_err().0
}

// The accessors and str() on the types a caller meets.
#[test]
fn accessors_and_str_by_type() {
    let mut number = Value::Int(1);
    assert!(number.as_array_mut().is_none());
    assert!(number.as_object_mut().is_none());
    assert_eq!((number.as_int(), Value::Null.as_int()), (Some(1), None));
    for (value, text) in [
        (Value::Null, "None"),
        (Value::Bool(true), "True"),
        (Value::Bool(false), "False"),
        (Value::Int(-3), "-3"),
        (
            Value::BigInt("123456789012345678901234567890123456789012".into()),
            "123456789012345678901234567890123456789012",
        ),
        (Value::Float(0.5), "0.5"),
        (Value::Str("s".into()), "s"),
        (Value::Array(vec![Value::Int(1)]), "[1]"),
    ] {
        assert_eq!(value.py_str(), text);
    }
    assert_eq!(DecodeError("bad".into()).to_string(), "bad");
}

// Python's == between floats and ints of any size.
#[test]
fn floats_equal_ints_only_at_the_same_whole_value() {
    let big = |s: &str| Value::BigInt(s.into());
    let sextillion = "1000000000000000000000";
    assert!(py_eq(&Value::Float(1e21), &big(sextillion)));
    assert!(py_eq(&big(&format!("-{sextillion}")), &Value::Float(-1e21)));
    assert!(!py_eq(&Value::Float(1e21), &big(&format!("-{sextillion}"))));
    assert!(!py_eq(&Value::Float(f64::INFINITY), &Value::Int(1)));
    assert!(!py_eq(&Value::Float(0.5), &Value::Int(0)));
}

#[test]
fn errors_match_the_c_scanner() {
    let cases = [
        (
            "\"a\u{1}\"",
            "Invalid control character at: line 1 column 3 (char 2)",
        ),
        (
            "{\"a\" 1}",
            "Expecting ':' delimiter: line 1 column 6 (char 5)",
        ),
        (
            "{\"a\":1,}",
            "Illegal trailing comma before end of object: line 1 column 7 (char 6)",
        ),
        (
            "[1,]",
            "Illegal trailing comma before end of array: line 1 column 3 (char 2)",
        ),
        ("[1 2]", "Expecting ',' delimiter: line 1 column 4 (char 3)"),
        (
            "{1:2}",
            "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
        ),
        ("\"\\x\"", "Invalid \\escape: line 1 column 2 (char 1)"),
        (
            "\"\\u12\"",
            "Invalid \\uXXXX escape: line 1 column 3 (char 2)",
        ),
        ("", "Expecting value: line 1 column 1 (char 0)"),
        ("  ", "Expecting value: line 1 column 3 (char 2)"),
        ("[1] x", "Extra data: line 1 column 5 (char 4)"),
        ("01", "Extra data: line 1 column 2 (char 1)"),
        ("1.", "Extra data: line 1 column 2 (char 1)"),
        (
            "\"abc",
            "Unterminated string starting at: line 1 column 1 (char 0)",
        ),
        ("{\"a\":}", "Expecting value: line 1 column 6 (char 5)"),
        ("[", "Expecting value: line 1 column 2 (char 1)"),
        (
            "{",
            "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
        ),
        (
            "{\"a\"",
            "Expecting ':' delimiter: line 1 column 5 (char 4)",
        ),
        (
            "{\"a\":1",
            "Expecting ',' delimiter: line 1 column 7 (char 6)",
        ),
        (
            "\u{feff}{}",
            "Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)",
        ),
        ("[1,\n2,\n x]", "Expecting value: line 3 column 2 (char 8)"),
        (
            "{\"a\":1,\"b\"}",
            "Expecting ':' delimiter: line 1 column 11 (char 10)",
        ),
        ("[,]", "Expecting value: line 1 column 2 (char 1)"),
        (
            "\"\\",
            "Unterminated string starting at: line 1 column 1 (char 0)",
        ),
        (
            "{\"a\" : 1 , }",
            "Illegal trailing comma before end of object: line 1 column 10 (char 9)",
        ),
        (
            "[1 ,]",
            "Illegal trailing comma before end of array: line 1 column 4 (char 3)",
        ),
        ("1e", "Extra data: line 1 column 2 (char 1)"),
        ("1.5e", "Extra data: line 1 column 4 (char 3)"),
        ("[1e]", "Expecting ',' delimiter: line 1 column 3 (char 2)"),
        ("[-NaN]", "Expecting value: line 1 column 2 (char 1)"),
        ("1\n\n2", "Extra data: line 3 column 1 (char 3)"),
        (
            "{\"a\": 1, 2}",
            "Expecting property name enclosed in double quotes: line 1 column 10 (char 9)",
        ),
        // Not CPython's: it keeps the lone surrogate the escape names.
        (
            "\"\\ud800abcdefgh\"",
            "lone surrogate \\ud800 is not supported: line 1 column 2 (char 1)",
        ),
    ];
    for (text, expected) in cases {
        assert_eq!(err(text), expected, "{text:?}");
    }
}

#[test]
fn values_and_dumps_match_python() {
    let value = loads("{\"a\":1,\"a\":2,\"b\":3}").unwrap();
    assert_eq!(dumps(&value, Style::Default), "{\"a\": 2, \"b\": 3}");
    let value = loads("[-0, -0.0, 1E5, 1e-7, 1e400, 123456789012345678901234567890]").unwrap();
    assert_eq!(
        dumps(&value, Style::Compact),
        "[0,-0.0,100000.0,1e-07,Infinity,123456789012345678901234567890]"
    );
    let value =
        loads("{\"a\": [], \"b\": {}, \"c\": [1, {\"d\": \"\u{e9}\u{7f}\\u001f\u{2028}\"}]}")
            .unwrap();
    assert_eq!(
        dumps(&value, Style::Indent(2)),
        "{\n  \"a\": [],\n  \"b\": {},\n  \"c\": [\n    1,\n    {\n      \"d\": \"\u{e9}\u{7f}\\u001f\u{2028}\"\n    }\n  ]\n}"
    );
}

#[test]
fn python_equality_crosses_numeric_types() {
    assert!(py_eq(&Value::Int(1), &Value::Float(1.0)));
    assert!(py_eq(&Value::Bool(true), &Value::Int(1)));
    assert!(!py_eq(&Value::Str("1".into()), &Value::Int(1)));
    assert!(py_eq(&Value::Float(-0.0), &Value::Int(0)));
}

/// Parses `text` on a thread with the default 2 MiB stack the scraper uses.
fn loads_on_scraper_stack(text: String) -> Result<Value, DecodeError> {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || loads(&text))
        .unwrap()
        .join()
        .unwrap()
}

fn nested(depth: usize) -> [String; 2] {
    [
        format!("{}1{}", "[".repeat(depth), "]".repeat(depth)),
        format!("{}1{}", "{\"a\":".repeat(depth), "}".repeat(depth)),
    ]
}

#[test]
fn nesting_at_the_bound_parses_on_a_scraper_thread() {
    for text in nested(MAX_DEPTH) {
        assert!(loads_on_scraper_stack(text).is_ok());
    }
}

#[test]
fn nesting_past_the_bound_is_an_error() {
    for text in nested(MAX_DEPTH + 1) {
        assert_eq!(
            loads_on_scraper_stack(text).unwrap_err().0,
            "maximum recursion depth exceeded while decoding a JSON document"
        );
    }
}

#[test]
fn quote_escapes_control_and_preserves_utf8_runs() {
    assert_eq!(
        quote("plain ASCII + café 日本語 \"q\" \\s\n\r\t\u{8}\u{c}\u{1f} end"),
        "\"plain ASCII + café 日本語 \\\"q\\\" \\\\s\\n\\r\\t\\b\\f\\u001f end\""
    );
}
