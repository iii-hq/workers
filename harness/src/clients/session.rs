//! `session-manager` client: ensure/create a session, append and update
//! messages, set status, and load the active path. Required dependency.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use iii_sdk::IIIClient;
use iii_sdk::protocol::CallRequest;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::HarnessError;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnFailure;

/// The page [`SessionClient::first_user_messages`] reads.
pub const FIRST_MESSAGES: usize = 20;

/// One active-path entry as returned by `session::messages`.
#[derive(Debug, Clone, Deserialize)]
pub struct LoadedEntry {
    pub entry_id: String,
    #[serde(default)]
    pub message: Option<AgentMessage>,
    #[serde(default)]
    pub custom: Option<LoadedCustom>,
    /// Who sent the message, when no person at this chat did. Never part of
    /// `origin`: such a message still counts as one sent to the chat.
    #[serde(default)]
    pub sender: Option<crate::calling_chat::Sender>,
    /// The writer-supplied origin: absent on a person's message, `notification: true` on an observer's notification or child report, `{turn_id}` on an agent worker's own writes.
    #[serde(default)]
    pub origin: Option<Value>,
}

/// In an entry's `origin`: only the person sees it. What the harness reads of
/// a chat leaves it out, and so does all it gives a model.
pub const PERSON_ONLY: &str = "person_only";

/// Whether an entry, as session-manager answers it, is [`PERSON_ONLY`].
pub fn is_person_only(item: &Value) -> bool {
    item["origin"][PERSON_ONLY] == Value::Bool(true)
}

impl LoadedEntry {
    /// One item of a page. None: only the person sees it, or it can't be read.
    pub fn read(session_id: &str, item: Value) -> Option<Self> {
        if is_person_only(&item) {
            return None;
        }
        serde_json::from_value(item)
            .inspect_err(
                |error| tracing::warn!(session_id, %error, "skipping unparseable session entry"),
            )
            .ok()
    }

    /// An observer's notification or a child report, sent in the user role.
    pub fn is_notification(&self) -> bool {
        self.origin
            .as_ref()
            .is_some_and(|origin| origin["notification"] == Value::Bool(true))
    }

    /// Another chat's agent sent it, in the user role.
    pub fn is_from_a_chat(&self) -> bool {
        (self.sender.as_ref()).is_some_and(|sender| sender.session_id().is_some())
    }
}

/// How much of each message [`SessionClient::messages_from`] asks for.
/// `Usage` keeps the message shapes but not their bulk: assistant content
/// is only its `function_call` blocks (no arguments), other roles' content
/// is empty — enough for usage counters — and the `superseded_generation`
/// custom entries are included (they carry billed usage). A session-manager
/// that predates the option ignores it and returns full content, which reads
/// the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Projection {
    Full,
    Usage,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LoadedCustom {
    pub custom_type: String,
    #[serde(default)]
    pub data: Value,
}

/// The durable parent linkage stored in `SessionMeta.metadata` when the
/// harness creates a child session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLink {
    pub session_id: String,
    pub parent_session_id: String,
    pub parent_turn_id: Option<String>,
    /// The child's session status as listed (`working`, `done`, …).
    pub status: Option<String>,
    /// `metadata.read_only` is true: an agent's own sub-agent, which its
    /// worker answers for.
    pub read_only: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct LoadedSessionMeta {
    session_id: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    metadata: Option<serde_json::Map<String, Value>>,
    /// `user` / `automation` / `e2e`; absent on sessions written before
    /// session-manager carried a kind. Opaque here — the harness only
    /// carries it from a parent onto the children it creates.
    #[serde(default)]
    kind: Option<String>,
    /// Source session id when `session::fork` created this one.
    #[serde(default)]
    forked_from: Option<String>,
    /// The harness recorded at creation; absent on older sessions and
    /// older session-managers (see `harnesses::session_harness`).
    #[serde(default)]
    harness: Option<String>,
    /// Milliseconds since epoch.
    #[serde(default)]
    created_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
struct GetSessionResponse {
    meta: LoadedSessionMeta,
}

#[derive(Debug, Clone, Deserialize)]
struct EnsureSessionResponse {
    meta: LoadedSessionMeta,
    created: bool,
}

/// Atomic result of `session::ensure`: creation classification and the exact
/// metadata record it classified under the session-manager's target lock.
pub struct EnsureSessionOutcome {
    pub created: bool,
    pub metadata: serde_json::Map<String, Value>,
    /// The harness the session runs in: its recorded `harness`, else
    /// `metadata.agent`, else `iii`.
    pub harness: String,
    /// The recorded `harness` as stored, without that fallback: what a send
    /// is routed by.
    pub stored_harness: Option<String>,
}

/// An existing session's stored `harness` (raw: no `metadata.agent`
/// fallback; absent on sessions written before the field) and metadata.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StoredSession {
    pub harness: Option<String>,
    pub metadata: serde_json::Map<String, Value>,
}

fn parse_ensure_response(
    session_id: &str,
    response: Value,
) -> Result<EnsureSessionOutcome, HarnessError> {
    let parsed: EnsureSessionResponse = serde_json::from_value(response).map_err(|error| {
        HarnessError::Dependency(format!(
            "session::ensure returned a malformed response for {session_id}: {error}"
        ))
    })?;
    if parsed.meta.session_id != session_id {
        return Err(HarnessError::Dependency(format!(
            "session::ensure returned session_id `{}` for requested `{session_id}`",
            parsed.meta.session_id
        )));
    }
    let harness = crate::functions::harnesses::session_harness(
        parsed.meta.harness.as_deref(),
        parsed.meta.metadata.as_ref(),
    );
    Ok(EnsureSessionOutcome {
        created: parsed.created,
        metadata: parsed.meta.metadata.unwrap_or_default(),
        harness,
        stored_harness: parsed.meta.harness,
    })
}

#[derive(Debug, Clone, Deserialize)]
struct ListSessionsResponse {
    sessions: Vec<LoadedSessionMeta>,
    #[serde(default)]
    next_cursor: Option<String>,
}

/// One session as `session::get` / `session::list` report it: the fields
/// the projects, names and context pane read.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct SessionSummary {
    pub session_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub metadata: Option<serde_json::Map<String, Value>>,
    #[serde(default)]
    pub message_count: u64,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    /// `user`, `automation` or `e2e`; `None` from a session-manager that
    /// predates it.
    #[serde(default)]
    pub kind: Option<String>,
    /// The harness it runs in; `None` or empty: iii's own.
    #[serde(default)]
    pub harness: Option<String>,
}

/// The root sessions [`SessionClient::root_summaries`] reads: session-manager's
/// largest page.
pub const ROOT_PAGE: u64 = 500;

/// Stores a session's harness ([`SessionClient::set_harness`]).
pub const SET_HARNESS_FN: &str = "session::set-harness";
/// Keeping a conversation at the top of the lists, and letting it go: the
/// person's, never an agent's.
pub(crate) const PIN_FN: &str = "session::pin";
pub(crate) const UNPIN_FN: &str = "session::unpin";
pub(crate) const UNSNOOZE: &str = "session::unsnooze";
pub(crate) const SETTLE: &str = "session::settle";
pub(crate) const REOPEN: &str = "session::reopen";

