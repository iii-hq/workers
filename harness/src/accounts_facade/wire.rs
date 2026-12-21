//! The wire shapes of `harness::accounts::*` (harness-hub contract §2). What
//! the facade and the families' owners both say comes from the shared crate;
//! here is what only the facade does: pins, `resolve` and tmux's feed.
//! Optional fields are absent, never `null`, unless the type says `| null`.

pub use iii_harness_accounts::wire::*;

use schemars::JsonSchema;
use schemars::r#gen::SchemaGenerator;
use schemars::schema::Schema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// One of `conversation`, `project` or `window`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PinTarget {
    /// A session id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    /// A chat project id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// A tmux pane id, e.g. `%5`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
}

/// `Some(None)` for an explicit `null`, `None` when the field is left out.
fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Deserialize)]
pub struct PinRequest {
    pub harness: String,
    pub target: PinTarget,
    /// Required, `null` included: `None` is a request without it, which is
    /// refused.
    #[serde(default, deserialize_with = "present")]
    pub account: Option<Option<String>>,
}

impl JsonSchema for PinRequest {
    fn schema_name() -> String {
        "PinRequest".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        // `account` as a client must send it: there, `null` included.
        #[derive(JsonSchema)]
        #[allow(dead_code)]
        struct PinRequest {
            harness: String,
            target: PinTarget,
            /// An account id pins the target to it; `"global"` pins it to
            /// the default account, even inside a pinned project; `null`
            /// removes the pin (the target inherits).
            #[schemars(schema_with = "Option::<String>::json_schema")]
            account: Option<String>,
        }
        PinRequest::json_schema(generator)
    }
}

/// Why a target runs on its account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EffectiveSource {
    Conversation,
    Window,
    Project,
    Default,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Effective {
    /// An account id, or `global` when the default account cannot be read.
    pub account: String,
    pub source: EffectiveSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
}

/// A window's move, as `tmux::panes::account` answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PinState {
    Following,
    Pinned,
    Moved,
    AfterTurn,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PinResponse {
    pub target: PinTarget,
    /// The pin now: an id, `global`, or `null` (inherits).
    pub account: Option<String>,
    pub effective: Effective,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<PinState>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct PinsRequest {
    #[serde(default)]
    pub harness: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PinnedKind {
    Project,
    Window,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PinnedTarget {
    pub kind: PinnedKind,
    /// The project id or the pane id.
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// A window's tmux session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Pin {
    pub harness: String,
    pub target: PinnedTarget,
    pub account: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PinsResponse {
    pub pins: Vec<Pin>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ResolveRequest {
    pub harness: String,
    /// An absolute folder on the engine's computer (`~` is expanded).
    pub folder: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResolveSource {
    Project,
    Default,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ResolveResponse {
    /// The project's account, or `global` (follow the default account).
    pub account: String,
    pub source: ResolveSource,
    /// The project whose folder holds `folder`, pinned or not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
}

/// What the facade's tmux feed target receives: tmux's overview, read
/// leniently (only `usage` and the panes matter here). No `Debug`: a
/// sign-in in `usage` carries its link.
#[derive(Clone, Default, Deserialize, JsonSchema)]
pub struct TmuxOverview {
    #[serde(default)]
    #[schemars(with = "Option<Map<String, Value>>")]
    pub sessions: Option<Value>,
    #[serde(default)]
    #[schemars(with = "Option<Map<String, Value>>")]
    pub usage: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Ack {
    pub ok: bool,
}
