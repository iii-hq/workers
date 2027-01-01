//! Cross-cutting wire contracts shared by the agentic worker family.
//!
//! These shapes mirror the spec's "Cross-cutting contracts"
//! (tech-specs/2026-06-agentic/README.md): `ContentBlock`,
//! `AgentMessage`, `SessionEntry`, `SessionMeta`. They are the exact
//! JSON shapes stored and emitted by this worker — serde renames keep
//! the wire format byte-compatible with the TypeScript definitions.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::sender::MessageSender;

/// JSON object used for app-defined metadata / origin correlation.
pub type JsonMap = serde_json::Map<String, Value>;

/// An opaque JSON value kept as its compact text.
///
/// The store caches whole transcripts, and a parsed `Value` costs a heap
/// node per string and a `BTreeMap` node (about 640 bytes) per object: a
/// function result's `details` took several times its JSONL size. Fields
/// this worker only stores and hands back hold this instead: one string.
///
/// The text is what `serde_json::to_string` writes for the value (object
/// keys sorted, as `Value` serializes them), so the wire format and
/// equality are those of `Value`.
#[derive(Clone)]
pub struct RawJson(Box<str>);

impl PartialEq for RawJson {
    /// Equal text is equal JSON; different text can still be equal JSON as
    /// `Value` compares it (`-0.0` and `0.0`), so that case parses both.
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0 || matches!((self.to_value(), other.to_value()), (Ok(a), Ok(b)) if a == b)
    }
}

impl Eq for RawJson {}

impl RawJson {
    pub fn null() -> Self {
        RawJson("null".into())
    }

    /// An empty JSON object, `{}`.
    pub fn empty_object() -> Self {
        RawJson("{}".into())
    }

    /// The value as its compact text. A value nested deeper than
    /// [`MAX_RAW_JSON_DEPTH`] is refused: serde_json's parser could not
    /// read its text back, and a `RawJson` is always read back to be
    /// serialized. Only a `Value` built in code (or decoded from another
    /// `Value`) can be that deep; JSON text that parsed never is.
    pub fn from_value(value: &Value) -> Result<Self, RawJsonTooDeep> {
        // One iterator per open array or object, so the check holds memory
        // in proportion to the depth, never to the width.
        let mut open: Vec<Children<'_>> = Vec::new();
        let mut next = Some(value);
        loop {
            if let Some(children) = next.and_then(Children::of) {
                if open.len() + 1 > MAX_RAW_JSON_DEPTH {
                    return Err(RawJsonTooDeep);
                }
                open.push(children);
            }
            let Some(top) = open.last_mut() else { break };
            next = top.next();
            if next.is_none() {
                open.pop();
            }
        }
        Ok(RawJson(value.to_string().into_boxed_str()))
    }

    /// The value, parsed again. [`Self::from_value`] keeps only text the
    /// parser reads, so this does not fail in practice; it returns the
    /// error rather than panic if it ever did.
    pub fn to_value(&self) -> Result<Value, serde_json::Error> {
        serde_json::from_str(&self.0)
    }

    pub fn is_null(&self) -> bool {
        &*self.0 == "null"
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The children of one array or object, walked by [`RawJson::from_value`].
enum Children<'a> {
    Array(std::slice::Iter<'a, Value>),
    Object(serde_json::map::Values<'a>),
}

impl<'a> Children<'a> {
    fn of(value: &'a Value) -> Option<Self> {
        match value {
            Value::Array(items) => Some(Children::Array(items.iter())),
            Value::Object(map) => Some(Children::Object(map.values())),
            _ => None,
        }
    }
}

impl<'a> Iterator for Children<'a> {
    type Item = &'a Value;

    fn next(&mut self) -> Option<&'a Value> {
        match self {
            Children::Array(items) => items.next(),
            Children::Object(values) => values.next(),
        }
    }
}

/// The deepest nesting of arrays and objects serde_json's parser reads
/// back (its recursion limit fails on the 128th level).
pub const MAX_RAW_JSON_DEPTH: usize = 127;

/// A JSON value nested deeper than [`MAX_RAW_JSON_DEPTH`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("JSON value nested deeper than {MAX_RAW_JSON_DEPTH} levels")]
pub struct RawJsonTooDeep;

impl Default for RawJson {
    fn default() -> Self {
        RawJson::null()
    }
}

impl TryFrom<Value> for RawJson {
    type Error = RawJsonTooDeep;

    fn try_from(value: Value) -> Result<Self, Self::Error> {
        RawJson::from_value(&value)
    }
}

impl std::fmt::Debug for RawJson {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for RawJson {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_value()
            .map_err(serde::ser::Error::custom)?
            .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RawJson {
    // Through `Value`, not `RawValue`: these fields sit inside internally
    // tagged enums, whose buffered content `RawValue` cannot read.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        RawJson::from_value(&value).map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for RawJson {
    fn schema_name() -> String {
        Value::schema_name()
    }

    fn is_referenceable() -> bool {
        Value::is_referenceable()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        Value::json_schema(generator)
    }
}

/// Subset-equality metadata match used by `session::list`: every key in
/// `want` must equal (deep JSON equality)
/// the value stored under the same key in `have`. An empty `want`
/// matches everything; a non-empty `want` never matches a missing map.
pub fn metadata_matches(want: &JsonMap, have: Option<&JsonMap>) -> bool {
    want.iter()
        .all(|(key, value)| have.and_then(|m| m.get(key)) == Some(value))
}

/// Which sessions `session::list` and `session::search` keep by archive
/// state: `exclude` leaves out every session that counts as archived, `only`
/// keeps only those, `any` (the default) keeps every session. A session
/// counts as archived when it or an ancestor (followed through
/// `metadata.parent_session_id`, else `metadata.side_chat_of`) has
/// `metadata.archived_at`, so a sub-agent or a side chat of an archived
/// conversation is archived with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArchivedFilter {
    Exclude,
    Only,
    #[default]
    Any,
}

/// Which sessions `session::list` keeps by snooze: `exclude` leaves out every
/// session that is asleep now, `only` keeps only those, `any` (the default)
/// keeps every session. A session is asleep when it or an ancestor (followed
/// as for [`ArchivedFilter`]) has a `metadata.snoozed` whose `until` lies
/// ahead or is absent; one whose time has come is awake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SnoozedFilter {
    Exclude,
    Only,
    #[default]
    Any,
}

/// Which sessions `session::list` keeps by the settled mark: `exclude` leaves
/// out every settled session, `only` keeps only those, `any` (the default)
/// keeps every session. A session is settled when it or an ancestor (followed
/// as for [`ArchivedFilter`]) has `metadata.settled` and nothing in that
/// conversation has the status `working`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettledFilter {
    Exclude,
    Only,
    #[default]
    Any,
}

/// Which sessions `session::list` keeps by the read mark: `exclude` leaves
/// out every unread session, `only` keeps only those, `any` (the default)
/// keeps every session. A session is unread when its last turn came to its
/// end, not stopped, after its own `metadata.read_at`. One without that key
/// counts as read, as every sub-agent and side chat does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnreadFilter {
    Exclude,
    Only,
    #[default]
    Any,
}

