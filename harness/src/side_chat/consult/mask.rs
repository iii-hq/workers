//! Secrets with a shape or a name that is known, masked in what a side chat
//! gives to a model: the conversation ([`super::source`]) and what its calls
//! read. A help, never a promise: a secret in another shape, under a name
//! that says nothing, passes. Nothing on screen may say more than that.
//!
//! What the person types or says to the side chat itself is not touched: it
//! is said to the model on purpose.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::{Value, json};

use crate::call::ResultData;
use crate::types::content::ContentBlock;
use crate::types::turn::TurnRecord;

pub const MASK: &str = "[masked]";

/// By shape: group 1, when there is one, stays.
static SHAPES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        // A key file, also one that was cut before its end.
        r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----.*?(?:-----END [A-Z ]*PRIVATE KEY(?: BLOCK)?-----|\z)",
        // `https://token@host`, `https://user:password@host`: whoever is named
        // there may be a token. Elsewhere (`ssh://git@host`) only a long one.
        r#"(?i)(\bhttps?://)[^\s"'/@?\#<>]+@"#,
        r#"(?i)(\b[a-z][a-z0-9+.\-]*://)[^\s"'/@?\#<>:]{20,}@"#,
        // `scheme://user:password@host`, `user:password@tcp(host)`.
        r#"(?i)(\b[a-z][a-z0-9+.\-]*://[^:/@\s"']*:)[^\s"'/@]+@"#,
        r#"[^\s:/@"']+:[^\s@"']+@(?:tcp|unix)\("#,
        // A signed address, and one that is a key itself.
        r#"(?i)((?:[?&]|&amp;)(?:x-(?:amz|goog)-)?(?:sig|signature)=)[^&\s"'`<>()\[\]]+"#,
        r#"(?i)(\b(?:hooks\.slack\.com/(?:services|workflows|triggers)|discord(?:app)?\.com/api/webhooks)/)[^\s"'`<>()\[\]]+"#,
        r"(?i)(\bbearer\s+)[A-Za-z0-9\-._~+/]{6,}=*",
        r"(?i)(\bbasic\s+)[a-z0-9+/]{8,}={0,2}",
        r"\beyJ[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}",
        concat!(
            r"\b(?:sk-[A-Za-z0-9_\-]{8,}|gh[pousr]_[A-Za-z0-9]{16,}|github_pat_[A-Za-z0-9_]{16,}",
            r"|glpat-[A-Za-z0-9_\-]{16,}|xox[abeprs]-[A-Za-z0-9\-]{10,}|xapp-[A-Za-z0-9\-]{10,}",
            r"|A(?:KI|SI)A[0-9A-Z]{16}|(?:sk|rk|pk)_(?:live|test)_[A-Za-z0-9]{8,}|[sr]k_[A-Za-z0-9]{16,}",
            r"|whsec_[A-Za-z0-9]{16,}|AIza[A-Za-z0-9_\-]{16,}|ya29\.[A-Za-z0-9_\-]{16,}",
            r"|GOCSPX-[A-Za-z0-9_\-]{16,}|npm_[A-Za-z0-9]{24,}|hf_[A-Za-z0-9]{20,}",
            r"|SG\.[A-Za-z0-9_\-]{16,}\.[A-Za-z0-9_\-]{16,}|do[opr]_v1_[A-Za-z0-9]{16,}",
            r"|shp(?:at|ca|pa|ss)_[A-Za-z0-9]{16,}|SK[0-9a-f]{32}|AGE-SECRET-KEY-[0-9A-Z]{20,})",
        ),
        r"\b[0-9]{8,10}:[A-Za-z0-9_\-]{32,}",
        // `curl -u user:password`, `mysql -ppassword`.
        r#"(?i)(\bcurl\b[^\r\n]*?\s(?:-u|--user)[\s=]*["']?[^\s:"']+:)[^\s"']+"#,
        r#"(?i)(\bmysql[a-z]*\b[^\r\n]*?\s-p)["']?[^\s"']+"#,
    ]
    .into_iter()
    .map(|shape| Regex::new(shape).expect("static pattern"))
    .collect()
});

