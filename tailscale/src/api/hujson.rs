//! HuJSON (JSON with comments and trailing commas), as Tailscale policy files
//! are written, read as plain JSON. The policy is always saved as the text the
//! caller gave; this is only for looking inside it, such as adding tests to a
//! copy that is validated.

use serde_json::Value;

/// Parse HuJSON text into a JSON value.
pub fn parse(text: &str) -> Result<Value, String> {
    serde_json::from_str(&standardize(text)?)
        .map_err(|error| format!("invalid_policy: the policy is not valid HuJSON: {error}"))
}

/// Comments become spaces and trailing commas go, so byte offsets and line
/// numbers stay where they were. A `/*` comment that is never closed is an error.
pub fn standardize(text: &str) -> Result<String, String> {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                let start = i;
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i = (i + 1).min(bytes.len());
                out.extend_from_slice(&bytes[start..i]);
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    out.push(b' ');
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                out.extend_from_slice(b"  ");
                i += 2;
                while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                    out.push(if bytes[i] == b'\n' { b'\n' } else { b' ' });
                    i += 1;
                }
                if i >= bytes.len() {
                    return Err(
                        "invalid_policy: the policy is not valid HuJSON: a /* comment is not closed"
                            .to_string(),
                    );
                }
                out.extend_from_slice(b"  ");
                i += 2;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    drop_trailing_commas(&mut out);
    String::from_utf8(out).map_err(|_| "invalid_policy: the policy is not UTF-8".to_string())
}

/// Replace each `,` that follows a member or element and whose next non-space byte closes
/// an object or array, outside strings. A comma with nothing before it (`[,]`) stays, so
/// the JSON parser refuses it.
fn drop_trailing_commas(out: &mut [u8]) {
    let mut i = 0;
    // The last byte that is not whitespace, outside strings (`"` for a string).
    let mut previous: Option<u8> = None;
    while i < out.len() {
        match out[i] {
            b'"' => {
                i += 1;
                while i < out.len() && out[i] != b'"' {
                    i += if out[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
                previous = Some(b'"');
            }
            b',' => {
                let next = out[i + 1..].iter().find(|b| !b.is_ascii_whitespace());
                let after_value = !matches!(previous, None | Some(b'[') | Some(b'{') | Some(b','));
                if after_value && matches!(next, Some(b'}') | Some(b']')) {
                    out[i] = b' ';
                } else {
                    previous = Some(b',');
                }
                i += 1;
            }
            byte => {
                if !byte.is_ascii_whitespace() {
                    previous = Some(byte);
                }
                i += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_trailing_commas_are_read() {
        let value = parse(
            r#"{
                // who reaches what
                "grants": [ {"src": ["*"], "dst": ["*"], "ip": ["*"],}, ],
                /* tests
                   run on save */
                "tests": [],
                "note": "a // not a comment, /* nor this */,]",
            }"#,
        )
        .unwrap();
        assert_eq!(value["grants"][0]["src"][0], "*");
        assert_eq!(value["note"], "a // not a comment, /* nor this */,]");
    }

    #[test]
    fn escaped_quotes_stay_inside_strings() {
        let value = parse(r#"{"a": "x\"//y", "b": 1,}"#).unwrap();
        assert_eq!(value["a"], "x\"//y");
        assert_eq!(value["b"], 1);
    }

    #[test]
    fn line_numbers_are_kept() {
        let text = "{\n// c\n\"a\": 1,\n}";
        assert_eq!(
            standardize(text).unwrap().lines().count(),
            text.lines().count()
        );
    }

    #[test]
    fn an_unclosed_comment_is_refused() {
        assert!(parse("{} /*").is_err());
        assert!(parse("{} /**/").is_ok());
    }

    #[test]
    fn a_comma_with_nothing_before_it_stays_invalid() {
        assert!(parse("[,]").is_err());
        assert!(parse("{,}").is_err());
        assert!(parse("[1,,]").is_err());
        assert_eq!(parse("[1,]").unwrap(), serde_json::json!([1]));
        assert_eq!(parse(r#"{"a": 1,}"#).unwrap(), serde_json::json!({"a": 1}));
        assert_eq!(
            parse(r#"{"a": "x",}"#).unwrap(),
            serde_json::json!({"a": "x"})
        );
    }
}