/// The disk space a conversation takes: its session and every session that
/// has it as an ancestor (sub-agents, side chats), which is what deleting
/// the conversation's tree frees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct SessionSize {
    /// `transcript_bytes + attachment_bytes`.
    pub bytes: u64,
    /// The length of each session log of the tree as stored, superseded
    /// records included.
    pub transcript_bytes: u64,
    /// The size on disk of every attachment file of the tree (data and
    /// sidecar).
    pub attachment_bytes: u64,
    /// Sessions in the tree, the conversation itself included.
    pub sessions: u64,
}

/// Message role discriminator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
    FunctionResult,
    Custom,
}

/// Why an assistant message stopped generating.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    End,
    Length,
    FunctionCall,
    Aborted,
    Error,
}

/// Coarse error classification carried by failed assistant messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    AuthExpired,
    RateLimited,
    ContextOverflow,
    Transient,
    Permanent,
}

/// Token / cost accounting reported by providers.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Usage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
}

/// The atomic unit of message content. A message's `content` is an
/// ordered array of these.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text {
        text: String,
    },
    Image {
        /// MIME type, e.g. `image/png`.
        mime: String,
        /// Base64-encoded image bytes. Empty when the reader asked for
        /// `include_image_data: false` and the block carries an
        /// `attachment_id`: the original is then one
        /// `session::get-attachment` away.
        data: String,
        /// The stored original this inline copy was made from, when the
        /// writer also parked it with `session::put-attachment`. Lets a
        /// transcript reader skip the inline bytes and fetch them lazily;
        /// model-bound consumers ignore it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        attachment_id: Option<String>,
    },
    /// Reference to an attachment kept in the session's attachment store
    /// (`session::put-attachment` / `session::get-attachment`). The bytes
    /// are never inline; consumers that hand content to a model drop this
    /// block and rely on the text expansion that travels beside it.
    File {
        /// Id returned by `session::put-attachment`.
        attachment_id: String,
        /// Original filename.
        name: String,
        /// MIME type, e.g. `application/pdf`.
        mime: String,
        /// Original byte length.
        size: u64,
    },
    Thinking {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
    },
    FunctionCall {
        /// Unique per call, echoed by the result.
        id: String,
        /// The iii function id to invoke.
        function_id: String,
        /// Model-produced arguments (JSON).
        #[serde(default)]
        arguments: RawJson,
    },
    FunctionResult {
        function_call_id: String,
        content: Vec<ContentBlock>,
        #[serde(skip_serializing_if = "Option::is_none")]
        is_error: Option<bool>,
    },
}

