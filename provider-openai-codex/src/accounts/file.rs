//! What a `CODEX_HOME`'s `auth.json` holds. Read-only: the Codex CLI writes
//! it, and renews it.

use std::io::ErrorKind;
use std::path::Path;

use serde_json::Value;

use crate::auth;

/// No `Debug`: it holds tokens.
pub enum AuthFile {
    /// No sign-in, for sure.
    Nothing,
    /// There may be one: the file can't be read, isn't one this version knows,
    /// or Codex keeps its sign-in in the keyring.
    Unreadable,
    /// Codex runs on an API key: signed in, but not to ChatGPT.
    ApiKey,
    ChatGpt(ChatGpt),
}

pub struct ChatGpt {
    /// As [`crate::config::build_backend_config`] takes it.
    pub credential: Value,
    pub email: Option<String>,
    pub plan: Option<String>,
}

impl ChatGpt {
    pub fn token(&self) -> Option<String> {
        crate::config::extract_access_token(&self.credential)
    }

    pub fn expired(&self) -> bool {
        auth::credential_expires_at(&self.credential).is_some_and(|at| at <= crate::now_ms() / 1000)
    }
}

pub async fn read(home: &Path) -> AuthFile {
    let home = home.to_path_buf();
    let read = tokio::task::spawn_blocking(move || read_now(&home)).await;
    read.unwrap_or(AuthFile::Unreadable)
}

fn read_now(home: &Path) -> AuthFile {
    let text = match std::fs::read_to_string(home.join("auth.json")) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return match keeps_files(home) {
                true => AuthFile::Nothing,
                false => AuthFile::Unreadable,
            };
        }
        Err(_) => return AuthFile::Unreadable,
    };
    match serde_json::from_str(&text) {
        Ok(root) => parse(&root),
        Err(_) => AuthFile::Unreadable,
    }
}

fn parse(root: &Value) -> AuthFile {
    let text = |value: &Value| value.as_str().is_some_and(|text| !text.trim().is_empty());
    let Some(fields) = root.as_object() else {
        return AuthFile::Unreadable;
    };
    let mode = root["auth_mode"].as_str();
    if matches!(mode, None | Some("chatgpt"))
        && let Some(credential) = auth::credential_from_tokens(&root["tokens"])
    {
        let claims = root["tokens"]["id_token"].as_str().and_then(auth::claims);
        let claims = claims.unwrap_or_default();
        let (email, plan) = auth::person(&claims);
        return AuthFile::ChatGpt(ChatGpt {
            credential,
            email,
            plan,
        });
    }
    if text(&root["OPENAI_API_KEY"]) {
        return AuthFile::ApiKey;
    }
    // What is left of one without a sign-in.
    let empty = fields.iter().all(|(name, value)| {
        value.is_null() || matches!(name.as_str(), "auth_mode" | "last_refresh")
    });
    match empty {
        true => AuthFile::Nothing,
        false => AuthFile::Unreadable,
    }
}

/// Whether Codex keeps this home's sign-in in `auth.json`, as it does unless
/// its settings say otherwise. Blocking.
pub fn keeps_files(home: &Path) -> bool {
    let settings = match std::fs::read_to_string(home.join("config.toml")) {
        Ok(settings) => settings,
        Err(error) => return error.kind() == ErrorKind::NotFound,
    };
    settings
        .lines()
        .filter_map(|line| line.trim().strip_prefix("cli_auth_credentials_store"))
        .filter_map(|rest| rest.trim_start().strip_prefix('='))
        .all(|value| value.trim_start().get(1..5) == Some("file"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// A made-up sign-in as Codex 0.159 writes it.
    pub(crate) fn signed_in(email: &str, chatgpt: &str, expires_in: i64) -> Value {
        let auth = json!({ "chatgpt_account_id": chatgpt, "chatgpt_plan_type": "plus" });
        let exp = crate::now_ms() / 1000 + expires_in;
        let jwt = |payload: Value| crate::auth::tests::jwt_with(payload);
        json!({
            "auth_mode": "chatgpt",
            "OPENAI_API_KEY": null,
            "tokens": {
                "id_token": jwt(json!({ "email": email, "https://api.openai.com/auth": auth })),
                "access_token": jwt(json!({ "exp": exp, "https://api.openai.com/auth": auth })),
                "refresh_token": "demo-refresh",
                "account_id": chatgpt,
            },
            "last_refresh": "2026-12-21T10:00:00Z",
        })
    }

    fn what(file: AuthFile) -> &'static str {
        match file {
            AuthFile::Nothing => "nothing",
            AuthFile::Unreadable => "unreadable",
            AuthFile::ApiKey => "api key",
            AuthFile::ChatGpt(_) => "chatgpt",
        }
    }

    #[test]
    fn a_sign_in_says_who_it_is_and_never_its_refresh_token() {
        let AuthFile::ChatGpt(ana) = parse(&signed_in("ana@studio.example", "acc-1", 3600)) else {
            panic!("a ChatGPT sign-in");
        };
        assert_eq!(ana.email.as_deref(), Some("ana@studio.example"));
        assert_eq!(ana.plan.as_deref(), Some("plus"));
        assert!(!ana.expired() && ana.token().is_some());
        assert!(!ana.credential.to_string().contains("demo-refresh"));
        // Older files have no `auth_mode`.
        let mut older = signed_in("ana@studio.example", "acc-1", -5);
        older.as_object_mut().unwrap().remove("auth_mode");
        let AuthFile::ChatGpt(older) = parse(&older) else {
            panic!("a ChatGPT sign-in");
        };
        assert!(older.expired());
    }

    #[tokio::test]
    async fn only_what_was_certainly_looked_at_is_nothing() {
        let home = tempfile::tempdir().unwrap();
        let read = || async { what(read(home.path()).await) };
        assert_eq!(read().await, "nothing");
        assert_eq!(
            what(super::read(&home.path().join("gone")).await),
            "nothing"
        );
        // Codex's settings send its sign-in elsewhere.
        for (settings, says) in [
            ("model = \"gpt-6\"\n", "nothing"),
            ("cli_auth_credentials_store = \"file\"\n", "nothing"),
            ("  cli_auth_credentials_store=\"keyring\"\n", "unreadable"),
            ("cli_auth_credentials_store = 'auto'\n", "unreadable"),
        ] {
            std::fs::write(home.path().join("config.toml"), settings).unwrap();
            assert_eq!(read().await, says, "{settings}");
        }
        std::fs::remove_file(home.path().join("config.toml")).unwrap();
        for (file, says) in [
            ("{ \"tokens\": ", "unreadable"),
            ("[]", "unreadable"),
            ("{}", "nothing"),
            (r#"{"auth_mode":"chatgpt","tokens":null}"#, "nothing"),
            (
                r#"{"auth_mode":"apikey","OPENAI_API_KEY":"demo"}"#,
                "api key",
            ),
            (
                r#"{"auth_mode":"later","tokens":{"access_token":"x"}}"#,
                "unreadable",
            ),
        ] {
            std::fs::write(home.path().join("auth.json"), file).unwrap();
            assert_eq!(read().await, says, "{file}");
        }
        std::fs::remove_file(home.path().join("auth.json")).unwrap();
        std::fs::create_dir(home.path().join("auth.json")).unwrap();
        assert_eq!(read().await, "unreadable");
    }
}