/// By name: `API_TOKEN=…`, `"password": "…"`, `--token …`, `password …`,
/// `Cookie: …`.
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"(?i)(?P<name>[a-z0-9_\-]*(?:password|passwd|passphrase|passcode|senha|secret|token"#,
        r#"|api[_\- ]?key|access[_\-]?key|private[_\-]?key|authorization|cookie)[a-z0-9_\-]*"#,
        r#"\\?["'`]?\]?(?:\s*(?:=>|:=|[:=])\s*|\s+(?:is|é)\s+|\s+))"#,
        r#"(?P<value>\\?"[^"\r\n]{4,}"|\\?'[^'\r\n]{4,}'|[^\s"'`,;()<>{}]{6,})"#,
    ))
    .expect("static pattern")
});

/// Names that are words too ("tests pass", "a sort key"): only with a value
/// given to them (`DB_PWD=…`, `"pass": "…"`, `encryptionKey: …`, `--pass …`).
static GIVEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"(?i)(?P<name>(?:"#,
        r#"\b(?:[a-z0-9]+[_\-])*(?:pg|my|db)?(?:pass|pwd|creds|credentials?)"#,
        r#"|(?-i:\b[a-z][A-Za-z0-9]*(?:Pass|Pwd|Creds|Credentials?))"#,
        r#"|(?-i:\b(?:[A-Z][A-Z0-9]*_)*KEY)"#,
        r#"|[a-z0-9_\-]*(?:encryption|signing|master|stripe|session|client|service|license|shared"#,
        r#"|webhook|storage|account|deploy|ssh|aes|hmac|jwt|auth|app|bot)[_\-]?key"#,
        r#")(?:_?[0-9]+)?\\?["'`]?\]?\s*(?:=>|:=|[:=])\s*"#,
        r#"|\s--?(?:[a-z0-9]+-)*(?:pass|pwd)\s+)"#,
        r#"(?P<value>\\?"[^"\r\n]{4,}"|\\?'[^'\r\n]{4,}'|[^\s"'`,;()<>{}]{6,})"#,
    ))
    .expect("static pattern")
});

/// `DB_PASSWORD=`: as a shell or an `.env` file gives a value, never code.
fn is_variable(name: &str) -> bool {
    let name = name.strip_suffix('=').unwrap_or_default();
    let plain = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_';
    !name.is_empty() && name.bytes().all(plain)
}

/// Whether a value under a secret's name is one: not a type, a call, another
/// name or a word of prose.
fn secret(value: &str, name: &str) -> bool {
    let assigned = name.contains([':', '=']);
    let quoted = value.trim_start_matches('\\').starts_with(['"', '\'']);
    let inner = value.trim_matches(|c| matches!(c, '\\' | '"' | '\''));
    let digit = inner.bytes().any(|b| b.is_ascii_digit());
    let letter = inner.bytes().any(|b| b.is_ascii_alphabetic());
    let elsewhere = inner.starts_with(['$', '%', '/', '.', '&', '*']) || inner.contains("::");
    if inner.is_empty() || inner == MASK || elsewhere {
        return false;
    }
    // "secret garden" stays; `password = "correct horse"` and
    // `DB_PASSWORD=horses` do not.
    (digit && (letter || inner.len() >= 6)) || (quoted && assigned) || is_variable(name)
}

/// `text` without the secrets that show.
pub fn masked(text: &str) -> Cow<'_, str> {
    let mut out = Cow::Borrowed(text);
    let mut replace = |pattern: &Regex, with: &dyn Fn(&Captures<'_>) -> String| {
        if let Cow::Owned(changed) = pattern.replace_all(&out, with) {
            out = Cow::Owned(changed);
        }
    };
    for shape in SHAPES.iter() {
        replace(shape, &|found| {
            let kept = found.get(1).map_or("", |kept| kept.as_str());
            format!("{kept}{MASK}")
        });
    }
    for named in [&NAMED, &GIVEN] {
        replace(named, &|found| {
            let name = &found["name"];
            if secret(&found["value"], name) {
                format!("{name}{MASK}")
            } else {
                found[0].to_string()
            }
        });
    }
    out
}