impl SessionSummary {
    /// A top-level metadata string, when set and non-empty.
    pub fn meta_str(&self, key: &str) -> Option<&str> {
        self.metadata
            .as_ref()?
            .get(key)?
            .as_str()
            .filter(|value| !value.is_empty())
    }

    /// A sub-agent's name: the title it was given since it started, by
    /// itself or by a person, else the display name it was spawned with,
    /// else its title.
    pub fn subagent_name(&self) -> Option<String> {
        let title = Some(self.title.trim()).filter(|title| !title.is_empty());
        let metadata = self.metadata.as_ref();
        let get = |key: &str| metadata.and_then(|m| m.get(key));
        let renamed = get("title_manual").and_then(Value::as_bool) == Some(true)
            || get("title_by").and_then(Value::as_str) == Some("agent");
        let display = get("subagent_display")
            .and_then(|display| display.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty());
        title
            .filter(|_| renamed)
            .or(display)
            .or(title)
            .map(str::to_string)
    }
}

#[derive(Debug, Clone, Deserialize)]
struct SummaryPage {
    sessions: Vec<SessionSummary>,
    #[serde(default)]
    next_cursor: Option<String>,
}

/// A `session::patch-meta` request: `set` replaces each named top-level
/// metadata key whole, `unset` removes keys, every other key stays.
#[derive(Debug, Clone, PartialEq)]
pub struct MetaPatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub set: serde_json::Map<String, Value>,
    pub unset: Vec<String>,
    /// Write only while the title is still this one. An older session-manager
    /// ignores it and writes all the same.
    pub expected_title: Option<String>,
    /// Bump the session's `updated_at` (the default). `false` for writes that
    /// are not activity and must not re-order lists sorted by it: project
    /// membership (chat-projects D50). A session-manager without
    /// `session::patch-meta` gets a `set-meta`, which always bumps it.
    pub touch: bool,
}

impl Default for MetaPatch {
    fn default() -> Self {
        Self {
            title: None,
            description: None,
            set: serde_json::Map::new(),
            unset: Vec::new(),
            expected_title: None,
            touch: true,
        }
    }
}

impl MetaPatch {
    /// The same patch, keeping the session's `updated_at` (`touch: false`).
    pub fn quiet(mut self) -> Self {
        self.touch = false;
        self
    }

    /// A patch that writes one key.
    pub fn set(key: &str, value: Value) -> Self {
        let mut patch = Self::default();
        patch.set.insert(key.to_string(), value);
        patch
    }

    /// A patch that removes one key.
    pub fn unset(key: &str) -> Self {
        Self {
            unset: vec![key.to_string()],
            ..Self::default()
        }
    }

    fn payload(&self, session_id: &str) -> Value {
        let mut payload = json!({ "session_id": session_id });
        if let Some(title) = &self.title {
            payload["title"] = json!(title);
        }
        if let Some(description) = &self.description {
            payload["description"] = json!(description);
        }
        if !self.set.is_empty() {
            payload["set"] = Value::Object(self.set.clone());
        }
        if !self.unset.is_empty() {
            payload["unset"] = json!(self.unset);
        }
        if let Some(title) = &self.expected_title {
            payload["expected_title"] = json!(title);
        }
        if !self.touch {
            payload["touch"] = json!(false);
        }
        payload
    }

    /// The metadata map after this patch (the fallback's merge).
    pub fn apply(&self, metadata: &mut serde_json::Map<String, Value>) {
        for key in &self.unset {
            metadata.remove(key);
        }
        for (key, value) in &self.set {
            metadata.insert(key.clone(), value.clone());
        }
    }
}

/// See [`SessionClient::turn_hints`].
#[derive(Debug, Default, Clone, PartialEq)]
pub struct TurnHints {
    pub title: Option<String>,
    pub judge_provider: Option<String>,
}

#[derive(Clone)]
pub struct SessionClient {
    iii: Arc<IIIClient>,
    timeout_ms: u64,
    /// With it, what is written has no private value in it
    /// ([`crate::private_form`]).
    deps: Option<Box<crate::deps::Deps>>,
}

impl SessionClient {
    pub fn new(iii: Arc<IIIClient>, timeout_ms: u64) -> Self {
        Self {
            iii,
            timeout_ms,
            deps: None,
        }
    }

    /// The client of a running harness: [`crate::deps::Deps::session`].
    pub(crate) fn of(deps: &crate::deps::Deps, timeout_ms: u64) -> Self {
        Self {
            deps: Some(Box::new(deps.clone())),
            ..Self::new(deps.iii.clone(), timeout_ms)
        }
    }

    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, HarnessError> {
        self.iii
            .call(CallRequest {
                function_id: function_id.to_string(),
                payload,
                action: None,
                timeout_ms: Some(self.timeout_ms),
            })
            .await
            .map_err(|e| HarnessError::Dependency(format!("{function_id}: {e}")))
    }

    /// Best-effort per-turn hints from one `session::get`: the title (trace
    /// display) and the session's judge provider (`metadata.judge_provider`,
    /// set from the console's composer). Each is `None` when unset, invalid,
    /// or the call fails: hints must never fail or delay a step.
    pub async fn turn_hints(&self, session_id: &str) -> TurnHints {
        let Ok(resp) = self
            .call("session::get", json!({ "session_id": session_id }))
            .await
        else {
            return TurnHints::default();
        };
        let meta = &resp["meta"];
        let title = meta["title"]
            .as_str()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map(str::to_string);
        let judge_provider = meta["metadata"]["judge_provider"]
            .as_str()
            .filter(|provider| judge_contract::is_valid_provider(provider))
            .map(str::to_string);
        TurnHints {
            title,
            judge_provider,
        }
    }

    /// Call a `session::*` function and return its raw response.
    pub(crate) async fn call_raw(
        &self,
        function_id: &str,
        payload: Value,
    ) -> Result<Value, HarnessError> {
        self.call(function_id, payload).await
    }

    /// One session's summary, or `None` when it does not exist.
    pub async fn summary(&self, session_id: &str) -> Result<Option<SessionSummary>, HarnessError> {
        let response = self
            .call("session::get", json!({ "session_id": session_id }))
            .await?;
        if response.is_null() {
            return Ok(None);
        }
        let meta = response.get("meta").cloned().unwrap_or(Value::Null);
        serde_json::from_value(meta).map(Some).map_err(|error| {
            HarnessError::Dependency(format!(
                "session::get returned malformed metadata for {session_id}: {error}"
            ))
        })
    }

