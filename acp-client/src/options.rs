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
use crate::gateway::profile;
use crate::habits::{Habits, Modes};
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

/// The id a model's list has a fast mode under, whatever the agent calls its own.
pub(crate) const FAST_MODE: &str = "fastMode";

impl AgentOption {
    /// The value a fast mode has when it is `on` or off; None for an option
    /// that is none. An agent may list it as `on` and `off` (Codex's adapter
    /// does on ACP version 1).
    pub(crate) fn fast(&self, on: bool) -> Option<OptionValue> {
        let letters = self.id.chars().filter(char::is_ascii_alphanumeric);
        let name = letters.collect::<String>().to_ascii_lowercase();
        if !["fast", "fastmode"].contains(&name.as_str()) {
            return None;
        }
        match &self.kind {
            Kind::Boolean => Some(OptionValue::Bool(on)),
            Kind::Select(choices) => {
                let word = OptionValue::Text(if on { "on" } else { "off" }.to_string());
                let both = ["on", "off"].map(|word| choices.iter().any(|c| c.value == word));
                (choices.len() == 2 && both == [true, true]).then_some(word)
            }
        }
    }

    /// Whether `value` says that the fast mode is on; None for anything else.
    pub(crate) fn is_fast(&self, value: &OptionValue) -> Option<bool> {
        [true, false]
            .into_iter()
            .find(|on| self.fast(*on).as_ref() == Some(value))
    }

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
    /// The last `model_options` a turn brought, to tell what is new in the next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent: Option<BTreeMap<String, OptionValue>>,
    /// The effort an older client named since, with no list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named_since: Option<String>,
    /// Of those, the ones not taken: options its model lacks.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub ignored: BTreeSet<String>,
    /// The model that lacked the effort in `ignored`: another one that does is
    /// told and set anew.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_gone_in: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OptionsGet {
    /// The chat's session id; without it, the settings' defaults.
    pub session_id: Option<String>,
    /// The model whose options are meant, as its `option_descriptors` has them:
    /// the one picked for the next message. Without it, those of the agent's
    /// last list, which can be another chat's.
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OptionsSet {
    pub session_id: String,
    /// The id of an option the view lists.
    pub id: String,
    /// One of the option's values; true or false for a switch.
    pub value: OptionValue,
    /// The model whose options are meant, as its `option_descriptors` has them:
    /// the one picked for the next message. Without it, those of the agent's
    /// last list, which can be another chat's.
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OptionsReset {
    pub session_id: String,
    /// The model whose options are meant, as its `option_descriptors` has them:
    /// the one picked for the next message. Without it, those of the agent's
    /// last list, which can be another chat's.
    #[serde(default)]
    pub model: Option<String>,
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
    if option.fast(true).is_some() {
        // The same option in the model's list, for a client that shows both.
        let on = value.and_then(|value| option.is_fast(&value));
        row["model_option"] = json!({"id": FAST_MODE, "value": on});
    }
    if let Some(description) = option.description {
        row["description"] = json!(description);
    }
    if let Kind::Select(choices) = option.kind {
        row["type"] = json!("select");
        row["values"] = json!(choices);
    }
    row
}

/// The options a chat has in `model`, at what each is there where nobody picked
/// it, as far as that is known; without a model, those of the agent's last list.
fn options_in(modes: &Modes, cache: Option<&AgentCache>, model: Option<&str>) -> Vec<AgentOption> {
    let Some(cache) = cache else {
        return Vec::new();
    };
    let Some(model) = model else {
        return modes.told(cache.chat_options());
    };
    let mut options = cache.in_model(model).chat_options();
    for option in &mut options {
        option.current = match modes.only_in_chat(option) {
            true => cache.reset_value(model, &option.id, true),
            false => cache.default_of(model, &option.id),
        };
    }
    modes.told(options)
}

/// What the options functions answer and `on-changed` carries: the
/// options with the chat's values, else the defaults. `setting` is the
/// settings' level, `chat` the chat's permission mode, where that decides, and
/// `row` its agent session.
fn view(
    entry: &AgentEntry,
    cache: Option<&AgentCache>,
    model: Option<&str>,
    record: &ChatRecord,
    setting: AutoAllow,
    chat: Option<ChatMode>,
    row: Option<&SessionRow>,
) -> Value {
    let modes = Modes::of(entry, cache);
    let options = options_in(modes, cache, model);
    let mode = cache.and_then(AgentCache::mode_id);
    let ruled = cache.and_then(|cache| modes.id(cache));
    let asking = profile::Kind::asking(entry);
    let mut follows = false;
    let options: Vec<Value> = (options.into_iter())
        .map(|option| {
            let is_mode = Some(&option.id) == mode.as_ref();
            let theirs = Some(&option.id) == ruled.as_ref()
                && (!is_mode || entry.mode.is_none())
                && !record.picks.contains(&option.id);
            let set_before = row.is_some_and(|row| row.mode_by_chat);
            let start = row.and_then(|row| row.start_mode.clone());
            let start = start
                .and_then(|start| modes.value(Some(&option), &start))
                .or_else(|| option.current.clone());
            let permission = session_mode(chat, setting, row);
            let chat = permission.filter(|_| theirs);
            let by_chat = chat.and_then(|chat| modes.given(chat, &option, start.as_ref()));
            // On `full` too, where the session is in the mode it started in.
            let manual = modes.given(ChatMode::Manual, &option, start.as_ref());
            follows |= chat.is_some() && manual.is_some();
            // One that takes its mode at its start, and none in a session.
            let habits = Habits::of(entry);
            let at_start = is_mode && !modes.fit(&option) && habits.mode_variable(entry).is_some();
            let saved = match &option.current {
                Some(OptionValue::Text(mode)) => Some(mode.as_str()),
                _ => None,
            };
            let begins = habits.chat_starts_in(chat.filter(|_| at_start), saved);
            follows |= chat.is_some() && at_start;
            let confirmed = asking
                .filter(|_| permission.is_some())
                .and_then(|ask| {
                    if ask.disable == Some(option.id.as_str()) {
                        Some(OptionValue::Bool(false))
                    } else if is_mode && theirs {
                        Some(OptionValue::Text(ask.mode.into()))
                    } else {
                        None
                    }
                })
                .filter(|value| option.offers(value));
            follows |= confirmed.is_some();
            let by_chat = confirmed
                .filter(|_| permission != Some(ChatMode::Full))
                .or(by_chat)
                .or(begins.map(|mode| OptionValue::Text(mode.into())));
            let default = entry.mode.clone().filter(|_| is_mode);
            // The mode this session started in, where it is or goes back to.
            let own = start.filter(|start| theirs && modes.fit(&option) && option.offers(start));
            let value = by_chat
                .or(own.clone().filter(|_| set_before))
                .or_else(|| record.values.get(&option.id).cloned())
                .or(default.map(OptionValue::Text))
                .or(own)
                .or_else(|| option.current.clone());
            option_view(option, value)
        })
        .collect();
    let now = match setting {
        AutoAllow::Chat => level_of(chat),
        AutoAllow::Unread => AutoAllow::Off,
        level => level,
    };
    let mut view = json!({
        "rev": record.rev,
        "options": options,
        "mode_follows": follows,
        "rules_follow": Habits::asks_by(entry).is_some()
            && setting_mode(chat, setting, row.is_some_and(|row| row.asks_from_start)).is_some(),
        "chosen": !record.values.is_empty() || !record.picks.is_empty(),
        "asks": !record.picks.is_empty(),
        // A boolean, which an older ADE reads: true for a level that allows
        // any request alone, so it never shows that level as asking for each.
        "auto_allow": now != AutoAllow::Off,
        "auto_allow_level": setting.to_json(),
    });
    if let Some(model) = model {
        view["model"] = json!(model);
    }
    view
}

/// A chat's permission mode, as approval-gate has it, the one that asks most
/// first.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub(crate) enum ChatMode {
    Manual,
    /// Manual in a session that keeps the mode it got for it before
    /// ([`SessionRow::asks_edits`]).
    ManualKept,
    Auto,
    Full,
}

async fn read_mode(
    host: &dyn Host,
    session_id: &str,
) -> Result<Result<Value, String>, tokio::time::error::Elapsed> {
    let payload = json!({"session_id": session_id});
    let call = host.call(CHAT_MODE_FN, payload, CHAT_MODE_TIMEOUT_MS);
    let limit = std::time::Duration::from_millis(CHAT_MODE_TIMEOUT_MS);
    tokio::time::timeout(limit, call).await
}

/// The chat's permission mode; none without a chat or without approval-gate.
/// A gate that is there and gives no clear answer counts as `Manual`.
async fn chat_mode(host: &dyn Host, session_id: &str) -> Option<ChatMode> {
    if session_id.is_empty() {
        return None;
    }
    match read_mode(host, session_id).await {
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

/// Whether a new chat's permission mode sets the agent's, or the rules it
/// starts with: what the view says as `mode_follows` and `rules_follow`, before
/// there is a session or a pick.
pub(crate) fn follows_new_chats(
    entry: &AgentEntry,
    cache: Option<&AgentCache>,
    setting: AutoAllow,
) -> bool {
    let Some(cache) = cache.filter(|_| setting.chat_sets_mode()) else {
        return false;
    };
    if Habits::asks_by(entry).is_some() {
        return true;
    }
    let modes = Modes::of(entry, [cache]);
    let ruled = modes.id(cache);
    if entry.mode.is_some() && ruled == cache.mode_id() {
        return false;
    }
    if let Some(ask) = profile::Kind::asking(entry) {
        return cache
            .mode()
            .is_some_and(|mode| mode.values.iter().any(|(value, _)| value == ask.mode));
    }
    let options = cache.chat_options();
    let ruled = options
        .iter()
        .find(|option| Some(&option.id) == ruled.as_ref());
    ruled.is_some_and(|option| {
        if !modes.fit(option) && Habits::of(entry).mode_variable(entry).is_some() {
            return true;
        }
        let start = option.current.as_ref();
        modes.given(ChatMode::Manual, option, start).is_some()
    })
}

/// The permission mode that sets the agent's: `chat`, or `Manual` when
/// approval-gate is gone and the chat's mode set the agent's before, whose
/// session may start again in a mode that asks nobody.
pub(crate) fn setting_mode(
    chat: Option<ChatMode>,
    setting: AutoAllow,
    set_before: bool,
) -> Option<ChatMode> {
    let chat = chat.or(set_before.then_some(ChatMode::Manual));
    chat.filter(|_| setting.chat_sets_mode())
}

/// `setting_mode` for the agent session of `row`.
pub(crate) fn session_mode(
    chat: Option<ChatMode>,
    setting: AutoAllow,
    row: Option<&SessionRow>,
) -> Option<ChatMode> {
    let set_before = row.is_some_and(|row| row.mode_by_chat);
    let keeps = set_before && row.is_some_and(|row| !row.asks_edits);
    match setting_mode(chat, setting, set_before)? {
        ChatMode::Manual if keeps => Some(ChatMode::ManualKept),
        mode => Some(mode),
    }
}

/// What a turn gave an agent whose mode the chat's sets, and why.
pub(crate) struct ModeRule {
    pub(crate) modes: &'static Modes,
    pub(crate) option: AgentOption,
    /// The mode the agent's session started in.
    pub(crate) start: Option<OptionValue>,
    pub(crate) chat: Option<ChatMode>,
}

impl ModeRule {
    /// True when a chat on `now` would have the agent in another mode.
    pub(crate) fn moved(&self, now: Option<ChatMode>) -> bool {
        let given = |chat: Option<ChatMode>| {
            let by_chat =
                chat.and_then(|chat| self.modes.given(chat, &self.option, self.start.as_ref()));
            by_chat.or_else(|| self.start.clone())
        };
        given(self.chat) != given(now)
    }

    /// True when a chat on `now` would have the agent in another mode, and one
    /// that asks more.
    pub(crate) fn tightened(&self, now: Option<ChatMode>) -> bool {
        let tighter = now.is_some_and(|now| self.chat.is_none_or(|was| now < was));
        tighter && self.moved(now)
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
pub(crate) fn check(agent: &str, option: &AgentOption, value: &OptionValue) -> Result<(), String> {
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
        let model = req.model.as_deref();
        Ok(self.view_now(&entry, cache.as_ref(), model, &record).await)
    }

    /// Answers once the pick is stored. Needs neither the agent nor the session.
    pub async fn options_set(&self, key: &str, req: OptionsSet) -> Result<Value, String> {
        let (entry, cache) = self.snapshot(key)?;
        let model = req.model.as_deref();
        let modes = Modes::of(&entry, cache.as_ref());
        let options = options_in(modes, cache.as_ref(), model);
        let option = (options.iter())
            .find(|o| o.id == req.id)
            .ok_or_else(|| format!("{} has no option \"{}\".", entry.name, req.id))?;
        check(&entry.name, option, &req.value)?;
        let record = self
            .write_options(key, &req.session_id, |record| {
                record.values.insert(req.id.clone(), req.value.clone());
                record.waiting.insert(req.id.clone());
                if option.permission {
                    record.picks.insert(req.id.clone());
                } else {
                    // Newer than what a turn's list said about it.
                    record.ignored.remove(&req.id);
                }
            })
            .await?;
        Ok(self.changed(&entry, cache.as_ref(), model, &record).await)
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
                record.ignored.clear();
                record.effort_gone_in = None;
            })
            .await?;
        let model = req.model.as_deref();
        Ok(self.changed(&entry, cache.as_ref(), model, &record).await)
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

    pub(crate) async fn fx_manual(&self, session_id: &str) -> bool {
        !session_id.is_empty()
            && matches!(read_mode(self.host().as_ref(),session_id).await,
            Ok(Ok(answer)) if answer.pointer("/settings/mode").and_then(Value::as_str)==Some("manual"))
    }

    /// The chat's permission mode where the settings leave the agent's to it.
    pub(crate) async fn deciding_mode(&self, session_id: &str) -> Option<ChatMode> {
        match self.auto_allow().chat_sets_mode() {
            true => chat_mode(self.host().as_ref(), session_id).await,
            false => None,
        }
    }

    /// The level this chat follows: the settings', or `Off` once a mode was
    /// picked in it.
    pub(crate) fn allows_alone(&self, session_id: &str, key: &str) -> AutoAllow {
        if self.chat_record(session_id, key).picks.is_empty() {
            self.auto_allow()
        } else {
            AutoAllow::Off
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
        // Where the chat's mode only says which one the agent may be in, a picked
        // one, or the entry's, stays when the agent leaves it: it is set again
        // before a message.
        let habits = Habits::of(&entry);
        let stays = |record: &ChatRecord, id: &String| {
            let option = after.iter().find(|option| option.id == *id);
            habits.keeps_its_mode()
                && Some(id) == mode.as_ref()
                && (record.picks.contains(id) || entry.mode.is_some())
                && !option.is_some_and(|option| habits.modes.fit(option))
        };
        // A pick the session has not taken yet stays; the entry's own mode in
        // a chat with no value for it was the worker's doing.
        let keeps = |record: &ChatRecord, id: &String, now: &OptionValue| {
            let worker = !record.values.contains_key(id)
                && Some(id) == mode.as_ref()
                && Some(now) == set_by_worker.as_ref();
            let known = record.values.get(id) == Some(now) || record.waiting.contains(id);
            !known && !worker && !stays(record, id)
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

    /// From memory; empty for a chat with none or with another agent's,
    /// whose `rev` it keeps so a window never sees `rev` go back.
    pub(crate) fn chat_record(&self, session_id: &str, key: &str) -> ChatRecord {
        let chats = lock(&self.records.chats);
        match chats.get(session_id) {
            Some(record) if record.agent == key => record.clone(),
            stored => ChatRecord {
                session_id: session_id.to_string(),
                agent: key.to_string(),
                rev: stored.map_or(0, |r| r.rev),
                ..ChatRecord::default()
            },
        }
    }

    /// The `rev` of the chat's record, 0 for a chat with none.
    pub(crate) async fn options_rev(&self, session_id: &str) -> Result<u64, String> {
        self.load_options(session_id).await?;
        Ok(lock(&self.records.chats)
            .get(session_id)
            .map_or(0, |r| r.rev))
    }

    /// A swap to null removes a key from the claimed scope.
    pub(crate) async fn forget_options(&self, session_id: &str) -> Result<(), String> {
        let write = self.writing(session_id).await;
        let host = self.host().as_ref();
        let deleted = match private_get(host, SCOPE, session_id).await {
            Ok(Some(_)) => private_set(host, SCOPE, session_id, Value::Null).await,
            Ok(None) => Ok(()),
            Err(error) => Err(error),
        };
        lock(&self.records.chats).remove(session_id);
        lock(&self.records.shown).remove(session_id);
        lock(&self.records.unsettled).remove(session_id);
        lock(&self.records.tried).remove(session_id);
        // Leave the lock in place if another writer is waiting for it.
        let mut writes = lock(&self.records.writes);
        if Arc::strong_count(tokio::sync::OwnedMutexGuard::mutex(&write)) == 2 {
            writes.remove(session_id);
        }
        deleted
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
    /// the agent it belongs to; `rev` goes on. Leaves what the chat picked
    /// since the release began: a record no longer at `rev`, or one of a
    /// chat that runs in another harness than that of `key` by now.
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
    pub(crate) async fn write_options(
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

    /// The view of `record` in `model`, for whoever changed it. The windows that
    /// observe `on-changed` are told the one of the agent's last list.
    async fn changed(
        &self,
        entry: &AgentEntry,
        cache: Option<&AgentCache>,
        model: Option<&str>,
        record: &ChatRecord,
    ) -> Value {
        let told = self.view_now(entry, cache, None, record);
        // At once: each may wait for the chat's mode.
        let (told, view) = match model {
            Some(_) => tokio::join!(told, self.view_now(entry, cache, model, record)),
            None => {
                let told = told.await;
                (told.clone(), told)
            }
        };
        let host = self.host().clone();
        let (entry, session_id) = (entry.clone(), record.session_id.clone());
        tokio::spawn(async move { tell(host.as_ref(), &entry, &session_id, &told).await });
        view
    }

    /// As `changed`, for a caller that must not wait for the chat's mode.
    pub(crate) fn tell_later(
        self: &Arc<Self>,
        entry: AgentEntry,
        cache: Option<AgentCache>,
        record: ChatRecord,
    ) {
        let manager = self.clone();
        tokio::spawn(async move {
            let view = manager
                .view_now(&entry, cache.as_ref(), None, &record)
                .await;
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
        model: Option<&str>,
        record: &ChatRecord,
    ) -> Value {
        loop {
            let setting = self.auto_allow();
            let chat = self.deciding_mode(&record.session_id).await;
            let row = match record.session_id.as_str() {
                "" => None,
                id => load_row(self.host().as_ref(), id).await.ok().flatten(),
            };
            let row = row.filter(|row| row.agent == entry.key);
            if self.auto_allow() == setting {
                return view(entry, cache, model, record, setting, chat, row.as_ref());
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