/// What a call of `turn` read, as it is written down and its model gets it:
/// masked in a side chat that consults a conversation. Every writer of a
/// function result goes through here.
pub fn result(turn: &TurnRecord, mut data: ResultData) -> ResultData {
    if super::consults(turn) {
        for block in &mut data.content {
            if let ContentBlock::Text { text } = block {
                *text = masked(text).into_owned();
            }
        }
        mask_value(None, &mut data.details);
    }
    data
}

/// Where a key file starts and ends, to follow one over a list of lines.
static KEY_EDGES: LazyLock<[Regex; 2]> = LazyLock::new(|| {
    ["BEGIN", "END"].map(|edge| {
        Regex::new(&format!("-----{edge} [A-Z ]*PRIVATE KEY(?: BLOCK)?-----"))
            .expect("static pattern")
    })
});

/// Mask each text in `value`, the names of its fields too, and what stands
/// under a secret's `name`. A key file held as a list of lines is masked up to
/// its last line.
/// shortcut: a key file split over fields (a match and the lines around it) is
/// masked from its first line to the end of that list only; follow it over the
/// fields when a card shows such an answer's `details`.
fn mask_value(name: Option<&str>, value: &mut Value) {
    match value {
        Value::Object(map) => {
            let fields = std::mem::take(map).into_iter().map(|(name, mut value)| {
                let name = masked(&name).into_owned();
                mask_value(Some(&name), &mut value);
                (name, value)
            });
            *map = fields.collect();
        }
        Value::Array(items) => {
            let [begin, end] = &*KEY_EDGES;
            let mut in_key = false;
            for item in items {
                match item {
                    Value::String(line) if in_key => {
                        in_key = !end.is_match(line);
                        *line = MASK.to_string();
                    }
                    Value::String(line) => {
                        in_key = begin
                            .find_iter(line)
                            .last()
                            .is_some_and(|open| !end.is_match(&line[open.end()..]));
                        *line = masked(line).into_owned();
                    }
                    other => mask_value(None, other),
                }
            }
        }
        Value::String(_) | Value::Number(_)
            if name.is_some_and(|name| names_a_secret(name, value)) =>
        {
            *value = json!(MASK);
        }
        Value::String(text) => *text = masked(text).into_owned(),
        Value::Number(_) | Value::Bool(_) | Value::Null => {}
    }
}