    /// Every session `session::list` reports for `metadata` (a subset
    /// filter; `None` lists all), across all pages.
    pub async fn list_summaries(
        &self,
        metadata: Option<Value>,
    ) -> Result<Vec<SessionSummary>, HarnessError> {
        const PAGE_LIMIT: u64 = 500;
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen_cursors = BTreeSet::new();
        loop {
            let mut payload = json!({ "limit": PAGE_LIMIT, "order": "created_asc" });
            if let Some(filter) = &metadata {
                payload["metadata"] = filter.clone();
            }
            if let Some(value) = &cursor {
                payload["cursor"] = json!(value);
            }
            let response = self.call("session::list", payload).await?;
            let page: SummaryPage = serde_json::from_value(response).map_err(|error| {
                HarnessError::Dependency(format!(
                    "session::list returned a malformed page: {error}"
                ))
            })?;
            out.extend(page.sessions);
            match page.next_cursor.filter(|value| !value.is_empty()) {
                Some(next) => {
                    if !seen_cursors.insert(next.clone()) {
                        return Err(HarnessError::Dependency(
                            "session::list repeated a cursor".into(),
                        ));
                    }
                    cursor = Some(next);
                }
                None => break,
            }
        }
        Ok(out)
    }

    /// The root sessions (no `spawned_by`) among `wanted`, by id, from one
    /// `session::list { roots: true }` page of the newest [`ROOT_PAGE`]. A
    /// session not on it (gone, or older) is left out: its title reads null.
    /// One call whatever `wanted` holds: a deleted conversation never makes
    /// it walk every page.
    pub async fn root_summaries(
        &self,
        wanted: &BTreeSet<String>,
    ) -> Result<BTreeMap<String, SessionSummary>, HarnessError> {
        Ok(self
            .newest_roots()
            .await?
            .into_iter()
            .filter(|summary| wanted.contains(&summary.session_id))
            .map(|summary| (summary.session_id.clone(), summary))
            .collect())
    }

    /// The newest [`ROOT_PAGE`] root sessions, the last updated first.
    pub async fn newest_roots(&self) -> Result<Vec<SessionSummary>, HarnessError> {
        let payload = json!({ "limit": ROOT_PAGE, "order": "updated_desc", "roots": true });
        let response = self.call("session::list", payload).await?;
        let page: SummaryPage = serde_json::from_value(response).map_err(|error| {
            HarnessError::Dependency(format!("session::list returned a malformed page: {error}"))
        })?;
        Ok(page.sessions)
    }

    /// Merge `patch` into the session's metadata on the server
    /// (`session::patch-meta`, D9). A session-manager that predates it gets a
    /// read-merge-write through `session::set-meta` instead. Returns the
    /// session's meta after the write.
    pub async fn patch_meta(
        &self,
        session_id: &str,
        patch: &MetaPatch,
    ) -> Result<Value, HarnessError> {
        let request = CallRequest {
            function_id: "session::patch-meta".to_string(),
            payload: patch.payload(session_id),
            action: None,
            timeout_ms: Some(self.timeout_ms),
        };
        match self.iii.call(request).await {
            Ok(response) => Ok(response.get("meta").cloned().unwrap_or(response)),
            Err(iii_sdk::errors::Error::Remote { code, .. }) if code == "function_not_found" => {
                tracing::debug!(
                    session_id,
                    "session::patch-meta is not registered; merging through session::set-meta"
                );
                let mut metadata = self.metadata_of(session_id).await?.ok_or_else(|| {
                    HarnessError::Dependency(format!("session {session_id} does not exist"))
                })?;
                patch.apply(&mut metadata);
                let mut payload = json!({ "session_id": session_id, "metadata": metadata });
                if let Some(title) = &patch.title {
                    payload["title"] = json!(title);
                }
                if let Some(description) = &patch.description {
                    payload["description"] = json!(description);
                }
                let response = self.call("session::set-meta", payload).await?;
                Ok(response.get("meta").cloned().unwrap_or(response))
            }
            Err(error) => Err(HarnessError::Dependency(format!(
                "session::patch-meta: {error}"
            ))),
        }
    }

    /// Whether a durable session metadata record exists.
    pub async fn exists(&self, session_id: &str) -> Result<bool, HarnessError> {
        Ok(self.metadata_of(session_id).await?.is_some())
    }

    /// The stored metadata map of an existing session — `Ok(None)` when the
    /// session does not exist; an existing session without metadata yields an
    /// empty map.
    pub async fn metadata_of(
        &self,
        session_id: &str,
    ) -> Result<Option<serde_json::Map<String, Value>>, HarnessError> {
        Ok(self
            .meta(session_id)
            .await?
            .map(|meta| meta.metadata.unwrap_or_default()))
    }

    /// An existing session's raw stored harness and metadata — `Ok(None)`
    /// when the session does not exist.
    pub async fn stored(&self, session_id: &str) -> Result<Option<StoredSession>, HarnessError> {
        Ok(self.meta(session_id).await?.map(|meta| StoredSession {
            harness: meta.harness,
            metadata: meta.metadata.unwrap_or_default(),
        }))
    }

    /// What `harness::metrics` reads of a session, in one `session::get`: when
    /// `session::fork` created it (`None` for one it did not create), and
    /// whether another agent worker owns its status and wrote that it ended.
    /// `Ok(None)` when the session does not exist.
    pub async fn forked_at_and_agent_ended(
        &self,
        session_id: &str,
    ) -> Result<Option<(Option<i64>, bool)>, HarnessError> {
        Ok(self.meta(session_id).await?.map(|meta| {
            let agent_ended = matches!(meta.status.as_deref(), Some("done" | "error"))
                && meta
                    .metadata
                    .as_ref()
                    .is_some_and(crate::session_status::run_by_another_agent);
            let forked_at = meta.forked_from.is_some().then_some(meta.created_at);
            (forked_at, agent_ended)
        }))
    }

    /// The session `session::fork` copied this one from, when it did, and this
    /// one's metadata: `Ok(None)` when it does not exist.
    pub async fn origin(
        &self,
        session_id: &str,
    ) -> Result<Option<(Option<String>, serde_json::Map<String, Value>)>, HarnessError> {
        Ok(self
            .meta(session_id)
            .await?
            .map(|meta| (meta.forked_from, meta.metadata.unwrap_or_default())))
    }

    /// When this session was made, in milliseconds; `Ok(None)` when it does
    /// not exist.
    pub async fn created_at(&self, session_id: &str) -> Result<Option<i64>, HarnessError> {
        Ok(self.meta(session_id).await?.map(|meta| meta.created_at))
    }

    /// When `session::fork` created this session — `Ok(None)` for a session
    /// it did not create, or one that does not exist.
    pub async fn forked_at(&self, session_id: &str) -> Result<Option<i64>, HarnessError> {
        Ok(self
            .meta(session_id)
            .await?
            .filter(|meta| meta.forked_from.is_some())
            .map(|meta| meta.created_at))
    }

    /// The coarse status the store holds (`idle` / `working` / `done` /
    /// `error`) — `Ok(None)` when the session does not exist.
    pub async fn status(&self, session_id: &str) -> Result<Option<String>, HarnessError> {
        Ok(self.meta(session_id).await?.and_then(|meta| meta.status))
    }

    async fn meta(&self, session_id: &str) -> Result<Option<LoadedSessionMeta>, HarnessError> {
        let response = self
            .call("session::get", json!({ "session_id": session_id }))
            .await?;
        if response.is_null() {
            return Ok(None);
        }
        let parsed: GetSessionResponse = serde_json::from_value(response).map_err(|error| {
            HarnessError::Dependency(format!(
                "session::get returned malformed metadata for {session_id}: {error}"
            ))
        })?;
        Ok(Some(parsed.meta))
    }

