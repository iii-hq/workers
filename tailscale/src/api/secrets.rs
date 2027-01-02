//! Credentials never pass through a function's input or output.
//!
//! - **Answers:** [`withhold`] replaces every credential in an API answer
//!   (fields named like `key`, `secret`, `clientSecret`, `token`, and any
//!   string that is a Tailscale key, `tskey-…`) with `"[withheld]"`.
//! - **New keys:** [`store`] files a key the API just minted in the `secrets`
//!   worker under a name the caller picked, created only if absent, and the
//!   caller gets `secret://NAME` back.

use serde_json::{Map, Value, json};

use super::EngineCall;
use super::WORKER_NAME;

pub const WITHHELD: &str = "[withheld]";

/// Stores a new key's value.
pub const STORE_FN: &str = "secrets::compare-and-set";

/// Reads a value this worker may read.
pub const RESOLVE_FN: &str = "secrets::resolve";

/// `secret://NAME` / `env://NAME` (scheme in any case) with a valid NAME, normalised.
pub fn reference(value: &str) -> Option<String> {
    let (scheme, name) = value.trim().split_once("://")?;
    let store = if scheme.eq_ignore_ascii_case("secret") {
        "secret"
    } else if scheme.eq_ignore_ascii_case("env") {
        "env"
    } else {
        return None;
    };
    valid_name(name).then(|| format!("{store}://{name}"))
}

/// A secret's name, as the `secrets` worker accepts it.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 128
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// The value behind a reference, asked of `secrets::resolve` as this worker.
pub async fn resolve(engine: &EngineCall, configured: &str) -> Result<String, String> {
    let reference = reference(configured).ok_or_else(|| {
        "invalid_reference: a credential must be secret://NAME or env://NAME".to_string()
    })?;
    let answer = engine(RESOLVE_FN.to_string(), json!({ "ref": reference }))
        .await
        .map_err(|error| {
            format!(
                "secret_unavailable: {reference} could not be resolved ({error}); \
                 store it in the secrets worker with `tailscale` among its consumers"
            )
        })?;
    answer
        .get("value")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| {
            format!("secret_unavailable: secrets::resolve answered {reference} without a value")
        })
}

/// Field names that hold a credential, compared lowercased without `_` and `-`.
const CREDENTIAL_FIELDS: &[&str] = &[
    "key",
    "authkey",
    "apikey",
    "secret",
    "clientsecret",
    "token",
    "accesstoken",
    "refreshtoken",
    "password",
    "privatekey",
    "s3secretaccesskey",
    "gcscredentials",
];

pub fn is_credential_field(name: &str) -> bool {
    let folded: String = name
        .chars()
        .filter(|c| !matches!(c, '_' | '-'))
        .flat_map(char::to_lowercase)
        .collect();
    CREDENTIAL_FIELDS.contains(&folded.as_str())
}

/// A string that is itself a Tailscale credential (auth key, API token, OAuth client secret).
pub fn looks_like_key(value: &str) -> bool {
    value.trim_start().starts_with("tskey-")
}

/// `text` with every `tskey-…` run inside it replaced by [`WITHHELD`].
pub fn scrub(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("tskey-") {
        out.push_str(&rest[..at]);
        out.push_str(WITHHELD);
        let tail = &rest[at..];
        let end = tail
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .unwrap_or(tail.len());
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// A withheld credential: where it was, and its value (kept only to be stored).
pub struct Withheld {
    pub path: String,
    pub value: String,
}

/// `value` with every credential replaced by [`WITHHELD`], and what was taken out.
pub fn withhold(value: Value) -> (Value, Vec<Withheld>) {
    let mut taken = Vec::new();
    let cleaned = walk(value, "", &mut taken);
    (cleaned, taken)
}

fn walk(value: Value, path: &str, taken: &mut Vec<Withheld>) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (field, inner) in map {
                let here = format!("{path}/{field}");
                let cleaned = match inner {
                    Value::String(text) if is_credential_field(&field) && !text.is_empty() => {
                        taken.push(Withheld {
                            path: here,
                            value: text,
                        });
                        Value::String(WITHHELD.to_string())
                    }
                    other => walk(other, &here, taken),
                };
                out.insert(field, cleaned);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .enumerate()
                .map(|(index, item)| walk(item, &format!("{path}/{index}"), taken))
                .collect(),
        ),
        Value::String(text) if looks_like_key(&text) => {
            taken.push(Withheld {
                path: path.to_string(),
                value: text,
            });
            Value::String(WITHHELD.to_string())
        }
        // A key inside free text (a message, a note) is cut out of it.
        Value::String(text) if text.contains("tskey-") => Value::String(scrub(&text)),
        other => other,
    }
}

