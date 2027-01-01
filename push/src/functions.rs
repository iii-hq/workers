//! The functions this worker registers, and their flags:
//!
//! | Id | Flags |
//! |---|---|
//! | `push::apns::send`, `push::fcm::send` | `observable: false` (device tokens) |
//! | `push::on-token-dead` | `private: true` (only this worker calls it; anyone observes it) |
//! | `push::status` | — |
//! | `push::mock::sent` | only in `mode: mock`; `observable: false` (device tokens) |
//! | `push::mock::script` | only in `mode: mock` |
//! | `push::on-secret-change` | internal observer target; `observable: false` |
//! | `push::on-config-change` | internal observer target |

use std::sync::{Arc, Mutex};

use iii_sdk::runtime::FunctionRef;
use iii_sdk::{Capture, Error, IIIClient, ObserverHandle, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use crate::events::TOKEN_DEAD_ID;
use crate::secrets::ON_CHANGED_ID;
use crate::service::Push;
use crate::types::{
    ApnsSendRequest, EmptyRequest, FcmSendRequest, MockScriptRequest, MockSentRequest, Mode,
    TokenDeadEvent,
};

pub const APNS_SEND_ID: &str = "push::apns::send";
pub const FCM_SEND_ID: &str = "push::fcm::send";
pub const STATUS_ID: &str = "push::status";
pub const MOCK_SENT_ID: &str = "push::mock::sent";
pub const MOCK_SCRIPT_ID: &str = "push::mock::script";
pub const SECRET_CHANGED_ID: &str = "push::on-secret-change";

const APNS_SEND_DESC: &str = "Send one notification to APNs (HTTP/2, token-based authentication). Input: token (hex), topic (bundle id), environment (production|sandbox), push_type, priority (10|5|1), optional collapse_id and expiration_s (a UNIX time ahead, or 0), and the JSON payload (at most 4096 bytes; 5120 for voip). Answers {outcome: sent|unregistered|retry|rejected, status, reason?, retry_after_s?, apns_id?}: unregistered only for APNs 410 (it also calls push::on-token-dead); BadDeviceToken and DeviceTokenNotForTopic are rejected. Errors NOT_CONFIGURED, CREDENTIALS_UNAVAILABLE, CREDENTIALS_INVALID or SETUP_INVALID (APNs refused the key, team or topic) when this worker's own setup is at fault. Not observable: inputs carry device tokens.";
const FCM_SEND_DESC: &str = "Send one message to FCM (HTTP v1, service-account OAuth). Input: message (an FCM v1 Message without token, topic or condition), token, optional validate_only. Answers {outcome: sent|unregistered|retry|rejected, status, reason?, retry_after_s?, name?}: unregistered only for UNREGISTERED or INVALID_ARGUMENT on the token (it also calls push::on-token-dead). Errors NOT_CONFIGURED, CREDENTIALS_UNAVAILABLE, CREDENTIALS_INVALID or SETUP_INVALID (FCM refused the project, role, sender or APNs credentials) when this worker's own setup is at fault. Not observable: inputs carry device tokens.";
const TOKEN_DEAD_DESC: &str = "Event, called by this worker after every unregistered outcome (APNs 410, FCM UNREGISTERED or INVALID_ARGUMENT on the token): {provider: apns|fcm, token_sha256, reason, at_ms}. Observe it to drop dead tokens; filter on input.provider. Fire-and-forget: a lost call is made again at the next send to that token. Private: only push calls it.";
const STATUS_DESC: &str = "The worker's mode (live|mock), whether apns and fcm are configured, and the age of the APNs provider token and the FCM access token in use. No credential in it.";
const MOCK_SENT_DESC: &str = "Mock mode only (registered only while mode is mock): the messages that reached the mock provider, oldest first (the last 1000), with each send's input and answer; the device token only as token_sha256 and its last 6 characters. Optional provider filter; clear: true empties the record after reading. A mode switch empties it too. Not observable: entries carry payloads.";
const MOCK_SCRIPT_DESC: &str = "Mock mode only (registered only while mode is mock): queue the next outcomes of one provider ({provider, outcomes: [{outcome, status?, reason?, retry_after_s?}], replace?}). Each send that passes the checks takes the next one; with none queued it is sent. Answers how many stay queued per provider. A mode switch empties the script.";

/// Register every function that does not depend on the mode, and return the
/// handle that registers the mock functions while the mode is `mock`.
pub fn register(iii: &Arc<IIIClient>, push: Arc<Push>) -> Arc<MockFunctions> {
    let apns = push.clone();
    iii.register_function(
        APNS_SEND_ID,
        RegisterFunction::new_async(move |request: ApnsSendRequest| {
            let push = apns.clone();
            async move { push.apns_send(&request).await.map_err(Error::from) }
        })
        .description(APNS_SEND_DESC)
        .observable(false),
    );

    let fcm = push.clone();
    iii.register_function(
        FCM_SEND_ID,
        RegisterFunction::new_async(move |request: FcmSendRequest| {
            let push = fcm.clone();
            async move { push.fcm_send(&request).await.map_err(Error::from) }
        })
        .description(FCM_SEND_DESC)
        .observable(false),
    );

    iii.register_function(
        TOKEN_DEAD_ID,
        RegisterFunction::new(|event: TokenDeadEvent| Ok::<_, Error>(event))
            .description(TOKEN_DEAD_DESC)
            .private(),
    );

    let status = push.clone();
    iii.register_function(
        STATUS_ID,
        RegisterFunction::new_async(move |_: EmptyRequest| {
            let push = status.clone();
            async move { Ok::<_, Error>(push.status().await) }
        })
        .description(STATUS_DESC),
    );

    Arc::new(MockFunctions {
        iii: iii.clone(),
        push,
        registered: Mutex::new(Vec::new()),
    })
}

/// `push::mock::*`, registered only while the mode is `mock`.
pub struct MockFunctions {
    iii: Arc<IIIClient>,
    push: Arc<Push>,
    registered: Mutex<Vec<FunctionRef>>,
}

impl MockFunctions {
    /// Register or unregister the mock functions to match `mode`.
    pub fn reconcile(&self, mode: Mode) {
        let mut registered = self.registered.lock().unwrap_or_else(|p| p.into_inner());
        match (mode, registered.is_empty()) {
            (Mode::Mock, true) => {
                let sent = self.push.clone();
                registered.push(
                    self.iii.register_function(
                        MOCK_SENT_ID,
                        RegisterFunction::new(move |request: MockSentRequest| {
                            Ok::<_, Error>(sent.mock().sent(&request))
                        })
                        .description(MOCK_SENT_DESC)
                        .observable(false),
                    ),
                );
                let script = self.push.clone();
                registered.push(
                    self.iii.register_function(
                        MOCK_SCRIPT_ID,
                        RegisterFunction::new(move |request: MockScriptRequest| {
                            Ok::<_, Error>(script.mock().script(&request))
                        })
                        .description(MOCK_SCRIPT_DESC),
                    ),
                );
                tracing::info!(
                    "mock mode: nothing is sent; push::mock::sent and push::mock::script registered"
                );
            }
            (Mode::Live, false) => {
                for function in registered.drain(..) {
                    function.unregister();
                }
                tracing::info!("live mode: push::mock::* unregistered");
            }
            _ => {}
        }
    }

    pub fn is_registered(&self) -> bool {
        !self
            .registered
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_empty()
    }
}

/// What `push::on-secret-change` receives: the `Observed` envelope of a
/// `secrets::on-changed` call, captured as output. Closed: the fields are the
/// SDK's `Observed` and the secrets worker's `ChangedEvent`, nothing else.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretChangedObserved {
    pub observer_id: String,
    pub activation_id: String,
    pub function_id: String,
    #[serde(default)]
    pub namespace: Option<String>,
    pub invocation_id: String,
    pub status: String,
    #[serde(default)]
    pub input: Option<Value>,
    #[serde(default)]
    pub output: Option<SecretChangedEvent>,
    #[serde(default)]
    pub error: Option<Value>,
    #[serde(default)]
    pub caller: Option<Value>,
    #[serde(default)]
    pub metadata: Option<Value>,
    pub started_at_ms: u64,
    pub duration_ms: f64,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

/// A `secrets::on-changed` event. Never carries a value.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretChangedEvent {
    pub name: String,
    /// `secret://NAME` or `env://NAME`.
    #[serde(rename = "ref")]
    pub reference: String,
    /// `created`, `rotated`, `deleted`, `access_changed`.
    pub action: String,
    #[serde(default)]
    pub fingerprint: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SecretChangedResponse {
    /// A cached credential was dropped; the next send reads it again.
    pub evicted: bool,
}

/// Register `push::on-secret-change` and observe `secrets::on-changed` with
/// it: a rotated, deleted or re-shared secret is read again at the next send.
/// While the `secrets` worker is absent the observer stays pending.
pub fn observe_secret_changes(iii: &Arc<IIIClient>, push: Arc<Push>) -> ObserverHandle {
    iii.register_function(
        SECRET_CHANGED_ID,
        RegisterFunction::new_async(move |observed: SecretChangedObserved| {
            let push = push.clone();
            async move {
                let Some(event) = observed.output else {
                    return Ok::<_, Error>(SecretChangedResponse { evicted: false });
                };
                let evicted = push
                    .secrets()
                    .evict(Some(&event.name), Some(&event.reference))
                    .await;
                if evicted {
                    tracing::info!(
                        name = event.name,
                        action = event.action,
                        "a credential changed; it is read again at the next send"
                    );
                }
                Ok(SecretChangedResponse { evicted })
            }
        })
        .description("Internal: drop a cached APNs key or FCM service account after the secrets worker changed it.")
        .metadata(json!({ "internal": true }))
        .observable(false),
    );
    iii.observe(
        Source::function(ON_CHANGED_ID).capture([Capture::Output]),
        SECRET_CHANGED_ID,
    )
}
