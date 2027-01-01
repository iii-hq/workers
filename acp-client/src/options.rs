//! The options a person picks for one chat (the agent's mode and the rest),
//! kept in state under `SCOPE` with the session id as the key, and in memory,
//! since a permission request is answered without a wait.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cache::AgentCache;
use crate::config::{AgentEntry, AutoAllow, HARNESS_PREFIX};
use crate::host::{
    Host, NOT_DURABLE, private_get, private_restore, private_restore_once, private_set,
};
use crate::manager::Manager;
use crate::runtime::{SessionRow, load_row, lock};

pub const SCOPE: &str = "acp_client_options";

/// approval-gate's read of a chat's permission mode.
const CHAT_MODE_FN: &str = "approval::get-settings";
/// A request waits this long for the mode; then it is asked about.
const CHAT_MODE_TIMEOUT_MS: u64 = 2_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum OptionValue {
    Bool(bool),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Choice {
    pub value: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Select(Vec<Choice>),
    Boolean,
}

/// One of the agent's options a chat can pick.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentOption {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub kind: Kind,
    /// A mode or collaboration mode: picking it makes the chat ask.
    pub permission: bool,
    pub current: Option<OptionValue>,
}

impl AgentOption {
    pub fn offers(&self, value: &OptionValue) -> bool {
        match (&self.kind, value) {
            (Kind::Boolean, OptionValue::Bool(_)) => true,
            (Kind::Select(choices), OptionValue::Text(text)) => {
                choices.iter().any(|c| c.value == *text)
            }
            _ => false,
        }
    }

    /// The values it offers, as the failure texts list them.
    pub fn offered(&self) -> Vec<&str> {
        match &self.kind {
            Kind::Select(choices) => choices.iter().map(|c| c.value.as_str()).collect(),
            Kind::Boolean => vec!["true", "false"],
        }
    }
}

/// One chat's options, under its session id.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ChatRecord {
    pub session_id: String,
    pub agent: String,
    pub rev: u64,
    pub values: BTreeMap<String, OptionValue>,
    /// Picks the agent's session has not taken yet.
    pub waiting: BTreeSet<String>,
    /// The permission options a person picked: the chat asks while there is one.
    pub picks: BTreeSet<String>,
    /// The chat asked in the agent it came from: it asks here too, in the
    /// strictest mode there is, until a person picks a mode or resets.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asks: bool,
    /// `asks` stands for picks a release dropped, so `full` does not lift it:
    /// the chat may stay with this agent, or come back, and nobody lifted
    /// those. It ends with `asks`, by a pick of the mode or a reset, and is not
    /// for the next agent, where the harness has set the chat's mode by then.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asks_on_full: bool,
    /// The chat came here by a handover: its permission mode decides, whatever
    /// the settings' `auto_allow` allows, and lifts `asks` once it is `full`.
    /// A reset leaves it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub follow_chat_mode: bool,
}

impl ChatRecord {
    /// Whether something picked here asks. Not the one mode known to ask
    /// nothing.
    fn picks_ask(&self) -> bool {
        let full = OptionValue::Text("agent-full-access".into());
        (self.picks.iter()).any(|id| self.values.get(id) != Some(&full))
    }

    /// Whether the chat's next agent must ask.
    fn hands_on(&self) -> bool {
        self.asks || self.picks_ask()
    }

    /// A handover can only narrow what the settings allow.
    fn setting(&self, setting: AutoAllow) -> AutoAllow {
        match (self.follow_chat_mode, self.asks) {
            (_, true) if self.asks_on_full => AutoAllow::Off,
            (true, _) => setting.min(AutoAllow::Chat),
            (false, false) => setting,
            (false, true) => AutoAllow::Off,
        }
    }

    /// Only a handover sets the agent's mode. Keep asking if the gate goes away.
    pub(crate) fn agent_mode(&self, chat: Option<ChatMode>, set_before: bool) -> Option<ChatMode> {
        if self.still_asks(chat) {
            return Some(ChatMode::Strictest);
        }
        if self.follow_chat_mode {
            chat.or(set_before.then_some(ChatMode::Manual))
        } else {
            None
        }
    }

