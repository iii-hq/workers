//! The keys of this machine, in the vault of the `secrets` worker.
//!
//! One secret holds a seed for each team this machine is on. Nothing else is
//! kept there: a person's and a conversation's keys come sealed to it from the
//! server.

use std::collections::BTreeMap;

use iii_chat_protocol::keys::MachineKeys;
use iii_chat_protocol::{ChatError, Res};
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::WORKER_NAME;

const SECRET: &str = "CHAT_CLIENT_MACHINES";

/// The name the secrets worker knows this worker by.
fn me() -> String {
    std::env::var("III_WORKER_NAME")
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| WORKER_NAME.into())
}

async fn ask(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        timeout_ms: Some(15_000),
        ..CallRequest::new(function_id, payload)
    })
    .await
}

fn away(error: &Error) -> ChatError {
    let code = match error {
        Error::Remote { code, .. } => code.as_str(),
        _ => "no answer",
    };
    tracing::warn!(code, "the vault did not answer");
    ChatError::new(
        "VAULT_UNAVAILABLE",
        format!(
            "This machine's keys are in the secrets worker, which does not give them ({code}). Check that it is running."
        ),
    )
}

async fn read(iii: &IIIClient) -> Res<Option<String>> {
    let reference = format!("secret://{SECRET}");
    match ask(iii, "secrets::resolve", json!({ "ref": reference })).await {
        Ok(answer) => Ok(answer["value"].as_str().map(str::to_owned)),
        Err(Error::Remote { code, message, .. })
            if code.eq_ignore_ascii_case("SECRET_NOT_FOUND")
                || message.contains("SECRET_NOT_FOUND") =>
        {
            Ok(None)
        }
        Err(error) => Err(away(&error)),
    }
}

/// The keys for `place` (a team and a name on it), made on the first call. `renew` makes others in their place.
pub async fn keys(iii: &IIIClient, place: &str, renew: bool) -> Res<MachineKeys> {
    // Another copy of this worker may write at the same time.
    for _ in 0..5 {
        let before = read(iii).await?;
        let mut seeds: BTreeMap<String, String> = match &before {
            None => BTreeMap::new(),
            Some(text) => serde_json::from_str(text).map_err(|_| {
                ChatError::new(
                    "VAULT_BROKEN",
                    format!("The secret {SECRET} is not what chat-client wrote. Restore it, or delete it and set this machine up again."),
                )
            })?,
        };
        if let Some(seed) = seeds.get(place).filter(|_| !renew) {
            return MachineKeys::from_text(seed);
        }
        let keys = MachineKeys::generate();
        seeds.insert(place.to_owned(), keys.to_text().to_string());
        let value = json!(seeds).to_string();
        let swap = json!({
            "name": SECRET, "expected": before, "value": value, "consumers": [me()],
        });
        let answer = ask(iii, "secrets::compare-and-set", swap)
            .await
            .map_err(|e| away(&e))?;
        if answer["swapped"] == true {
            return Ok(keys);
        }
    }
    Err(ChatError::new(
        "VAULT_UNAVAILABLE",
        "The secrets worker did not keep this machine's keys. Try again.",
    ))
}