/// Refuse early when `name` is taken, so a key is never minted only to be lost.
pub async fn ensure_free(engine: &EngineCall, name: &str) -> Result<(), String> {
    if !valid_name(name) {
        return Err(
            "invalid_request: the secret's name must match ^[A-Za-z_][A-Za-z0-9_.-]{0,127}$"
                .to_string(),
        );
    }
    match engine("secrets::get".to_string(), json!({ "name": name })).await {
        Ok(found) if !found.is_null() => Err(format!(
            "secret_exists: secret://{name} already exists; pick another name (nothing was created)"
        )),
        Ok(_) => Ok(()),
        // A free name answers null; an error, a missing secrets worker included, is no yes.
        Err(error) => Err(format!(
            "secret_unavailable: the secrets worker could not be asked about {name}: {error} \
             (nothing was created)"
        )),
    }
}

/// Refuse early when [`store`] could not store a value for `consumers`, for the
/// same reason. The `secrets` worker seals a value only with a usable master
/// key, takes at most 64 worker names of at most 128 bytes, and lets a worker
/// name readers besides itself only with the manager token.
pub async fn ensure_storable(engine: &EngineCall, consumers: &[String]) -> Result<(), String> {
    if consumers.iter().any(|name| {
        name.is_empty()
            || name.len() > 128
            || name.chars().any(|c| c.is_whitespace() || c.is_control())
    }) {
        return Err(
            "invalid_request: a consumer is not a worker name (nothing was created)".to_string(),
        );
    }
    if consumers.iter().filter(|name| *name != WORKER_NAME).count() > 63 {
        return Err(
            "invalid_request: at most 63 consumers besides this worker (nothing was created)"
                .to_string(),
        );
    }
    let status = engine(iii_secrets_manager::STATUS_FN.to_string(), json!({}))
        .await
        .map_err(|error| {
            format!(
                "secret_unavailable: the secrets worker could not be asked for its status: \
                 {error} (nothing was created)"
            )
        })?;
    // `no_master_key` is no fault: the first stored value creates the key file.
    let reason = status.pointer("/key/reason").and_then(Value::as_str);
    if status.pointer("/key/ok").and_then(Value::as_bool) == Some(false)
        && reason != Some("no_master_key")
    {
        return Err(format!(
            "secret_unavailable: the secrets worker cannot use its master key ({}); \
             secrets::status says how to repair it (nothing was created)",
            reason.unwrap_or("unreadable, or not the vault's")
        ));
    }
    if consumers.iter().all(|name| name == WORKER_NAME) {
        return Ok(());
    }
    // A `secrets` worker from before the manager token has no `manager`, and needs none.
    if status.get("manager").is_some_and(|m| !m.is_null())
        && iii_secrets_manager::token(&status).is_none()
    {
        return Err(
            "secret_forbidden: naming consumers takes the secrets worker's manager token, which \
             this worker cannot read (nothing was created); leave `consumers` out, or set the \
             same III_SECRETS_MANAGER_TOKEN for the secrets worker and this one"
                .to_string(),
        );
    }
    Ok(())
}

