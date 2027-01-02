//! What this worker tells pages by itself: `devices::on-changed` is private and
//! returns the event it is called with, which is what observers get.

use std::sync::Arc;

use iii_device_control::event_id;
use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::ExpoConfig;
use crate::models::is_a_phone;

pub const ON_CHANGED_FN: &str = "devices::on-changed";

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChangedEvent {
    /// The same when this event is delivered again.
    pub event_id: String,
    /// The device or the wish that changed, or a source; of a real phone only its
    /// source. Read `devices::list` for how things are.
    pub id: String,
}

pub const ON_PAID_FN: &str = "devices::on-paid";

/// Something that costs money was started. It is `devices::list`'s to say whether
/// it runs.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PaidEvent {
    /// The same when this event is delivered again.
    pub event_id: String,
    /// Its id in `devices::list`.
    pub device: String,
    pub model: String,
    /// The name of its source.
    pub source: String,
    /// What it costs at most, such as `$3.00`.
    pub at_most: String,
    /// Who started it, as far as that can be told: `on the iii app on Android`,
    /// `by the agent of “Login”, allowed on a page of iii's console`.
    pub by: String,
}

impl PaidEvent {
    pub fn new(device: &str, model: &str, paid: &ExpoConfig, by: String) -> Self {
        Self {
            event_id: event_id(),
            device: device.to_string(),
            model: model.to_string(),
            source: paid.called(),
            at_most: paid.cost_of(paid.max_minutes),
            by,
        }
    }
}

pub fn register(iii: &IIIClient) {
    iii.register_function(
        ON_PAID_FN,
        RegisterFunction::new(|event: PaidEvent| Ok::<_, Error>(event))
            .description(
                "A simulator that costs money was started, by whomever. No args; close it with \
                 devices::close-any if nobody wanted it.",
            )
            .private(),
    );
    iii.register_function(
        ON_CHANGED_FN,
        RegisterFunction::new(|event: ChangedEvent| Ok::<_, Error>(event))
            .description(
                "A device was asked for, is on its way, is there, or is gone, whoever did it. \
                 No args; read devices::list again.",
            )
            .private(),
    );
}

/// Tell everybody who observes it. Doesn't wait, and works from any thread.
pub fn teller(iii: Arc<IIIClient>) -> Box<dyn Fn(&str) + Send + Sync> {
    Box::new(move |id| {
        tell(
            &iii,
            ON_CHANGED_FN,
            json!({ "event_id": event_id(), "id": told(id) }),
        )
    })
}

/// Anybody may observe it, and only a person hears of a real phone.
fn told(id: &str) -> &str {
    match id.split_once('/') {
        Some((source, _)) if is_a_phone(id) => source,
        _ => id,
    }
}

/// The same for [`PaidEvent`].
pub fn teller_of_paid(iii: Arc<IIIClient>) -> Box<dyn Fn(PaidEvent) + Send + Sync> {
    Box::new(move |event| tell(&iii, ON_PAID_FN, json!(event)))
}

fn tell(iii: &Arc<IIIClient>, function: &str, payload: Value) {
    if !iii.is_observed(function) {
        return;
    }
    let request = CallRequest {
        function_id: function.to_string(),
        payload,
        action: Some(CallAction::Void),
        timeout_ms: None,
    };
    let iii = iii.clone();
    tokio::spawn(async move {
        if let Err(error) = iii.call(request).await {
            tracing::warn!(%error, "could not tell what happened to a device");
        }
    });
}

#[test]
fn a_real_phone_is_told_as_its_source_alone() {
    assert_eq!(told("studio/iii-2-phone"), "studio");
    assert_eq!(told("studio/iii-2"), "studio/iii-2");
    assert_eq!(told("studio"), "studio");
}