impl ContentBlock {
    /// Every `attachment_id` referenced by `blocks` (recursing into
    /// `function_result` content), first occurrence order, deduplicated.
    /// Counts both `file` references and `image` blocks linked to a stored
    /// original, so `session::fork` copies every attachment the history
    /// points at and `session::delete-attachment` refuses each of them.
    pub fn attachment_ids(blocks: &[ContentBlock]) -> Vec<String> {
        fn walk(blocks: &[ContentBlock], out: &mut Vec<String>) {
            for block in blocks {
                match block {
                    ContentBlock::File { attachment_id, .. }
                    | ContentBlock::Image {
                        attachment_id: Some(attachment_id),
                        ..
                    } => {
                        if !out.iter().any(|id| id == attachment_id) {
                            out.push(attachment_id.clone());
                        }
                    }
                    ContentBlock::FunctionResult { content, .. } => walk(content, out),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(blocks, &mut out);
        out
    }

    /// Blank the inline bytes of every `image` block that can be refetched
    /// through its `attachment_id` (recursing into `function_result`
    /// content). Images without a stored original keep their bytes: they
    /// have nowhere else to be loaded from. Returns whether anything changed
    /// so callers can skip the clone when the page has no such images.
    pub fn elide_image_data(blocks: &mut [ContentBlock]) -> bool {
        let mut changed = false;
        for block in blocks {
            match block {
                ContentBlock::Image {
                    data,
                    attachment_id: Some(_),
                    ..
                } if !data.is_empty() => {
                    data.clear();
                    changed = true;
                }
                ContentBlock::FunctionResult { content, .. } => {
                    changed |= Self::elide_image_data(content);
                }
                _ => {}
            }
        }
        changed
    }
}

/// The canonical transcript message union, discriminated by `role`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum AgentMessage {
    User {
        content: Vec<ContentBlock>,
        /// Milliseconds since epoch.
        timestamp: i64,
    },
    Assistant {
        content: Vec<ContentBlock>,
        stop_reason: StopReason,
        /// Provider's raw finish reason, passed through untouched.
        #[serde(skip_serializing_if = "Option::is_none")]
        native_stop_reason: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error_message: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error_kind: Option<ErrorKind>,
        /// Report-and-continue notices (e.g. dropped unsupported param).
        #[serde(skip_serializing_if = "Option::is_none")]
        warnings: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        usage: Option<Usage>,
        /// The AGENT worker that produced this turn (`claude-code`, `pi`),
        /// when one says so. Distinct from `provider`, which names who served
        /// the model: two agents can run the same model, and a reader given
        /// only a model cannot tell which agent answered. Optional, because
        /// the harness's own turns have no agent worker to name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// The reply is still streaming: `stop_reason` is a placeholder until
        /// the final write sets the real one and clears this flag. A
        /// streaming message whose turn is no longer running was abandoned
        /// mid-stream (the writer failed or crashed before its final write).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        streaming: bool,
        model: String,
        provider: String,
        /// Milliseconds since epoch.
        timestamp: i64,
    },
    FunctionResult {
        /// Echoes the `function_call` block id this result answers.
        function_call_id: String,
        function_id: String,
        content: Vec<ContentBlock>,
        /// Opaque structured payload kept alongside the rendered content.
        #[serde(default)]
        details: RawJson,
        #[serde(default)]
        is_error: bool,
        /// Milliseconds since epoch.
        timestamp: i64,
    },
    /// Escape hatch for app-specific transcript items (system notices,
    /// UI markers, attachments, ...).
    Custom {
        /// App-defined discriminator.
        custom_type: String,
        content: Vec<ContentBlock>,
        #[serde(skip_serializing_if = "Option::is_none")]
        display: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        details: Option<RawJson>,
        /// Milliseconds since epoch.
        timestamp: i64,
    },
}

impl AgentMessage {
    pub fn role(&self) -> Role {
        match self {
            AgentMessage::User { .. } => Role::User,
            AgentMessage::Assistant { .. } => Role::Assistant,
            AgentMessage::FunctionResult { .. } => Role::FunctionResult,
            AgentMessage::Custom { .. } => Role::Custom,
        }
    }

    pub fn content(&self) -> &[ContentBlock] {
        match self {
            AgentMessage::User { content, .. }
            | AgentMessage::Assistant { content, .. }
            | AgentMessage::FunctionResult { content, .. }
            | AgentMessage::Custom { content, .. } => content,
        }
    }

    pub fn content_mut(&mut self) -> &mut Vec<ContentBlock> {
        match self {
            AgentMessage::User { content, .. }
            | AgentMessage::Assistant { content, .. }
            | AgentMessage::FunctionResult { content, .. }
            | AgentMessage::Custom { content, .. } => content,
        }
    }

    pub fn set_content(&mut self, new_content: Vec<ContentBlock>) {
        match self {
            AgentMessage::User { content, .. }
            | AgentMessage::Assistant { content, .. }
            | AgentMessage::FunctionResult { content, .. }
            | AgentMessage::Custom { content, .. } => *content = new_content,
        }
    }

    /// Strip what a usage reader never looks at (`session::messages`
    /// `content: "usage"`): assistant content keeps its `function_call`
    /// blocks with `arguments` nulled, every other role's content and
    /// `details` go. Everything else stays, so the message keeps its shape.
    pub fn project_usage(&mut self) {
        match self {
            AgentMessage::Assistant { content, .. } => content.retain_mut(|block| match block {
                ContentBlock::FunctionCall { arguments, .. } => {
                    *arguments = RawJson::null();
                    true
                }
                _ => false,
            }),
            AgentMessage::User { content, .. } => content.clear(),
            AgentMessage::FunctionResult {
                content, details, ..
            } => {
                content.clear();
                *details = RawJson::null();
            }
            AgentMessage::Custom {
                content, details, ..
            } => {
                content.clear();
                *details = None;
            }
        }
    }

    /// Set the message's own time; the entry's append time is separate.
    pub fn set_timestamp(&mut self, new_timestamp: i64) {
        match self {
            AgentMessage::User { timestamp, .. }
            | AgentMessage::Assistant { timestamp, .. }
            | AgentMessage::FunctionResult { timestamp, .. }
            | AgentMessage::Custom { timestamp, .. } => *timestamp = new_timestamp,
        }
    }

    /// Record an assistant message's terminal stop reason, ending its
    /// stream. Returns false for roles that have no stop reason.
    pub fn set_stop_reason(&mut self, reason: StopReason) -> bool {
        let AgentMessage::Assistant {
            stop_reason,
            streaming,
            ..
        } = self
        else {
            return false;
        };
        *stop_reason = reason;
        *streaming = false;
        true
    }

    /// Mark an assistant message as streaming again (a regeneration over a
    /// finished reply). Returns false for roles that never stream.
    pub fn mark_streaming(&mut self) -> bool {
        let AgentMessage::Assistant { streaming, .. } = self else {
            return false;
        };
        *streaming = true;
        true
    }

    /// Set terminal usage on an assistant message. Returns false for roles
    /// that cannot carry model usage.
    pub fn set_usage(&mut self, new_usage: Usage) -> bool {
        let AgentMessage::Assistant { usage, .. } = self else {
            return false;
        };
        *usage = Some(new_usage);
        true
    }

    /// Record who served an assistant message: the provider and model the
    /// router resolved, which a placeholder appended before generation may
    /// not know (a turn that names only a model leaves `provider` empty).
    /// Empty values keep the old one. Returns false for other roles.
    pub fn set_served_by(
        &mut self,
        new_provider: Option<String>,
        new_model: Option<String>,
    ) -> bool {
        let AgentMessage::Assistant {
            provider, model, ..
        } = self
        else {
            return false;
        };
        if let Some(p) = new_provider.filter(|p| !p.is_empty()) {
            *provider = p;
        }
        if let Some(m) = new_model.filter(|m| !m.is_empty()) {
            *model = m;
        }
        true
    }
}

/// Bookkeeping payload of a `kind: "custom"` session entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CustomPayload {
    /// App-defined discriminator (e.g. `"compaction"`).
    pub custom_type: String,
    /// Opaque app data.
    #[serde(default)]
    pub data: RawJson,
}

/// Metadata of one stored attachment. The bytes live in the session's
/// attachment store (`session::get-attachment`), never inline in the
/// transcript: a message references them through a
/// [`ContentBlock::File`] block carrying the same `attachment_id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AttachmentMeta {
    /// Store-generated id (`a_<uuid>`), unique within the session.
    pub attachment_id: String,
    pub session_id: String,
    /// Original filename, as uploaded.
    pub name: String,
    /// MIME type, as uploaded (`application/octet-stream` when unknown).
    pub mime: String,
    /// Decoded byte length.
    pub size: u64,
    /// Lowercase hex SHA-256 of the bytes.
    pub sha256: String,
    /// Milliseconds since epoch.
    pub created_at: i64,
}

impl AttachmentMeta {
    /// The reference block a message embeds to point at this attachment.
    pub fn to_block(&self) -> ContentBlock {
        ContentBlock::File {
            attachment_id: self.attachment_id.clone(),
            name: self.name.clone(),
            mime: self.mime.clone(),
            size: self.size,
        }
    }
}

/// The entry envelope giving each stored item identity, ordering and a
/// parent link (used for forking), discriminated by `kind`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SessionEntry {
    /// A transcript message.
    Message {
        id: String,
        parent_id: Option<String>,
        /// Milliseconds since epoch (entry creation time).
        timestamp: i64,
        /// Starts at 0; increments on every content update.
        #[serde(default)]
        revision: u64,
        /// Opaque writer-supplied correlation (e.g. `{ turn_id }`).
        #[serde(skip_serializing_if = "Option::is_none")]
        origin: Option<JsonMap>,
        /// Who sent it, when that is known not to be a person here (the
        /// harness: another chat). Absent proves nothing about who wrote it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sender: Option<MessageSender>,
        message: Box<AgentMessage>,
    },
    /// Bookkeeping *about* the conversation that is not a message at
    /// all (e.g. the harness's compaction record).
    Custom {
        id: String,
        parent_id: Option<String>,
        /// Milliseconds since epoch (entry creation time).
        timestamp: i64,
        /// Starts at 0; increments on every content update.
        #[serde(default)]
        revision: u64,
        /// Opaque writer-supplied correlation (e.g. `{ turn_id }`).
        #[serde(skip_serializing_if = "Option::is_none")]
        origin: Option<JsonMap>,
        custom_type: String,
        #[serde(default)]
        data: RawJson,
    },
}

impl SessionEntry {
    pub fn id(&self) -> &str {
        match self {
            SessionEntry::Message { id, .. } | SessionEntry::Custom { id, .. } => id,
        }
    }

    pub fn parent_id(&self) -> Option<&str> {
        match self {
            SessionEntry::Message { parent_id, .. } | SessionEntry::Custom { parent_id, .. } => {
                parent_id.as_deref()
            }
        }
    }