    /// Every session the store reports `working`, across all pages, with its
    /// raw stored harness.
    pub async fn working_sessions(&self) -> Result<Vec<(String, Option<String>)>, HarnessError> {
        const PAGE_LIMIT: u64 = 500;
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen_cursors = BTreeSet::new();
        loop {
            let mut payload = json!({ "limit": PAGE_LIMIT, "status": "working" });
            if let Some(value) = &cursor {
                payload["cursor"] = json!(value);
            }
            let response = self.call("session::list", payload).await?;
            let page: ListSessionsResponse = serde_json::from_value(response).map_err(|error| {
                HarnessError::Dependency(format!(
                    "session::list returned malformed metadata while listing working sessions: {error}"
                ))
            })?;
            out.extend(
                page.sessions
                    .into_iter()
                    .map(|meta| (meta.session_id, meta.harness)),
            );
            match page.next_cursor.filter(|value| !value.is_empty()) {
                Some(next) => {
                    if !seen_cursors.insert(next.clone()) {
                        return Err(HarnessError::Dependency(
                            "session::list repeated cursor while listing working sessions".into(),
                        ));
                    }
                    cursor = Some(next);
                }
                None => break,
            }
        }
        Ok(out)
    }

    /// The stored kind of an existing session (`user` / `automation` /
    /// `e2e`) — `None` when the session is unknown or predates the field.
    /// One `session::get`; the value is passed straight back to
    /// session-manager, never interpreted here.
    pub async fn kind_of(&self, session_id: &str) -> Result<Option<String>, HarnessError> {
        let response = self
            .call("session::get", json!({ "session_id": session_id }))
            .await?;
        if response.is_null() {
            return Ok(None);
        }
        let parsed: GetSessionResponse = serde_json::from_value(response).map_err(|error| {
            HarnessError::Dependency(format!(
                "session::get returned malformed metadata for {session_id}: {error}"
            ))
        })?;
        Ok(parsed.meta.kind)
    }

    /// Load every durable session whose metadata points at `parent_session_id`.
    /// Pagination is strict: a repeated cursor is treated as incomplete
    /// evidence instead of looping or silently truncating the tree.
    pub async fn children(
        &self,
        parent_session_id: &str,
    ) -> Result<Vec<SessionLink>, HarnessError> {
        const PAGE_LIMIT: u64 = 500;
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen_cursors = BTreeSet::new();

        loop {
            let mut payload = json!({
                "limit": PAGE_LIMIT,
                "order": "created_asc",
                "metadata": { "parent_session_id": parent_session_id },
            });
            if let Some(value) = &cursor {
                payload["cursor"] = json!(value);
            }
            let response = self.call("session::list", payload).await?;
            let page: ListSessionsResponse = serde_json::from_value(response).map_err(|error| {
                HarnessError::Dependency(format!(
                    "session::list returned malformed child metadata for {parent_session_id}: {error}"
                ))
            })?;
            for meta in page.sessions {
                let Some(metadata) = meta.metadata else {
                    continue;
                };
                let Some(parent) = metadata.get("parent_session_id").and_then(Value::as_str) else {
                    continue;
                };
                out.push(SessionLink {
                    session_id: meta.session_id,
                    parent_session_id: parent.to_string(),
                    parent_turn_id: metadata
                        .get("parent_turn_id")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    status: meta.status,
                    read_only: metadata.get("read_only").and_then(Value::as_bool) == Some(true),
                });
            }

            match page.next_cursor.filter(|value| !value.is_empty()) {
                Some(next) => {
                    if !seen_cursors.insert(next.clone()) {
                        return Err(HarnessError::Dependency(format!(
                            "session::list repeated cursor while loading children of {parent_session_id}"
                        )));
                    }
                    cursor = Some(next);
                }
                None => break,
            }
        }

        out.sort_by(|left, right| left.session_id.cmp(&right.session_id));
        Ok(out)
    }

    /// Idempotently ensure a session exists, applying `metadata` on creation.
    /// Returns the atomic creation classification plus the stored metadata;
    /// when `created` is false, supplied metadata (e.g. parent linkage) was not
    /// applied. Malformed responses fail closed rather than being mistaken for
    /// reuse.
    pub async fn ensure(
        &self,
        session_id: &str,
        harness: &str,
        title: Option<&str>,
        metadata: Option<&Value>,
        kind: Option<&str>,
    ) -> Result<EnsureSessionOutcome, HarnessError> {
        let payload = init_payload(
            json!({ "session_id": session_id }),
            harness,
            title,
            metadata,
            kind,
        );
        let resp = self.call("session::ensure", payload).await?;
        parse_ensure_response(session_id, resp)
    }