/// File `value` as `secret://NAME`, readable by this worker and `consumers`.
pub async fn store(
    engine: &EngineCall,
    name: &str,
    value: &str,
    consumers: &[String],
) -> Result<String, String> {
    let mut readers = vec![WORKER_NAME.to_string()];
    readers.extend(
        consumers
            .iter()
            .filter(|c| c.as_str() != WORKER_NAME)
            .cloned(),
    );
    let shared = readers.len() > 1;
    let mut payload = json!({
        "name": name,
        "expected": null,
        "value": value,
        "consumers": readers,
    });
    // Naming other readers takes the manager token, where the secrets worker
    // has one.
    if shared
        && let Ok(status) = engine(iii_secrets_manager::STATUS_FN.to_string(), json!({})).await
    {
        iii_secrets_manager::attach(&mut payload, &status);
    }
    let taken = || {
        format!(
            "secret_exists: secret://{name} appeared while the key was created; the new key was not kept"
        )
    };
    let answer = match engine(STORE_FN.to_string(), payload).await {
        Ok(answer) => answer,
        Err(error) => {
            let error = scrub(&error.replace(value, WITHHELD));
            // Refused: another worker has the name by now, or the manager token is wrong.
            if error.contains("SECRET_FORBIDDEN") {
                return Err(format!(
                    "secret_forbidden: the secrets worker refused secret://{name} ({error}); the \
                     new key was not kept, and a secret of that name is not this key"
                ));
            }
            // The answer may be lost and the value stored: what is there now decides, not
            // the name alone, which another writer may have taken.
            return match resolve(engine, &format!("secret://{name}")).await {
                Ok(kept) if kept == value => Ok(format!("secret://{name}")),
                Ok(_) => Err(taken()),
                Err(_) => Err(format!(
                    "secret_unavailable: storing secret://{name} failed ({error}) and it could not \
                     be read back, so whether secret://{name} holds the new key is unknown"
                )),
            };
        }
    };
    if answer.get("swapped").and_then(Value::as_bool) != Some(true) {
        return Err(taken());
    }
    Ok(format!("secret://{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_are_normalised() {
        assert_eq!(
            reference("SECRET://TS_KEY").as_deref(),
            Some("secret://TS_KEY")
        );
        assert_eq!(reference("env://TS_KEY").as_deref(), Some("env://TS_KEY"));
        assert!(reference("tskey-abc").is_none());
        assert!(reference("vault://X").is_none());
        assert!(reference("secret://9bad").is_none());
    }

    #[test]
    fn answers_lose_every_credential() {
        let (clean, taken) = withhold(json!({
            "id": "k1",
            "key": "tskey-auth-k1-SECRET",
            "nested": [{"clientSecret": "s3cr3t", "name": "ok"}],
            "note": "tskey-client-x",
            "keyExpiryDisabled": false,
        }));
        assert_eq!(clean["key"], WITHHELD);
        assert_eq!(clean["nested"][0]["clientSecret"], WITHHELD);
        assert_eq!(clean["nested"][0]["name"], "ok");
        assert_eq!(clean["note"], WITHHELD);
        assert_eq!(clean["keyExpiryDisabled"], false);
        assert_eq!(taken.len(), 3);
        assert!(!clean.to_string().contains("SECRET"));
    }

    #[test]
    fn keys_inside_text_are_cut_out() {
        assert_eq!(scrub("use tskey-auth-k1-ABC now"), "use [withheld] now");
        assert_eq!(scrub("a tskey-x, b tskey-y"), "a [withheld], b [withheld]");
        let (clean, _) = withhold(json!({"message": "key tskey-auth-k1-ABC was revoked"}));
        assert_eq!(clean["message"], "key [withheld] was revoked");
    }

    #[test]
    fn credential_fields_are_matched_loosely() {
        for name in [
            "key",
            "clientSecret",
            "client_secret",
            "s3SecretAccessKey",
            "Token",
        ] {
            assert!(is_credential_field(name), "{name}");
        }
        for name in [
            "keyType",
            "keyExpiryDisabled",
            "nodeKey",
            "tokenType",
            "secrets",
        ] {
            assert!(!is_credential_field(name), "{name}");
        }
    }
}