    pub fn timestamp(&self) -> i64 {
        match self {
            SessionEntry::Message { timestamp, .. } | SessionEntry::Custom { timestamp, .. } => {
                *timestamp
            }
        }
    }

    pub fn revision(&self) -> u64 {
        match self {
            SessionEntry::Message { revision, .. } | SessionEntry::Custom { revision, .. } => {
                *revision
            }
        }
    }

    pub fn origin(&self) -> Option<&JsonMap> {
        match self {
            SessionEntry::Message { origin, .. } | SessionEntry::Custom { origin, .. } => {
                origin.as_ref()
            }
        }
    }

    pub fn is_message(&self) -> bool {
        matches!(self, SessionEntry::Message { .. })
    }

    /// Role of the wrapped message, when this is a `kind: "message"` entry.
    pub fn role(&self) -> Option<Role> {
        match self {
            SessionEntry::Message { message, .. } => Some(message.role()),
            SessionEntry::Custom { .. } => None,
        }
    }
}

/// Coarse session lifecycle status, rendered directly by consumers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Idle,
    Working,
    Done,
    Error,
}

/// Who a session is for. `user` (the default) is a human-facing chat — what the
/// console lists by default; `automation` is a machine-driven run; `e2e` is a
/// session created by an end-to-end suite (harness-e2e). Consumers filter on it
/// (`session::list` `kinds`); the store never changes behaviour on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SessionKind {
    #[default]
    User,
    Automation,
    E2e,
}

/// The harness a session runs in when nothing names another: the harness
/// worker's own loop.
pub const DEFAULT_HARNESS: &str = "iii";

/// Longest harness id accepted (a worker name).
pub const MAX_HARNESS_ID_LEN: usize = 64;

/// Checks a harness id given to `session::create`, `session::ensure` and
/// `session::set-harness`: a worker-style name, lowercase ASCII letters, digits
/// and `-`, starting with a letter, at most [`MAX_HARNESS_ID_LEN`] characters.
pub fn validate_harness_id(id: &str) -> Result<(), String> {
    let well_formed = !id.is_empty()
        && id.len() <= MAX_HARNESS_ID_LEN
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if well_formed {
        Ok(())
    } else {
        Err(format!(
            "harness must be a worker name (lowercase letters, digits and '-', starting with a letter, at most {MAX_HARNESS_ID_LEN} characters), got {id:?}"
        ))
    }
}

/// Most entries `SessionMeta.earlier_harnesses` keeps.
pub const MAX_EARLIER_HARNESSES: usize = 8;

/// A harness that ran a session earlier (`SessionMeta.earlier_harnesses`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EarlierHarness {
    /// The harness's id, as `SessionMeta.harness` had it.
    pub harness: String,
    /// The session's `message_count` when it last left this harness.
    pub message_count: u64,
}

/// Longest `StatusFailure.code` kept.
pub const MAX_FAILURE_CODE_LEN: usize = 128;

/// Why a session's last turn failed, for a client that shows more than the
/// words of `status_reason`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StatusFailure {
    /// The failure's code as `harness::status` answers it, such as
    /// `llm.usage_limit` (a used-up plan) or `llm.auth_expired`.
    pub code: String,
    /// When what the turn ran out of is there again, in unix milliseconds:
    /// for `llm.usage_limit`, the reset of the limit. Absent when nobody said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<u64>,
}

impl StatusFailure {
    /// The failure as a session keeps it, field by field, and what of it is no
    /// failure: a writer hears of that, and never loses its status over it.
    pub fn read(failure: &serde_json::Value) -> (Option<Self>, Option<String>) {
        let code = failure.get("code").and_then(serde_json::Value::as_str);
        let code = code
            .map(str::trim)
            .filter(|code| !code.is_empty() && code.chars().count() <= MAX_FAILURE_CODE_LEN);
        let Some(code) = code else {
            let problem = format!(
                "`failure` was left out: its `code` has to be a string of 1 to \
                 {MAX_FAILURE_CODE_LEN} characters, not only spaces"
            );
            return (None, Some(problem));
        };
        let reset = failure.get("resets_at_ms").filter(|reset| !reset.is_null());
        let resets_at_ms = reset.and_then(serde_json::Value::as_u64);
        let problem = (reset.is_some() && resets_at_ms.is_none()).then(|| {
            "`failure.resets_at_ms` was left out: it has to be a whole number of milliseconds \
             since 1970"
                .to_string()
        });
        let code = code.to_string();
        (Some(Self { code, resets_at_ms }), problem)
    }
}

/// A session's metadata record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionMeta {
    pub session_id: String,
    pub title: String,
    pub description: String,
    pub status: SessionStatus,
    /// Short lifecycle detail retained on `working`, `done`, and `error`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_reason: Option<String>,
    /// Why the last turn failed, as a code: set with `error` and cleared by
    /// every other status. Absent when the writer gave none, and on records
    /// written before this field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_failure: Option<StatusFailure>,
    /// When the status last changed, in milliseconds since epoch. A new reason
    /// or failure of the same status, a rename or a message leaves it. Absent
    /// until the first change, on a fork, and on records written before this
    /// field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_since: Option<i64>,
    /// Who the session is for (`user` by default, `automation`, `e2e`). Fixed
    /// at creation — `session::set-meta` never changes it. Records written
    /// before this field existed read back as `user`.
    #[serde(default)]
    pub kind: SessionKind,
    /// The harness that runs the session: the agent loop, its tools and its
    /// sign-in. `iii` is the harness worker's own loop; an agent worker that
    /// runs sessions names itself (`claude-code`). Set at creation and changed
    /// only by `session::set-harness` (harness::switch, between turns);
    /// `session::fork` copies the current value. Absent on records written
    /// before this field existed and on sessions created without one: such a
    /// session runs in the harness its `metadata.agent` names, else in `iii`
    /// (what `session::list` `harnesses` matches on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    /// The harnesses that ran the session before `session::set-harness` moved
    /// it on, each once, in the order they last ran it (oldest first), at most
    /// 8 (the oldest is dropped). Only a harness that ran is in it: a move
    /// away before any message was added records nothing. A session that came
    /// back to an earlier harness has the current one in it too, so a reader
    /// leaves out the harness it shows as current. Never emptied by a move;
    /// `session::fork` copies it. Absent when nothing was recorded, which
    /// includes every move made before this field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earlier_harnesses: Option<Vec<EarlierHarness>>,
    /// App-defined; the tenancy hook (e.g. `{ "owner": "u_1" }`) that
    /// `session::list` filters on and every session event carries as
    /// `session_metadata`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<JsonMap>,
    /// Source session id when created by `session::fork`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<String>,
    /// Unsent composer input parked on the session (`session::set-draft`),
    /// so a client reload restores what the user was typing. Never set by
    /// `session::set-meta`; absent when nothing is parked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    /// Attachments parked with the draft (`session::set-draft`
    /// `attachment_ids`), resolved to their stored metadata so a client can
    /// rebuild the composer's chips and fetch the bytes back. Absent when
    /// none are parked; never copied by `session::fork`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_attachments: Option<Vec<AttachmentMeta>>,
    /// Milliseconds since epoch.
    pub created_at: i64,
    /// Milliseconds since epoch.
    pub updated_at: i64,
    /// Number of `kind: "message"` entries (custom entries are
    /// bookkeeping and not counted).
    pub message_count: u64,
}