    /// Create a fresh session, returning its id.
    pub async fn create(
        &self,
        harness: &str,
        title: Option<&str>,
        metadata: Option<&Value>,
        kind: Option<&str>,
    ) -> Result<String, HarnessError> {
        let payload = init_payload(json!({}), harness, title, metadata, kind);
        let resp = self.call("session::create", payload).await?;
        resp.get("session_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| HarnessError::Dependency("session::create: no session_id".into()))
    }

    /// Replace one session's metadata after the caller has merged against an
    /// authoritative read. `session::set-meta` is whole-object replacement,
    /// so accepting the complete map here makes that hazard explicit.
    pub async fn set_metadata(
        &self,
        session_id: &str,
        metadata: serde_json::Map<String, Value>,
    ) -> Result<(), HarnessError> {
        self.call(
            "session::set-meta",
            json!({ "session_id": session_id, "metadata": metadata }),
        )
        .await?;
        Ok(())
    }

    /// Set the coarse session status (idle/working/done/error).
    pub async fn set_status(
        &self,
        session_id: &str,
        status: &str,
        reason: Option<&str>,
    ) -> Result<(), HarnessError> {
        self.set_ended_status(session_id, status, reason, None)
            .await
    }

    /// [`Self::set_status`] with the failure a turn ended on: its code, and
    /// when a used-up limit resets. An older session-manager ignores it.
    pub async fn set_ended_status(
        &self,
        session_id: &str,
        status: &str,
        reason: Option<&str>,
        failure: Option<&TurnFailure>,
    ) -> Result<(), HarnessError> {
        let mut payload = json!({ "session_id": session_id, "status": status });
        if let Some(r) = reason {
            payload["reason"] = json!(r);
        }
        if let Some(failure) = failure {
            payload["failure"] = json!({ "code": failure.code });
            if let Some(at) = failure.details.as_ref().and_then(|d| d.resets_at_ms) {
                payload["failure"]["resets_at_ms"] = json!(at);
            }
        }
        let answer = self.call("session::set-status", payload).await?;
        if let Some(problem) = answer.get("failure_problem").and_then(Value::as_str) {
            tracing::warn!(
                session_id,
                problem,
                "the session keeps less of the failure than was said"
            );
        }
        Ok(())
    }

    /// End a snooze; with `since` (epoch ms) only one that began by then.
    pub(crate) async fn unsnooze(
        &self,
        session_id: &str,
        since: Option<i64>,
    ) -> Result<(), HarnessError> {
        let mut payload = json!({ "session_id": session_id });
        if let Some(since) = since {
            payload["since"] = json!(since);
        }
        self.call(UNSNOOZE, payload).await.map(|_| ())
    }

    /// Mark a conversation as done. `by` is only for whoever reads it later.
    pub(crate) async fn settle(&self, session_id: &str, by: &str) -> Result<(), HarnessError> {
        self.call(SETTLE, json!({ "session_id": session_id, "by": by }))
            .await
            .map(|_| ())
    }

    /// Take the settled mark off a conversation; one that is open stays so.
    pub(crate) async fn reopen(&self, session_id: &str) -> Result<(), HarnessError> {
        self.call(REOPEN, json!({ "session_id": session_id }))
            .await
            .map(|_| ())
    }

    /// Store the harness a session runs in, dropping the `unset` metadata keys.
    pub async fn set_harness(
        &self,
        session_id: &str,
        harness: &str,
        unset: &[&str],
    ) -> Result<(), HarnessError> {
        self.call(
            SET_HARNESS_FN,
            json!({"session_id": session_id, "harness": harness, "unset": unset}),
        )
        .await
        .map(|_| ())
    }

    /// Append a message entry (idempotent on `entry_id`). Returns the entry id.
    pub async fn append(
        &self,
        session_id: &str,
        message: &AgentMessage,
        entry_id: Option<&str>,
        parent_id: Option<&str>,
        origin: Option<&Value>,
    ) -> Result<String, HarnessError> {
        self.append_from(session_id, message, entry_id, parent_id, origin, None)
            .await
    }

    /// [`Self::append`] of a message `sender` sent. An older session-manager
    /// drops the field.
    pub async fn append_from(
        &self,
        session_id: &str,
        message: &AgentMessage,
        entry_id: Option<&str>,
        parent_id: Option<&str>,
        origin: Option<&Value>,
        sender: Option<&crate::calling_chat::Sender>,
    ) -> Result<String, HarnessError> {
        // `harness::send` lets a message in without an origin: a person's own
        // words, or a worker's that it cut (`send::handle_with_delivery_lock`).
        let said = origin.is_none() && matches!(message, AgentMessage::User(_));
        let (message, origin) = match &self.deps {
            Some(deps) if !said => {
                let clean = crate::private_form::clean_message(deps, session_id, message).await;
                let origin = self.clean_origin(session_id, origin).await;
                (clean.map_or(Cow::Borrowed(message), Cow::Owned), origin)
            }
            _ => (Cow::Borrowed(message), origin.cloned()),
        };
        self.append_as_it_is(session_id, &message, entry_id, parent_id, origin, sender)
            .await
    }

    /// [`Self::append`] of what a person said or typed, with an origin that
    /// says how. Nothing is cut out of it: they wrote it here.
    pub async fn append_a_persons(
        &self,
        session_id: &str,
        message: &AgentMessage,
        entry_id: Option<&str>,
        origin: Option<&Value>,
    ) -> Result<String, HarnessError> {
        self.append_as_it_is(session_id, message, entry_id, None, origin.cloned(), None)
            .await
    }

    async fn clean_origin(&self, session_id: &str, origin: Option<&Value>) -> Option<Value> {
        let origin = origin?.clone();
        Some(match &self.deps {
            Some(deps) => {
                crate::private_form::clean_entry(deps, session_id, "origin", origin).await
            }
            None => origin,
        })
    }

    async fn append_as_it_is(
        &self,
        session_id: &str,
        message: &AgentMessage,
        entry_id: Option<&str>,
        parent_id: Option<&str>,
        origin: Option<Value>,
        sender: Option<&crate::calling_chat::Sender>,
    ) -> Result<String, HarnessError> {
        let mut payload = json!({
            "session_id": session_id,
            "message": message,
        });
        if let Some(id) = entry_id {
            payload["entry_id"] = json!(id);
        }
        if let Some(p) = parent_id {
            payload["parent_id"] = json!(p);
        }
        if let Some(o) = origin {
            payload["origin"] = o;
        }
        if let Some(sender) = sender {
            payload["sender"] = json!(sender);
        }
        let resp = self.call("session::append", payload).await?;
        resp.get("entry_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| HarnessError::Dependency("session::append: no entry_id".into()))
    }

    /// Append a `custom` (kind: custom) bookkeeping entry — used for the
    /// compaction record. Idempotent on `entry_id`.
    pub async fn append_custom(
        &self,
        session_id: &str,
        custom_type: &str,
        data: Value,
        entry_id: &str,
        origin: Option<&Value>,
    ) -> Result<(), HarnessError> {
        let data = match &self.deps {
            Some(deps) => {
                crate::private_form::clean_entry(deps, session_id, custom_type, data).await
            }
            None => data,
        };
        let origin = self.clean_origin(session_id, origin).await;
        let payload =
            custom_append_payload(session_id, custom_type, data, entry_id, origin.as_ref());
        self.call("session::append", payload).await.map(|_| ())
    }

    /// A `notice` row in this harness's own words, which nothing is cut out of
    /// ([`crate::private_form`]).
    pub(crate) async fn append_own_notice(
        &self,
        session_id: &str,
        data: Value,
        entry_id: &str,
    ) -> Result<(), HarnessError> {
        let payload = custom_append_payload(session_id, "notice", data, entry_id, None);
        self.call("session::append", payload).await.map(|_| ())
    }

    /// Replace a message entry's content (streaming + final write). Returns
    /// the new revision. `stop_reason` belongs on the final write of a
    /// streamed reply only: it records the real one and ends the stream.
    /// `streaming` marks every other write of a reply, so a regeneration
    /// over a finished reply reads as streaming again.
    /// `timestamp` sets the message's own time; only the final write of a
    /// reply passes it, so the reply ends when it finished, not when its
    /// placeholder was appended.
    /// `provider` records who served a reply whose placeholder did not know
    /// (a turn that named only a model): only its final write passes it.
    ///
    /// Fires once per stream batch — dozens of calls per turn — so the call
    /// site is tagged `iii.tag.hidden`: its spans (and the session-manager
    /// handler span behind them) stack into the trace UI's internal section,
    /// hidden by default.
    ///
    /// Only for what the model writes, and this harness: unlike
    /// [`Self::append`] it cuts no private value.
    #[allow(clippy::too_many_arguments)]
    pub async fn update_message(
        &self,
        session_id: &str,
        entry_id: &str,
        content: &[ContentBlock],
        usage: Option<&crate::types::event::Usage>,
        stop_reason: Option<crate::types::event::StopReason>,
        streaming: bool,
        timestamp: Option<i64>,
        origin: Option<&Value>,
        provider: Option<&str>,
    ) -> Result<u64, HarnessError> {
        let mut payload = json!({
            "session_id": session_id,
            "entry_id": entry_id,
            "content": content,
        });
        if let Some(t) = timestamp {
            payload["timestamp"] = json!(t);
        }
        if let Some(reason) = stop_reason {
            payload["stop_reason"] = json!(reason);
        }
        if streaming {
            payload["streaming"] = json!(true);
        }
        if let Some(u) = usage {
            payload["usage"] = serde_json::to_value(u).map_err(|error| {
                HarnessError::Internal(format!("serialize assistant usage: {error}"))
            })?;
        }
        if let Some(o) = origin {
            payload["origin"] = o.clone();
        }
        if let Some(p) = provider.filter(|p| !p.is_empty()) {
            payload["provider"] = json!(p);
        }
        let resp = crate::trace_tags::run_hidden(
            "session updates",
            self.call("session::update-message", payload),
        )
        .await?;
        Ok(resp.get("revision").and_then(Value::as_u64).unwrap_or(0))
    }

    /// The stored entry `entry_id` (any kind, custom ones included), `None`
    /// when the session or the entry is unknown.
    pub async fn entry(
        &self,
        session_id: &str,
        entry_id: &str,
    ) -> Result<Option<Value>, HarnessError> {
        let resp = self
            .call(
                "session::get-message",
                json!({ "session_id": session_id, "entry_id": entry_id,
                        "include_image_data": false }),
            )
            .await?;
        Ok(resp.get("entry").filter(|entry| !entry.is_null()).cloned())
    }

    /// The message stored as `entry_id`, image bytes included, with who sent
    /// it when that is known: `None` when the session or the entry is unknown,
    /// or the entry is not a message.
    pub async fn sent_message(
        &self,
        session_id: &str,
        entry_id: &str,
    ) -> Result<Option<(AgentMessage, Option<crate::calling_chat::Sender>)>, HarnessError> {
        let resp = self
            .call(
                "session::get-message",
                json!({ "session_id": session_id, "entry_id": entry_id }),
            )
            .await?;
        let entry = &resp["entry"];
        let message = serde_json::from_value(entry["message"].clone()).ok();
        let sender = serde_json::from_value(entry["sender"].clone()).ok();
        Ok(message.map(|message| (message, sender)))
    }

    /// An entry's revision (0 when it is gone): every `update_message` moves it.
    pub async fn revision(&self, session_id: &str, entry_id: &str) -> Result<u64, HarnessError> {
        let resp = self
            .call(
                "session::get-message",
                json!({ "session_id": session_id, "entry_id": entry_id }),
            )
            .await?;
        Ok(resp["entry"]["revision"].as_u64().unwrap_or(0))
    }

    /// Load the **entire** active path, oldest first. `include_custom`
    /// interleaves `kind: custom` entries (where the compaction record lives).
    ///
    /// `session::messages` is paginated (session-manager caps a single page at
    /// `max_list_limit`, default 500, and serves `default_list_limit`, default
    /// 50, when no `limit` is given). The turn loop needs the full transcript —
    /// otherwise it assembles context from a stale oldest-N window and never
    /// sees recent messages or the latest compaction marker (which lives at the
    /// tail). So we request the max page size and follow `next_cursor` to the
    /// end, mirroring the console transcript reader.
    pub async fn messages(
        &self,
        session_id: &str,
        include_custom: bool,
    ) -> Result<Vec<LoadedEntry>, HarnessError> {
        self.read_path(session_id, include_custom, false).await
    }

    /// The first user messages of the active path: at most [`FIRST_MESSAGES`].
    pub async fn first_user_messages(
        &self,
        session_id: &str,
    ) -> Result<Vec<LoadedEntry>, HarnessError> {
        let payload = json!({
            "session_id": session_id,
            "roles": ["user"],
            "limit": FIRST_MESSAGES,
            "include_image_data": false,
        });
        let response = self.call("session::messages", payload).await?;
        Ok(response["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| serde_json::from_value(item.clone()).ok())
            .collect())
    }

    /// The whole active path for the hand-off, every page, with the custom
    /// entries of [`crate::handoff::KEPT_CUSTOM_TYPES`] and without image
    /// bytes where session-manager can leave them out.
    pub async fn messages_without_images(
        &self,
        session_id: &str,
    ) -> Result<Vec<LoadedEntry>, HarnessError> {
        self.read_path(session_id, true, true).await
    }

    /// Whether the active path holds a non-error result of `function_id`:
    /// only function results, without their content (`content: "usage"`
    /// keeps `function_id` and `is_error`).
    /// `from_entry_id` reads the path that ends there (the entries the step
    /// read) instead of the active path, which a branch switch may have
    /// moved since.
    pub async fn path_holds_successful_result(
        &self,
        session_id: &str,
        function_id: &str,
        from_entry_id: Option<&str>,
    ) -> Result<bool, HarnessError> {
        let mut cursor: Option<String> = None;
        let mut seen_cursors = BTreeSet::new();
        loop {
            let mut payload = json!({
                "session_id": session_id,
                "roles": ["function_result"],
                "content": "usage",
                "limit": 500,
            });
            if let Some(from) = from_entry_id {
                payload["from_entry_id"] = json!(from);
            }
            if let Some(cursor) = &cursor {
                payload["cursor"] = json!(cursor);
            }
            let resp = self.call("session::messages", payload).await?;
            let page: Vec<LoadedEntry> = resp
                .get("messages")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|item| !is_person_only(item))
                .filter_map(|item| serde_json::from_value(item.clone()).ok())
                .collect();
            if crate::window::log_holds_successful_result(&page, function_id) {
                return Ok(true);
            }
            match resp.get("next_cursor").and_then(Value::as_str) {
                Some(next) if !next.is_empty() => {
                    if !seen_cursors.insert(next.to_string()) {
                        return Err(HarnessError::Dependency(format!(
                            "session::messages repeated cursor while loading {session_id}"
                        )));
                    }
                    cursor = Some(next.to_string());
                }
                _ => return Ok(false),
            }
        }
    }

    async fn read_path(
        &self,
        session_id: &str,
        include_custom: bool,
        handoff: bool,
    ) -> Result<Vec<LoadedEntry>, HarnessError> {
        let mut out: Vec<LoadedEntry> = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen_cursors = BTreeSet::new();
        loop {
            let payload = path_page_payload(session_id, include_custom, handoff, cursor.as_deref());
            let resp = self.call("session::messages", payload).await?;
            let arr = resp
                .get("messages")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for item in arr {
                out.extend(LoadedEntry::read(session_id, item));
            }
            match resp.get("next_cursor").and_then(Value::as_str) {
                Some(next) if !next.is_empty() => {
                    if !seen_cursors.insert(next.to_string()) {
                        return Err(HarnessError::Dependency(format!(
                            "session::messages repeated cursor while loading {session_id}"
                        )));
                    }
                    cursor = Some(next.to_string());
                }
                _ => break,
            }
        }
        Ok(out)
    }

    /// Strict evidence reader for evaluation metrics. Unlike [`Self::messages`],
    /// malformed entries fail the read instead of being skipped.
    pub async fn messages_strict(
        &self,
        session_id: &str,
    ) -> Result<Vec<LoadedEntry>, HarnessError> {
        self.messages_from(session_id, None, Projection::Full).await
    }

    /// The active path's messages, every page, all of them or only those
    /// strictly after `after_entry_id` (an incremental read from a known
    /// watermark). A watermark no longer on the path — a fork moved the
    /// leaf — is an error (`session/invalid_cursor`): read it all instead.
    pub async fn messages_from(
        &self,
        session_id: &str,
        after_entry_id: Option<&str>,
        projection: Projection,
    ) -> Result<Vec<LoadedEntry>, HarnessError> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen_cursors = BTreeSet::new();

        loop {
            let payload =
                messages_page_payload(session_id, after_entry_id, projection, cursor.as_deref());
            let response = self.call("session::messages", payload).await?;
            let messages = response
                .get("messages")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    HarnessError::Dependency(format!(
                        "session::messages returned no messages array for {session_id}"
                    ))
                })?;
            for item in messages.iter().filter(|item| !is_person_only(item)) {
                out.push(serde_json::from_value::<LoadedEntry>(item.clone()).map_err(
                    |error| {
                        HarnessError::Dependency(format!(
                            "session::messages returned malformed evidence for {session_id}: {error}"
                        ))
                    },
                )?);
            }

            match response
                .get("next_cursor")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
            {
                Some(next) => {
                    if !seen_cursors.insert(next.to_string()) {
                        return Err(HarnessError::Dependency(format!(
                            "session::messages repeated cursor while loading {session_id}"
                        )));
                    }
                    cursor = Some(next.to_string());
                }
                None => break,
            }
        }

