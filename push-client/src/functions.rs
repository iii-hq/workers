//! The functions this worker registers, and their flags:
//!
//! | Id | Flags |
//! |---|---|
//! | `push-client::devices::register` | `observable: false` (sender secret, key) |
//! | `push-client::devices::list`, `push-client::devices::remove`, `push-client::stats` | — |
//! | `push-client::send`, `push-client::test` | `observable: false` (the plaintext) |
//! | `push-client::deliver` | the queue's target; `metadata.internal` |
//! | `push-client::on-device-changed` | `private: true` (only this worker calls it; anyone observes it) |
//! | `push-client::on-config-change` | internal observer target |
//!
//! The permission file denies `register` and `remove` to agents: the app
//! calls them over its own connection. Other workers on the engine are
//! trusted; a worker can always add its own device, which is no escalation
//! (it can read the harness already), but it can't replace an active one
//! without that device's sender secret.

use std::sync::Arc;

use iii_sdk::runtime::FunctionRef;
use iii_sdk::{Error, IIIClient, RegisterFunction};
use serde_json::json;

use crate::bus::{DELIVER_ID, DEVICE_CHANGED_ID};
use crate::service::PushClient;
use crate::types::{
    DeliverRequest, DeviceChangedEvent, DeviceRequest, EmptyRequest, RegisterRequest, SendRequest,
};

pub const REGISTER_ID: &str = "push-client::devices::register";
pub const LIST_ID: &str = "push-client::devices::list";
pub const REMOVE_ID: &str = "push-client::devices::remove";
pub const SEND_ID: &str = "push-client::send";
pub const TEST_ID: &str = "push-client::test";
pub const STATS_ID: &str = "push-client::stats";

const REGISTER_DESC: &str = "Register one of the owner's devices for push notifications, as the iii app hands it to this engine: {device_id, label, platform: ios|ipados|macos|android, relay_url, handle, sender_id, sender_secret, kid, key (base64 of 32 bytes)}. relay_url's host must be in the configuration's allowed_relay_hosts. Replacing an active registration of a device_id needs current_sender_secret (the sender secret it holds; unneeded when sender_secret is unchanged), else NOT_AUTHORIZED; a dead or corrupt one may be replaced; the same registration again changes nothing. At most 64 active devices. Answers {device_id, revision}. Not observable: the input carries the sender secret and the key.";
const LIST_DESC: &str = "The devices this engine notifies: {devices: [{device_id, label, platform, state: active|dead|corrupt, dead_reason?: sender_revoked|handle_unknown|token_dead, last_ok_ms?, revision}]}. No secret in it. A dead device needs the app to register it again; a corrupt one (a registration this version can't read, no platform) can be removed or registered again. Devices dead for 30 days are removed.";
const REMOVE_DESC: &str = "Stop notifying a device: {device_id} → {removed}. Idempotent; removes a corrupt registration too.";
const SEND_DESC: &str = "Send a notification to the owner's devices: {collapse (what it replaces: messages with the same collapse share one notification), kind: alert|update|clear, ttl_s (0-86400), payload (an object the app decrypts; this worker adds v, kind and at_ms), devices?: [device_id]}. payload.quick, when present, may only be {allow, deny} calls of harness::ask::answer or approval::resolve in their exact shapes (INVALID otherwise). Encrypts per active device (AES-256-GCM with the device's key; the relay sees only ciphertext) and queues one delivery each; answers {queued}, or QUEUE_UNAVAILABLE naming the devices not queued. item.title is cut to 120 characters and item.subagent.name to 60; a payload over 2,560 bytes then has item.summary cut, then quick dropped. Not observable: the input is the plaintext.";
const TEST_DESC: &str = "Send \"Notifications work\" to one active device: {device_id} → {queued}. DEVICE_UNKNOWN, DEVICE_DEAD or DEVICE_CORRUPT otherwise.";
const STATS_DESC: &str = "What deliveries came to since this worker started: {sent, requeued, expired, dropped, dead, superseded}. A rate-limited or failed delivery is requeued until its TTL, then counted as expired.";
const DELIVER_DESC: &str = "Internal: the delivery queue's target. Posts one encrypted message to the device's relay and records the answer (a device the relay answers handle_unknown, token_dead or 401 for is marked dead; a rate limit or an outage keeps the message for later, until its TTL). Called by the queue worker; an error retries.";
const DEVICE_CHANGED_DESC: &str = "Event, called by this worker after a device is registered, replaced, marked dead or removed: {device_id, revision}. Read push-client::devices::list for the rest. Private: only push-client calls it.";

/// Register `push-client::on-device-changed` (before the client exists, so
/// its sink can ask who observes it).
pub fn register_event(iii: &IIIClient) -> FunctionRef {
    iii.register_function(
        DEVICE_CHANGED_ID,
        RegisterFunction::new(|event: DeviceChangedEvent| Ok::<_, Error>(event))
            .description(DEVICE_CHANGED_DESC)
            .private(),
    )
}

/// Register every other function.
pub fn register(iii: &Arc<IIIClient>, client: Arc<PushClient>) {
    let c = client.clone();
    iii.register_function(
        REGISTER_ID,
        RegisterFunction::new_async(move |request: RegisterRequest| {
            let client = c.clone();
            async move { client.register(request).await.map_err(Error::from) }
        })
        .description(REGISTER_DESC)
        .observable(false),
    );

    let c = client.clone();
    iii.register_function(
        LIST_ID,
        RegisterFunction::new_async(move |_: EmptyRequest| {
            let client = c.clone();
            async move { client.list().await.map_err(Error::from) }
        })
        .description(LIST_DESC),
    );

    let c = client.clone();
    iii.register_function(
        REMOVE_ID,
        RegisterFunction::new_async(move |request: DeviceRequest| {
            let client = c.clone();
            async move { client.remove(&request.device_id).await.map_err(Error::from) }
        })
        .description(REMOVE_DESC),
    );

    let c = client.clone();
    iii.register_function(
        SEND_ID,
        RegisterFunction::new_async(move |request: SendRequest| {
            let client = c.clone();
            async move { client.send(request).await.map_err(Error::from) }
        })
        .description(SEND_DESC)
        .observable(false),
    );

    let c = client.clone();
    iii.register_function(
        TEST_ID,
        RegisterFunction::new_async(move |request: DeviceRequest| {
            let client = c.clone();
            async move { client.test(&request.device_id).await.map_err(Error::from) }
        })
        .description(TEST_DESC)
        .observable(false),
    );

    let c = client.clone();
    iii.register_function(
        STATS_ID,
        RegisterFunction::new(move |_: EmptyRequest| Ok::<_, Error>(c.stats()))
            .description(STATS_DESC),
    );

    let c = client;
    iii.register_function(
        DELIVER_ID,
        RegisterFunction::new_async(move |request: DeliverRequest| {
            let client = c.clone();
            async move { client.deliver(request).await.map_err(Error::from) }
        })
        .description(DELIVER_DESC)
        .metadata(json!({ "internal": true })),
    );
}
