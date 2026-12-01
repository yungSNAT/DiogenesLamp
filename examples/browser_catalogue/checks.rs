// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Assertions and result bookkeeping for the qualification.

use super::*;

pub(super) fn text(path: &Path) -> Outcome<&str> {
    path.to_str()
        .ok_or_else(|| fail(format!("Path is not UTF-8: {}", path.display())))
}

pub(super) fn ensure(ok: bool, what: &str) -> Outcome<()> {
    if ok {
        Ok(())
    } else {
        Err(fail(format!("Assertion failed: {what}")))
    }
}

/// Strict equality, with numbers compared by value as JavaScript does.
pub(super) fn ensure_eq(actual: &Value, expected: &Value, what: &str) -> Outcome<()> {
    let same = match (actual.as_f64(), expected.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => actual == expected,
    };
    if same {
        Ok(())
    } else {
        Err(fail(format!(
            "Assertion failed: {what}: expected {expected}, got {actual}"
        )))
    }
}

pub(super) fn finite(value: &Value) -> bool {
    value.as_f64().is_some_and(f64::is_finite)
}

/// Backup entries in a stable order, for comparisons that ignore export order.
fn ordered(entries: &Value) -> Vec<Value> {
    let mut entries = entries.as_array().cloned().unwrap_or_default();
    let key = |entry: &Value| {
        format!(
            "{}{}",
            entry["kind"].as_str().unwrap_or_default(),
            entry["id"].as_str().unwrap_or_default()
        )
    };
    entries.sort_by_key(key);
    entries
}

/// Backup entries equal in any order; a mismatch names the first entry that differs.
pub(super) fn ensure_entries(actual: &Value, expected: &Value, what: &str) -> Outcome<()> {
    let (actual, expected) = (ordered(actual), ordered(expected));
    if actual == expected {
        return Ok(());
    }
    let at = actual
        .iter()
        .zip(&expected)
        .take_while(|(a, b)| a == b)
        .count();
    Err(fail(format!(
        "Assertion failed: {what}: {} entries, expected {}; first difference at {at}: expected {}, got {}",
        actual.len(),
        expected.len(),
        expected.get(at).unwrap_or(&Value::Null),
        actual.get(at).unwrap_or(&Value::Null),
    )))
}

/// A run that passed but could not finish cleanly fails, in its JSON as in its exit code.
pub(super) fn fail_late(result: &mut Value, code: u8, message: String) -> u8 {
    eprintln!("Error: {message}");
    if code != 0 {
        return code;
    }
    result["status"] = json!("fail");
    result["error"] = json!(message);
    1
}

/// Remove the run folder, retrying whilst killed descendants finish closing
/// files, as the Node driver's `rm` did (10 retries, 200 ms apart).
pub(super) fn remove_run(path: &Path) -> io::Result<()> {
    let mut retries = 10;
    loop {
        match fs::remove_dir_all(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(_) if retries > 0 => {
                retries -= 1;
                thread::sleep(Duration::from_millis(200));
            }
            result => return result,
        }
    }
}

pub(super) fn last_run(result: &mut Value) -> &mut Value {
    result["runs"]
        .as_array_mut()
        .and_then(|runs| runs.last_mut())
        .expect("a run was recorded")
}

pub(super) fn summarize(mut values: Vec<Value>) -> Value {
    values.sort_by(|a, b| a.as_f64().partial_cmp(&b.as_f64()).expect("finite timings"));
    let n = values.len();
    let at = |i: usize| values.get(i).cloned().unwrap_or(Value::Null);
    json!({
        "n": n,
        "min": at(0),
        "median": at(n.div_ceil(2).saturating_sub(1)),
        "p95_nearest_rank": at(((n as f64 * 0.95).ceil() as usize).saturating_sub(1)),
        "max": at(n.saturating_sub(1)),
    })
}