        Ok(out)
    }

    /// Load only the entries strictly after `after_entry_id` on the active
    /// path — the incremental form of [`Self::messages`] for callers holding
    /// a watermark. `Ok(None)` means the watermark left the active path
    /// (fork / `set_active_leaf`); the caller must fall back to a full load.
    pub async fn messages_after(
        &self,
        session_id: &str,
        after_entry_id: &str,
        include_custom: bool,
    ) -> Result<Option<Vec<LoadedEntry>>, HarnessError> {
        const PAGE_LIMIT: u64 = 500;
        let mut out: Vec<LoadedEntry> = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen_cursors = BTreeSet::new();
        loop {
            let mut payload = json!({
                "session_id": session_id,
                "include_custom": include_custom,
                "limit": PAGE_LIMIT,
            });
            match &cursor {
                // Later pages resume from the server cursor; only the first
                // page anchors on the caller's watermark.
                Some(c) => payload["cursor"] = json!(c),
                None => payload["after_entry_id"] = json!(after_entry_id),
            }
            let resp = match self.call("session::messages", payload).await {
                Ok(resp) => resp,
                Err(HarnessError::Dependency(msg)) if msg.contains("session/invalid_cursor") => {
                    return Ok(None);
                }
                Err(e) => return Err(e),
            };
            let arr = resp
                .get("messages")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for item in arr {
                out.extend(LoadedEntry::read(session_id, item));
            }
            match resp.get("next_cursor").and_then(Value::as_str) {
                Some(next) if !next.is_empty() => {
                    if !seen_cursors.insert(next.to_string()) {
                        return Err(HarnessError::Dependency(format!(
                            "session::messages repeated cursor while loading entries after {after_entry_id} in {session_id}"
                        )));
                    }
                    cursor = Some(next.to_string());
                }
                _ => break,
            }
        }
        Ok(Some(out))
    }
}

