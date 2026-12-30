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

/// `{ harness?, session_id? }`: one family, or all of them, and the account a
/// chat runs on. What an owner is asked has no chat: the pins are ours.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ListRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    /// A chat: answer as `chat` the account it runs on, whatever `harness`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// The account a chat's next turn runs on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChatAccount {
    /// The family's id.
    pub family: String,
    pub account_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ListResponse {
    /// `1`.
    pub contract: u32,
    pub harnesses: Vec<Family>,
    /// Only with `session_id`: `null` when the chat runs on no account, when
    /// the one it is pinned to is gone, and when that can't be told now.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<ChatAccount>")]
    pub chat: Option<Option<ChatAccount>>,
}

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

/// `set_default`'s request (contract §2.9): the families' own, with `now`
/// (harness-hub D394), which only the facade reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SetDefaultRequest {
    pub harness: String,
    pub account: String,
    /// claude-code: when the switch waits for the Chat's conversations
    /// alone, also stop what holds it (an answer under way, sub-agents) in
    /// those conversations. When anything else holds it (a terminal, a
    /// window, a `claude --bg` started by hand, a conversation that went to
    /// work after that), nothing stops: the answer is `waiting`, with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<bool>,
}

impl SetDefaultRequest {
    /// As a family's owner takes it: an owner's switch never waits.
    pub fn owned(&self) -> iii_harness_accounts::wire::SetDefaultRequest {
        iii_harness_accounts::wire::SetDefaultRequest {
            harness: self.harness.clone(),
            account: self.account.clone(),
        }
    }
}

/// `switch_now`'s request (harness-hub D393).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SwitchNowRequest {
    /// The account family, `claude-code`.
    pub harness: String,
    /// The Chat conversation (its session id) to move to its account now.
    pub conversation: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SwitchNowState {
    /// Its agent stopped and started again on the account.
    Moved,
    /// Nothing to move: it already runs there, or nothing runs.
    Unchanged,
}

/// What a "Switch now" stopped.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SwitchStopped {
    /// Its answer under way.
    pub answer: bool,
    pub sub_agents: u32,
    /// Its background shells and monitors, which end with the move.
    pub commands: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SwitchNowResponse {
    pub state: SwitchNowState,
    /// The account its agent runs on now: an id, or `global` (the default
    /// account's own place). Absent when that can't be told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    pub stopped: SwitchStopped,
}