impl SessionMeta {
    /// The harness that runs this session: [`SessionMeta::harness`] when it
    /// was recorded; else `metadata.agent`, which agent workers wrote on the
    /// sessions they made before the field existed (`claude-code`, `pi`,
    /// `devin`); else [`DEFAULT_HARNESS`].
    pub fn harness_id(&self) -> &str {
        if let Some(harness) = self.harness.as_deref().filter(|h| !h.is_empty()) {
            return harness;
        }
        self.metadata
            .as_ref()
            .and_then(|m| m.get("agent"))
            .and_then(Value::as_str)
            .filter(|agent| !agent.is_empty())
            .unwrap_or(DEFAULT_HARNESS)
    }

    /// Moves the session to `harness` and records the one it leaves in
    /// [`SessionMeta::earlier_harnesses`], when that one ran: it is another
    /// harness, and messages were added since the last recorded move. Read
    /// before `metadata.agent` can be removed, which may be all that names
    /// the harness being left.
    pub fn move_to_harness(&mut self, harness: String) {
        let left = self.harness_id();
        let earlier = self.earlier_harnesses.as_deref().unwrap_or_default();
        let counted = earlier.last().map_or(0, |e| e.message_count);
        // `metadata.agent` is free text: only a harness id is kept.
        if left != harness && self.message_count > counted && validate_harness_id(left).is_ok() {
            let mut next: Vec<EarlierHarness> = earlier
                .iter()
                .filter(|e| e.harness != left)
                .cloned()
                .collect();
            next.push(EarlierHarness {
                harness: left.to_string(),
                message_count: self.message_count,
            });
            next.drain(..next.len().saturating_sub(MAX_EARLIER_HARNESSES));
            self.earlier_harnesses = Some(next);
        }
        self.harness = Some(harness);
    }