/// The creation-time fields shared by `session::create` and `session::ensure`
/// (both apply them only when they actually create the session). Absent
/// options are OMITTED, never sent as null: session-manager's defaults —
/// notably `kind: "user"` — must stand, and on `ensure` a null would still be
/// a caller-supplied value the day the contract stops ignoring reuse.
///
/// `harness` is always named, so the session records the harness it will run
/// in (a session-manager before the field ignores it).
fn init_payload(
    mut payload: Value,
    harness: &str,
    title: Option<&str>,
    metadata: Option<&Value>,
    kind: Option<&str>,
) -> Value {
    payload["harness"] = json!(harness);
    if let Some(t) = title {
        payload["title"] = json!(t);
    }
    if let Some(m) = metadata {
        payload["metadata"] = m.clone();
    }
    if let Some(k) = kind {
        payload["kind"] = json!(k);
    }
    payload
}

/// One `session::messages` page request of [`SessionClient::messages`] and
/// [`SessionClient::messages_without_images`].
impl crate::context_path::PathSource for SessionClient {
    fn call(
        &self,
        function_id: &str,
        payload: Value,
    ) -> impl std::future::Future<Output = Result<Value, HarnessError>> + Send {
        SessionClient::call(self, function_id, payload)
    }
}

fn path_page_payload(
    session_id: &str,
    include_custom: bool,
    handoff: bool,
    cursor: Option<&str>,
) -> Value {
    let mut payload = json!({
        "session_id": session_id,
        "include_custom": include_custom,
        "limit": 500,
    });
    if handoff {
        // Only images with an `attachment_id` come back without data; a
        // session-manager that predates `custom_types` returns every kind.
        payload["include_image_data"] = json!(false);
        payload["custom_types"] = json!(crate::handoff::KEPT_CUSTOM_TYPES);
    }
    if let Some(value) = cursor {
        payload["cursor"] = json!(value);
    }
    payload
}

/// One `session::messages` page request of [`SessionClient::messages_from`].
fn messages_page_payload(
    session_id: &str,
    after_entry_id: Option<&str>,
    projection: Projection,
    cursor: Option<&str>,
) -> Value {
    let mut payload = json!({
        "session_id": session_id,
        // Usage readers also need the superseded_generation entries a
        // regenerated step keeps (custom entries come back only on request).
        "include_custom": projection == Projection::Usage,
        "limit": 500,
    });
    // Ignored by session-manager once a cursor is set: the cursor
    // already carries the position.
    if let Some(after) = after_entry_id {
        payload["after_entry_id"] = json!(after);
    }
    if projection == Projection::Usage {
        payload["content"] = json!("usage");
        // Custom entries keep their full data under the usage projection; a
        // session-manager that predates this filter returns them all.
        payload["custom_types"] = json!([crate::turn_loop::SUPERSEDED_GENERATION]);
    }
    if let Some(value) = cursor {
        payload["cursor"] = json!(value);
    }
    payload
}

