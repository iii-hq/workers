//! Hide secret values and URL passwords in text that reaches a log, a kept copy or the agent.

/// Hide the password of every `scheme://user:password@host` in `text`.
pub fn redact_urls(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, after) = rest.split_at(at + 3);
        out.push_str(head);
        let end = after
            .find(|c: char| c.is_whitespace() || c == '/' || c == '"' || c == '\'')
            .unwrap_or(after.len());
        let authority = &after[..end];
        match (authority.rfind('@'), authority.find(':')) {
            (Some(a), Some(c)) if c < a => {
                out.push_str(&authority[..=c]);
                out.push_str("[redacted]");
                out.push_str(&authority[a..]);
            }
            _ => out.push_str(authority),
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// Replace every secret value (3 characters or more) with `[redacted]`. The longest value goes
/// first, so a short one that sits inside a longer secret (`test` in `sk_test_51N…`) cannot
/// leave the rest of that secret in the clear. A value is also caught as a writer may have
/// written it: JSON-escaped, YAML single-quoted (`'` doubled), and, when it has several lines,
/// each line of 8 characters or more (a block scalar indents them).
pub fn redact(text: &str, secrets: &[String]) -> String {
    redact_named(
        text,
        &secrets
            .iter()
            .map(|s| (None, s.as_str()))
            .collect::<Vec<_>>(),
    )
}

/// `redact`, where a value that came from a named variable is replaced by `[redacted:NAME]`
/// (the first name given for a value wins). Used for the kept copies only: there the agent
/// needs to tell an ordinary value (`LOG_LEVEL=info`) from a secret to apply a file again.
pub fn redact_named(text: &str, secrets: &[(Option<&str>, &str)]) -> String {
    // Every non-empty value, so `s3cret` goes too; only 1-2 characters would turn the log into
    // noise.
    let mut needles: Vec<(String, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // A "name" that is not a variable name (a pasted `postgres://u:pw@db/x?a=b` line splits at its
    // first `=`) is never shown in a marker: its text is itself a value to replace.
    let is_name = |n: &str| {
        n.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let mut all: Vec<(Option<&str>, &str)> = Vec::new();
    for &(name, value) in secrets {
        match name {
            Some(n) if !is_name(n) => all.extend([(None, value), (None, n)]),
            _ => all.push((name, value)),
        }
    }
    for (name, value) in all.into_iter().filter(|(_, v)| v.len() >= 3) {
        let marker = match name {
            Some(n) => format!("[redacted:{n}]"),
            None => "[redacted]".to_string(),
        };
        let json = serde_json::to_string(value).unwrap_or_default();
        let mut forms = vec![
            value.to_string(),
            json.trim_matches('"').to_string(),
            value.replace('\'', "''"),
        ];
        if value.contains('\n') {
            forms.extend(
                value
                    .lines()
                    .map(str::trim)
                    .filter(|l| l.len() >= 8)
                    .map(str::to_string),
            );
        }
        for f in forms {
            if f.len() >= 3 && seen.insert(f.clone()) {
                needles.push((f, marker.clone()));
            }
        }
    }
    needles.sort_by_key(|n| std::cmp::Reverse(n.0.len()));
    needles
        .into_iter()
        .fold(text.to_string(), |acc, (n, m)| acc.replace(&n, &m))
}
#[cfg(test)]
mod tests {
    use super::{redact, redact_named};

    #[test]
    fn a_name_that_is_not_a_name_is_replaced_not_shown() {
        let line = "postgres://app:Hunter2pw@db/app?sslmode";
        let named = [(Some(line), "require")];
        assert_eq!(
            redact_named(&format!("sslmode: require\nurl: {line}=require"), &named),
            "sslmode: [redacted]\nurl: [redacted]=[redacted]"
        );
    }

    #[test]
    fn a_blank_line_of_a_multi_line_value_is_no_needle() {
        let value = "{\n        \n  \"key\": \"abcdefgh\"\n}";
        let out = redact_named("services:\n        api:\n", &[(None, value)]);
        assert_eq!(out, "services:\n        api:\n");
    }

    #[test]
    fn a_value_is_caught_as_a_writer_may_have_written_it() {
        let pem = "-----BEGIN KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQ\nsecondlineofthekey==\n-----END KEY-----";
        let quoted = "it's-a-secret-v4lue";
        let secrets = vec![pem.to_string(), quoted.to_string()];
        let block = "key: |-\n  -----BEGIN KEY-----\n  MIIEvQIBADANBgkqhkiG9w0BAQ\n  secondlineofthekey==\n  -----END KEY-----\n";
        let out = redact(block, &secrets);
        assert!(
            !out.contains("MIIEvQ") && !out.contains("secondline"),
            "{out}"
        );
        let yaml = "pw: 'it''s-a-secret-v4lue'\n";
        assert_eq!(redact(yaml, &secrets), "pw: '[redacted]'\n");
        let json = format!("{{\"pem\":{}}}", serde_json::to_string(pem).unwrap());
        assert_eq!(redact(&json, &secrets), "{\"pem\":\"[redacted]\"}");
    }
}
