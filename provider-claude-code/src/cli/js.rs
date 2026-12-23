//! JavaScript's conversions, so the ports read loose JSON as the Node
//! originals did: `String(x)`, `Number(x)`, truthiness, `\s` and `trim()`, and
//! lengths in UTF-16 code units, the unit of a JavaScript string.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

/// JavaScript's `\s`, the set `trim()` strips too: WhiteSpace and LineTerminator.
pub(crate) fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{B}' | '\u{C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// `\s` as a regex class: Rust's `\s` differs from JavaScript's at U+0085 and U+FEFF.
pub(crate) const SPACE: &str = r"[\t\n\x0B\x0C\r \xA0\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}]";

/// JavaScript's `.`, which stops at every line terminator, not only at `\n`.
pub(crate) const DOT: &str = r"[^\n\r\x{2028}\x{2029}]";

pub(crate) fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

pub(crate) fn trim_end(s: &str) -> &str {
    s.trim_end_matches(is_space)
}

/// `replace(/\s+/g, ' ').trim()`: one line with single spaces.
pub(crate) fn one_line(s: &str) -> String {
    s.split(is_space)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `split(/\r?\n/)`.
pub(crate) fn lines(s: &str) -> Vec<&str> {
    let mut out: Vec<&str> = s.split('\n').collect();
    let last = out.len() - 1;
    for line in &mut out[..last] {
        *line = line.strip_suffix('\r').unwrap_or(line);
    }
    out
}

/// A string's `length`.
pub(crate) fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `s.slice(0, n)`, ending before a character the cut would split in two.
pub(crate) fn utf16_prefix(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return &s[..i];
        }
    }
    s
}

/// One line, at most `max` characters: the `clip` of `labels.mjs` and `catalog.mjs`.
pub(crate) fn clip(text: &str, max: usize) -> String {
    let line = one_line(text);
    if utf16_len(&line) > max {
        format!("{}…", utf16_prefix(&line, max - 1))
    } else {
        line
    }
}

/// A value in an `if`: a missing field reads as `undefined`, which is false.
pub(crate) fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// `String(value)`.
pub(crate) fn to_string(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => s.clone(),
        // Array.prototype.join: holes and nulls are empty.
        Value::Array(items) => items
            .iter()
            .map(|item| {
                if item.is_null() {
                    String::new()
                } else {
                    to_string(item)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// `String(value ?? '')`.
pub(crate) fn or_empty(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(v) => to_string(v),
    }
}

/// The `str` of `labels.mjs`: a string with something in it, trimmed.
pub(crate) fn non_blank(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(s)) if !trim(s).is_empty() => Some(trim(s).to_string()),
        _ => None,
    }
}

/// `Array.isArray(value) ? value : []`.
pub(crate) fn array(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Array(items)) => items,
        _ => &[],
    }
}

/// `Number(value)`; a missing field is `undefined`, which is NaN.
pub(crate) fn number(value: Option<&Value>) -> f64 {
    match value {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => string_to_number(s),
        Some(v @ Value::Array(_)) => string_to_number(&to_string(v)),
        Some(Value::Object(_)) => f64::NAN,
    }
}

static DECIMAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[+-]?([0-9]+\.?[0-9]*|\.[0-9]+)([eE][+-]?[0-9]+)?$").unwrap());

/// JavaScript's StringToNumber: Rust's parser also takes `inf` and `nan`, JavaScript does not.
fn string_to_number(s: &str) -> f64 {
    let t = trim(s);
    if t.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = t.strip_prefix(prefix) {
            // A hex, octal or binary literal takes no sign and no fraction.
            if digits.is_empty() {
                return f64::NAN;
            }
            return digits
                .chars()
                .try_fold(0.0, |n, c| {
                    Some(n * f64::from(radix) + f64::from(c.to_digit(radix)?))
                })
                .unwrap_or(f64::NAN);
        }
    }
    match t {
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ if DECIMAL.is_match(t) => t.parse().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

/// A number in a template string: JavaScript's Number::toString.
pub(crate) fn number_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x == 0.0 {
        return "0".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    // Rust's `{:e}` gives the same shortest digits; only the layout differs.
    let sci = format!("{:e}", x.abs());
    let (mantissa, exponent) = sci.split_once('e').unwrap_or((&sci, "0"));
    let digits = mantissa.replace('.', "");
    let k = digits.len() as i64;
    let n = exponent.parse::<i64>().unwrap_or(0) + 1;
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let e = n - 1;
        let sign = if e < 0 { '-' } else { '+' };
        let (first, rest) = digits.split_at(1);
        let point = if rest.is_empty() {
            String::new()
        } else {
            format!(".{rest}")
        };
        format!("{first}{point}e{sign}{}", e.abs())
    };
    if x < 0.0 { format!("-{body}") } else { body }
}

/// `Math.round`: halves go up, `-2.5` to `-2`.
pub(crate) fn round(x: f64) -> f64 {
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strings_and_numbers_convert_as_in_javascript() {
        assert_eq!(to_string(&json!([1, null, "a", [2, 3]])), "1,,a,2,3");
        assert_eq!(to_string(&json!({"a": 1})), "[object Object]");
        assert_eq!(to_string(&json!(null)), "null");
        assert_eq!(or_empty(Some(&json!(null))), "");
        for (text, expected) in [
            (" 12 ", 12.0),
            ("", 0.0),
            ("0x1f", 31.0),
            ("1e3", 1000.0),
            (".5", 0.5),
            ("5.", 5.0),
            ("-Infinity", f64::NEG_INFINITY),
        ] {
            assert_eq!(number(Some(&json!(text))), expected, "{text:?}");
        }
        for text in ["inf", "nan", "1_000", "0x", "-0x1", "12px"] {
            assert!(number(Some(&json!(text))).is_nan(), "{text:?}");
        }
        assert!(number(None).is_nan());
        assert_eq!(number(Some(&json!([7]))), 7.0);
        assert_eq!(number(Some(&json!(true))), 1.0);
        for (x, expected) in [
            (1.5, "1.5"),
            (100.0, "100"),
            (1e21, "1e+21"),
            (1.5e-7, "1.5e-7"),
            (0.000001, "0.000001"),
            (-2.0, "-2"),
            (123456789012345680000.0, "123456789012345680000"),
        ] {
            assert_eq!(number_to_string(x), expected);
        }
        assert_eq!(round(2.5), 3.0);
        assert_eq!(round(-2.5), -2.0);
        assert_eq!(round(0.49999999999999994), 0.0);
    }

    #[test]
    fn whitespace_and_lengths_follow_javascript() {
        assert_eq!(one_line(" a\u{FEFF}\u{2028}b\n c "), "a b c");
        // U+0085 is not JavaScript whitespace.
        assert_eq!(one_line("a\u{85}b"), "a\u{85}b");
        assert_eq!(lines("a\r\nb\rc\n\r"), vec!["a", "b\rc", "\r"]);
        assert_eq!(utf16_len("a😀"), 3);
        assert_eq!(utf16_prefix("ab😀c", 3), "ab");
        assert_eq!(clip("abcdef", 4), "abc…");
        assert_eq!(clip("  a   b  ", 4), "a b");
    }
}