/// The `session::append` request for a bookkeeping entry. The record MUST ride
/// the dedicated `custom` field: `session::append` only creates a
/// `kind: "custom"` entry from it — a `role: "custom"` message wrapper is
/// stored as a plain `kind: "message"` entry, which `session::messages`
/// returns with `custom: None`, so the record would never be found on
/// read-back (the compaction round-trip depends on this).
fn custom_append_payload(
    session_id: &str,
    custom_type: &str,
    data: Value,
    entry_id: &str,
    origin: Option<&Value>,
) -> Value {
    let mut payload = json!({
        "session_id": session_id,
        "entry_id": entry_id,
        "custom": {
            "custom_type": custom_type,
            "data": data,
        },
    });
    if let Some(o) = origin {
        payload["origin"] = o.clone();
    }
    payload
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: the compaction record silently persisting as a plain message
    // entry — `session::append` only creates a `kind: "custom"` entry from
    // the `custom` field, and the turn loop only reads the record back from
    // `entry.custom` (a message-wrapped record makes every step reassemble
    // the full transcript and recompact from scratch).
    #[test]
    fn custom_append_rides_the_custom_field() {
        let origin = json!({ "turn_id": "t_1" });
        let payload = custom_append_payload(
            "s_1",
            "compaction",
            json!({ "summary": "s", "tail_start_entry_id": "e_9" }),
            "e_compaction_1",
            Some(&origin),
        );
        assert_eq!(payload["custom"]["custom_type"], "compaction");
        assert_eq!(payload["custom"]["data"]["summary"], "s");
        assert_eq!(payload["entry_id"], "e_compaction_1");
        assert_eq!(payload["origin"], origin);
        assert!(
            payload.get("message").is_none(),
            "custom records must not be message-wrapped (stored as kind: message, \
             returned with custom: None, invisible to the read-back)"
        );
    }

    // Prevents: the session kind being dropped between harness::send and
    // session-manager (an e2e/automation run filed as a human chat), or a
    // caller that names no kind having one invented for it.
    #[test]
    fn init_payload_carries_the_kind_and_omits_what_was_not_asked_for() {
        let metadata = json!({ "parent_session_id": "s_parent" });
        let ensure = init_payload(
            json!({ "session_id": "s_1" }),
            crate::functions::harnesses::III,
            Some("child"),
            Some(&metadata),
            Some("e2e"),
        );
        assert_eq!(ensure["session_id"], "s_1");
        assert_eq!(ensure["title"], "child");
        assert_eq!(ensure["metadata"], metadata);
        assert_eq!(ensure["kind"], "e2e");
        assert_eq!(ensure["harness"], "iii");

        // Every session this worker creates runs in its own loop: the
        // harness is always named, nothing else is invented.
        let bare = init_payload(
            json!({}),
            crate::functions::harnesses::III,
            None,
            None,
            None,
        );
        assert_eq!(bare, json!({ "harness": "iii" }));
    }

    // Prevents: a session the harness creates for another harness recording
    // `iii`, so its next send runs iii's loop on it.
    #[test]
    fn init_payload_names_the_harness_it_is_given() {
        let payload = init_payload(json!({}), "acp-opencode", None, None, None);
        assert_eq!(payload, json!({ "harness": "acp-opencode" }));
    }

    // Prevents: a session an agent worker wrote before the `harness` field
    // (only `metadata.agent`) being routed to that agent: only the raw field
    // decides the route.
    #[test]
    fn ensure_response_keeps_the_raw_harness() {
        let outcome = parse_ensure_response(
            "s_1",
            json!({ "created": false, "meta": { "session_id": "s_1", "metadata": { "agent": "claude-code" } } }),
        )
        .unwrap();
        assert_eq!(outcome.harness, "claude-code");
        assert_eq!(outcome.stored_harness, None);
        let recorded = parse_ensure_response(
            "s_1",
            json!({ "created": false, "meta": { "session_id": "s_1", "harness": "acp-x" } }),
        )
        .unwrap();
        assert_eq!(recorded.stored_harness.as_deref(), Some("acp-x"));
    }

    // Prevents: a send naming `iii` slipping into a session another harness
    // runs, or a pre-`harness` session-manager's answer failing the send.
    #[test]
    fn ensure_response_reads_the_session_harness() {
        let recorded = parse_ensure_response(
            "s_1",
            json!({ "created": true, "meta": { "session_id": "s_1", "harness": "iii" } }),
        )
        .unwrap();
        assert_eq!(recorded.harness, "iii");
        let agent_child = parse_ensure_response(
            "s_1",
            json!({ "created": false, "meta": { "session_id": "s_1", "metadata": { "agent": "claude-code" } } }),
        )
        .unwrap();
        assert_eq!(agent_child.harness, "claude-code");
        let legacy = parse_ensure_response(
            "s_1",
            json!({ "created": false, "meta": { "session_id": "s_1" } }),
        )
        .unwrap();
        assert_eq!(legacy.harness, "iii");
    }

    // Prevents: a spawn under a pre-`kind` parent (no field on the stored
    // meta) failing the child's creation instead of taking the default.
    #[test]
    fn session_get_response_reads_kind_and_tolerates_its_absence() {
        let with_kind: GetSessionResponse = serde_json::from_value(json!({
            "meta": { "session_id": "s_1", "kind": "e2e" }
        }))
        .unwrap();
        assert_eq!(with_kind.meta.kind.as_deref(), Some("e2e"));

        let legacy: GetSessionResponse =
            serde_json::from_value(json!({ "meta": { "session_id": "s_1" } })).unwrap();
        assert_eq!(legacy.meta.kind, None);
    }

    // Prevents: harness::metrics never seeing the superseded_generation
    // entries a regenerated step keeps — session-manager returns custom
    // entries only with `include_custom`, and the usage reads go through
    // this request — so metrics under-report the billed spend.
    #[test]
    fn usage_reads_ask_for_custom_entries() {
        let usage = messages_page_payload("s_1", Some("e_9"), Projection::Usage, None);
        assert_eq!(usage["include_custom"], true);
        // Not the compaction summaries and notices the projection exists to skip.
        assert_eq!(usage["custom_types"], json!(["superseded_generation"]));
        assert_eq!(usage["content"], "usage");
        assert_eq!(usage["after_entry_id"], "e_9");

        let full = messages_page_payload("s_1", None, Projection::Full, Some("c_1"));
        assert_eq!(full["include_custom"], false);
        assert!(full.get("content").is_none());
        assert!(full.get("custom_types").is_none());
        assert_eq!(full["cursor"], "c_1");
    }

    // Prevents: the handoff read pulling every image's bytes or every compaction
    // record, or missing the notice, error and harness_switch entries it renders.
    #[test]
    fn the_handoff_read_asks_for_kept_custom_entries_without_image_bytes() {
        assert_eq!(
            path_page_payload("s_1", true, true, Some("c_1")),
            json!({"session_id": "s_1", "include_custom": true, "include_image_data": false,
                "custom_types": ["notice", "error", "harness_switch"], "limit": 500, "cursor": "c_1"})
        );
        // `messages` keeps sending what it sends today.
        assert_eq!(
            path_page_payload("s_1", false, false, None),
            json!({"session_id": "s_1", "include_custom": false, "limit": 500})
        );
    }

    #[test]
    fn ensure_response_is_strict_and_keeps_the_atomic_metadata() {
        let outcome = parse_ensure_response(
            "s_1",
            json!({
                "created": false,
                "meta": {
                    "session_id": "s_1",
                    "metadata": { "parent_session_id": "s_parent" }
                }
            }),
        )
        .unwrap();
        assert!(!outcome.created);
        assert_eq!(outcome.metadata["parent_session_id"], "s_parent");

        let malformed = parse_ensure_response("s_1", json!({ "meta": { "session_id": "s_1" } }))
            .err()
            .unwrap()
            .to_string();
        assert!(malformed.contains("malformed response"), "{malformed}");

        let mismatched = parse_ensure_response(
            "s_1",
            json!({ "created": true, "meta": { "session_id": "s_2" } }),
        )
        .err()
        .unwrap()
        .to_string();
        assert!(mismatched.contains("s_2"), "{mismatched}");
        assert!(mismatched.contains("s_1"), "{mismatched}");
    }
}