    /// [`SessionMeta::earlier_harnesses`] for a fork that copied
    /// `message_count` messages: the harnesses that ran within them, with no
    /// count above the fork's own, so its next move still sees which harness
    /// ran. `None` for a fork without messages.
    ///
    /// The counts alone decide, so it can name a harness that never ran in the
    /// fork, or miss one that did: when a harness ran more than once (only its
    /// last run is stored), and when the session has branches (the counts
    /// cover all of them, `message_count` only the copied path).
    pub fn earlier_harnesses_for_fork(&self, message_count: u64) -> Option<Vec<EarlierHarness>> {
        if message_count == 0 {
            return None;
        }
        let mut earlier = self.earlier_harnesses.clone()?;
        let mut before = 0;
        earlier.retain_mut(|e| {
            // It took over at or after the fork's last message.
            let ran = before < message_count;
            before = e.message_count;
            e.message_count = e.message_count.min(message_count);
            ran
        });
        Some(earlier)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn raw_json_refuses_a_value_too_deep_to_read_back() {
        let nested = |depth: usize| {
            let mut value = json!(1);
            for _ in 0..depth {
                value = json!([value]);
            }
            value
        };
        // The deepest value serde_json reads back is the deepest one kept.
        let deepest = RawJson::from_value(&nested(MAX_RAW_JSON_DEPTH)).expect("readable depth");
        let text = serde_json::to_string(&deepest).expect("serializes");
        assert!(serde_json::from_str::<Value>(&text).is_ok());
        assert!(
            serde_json::from_str::<Value>(&nested(MAX_RAW_JSON_DEPTH + 1).to_string()).is_err()
        );
        assert!(RawJson::from_value(&nested(MAX_RAW_JSON_DEPTH + 1)).is_err());
        assert!(RawJson::from_value(&json!({ "a": [nested(MAX_RAW_JSON_DEPTH)] })).is_err());

        // Decoding a request from a `Value` (no parser depth limit) fails
        // instead of storing what serializing would panic on.
        let decoded = serde_json::from_value::<SessionEntry>(json!({
            "kind": "custom", "id": "e_1", "parent_id": null, "timestamp": 1,
            "custom_type": "t", "data": nested(MAX_RAW_JSON_DEPTH + 1)
        }));
        let error = decoded.expect_err("too deep").to_string();
        assert!(error.contains("nested deeper"), "{error}");
    }

    /// The depth check walks children one at a time: a too-deep value is
    /// still found after its wide siblings, and its siblings' depth does
    /// not add to its own.
    #[test]
    fn raw_json_depth_counts_each_branch_on_its_own() {
        let nested = |depth: usize| {
            let mut value = json!(1);
            for _ in 0..depth {
                value = json!([value]);
            }
            value
        };
        let mut wide: Vec<Value> = (0..10_000).map(|i| json!({ "i": i })).collect();
        wide.push(nested(MAX_RAW_JSON_DEPTH - 1));
        wide.push(nested(MAX_RAW_JSON_DEPTH - 1));
        assert!(RawJson::from_value(&Value::Array(wide.clone())).is_ok());
        wide.push(nested(MAX_RAW_JSON_DEPTH));
        assert!(RawJson::from_value(&Value::Array(wide)).is_err());
        assert!(
            RawJson::from_value(&json!({ "a": 1, "b": { "c": nested(MAX_RAW_JSON_DEPTH - 1) } }))
                .is_err()
        );
        assert!(
            RawJson::from_value(&json!({ "a": 1, "b": nested(MAX_RAW_JSON_DEPTH - 1) })).is_ok()
        );
    }

    #[test]
    fn raw_json_equality_is_value_equality() {
        let raw = |value: Value| RawJson::from_value(&value).unwrap();
        let negative = raw(json!({ "x": -0.0 }));
        let positive = raw(json!({ "x": 0.0 }));
        assert_ne!(negative.as_str(), positive.as_str());
        assert_eq!(negative, positive);
        assert_ne!(negative, raw(json!({ "x": 1.0 })));
    }

    #[test]
    fn raw_json_keeps_floats_exact_across_writes() {
        let original = r#"{"f":1.780271996292117e-19,"g":-0.0,"h":1e+300}"#;
        let mut raw: RawJson = serde_json::from_str(original).unwrap();
        for _ in 0..3 {
            raw = serde_json::from_str(&serde_json::to_string(&raw).unwrap()).unwrap();
        }
        assert_eq!(raw.as_str(), original);
    }

    #[test]
    fn content_block_wire_shapes_match_spec() {
        let blocks: Vec<ContentBlock> = serde_json::from_value(json!([
            { "type": "text", "text": "hi" },
            { "type": "image", "mime": "image/png", "data": "aGk=" },
            { "type": "file", "attachment_id": "a_1", "name": "report.pdf",
              "mime": "application/pdf", "size": 12345 },
            { "type": "thinking", "text": "hmm", "signature": "sig" },
            { "type": "function_call", "id": "c1", "function_id": "f::g", "arguments": { "a": 1 } },
            { "type": "function_result", "function_call_id": "c1",
              "content": [{ "type": "text", "text": "out" }], "is_error": false }
        ]))
        .unwrap();
        assert_eq!(blocks.len(), 6);
        let round = serde_json::to_value(&blocks).unwrap();
        assert_eq!(round[0], json!({ "type": "text", "text": "hi" }));
        assert_eq!(
            round[2],
            json!({ "type": "file", "attachment_id": "a_1", "name": "report.pdf",
                    "mime": "application/pdf", "size": 12345 })
        );
        assert_eq!(round[4]["function_id"], "f::g");
    }

    #[test]
    fn attachment_ids_are_collected_recursively_and_deduplicated() {
        let blocks: Vec<ContentBlock> = serde_json::from_value(json!([
            { "type": "text", "text": "see attached" },
            { "type": "file", "attachment_id": "a_1", "name": "a.pdf", "mime": "application/pdf", "size": 1 },
            // An inline image linked to its stored original counts too;
            // one without a link has nothing to copy or protect.
            { "type": "image", "mime": "image/png", "data": "aGk=", "attachment_id": "a_3" },
            { "type": "image", "mime": "image/png", "data": "aGk=" },
            { "type": "function_result", "function_call_id": "c1", "content": [
                { "type": "file", "attachment_id": "a_2", "name": "b.png", "mime": "image/png", "size": 2 },
                { "type": "file", "attachment_id": "a_1", "name": "a.pdf", "mime": "application/pdf", "size": 1 }
            ] }
        ]))
        .unwrap();
        assert_eq!(
            ContentBlock::attachment_ids(&blocks),
            vec!["a_1", "a_3", "a_2"]
        );
        assert!(ContentBlock::attachment_ids(&[]).is_empty());
    }

    #[test]
    fn image_attachment_id_is_optional_and_omitted_when_absent() {
        // Older writers never sent the field: it must deserialize as None
        // and stay off the wire so their goldens keep matching.
        let legacy: ContentBlock =
            serde_json::from_value(json!({ "type": "image", "mime": "image/png", "data": "aGk=" }))
                .unwrap();
        assert_eq!(
            serde_json::to_value(&legacy).unwrap(),
            json!({ "type": "image", "mime": "image/png", "data": "aGk=" })
        );
        let linked: ContentBlock = serde_json::from_value(
            json!({ "type": "image", "mime": "image/png", "data": "aGk=", "attachment_id": "a_1" }),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(&linked).unwrap()["attachment_id"],
            "a_1"
        );
    }

    #[test]
    fn elide_image_data_blanks_only_refetchable_images() {
        let mut blocks: Vec<ContentBlock> = serde_json::from_value(json!([
            { "type": "image", "mime": "image/png", "data": "aGk=", "attachment_id": "a_1" },
            { "type": "image", "mime": "image/png", "data": "aGk=" },
            { "type": "function_result", "function_call_id": "c1", "content": [
                { "type": "image", "mime": "image/jpeg", "data": "aGk=", "attachment_id": "a_2" }
            ] }
        ]))
        .unwrap();
        assert!(ContentBlock::elide_image_data(&mut blocks));
        let round = serde_json::to_value(&blocks).unwrap();
        // Linked: bytes gone, link kept so the reader knows where to fetch.
        assert_eq!(round[0]["data"], "");
        assert_eq!(round[0]["attachment_id"], "a_1");
        // Unlinked: nowhere else to load from, so the bytes stay.
        assert_eq!(round[1]["data"], "aGk=");
        // Nested inside a function result: also elided.
        assert_eq!(round[2]["content"][0]["data"], "");
        // Second pass finds nothing left to do.
        assert!(!ContentBlock::elide_image_data(&mut blocks));
    }

    #[test]
    fn agent_message_roundtrip_all_roles() {
        let msgs: Vec<AgentMessage> = serde_json::from_value(json!([
            { "role": "user", "content": [{ "type": "text", "text": "q" }], "timestamp": 1 },
            { "role": "assistant", "content": [], "stop_reason": "end",
              "model": "m1", "provider": "p1", "timestamp": 2 },
            { "role": "function_result", "function_call_id": "c1", "function_id": "f::g",
              "content": [], "details": { "x": 1 }, "is_error": false, "timestamp": 3 },
            { "role": "custom", "custom_type": "notice", "content": [], "timestamp": 4 }
        ]))
        .unwrap();
        assert_eq!(msgs[0].role(), Role::User);
        assert_eq!(msgs[1].role(), Role::Assistant);
        assert_eq!(msgs[2].role(), Role::FunctionResult);
        assert_eq!(msgs[3].role(), Role::Custom);

        let round = serde_json::to_value(&msgs).unwrap();
        assert_eq!(round[1]["stop_reason"], "end");
        // Optional assistant fields absent from input stay absent.
        assert!(round[1].get("error_message").is_none());
        assert_eq!(round[2]["details"], json!({ "x": 1 }));
    }

    #[test]
    fn usage_updates_only_assistant_messages() {
        let mut assistant: AgentMessage = serde_json::from_value(json!({
            "role": "assistant",
            "content": [],
            "stop_reason": "end",
            "model": "m1",
            "provider": "p1",
            "timestamp": 2
        }))
        .unwrap();
        assert!(assistant.set_usage(Usage {
            input: Some(10),
            output: Some(4),
            ..Usage::default()
        }));
        let value = serde_json::to_value(assistant).unwrap();
        assert_eq!(value["usage"]["input"], 10);
        assert_eq!(value["usage"]["output"], 4);

        let mut user: AgentMessage = serde_json::from_value(json!({
            "role": "user",
            "content": [],
            "timestamp": 1
        }))
        .unwrap();
        assert!(!user.set_usage(Usage::default()));
    }

    #[test]
    fn stop_reason_ends_a_streaming_assistant_message() {
        let mut assistant: AgentMessage = serde_json::from_value(json!({
            "role": "assistant",
            "content": [],
            "stop_reason": "end",
            "streaming": true,
            "model": "m1",
            "provider": "p1",
            "timestamp": 2
        }))
        .unwrap();
        assert_eq!(serde_json::to_value(&assistant).unwrap()["streaming"], true);
        assert!(assistant.set_stop_reason(StopReason::Length));
        let value = serde_json::to_value(assistant).unwrap();
        assert_eq!(value["stop_reason"], "length");
        assert!(value.get("streaming").is_none());

        let mut user: AgentMessage = serde_json::from_value(json!({
            "role": "user",
            "content": [],
            "timestamp": 1
        }))
        .unwrap();
        assert!(!user.set_stop_reason(StopReason::End));
    }

    #[test]
    fn session_entry_kind_discrimination() {
        let entry: SessionEntry = serde_json::from_value(json!({
            "kind": "custom", "id": "e1", "parent_id": null, "timestamp": 5,
            "revision": 0, "custom_type": "compaction", "data": { "summary": "s" }
        }))
        .unwrap();
        assert!(!entry.is_message());
        assert_eq!(entry.id(), "e1");
        assert_eq!(entry.role(), None);

        let msg_entry: SessionEntry = serde_json::from_value(json!({
            "kind": "message", "id": "e2", "parent_id": "e1", "timestamp": 6, "revision": 1,
            "origin": { "turn_id": "t1" },
            "message": { "role": "user", "content": [], "timestamp": 6 }
        }))
        .unwrap();
        assert_eq!(msg_entry.parent_id(), Some("e1"));
        assert_eq!(msg_entry.revision(), 1);
        assert_eq!(msg_entry.role(), Some(Role::User));
    }

    #[test]
    fn session_meta_omits_absent_optionals() {
        let meta = SessionMeta {
            session_id: "s1".into(),
            title: String::new(),
            description: String::new(),
            status: SessionStatus::Idle,
            status_reason: None,
            status_failure: None,
            status_since: None,
            kind: SessionKind::User,
            harness: None,
            earlier_harnesses: None,
            metadata: None,
            forked_from: None,
            draft: None,
            draft_attachments: None,
            created_at: 1,
            updated_at: 1,
            message_count: 0,
        };
        let v = serde_json::to_value(&meta).unwrap();
        assert_eq!(v["status"], "idle");
        assert!(v.get("status_reason").is_none());
        assert!(v.get("status_failure").is_none());
        assert!(v.get("metadata").is_none());
        assert!(v.get("forked_from").is_none());
        assert!(v.get("draft").is_none());
        assert!(v.get("earlier_harnesses").is_none());
        // Always on the wire: consumers switch on it without an `?? "user"`.
        assert_eq!(v["kind"], "user");
    }

    #[test]
    fn session_kind_wire_strings_round_trip() {
        for (kind, wire) in [
            (SessionKind::User, "user"),
            (SessionKind::Automation, "automation"),
            // `e2e`, not `e2_e`: consumers (harness-e2e) hardcode this string.
            (SessionKind::E2e, "e2e"),
        ] {
            assert_eq!(serde_json::to_value(kind).unwrap(), json!(wire));
            assert_eq!(
                serde_json::from_value::<SessionKind>(json!(wire)).unwrap(),
                kind
            );
        }
        assert_eq!(SessionKind::default(), SessionKind::User);
        assert!(serde_json::from_value::<SessionKind>(json!("robot")).is_err());
    }

    #[test]
    fn legacy_meta_without_kind_reads_as_user() {
        // JSONL meta records written before `kind` existed must still load —
        // a hard deserialize error here would strand whole sessions.
        let meta: SessionMeta = serde_json::from_value(json!({
            "session_id": "s1",
            "title": "t",
            "description": "d",
            "status": "idle",
            "created_at": 1,
            "updated_at": 1,
            "message_count": 0
        }))
        .unwrap();
        assert_eq!(meta.kind, SessionKind::User);
        assert_eq!(serde_json::to_value(&meta).unwrap()["kind"], "user");
        // ...and without `harness`: unrecorded, read as the default.
        assert_eq!(meta.harness, None);
        assert_eq!(meta.harness_id(), DEFAULT_HARNESS);
        assert!(
            serde_json::to_value(&meta)
                .unwrap()
                .get("harness")
                .is_none()
        );
    }

    fn meta_with(harness: Option<&str>, metadata: Option<Value>) -> SessionMeta {
        let mut value = json!({
            "session_id": "s1",
            "title": "t",
            "description": "d",
            "status": "idle",
            "created_at": 1,
            "updated_at": 1,
            "message_count": 0
        });
        if let Some(harness) = harness {
            value["harness"] = json!(harness);
        }
        if let Some(metadata) = metadata {
            value["metadata"] = metadata;
        }
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn harness_id_reads_the_field_then_metadata_agent_then_iii() {
        // The recorded field wins over the older `metadata.agent` convention.
        let recorded = meta_with(Some("codex"), Some(json!({ "agent": "claude-code" })));
        assert_eq!(recorded.harness_id(), "codex");
        assert_eq!(serde_json::to_value(&recorded).unwrap()["harness"], "codex");
        // Sessions agent workers made before the field: their `metadata.agent`.
        let legacy_child = meta_with(
            None,
            Some(json!({ "agent": "claude-code", "parent_session_id": "p" })),
        );
        assert_eq!(legacy_child.harness_id(), "claude-code");
        // Nothing names one: the harness worker's own loop.
        assert_eq!(
            meta_with(None, Some(json!({ "owner": "u_1" }))).harness_id(),
            "iii"
        );
        assert_eq!(meta_with(None, None).harness_id(), "iii");
        // Empty or non-string values name nothing.
        assert_eq!(
            meta_with(Some(""), Some(json!({ "agent": "pi" }))).harness_id(),
            "pi"
        );
        assert_eq!(
            meta_with(None, Some(json!({ "agent": "" }))).harness_id(),
            "iii"
        );
        assert_eq!(
            meta_with(None, Some(json!({ "agent": 7 }))).harness_id(),
            "iii"
        );
    }

    /// What `earlier_harnesses` names, oldest first.
    fn earlier(meta: &SessionMeta) -> Vec<&str> {
        meta.earlier_harnesses
            .iter()
            .flatten()
            .map(|e| e.harness.as_str())
            .collect()
    }

    /// Moves `meta` to `harness` after `messages` more messages.
    fn moved(mut meta: SessionMeta, messages: u64, harness: &str) -> SessionMeta {
        meta.message_count += messages;
        meta.move_to_harness(harness.into());
        assert_eq!(meta.harness.as_deref(), Some(harness));
        meta
    }

    #[test]
    fn a_move_records_the_harness_that_ran() {
        let meta = moved(meta_with(Some("codex"), None), 2, "claude-code");
        assert_eq!(
            serde_json::to_value(&meta).unwrap()["earlier_harnesses"],
            json!([{ "harness": "codex", "message_count": 2 }])
        );
        // Oldest first.
        let meta = moved(meta, 3, "pi");
        assert_eq!(earlier(&meta), ["codex", "claude-code"]);
    }

    #[test]
    fn a_move_before_any_message_records_nothing() {
        let meta = moved(meta_with(Some("codex"), None), 0, "claude-code");
        assert_eq!(meta.earlier_harnesses, None);
        // The one it moved to is the first to run.
        assert_eq!(earlier(&moved(meta, 1, "pi")), ["claude-code"]);
    }

    #[test]
    fn a_harness_passed_through_without_a_message_is_not_recorded() {
        let picked_wrong = moved(meta_with(Some("codex"), None), 2, "pi");
        // On to another one, or straight back: pi never ran.
        assert_eq!(
            earlier(&moved(picked_wrong.clone(), 0, "claude-code")),
            ["codex"]
        );
        let back = moved(picked_wrong, 0, "codex");
        assert_eq!(earlier(&back), ["codex"]);
        assert_eq!(earlier(&moved(back, 2, "claude-code")), ["codex"]);
    }

    #[test]
    fn moving_back_keeps_each_harness_once_in_the_order_they_last_ran() {
        let meta = moved(meta_with(Some("codex"), None), 2, "claude-code");
        let back = moved(meta, 2, "codex");
        assert_eq!(earlier(&back), ["codex", "claude-code"]);
        // Left again without a message, codex still ran, before claude-code.
        assert_eq!(
            earlier(&moved(back.clone(), 0, "pi")),
            ["codex", "claude-code"]
        );
        assert_eq!(earlier(&moved(back, 1, "pi")), ["claude-code", "codex"]);
    }

    #[test]
    fn moving_to_the_same_harness_records_nothing() {
        let meta = moved(meta_with(Some("codex"), None), 2, "codex");
        assert_eq!(meta.earlier_harnesses, None);
        // Unrecorded, but already read as that harness.
        let legacy = meta_with(None, Some(json!({ "agent": "claude-code" })));
        assert_eq!(moved(legacy, 2, "claude-code").earlier_harnesses, None);
        assert_eq!(
            moved(meta_with(None, None), 2, "iii").earlier_harnesses,
            None
        );
    }

    #[test]
    fn a_move_from_an_unrecorded_harness_records_what_it_read_as() {
        let agent = meta_with(None, Some(json!({ "agent": "claude-code" })));
        assert_eq!(earlier(&moved(agent, 1, "codex")), ["claude-code"]);
        assert_eq!(
            earlier(&moved(meta_with(None, None), 1, "codex")),
            [DEFAULT_HARNESS]
        );
        // `metadata.agent` is free text: a value that is no harness id stays out.
        let free_text = meta_with(None, Some(json!({ "agent": "My own agent" })));
        assert_eq!(moved(free_text, 1, "codex").earlier_harnesses, None);
    }

    #[test]
    fn earlier_harnesses_are_bounded_and_drop_the_oldest() {
        let mut meta = meta_with(Some("h0"), None);
        for i in 1..=MAX_EARLIER_HARNESSES + 2 {
            meta = moved(meta, 1, &format!("h{i}"));
        }
        let kept = earlier(&meta);
        assert_eq!(kept.len(), MAX_EARLIER_HARNESSES);
        assert_eq!(kept.first(), Some(&"h2"));
        assert_eq!(kept.last(), Some(&"h9"));
    }

    #[test]
    fn a_fork_leaves_out_a_harness_that_took_over_after_it() {
        let source = moved(meta_with(Some("codex"), None), 2, "claude-code");
        let source = moved(source, 3, "pi");
        assert_eq!(earlier(&source), ["codex", "claude-code"]);
        let names = |count: u64| -> Vec<String> {
            let kept = source.earlier_harnesses_for_fork(count);
            kept.into_iter().flatten().map(|e| e.harness).collect()
        };
        assert_eq!(names(2), ["codex"]);
        assert_eq!(names(3), ["codex", "claude-code"]);
    }

    #[test]
    fn a_fork_copies_the_earlier_harnesses_within_its_own_count() {
        let source = moved(meta_with(Some("codex"), None), 10, "claude-code");
        let mut fork = source.clone();
        fork.message_count = 4;
        fork.earlier_harnesses = source.earlier_harnesses_for_fork(4);
        assert_eq!(earlier(&fork), ["codex"]);
        // The count is the fork's, so what runs in it next is still seen.
        assert_eq!(earlier(&moved(fork.clone(), 0, "pi")), ["codex"]);
        assert_eq!(earlier(&moved(fork, 1, "pi")), ["codex", "claude-code"]);
        assert_eq!(source.earlier_harnesses_for_fork(0), None);
        assert_eq!(
            meta_with(Some("codex"), None).earlier_harnesses_for_fork(4),
            None
        );
    }

    /// A reader from before the field reads the record as it always did.
    #[test]
    fn earlier_harnesses_are_additive_on_the_wire() {
        #[derive(Deserialize)]
        struct OlderMeta {
            harness: Option<String>,
        }
        let meta = moved(meta_with(Some("codex"), None), 1, "claude-code");
        let wire = serde_json::to_value(&meta).unwrap();
        let older: OlderMeta = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(older.harness.as_deref(), Some("claude-code"));
        assert_eq!(serde_json::from_value::<SessionMeta>(wire).unwrap(), meta);
        // A record from before the field.
        assert_eq!(meta_with(Some("codex"), None).earlier_harnesses, None);
    }

    #[test]
    fn a_failure_is_kept_only_with_a_code() {
        let read = |code: &str| StatusFailure::read(&json!({ "code": code, "resets_at_ms": 7 }));
        let kept = |code: &str| StatusFailure {
            code: code.into(),
            resets_at_ms: Some(7),
        };
        assert_eq!(
            read(" llm.usage_limit "),
            (Some(kept("llm.usage_limit")), None)
        );
        let longest = "é".repeat(MAX_FAILURE_CODE_LEN);
        assert_eq!(read(&longest), (Some(kept(&longest)), None));
        let too_long = format!("{longest}x");
        for unusable in ["", "  ", too_long.as_str()] {
            let (failure, problem) = read(unusable);
            assert_eq!(failure, None, "{unusable:?}");
            assert!(problem.unwrap().contains("1 to 128 characters"));
        }
    }

    #[test]
    fn a_failure_without_a_reset_says_none() {
        let wire = json!({ "code": "llm.auth_expired" });
        let failure: StatusFailure = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(failure.resets_at_ms, None);
        assert_eq!(serde_json::to_value(&failure).unwrap(), wire);
    }

    #[test]
    fn harness_ids_are_worker_names() {
        for ok in ["iii", "claude-code", "codex", "pi", "opencode", "a", "x2-y"] {
            assert!(validate_harness_id(ok).is_ok(), "{ok}");
        }
        let long = "a".repeat(MAX_HARNESS_ID_LEN + 1);
        for bad in [
            "",
            "Claude Code",
            "claude_code",
            "-codex",
            "2x",
            "codex::run",
            "ÿ",
            long.as_str(),
        ] {
            assert!(validate_harness_id(bad).is_err(), "{bad}");
        }
        assert!(validate_harness_id(&"a".repeat(MAX_HARNESS_ID_LEN)).is_ok());
    }
}
