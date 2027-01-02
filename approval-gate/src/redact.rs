//! Recursive argument redaction for pending records and denial envelopes.
//! Pure and immutable — never mutates its input. This is what makes pending
//! records safe to forward to notification channels.

use serde_json::Value;

pub const ARGS_EXCERPT_LEN_CAP: usize = 256;

/// Hard ceiling on recursion depth. Args are caller-influenced, so an
/// adversarial payload (deeply nested) must not overflow the stack —
/// past this depth the subtree collapses to a sentinel.
pub const MAX_REDACT_DEPTH: usize = 64;

const MAX_DEPTH_SENTINEL: &str = "<max-depth>";
pub const REDACTED: &str = "<redacted>";

const REDACT_KEYS: [&str; 11] = [
    "password",
    "token",
    "api_key",
    "apikey",
    "secret",
    "auth",
    "authorization",
    "access_key",
    "access_token",
    "refresh_token",
    "private_key",
];

fn is_secret_key(key: &str) -> bool {
    let lower = key.to_lowercase();
    if REDACT_KEYS.contains(&lower.as_str()) {
        return true;
    }
    REDACT_KEYS
        .iter()
        .any(|suffix| lower.ends_with(&format!("_{suffix}")))
}

/// Endings that name a credential, matched against a key trimmed, lowercased
/// and with `-` and `_` removed (`accessToken`, `x-api-key`, `client_secret`,
/// `"Authorization "`). Plural `tokens` is left out on purpose: `max_tokens`,
/// `tokens_used` and `token_count` are usage figures, not credentials; the
/// plurals that are credentials are listed whole.
const CREDENTIAL_ENDINGS: [&str; 39] = [
    "password",
    "passwords",
    "passwordconfirm",
    "passwordconfirmation",
    "passwd",
    "passcode",
    "passphrase",
    "secret",
    "secrets",
    "token",
    "accesstokens",
    "apitokens",
    "authtokens",
    "refreshtokens",
    "jwt",
    "bearer",
    "apikey",
    "apikeys",
    "accesskey",
    "accesskeys",
    "secretkey",
    "secretkeys",
    "privatekey",
    "privatekeys",
    "privatekeypem",
    "sshkey",
    "sshkeys",
    "signingkey",
    "signingkeys",
    "clientkey",
    "clientkeys",
    "auth",
    "authorization",
    "authheader",
    "authheaders",
    "credential",
    "credentials",
    "cookie",
    "cookies",
];

/// Endings that look like a credential but name a pagination cursor
/// (`pageToken`, `next_page_token`): an opaque position in a listing, which
/// a policy may read and which grants nothing on its own.
const CURSOR_ENDINGS: [&str; 1] = ["pagetoken"];

/// The key rule for arguments, whole for the policy function or in an excerpt:
/// wider than [`is_secret_key`]. It catches camelCase, kebab-case and compound
/// names (`githubToken`, `clientSecret`, `privateKey`, `x-api-key`, `Set-Cookie`,
/// `aws_credentials`), and every key [`is_secret_key`] catches but a page
/// token (`next_page_token`).
pub fn is_credential_key(key: &str) -> bool {
    let normalised: String = key
        .trim()
        .chars()
        .filter(|c| *c != '-' && *c != '_')
        .flat_map(char::to_lowercase)
        .collect();
    if CURSOR_ENDINGS
        .iter()
        .any(|ending| normalised.ends_with(ending))
    {
        return false;
    }
    CREDENTIAL_ENDINGS
        .iter()
        .any(|ending| normalised.ends_with(ending))
}

/// Truncate by Unicode code point (`char`) so the cap is measured the
/// same way the prior art measured it — byte-length clipping would
/// falsely truncate multi-byte-heavy strings that are within the cap.
pub fn clip(s: &str) -> String {
    let mut chars = s.chars();
    let clipped: String = chars.by_ref().take(ARGS_EXCERPT_LEN_CAP).collect();
    if chars.next().is_none() {
        s.to_string()
    } else {
        format!("{clipped}…")
    }
}

/// Walk the value tree, redacting secret-keyed values and clipping long
/// strings. Returns a brand-new tree. It hides every value
/// [`redact_secrets`] hides, and one under a `page_token` key too; a `true`,
/// `false` or `null` stays, as there.
pub fn redact(value: &Value) -> Value {
    redact_at(value, 0)
}

