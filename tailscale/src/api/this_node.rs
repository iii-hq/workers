//! The `this-device` part of the node guard: admin API changes that can take the node this
//! worker runs on off the tailnet, or its names away, are refused before they are sent: changes
//! aimed at its device, at the user who owns it, and at MagicDNS and HTTPS certificates. Which
//! node that is comes from the local client; when it cannot be told, the change is refused too.

use serde_json::Value;

use super::{Api, Request, segment};
use crate::config::WorkerConfig;
use crate::functions::{node::status_json, string_at};
use crate::guard::{self, NodeAction};

/// What the local client says of itself, and the id of its node.
async fn this_node(config: &WorkerConfig) -> Result<(Value, String), String> {
    let status = status_json(config)
        .await
        .map_err(|error| format!("could not read which node this worker runs on ({error})"))?;
    let id = string_at(&status, "/Self/ID")
        .filter(|id| !id.is_empty())
        .ok_or("the local client did not say which node this is")?;
    Ok((status, id))
}

/// Refuses a change to `device` when it is, or may be, the node this worker runs on.
pub async fn allow_device(api: &Api, device: &str) -> Result<(), String> {
    let config = api.worker();
    let Err(refusal) = guard::allow(&config, NodeAction::ThisDevice) else {
        return Ok(());
    };
    let (_, this_node) = this_node(&config)
        .await
        .map_err(|why| guard::refused(&config, &format!("{why}, so no device is changed")))?;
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
            let what = format!(
                "could not tell whether device `{device}` is the node this worker runs on ({error})"
            );
            guard::refused(&config, &what)
        })?;
    if named == this_node {
        return Err(refusal);
    }
    Ok(())
}

/// Refuses to suspend or delete `user` when they own, or may own, the node this worker runs on. A
/// tagged node belongs to no user.
pub async fn allow_user(api: &Api, user: &str) -> Result<(), String> {
    let config = api.worker();
    let Err(refusal) = guard::allow(&config, NodeAction::ThisDevice) else {
        return Ok(());
    };
    let unchanged = |why: String| guard::refused(&config, &format!("{why}, so no user is changed"));
    let (status, _) = this_node(&config).await.map_err(unchanged)?;
    let tagged = status
        .pointer("/Self/Tags")
        .and_then(Value::as_array)
        .is_some_and(|tags| !tags.is_empty());
    if tagged {
        return Ok(());
    }
    let owner = status
        .pointer("/Self/UserID")
        .and_then(|id| string_at(&status, &format!("/User/{id}/LoginName")))
        .filter(|login| !login.is_empty())
        .ok_or_else(|| unchanged("the local client did not say who owns this node".to_string()))?;
    let user = segment("user", user)?;
    let login = api
        .send(Request::get(format!("/users/{user}")))
        .await
        .and_then(|answer| {
            string_at(&answer.body, "/loginName")
                .filter(|login| !login.is_empty())
                .ok_or_else(|| "the answer names no login".to_string())
        })
        .map_err(|error| {
            let what = format!(
                "could not tell whether user `{user}` owns the node this worker runs on ({error})"
            );
            guard::refused(&config, &what)
        })?;
    if login.eq_ignore_ascii_case(&owner) {
        return Err(refusal);
    }
    Ok(())
}

/// Refuses a change that leaves `what` off for the tailnet: MagicDNS or HTTPS certificates, which
/// the names and the serve routes of the node this worker runs on need.
pub fn allow_off(api: &Api, what: &str, off: bool) -> Result<(), String> {
    let config = api.worker();
    if !off || guard::allow(&config, NodeAction::ThisDevice).is_ok() {
        return Ok(());
    }
    Err(guard::refused(
        &config,
        &format!("`this-device` on this node, whose serve routes need the tailnet's {what} on"),
    ))
}
