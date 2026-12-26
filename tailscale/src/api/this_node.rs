//! The `this-device` part of the node guard: admin API changes aimed at the node this worker
//! runs on are refused before they are sent, since one of them can take the machine off the
//! tailnet. Which node that is comes from the local client; when it cannot be told, the change
//! is refused too.

use super::{Api, Request, segment};
use crate::functions::{node::status_json, string_at};
use crate::guard::{self, NodeAction};

/// Refuses a change to `device` when it is, or may be, the node this worker runs on.
pub async fn allow_device(api: &Api, device: &str) -> Result<(), String> {
    let config = api.worker();
    let Err(refusal) = guard::allow(&config, NodeAction::ThisDevice) else {
        return Ok(());
    };
    let this_node = status_json(&config)
        .await
        .map_err(|error| format!("could not read which node this worker runs on ({error})"))
        .and_then(|status| {
            string_at(&status, "/Self/ID")
                .filter(|id| !id.is_empty())
                .ok_or_else(|| "the local client did not say which node this is".to_string())
        })
        .map_err(|why| guard::refused(&format!("{why}, so no device is changed")))?;
    let device = segment("device", device)?;
    if device == this_node {
        return Err(refusal);
    }
    // The API also takes a device's numeric id, so ask it which node this one is.
    let named = api
        .send(Request::get(format!("/device/{device}")))
        .await
        .and_then(|answer| {
            string_at(&answer.body, "/nodeId")
                .filter(|id| !id.is_empty())
                .ok_or_else(|| "the answer names no node".to_string())
        })
        .map_err(|error| {
            guard::refused(&format!(
                "could not tell whether device `{device}` is the node this worker runs on ({error})"
            ))
        })?;
    if named == this_node {
        return Err(refusal);
    }
    Ok(())
}