/// Replace only the values under credential-named keys
/// ([`is_credential_key`]), leaving every other value whole: no clipping,
/// no depth cut. A `true`, `false` or `null` under such a key stays too: it
/// is a switch (`skip_auth`, `is_secret`), not a credential. For a reader
/// that decides on the arguments (the policy function), where a clipped or
/// collapsed value would let a padded call slip
/// past it. A credential inside a value (a header in a shell command, a token
/// in a URL) is not found. The arguments were decoded from JSON, whose
/// decoder bounds their depth.
pub fn redact_secrets(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(redact_secrets).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| {
                    let kept = if is_credential_key(k) && !matches!(v, Value::Bool(_) | Value::Null)
                    {
                        Value::String(REDACTED.to_string())
                    } else {
                        redact_secrets(v)
                    };
                    (k.clone(), kept)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

fn redact_at(value: &Value, depth: usize) -> Value {
    match value {
        Value::String(s) => Value::String(clip(s)),
        Value::Array(_) | Value::Object(_) if depth >= MAX_REDACT_DEPTH => {
            Value::String(MAX_DEPTH_SENTINEL.to_string())
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(|v| redact_at(v, depth + 1)).collect())
        }
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| {
                    let secret = is_secret_key(k) || is_credential_key(k);
                    let redacted = if secret && !matches!(v, Value::Bool(_) | Value::Null) {
                        Value::String(REDACTED.to_string())
                    } else {
                        redact_at(v, depth + 1)
                    };
                    (k.clone(), redacted)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn redacts_secret_keys_case_insensitively() {
        let out = redact(&json!({ "Password": "hunter2", "cmd": "ls" }));
        assert_eq!(out, json!({ "Password": "<redacted>", "cmd": "ls" }));
    }

    #[test]
    fn redacts_suffix_matched_keys() {
        let out = redact(&json!({ "github_token": "ghp_x", "stripe_api_key": "sk_x" }));
        assert_eq!(
            out,
            json!({ "github_token": "<redacted>", "stripe_api_key": "<redacted>" })
        );
    }

    #[test]
    fn an_excerpt_hides_every_credential_the_whole_arguments_hide() {
        let args = json!({
            "clientSecret": "v1",
            "nested": [{ "accessToken": "v2", "x-api-key": "v3" }],
            "headers": { "Set-Cookie": "v4" },
            "next_page_token": "v5",
            "skip_auth": true,
            "credentials": null,
            "title": "kept",
            "max_tokens": 512
        });
        let excerpt = redact(&args);
        assert_eq!(
            excerpt,
            json!({
                "clientSecret": "<redacted>",
                "nested": [{ "accessToken": "<redacted>", "x-api-key": "<redacted>" }],
                "headers": { "Set-Cookie": "<redacted>" },
                "next_page_token": "<redacted>",
                "skip_auth": true,
                "credentials": null,
                "title": "kept",
                "max_tokens": 512
            })
        );
        assert_eq!(redact(&redact_secrets(&args)), excerpt);
    }

    #[test]
    fn redacts_non_string_secret_values_too() {
        let out = redact(&json!({ "secret": { "nested": "v" }, "token": 42 }));
        assert_eq!(
            out,
            json!({ "secret": "<redacted>", "token": "<redacted>" })
        );
    }

    #[test]
    fn clips_long_strings_with_ellipsis() {
        let long = "a".repeat(300);
        let out = redact(&json!({ "text": long }));
        let clipped = out["text"].as_str().unwrap();
        assert_eq!(clipped.chars().count(), ARGS_EXCERPT_LEN_CAP + 1);
        assert!(clipped.ends_with('…'));
    }

    #[test]
    fn clip_counts_code_points_not_bytes() {
        // 200 astral chars = 800 bytes but only 200 code points: no clip.
        let astral = "𝄞".repeat(200);
        assert_eq!(clip(&astral), astral);
        let over = "𝄞".repeat(257);
        let clipped = clip(&over);
        assert_eq!(clipped.chars().count(), ARGS_EXCERPT_LEN_CAP + 1);
    }

    #[test]
    fn recurses_through_arrays() {
        let out = redact(&json!([{ "password": "x" }, "ok"]));
        assert_eq!(out, json!([{ "password": "<redacted>" }, "ok"]));
    }

    #[test]
    fn passes_scalars_through() {
        assert_eq!(redact(&json!(42)), json!(42));
        assert_eq!(redact(&json!(true)), json!(true));
        assert_eq!(redact(&Value::Null), Value::Null);
    }

    #[test]
    fn collapses_past_max_depth() {
        let mut v = json!("leaf");
        for _ in 0..(MAX_REDACT_DEPTH + 5) {
            v = json!([v]);
        }
        let mut out = redact(&v);
        let mut depth = 0usize;
        while let Value::Array(items) = out {
            out = items.into_iter().next().unwrap();
            depth += 1;
        }
        assert_eq!(out, json!("<max-depth>"));
        assert_eq!(depth, MAX_REDACT_DEPTH);
    }

    #[test]
    fn redact_secrets_keeps_everything_but_credentials_whole() {
        let long = "a".repeat(ARGS_EXCERPT_LEN_CAP * 4);
        let mut deep = json!("leaf");
        for _ in 0..(MAX_REDACT_DEPTH + 5) {
            deep = json!([deep]);
        }
        let input = json!({
            "text": long,
            "deep": deep,
            "nested": [{ "github_token": "ghp_x", "keep": 1 }],
            "Password": { "nested": "v" }
        });
        assert_eq!(
            redact_secrets(&input),
            json!({
                "text": long,
                "deep": deep,
                "nested": [{ "github_token": "<redacted>", "keep": 1 }],
                "Password": "<redacted>"
            })
        );
    }

    #[test]
    fn credential_keys_are_caught_in_any_case_or_separator() {
        for key in [
            "accessToken",
            "clientSecret",
            "privateKey",
            "githubToken",
            "x-api-key",
            "X-Api-Key",
            "cookie",
            "Set-Cookie",
            "setcookie",
            "cookies",
            "credentials",
            "aws_credentials",
            "authorization",
            "Proxy-Authorization",
            "oauth",
            "refresh-token",
            "id_token",
            "passwd",
            "db_password",
            "aws_secret_access_key",
            "secretKey",
            "passphrase",
            "secrets",
            "passwords",
            "api_keys",
            "apiKeys",
            "access_tokens",
            "ssh_key",
            "signing_key",
            "client_key",
            "private_key_pem",
            "password_confirm",
            "passwordConfirmation",
            "auth_header",
            "authHeader",
            "jwt",
            "bearer",
            "passcode",
            "Authorization ",
            " token",
        ] {
            assert!(is_credential_key(key), "{key} should be redacted");
        }
    }

    #[test]
    fn usage_figures_and_plain_keys_are_not_credentials() {
        for key in [
            "tokens_used",
            "token_count",
            "max_tokens",
            "maxTokens",
            "input_tokens",
            "token_type",
            "author",
            "authority",
            "key",
            "sort_key",
            "session_id",
            "secretary",
            "cookie_policy",
            "cmd",
            "url",
            "pageToken",
            "page_token",
            "next_page_token",
            "nextPageToken",
            "public_key",
            "sshPublicKey",
        ] {
            assert!(!is_credential_key(key), "{key} should be kept");
        }
    }

    /// [`is_credential_key`] covers every key [`is_secret_key`] covers, page
    /// tokens aside.
    #[test]
    fn the_credential_rule_covers_the_secret_rule() {
        for key in REDACT_KEYS {
            for candidate in [key.to_string(), key.to_uppercase(), format!("github_{key}")] {
                assert!(is_secret_key(&candidate), "{candidate}");
                assert!(is_credential_key(&candidate), "{candidate}");
            }
        }
    }

    #[test]
    fn redact_secrets_replaces_camel_and_kebab_case_credentials() {
        let out = redact_secrets(&json!({
            "headers": { "x-api-key": "k", "Cookie": "c", "Accept": "json" },
            "accessToken": "t",
            "max_tokens": 512,
            "cmd": "curl -H 'Authorization: Bearer t' https://example.com"
        }));
        assert_eq!(
            out,
            json!({
                "headers": { "x-api-key": "<redacted>", "Cookie": "<redacted>", "Accept": "json" },
                "accessToken": "<redacted>",
                "max_tokens": 512,
                // A credential inside a value is not found.
                "cmd": "curl -H 'Authorization: Bearer t' https://example.com"
            })
        );
    }

    /// A switch under a credential-named key is no credential: a policy may
    /// need `skip_auth: true`. Any other value under such a key is replaced,
    /// numbers included.
    #[test]
    fn redact_secrets_keeps_switches_under_credential_keys() {
        let out = redact_secrets(&json!({
            "skip_auth": true,
            "use_auth": false,
            "is_secret": null,
            "pin_passcode": 123456,
            "auth": { "user": "u" },
            "pageToken": "CAEQAA"
        }));
        assert_eq!(
            out,
            json!({
                "skip_auth": true,
                "use_auth": false,
                "is_secret": null,
                "pin_passcode": "<redacted>",
                "auth": "<redacted>",
                "pageToken": "CAEQAA"
            })
        );
    }

    #[test]
    fn never_mutates_input() {
        let input = json!({ "password": "x", "nested": { "api_key": "y" } });
        let snapshot = input.clone();
        let _ = redact(&input);
        assert_eq!(input, snapshot);
    }
}