/// Whether `value` is a secret because of its `name`: written as a field, it is
/// masked in another way than under no name. Not compared with the value itself:
/// a field has a line's end as `\n`, letters that run on from the word before.
fn names_a_secret(name: &str, value: &Value) -> bool {
    let told = |name: &str| {
        let name = format!("{}:", json!(name));
        let field = masked(&format!("{name}{value}")).into_owned();
        field.strip_prefix(&name).map(str::to_string)
    };
    told(name) != told("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_that_shows_is_masked() {
        for (text, secret) in [
            ("use password hunter2-PASTED", "hunter2-PASTED"),
            ("a senha é abc123xyz, ok?", "abc123xyz"),
            (
                "curl -H 'Authorization: Bearer TOKEN-IN-COMMAND' https://x",
                "TOKEN-IN-COMMAND",
            ),
            ("export STRIPE_SECRET=\"correct horse\"", "correct horse"),
            ("{\"apiKey\": \"abcd-efgh-ijkl\"}", "abcd-efgh-ijkl"),
            ("{\\\"token\\\": \\\"a1b2c3d4\\\"}", "a1b2c3d4"),
            ("DB_PASSWORD=s3cr3tpass npm start", "s3cr3tpass"),
            ("DB_PASSWORD=correcthorse npm start", "correcthorse"),
            ("PGPASS=s3cr3tpass psql shop", "s3cr3tpass"),
            ("DB_PWD=s3cr3tpass", "s3cr3tpass"),
            ("MYSQL_PWD=correcthorse mysql", "correcthorse"),
            ("STRIPE_KEY=a1b2c3d4e5f6", "a1b2c3d4e5f6"),
            ("KEY=a1b2c3d4e5f6", "a1b2c3d4e5f6"),
            ("export KEY=correcthorse", "correcthorse"),
            ("rk_live_a1b2c3d4e5f6", "a1b2c3d4e5f6"),
            ("rk_a1b2c3d4e5f6a7b8", "a1b2c3d4e5f6a7b8"),
            ("ENCRYPTION_KEY=0f1e2d3c4b5a", "0f1e2d3c4b5a"),
            ("encryptionKey: '0f1e 2d3c'", "0f1e 2d3c"),
            ("signing_key = 0f1e2d3c4b5a", "0f1e2d3c4b5a"),
            ("pass: s3cr3tpass", "s3cr3tpass"),
            (
                "{\"user\": \"ana\", \"pass\": \"correct horse\"}",
                "correct horse",
            ),
            ("dbPass = \"correct horse\"", "correct horse"),
            ("tool --user ana --pass s3cr3tpass", "s3cr3tpass"),
            ("client_credentials=shop:a1b2c3d4", "a1b2c3d4"),
            ("clientCredentials: 'shop a1b2c3d4'", "a1b2c3d4"),
            ("tool --api-key 9f8e7d6c5b", "9f8e7d6c5b"),
            ("Cookie: sid=1a2b3c4d5e", "1a2b3c4d5e"),
            ("OPENAI: sk-proj-abcdef0123456789", "abcdef0123456789"),
            ("ghp_abcdefghijklmnop1234", "abcdefghijklmnop1234"),
            ("AKIAABCDEFGHIJKLMNOP", "ABCDEFGHIJKLMNOP"),
            ("postgres://shop:pa55@db.example.com/shop", "pa55"),
            (
                "git clone https://a1b2c3d4@example.com/shop.git",
                "a1b2c3d4",
            ),
            (
                "origin https://correcthorse:@example.com/shop",
                "correcthorse",
            ),
            (
                "http://correcthorse:x-oauth-basic@example.com",
                "correcthorse",
            ),
            (
                "redis://a1b2c3d4e5f6a7b8c9d0e1f2@cache.example.com:6379",
                "a1b2c3d4e5f6",
            ),
            (
                "https://x.example.com/a?X-Amz-Signature=deadbeef01&b=1",
                "deadbeef01",
            ),
            ("https://hooks.slack.com/services/T0/B0/abcDEF", "abcDEF"),
            ("eyJhbGciOi.eyJzdWIiOi.c2lnbmF0dXJl", "c2lnbmF0dXJl"),
            ("curl -u ana:s3nh4 https://x", "s3nh4"),
            ("mysqldump -h db -ps3nh4 shop", "s3nh4"),
            ("-----BEGIN RSA PRIVATE KEY-----\nMIIEow\nabc\n", "MIIEow"),
            (
                "a\n-----BEGIN PRIVATE KEY-----\nMIIE\n-----END PRIVATE KEY-----\nb",
                "MIIE",
            ),
        ] {
            let masked = masked(text);
            assert!(!masked.contains(secret), "{text}: {masked}");
            assert!(masked.contains(MASK), "{text}: {masked}");
            assert_eq!(super::masked(&masked), masked, "twice: {text}");
        }
    }

    #[test]
    fn what_is_no_secret_stays() {
        for text in [
            "the password field is empty",
            "a secret garden, a token of thanks",
            "fn token(password: String) -> Result<Token, Error>",
            "const token = await getToken(user)",
            "let api_key = config.api_key;",
            "password = process.env.DB_PASSWORD",
            "TOKEN=$TOKEN npm run x",
            "authorization: required",
            "tokens: 4096 of 8192",
            "a basic idea and a bearer of news",
            "grant_type=client_credentials&scope=a",
            "tests pass: 120 of 130, bypass: v2beta1",
            "all 130 tests pass 2026-12-25",
            "compass = a1b2c3d4",
            "PWD=/home/ana/web OLDPWD=/home/ana",
            "PRIMARY KEY (id), sort_key: created_at2",
            "the key: v2-of-the-plan",
            "key: 'src/index.ts'",
            "git@github.com:acme/shop.git",
            "ssh://git@github.com/acme/shop.git",
            "postgres://ana@localhost/shop",
            "https://example.com/@acme/shop?by=ana@example.com",
            "https://example.com/a and ana@example.com",
            "KEY: the one that opens it",
            "const KEY = 'src'",
            "docker run -p 80:80 -u 1000:1000 x",
            "https://example.com/a?b=1",
            "src/token.rs:12",
        ] {
            assert_eq!(masked(text), text);
        }
    }

    #[test]
    fn a_long_text_is_masked_soon() {
        let text = "password: x token= key a1 ".repeat(20_000);
        let started = std::time::Instant::now();
        masked(&text);
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
    }

    #[test]
    fn a_value_is_masked_under_its_name_and_the_rest_stays() {
        for (name, value, kept) in [
            (
                "stdout",
                json!("export API_KEY=k3y-IN-TEXT"),
                json!("export API_KEY=[masked]"),
            ),
            ("api_token", json!("a1b2c3d4"), json!(MASK)),
            ("api_token", json!(1234567890), json!(MASK)),
            // A value with a secret's name in it is still all of the secret.
            ("password", json!("my secret horses"), json!(MASK)),
            ("password", json!("my secret horses1"), json!(MASK)),
            // So is one that holds a secret of a known shape beside another.
            (
                "set-cookie",
                json!(format!(
                    "a={}.{}.c2lnbmF0dXJl; Path=/, b=1a2b3c4d5e; HttpOnly",
                    "eyJhbGciOi", "eyJzdWIiOi"
                )),
                json!(MASK),
            ),
            (
                "env",
                json!([{ "DB_PASSWORD": "correct horse", "PORT": 8080 }]),
                json!([{ "DB_PASSWORD": MASK, "PORT": 8080 }]),
            ),
        ] {
            let mut details = json!({ "status": "denied", "of": { name: value } });
            mask_value(None, &mut details);
            assert_eq!(details, json!({ "status": "denied", "of": { name: kept } }));
        }

        let mut named = json!({ "https://ana:pw-1234@example.com/x": "ok" });
        mask_value(None, &mut named);
        assert_eq!(named, json!({ "https://[masked]example.com/x": "ok" }));

        let plain = json!({
            "code": 0,
            "path": "/w/web/src/token.ts",
            "token_file": "/run/x/app",
            "token": "$TOKEN",
            "password_set": true,
            "cookie": null,
            // Written as a field, the number runs on into `\nmodel`.
            "content": "max_tokens: 4096\nmodel: x",
            "lines": ["a secret garden", 1234567890],
        });
        let mut details = plain.clone();
        mask_value(None, &mut details);
        assert_eq!(details, plain);

        // Put together here, so that the file holds no line that reads as a key.
        let edge = |edge: &str, kind: &str| format!("-----{edge} {kind}PRIVATE KEY-----");
        let mut lines = json!({ "lines": [
            "a",
            edge("BEGIN", ""),
            "MIIabc123",
            edge("END", ""),
            "b",
            edge("BEGIN", "RSA "),
            "MIIEow",
        ] });
        mask_value(None, &mut lines);
        assert_eq!(
            lines,
            json!({ "lines": ["a", MASK, MASK, MASK, "b", MASK, MASK] })
        );
    }
}
