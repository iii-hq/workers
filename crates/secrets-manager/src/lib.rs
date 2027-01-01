//! The caller's half of the `secrets` worker's manager token.
//!
//! The console presents `manager_token` for `secrets::set`, `access`, `import`
//! and `delete`, and for `secrets::form::fill`, `not-now` and `remove`.
//! A worker acting for the person reads the token where `secrets::status`
//! says it is and puts it in the payload:
//!
//! ```
//! # let status = serde_json::json!({});
//! let mut payload = serde_json::json!({ "name": "GH_TOKEN", "consumers": ["github"] });
//! // `status` is the answer of `secrets::status`.
//! iii_secrets_manager::attach(&mut payload, &status);
//! ```
//!
//! A `secrets` worker from before the token says nothing about it, and the
//! payload stays as it was. So does one whose file this process cannot read:
//! the call is then refused, with a message that says what to do.
use std::path::Path;

use serde_json::Value;

pub const STATUS_FN: &str = "secrets::status";
pub const TOKEN_ENV: &str = "III_SECRETS_MANAGER_TOKEN";
/// The request field that carries the token.
pub const FIELD: &str = "manager_token";
const TOKEN_FILE: &str = "manager.token";
const MIN_LEN: usize = 32;
/// A token is under 100 bytes; anything longer is some other file.
const MAX_LEN: u64 = 4096;

/// Whether to attach the token to a console call.
pub fn takes_token(function_id: &str) -> bool {
    matches!(
        function_id,
        "secrets::set"
            | "secrets::access"
            | "secrets::import"
            | "secrets::delete"
            | "secrets::form::fill"
            | "secrets::form::not-now"
            | "secrets::form::remove"
    )
}

/// The token `status` (the answer of `secrets::status`) points to.
pub fn token(status: &Value) -> Option<String> {
    token_with(status, std::env::var(TOKEN_ENV).ok())
}

fn token_with(status: &Value, env: Option<String>) -> Option<String> {
    let manager = status.get("manager")?;
    let text = match manager.get("token_source")?.as_str()? {
        "env" => env?,
        "file" => {
            let path = Path::new(manager.get("token_file")?.as_str()?);
            // The path comes from another worker: read nothing but a token.
            if !path.is_absolute()
                || path.file_name()? != TOKEN_FILE
                || std::fs::metadata(path).ok()?.len() > MAX_LEN
            {
                return None;
            }
            std::fs::read_to_string(path).ok()?
        }
        _ => return None,
    };
    let text = text.trim();
    (text.len() >= MIN_LEN && !text.contains(char::is_whitespace)).then(|| text.to_owned())
}

/// Put the token in `payload`, unless there is none or it already has one.
pub fn attach(payload: &mut Value, status: &Value) {
    if let Some(fields) = payload.as_object_mut()
        && !fields.contains_key(FIELD)
        && let Some(token) = token(status)
    {
        fields.insert(FIELD.to_owned(), Value::String(token));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TOKEN: &str = "iiism_0123456789abcdef0123456789abcdef";

    #[test]
    fn the_token_is_read_from_the_file_status_names() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TOKEN_FILE);
        std::fs::write(&path, format!("{TOKEN}\n")).unwrap();
        let status = json!({"manager":{"token_source":"file","token_file":path}});

        let mut payload = json!({"name":"A"});
        attach(&mut payload, &status);
        assert_eq!(payload, json!({"name":"A","manager_token":TOKEN}));

        // One the caller gave is kept.
        let mut payload = json!({"manager_token":"given"});
        attach(&mut payload, &status);
        assert_eq!(payload, json!({"manager_token":"given"}));
    }

    #[test]
    fn an_older_secrets_worker_gets_the_payload_unchanged() {
        let mut payload = json!({"name":"A"});
        attach(&mut payload, &json!({"vault_path":"/v","count":0}));
        attach(&mut payload, &Value::Null);
        assert_eq!(payload, json!({"name":"A"}));
    }

    #[test]
    fn no_other_file_is_ever_read() {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("id_ed25519");
        std::fs::write(&other, TOKEN).unwrap();
        let words = dir.path().join(TOKEN_FILE);
        std::fs::write(&words, "some text that is long enough but is not a token").unwrap();
        for path in [
            other.to_str().unwrap(),
            words.to_str().unwrap(),
            "manager.token",
            "/missing/manager.token",
        ] {
            let status = json!({"manager":{"token_source":"file","token_file":path}});
            assert_eq!(token_with(&status, None), None, "{path}");
        }
    }

    #[test]
    fn the_environment_is_used_only_when_the_worker_uses_it() {
        let env = json!({"manager":{"token_source":"env"}});
        assert_eq!(token_with(&env, Some(TOKEN.into())).as_deref(), Some(TOKEN));
        assert_eq!(token_with(&env, None), None);
        assert_eq!(token_with(&env, Some("short".into())), None);
        let file = json!({"manager":{"token_source":"file"}});
        assert_eq!(token_with(&file, Some(TOKEN.into())), None);
    }

    #[test]
    fn only_console_changes_take_the_token() {
        for id in [
            "set",
            "access",
            "import",
            "delete",
            "form::fill",
            "form::not-now",
            "form::remove",
        ] {
            assert!(takes_token(&format!("secrets::{id}")), "{id}");
        }
        for id in [
            "get",
            "list",
            "status",
            "resolve",
            "compare-and-set",
            "form::ask",
            "form::get",
            "form::list",
            "form::readers",
            "form::add",
            "form::scrub",
            "form::forget",
            "form::on-changed",
            "form::fill-more",
            "once::set",
        ] {
            assert!(!takes_token(&format!("secrets::{id}")), "{id}");
        }
    }
}