    /// Whether `asks` holds in a chat on `chat`.
    fn still_asks(&self, chat: Option<ChatMode>) -> bool {
        let lifted = self.follow_chat_mode && chat == Some(ChatMode::Full);
        self.asks && (self.asks_on_full || !lifted)
    }

    /// Whether something picked in the chat, on `chat`, is stricter than that
    /// mode. The view and a release both say it.
    fn asks_more(&self, chat: Option<ChatMode>) -> bool {
        match self.follow_chat_mode && self.picks.is_empty() {
            true => self.still_asks(chat),
            false => self.hands_on(),
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OptionsGet {
    /// The chat's session id; without it, the settings' defaults.
    pub session_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OptionsSet {
    pub session_id: String,
    /// The id of an option the view lists.
    pub id: String,
    /// One of the option's values; true or false for a switch.
    pub value: OptionValue,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OptionsReset {
    pub session_id: String,
}

/// What a call for a chat that left this agent's harness is refused with.
pub(crate) const MOVED: &str = "This chat runs in another harness now.";

#[derive(Default)]
pub(crate) struct Records {
    /// Every chat read since boot, by session id; an empty record for one with none.
    chats: Mutex<HashMap<String, ChatRecord>>,
    /// The agent each chat's view was last read for, by session id.
    shown: Mutex<HashMap<String, String>>,
    /// One per chat, held by each of its writes: a slow one does not hold
    /// another chat's. A read from state needs no lock: it never replaces a
    /// record in memory.
    writes: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Each refused change the state worker may still hold, with the record
    /// that goes back in its place, by session id.
    unsettled: Mutex<HashMap<String, Vec<(Value, Value)>>>,
    /// The highest `rev` a write of each chat tried, taken or refused.
    tried: Mutex<HashMap<String, u64>>,
}

/// One option as the view lists it, with the chat's `value`.
fn option_view(option: AgentOption, value: Option<OptionValue>) -> Value {
    let mut row = json!({"id": option.id, "name": option.name, "type": "boolean",
        "permission": option.permission, "value": value});
    if let Some(description) = option.description {
        row["description"] = json!(description);
    }
    if let Kind::Select(choices) = option.kind {
        row["type"] = json!("select");
        row["values"] = json!(choices);
    }
    row
}

/// What the options functions answer and `on-changed` carries: the
/// options with the chat's values, else the defaults. `setting` is the
/// settings' level, `chat` the chat's permission mode, where that decides, and
/// `row` its agent session.
fn view(
    entry: &AgentEntry,
    cache: Option<&AgentCache>,
    record: &ChatRecord,
    setting: AutoAllow,
    chat: Option<ChatMode>,
    row: Option<&SessionRow>,
) -> Value {
    let level = record.setting(setting);
    let asks = record.still_asks(chat);
    let options = cache.map(AgentCache::chat_options).unwrap_or_default();
    let mode = cache.and_then(AgentCache::mode_id);
    let mut follows = false;
    let options: Vec<Value> = (options.into_iter())
        .map(|option| {
            let is_mode = Some(&option.id) == mode.as_ref();
            let theirs = is_mode && entry.mode.is_none() && !record.picks.contains(&option.id);
            let set_before = row.is_some_and(|row| row.mode_by_chat);
            let start = row.and_then(|row| row.start_mode.clone());
            let start = start
                .map(OptionValue::Text)
                .or_else(|| option.current.clone());
            let chat = record.agent_mode(chat, set_before).filter(|_| theirs);
            let by_chat = chat.and_then(|chat| chat.agents(&option, start.as_ref()));
            // On `full` too, where the session is in the mode it started in.
            let manual = ChatMode::Manual.agents(&option, start.as_ref());
            follows |= chat.is_some() && manual.is_some() && !asks;
            let default = entry.mode.clone().filter(|_| is_mode);
            // The mode this session started in, where it is or goes back to.
            let own =
                start.filter(|start| theirs && self::follows(&option) && option.offers(start));
            let value = by_chat
                .or(own.clone().filter(|_| set_before))
                .or_else(|| record.values.get(&option.id).cloned())
                .or(default.map(OptionValue::Text))
                .or(own)
                .or_else(|| option.current.clone());
            option_view(option, value)
        })
        .collect();
    let now = match level {
        AutoAllow::Chat => level_of(chat),
        level => level,
    };
    json!({
        "rev": record.rev,
        "options": options,
        "mode_follows": follows,
        // Also what it kept in a handover, so that a reset is offered.
        "chosen": !record.values.is_empty() || !record.picks.is_empty() || asks,
        "asks": !record.picks.is_empty() || asks,
        "asks_more": record.asks_more(chat),
        // A boolean, which an older ADE reads: true for a level that allows
        // any request alone, so it never shows that level as asking for each.
        "auto_allow": now != AutoAllow::Off,
        "auto_allow_level": level.to_json(),
    })
}

/// A chat's permission mode, as approval-gate has it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ChatMode {
    /// None of approval-gate's: for a chat that asks since a handover, whose
    /// former agent may have asked about more than `Manual` makes one ask.
    Strictest,
    Manual,
    Auto,
    Full,
}

impl ChatMode {
    /// The mode it gives an agent with Codex's modes that started in `start`:
    /// `workspace-write` asks the person before it leaves the workspace,
    /// `agent` asks a second model. It only ever makes an agent ask more, so
    /// it takes the place of a start mode known to ask less and of no other,
    /// such as `read-only` or a permission profile of the person's.
    pub(crate) fn agents(
        self,
        option: &AgentOption,
        start: Option<&OptionValue>,
    ) -> Option<OptionValue> {
        let looser = ["agent-full-access", "agent", "workspace-write"];
        let read_only = option.offers(&OptionValue::Text("read-only".into()));
        let (mode, looser) = match self {
            ChatMode::Strictest if read_only => ("read-only", &looser[..]),
            ChatMode::Strictest | ChatMode::Manual => ("workspace-write", &looser[..2]),
            ChatMode::Auto => ("agent", &looser[..1]),
            ChatMode::Full => return None,
        };
        let mode = OptionValue::Text(mode.into());
        let replaces = start.is_none_or(|start| {
            *start == mode || matches!(start, OptionValue::Text(s) if looser.contains(&s.as_str()))
        });
        (follows(option) && replaces).then_some(mode)
    }
}

/// True for an agent with Codex's modes, which the chat's permission mode sets.
pub(crate) fn follows(option: &AgentOption) -> bool {
    let offers = |mode: &str| option.offers(&OptionValue::Text(mode.into()));
    offers("workspace-write") && offers("agent")
}

/// True when the agent's mode is one the chat's permission mode sets.
pub(crate) fn mode_follows(cache: &AgentCache) -> bool {
    let mode = cache.mode_id();
    let options = cache.chat_options();
    (options.iter()).any(|o| Some(&o.id) == mode.as_ref() && follows(o))
}

/// The chat's permission mode; none without a chat or without approval-gate.
/// A gate that is there and gives no clear answer counts as `Manual`.
async fn chat_mode(host: &dyn Host, session_id: &str) -> Option<ChatMode> {
    if session_id.is_empty() {
        return None;
    }
    let payload = json!({"session_id": session_id});
    let call = host.call(CHAT_MODE_FN, payload, CHAT_MODE_TIMEOUT_MS);
    let limit = std::time::Duration::from_millis(CHAT_MODE_TIMEOUT_MS);
    match tokio::time::timeout(limit, call).await {
        Ok(Ok(answer)) => Some(
            match answer.pointer("/settings/mode").and_then(Value::as_str) {
                Some("full") => ChatMode::Full,
                Some("auto") => ChatMode::Auto,
                _ => ChatMode::Manual,
            },
        ),
        Ok(Err(error)) if error.starts_with("remote error (function_not_found)") => None,
        Ok(Err(error)) => {
            tracing::warn!(%session_id, %error, "could not read the chat's permission mode, so it counts as manual");
            Some(ChatMode::Manual)
        }
        Err(_) => {
            tracing::warn!(%session_id, "the chat's permission mode did not come in time, so it counts as manual");
            Some(ChatMode::Manual)
        }
    }
}

/// What a turn gave an agent with Codex's modes, and why.
pub(crate) struct ModeRule {
    pub(crate) option: AgentOption,
    /// The mode the agent's session started in.
    pub(crate) start: Option<OptionValue>,
    pub(crate) chat: Option<ChatMode>,
}

impl ModeRule {
    /// True when a chat on `now` would have the agent in another mode.
    pub(crate) fn moved(&self, now: Option<ChatMode>) -> bool {
        let given = |chat: Option<ChatMode>| {
            let by_chat = chat.and_then(|chat| chat.agents(&self.option, self.start.as_ref()));
            by_chat.or_else(|| self.start.clone())
        };
        given(self.chat) != given(now)
    }
}

/// What a permission request gets with no card in a chat on `mode`, where
/// that decides: `auto` asks too, as its allowlist names iii functions, not
/// what an agent does itself.
fn level_of(mode: Option<ChatMode>) -> AutoAllow {
    match mode {
        Some(ChatMode::Full) => AutoAllow::All,
        _ => AutoAllow::Off,
    }
}

/// Tells `view` to `on-changed`, for the windows that observe it.
async fn tell(host: &dyn Host, entry: &AgentEntry, session_id: &str, view: &Value) {
    let mut payload = view.clone();
    payload["session_id"] = json!(session_id);
    let id = format!("{}::harness::options::on-changed", entry.harness_id());
    host.emit(&id, payload).await;
}

/// Refuses a value `option` does not offer.
fn check(agent: &str, option: &AgentOption, value: &OptionValue) -> Result<(), String> {
    match &option.kind {
        _ if option.offers(value) => Ok(()),
        Kind::Boolean => Err(format!(
            "{agent}'s {} is on or off: send true or false.",
            option.name
        )),
        Kind::Select(_) => Err(format!(
            "{agent}'s {} has no value {}. It offers: {}.",
            option.name,
            json!(value),
            option.offered().join(", ")
        )),
    }
}

impl Manager {
    pub async fn options_get(&self, key: &str, req: OptionsGet) -> Result<Value, String> {
        let (entry, cache) = self.snapshot(key)?;
        let record = match req.session_id.filter(|id| !id.is_empty()) {
            Some(session_id) => {
                self.settle_options(&session_id).await;
                self.load_options(&session_id).await?;
                self.chat_record(&session_id, key)
            }
            None => ChatRecord::default(),
        };
        if !record.session_id.is_empty() {
            let mut shown = lock(&self.records.shown);
            shown.insert(record.session_id.clone(), key.to_string());
        }
        Ok(self.view_now(&entry, cache.as_ref(), &record).await)
    }

    /// Answers once the pick is stored. Needs neither the agent nor the session.
    pub async fn options_set(&self, key: &str, req: OptionsSet) -> Result<Value, String> {
        let (entry, cache) = self.snapshot(key)?;
        let options = cache.as_ref().map(AgentCache::chat_options);
        let option = options
            .iter()
            .flatten()
            .find(|o| o.id == req.id)
            .ok_or_else(|| format!("{} has no option \"{}\".", entry.name, req.id))?;
        check(&entry.name, option, &req.value)?;
        let mode = cache.as_ref().and_then(AgentCache::mode_id);
        let record = self
            .write_options(key, &req.session_id, |record| {
                record.values.insert(req.id.clone(), req.value.clone());
                record.waiting.insert(req.id.clone());
                if option.permission {
                    record.picks.insert(req.id.clone());
                    // The person's own word on what this agent asks about.
                    record.asks &= mode.as_ref().is_some_and(|mode| *mode != req.id);
                    record.asks_on_full &= record.asks;
                }
            })
            .await?;
        Ok(self.changed(&entry, cache.as_ref(), &record).await)
    }

    /// Back to the settings' defaults: `auto_allow` decides again. The row
    /// stays, so `rev` goes on; a dropped value waits for the next turn as a pick does.
    pub async fn options_reset(&self, key: &str, req: OptionsReset) -> Result<Value, String> {
        let (entry, cache) = self.snapshot(key)?;
        let record = self
            .write_options(key, &req.session_id, |record| {
                let dropped = std::mem::take(&mut record.values);
                record.waiting.extend(dropped.into_keys());
                record.picks.clear();
                record.asks = false;
                record.asks_on_full = false;
            })
            .await?;
        Ok(self.changed(&entry, cache.as_ref(), &record).await)
    }

    /// The level a request of this chat is judged by, never `Chat`. The mode
    /// is read per request, so a change reaches the next one.
    pub(crate) async fn level_now(&self, session_id: &str, key: &str) -> AutoAllow {
        let level = match self.allows_alone(session_id, key) {
            AutoAllow::Chat => level_of(chat_mode(self.host().as_ref(), session_id).await),
            set => return set,
        };
        // A pick or a setting that came during the read wins over it.
        match self.allows_alone(session_id, key) {
            AutoAllow::Chat => level,
            changed => changed,
        }
    }

    /// A handover can set the agent's mode even when every request gets a card.
    pub(crate) async fn deciding_mode(&self, session_id: &str, key: &str) -> Option<ChatMode> {
        let record = self.chat_record(session_id, key);
        if record.follow_chat_mode {
            chat_mode(self.host().as_ref(), session_id).await
        } else {
            None
        }
    }

    /// The level this chat follows: the settings', or one that asks once a
    /// mode was picked in it or in the agent it came from.
    pub(crate) fn allows_alone(&self, session_id: &str, key: &str) -> AutoAllow {
        let record = self.chat_record(session_id, key);
        match record.picks.is_empty() {
            true => record.setting(self.auto_allow()),
            false => AutoAllow::Off,
        }
    }

    /// A turn applied `read`: a change it read no longer waits, unless
    /// another came since.
    pub(crate) async fn options_applied(&self, session_id: &str, key: &str, read: &ChatRecord) {
        let taken = |values: &BTreeMap<String, OptionValue>, id: &String| {
            read.waiting.contains(id) && values.get(id) == read.values.get(id)
        };
        let record = self.chat_record(session_id, key);
        if !record.waiting.iter().any(|id| taken(&record.values, id)) {
            return;
        }
        let written = self.write_options(key, session_id, |record| {
            record.waiting.retain(|id| !taken(&record.values, id));
        });
        if let Err(error) = written.await {
            tracing::warn!(%session_id, %error, "could not store that the agent took a pick");
        }
    }

    /// What the agent changed by itself between the two lists goes to the record.
    pub(crate) async fn options_reported(
        self: &Arc<Self>,
        session_id: &str,
        key: &str,
        before: &[AgentOption],
        after: &[AgentOption],
    ) {
        let moved = after.iter().filter_map(|option| {
            let was = before.iter().find(|o| o.id == option.id)?;
            let now = option
                .current
                .clone()
                .filter(|now| was.current.as_ref() != Some(now))?;
            Some((option.id.clone(), now))
        });
        let moved: Vec<(String, OptionValue)> = moved.collect();
        if moved.is_empty() {
            return;
        }
        let Ok((entry, cache)) = self.snapshot(key) else {
            return;
        };
        let mode = cache.as_ref().and_then(AgentCache::mode_id);
        let set_by_worker = entry.mode.clone().map(OptionValue::Text);
        // A pick the session has not taken yet stays; the entry's own mode in
        // a chat with no value for it was the worker's doing.
        let keeps = |record: &ChatRecord, id: &String, now: &OptionValue| {
            let worker = !record.values.contains_key(id)
                && Some(id) == mode.as_ref()
                && Some(now) == set_by_worker.as_ref();
            record.values.get(id) != Some(now) && !record.waiting.contains(id) && !worker
        };
        let record = self.chat_record(session_id, key);
        if !moved.iter().any(|(id, now)| keeps(&record, id, now)) {
            return;
        }
        let written = self.write_options(key, session_id, |record| {
            let kept: Vec<_> = (moved.into_iter())
                .filter(|(id, now)| keeps(record, id, now))
                .collect();
            record.values.extend(kept);
        });
        match written.await {
            Ok(record) => {
                self.tell_later(entry, cache, record);
            }
            Err(error) => {
                tracing::warn!(%session_id, %error, "could not store an option the agent changed");
            }
        }
    }

    /// From memory; empty for a chat with none or with another agent's, but
    /// for its `rev`, so a window never sees `rev` go back, and what a
    /// handover left: that the chat asks, and that its mode decides.
    pub(crate) fn chat_record(&self, session_id: &str, key: &str) -> ChatRecord {
        let chats = lock(&self.records.chats);
        match chats.get(session_id) {
            Some(record) if record.agent == key => record.clone(),
            stored => ChatRecord {
                session_id: session_id.to_string(),
                agent: key.to_string(),
                rev: stored.map_or(0, |r| r.rev),
                asks: stored.is_some_and(ChatRecord::hands_on),
                follow_chat_mode: stored.is_some_and(|r| r.follow_chat_mode),
                ..ChatRecord::default()
            },
        }
    }

    /// The chat came here by a handover: from now on its permission mode
    /// decides in it, also after a restart.
    pub(crate) async fn follow_chat_mode(
        self: &Arc<Self>,
        session_id: &str,
        key: &str,
    ) -> Result<(), String> {
        self.load_options(session_id).await?;
        if self.chat_record(session_id, key).follow_chat_mode {
            return Ok(());
        }
        let follow = |record: &mut ChatRecord| record.follow_chat_mode = true;
        let record = self.write_options(key, session_id, follow).await?;
        let (entry, cache) = self.snapshot(key)?;
        self.tell_later(entry, cache, record);
        Ok(())
    }

    /// Whether something picked in the chat is stricter than its permission
    /// mode, for the harness that hands it over.
    pub(crate) async fn asks_more(&self, session_id: &str, key: &str) -> bool {
        let record = self.chat_record(session_id, key);
        // Only there the chat's mode makes a difference.
        let chat = match record.follow_chat_mode && record.picks.is_empty() && record.asks {
            true => chat_mode(self.host().as_ref(), session_id).await,
            false => None,
        };
        record.asks_more(chat)
    }

    /// The `rev` of the chat's record, 0 for a chat with none.
    pub(crate) async fn options_rev(&self, session_id: &str) -> Result<u64, String> {
        self.load_options(session_id).await?;
        Ok(lock(&self.records.chats)
            .get(session_id)
            .map_or(0, |r| r.rev))
    }

    /// The chat's write lock, held until the guard drops.
    async fn writing(&self, session_id: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let writes = lock(&self.records.writes)
            .entry(session_id.to_string())
            .or_default()
            .clone();
        writes.lock_owned().await
    }

    /// The `rev` of the chat's next write, from that of its record: above
    /// every one tried. A try to put a refused write back may arrive late,
    /// and swaps a record equal to the refused one: no later write is that.
    fn next_rev(&self, session_id: &str, rev: u64) -> u64 {
        let mut tried = lock(&self.records.tried);
        let next = tried.get(session_id).map_or(rev, |t| rev.max(*t)) + 1;
        tried.insert(session_id.to_string(), next);
        next
    }

    /// Empties the chat's record, if it has one, and tells the windows of
    /// the agent it belongs to; `rev` goes on, and what a handover left stays.
    /// Leaves what the chat picked since the release began: a record no longer
    /// at `rev`, or one of a chat that runs in another harness than that of
    /// `key` by now.
    pub(crate) async fn release_options(
        self: &Arc<Self>,
        session_id: &str,
        key: &str,
        rev: u64,
    ) -> Result<(), String> {
        let record = {
            let _write = self.writing(session_id).await;
            self.load_options(session_id).await?;
            let stored = lock(&self.records.chats).get(session_id).cloned();
            // A chat with none has the empty record `load_options` keeps, with no agent.
            let Some(stored) = stored.filter(|r| !r.agent.is_empty()) else {
                return Ok(());
            };
            if stored.rev != rev {
                return Ok(());
            }
            // The agent session has ended, so not knowing does not refuse
            // the release: then only another agent's record can be what the
            // chat picked in its next harness, and is left.
            let elsewhere = self.runs_elsewhere(key, session_id).await;
            if elsewhere.unwrap_or(stored.agent != key) {
                return Ok(());
            }
            let record = ChatRecord {
                session_id: session_id.to_string(),
                asks: stored.hands_on(),
                asks_on_full: stored.asks_on_full || stored.picks_ask(),
                follow_chat_mode: stored.follow_chat_mode,
                agent: stored.agent,
                rev: self.next_rev(session_id, stored.rev),
                ..ChatRecord::default()
            };
            self.store_held(&record).await?;
            record
        };
        // An agent no longer configured has no window to tell.
        if let Ok((entry, cache)) = self.snapshot(&record.agent) {
            self.tell_later(entry, cache, record);
        }
        Ok(())
    }

    /// Puts back, now that the chat is used again, a refused change that
    /// could not be put back when it was refused.
    pub(crate) async fn settle_options(&self, session_id: &str) {
        if !lock(&self.records.unsettled).contains_key(session_id) {
            return;
        }
        let _write = self.writing(session_id).await;
        // None once a change stored since replaced what was there.
        let Some(refused) = lock(&self.records.unsettled).get(session_id).cloned() else {
            return;
        };
        // One try each: this runs each time the chat is read or takes a turn.
        // The first to fail ends it, the rest wait: every chat's writes wait
        // behind this, and the state worker that failed one is away.
        let host = self.host();
        let mut left = Vec::new();
        let mut rest = refused.into_iter();
        for (refused, before) in rest.by_ref() {
            let back = private_restore_once(host.as_ref(), SCOPE, session_id, &refused, &before);
            if let Err(error) = back.await {
                tracing::warn!(%session_id, %error, "could not put a chat's options back yet");
                left.push((refused, before));
                break;
            }
        }
        left.extend(rest);
        let mut pending = lock(&self.records.unsettled);
        match left.is_empty() {
            true => drop(pending.remove(session_id)),
            false => drop(pending.insert(session_id.to_string(), left)),
        }
    }

    /// Reads the stored record into memory, once per session.
    pub(crate) async fn load_options(&self, session_id: &str) -> Result<(), String> {
        if lock(&self.records.chats).contains_key(session_id) {
            return Ok(());
        }
        let stored = private_get(self.host().as_ref(), SCOPE, session_id).await?;
        let record = stored.and_then(|value| {
            serde_json::from_value(value)
                .inspect_err(|error| {
                    tracing::warn!(%session_id, %error, "ignoring an unreadable options record");
                })
                .ok()
        });
        (lock(&self.records.chats).entry(session_id.to_string()))
            .or_insert_with(|| record.unwrap_or_default());
        Ok(())
    }

    /// True when the chat runs in a harness other than this agent's. A
    /// draft has none yet.
    pub(crate) async fn runs_elsewhere(&self, key: &str, session_id: &str) -> Result<bool, String> {
        let payload = json!({"session_id": session_id});
        let chat = self.host().call("session::get", payload, 10_000).await;
        let chat =
            chat.map_err(|e| format!("Could not read which harness this chat runs in: {e}"))?;
        let harness = chat["meta"]["harness"].as_str().unwrap_or_default();
        Ok(!harness.is_empty() && harness != format!("{HARNESS_PREFIX}{key}"))
    }

    /// Drops the chat's value of the option `id`, unless a person picked it.
    pub(crate) async fn forget_unpicked(&self, session_id: &str, key: &str, id: &str) {
        let written = self.write_options(key, session_id, |record| {
            if !record.picks.contains(id) {
                record.values.remove(id);
            }
        });
        if let Err(error) = written.await {
            tracing::warn!(%session_id, %error, "could not drop an option value nobody picked");
        }
    }

    /// Applies `f` to the chat's record, a new one when it has none or
    /// another agent's, and stores it: state first, then memory.
    async fn write_options(
        &self,
        key: &str,
        session_id: &str,
        f: impl FnOnce(&mut ChatRecord),
    ) -> Result<ChatRecord, String> {
        if session_id.is_empty() {
            return Err("The session_id is empty.".into());
        }
        let _write = self.writing(session_id).await;
        self.load_options(session_id).await?;
        // A late write of the chat's former agent must not drop the picks
        // that make the chat ask, nor wait there for the chat to come back.
        if self.runs_elsewhere(key, session_id).await? {
            return Err(MOVED.into());
        }
        // `rev` grows across agents too, so a window never takes the new
        // record for an old one.
        let mut record = self.chat_record(session_id, key);
        record.rev = self.next_rev(session_id, record.rev);
        f(&mut record);
        self.store_held(&record).await?;
        Ok(record)
    }

    /// State first, then memory. The caller holds the chat's write lock.
    async fn store_held(&self, record: &ChatRecord) -> Result<(), String> {
        let value = serde_json::to_value(record).map_err(|e| e.to_string())?;
        let (host, id) = (self.host(), &record.session_id);
        let Err(e) = private_set(host.as_ref(), SCOPE, id, value.clone()).await else {
            lock(&self.records.chats).insert(id.clone(), record.clone());
            lock(&self.records.unsettled).remove(id);
            return Ok(());
        };
        // The state worker changed the record and only could not store it on
        // disk: what the chat had goes back, or a restart brings the change
        // this refuses.
        let before = lock(&self.records.chats).get(id).cloned();
        let before = ChatRecord {
            session_id: id.clone(),
            ..before.unwrap_or_default()
        };
        let before = serde_json::to_value(before).map_err(|e| e.to_string())?;
        // The state worker swapped it for sure: put back now. With any other
        // error, an answer that never came, that is unknown: it is looked at
        // when the chat is next used.
        let back = match e.contains("FLUSH_ERROR") || e.contains(NOT_DURABLE) {
            true => private_restore(host.as_ref(), SCOPE, id, &value, &before).await,
            false => Err(e.clone()),
        };
        if let Err(error) = back {
            tracing::warn!(session_id = %id, %error, "a chat's stored options may not be as before; put back when the chat is next used");
            // Beside the earlier ones: the state worker may hold any of them.
            let mut pending = lock(&self.records.unsettled);
            let refused = pending.entry(id.clone()).or_default();
            let entry = (value, before);
            if !refused.contains(&entry) {
                refused.push(entry);
            }
        }
        Err(format!("Could not save the chat's options: {e}"))
    }

    /// The view of `record`, also told to `on-changed` for the windows that observe it.
    async fn changed(
        &self,
        entry: &AgentEntry,
        cache: Option<&AgentCache>,
        record: &ChatRecord,
    ) -> Value {
        let view = self.view_now(entry, cache, record).await;
        let host = self.host().clone();
        let (entry, session_id, told) = (entry.clone(), record.session_id.clone(), view.clone());
        tokio::spawn(async move { tell(host.as_ref(), &entry, &session_id, &told).await });
        view
    }

    /// As `changed`, for a caller that must not wait for the chat's mode.
    fn tell_later(
        self: &Arc<Self>,
        entry: AgentEntry,
        cache: Option<AgentCache>,
        record: ChatRecord,
    ) {
        let manager = self.clone();
        tokio::spawn(async move {
            let view = manager.view_now(&entry, cache.as_ref(), &record).await;
            tell(manager.host().as_ref(), &entry, &record.session_id, &view).await;
        });
    }

    /// The view of `record` with the settings' level and what that is now in
    /// its chat. Read again when the setting changed meanwhile, so an older
    /// view never follows the one that tells the change.
    async fn view_now(
        &self,
        entry: &AgentEntry,
        cache: Option<&AgentCache>,
        record: &ChatRecord,
    ) -> Value {
        loop {
            let setting = self.auto_allow();
            let chat = if record.follow_chat_mode || record.setting(setting) == AutoAllow::Chat {
                chat_mode(self.host().as_ref(), &record.session_id).await
            } else {
                None
            };
            let row = if record.follow_chat_mode || record.asks {
                load_row(self.host().as_ref(), &record.session_id)
                    .await
                    .ok()
                    .flatten()
            } else {
                None
            };
            let row = row.filter(|row| row.agent == entry.key);
            if self.auto_allow() == setting {
                return view(entry, cache, record, setting, chat, row.as_ref());
            }
        }
    }

    /// The settings' `auto_allow` changed: tells it to the windows of every
    /// chat whose view was read, which else show the old one.
    pub(crate) fn tell_level(self: &Arc<Self>) {
        let shown = lock(&self.records.shown).clone();
        for (session_id, key) in shown {
            if let Ok((entry, cache)) = self.snapshot(&key) {
                self.tell_later(entry, cache, self.chat_record(&session_id, &key));
            }
        }
    }
}
