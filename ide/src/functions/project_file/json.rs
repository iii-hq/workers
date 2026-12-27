//! JSON as people write it by hand, and as T3 Code reads `t3.json`: with
//! comments, and with a comma after the last entry.

use serde_json::{Map, Value};

/// The file's one object, or the line of the mistake.
pub fn object(bytes: &[u8]) -> Result<Map<String, Value>, String> {
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    match serde_json::from_slice(&strict(text)) {
        Ok(Value::Object(object)) => Ok(object),
        Ok(_) => Err("line 1: the file isn't one object in { }".to_string()),
        Err(error) => {
            let said = error.to_string();
            let what = said.split(" at line ").next().unwrap_or_default();
            // A mistake at a line's very end is told as the start of the next.
            let is_before = error.column() == 0 && error.line() > 1;
            let line = error.line() - usize::from(is_before);
            Err(format!("line {}: {what}", line.max(1)))
        }
    }
}

/// The same text without either, blanks in their place, so that a mistake keeps
/// its line.
fn strict(text: &[u8]) -> Vec<u8> {
    let mut strict = text.to_vec();
    // With nothing but blanks and comments after it so far.
    let mut comma = None;
    // A comma right after one of these isn't behind an entry.
    let mut is_first = false;
    let mut at = 0;
    while let Some(&byte) = strict.get(at) {
        let start = at;
        at += 1;
        match byte {
            b'"' => at = end_of_string(&strict, start),
            b'/' if matches!(strict.get(at), Some(b'/' | b'*')) => {
                at = end_of_comment(&strict, start);
                for byte in &mut strict[start..at] {
                    if *byte != b'\n' {
                        *byte = b' ';
                    }
                }
                continue;
            }
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            b'}' | b']' => {
                if let Some(comma) = comma {
                    strict[comma] = b' ';
                }
            }
            _ => {}
        }
        comma = (byte == b',' && !is_first).then_some(start);
        is_first = matches!(byte, b'{' | b'[' | b',');
    }
    strict
}

/// Behind the quote that closes the string, or the text's end.
fn end_of_string(text: &[u8], start: usize) -> usize {
    let mut at = start + 1;
    while let Some(byte) = text.get(at) {
        match byte {
            b'"' => return at + 1,
            b'\\' => at += 2,
            _ => at += 1,
        }
    }
    text.len()
}

/// At the line's end, behind `*/`, or the text's end.
fn end_of_comment(text: &[u8], start: usize) -> usize {
    let inside = &text[start + 2..];
    let length = if text[start + 1] == b'/' {
        inside.iter().position(|byte| *byte == b'\n')
    } else {
        let end = inside.windows(2).position(|two| two == b"*/");
        end.map(|end| end + 2)
    };
    length.map_or(text.len(), |length| start + 2 + length)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_a_last_comma_are_fine() {
        for text in [
            r#"{"a":"b"}"#,
            "\u{feff}{\"a\":\"b\"}",
            "// one\n{ /* two\n lines */ \"a\": \"b\", // three\n}",
            "{\"a\":\"b\" /* , */ , /* } */ }//",
        ] {
            let object = object(text.as_bytes()).unwrap();
            assert_eq!(Value::Object(object), serde_json::json!({"a": "b"}));
        }
        // What looks like one inside a string is none.
        let text = r#"{"a":"http://b/*c*/,}","d":"\"//","e":[1,[2,],],}"#;
        assert_eq!(
            Value::Object(object(text.as_bytes()).unwrap()),
            serde_json::json!({"a": "http://b/*c*/,}", "d": "\"//", "e": [1, [2]]})
        );
    }

    #[test]
    fn a_mistake_is_told_with_its_line() {
        for (text, line) in [
            ("{\n  \"a\": 1\n  \"b\": 2\n}", "line 3: "),
            ("{\n/* a\n b */ \"a\": 1,,\n}", "line 3: "),
            ("{,}", "line 1: "),
            ("{\"a\": 1}\n{}", "line 2: "),
            ("{\n\"a\": \"b", "line 2: "),
            // The quote that is missing, not where the next one comes.
            ("{\n  \"a\": \"b,\n  \"c\": 1\n}", "line 2: "),
            ("{\n  \"a\": tru\n}", "line 2: "),
            ("{ /* never closed }", "line 1: "),
            ("{\"a", "line 1: "),
            ("{\"a\\", "line 1: "),
            ("/", "line 1: "),
            ("", "line 1: "),
            ("[1]", "line 1: "),
            ("{\"a\": \"\u{0}\"}", "line 1: "),
        ] {
            let error = object(text.as_bytes()).unwrap_err();
            assert!(error.starts_with(line), "{text}: {error}");
            assert!(!error.contains(" at line "), "{error}");
        }
        assert!(object(b"{\"a\": \"\xff\"}").is_err());
        assert!(object("[".repeat(10_000).as_bytes()).is_err());
    }
}
