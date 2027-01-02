//! Foreign turns over an isolated SDK transport, never a live engine. The
//! mock follows `send_delivery_tests.rs`, with an owning worker `acp-fake`.
use super::*;
use crate::config::WorkerConfig;
use crate::functions::send::handle;
use crate::functions::status::StatusRequest;
use crate::functions::stop::StopRequest;
use futures_util::{SinkExt, StreamExt};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Mutex;

/// What happens in the harness meanwhile.
type Meanwhile = Box<dyn FnOnce() + Send>;

#[derive(Default)]
pub(crate) struct Data {
    pub(crate) state: BTreeMap<(String, String), Value>,
    pub(crate) messages: BTreeMap<String, Vec<Value>>,
    pub(crate) calls: Vec<(String, Value)>,
    /// `session::get` answers null: the session does not exist.
    pub(crate) gone: bool,
    /// The stored `harness` `session::get` answers; unset, it is absent.
    pub(crate) harness: Value,
    /// The stored `harness` `session::ensure` answers; unset, `harness`.
    pub(crate) ensured_harness: Value,
    /// `acp-fake::harness::turn`, and the turn of a harness a test
    /// describes, answer the engine's error for a worker that is away.
    pub(crate) fail_turn: bool,
    /// The turn of a harness a test describes answers this, `Err` for an error
    /// of the worker's own.
    pub(crate) refuse_turn: Option<Result<Value, String>>,
    /// `session::get` answers an error.
    pub(crate) fail_session_get: bool,
    /// The ids `engine::functions::list` answers.
    pub(crate) registry: Vec<String>,
    /// The session is `working` (`session::get`, `session::list`).
    pub(crate) working: bool,
    /// The metadata `session::get` answers; unset, `{}`.
    pub(crate) metadata: Value,
    /// A compare-and-set of the foreign turn record answers an error.
    pub(crate) fail_record_swap: bool,
    /// Every read of a row of the scope, and every write, answers an error; so does
    /// a list of the chats that wait for their usage limit.
    pub(crate) fail_scope: Option<&'static str>,
    /// Writing a chat's wait for its usage limit fails.
    pub(crate) fail_limit_swap: bool,
    /// The next writes of a chat's wait answer an error, `true` after they wrote.
    pub(crate) limit_swap_errors: Vec<bool>,
    /// `session::append` answers an error.
    pub(crate) fail_append: bool,
    /// Nothing can be put on a queue.
    pub(crate) fail_enqueue: bool,
    /// The provider llm-router picks for any model; unset, it doesn't answer.
    pub(crate) picked_provider: Option<&'static str>,
    /// How the last look of the provider `openai` for its models went.
    pub(crate) discovery: Option<&'static str>,
    /// `session::messages` answers an error.
    pub(crate) fail_messages: bool,
    /// A state row written when `session::messages` answers: what changed
    /// while the transcript was read.
    pub(crate) during_messages: Option<((String, String), Value)>,
    /// Listing the ask store answers an error.
    pub(crate) fail_ask_list: bool,
    /// Listing the queued messages answers an error.
    pub(crate) fail_queue_list: bool,
    /// Describe answers by namespace, in place of the built-in ones.
    pub(crate) describe: BTreeMap<String, Value>,
    /// What `*::harness::release` answers; unset, `{"status":"released"}`.
    pub(crate) release: Value,
    pub(crate) fail_release: bool,
    /// What `*::harness::options::get` answers; unset, an agent that asks for
    /// no more than the chat's mode says; `"down"`, it fails.
    pub(crate) options_view: Value,
    /// What [`Self::approvals`] is once `*::harness::release` was called: the
    /// person changed it meanwhile. Unset, it stays.
    pub(crate) approvals_after_release: Value,
    /// `approval::set-mode` answers an error.
    pub(crate) fail_set_mode: bool,
    /// What `approval::get-settings` answers as `settings`: unset, there is no
    /// gate; `"down"`, it fails.
    pub(crate) approvals: Value,
    /// A confirmation held by the gate, scoped to the chat and target.
    pub(crate) move_answer: Value,
    /// What the gate holds when the harness takes the answer.
    pub(crate) at_take: Option<Value>,
    /// What it answers before that, one after the other: the person changed
    /// [`Self::approvals`] meanwhile.
    pub(crate) earlier_approvals: VecDeque<Value>,
    /// The approval gate's configured `rules`; unset, there is no gate;
    /// `"down"`, nobody answers.
    pub(crate) gate_rules: Value,
    /// The gate is not running; its configuration entry is there.
    pub(crate) gate_stopped: bool,
    /// The rows `session::list` answers for a `metadata.side_chat_of` filter.
    pub(crate) side_chats: Vec<Value>,
    /// The body of the directory's `default` system prompt; unset, it has none.
    pub(crate) stored_prompt: Option<&'static str>,
    /// What happens in the harness while the call named here is on its way.
    pub(crate) during: Option<(&'static str, Meanwhile)>,
    /// Removing iii's record of a chat's last turn answers an error.
    pub(crate) fail_turn_delete: bool,
    /// The row `router::models::get` answers; unset, there is no router.
    pub(crate) router_model: Value,
    /// What `approval::list-pending` answers as `pending`; unset, there is no
    /// gate.
    pub(crate) held_calls: Value,
    /// `approval::clear-grants` answers an error.
    pub(crate) fail_clear_grants: bool,
    /// `approval::clear-grants` ends them and answers an error.
    pub(crate) lose_clear_grants_answer: bool,
    /// A read or a removal of the chat's folder grants answers an error.
    pub(crate) fail_folder_reads: bool,
    pub(crate) fail_folder_purge: bool,
    /// The folder `shell::fs::stat` does not find; it finds every other one.
    pub(crate) missing_folder: Option<String>,
    /// The harness dies at the first call this names: it gets no answer.
    pub(crate) dies_at: Option<Death>,
    pub(crate) died: bool,
    /// Nobody registers `*::harness::release` any more.
    pub(crate) release_gone: bool,
    pub(crate) fail_set_harness: bool,
    /// `session::set-harness` stores the harness and answers an error.
    pub(crate) lose_set_harness_answer: bool,
    /// `session::set-harness` answers an error, and no session is read any
    /// more.
    pub(crate) lose_session_at_set_harness: bool,
    /// The rows `session::list` answers for a `metadata.parent_session_id` filter.
    pub(crate) children: Vec<Value>,
    /// What `tmux::accounts::list` answers: unset, it is not registered;
    /// `"down"`, it fails.
    pub(crate) tmux: Value,
    /// What `approval::get-settings` answers, by session id: unset, it is not registered; `"down"`, it
    /// fails; `"hang"`, no answer at all.
    pub(crate) gate: Value,
    /// What `provider::openai-codex::accounts::list` answers: unset, it is
    /// not registered; `"down"`, it fails.
    pub(crate) codex_owner: Value,
    /// What `*::harness::steer` answers: unset, `{"accepted":true}`;
    /// `"error"`, an error; `"hang"`, no answer at all.
    pub(crate) steer: Value,
    /// What a described harness's `*::harness::models` answers; unset, an
    /// error.
    pub(crate) models: Value,
    /// The metadata `session::ensure` answers; unset, `{}`.
    pub(crate) ensured_metadata: Value,
    /// Sessions kept apart: `session::create` stores the session it creates
    /// here (not in `harness`/`metadata`), and `session::get` and
    /// `session::ensure` answer one listed here with its own row.
    pub(crate) own_sessions: bool,
    pub(crate) sessions: BTreeMap<String, Value>,
    /// `session::patch-meta` merges its `set`/`unset` into the session's row
    /// in `sessions`, else into `metadata`; unset, it is not registered.
    pub(crate) patch_meta: bool,
    /// What `approval::evaluate` says of every call; unset, it is not
    /// registered.
    pub(crate) verdict: Value,
    /// A stop that comes during a call: answering the function named here
    /// fires the cancel of the turn named here first.
    pub(crate) stop_during: Option<(String, crate::locks::TurnCancels, String)>,
    /// The connected workers `engine::workers::info` knows, by name: the
    /// connection's id and the functions it registered. Empty, it knows any.
    pub(crate) workers: BTreeMap<String, (String, Vec<String>)>,
    /// What `secrets` keeps, and whether it fails to cut it.
    pub(crate) private: Option<&'static str>,
    pub(crate) fail_scrub: bool,
}

pub(crate) struct Death {
    pub(crate) at: fn(&str, &Value) -> bool,
    /// The call still did its work.
    pub(crate) after: bool,
}

const FOLDER_GRANTS: &str = crate::filesystem_grants::FILESYSTEM_GRANTS_SCOPE;
/// What the mock engine's `rpc` answers for a function nobody registers.
const NOT_FOUND: &str = "__not_found__";
/// What the mock engine's `rpc` answers for a path that is not there.
const NO_PATH: &str = "__no_path__";
/// What the mock engine's `rpc` answers for a configuration nobody stored.
const NO_ENTRY: &str = "__no_entry__";
/// What the mock engine's `rpc` answers to leave a call without a reply.
pub(crate) const NO_REPLY: &str = "__no_reply__";
impl Data {
    /// [`Self::rpc`], unless the harness dies at this call ([`Death`]).
    fn answer(&mut self, function: &str, p: &Value, action: &Value) -> Result<Value, String> {
        if let Some((_, happens)) = self.during.take_if(|(call, _)| *call == function) {
            happens();
        }
        let Some(death) = self.dies_at.take_if(|death| (death.at)(function, p)) else {
            return self.rpc(function, p, action);
        };
        self.died = true;
        if death.after {
            let _ = self.rpc(function, p, action);
        }
        Err(NO_REPLY.into())
    }
    fn get(&self, scope: &str, key: &str) -> Value {
        self.state
            .get(&(scope.into(), key.into()))
            .cloned()
            .unwrap_or(Value::Null)
    }
    fn rpc(&mut self, function: &str, p: &Value, action: &Value) -> Result<Value, String> {
        self.calls.push((function.into(), p.clone()));
        if let Some((during, cancels, turn)) = &self.stop_during
            && during == function
        {
            cancels.fire(turn);
        }
        if action["type"] == "enqueue" {
            if self.fail_enqueue {
                return Err("queue unavailable".into());
            }
            return Ok(json!({"message_receipt_id":"inert"}));
        }
        let scope = p["scope"].as_str().unwrap_or_default();
        let key = p["key"].as_str().unwrap_or_default();
        let session = p["session_id"].as_str().unwrap_or_default();
        match function {
            f if f
                .strip_suffix("::harness::describe")
                .is_some_and(|ns| self.describe.contains_key(ns)) =>
            {
                Ok(self.describe[f.strip_suffix("::harness::describe").unwrap()].clone())
            }
            f if f.ends_with("::harness::release") && self.release_gone => Err(NOT_FOUND.into()),
            f if f.ends_with("::harness::release") && self.fail_release => {
                Err("release crashed".into())
            }
            f if f.ends_with("::harness::release") => {
                if !self.approvals_after_release.is_null() {
                    self.approvals = self.approvals_after_release.take();
                }
                Ok(if self.release.is_null() {
                    json!({"status":"released"})
                } else {
                    self.release.clone()
                })
            }
            f if f.ends_with("::harness::options::get") && self.options_view == "down" => {
                Err("no answer in time".into())
            }
            f if f.ends_with("::harness::options::get") => Ok(if self.options_view.is_null() {
                json!({"asks": false, "auto_allow": true, "auto_allow_level": "chat"})
            } else {
                self.options_view.clone()
            }),
            "router::provider::list" if self.discovery.is_some() => Ok(json!({ "providers": [
                { "id": "openai", "discovery": { "outcome": self.discovery } } ] })),
            "router::models::get" if self.picked_provider.is_some() => Ok(json!({ "model": {
                "id": p["id"], "provider": self.picked_provider,
                "context_window": 1, "max_output_tokens": 1 } })),
            "session::set-harness" if self.fail_set_harness => Err("store unavailable".into()),
            "session::set-harness" => {
                self.fail_session_get |= self.lose_session_at_set_harness;
                self.harness = p["harness"].clone();
                if let Some(metadata) = self.metadata.as_object_mut() {
                    for key in p["unset"].as_array().into_iter().flatten() {
                        metadata.remove(key.as_str().unwrap_or_default());
                    }
                    metadata.extend(p["set"].as_object().cloned().unwrap_or_default());
                }
                if self.lose_set_harness_answer || self.lose_session_at_set_harness {
                    return Err("invocation timed out".into());
                }
                Ok(json!({"meta":{"session_id":session}}))
            }
            "session::list" if p["metadata"]["side_chat_of"].is_string() => {
                Ok(json!({"sessions": self.side_chats}))
            }
            "session::list" if p["metadata"]["parent_session_id"].is_string() => Ok(json!({
                "sessions": self
                    .children
                    .iter()
                    .filter(|c| c["metadata"]["parent_session_id"] == p["metadata"]["parent_session_id"])
                    .collect::<Vec<_>>()
            })),
            "acp-two::harness::describe" => Ok(
                json!({"id":"acp-two","name":"Two","worker":"two","state":"ready",
                "capabilities":{"switch_from":true,"switch_to":true},"follows_chat_mode":true}),
            ),
            "acp-two::harness::turn" => Ok(json!({"accepted":true})),
            "acp-two::harness::cancel" => Ok(json!({"cancelling":true})),
            "state::get" | "harness::state::get" if self.fail_scope == Some(scope) => {
                Err("state unavailable".into())
            }
            "state::list" | "harness::state::list"
                if self.fail_scope == Some(scope) && scope == crate::limit_wait::SCOPE =>
            {
                Err("state unavailable".into())
            }
            "state::get" if self.fail_folder_reads && scope == FOLDER_GRANTS => {
                Err("state unavailable".into())
            }
            "state::delete" if self.fail_turn_delete && scope == crate::state::TURN_SCOPE => {
                Err("state unavailable".into())
            }
            "state::delete" if self.fail_folder_purge && scope == FOLDER_GRANTS => {
                Err("state unavailable".into())
            }
            "state::get" | "harness::state::get" => Ok(self.get(scope, key)),
            // The state worker keeps a claimed scope from its public functions.
            "state::set" | "state::delete" if crate::state::is_binding_scope(scope) => Err(
                format!("RESERVED_SCOPE: `{scope}` is private worker bookkeeping"),
            ),
            "state::set" => {
                self.state
                    .insert((scope.into(), key.into()), p["value"].clone());
                Ok(json!({}))
            }
            "state::delete" => {
                self.state.remove(&(scope.into(), key.into()));
                Ok(json!({}))
            }
            "state::list" | "harness::state::list"
                if (self.fail_ask_list && scope == crate::ask_store::SCOPE)
                    || (self.fail_queue_list && scope == crate::state::QUEUE_SCOPE) =>
            {
                Err("state unavailable".into())
            }
            "state::list" | "harness::state::list" => Ok(json!(
                self.state
                    .iter()
                    .filter(|((s, _), _)| s == scope)
                    .map(|(_, v)| v)
                    .collect::<Vec<_>>()
            )),
            "state::list_keys" => Ok(json!({ "keys": self
                .state
                .keys()
                .filter(|(s, _)| s == scope)
                .map(|(_, key)| key)
                .collect::<Vec<_>>() })),
            "harness::state::compare-and-set"
                if self.fail_limit_swap && scope == crate::limit_wait::SCOPE =>
            {
                Err("state unavailable".into())
            }
            "harness::state::compare-and-set"
                if scope == crate::limit_wait::SCOPE && !self.limit_swap_errors.is_empty() =>
            {
                if self.limit_swap_errors.remove(0) {
                    self.state
                        .insert((scope.into(), key.into()), p["value"].clone());
                }
                Err("no answer in time".into())
            }
            "harness::state::compare-and-set"
                if (self.fail_record_swap && scope == SCOPE) || self.fail_scope == Some(scope) =>
            {
                Err("state unavailable".into())
            }
            "harness::state::compare-and-set" => {
                let old = self.get(scope, key);
                let swapped = old == p["expected"];
                if swapped {
                    self.state
                        .insert((scope.into(), key.into()), p["value"].clone());
                }
                Ok(json!({"swapped":swapped,"current":old}))
            }
            "session::get" if self.fail_session_get => Err("store unavailable".into()),
            "session::get" if self.gone => Ok(Value::Null),
            "session::get" if self.sessions.get(session).is_some_and(Value::is_null) => {
                Ok(Value::Null)
            }
            "session::get" if self.sessions.contains_key(session) => {
                Ok(json!({"meta": self.sessions[session]}))
            }
            "session::get" => {
                let status = if self.working { "working" } else { "idle" };
                let metadata = if self.metadata.is_null() {
                    json!({})
                } else {
                    self.metadata.clone()
                };
                Ok(
                    json!({"meta":{"session_id":session,"metadata":metadata,"harness":self.harness,"status":status}}),
                )
            }
            "session::list" if self.working => Ok(
                json!({"sessions":[{"session_id":"s1","status":"working","harness":self.harness}]}),
            ),
            "session::list" if p["roots"] == true => {
                Ok(json!({"sessions": self.sessions.values().collect::<Vec<_>>()}))
            }
            "session::list" => Ok(json!({"sessions":[]})),
            "session::ensure" if self.sessions.contains_key(session) => {
                Ok(json!({"created":false,"meta": self.sessions[session]}))
            }
            "session::ensure" => {
                let harness = if self.ensured_harness.is_null() {
                    &self.harness
                } else {
                    &self.ensured_harness
                };
                let metadata = if self.ensured_metadata.is_null() {
                    json!({})
                } else {
                    self.ensured_metadata.clone()
                };
                Ok(
                    json!({"created":false,"meta":{"session_id":session,"metadata":metadata,"harness":harness}}),
                )
            }
            "session::create" if self.own_sessions => {
                self.sessions.insert(
                    "s-new".into(),
                    json!({"session_id":"s-new","metadata":p["metadata"],"harness":p["harness"]}),
                );
                Ok(json!({"session_id":"s-new"}))
            }
            "session::create" => {
                // What it stores is what a later `session::get` answers.
                if !p["metadata"].is_null() {
                    self.metadata = p["metadata"].clone();
                }
                Ok(json!({"session_id":"s-new"}))
            }
            "session::patch-meta" if self.patch_meta => {
                let metadata = match self.sessions.get_mut(session) {
                    Some(row) => &mut row["metadata"],
                    None => &mut self.metadata,
                };
                if !metadata.is_object() {
                    *metadata = json!({});
                }
                let map = metadata.as_object_mut().unwrap();
                for key in p["unset"].as_array().into_iter().flatten() {
                    map.remove(key.as_str().unwrap_or_default());
                }
                for (key, value) in p["set"].as_object().into_iter().flatten() {
                    map.insert(key.clone(), value.clone());
                }
                Ok(json!({"meta":{"session_id":session,"metadata":metadata.clone()}}))
            }
            "session::set-meta" | "session::set-status" => Ok(json!({})),
            "session::messages" if self.fail_messages => Err("store unavailable".into()),
            "session::messages" => {
                if let Some((key, value)) = self.during_messages.take() {
                    self.state.insert(key, value);
                }
                let mut path = self.messages.get(session).cloned().unwrap_or_default();
                if let Some(after) = p["after_entry_id"].as_str() {
                    let at = path.iter().position(|e| e["entry_id"] == after);
                    path.drain(..=at.ok_or("session/invalid_cursor")?);
                }
                Ok(json!({ "messages": path }))
            }
            "session::messages-tail" => {
                let last = self
                    .messages
                    .get(session)
                    .and_then(|entries| entries.last());
                Ok(json!({"messages": last.into_iter().collect::<Vec<_>>(), "has_more": false}))
            }
            "session::get-message" if self.fail_messages => Err("store unavailable".into()),
            "session::get-message" => Ok(self
                .messages
                .get(session)
                .and_then(|entries| entries.iter().find(|e| e["entry_id"] == p["entry_id"]))
                .map_or(json!({"entry": null}), |entry| json!({ "entry": entry }))),
            "session::append" if self.fail_append => Err("store unavailable".into()),
            "secrets::form::scrub" if self.fail_scrub => Err("the vault is locked".into()),
            "secrets::form::scrub" => Ok(crate::private_form::tests::scrubbed(p, self.private)),
            "session::append" => {
                let id = p["entry_id"].as_str().ok_or("entry id missing")?;
                let entries = self.messages.entry(session.into()).or_default();
                if !entries.iter().any(|e| e["entry_id"] == id) {
                    let mut entry = json!({"entry_id":id,"message":p["message"],"custom":p["custom"],"origin":p["origin"]});
                    if !p["sender"].is_null() {
                        entry["sender"] = p["sender"].clone();
                    }
                    entries.push(entry);
                }
                Ok(json!({"entry_id":id}))
            }
            "approval::get-settings" if !self.earlier_approvals.is_empty() => {
                Ok(json!({"settings": self.earlier_approvals.pop_front(), "source": "stored"}))
            }
            "approval::get-settings" if self.gate == "hang" => Err(NO_REPLY.into()),
            // Its own read of the state worker finds nothing.
            "approval::get-settings" if self.gate == "down" => {
                Err("function_not_found: state::get".into())
            }
            "approval::get-settings" if !self.gate.is_null() => Ok(match &self.gate[session] {
                Value::Null => json!({"source":"defaults","settings":{
                    "mode": "manual", "mode_set_at": 0}}),
                settings => json!({"source":"stored","settings":settings}),
            }),
            // A gate a test gives only rules has a chat on Full.
            "approval::get-settings"
                if self.approvals.is_null() && self.gate_rules.is_array() && !self.gate_stopped =>
            {
                Ok(
                    json!({"settings": {"mode": "full", "always_allow": [], "approved_always": []},
                    "source": "defaults"}),
                )
            }
            "approval::get-settings" if self.approvals.is_null() => Err(NOT_FOUND.into()),
            "approval::get-settings" if self.approvals == "down" => Err("gate timed out".into()),
            "approval::get-settings" => Ok(json!({"settings": self.approvals, "source": "stored"})),
            "approval-gate::configuration-id" | "configuration::get"
                if self.gate_rules == "down" =>
            {
                Err("no answer in time".into())
            }
            "approval-gate::configuration-id" if self.gate_rules.is_null() || self.gate_stopped => {
                Err(NOT_FOUND.into())
            }
            "approval-gate::configuration-id" => Ok(json!({"id": "gate-1"})),
            "configuration::get" if self.gate_rules.is_null() => Err(NO_ENTRY.into()),
            "configuration::get"
                if p["id"]
                    == if self.gate_stopped {
                        "approval-gate"
                    } else {
                        "gate-1"
                    } =>
            {
                Ok(json!({"id": "gate-1", "value": {"rules": self.gate_rules}}))
            }
            "shell::fs::stat" if p["path"].as_str() == self.missing_folder.as_deref() => {
                Err(NO_PATH.into())
            }
            "shell::fs::stat" => Ok(json!({"name": "work", "is_dir": true})),
            "router::models::get" if !self.router_model.is_null() => {
                Ok(json!({"model": self.router_model}))
            }
            "approval::list-pending" if self.held_calls.is_null() => Err(NOT_FOUND.into()),
            "approval::list-pending" => Ok(json!({"pending": self.held_calls})),
            "approval::confirmed-move" => {
                let end = p["end"] == true;
                if end && let Some(answer) = self.at_take.take() {
                    self.move_answer = answer;
                }
                match self.move_answer.as_str() {
                    Some("missing") => return Err(NOT_FOUND.into()),
                    Some("hang") => return Err(NO_REPLY.into()),
                    Some("invalid") => return Ok(json!({"question_id": "q"})),
                    _ => {}
                }
                if self.move_answer["session_id"] != p["session_id"]
                    || self.move_answer["to"] != p["to"]
                {
                    return Ok(json!({}));
                }
                let answer = self.move_answer["answer"].clone();
                if end {
                    self.move_answer = Value::Null;
                }
                Ok(answer)
            }
            "approval::set-mode" if self.fail_set_mode => Err("gate stopped".into()),
            "approval::set-mode" if self.approvals.is_null() => Err(NOT_FOUND.into()),
            "approval::set-mode" => {
                self.move_answer = Value::Null;
                self.approvals["mode"] = p["mode"].clone();
                Ok(json!({"settings": self.approvals}))
            }
            "approval::clear-grants" if self.fail_clear_grants => Err("gate stopped".into()),
            "approval::clear-grants" => {
                self.move_answer = Value::Null;
                self.approvals["always_allow"] = json!([]);
                self.approvals["approved_always"] = json!([]);
                if self.lose_clear_grants_answer {
                    return Err("invocation timed out".into());
                }
                Ok(json!({"settings": self.approvals}))
            }
            "session::update-message" if self.fail_append => Err("store unavailable".into()),
            "session::update-message" => {
                let entries = self.messages.entry(session.into()).or_default();
                let entry = entries
                    .iter_mut()
                    .find(|e| e["entry_id"] == p["entry_id"] && e["message"].is_object())
                    .ok_or("no such message")?;
                entry["message"]["content"] = p["content"].clone();
                entry["message"]["details"] = p["details"].clone();
                Ok(json!({"updated":true,"revision":1}))
            }
            "acp-fake::harness::describe" => Ok(
                json!({"id":"acp-fake","name":"Fake","worker":"fake","state":"ready",
                "capabilities":{"switch_from":true,"switch_to":true},"follows_chat_mode":true}),
            ),
            "acp-fake::harness::turn" if self.fail_turn => Err("no agent here".into()),
            "acp-fake::harness::turn" => Ok(json!({"accepted":true})),
            "acp-fake::harness::cancel" => Ok(json!({"cancelling":true})),
            "acp-fake::harness::answer" => Ok(json!({"delivered":true})),
            "engine::workers::register" => Ok(json!({"success":true})),
            // A test that lists no workers has each by its name, with the turns
            // of its one harness.
            "engine::workers::info" => {
                let name = p["name"].as_str().unwrap_or_default();
                let (id, functions) = if self.workers.is_empty() {
                    let turn = format!("acp-{name}::harness::turn");
                    (format!("conn-{name}"), vec![turn])
                } else {
                    self.workers.get(name).cloned().ok_or("not_found")?
                };
                Ok(json!({
                    "worker": {"id": id, "name": name},
                    "functions": functions.iter().map(|f| json!({"function_id": f})).collect::<Vec<_>>()
                }))
            }
            "engine::functions::list" if self.stored_prompt.is_some() => Ok(json!({
                "functions": [{"function_id": "directory::system-prompts::get"}]
            })),
            "directory::system-prompts::list" if self.stored_prompt.is_some() => {
                Ok(json!({"prompts": [{"name": "default"}]}))
            }
            "directory::system-prompts::get" if self.stored_prompt.is_some() => {
                Ok(json!({"name": "default", "body": self.stored_prompt}))
            }
            "engine::functions::list" => Ok(json!({
                "functions": self.registry.iter().map(|id| json!({"function_id": id})).collect::<Vec<_>>()
            })),
            "state::claim-namespace" => Ok(json!({"claimed":true})),
            crate::events::ON_ASK_SETTLED_FN
            | crate::events::ON_TURN_STARTED_FN
            | crate::events::ON_TURN_COMPLETED_FN
            | crate::limit_wait::ON_CHANGED_FN
            | crate::child_report::SOURCE_ID => Ok(json!({})),
            "approval::evaluate" if !self.verdict.is_null() => {
                Ok(json!({"verdict": self.verdict, "reason": "a rule"}))
            }
            "tmux::accounts::list" if self.tmux.is_null() => Err("function_not_found".into()),
            "tmux::accounts::list" if self.tmux == "down" => Err("tmux timed out".into()),
            "tmux::accounts::list" => Ok(self.tmux.clone()),
            "provider::openai-codex::accounts::describe" if self.codex_owner.is_null() => {
                Err("function_not_found".into())
            }
            "provider::openai-codex::accounts::describe" => Ok(codex_owner_describe()),
            "provider::openai-codex::accounts::list" if self.codex_owner == "down" => {
                Err("the owner timed out".into())
            }
            "provider::openai-codex::accounts::list" => Ok(self.codex_owner.clone()),
            f if f.ends_with("::harness::steer") && self.steer == "hang" => Err(NO_REPLY.into()),
            f if f.ends_with("::harness::steer") && self.steer == "error" => {
                Err("steer crashed".into())
            }
            f if f.ends_with("::harness::steer") => Ok(if self.steer.is_null() {
                json!({"accepted":true})
            } else {
                self.steer.clone()
            }),
            f if f.ends_with("::harness::models") && !self.models.is_null() => {
                Ok(self.models.clone())
            }
            f if f
                .strip_suffix("::harness::cancel")
                .is_some_and(|ns| self.describe.contains_key(ns)) =>
            {
                Ok(json!({"cancelling":true}))
            }
            // A harness a test describes runs its turns.
            f if f
                .strip_suffix("::harness::turn")
                .is_some_and(|ns| self.describe.contains_key(ns)) =>
            {
                if self.fail_turn {
                    Err("no agent here".into())
                } else {
                    let refused = self.refuse_turn.clone();
                    refused.unwrap_or_else(|| Ok(json!({"accepted":true})))
                }
            }
            _ => Err(format!("unexpected isolated foreign-turn RPC {function}")),
        }
    }
}
pub(crate) struct Stack {
    pub(crate) deps: Deps,
    pub(crate) data: Arc<Mutex<Data>>,
    server: tokio::task::JoinHandle<()>,
}
impl Drop for Stack {
    fn drop(&mut self) {
        self.deps.iii.shutdown();
        self.server.abort();
    }
}
pub(crate) const SWITCH_REGISTRY: [&str; 11] = [
    "acp-fake::harness::describe",
    "acp-fake::harness::turn",
    "acp-fake::harness::cancel",
    "acp-fake::harness::release",
    "acp-fake::harness::options::get",
    "acp-two::harness::describe",
    "acp-two::harness::turn",
    "acp-two::harness::cancel",
    "acp-two::harness::release",
    "acp-two::harness::options::get",
    "session::set-harness",
];
impl Stack {
    pub(crate) async fn new() -> Self {
        Self::observed(json!([])).await
    }
    /// A stack with these observers of the pre-call hook.
    pub(crate) async fn with_hooks(observers: Value) -> Self {
        let stack = Self::observed(observers).await;
        let point = crate::hooks::HookPoint::PreCall;
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while stack.deps.hooks.bindings(point).is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the hooks observe the pre-call hook");
        stack
    }
    /// A stack whose engine runs approval-gate: `approval::gate` observes
    /// the pre-call hook (nothing invokes it here).
    pub(crate) async fn with_approval_gate() -> Self {
        Self::with_hooks(json!([{"id":"gate","target":crate::hooks::APPROVAL_GATE_ID}])).await
    }
    async fn observed(hooks: Value) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let data = Arc::new(Mutex::new(Data::default()));
        let shared = data.clone();
        let (ready, wait) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            socket.send(tokio_tungstenite::tungstenite::Message::Text(json!({"type":"workerregistered","worker_id":"ext-turn-offline","features":["observe.v1","observe.v2","local-dispatch.v1"]}).to_string().into())).await.unwrap();
            let _ = ready.send(());
            let mut revision = 0_u64;
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(text) = frame.to_text() else { continue };
                let Ok(request) = serde_json::from_str::<Value>(text) else {
                    continue;
                };
                let reply = if request["type"] == "registerfunction" {
                    revision += 1;
                    // Observed, engine-dispatched events, so their calls
                    // reach this mock.
                    let settled = request["id"] == crate::events::ON_ASK_SETTLED_FN
                        || request["id"] == crate::events::ON_TURN_STARTED_FN
                        || request["id"] == crate::events::ON_TURN_COMPLETED_FN
                        || request["id"] == crate::limit_wait::ON_CHANGED_FN
                        || request["id"] == crate::child_report::SOURCE_ID;
                    let hooked = request["id"] == crate::hooks::HookPoint::PreCall.function_id();
                    let observers = if settled {
                        json!([{"id":"settled","target":"test::settled"}])
                    } else if hooked {
                        hooks.clone()
                    } else {
                        json!([])
                    };
                    json!({"type":"functionregistered","id":request["id"],"namespace":"default","revision":revision,"local_dispatch":!settled,"observers":observers})
                } else if request["type"] == "invokefunction" {
                    let function = request["function_id"].as_str().unwrap();
                    let result = shared.lock().unwrap().answer(
                        function,
                        &request["data"],
                        &request["action"],
                    );
                    if matches!(&result, Err(error) if error == NO_REPLY) {
                        continue;
                    }
                    let mut reply = json!({"type":"invocationresult","invocation_id":request["invocation_id"],"function_id":function});
                    match result {
                        Ok(value) => reply["result"] = value,
                        Err(error) if error == NOT_FOUND => {
                            reply["error"] = json!({"code":"function_not_found","message":format!("Function {function} not found")})
                        }
                        Err(error) if error == NO_PATH => {
                            reply["error"] =
                                json!({"code":"S211","message":"not found or not accessible"})
                        }
                        Err(error) if error == NO_ENTRY => {
                            reply["error"] = json!({"code":"NOT_FOUND","message":"no such entry"})
                        }
                        Err(error) => {
                            let code = match error.as_str() {
                                text if text.starts_with("function_not_found: ") => {
                                    "function_not_found"
                                }
                                "no agent here" => "function_not_found",
                                "not_found" | "channel_send_failed" | "invocation_stopped" => {
                                    error.as_str()
                                }
                                _ => "offline_denied",
                            };
                            reply["error"] = json!({"code":code,"message":error})
                        }
                    }
                    reply
                } else {
                    continue;
                };
                if socket
                    .send(tokio_tungstenite::tungstenite::Message::Text(
                        reply.to_string().into(),
                    ))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        let iii = Arc::new(iii_sdk::register_worker(
            &url,
            iii_sdk::InitOptions::default(),
        ));
        wait.await.unwrap();
        let deps = Deps::new(
            iii.clone(),
            Arc::new(tokio::sync::RwLock::new(Arc::new(WorkerConfig {
                session_timeout_ms: 1000,
                ..Default::default()
            }))),
            crate::discovery::new_cell(),
            crate::skills::new_cell(),
            crate::events::TurnEvents::register(&iii),
            crate::hooks::HookRegistry::register(&iii),
        );
        // No gate here: nothing is held.
        deps.needs_you.note_approvals_read(false);
        Self { deps, data, server }
    }
    /// `acp-fake`'s functions in the registry snapshot routing reads.
    pub(crate) async fn with_fake_worker(self) -> Self {
        crate::discovery::apply_with_internal(
            &self.deps.functions,
            vec![],
            Some(BTreeSet::from(
                [
                    "acp-fake::harness::describe",
                    "acp-fake::harness::turn",
                    "acp-fake::harness::cancel",
                ]
                .map(String::from),
            )),
        )
        .await;
        self
    }
    pub(crate) async fn with_registry(self, ids: &[&str]) -> Self {
        crate::discovery::apply_with_internal(
            &self.deps.functions,
            vec![],
            Some(ids.iter().map(|id| id.to_string()).collect()),
        )
        .await;
        self
    }
    pub(crate) async fn with_switch_workers(self) -> Self {
        self.with_registry(&SWITCH_REGISTRY).await
    }
    pub(crate) fn confirm_move(&self, to: &str, question: &Value) {
        let now = crate::types::message::AgentMessage::now_ms();
        let until = now + question["valid_for_ms"].as_i64().unwrap();
        self.data.lock().unwrap().move_answer = json!({
            "session_id": "s1", "to": to, "answer": {
                "question_id": question["id"], "sentence": question["sentence"],
                "mode": question["mode"], "confirmed_at": now, "until": until
            }
        });
    }
    pub(crate) fn calls(&self, function: &str) -> Vec<Value> {
        self.data
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|(f, _)| f == function)
            .map(|(_, p)| p.clone())
            .collect()
    }
    pub(crate) fn appended(&self, session: &str) -> Vec<Value> {
        self.data
            .lock()
            .unwrap()
            .messages
            .get(session)
            .cloned()
            .unwrap_or_default()
    }
    pub(crate) async fn record(&self, session: &str) -> ExtTurnRecord {
        get_record(&self.deps, session).await.unwrap().unwrap()
    }
}

pub(crate) fn request(value: Value) -> SendRequest {
    serde_json::from_value(value).unwrap()
}

pub(crate) fn foreign_session(stack: &Stack) {
    stack.data.lock().unwrap().harness = json!("acp-fake");
}

// Prevents: a foreign send that never reaches the owning worker, or reaches
// it without the inputs the person picked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_foreign_send_appends_records_and_calls_the_worker() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);

    let response = handle(
        &stack.deps,
        request(json!({
            "session_id": "s1", "message": "hello", "model": "m", "provider": "acp-fake",
            "idempotency_key": "k1",
            "options": { "thinking_level": "high", "metadata": { "fs_scope": { "root": "/work" } } }
        })),
    )
    .await
    .unwrap();

    let record = stack.record("s1").await;
    assert!(response.accepted);
    assert_eq!(response.session_id, "s1");
    assert_eq!(response.turn_id, record.turn_id);
    assert_eq!(record.status, TurnStatus::Running);
    assert_eq!(
        (
            record.namespace.as_str(),
            record.name.as_str(),
            record.worker.as_str()
        ),
        ("acp-fake", "Fake", "fake")
    );
    let appended = stack.appended("s1");
    assert_eq!(appended.len(), 1);
    assert_eq!(appended[0]["entry_id"], "e_idem_k1");
    assert_eq!(
        stack.calls("acp-fake::harness::turn"),
        vec![json!({
            "session_id": "s1", "turn_id": record.turn_id, "harness": "acp-fake",
            "message": appended[0]["message"], "user_entry_id": "e_idem_k1",
            "model": "m", "provider": "acp-fake", "thinking_level": "high", "cwd": "/work"
        })]
    );
    assert_eq!(
        stack.calls("session::set-status"),
        vec![json!({"session_id":"s1","status":"working","reason":"waiting for Fake"})]
    );
}

// Prevents: the hole where a send without `harness` to a foreign session
// runs iii's loop there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_without_harness_to_a_foreign_session_runs_there() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);

    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello" })),
    )
    .await
    .unwrap();

    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 1);
    let calls = stack.data.lock().unwrap().calls.clone();
    assert!(
        !calls.iter().any(|(f, _)| f.starts_with("router::")),
        "{calls:?}"
    );
    assert!(
        crate::state::get_turn(&stack.deps.iii, "s1", 1000)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_foreign_session_is_created_with_its_harness() {
    let stack = Stack::new().await.with_fake_worker().await;

    let response = handle(
        &stack.deps,
        request(json!({ "message": "hello", "harness": "acp-fake" })),
    )
    .await
    .unwrap();

    assert_eq!(response.session_id, "s-new");
    assert_eq!(stack.calls("session::create")[0]["harness"], "acp-fake");
    assert_eq!(
        stack.calls("acp-fake::harness::turn")[0]["session_id"],
        "s-new"
    );
    assert_eq!(stack.record("s-new").await.turn_id, response.turn_id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repeated_idempotency_key_answers_the_first_response() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let send = || {
        handle(
            &stack.deps,
            request(json!({ "session_id": "s1", "message": "hello", "idempotency_key": "k1" })),
        )
    };

    let first = send().await.unwrap();
    let again = send().await.unwrap();

    assert_eq!(first.deduplicated, None);
    assert_eq!(again.deduplicated, Some(true));
    assert_eq!(again.turn_id, first.turn_id);
    assert_eq!(stack.calls("session::append").len(), 1);
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 1);
}

// Prevents: a message its agent runs twice, when the harness died after it
// started the turn and before it noted the send's key, and the client, which
// heard nothing, sent it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_repeated_after_a_crash_is_known_from_its_turn() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let send = |key: &'static str| {
        handle(
            &stack.deps,
            request(json!({ "session_id": "s1", "message": key, "idempotency_key": key })),
        )
    };
    let forget_key = || {
        let key = (crate::state::IDEM_SCOPE.to_string(), "k1".to_string());
        stack.data.lock().unwrap().state.remove(&key).unwrap();
    };
    let turns = || stack.calls("acp-fake::harness::turn").len();

    // While that turn runs, once it ended, and after another one took over.
    let first = send("k1").await.unwrap();
    forget_key();
    let while_it_runs = send("k1").await.unwrap();
    complete_turn(&stack, &first.turn_id).await;
    let once_it_ended = send("k1").await.unwrap();
    let next = send("k2").await.unwrap();
    complete_turn(&stack, &next.turn_id).await;
    let after_another = send("k1").await.unwrap();
    for again in [while_it_runs, once_it_ended, after_another] {
        assert_eq!(again.deduplicated, Some(true));
        assert_eq!(again.turn_id, first.turn_id);
        assert_eq!((again.queued, again.merged), (None, None));
    }
    assert_eq!(turns(), 2);
    assert!(queued_entries(&stack).await.is_empty());
}

// Prevents: a message that never gets an answer, when a send repeated after a
// crash passes for one its agent has.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repeated_send_its_agent_never_answered_is_new() {
    for ended in ["stopping", "stopped", "cancelled", "undelivered"] {
        let stack = Stack::new().await.with_fake_worker().await;
        foreign_session(&stack);
        stack.data.lock().unwrap().fail_turn = ended == "undelivered";
        let send = || {
            handle(
                &stack.deps,
                request(json!({ "session_id": "s1", "message": "hello", "idempotency_key": "k1" })),
            )
        };
        let first = send().await.unwrap();
        match ended {
            // Its agent is told, and has not ended yet.
            "stopping" => {
                stop_with_deadline(&stack.deps, &stop_req(None), None, 60_000)
                    .await
                    .unwrap();
                assert_eq!(stack.record("s1").await.status, TurnStatus::Running);
            }
            "stopped" => {
                stop_with_deadline(&stack.deps, &stop_req(None), None, 50)
                    .await
                    .unwrap();
                tokio::time::sleep(Duration::from_millis(300)).await;
                assert_eq!(stack.record("s1").await.status, TurnStatus::Cancelled);
            }
            // The person stopped the agent itself, not through the harness.
            "cancelled" => {
                let ack = report(
                    &stack.deps,
                    report_req(json!({ "session_id": "s1", "turn_id": first.turn_id,
                                       "kind": "completed", "status": "cancelled" })),
                );
                assert!(ack.await.unwrap().ok);
                assert!(!stack.record("s1").await.stopping);
            }
            _ => {
                assert!(stack.record("s1").await.undelivered_entry_id.is_some());
                stack.data.lock().unwrap().fail_turn = false;
            }
        }
        let key = (crate::state::IDEM_SCOPE.to_string(), "k1".to_string());
        stack.data.lock().unwrap().state.remove(&key).unwrap();

        let again = send().await.unwrap();
        assert_eq!(again.deduplicated, None, "{ended}");
        if ended == "stopping" {
            assert_eq!(again.queued, Some(true));
            continue;
        }
        assert_ne!(again.turn_id, first.turn_id, "{ended}");
        assert_eq!(stack.calls("acp-fake::harness::turn").len(), 2);
    }
}

// Prevents: a second writer in the transcript while the agent writes its
// turn, and a queued message that runs on the previous send's model.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_while_a_turn_runs_is_queued_not_appended() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let first = handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "first", "model": "m" })),
    )
    .await
    .unwrap();

    let queued = handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "second", "model": "m2" })),
    )
    .await
    .unwrap();

    assert_eq!(queued.queued, Some(true));
    assert_eq!(queued.turn_id, first.turn_id);
    assert_eq!(stack.calls("session::append").len(), 1);
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 1);
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].channel,
        Some(crate::functions::send::DeliveryChannel::Direct)
    );
    assert_eq!(rows[0].entry_id, ids::queued_entry_id(&rows[0].id));
    assert_eq!(
        rows[0].turn_opts.as_ref().and_then(|o| o.model.as_deref()),
        Some("m2")
    );
    assert_eq!(stack.record("s1").await.model.as_deref(), Some("m"));
}

// Prevents: a session stuck `working` when its worker never took the turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_start_fails_the_turn_with_a_notice() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    stack.data.lock().unwrap().fail_turn = true;

    let response = handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello" })),
    )
    .await
    .unwrap();

    let record = stack.record("s1").await;
    assert_eq!(record.turn_id, response.turn_id);
    assert_eq!(record.status, TurnStatus::Failed);
    let reason = record.reason.clone().unwrap();
    assert!(
        reason.starts_with("Fake did not start the turn: ") && reason.contains("no agent here"),
        "{reason}"
    );
    let last_status = stack.calls("session::set-status").pop().unwrap();
    assert_eq!(last_status["status"], "error");
    assert_eq!(last_status["reason"], reason.as_str());
    let notice = stack
        .appended("s1")
        .into_iter()
        .find(|e| e["entry_id"] == format!("e_{}_error", record.turn_id))
        .expect("error notice");
    assert_eq!(notice["custom"]["custom_type"], "error");
    assert_eq!(notice["custom"]["data"]["code"], "harness_start_failed");
    assert_eq!(notice["custom"]["data"]["message"], reason.as_str());
    assert_eq!(notice["origin"]["turn_id"], record.turn_id.as_str());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compact_is_refused_on_a_foreign_harness() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);

    let error = handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "/compact" })),
    )
    .await
    .unwrap_err();

    assert_eq!(
        error.rejected_code().as_deref(),
        Some("unsupported_by_harness")
    );
    let text = error.to_string();
    assert!(text.contains("Fake does not support /compact."), "{text}");
    assert!(text.contains("\"what\":\"compact\""), "{text}");
    assert!(stack.calls("session::append").is_empty());
}

// Prevents: `/compact` refused on a harness whose agent compacts its own
// conversation and says so in its capabilities, or the capability opening
// iii's own compaction (`harness::compact`) on that harness's transcript.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compact_goes_to_a_foreign_harness_that_takes_it() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    stack.data.lock().unwrap().describe.insert(
        "acp-fake".into(),
        json!({"id":"acp-fake","name":"Fake","worker":"fake","state":"ready",
            "capabilities":{"compact":true}}),
    );

    let response = handle(
        &stack.deps,
        request(json!({
            "session_id": "s1", "message": "/compact keep the plan", "idempotency_key": "k1"
        })),
    )
    .await
    .unwrap();

    assert!(response.accepted);
    assert!(response.compaction.is_none());
    let appended = stack.appended("s1");
    assert_eq!(appended.len(), 1);
    assert_eq!(appended[0]["entry_id"], "e_idem_k1");
    let turns = stack.calls("acp-fake::harness::turn");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["message"], appended[0]["message"]);
    assert_eq!(
        turns[0]["message"]["content"][0]["text"],
        "/compact keep the plan"
    );

    let function = crate::functions::compact::handle(
        &stack.deps,
        serde_json::from_value(json!({ "session_id": "s1", "model": "m" })).unwrap(),
    )
    .await
    .unwrap_err();
    assert_eq!(
        function.rejected_code().as_deref(),
        Some("unsupported_by_harness")
    );
}

// Prevents: what a microphone heard run as a shell command or a slash command
// in the terminal of the harness that runs the conversation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_said_aloud_are_no_command_of_a_foreign_harness() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let say = |text: &str| {
        request(json!({ "session_id": "s1", "message": text, "options": { "voice": {} } }))
    };
    for text in [
        "/compact",
        " !rm -rf build",
        "# remember this",
        "& deploy it",
    ] {
        let error = handle(&stack.deps, say(text)).await.unwrap_err();
        assert_eq!(
            error.rejected_code().as_deref(),
            Some("spoken_command"),
            "{text}"
        );
    }
    assert!(stack.calls("session::append").is_empty());
    assert!(stack.calls("acp-fake::harness::turn").is_empty());

    handle(&stack.deps, say("Slash compact, please."))
        .await
        .unwrap();
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stored_harness_that_differs_is_a_mismatch() {
    let stack = Stack::new().await.with_fake_worker().await;
    {
        // Another client ensured the session after the route was read.
        let mut data = stack.data.lock().unwrap();
        data.gone = true;
        data.ensured_harness = json!("acp-other");
    }

    let error = handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello", "harness": "acp-fake" })),
    )
    .await
    .unwrap_err();

    assert_eq!(error.rejected_code().as_deref(), Some("harness_mismatch"));
    assert!(stack.calls("session::append").is_empty());
    assert!(stack.calls("acp-fake::harness::turn").is_empty());
}

// Prevents: a durable answer that resurrects a deleted session in its worker.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn require_existing_session_refuses_a_new_foreign_session() {
    let stack = Stack::new().await.with_fake_worker().await;
    stack.data.lock().unwrap().gone = true;

    for session in [json!(null), json!("s-unknown")] {
        let error = handle(
            &stack.deps,
            request(json!({
                "session_id": session, "message": "hello", "harness": "acp-fake",
                "options": { "require_existing_session": true }
            })),
        )
        .await
        .unwrap_err();
        assert!(
            error.to_string().contains("require_existing_session"),
            "{error}"
        );
    }
    assert!(stack.calls("session::create").is_empty());
    assert!(stack.calls("session::ensure").is_empty());
    assert!(stack.calls("acp-fake::harness::turn").is_empty());
}

// Prevents: a send that read the harness before a switch starting a turn
// in the old agent after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_require_existing_session_send_that_loses_the_race_starts_no_turn() {
    let stack = Stack::new().await.with_fake_worker().await;
    stack.data.lock().unwrap().harness = json!("acp-two");
    let target = ForeignTarget {
        harness: "acp-fake".into(),
        namespace: "acp-fake".into(),
        name: "Fake".into(),
        worker: "fake".into(),
        accounts: false,
        account_family: None,
        retry: false,
        compact: false,
        steer: false,
        said: false,
        effort: false,
        permissions: false,
        delegation: false,
        side_chats: false,
        instructions: false,
        limits: false,
        limits_detail: None,
    };
    let read_before = StoredSession {
        harness: Some("acp-fake".into()),
        metadata: Default::default(),
    };
    let send_once = || {
        send(
            &stack.deps,
            request(json!({"session_id":"s1","message":"hello",
                "options":{"require_existing_session":true}})),
            target.clone(),
            Some(read_before.clone()),
            true,
            None,
            None,
            None,
        )
    };

    let error = send_once().await.unwrap_err();

    assert_eq!(error.rejected_code().as_deref(), Some("harness_mismatch"));
    assert!(stack.calls("session::append").is_empty());
    assert!(stack.calls("acp-fake::harness::turn").is_empty());
    assert!(get_record(&stack.deps, "s1").await.unwrap().is_none());
    assert!(
        crate::state::list_queued(&stack.deps.iii, "s1", 1000)
            .await
            .unwrap()
            .is_empty()
    );
    foreign_session(&stack);
    send_once().await.unwrap();
    assert_eq!(
        stack.calls("acp-fake::harness::turn").len(),
        1,
        "a chat that did not move still sends"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_to_a_session_whose_worker_is_gone_is_unavailable() {
    let stack = Stack::new().await;
    foreign_session(&stack);
    let finished = ExtTurnRecord {
        session_id: "s1".into(),
        turn_id: "t_old".into(),
        harness: "acp-fake".into(),
        namespace: "acp-fake".into(),
        name: "Fake".into(),
        worker: "fake".into(),
        status: TurnStatus::Completed,
        stopping: false,
        stopped_by: None,
        started_at: 1,
        last_report_at: None,
        context: None,
        model: None,
        provider: None,
        thinking_level: None,
        cwd: None,
        reason: None,
        result_error: None,
        accounts: false,
        account_family: None,
        retry: false,
        steer: false,
        said: false,
        account: None,
        skip_permissions: None,
        failure: None,
        undelivered_entry_id: None,
        parent_session_id: None,
        user_entry_id: None,
        ended_at: None,
        error_notice: None,
        instructions: None,
        limits: None,
        person: false,
        ran_model: None,
        carry_on: false,
        news: false,
        carry_on_at: None,
        refused: false,
    };
    assert!(
        swap_record(&stack.deps, None, Some(&finished))
            .await
            .unwrap()
    );

    let error = handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello" })),
    )
    .await
    .unwrap_err();

    assert_eq!(
        error.rejected_code().as_deref(),
        Some("harness_unavailable")
    );
    assert!(
        error
            .to_string()
            .contains("Fake is not available: the fake worker is not running."),
        "{error}"
    );
    assert!(stack.calls("session::append").is_empty());
}

// Prevents: queued messages stranded behind a start that failed, and a
// queued turn that runs on the previous send's model.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_turn_starts_each_queued_message_until_one_runs() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let first = handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "first", "model": "m" })),
    )
    .await
    .unwrap();
    for (text, model) in [("second", "m2"), ("third", "m3")] {
        handle(
            &stack.deps,
            request(json!({ "session_id": "s1", "message": text, "model": model })),
        )
        .await
        .unwrap();
    }
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000)
        .await
        .unwrap();
    stack.data.lock().unwrap().fail_turn = true;

    let end = TurnEnd {
        status: TurnStatus::Completed,
        reason: None,
        result_error: None,
        error_notice: None,
        context: None,
        harness_ended: false,
        failure: None,
        phase: None,
        detail: None,
        undelivered: false,
        earlier: None,
        refused: false,
    };
    let _guard = stack.deps.locks.guard("s1").await;
    assert!(
        finalize_locked(&stack.deps, "s1", &first.turn_id, end.clone())
            .await
            .unwrap()
    );
    assert!(
        !finalize_locked(&stack.deps, "s1", &first.turn_id, end)
            .await
            .unwrap(),
        "a turn ends once"
    );

    let turns = stack.calls("acp-fake::harness::turn");
    assert_eq!(turns.len(), 3);
    for (call, row) in turns[1..].iter().zip(&rows) {
        assert_eq!(call["user_entry_id"], row.entry_id.as_str());
        assert_eq!(
            call["model"].as_str(),
            row.turn_opts.as_ref().unwrap().model.as_deref()
        );
    }
    assert!(
        crate::state::list_queued(&stack.deps.iii, "s1", 1000)
            .await
            .unwrap()
            .is_empty()
    );
    let last = stack.record("s1").await;
    assert_eq!(last.turn_id, turns[2]["turn_id"].as_str().unwrap());
    assert_eq!(last.status, TurnStatus::Failed);
    // Two sends in one millisecond queue in id order, so the last row is
    // read from the queue, not assumed.
    assert_eq!(last.model, rows[1].turn_opts.as_ref().unwrap().model);
}

#[test]
fn the_foreign_context_meter_never_goes_below_zero() {
    let record = ExtTurnRecord {
        session_id: "s1".into(),
        turn_id: "t".into(),
        harness: "acp-fake".into(),
        namespace: "acp-fake".into(),
        name: "Fake".into(),
        worker: "fake".into(),
        status: TurnStatus::Running,
        stopping: false,
        stopped_by: None,
        started_at: 1,
        last_report_at: Some(7),
        context: Some(ReportedContext {
            used: 300,
            size: 200,
        }),
        model: None,
        provider: None,
        thinking_level: None,
        cwd: None,
        reason: None,
        result_error: None,
        accounts: false,
        account_family: None,
        retry: false,
        steer: false,
        said: false,
        account: None,
        skip_permissions: None,
        failure: None,
        undelivered_entry_id: None,
        parent_session_id: None,
        user_entry_id: None,
        ended_at: None,
        error_notice: None,
        instructions: None,
        limits: None,
        person: false,
        ran_model: None,
        carry_on: false,
        news: false,
        carry_on_at: None,
        refused: false,
    };
    let snapshot = foreign_snapshot(&record).unwrap();
    assert_eq!(
        (snapshot.total, snapshot.usable, snapshot.free),
        (300, 200, 0)
    );
    assert_eq!(
        (snapshot.model.as_str(), snapshot.provider.as_deref()),
        ("acp-fake", Some("acp-fake"))
    );
    assert_eq!(snapshot.timestamp, 7);
    // The end's numbers replace a progress report's.
    let ended = ExtTurnRecord {
        last_report_at: Some(8),
        ended_at: Some(9),
        ..record.clone()
    };
    assert_eq!(foreign_snapshot(&ended).unwrap().timestamp, 9);
    assert!(
        foreign_snapshot(&ExtTurnRecord {
            context: None,
            ..record
        })
        .is_none()
    );
}

pub(crate) fn report_req(value: Value) -> TurnReportRequest {
    serde_json::from_value(value).unwrap()
}

pub(crate) async fn start(stack: &Stack, text: &str) -> String {
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": text })),
    )
    .await
    .unwrap()
    .turn_id
}

fn stale(live_turn_id: Option<&str>) -> TurnReportResponse {
    TurnReportResponse {
        ok: false,
        stale: true,
        live_turn_id: live_turn_id.map(str::to_string),
    }
}

// Prevents: a turn that ends twice (two completed events, two queued starts)
// when the worker retries a report the harness already took.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_completed_report_settles_the_turn_once() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    let completed = json!({
        "session_id": "s1", "turn_id": turn, "kind": "completed",
        "context": { "used": 10, "size": 100 }
    });

    let first = report(&stack.deps, report_req(completed.clone()))
        .await
        .unwrap();
    let again = report(&stack.deps, report_req(completed)).await.unwrap();

    assert_eq!(serde_json::to_value(&first).unwrap(), json!({ "ok": true }));
    assert_eq!(again, stale(None));
    assert_eq!(
        serde_json::to_value(&again).unwrap(),
        json!({ "ok": false, "stale": true })
    );
    let record = stack.record("s1").await;
    assert_eq!(record.status, TurnStatus::Completed);
    assert_eq!(
        record.context,
        Some(ReportedContext {
            used: 10,
            size: 100
        })
    );
    let statuses = stack.calls("session::set-status");
    assert_eq!(statuses.len(), 2, "{statuses:?}");
    assert_eq!(statuses[1], json!({ "session_id": "s1", "status": "done" }));
}

// Prevents: a report from a turn the person moved on from writing into the
// turn that runs now.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_report_for_a_finished_or_other_turn_is_stale() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;

    let other = report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": "t_other", "kind": "completed" })),
    )
    .await
    .unwrap();
    assert_eq!(other, stale(Some(&turn)));
    assert_eq!(stack.record("s1").await.status, TurnStatus::Running);

    report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" })),
    )
    .await
    .unwrap();
    let finished = report(
        &stack.deps,
        report_req(json!({
            "session_id": "s1", "turn_id": turn, "kind": "progress",
            "context": { "used": 1, "size": 2 }
        })),
    )
    .await
    .unwrap();
    assert_eq!(finished, stale(None));
    assert_eq!(stack.record("s1").await.context, None);
}

// Prevents: a worker that forges the end of an iii turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_report_for_an_iii_session_is_refused() {
    for harness in [Value::Null, json!("iii")] {
        let stack = Stack::new().await;
        stack.data.lock().unwrap().harness = harness;

        let error = report(
            &stack.deps,
            report_req(json!({ "session_id": "s1", "turn_id": "t1", "kind": "completed" })),
        )
        .await
        .unwrap_err();

        assert_eq!(
            error.rejected_code().as_deref(),
            Some("not_foreign_session")
        );
        let text = error.to_string();
        assert!(
            text.contains(
                "Session s1 runs in the iii harness; only a harness worker's own turns are reported here."
            ),
            "{text}"
        );
        assert!(text.contains("\"session_id\":\"s1\""), "{text}");
        assert!(stack.calls("session::set-status").is_empty());
    }
}

// Prevents: an agent that runs on after its conversation was deleted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_report_for_a_deleted_session_is_stale() {
    let stack = Stack::new().await;
    stack.data.lock().unwrap().gone = true;

    let answer = report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": "t1", "kind": "completed" })),
    )
    .await
    .unwrap();

    assert_eq!(answer, stale(None));
    assert!(stack.calls("session::set-status").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn progress_keeps_the_context_and_changes_nothing_else() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    let before = stack.record("s1").await;

    let answer = report(
        &stack.deps,
        report_req(json!({
            "session_id": "s1", "turn_id": turn, "kind": "progress",
            "context": { "used": 1200, "size": 200000 }
        })),
    )
    .await
    .unwrap();

    assert!(answer.ok);
    let record = stack.record("s1").await;
    assert_eq!(
        record.context,
        Some(ReportedContext {
            used: 1200,
            size: 200000
        })
    );
    assert!(record.last_report_at.is_some());
    assert_eq!(
        ExtTurnRecord {
            context: None,
            last_report_at: None,
            ..record
        },
        before
    );
    assert_eq!(stack.calls("session::set-status").len(), 1);
}

// Prevents: the ADE's meter saying "waiting for usage" for good in a chat
// that runs an ACP agent: it reads the row iii's own generations write.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reported_context_reaches_the_meters_row() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    let row = async || {
        crate::context_snapshot::get(&stack.deps.iii, "s1", 5_000)
            .await
            .unwrap()
    };
    assert_eq!(row().await, None);
    let send = async |mut value: Value| {
        value["session_id"] = json!("s1");
        value["turn_id"] = json!(turn);
        assert!(report(&stack.deps, report_req(value)).await.unwrap().ok);
    };

    send(json!({ "kind": "progress", "context": { "used": 1200, "size": 200000 } })).await;
    let mut stored = row().await.unwrap();
    assert_eq!((stored.total, stored.usable), (1200, 200000));

    // What an iii turn of the conversation cost before is not lost.
    stored.session_cost_usd = Some(0.5);
    crate::context_snapshot::put(&stack.deps.iii, &stored, 5_000)
        .await
        .unwrap();
    // A report with no context leaves the row alone.
    send(json!({ "kind": "progress" })).await;
    assert_eq!(row().await.as_ref(), Some(&stored));
    send(json!({ "kind": "completed", "context": { "used": 1500, "size": 200000 } })).await;
    let last = row().await.unwrap();
    assert_eq!((last.total, last.free), (1500, 198500));
    assert_eq!(last.session_cost_usd, Some(0.5));
    assert!(last.timestamp >= stored.timestamp);
}

// Prevents: two error rows for one failure, the worker's and the harness's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_report_writes_no_error_notice() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;

    let answer = report(
        &stack.deps,
        report_req(json!({
            "session_id": "s1", "turn_id": turn, "kind": "completed", "status": "failed",
            "reason": "the agent exited", "error_kind": "agent_exited"
        })),
    )
    .await
    .unwrap();

    assert!(answer.ok);
    let record = stack.record("s1").await;
    assert_eq!(record.status, TurnStatus::Failed);
    assert_eq!(record.reason.as_deref(), Some("the agent exited"));
    assert_eq!(
        stack.calls("session::set-status").pop().unwrap(),
        json!({ "session_id": "s1", "status": "error", "reason": "the agent exited" })
    );
    let error_entry = format!("e_{turn}_error");
    assert!(
        !stack
            .appended("s1")
            .iter()
            .any(|e| e["entry_id"] == error_entry.as_str())
    );
}

// Prevents: a message sent mid-turn that never runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_message_starts_the_next_turn_after_the_report() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "first").await;
    start(&stack, "second").await;
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);

    report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" })),
    )
    .await
    .unwrap();

    let turns = stack.calls("acp-fake::harness::turn");
    assert_eq!(turns.len(), 2);
    assert_eq!(
        turns[1]["message"],
        serde_json::to_value(&rows[0].message).unwrap()
    );
    assert_eq!(turns[1]["user_entry_id"], rows[0].entry_id.as_str());
    assert!(
        crate::state::list_queued(&stack.deps.iii, "s1", 1000)
            .await
            .unwrap()
            .is_empty()
    );
    let record = stack.record("s1").await;
    assert_eq!(record.turn_id, turns[1]["turn_id"].as_str().unwrap());
    assert_eq!(record.status, TurnStatus::Running);
}

#[test]
fn the_report_request_tolerates_engine_keys() {
    let req = report_req(json!({
        "_caller_worker_id": "w1", "session_id": "s1", "turn_id": "t1",
        "kind": "completed", "status": "failed", "error_kind": "out_of_tokens"
    }));
    assert_eq!(req.kind, ReportKind::Completed);
    assert_eq!(req.error_kind, Some(ErrorKind::Other));
    let progress = report_req(json!({
        "session_id": "s1", "turn_id": "t1", "kind": "progress", "error_kind": "auth_required"
    }));
    assert_eq!(progress.error_kind, Some(ErrorKind::AuthRequired));
}

pub(crate) fn stop_req(turn_id: Option<&str>) -> StopRequest {
    StopRequest {
        session_id: "s1".into(),
        turn_id: turn_id.map(str::to_string),
        quiet_deadlines: false,
    }
}

fn stopped_notices(stack: &Stack, turn: &str) -> usize {
    let id = format!("e_{turn}_stopped");
    stack
        .appended("s1")
        .iter()
        .filter(|e| e["entry_id"] == id.as_str())
        .count()
}

// Prevents: a Stop that hangs while the agent or its worker ignores the cancel.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_cancels_then_finalizes_after_the_deadline() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;

    let answer = stop_with_deadline(&stack.deps, &stop_req(None), None, 50)
        .await
        .unwrap();

    assert!(answer.unwrap().stopping);
    let stopping = stack.record("s1").await;
    assert!(stopping.stopping);
    assert_eq!(stopping.status, TurnStatus::Running);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        stack.calls("acp-fake::harness::cancel"),
        vec![json!({ "session_id": "s1", "turn_id": turn })]
    );
    assert_eq!(
        stack.calls("session::set-status").pop().unwrap(),
        json!({ "session_id": "s1", "status": "done", "reason": "stopped" })
    );
    assert_eq!(stopped_notices(&stack, &turn), 1);
    let record = stack.record("s1").await;
    assert_eq!(record.status, TurnStatus::Cancelled);
    assert_eq!(record.reason.as_deref(), Some("stopped"));
}

// Prevents: a turn that ends twice when the worker's report beats the deadline.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_report_before_the_deadline_wins() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    stop_with_deadline(&stack.deps, &stop_req(None), None, 50)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;

    let answer = report(
        &stack.deps,
        report_req(json!({
            "session_id": "s1", "turn_id": turn, "kind": "completed", "status": "cancelled",
            "reason": "stopped"
        })),
    )
    .await
    .unwrap();

    assert!(answer.ok);
    assert!(
        !stack
            .deps
            .ext_turns
            .stop_timers
            .is_armed(&stop_timer_id("s1"))
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(stopped_notices(&stack, &turn), 1);
    let statuses = stack.calls("session::set-status");
    assert_eq!(statuses.len(), 2, "{statuses:?}");
    assert_eq!(stack.record("s1").await.status, TurnStatus::Cancelled);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_naming_another_turn_is_not_stopping() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;

    let other = stop_with_deadline(&stack.deps, &stop_req(Some("t_other")), None, 50)
        .await
        .unwrap();

    assert!(!other.unwrap().stopping);
    assert!(!stack.record("s1").await.stopping);
    report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" })),
    )
    .await
    .unwrap();
    let ended = stop_with_deadline(&stack.deps, &stop_req(None), None, 50)
        .await
        .unwrap();
    assert!(!ended.unwrap().stopping, "a finished turn is not stopping");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(stack.calls("acp-fake::harness::cancel").is_empty());
    assert_eq!(stack.record("s1").await.status, TurnStatus::Completed);
}

// Prevents: `harness::stop` answering `stopping: false` for a foreign turn
// because the session has no iii `TurnRecord`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_naming_the_live_foreign_turn_stops_it() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;

    let first = crate::functions::stop::handle(&stack.deps, stop_req(Some(&turn)))
        .await
        .unwrap();
    let again = crate::functions::stop::handle(&stack.deps, stop_req(Some(&turn)))
        .await
        .unwrap();

    assert!(first.stopping);
    assert!(again.stopping);
    assert!(
        stack
            .deps
            .ext_turns
            .stop_timers
            .is_armed(&stop_timer_id("s1"))
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        stack.calls("acp-fake::harness::cancel"),
        vec![json!({ "session_id": "s1", "turn_id": turn })],
        "a second stop does not cancel again"
    );
    assert_eq!(stack.record("s1").await.status, TurnStatus::Running);
}

// Prevents: a chat card that reads "the chat moved on", and no context meter
// or queue chip, while a foreign turn runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_answers_from_the_record() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "first").await;
    report(
        &stack.deps,
        report_req(json!({
            "session_id": "s1", "turn_id": turn, "kind": "progress",
            "context": { "used": 1200, "size": 200000 }
        })),
    )
    .await
    .unwrap();
    start(&stack, "second").await;
    let ask = serde_json::from_value(json!({"questions":[{"header":"Builds","question":"How?","options":[{"label":"Isolate"},{"label":"Allow-list"}]}]})).unwrap();
    crate::ask_store::accept(&stack.deps, "s1", &turn, "q1", &ask)
        .await
        .unwrap();
    crate::functions::stop::handle(&stack.deps, stop_req(None))
        .await
        .unwrap();

    let verbose = crate::functions::status::handle(
        &stack.deps,
        StatusRequest {
            session_id: "s1".into(),
            verbose: true,
        },
    )
    .await
    .unwrap()
    .unwrap();

    assert_eq!(verbose.turn_id.as_deref(), Some(turn.as_str()));
    assert_eq!(verbose.status, TurnStatus::Running);
    assert_eq!(verbose.open_asks, 1);
    assert_eq!(verbose.queued.as_ref().map(Vec::len), Some(1));
    let context = verbose.context.as_ref().unwrap();
    assert_eq!(
        (context.total, context.usable, context.free),
        (1200, 200000, 198800)
    );
    assert_eq!(verbose.pending_function_calls, Some(vec![]));
    assert!(verbose.children.is_empty() && !verbose.observing);
    let lean = status(
        &stack.deps,
        &StatusRequest {
            session_id: "s1".into(),
            verbose: false,
        },
    )
    .await
    .unwrap()
    .unwrap();
    assert!(lean.queued.is_none() && lean.context.is_none());
    assert_eq!(lean.status, TurnStatus::Running);
}

// Prevents: the context meter blanking at every foreign turn start, and
// for good with an agent that never reports its window.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_turn_shows_the_last_context_until_its_first_report() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "first").await;
    report(
        &stack.deps,
        report_req(json!({
            "session_id": "s1", "turn_id": turn, "kind": "completed",
            "context": { "used": 1200, "size": 200000 }
        })),
    )
    .await
    .unwrap();
    start(&stack, "second").await;

    let verbose = crate::functions::status::handle(
        &stack.deps,
        StatusRequest {
            session_id: "s1".into(),
            verbose: true,
        },
    )
    .await
    .unwrap()
    .unwrap();

    assert_eq!(verbose.status, TurnStatus::Running);
    let context = verbose.context.as_ref().expect("the last turn's context");
    assert_eq!((context.total, context.usable), (1200, 200000));
}

// Prevents: a follow-up from a client that sends no options (the CLI, the
// mobile app) failing with "no folder", or running in a folder the person
// did not pick.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_without_a_folder_runs_in_the_sessions_folder() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    stack.data.lock().unwrap().metadata = json!({ "fs_scope": { "root": "/x" } });

    start(&stack, "hello").await;

    let turns = stack.calls("acp-fake::harness::turn");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["cwd"], "/x");
}

async fn set_default_root(stack: &Stack, root: &str) {
    *stack.deps.config.write().await = Arc::new(WorkerConfig {
        session_timeout_ms: 1000,
        default_filesystem_root: Some(root.into()),
        ..Default::default()
    });
}

// Prevents: a new chat with no folder failing on an ACP harness while an iii
// chat runs in the harness's default folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_with_no_folder_anywhere_runs_in_the_default_folder() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    set_default_root(&stack, "/default").await;

    start(&stack, "hello").await;

    assert_eq!(stack.calls("acp-fake::harness::turn")[0]["cwd"], "/default");
    assert_eq!(
        stack.calls("session::ensure")[0]["metadata"]["fs_scope"],
        json!({ "root": "/default" })
    );
}

// Prevents: a folder made up when the harness has no default, instead of
// the worker's own "no folder" refusal.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_with_no_folder_and_no_default_sends_none() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    set_default_root(&stack, "off").await;

    start(&stack, "hello").await;

    let turns = stack.calls("acp-fake::harness::turn");
    assert!(turns[0].get("cwd").is_none_or(Value::is_null), "{turns:?}");
}

// Prevents: a conversation `harness::send` created forgetting its folder, so
// a follow-up without options (the CLI, the mobile app) has none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_created_session_keeps_the_folder_for_a_follow_up_without_options() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    set_default_root(&stack, "off").await;

    let first = handle(
        &stack.deps,
        request(json!({
            "message": "hello", "harness": "acp-fake",
            "options": { "metadata": { "fs_scope": { "root": "/x" } } }
        })),
    )
    .await
    .unwrap();
    assert_eq!(
        stack.calls("session::create")[0]["metadata"]["fs_scope"],
        json!({ "root": "/x" })
    );
    let completed = json!({
        "session_id": first.session_id, "turn_id": first.turn_id, "kind": "completed"
    });
    report(&stack.deps, report_req(completed)).await.unwrap();

    handle(
        &stack.deps,
        request(json!({ "session_id": first.session_id, "message": "again" })),
    )
    .await
    .unwrap();

    let turns = stack.calls("acp-fake::harness::turn");
    assert_eq!(turns.len(), 2, "{turns:?}");
    assert_eq!(turns[1]["cwd"], "/x");
}

// Prevents: a new conversation's folder scope, sent in its session metadata,
// overwritten by the harness default, so it and its follow-ups run elsewhere.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_creating_send_keeps_the_folder_scope_its_session_metadata_carries() {
    let stack = Stack::new().await.with_fake_worker().await;
    set_default_root(&stack, "/default").await;
    let scope = json!({ "root": "/a", "grants": ["/b"] });

    handle(
        &stack.deps,
        request(json!({
            "message": "hello", "harness": "acp-fake",
            "session": { "metadata": { "fs_scope": scope } }
        })),
    )
    .await
    .unwrap();

    assert_eq!(
        stack.calls("session::create")[0]["metadata"]["fs_scope"],
        scope
    );
    assert_eq!(stack.calls("acp-fake::harness::turn")[0]["cwd"], "/a");
}

// Prevents: the other keys of a sent folder scope with no root dropped when
// the harness default fills in the root.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_creating_send_adds_only_the_root_to_a_folder_scope_without_one() {
    let stack = Stack::new().await.with_fake_worker().await;
    set_default_root(&stack, "/default").await;

    handle(
        &stack.deps,
        request(json!({
            "message": "hello", "harness": "acp-fake",
            "session": { "metadata": { "fs_scope": { "grants": ["/b"] } } }
        })),
    )
    .await
    .unwrap();

    assert_eq!(
        stack.calls("session::create")[0]["metadata"]["fs_scope"],
        json!({ "root": "/default", "grants": ["/b"] })
    );
    assert_eq!(stack.calls("acp-fake::harness::turn")[0]["cwd"], "/default");
}

// Prevents: a foreign session with no iii `TurnRecord` read as unknown (and
// repaired) between its turns.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_between_turns_keeps_the_last_record() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" })),
    )
    .await
    .unwrap();
    let reads = stack.calls("session::get").len();

    let answer = crate::functions::status::handle(
        &stack.deps,
        StatusRequest {
            session_id: "s1".into(),
            verbose: false,
        },
    )
    .await
    .unwrap()
    .unwrap();

    assert_eq!(answer.turn_id.as_deref(), Some(turn.as_str()));
    assert_eq!(answer.status, TurnStatus::Completed);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        stack.calls("session::get").len(),
        reads,
        "no repair was spawned"
    );
    assert!(
        status(
            &stack.deps,
            &StatusRequest {
                session_id: "s-iii".into(),
                verbose: false,
            },
        )
        .await
        .unwrap()
        .is_none(),
        "a session without a record is not answered here"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retry_and_compact_are_refused_on_a_foreign_session() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);

    let retry = crate::accounts::retry(
        &stack.deps,
        crate::accounts::RetryRequest {
            session_id: "s1".into(),
            report_to_parent: None,
        },
    )
    .await
    .unwrap_err();
    let compact = crate::functions::compact::handle(
        &stack.deps,
        serde_json::from_value(json!({ "session_id": "s1", "model": "m" })).unwrap(),
    )
    .await
    .unwrap_err();

    for (error, what) in [(retry, "retry"), (compact, "compact")] {
        assert_eq!(
            error.rejected_code().as_deref(),
            Some("unsupported_by_harness")
        );
        let text = error.to_string();
        assert!(
            text.contains(&format!("acp-fake does not support {what}.")),
            "{text}"
        );
        assert!(text.contains(&format!("\"what\":\"{what}\"")), "{text}");
        assert!(text.contains("\"harness\":\"acp-fake\""), "{text}");
    }
}

fn running(turn_id: &str) -> ExtTurnRecord {
    ExtTurnRecord {
        session_id: "s1".into(),
        turn_id: turn_id.into(),
        harness: "acp-fake".into(),
        namespace: "acp-fake".into(),
        name: "Fake".into(),
        worker: "fake".into(),
        status: TurnStatus::Running,
        stopping: false,
        stopped_by: None,
        started_at: 1,
        last_report_at: None,
        context: None,
        model: None,
        provider: None,
        thinking_level: None,
        cwd: None,
        reason: None,
        result_error: None,
        accounts: false,
        account_family: None,
        retry: false,
        steer: false,
        said: false,
        account: None,
        skip_permissions: None,
        failure: None,
        undelivered_entry_id: None,
        parent_session_id: None,
        user_entry_id: None,
        ended_at: None,
        error_notice: None,
        instructions: None,
        limits: None,
        person: false,
        ran_model: None,
        carry_on: false,
        news: false,
        carry_on_at: None,
        refused: false,
    }
}

async fn put(stack: &Stack, record: &ExtTurnRecord) {
    assert!(swap_record(&stack.deps, None, Some(record)).await.unwrap());
}

fn worker_present(stack: &Stack, present: bool) {
    stack.data.lock().unwrap().registry = if present {
        vec!["acp-fake::harness::turn".into()]
    } else {
        Vec::new()
    };
}

const T: i64 = 1_000_000;

// Prevents: a turn that runs forever because the worker that owns it is gone.
// The snapshot still lists the worker: presence is read fresh.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_whose_worker_is_gone_30_s_fails() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    put(&stack, &running("t1")).await;

    let first = liveness_pass(&stack.deps, T, ABSENCE_GRACE_MS).await;
    assert_eq!((first.finalized, first.next_check_ms), (0, 30_000));
    let almost = liveness_pass(&stack.deps, T + 29_999, ABSENCE_GRACE_MS).await;
    assert_eq!((almost.finalized, almost.next_check_ms), (0, 1));
    assert_eq!(stack.record("s1").await.status, TurnStatus::Running);

    let gone = liveness_pass(&stack.deps, T + 30_000, ABSENCE_GRACE_MS).await;

    assert_eq!(gone.finalized, 1);
    let reason = "Fake stopped: the fake worker is not running.";
    let record = stack.record("s1").await;
    assert_eq!(record.status, TurnStatus::Failed);
    assert_eq!(record.reason.as_deref(), Some(reason));
    assert_eq!(
        stack.calls("session::set-status").pop().unwrap(),
        json!({ "session_id": "s1", "status": "error", "reason": reason })
    );
    let notice = stack
        .appended("s1")
        .into_iter()
        .find(|e| e["entry_id"] == "e_t1_error")
        .expect("error notice");
    assert_eq!(notice["custom"]["data"]["code"], "harness_worker_gone");
    assert_eq!(notice["custom"]["data"]["message"], reason);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn absence_clears_when_the_worker_returns() {
    let stack = Stack::new().await;
    foreign_session(&stack);
    put(&stack, &running("t1")).await;

    liveness_pass(&stack.deps, T, ABSENCE_GRACE_MS).await;
    worker_present(&stack, true);
    liveness_pass(&stack.deps, T + 10_000, ABSENCE_GRACE_MS).await;
    worker_present(&stack, false);
    liveness_pass(&stack.deps, T + 20_000, ABSENCE_GRACE_MS).await;
    let later = liveness_pass(&stack.deps, T + 30_000, ABSENCE_GRACE_MS).await;

    assert_eq!((later.finalized, later.next_check_ms), (0, 20_000));
    assert_eq!(stack.record("s1").await.status, TurnStatus::Running);
}

// The minute pass runs whether a turn runs or not; with nothing to repair it
// never reads the registry.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_live_turn_keeps_the_minute_tick() {
    let stack = Stack::new().await;
    foreign_session(&stack);

    let idle = liveness_pass(&stack.deps, T, ABSENCE_GRACE_MS).await;
    assert_eq!((idle.finalized, idle.next_check_ms), (0, LIVENESS_TICK_MS));
    assert!(stack.calls("engine::functions::list").is_empty());

    put(&stack, &running("t1")).await;
    worker_present(&stack, true);
    let live = liveness_pass(&stack.deps, T, ABSENCE_GRACE_MS).await;
    assert_eq!((live.finalized, live.next_check_ms), (0, LIVENESS_TICK_MS));
    assert_eq!(stack.calls("engine::functions::list").len(), 1);
}

// Prevents: a Stop that never ends because the harness restarted and lost
// its deadline while the worker ignores the cancel.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopping_turn_whose_deadline_was_lost_gets_it_again() {
    let stack = Stack::new().await;
    foreign_session(&stack);
    worker_present(&stack, true);
    put(
        &stack,
        &ExtTurnRecord {
            stopping: true,
            ..running("t1")
        },
    )
    .await;

    liveness_pass(&stack.deps, T, ABSENCE_GRACE_MS).await;

    assert!(
        stack
            .deps
            .ext_turns
            .stop_timers
            .is_armed(&stop_timer_id("s1"))
    );
}

// Prevents: a foreign session left `working` forever after its record was lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_pass_settles_a_working_foreign_session_without_a_record() {
    let stack = Stack::new().await;
    foreign_session(&stack);
    stack.data.lock().unwrap().working = true;

    let pass = liveness_pass(&stack.deps, T, ABSENCE_GRACE_MS).await;

    assert_eq!(pass.finalized, 1);
    assert_eq!(
        stack.calls("session::set-status"),
        vec![json!({ "session_id": "s1", "status": "error", "reason": LOST_TURN_REASON })]
    );
}

// Prevents: every live claude-code sub-agent ended as a lost turn by the
// minute pass. A child stores its agent's harness, has no record of its own,
// and its agent owns its status (`metadata.agent`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_pass_leaves_a_working_sub_agent_child_alone() {
    let stack = Stack::new().await;
    foreign_session(&stack);
    {
        let mut data = stack.data.lock().unwrap();
        data.working = true;
        data.metadata = json!({
            "agent": "claude-code", "parent_session_id": "parent", "spawned_by": "agent",
            "read_only": true, "claude_agent_id": "a1",
        });
    }

    for now in [T, T + 60_000] {
        let pass = liveness_pass(&stack.deps, now, ABSENCE_GRACE_MS).await;
        assert_eq!(pass.finalized, 0);
    }

    assert!(stack.calls("session::set-status").is_empty());
}

// Prevents: an agent that runs on after its conversation was deleted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_a_session_cancels_its_foreign_turn_and_a_later_report_is_stale() {
    let stack = Stack::new().await;
    put(&stack, &running("t1")).await;
    stack.data.lock().unwrap().gone = true;

    crate::functions::on_session_deleted::handle(
        &stack.deps,
        crate::functions::on_session_deleted::SessionDeletedEvent {
            session_id: "s1".into(),
        },
    )
    .await
    .unwrap();

    assert!(get_record(&stack.deps, "s1").await.unwrap().is_none());
    assert!(
        !stack
            .calls("state::delete")
            .iter()
            .any(|p| p["scope"] == SCOPE),
        "the row goes by compare-and-set"
    );
    let answer = report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": "t1", "kind": "completed" })),
    )
    .await
    .unwrap();
    assert_eq!(answer, stale(None));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        stack.calls("acp-fake::harness::cancel"),
        vec![json!({ "session_id": "s1", "turn_id": "t1" })]
    );
    assert!(stack.calls("session::set-status").is_empty());
}

fn ask_open_req(turn_id: &str, extra: Value) -> AskOpenRequest {
    let mut request = json!({"questions":[{"header":"Permission","question":"Run ls",
        "options":[{"label":"Allow once"},{"label":"Reject"}]}],"about":{"class":"security"}});
    if let (Some(request), Value::Object(extra)) = (request.as_object_mut(), extra) {
        request.extend(extra);
    }
    serde_json::from_value(json!({
        "session_id": "s1", "turn_id": turn_id, "question_id": "q", "request": request
    }))
    .unwrap()
}

async fn cards(stack: &Stack) -> Vec<crate::ask_store::Entry> {
    crate::ask_store::list(
        &stack.deps,
        crate::ask_store::ListRequest {
            session_id: Some("s1".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .entries
}

#[test]
fn the_ask_open_request_tolerates_engine_keys() {
    let req: AskOpenRequest = serde_json::from_value(json!({
        "_caller_worker_id": "w1", "session_id": "s1", "turn_id": "t1", "question_id": "q",
        "request": {"questions":[{"header":"Permission","question":"Run ls",
            "options":[{"label":"Allow once"},{"label":"Reject"}]}]}
    }))
    .unwrap();
    assert_eq!(req.question_id, "q");
}

// Prevents: a worker's card stored without where its answer goes, so the
// answer would start an iii turn on a foreign session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ask_open_stores_the_entry_for_the_live_turn() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;

    let card = ask_open(&stack.deps, ask_open_req(&turn, json!({})))
        .await
        .unwrap();

    assert_eq!(card.status, crate::ask::AskStatus::AwaitingAnswer);
    assert_eq!(
        (
            card.session_id.as_str(),
            card.turn_id.as_str(),
            card.question_id.as_str()
        ),
        ("s1", turn.as_str(), "q")
    );
    assert_eq!(card.questions[0].header, "Permission");
    let entries = cards(&stack).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].deliver_to.as_deref(), Some("acp-fake"));
    assert_eq!(entries[0].state, crate::ask_store::AskState::Open);
    assert_eq!(entries[0].turn_id, turn);
}

// Prevents: a second open of a question id answered as if shown while the
// first card stays (`harness::ask::list` then disagrees with the answer), or
// a closed card reported as awaiting an answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_open_of_a_question_id_is_a_retry_or_refused() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    let open = |plain: &str| {
        ask_open_req(
            &turn,
            json!({"permission": {"v": 2, "kind": "shell", "plain": plain}}),
        )
    };

    let first = ask_open(&stack.deps, open("Run ls")).await.unwrap();
    let retry = ask_open(&stack.deps, open("Run ls")).await.unwrap();
    assert_eq!(retry, first, "the same open answers the same card");
    let other = ask_open(&stack.deps, open("Run rm -rf build"))
        .await
        .unwrap_err();
    assert_eq!(
        other.rejected_code().as_deref(),
        Some("ask.question_id_taken"),
        "{other}"
    );
    let entries = cards(&stack).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].card.permission.as_ref().unwrap()["plain"],
        "Run ls"
    );

    crate::ask_store::withdraw(
        &stack.deps,
        crate::ask_store::WithdrawRequest {
            session_id: "s1".into(),
            question_id: "q".into(),
            reason: None,
            detail: None,
        },
    )
    .await
    .unwrap();
    let closed = ask_open(&stack.deps, open("Run ls")).await.unwrap_err();
    assert_eq!(
        closed.rejected_code().as_deref(),
        Some("ask.question_closed"),
        "{closed}"
    );
}

// Prevents: a worker's permission card reaching the apps as a bare question,
// or one carrying two kinds or an oversized object (permission-requests D10).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ask_open_keeps_one_v2_object_of_at_most_16_kib() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    let permission = json!({"v": 2, "kind": "shell", "plain": "Run ls"});

    let card = ask_open(
        &stack.deps,
        ask_open_req(&turn, json!({ "permission": permission })),
    )
    .await
    .unwrap();

    let echoed = serde_json::to_value(&card).unwrap();
    assert_eq!(echoed["permission"], permission);
    assert_eq!(
        cards(&stack).await[0]
            .card
            .permission
            .clone()
            .map(Value::Object),
        Some(permission)
    );
    // A held message goes the same way, whole (held-messages §1).
    let held = json!({"v": 1, "sender": {"name": "Release checklist"},
        "body": "The staging build is ready.", "complete": true});
    let mut req = ask_open_req(&turn, json!({ "held_message": held }));
    req.question_id = "cc_msg_1".into();
    let card = ask_open(&stack.deps, req).await.unwrap();
    assert_eq!(serde_json::to_value(&card).unwrap()["held_message"], held);
    for (extra, why) in [
        (
            json!({"permission": {"v": 2}, "held_message": {"v": 1}}),
            "at most one of",
        ),
        (
            json!({"permission": {"v": 2}, "trust": {"v": 2}}),
            "at most one of",
        ),
        (
            json!({"terminal": {"v": 1, "dialog": "x".repeat(crate::ask::MAX_CARD_OBJECT_BYTES)}}),
            "terminal must be at most",
        ),
    ] {
        let mut req = ask_open_req(&turn, extra);
        req.question_id = "q2".into();
        let refused = ask_open(&stack.deps, req).await.unwrap_err();
        assert!(
            matches!(&refused, HarnessError::InvalidRequest(m) if m.contains(why)),
            "{refused}"
        );
    }
    assert_eq!(cards(&stack).await.len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ask_open_refuses_a_stale_turn_or_an_iii_session() {
    let stack = Stack::new().await.with_fake_worker().await;
    let iii = ask_open(&stack.deps, ask_open_req("t1", json!({})))
        .await
        .unwrap_err();
    assert_eq!(
        iii.rejected_code().as_deref(),
        Some("not_foreign_session"),
        "{iii}"
    );

    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    let other = ask_open(&stack.deps, ask_open_req("t-other", json!({})))
        .await
        .unwrap_err();
    assert_eq!(
        other.rejected_code().as_deref(),
        Some("stale_turn"),
        "{other}"
    );

    let invalid = ask_open(&stack.deps, ask_open_req(&turn, json!({"questions": []})))
        .await
        .unwrap_err();
    assert!(
        matches!(&invalid, HarnessError::InvalidRequest(m) if m.contains("questions")),
        "{invalid}"
    );
    let expiring = ask_open(
        &stack.deps,
        ask_open_req(&turn, json!({"expires_in_min": 5})),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&expiring, HarnessError::InvalidRequest(m)
            if m == "A harness worker's question cannot expire: its request ends with the turn"),
        "{expiring}"
    );
    assert!(cards(&stack).await.is_empty());
}

// Prevents: the second of two sub-agents that ask for a permission left with
// no card: the first one's card ended the turn, none starts while it waits,
// and the open was refused as stale_turn (Claude Code then asked in its
// terminal alone, 2026-12-24).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ask_open_takes_the_last_turn_while_another_card_of_the_worker_waits() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    let open = |turn: &str, question: &str| {
        let mut req = ask_open_req(turn, json!({}));
        req.question_id = question.into();
        req
    };
    let ended = |turn: &str| {
        report_req(json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" }))
    };
    ask_open(&stack.deps, open(&turn, "q1")).await.unwrap();
    report(&stack.deps, ended(&turn)).await.unwrap();

    let second = ask_open(&stack.deps, open(&turn, "q2")).await.unwrap();
    assert_eq!(second.turn_id, turn);
    // Another worker's card opens none for this one.
    let waits = |namespace| crate::ask_store::waits_on_worker(&stack.deps, "s1", namespace);
    assert!(waits("acp-fake").await.unwrap());
    assert!(!waits("claude-code").await.unwrap());
    // Another turn ran since: its cards go there, never to an earlier one.
    let next = start(&stack, "and this?").await;
    report(&stack.deps, ended(&next)).await.unwrap();
    ask_open(&stack.deps, open(&next, "q3")).await.unwrap();
    let states: Vec<(String, String)> = cards(&stack)
        .await
        .into_iter()
        .filter(|card| card.is_open())
        .map(|card| (card.question_id, card.turn_id))
        .collect();
    assert_eq!(
        states,
        [
            ("q1".into(), turn.clone()),
            ("q2".into(), turn.clone()),
            ("q3".into(), next.clone())
        ]
    );
    let refused = |error: HarnessError| error.rejected_code();
    let earlier = ask_open(&stack.deps, open(&turn, "q4")).await.unwrap_err();
    assert_eq!(refused(earlier).as_deref(), Some("stale_turn"));

    // With none waiting, a turn that ended takes no card.
    for question in ["q1", "q2", "q3"] {
        crate::ask_store::withdraw(
            &stack.deps,
            serde_json::from_value(json!({ "session_id": "s1", "question_id": question })).unwrap(),
        )
        .await
        .unwrap();
    }
    let ended = ask_open(&stack.deps, open(&next, "q5")).await.unwrap_err();
    assert_eq!(refused(ended).as_deref(), Some("stale_turn"));
}

// Prevents: a card read as "Claude Code's hook is gone" when its turn only
// failed to start or was refused: hook_gone is the liveness check's end
// alone.
#[test]
fn only_a_gone_worker_withdraws_with_hook_gone() {
    use crate::ask_store::WithdrawReason::{HookGone, TurnStopped};
    let end = |status: TurnStatus, notice: Option<&str>| TurnEnd {
        status,
        reason: None,
        result_error: None,
        error_notice: notice.map(str::to_owned),
        context: None,
        harness_ended: true,
        failure: None,
        phase: None,
        detail: None,
        undelivered: false,
        earlier: None,
        refused: false,
    };
    assert_eq!(
        withdraw_reason(&end(TurnStatus::Failed, Some("harness_worker_gone"))),
        HookGone
    );
    for (status, notice) in [
        (TurnStatus::Failed, Some("harness_start_failed")),
        (TurnStatus::Failed, Some("account_unavailable")),
        (TurnStatus::Failed, None),
        (TurnStatus::Cancelled, None),
    ] {
        assert_eq!(
            withdraw_reason(&end(status, notice)),
            TurnStopped,
            "{status:?} {notice:?}"
        );
    }
}

// Prevents: a card left open forever when the harness ends a turn its
// worker cannot end itself, so it cannot withdraw its own card.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_the_harness_ends_withdraws_its_open_card() {
    let open = |turn: &str| ask_open_req(turn, json!({}));
    let settled = |stack: &Stack| stack.calls(crate::events::ON_ASK_SETTLED_FN);
    // The open questions the turn's end announces: the ones left after the
    // withdrawal.
    let announced = |stack: &Stack| {
        let ends = stack.calls(crate::events::ON_TURN_COMPLETED_FN);
        assert_eq!(ends.len(), 1, "{ends:?}");
        ends[0]["open_asks"].clone()
    };

    // The worker is gone for 30 s. An earlier turn's card is not this
    // end's to withdraw.
    let stack = Stack::new().await;
    foreign_session(&stack);
    put(&stack, &running("t1")).await;
    for (turn, question) in [("t0", "earlier"), ("t1", "q")] {
        crate::ask_store::accept_with(
            &stack.deps,
            "s1",
            turn,
            question,
            &open(turn).request.ask,
            Some("acp-fake".into()),
        )
        .await
        .unwrap();
    }
    liveness_pass(&stack.deps, T, ABSENCE_GRACE_MS).await;
    let gone = liveness_pass(&stack.deps, T + 30_000, ABSENCE_GRACE_MS).await;
    assert_eq!(gone.finalized, 1);
    let states: Vec<(String, crate::ask_store::AskState)> = cards(&stack)
        .await
        .into_iter()
        .map(|card| (card.question_id, card.state))
        .collect();
    assert_eq!(
        states,
        [
            ("earlier".into(), crate::ask_store::AskState::Open),
            ("q".into(), crate::ask_store::AskState::Withdrawn)
        ]
    );
    assert_eq!(settled(&stack).len(), 1);
    assert_eq!(settled(&stack)[0]["outcome"], "withdrawn");
    // Its worker went away: its agent stopped asking.
    assert_eq!(
        settled(&stack)[0]["withdraw"],
        json!({"reason": "hook_gone"})
    );
    assert_eq!(announced(&stack), 1);
    drop(stack);

    // The Stop deadline passes without a report.
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    ask_open(&stack.deps, open(&turn)).await.unwrap();
    stop_with_deadline(&stack.deps, &stop_req(None), None, 50)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(stack.record("s1").await.status, TurnStatus::Cancelled);
    assert_eq!(
        cards(&stack).await[0].state,
        crate::ask_store::AskState::Withdrawn
    );
    assert_eq!(settled(&stack).len(), 1);
    assert_eq!(
        cards(&stack).await[0]
            .withdraw
            .as_ref()
            .and_then(|w| w.reason),
        Some(crate::ask_store::WithdrawReason::TurnStopped)
    );
    assert_eq!(announced(&stack), 0);
    drop(stack);

    // The worker reports the end: it withdraws its own card.
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    ask_open(&stack.deps, open(&turn)).await.unwrap();
    report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" })),
    )
    .await
    .unwrap();
    assert_eq!(
        cards(&stack).await[0].state,
        crate::ask_store::AskState::Open
    );
    assert!(settled(&stack).is_empty());
    assert_eq!(announced(&stack), 1);
}

// Prevents: a turn that ended on a question announced with none open (the
// board moves its card on, a runner takes the turn as the end) because the
// count could not be read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_end_whose_open_questions_cannot_be_counted_announces_one() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    ask_open(&stack.deps, ask_open_req(&turn, json!({})))
        .await
        .unwrap();

    stack.data.lock().unwrap().fail_ask_list = true;
    report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" })),
    )
    .await
    .unwrap();

    // The turn still ends: nothing would end it again.
    assert_eq!(stack.record("s1").await.status, TurnStatus::Completed);
    let ends = stack.calls(crate::events::ON_TURN_COMPLETED_FN);
    assert_eq!(ends.len(), 1, "{ends:?}");
    assert_eq!(ends[0]["open_asks"], 1);
}

// Prevents: the end of a turn that is never announced (a parent agent waiting
// on its sub-agent, a board card and a runner are never told) because the
// queue could not be read after the turn was written as ended. The worker's
// resend is answered `stale`, so nothing announced it later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_end_whose_queue_cannot_be_read_is_announced_and_keeps_its_messages() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "first").await;
    start(&stack, "second").await;
    let waiting = queued_entries(&stack).await;
    assert_eq!(waiting.len(), 1);

    stack.data.lock().unwrap().fail_queue_list = true;
    let ack = report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" })),
    )
    .await
    .unwrap();
    assert!(ack.ok);
    stack.data.lock().unwrap().fail_queue_list = false;

    assert_eq!(stack.record("s1").await.status, TurnStatus::Completed);
    let ends = stack.calls(crate::events::ON_TURN_COMPLETED_FN);
    assert_eq!(ends.len(), 1, "{ends:?}");
    // No queued message starts now, so nothing continues the turn.
    assert_eq!(ends[0]["terminal"], true);
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 1);
    // The message is kept: it starts when the session's next turn ends.
    assert_eq!(queued_entries(&stack).await, waiting);

    let third = start(&stack, "third").await;
    report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": third, "kind": "completed" })),
    )
    .await
    .unwrap();
    let turns = stack.calls("acp-fake::harness::turn");
    assert_eq!(turns.len(), 3, "{turns:?}");
    assert_eq!(turns[2]["user_entry_id"], waiting[0].as_str());
    assert!(queued_entries(&stack).await.is_empty());
}

// Prevents: an ended turn's card left open and answerable because a page of
// earlier turns' open cards (sorted before it) hid it from the withdrawal.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_the_harness_ends_withdraws_its_card_behind_many_older_ones() {
    let stack = Stack::new().await;
    foreign_session(&stack);
    put(&stack, &running("t1")).await;
    let ask = ask_open_req("t0", json!({})).request.ask;
    for n in 0..201 {
        crate::ask_store::accept_with(
            &stack.deps,
            "s1",
            "t0",
            &format!("a{n:03}"),
            &ask,
            Some("acp-fake".into()),
        )
        .await
        .unwrap();
    }
    crate::ask_store::accept_with(&stack.deps, "s1", "t1", "q", &ask, Some("acp-fake".into()))
        .await
        .unwrap();
    liveness_pass(&stack.deps, T, ABSENCE_GRACE_MS).await;
    let gone = liveness_pass(&stack.deps, T + 30_000, ABSENCE_GRACE_MS).await;
    assert_eq!(gone.finalized, 1);
    let entries = crate::ask_store::all(&stack.deps).await.unwrap();
    let state = |question: &str| {
        entries
            .iter()
            .find(|e| e.question_id == question)
            .map(|e| e.state)
    };
    assert_eq!(state("q"), Some(crate::ask_store::AskState::Withdrawn));
    assert_eq!(state("a000"), Some(crate::ask_store::AskState::Open));
    assert_eq!(state("a200"), Some(crate::ask_store::AskState::Open));
}

fn direct_observe_req(value: Value) -> crate::functions::observe::DirectObserveRequest {
    serde_json::from_value(value).unwrap()
}

// Prevents: an agent another harness runs that can never leave an observer for its
// own conversation (it reaches iii only through the CLI, outside any turn).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_direct_observer_for_a_foreign_session_starts_a_turn_in_its_worker() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let observed = crate::functions::observe::direct_observe(
        &stack.deps,
        direct_observe_req(json!({
            "session_id": "s1", "function_id": "state::on-changed", "namespace": "default",
            "filters": { "input.scope": { "$eq": "run" } }, "label": "run done",
            "lifecycle": { "expires_in_ms": 60_000 }, "_caller_worker_id": "cli"
        })),
    )
    .await
    .unwrap();
    let binding = stack
        .deps
        .bindings()
        .await
        .get(&observed.observer_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(binding.owner.session_id, "s1");
    assert_eq!(binding.target.function_id, crate::functions::SEND_ID);
    // No iii turn to take a policy from: the one every parentless direct call gets.
    assert_eq!(
        binding.capability,
        WorkerConfig::default().default_functions
    );

    let delivered = crate::functions::observer_deliver::handle(
        &stack.deps,
        json!({ "scope": "run", "key": "k" }),
        Some(json!({ "__binding": observed.observer_id })),
        None,
    )
    .await
    .unwrap();
    assert!(delivered.delivered, "{delivered:?}");
    let turns = stack.calls("acp-fake::harness::turn");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["session_id"], "s1");
    assert!(
        turns[0]["message"].to_string().contains("run done"),
        "{}",
        turns[0]["message"]
    );
    let notification = stack
        .appended("s1")
        .into_iter()
        .find(|e| e["entry_id"] == turns[0]["user_entry_id"])
        .expect("the notification is in the transcript");
    assert_eq!(notification["origin"]["notification"], true);
    assert_eq!(stack.record("s1").await.status, TurnStatus::Running);
}

// Prevents: a notification that lands mid-turn and never runs, or runs as if a person
// typed it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_notification_during_a_foreign_turn_runs_after_it() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "first").await;
    let origin = json!({ "notification": true, "binding": "sub_1" });
    let outcome = crate::functions::send::inject(
        &stack.deps,
        "s1",
        AgentMessage::user_text("[notification] done"),
        Some("e_fire_1"),
        Some(&origin),
    )
    .await
    .unwrap();
    assert!(outcome.queued);
    assert_eq!(outcome.turn_id, turn);
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 1);

    report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" })),
    )
    .await
    .unwrap();

    let turns = stack.calls("acp-fake::harness::turn");
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1]["user_entry_id"], "e_fire_1");
    let notification = stack
        .appended("s1")
        .into_iter()
        .find(|e| e["entry_id"] == "e_fire_1")
        .unwrap();
    assert_eq!(notification["origin"], origin);
}

// Prevents: a direct observe that names no session, or one that does not exist.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_direct_observe_names_an_existing_session() {
    let stack = Stack::new().await;
    stack.data.lock().unwrap().gone = true;
    let body = json!({ "function_id": "state::on-changed", "namespace": "default" });
    let err = crate::functions::observe::direct_observe(&stack.deps, direct_observe_req(body))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("needs `session_id`"), "{err}");
    let err = crate::functions::observe::direct_observe(
        &stack.deps,
        direct_observe_req(json!({
            "session_id": "s-none", "function_id": "state::on-changed", "namespace": "default"
        })),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(err.contains("session `s-none` does not exist"), "{err}");
}

// Prevents: an observer that notifies an iii session that never ran a turn, which could only
// fail at delivery (no model to run it on).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_direct_observer_for_an_iii_session_without_a_turn_is_refused() {
    let stack = Stack::new().await;
    let err = crate::functions::observe::direct_observe(
        &stack.deps,
        direct_observe_req(json!({
            "session_id": "s1", "function_id": "state::on-changed", "namespace": "default"
        })),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(err.contains("has never run a turn"), "{err}");
}

// Prevents: a model that names another session in an in-turn observe and gets
// its observer bound there; the turn's own session is the only owner.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_in_turn_observe_ignores_a_session_id_it_names() {
    let stack = Stack::new().await;
    let policy = crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
        allow: vec!["*".into()],
        ..Default::default()
    }));
    let result = crate::functions::observe::invoke(
        &stack.deps,
        &stack.deps.engine().await,
        &policy,
        crate::functions::observe::OBSERVE_ID,
        None,
        &json!({
            "session_id": "victim", "function_id": "state::on-changed", "namespace": "default",
            "lifecycle": { "expires_in_ms": 60_000 }
        }),
        "caller",
        true,
        None,
    )
    .await;
    assert!(!result.is_error, "{:?}", result.details);
    let id = result.details["observer_id"].as_str().unwrap();
    let binding = stack.deps.bindings().await.get(id).await.unwrap().unwrap();
    assert_eq!(binding.owner.session_id, "caller");
    assert_eq!(
        binding.target.payload.as_ref().unwrap()["session_id"],
        "caller"
    );
}

async fn try_notice(
    stack: &Stack,
    entry_id: &str,
) -> Result<crate::functions::send::StartOutcome, HarnessError> {
    crate::functions::send::inject(
        &stack.deps,
        "s1",
        AgentMessage::user_text("[notification] condition failed"),
        Some(entry_id),
        Some(&json!({ "notification": true, "binding": "sub_1" })),
    )
    .await
}

async fn notice(stack: &Stack, entry_id: &str) -> crate::functions::send::StartOutcome {
    try_notice(stack, entry_id).await.unwrap()
}

// Prevents: a once-per-binding notice (or a redelivered fire) that runs one
// paid foreign turn per repeat, queued or not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repeated_notification_runs_one_foreign_turn() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "first").await;
    assert!(notice(&stack, "e_condfail_sub_1").await.queued);
    assert!(notice(&stack, "e_condfail_sub_1").await.queued);
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);

    report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" })),
    )
    .await
    .unwrap();
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 2);

    let next = stack.record("s1").await.turn_id;
    report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": next, "kind": "completed" })),
    )
    .await
    .unwrap();
    let again = notice(&stack, "e_condfail_sub_1").await;
    assert!(again.deduplicated);
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 2);
}

// Prevents: a notice whose entry landed in the transcript but whose turn never
// started, then deduplicated on every repeat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notification_whose_launch_failed_runs_on_a_repeat() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    stack.data.lock().unwrap().fail_record_swap = true;
    assert!(try_notice(&stack, "e_condfail_sub_1").await.is_err());
    assert!(
        stack
            .appended("s1")
            .iter()
            .any(|e| e["entry_id"] == "e_condfail_sub_1")
    );
    assert!(stack.calls("acp-fake::harness::turn").is_empty());

    stack.data.lock().unwrap().fail_record_swap = false;
    let again = notice(&stack, "e_condfail_sub_1").await;
    assert!(!again.deduplicated);
    let turns = stack.calls("acp-fake::harness::turn");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["user_entry_id"], "e_condfail_sub_1");
    assert!(notice(&stack, "e_condfail_sub_1").await.deduplicated);
}

// Prevents: a queued notice a failed drain left behind that runs a second
// turn after a repeat of it already ran one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repeat_of_a_notice_a_failed_drain_left_queued_runs_one_turn() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "first").await;
    assert!(notice(&stack, "e_condfail_sub_1").await.queued);
    stack.data.lock().unwrap().fail_append = true;
    let _ = report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" })),
    )
    .await;
    stack.data.lock().unwrap().fail_append = false;
    assert_eq!(stack.record("s1").await.status, TurnStatus::Completed);
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);

    let again = notice(&stack, "e_condfail_sub_1").await;
    assert!(!again.queued && !again.deduplicated);
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 2);
    report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": again.turn_id, "kind": "completed" })),
    )
    .await
    .unwrap();
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 2);
    assert!(
        crate::state::list_queued(&stack.deps.iii, "s1", 1000)
            .await
            .unwrap()
            .is_empty()
    );
}

// Prevents: a notification lost while the owning worker restarts under a running
// turn; the queue needs no route.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notification_queues_while_the_running_turns_worker_is_gone() {
    let stack = Stack::new().await;
    foreign_session(&stack);
    put(&stack, &running("t1")).await;
    let outcome = notice(&stack, "e_fire_sub_1_0").await;
    assert!(outcome.queued);
    assert_eq!(outcome.turn_id, "t1");
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000)
        .await
        .unwrap();
    assert_eq!(rows[0].entry_id, "e_fire_sub_1_0");
}

// Prevents: a post-turn validator bound to a session whose turns never run one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_direct_post_turn_observe_on_a_foreign_session_is_refused() {
    let stack = Stack::new().await;
    foreign_session(&stack);
    let err = crate::functions::observe::direct_observe(
        &stack.deps,
        direct_observe_req(json!({
            "session_id": "s1", "function_id": crate::hooks::ON_POST_TURN_FN,
            "target": { "function_id": "fp::pipe" }
        })),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(err.contains("never run a post-turn validator"), "{err}");
}

// Prevents: a direct call and the session's own agent getting different answers
// for one validator.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_validator_made_by_a_direct_call_is_held_to_the_same() {
    let stack = Stack::new().await;
    let observe = || {
        crate::functions::observe::direct_observe(
            &stack.deps,
            direct_observe_req(json!({
                "session_id": "s1", "function_id": crate::hooks::ON_POST_TURN_FN,
                "target": { "function_id": "fp::pipe" }, "_caller_worker_id": "cli"
            })),
        )
    };
    stack.data.lock().unwrap().verdict = json!("needs_approval");
    let err = observe().await.unwrap_err().to_string();
    assert!(err.contains("`fp::pipe` is `needs_approval`"), "{err}");

    stack.data.lock().unwrap().verdict = json!("allow");
    let id = observe().await.unwrap().observer_id;
    assert!(crate::ids::is_agents_validator(&id), "{id}");
    assert_eq!(stack.deps.hooks.owner_of(&id).as_deref(), Some("s1"));
    let asked = stack.calls("approval::evaluate");
    assert_eq!(asked.len(), 2);
    assert!(asked.iter().all(|asked| asked["session_id"] == "s1"));
}

// Prevents: an agent another harness runs that spawns an iii sub-agent naming
// its own session as the parent and is never notified when the child ends. The
// report a direct spawn creates (no parent turn) reaches it through its worker.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_direct_spawns_child_report_notifies_a_foreign_parent_once() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let link = crate::types::turn::ParentLink {
        session_id: "s1".into(),
        turn_id: "e_spawn_1".into(),
        function_call_id: "c1".into(),
    };
    let added = crate::child_report::add_report(&stack.deps, &link, None, "c1", "Reader")
        .await
        .unwrap();
    assert_eq!(
        added.report(),
        crate::child_report::Report::On(crate::child_report::Mode::All)
    );
    let mut child = crate::types::turn::tests::record();
    child.session_id = "c1".into();
    child.turn_id = "t-c1".into();
    child.status = TurnStatus::Completed;
    child.result = Some(json!("42"));
    child.updated_at = AgentMessage::now_ms() + 1;
    child.exchange_finished = true;
    child.display_parent_session_id = Some("s1".into());
    crate::state::put_turn(&stack.deps.iii, &child, 1000)
        .await
        .unwrap();

    let id = crate::ids::child_report_binding_id("e_spawn_1", "c1");
    let delivered = crate::child_report::catch_up(&stack.deps, &id)
        .await
        .unwrap();
    assert!(delivered.delivered, "{delivered:?}");
    assert!(
        crate::child_report::catch_up(&stack.deps, &id)
            .await
            .is_none()
    );
    let turns = stack.calls("acp-fake::harness::turn");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["session_id"], "s1");
    let notification = stack
        .appended("s1")
        .into_iter()
        .find(|e| e["entry_id"] == turns[0]["user_entry_id"])
        .expect("the report is in the transcript");
    let text = notification["message"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(
        text.starts_with("[notification] child Reader finished: session c1"),
        "{text}"
    );
    assert_eq!(notification["origin"]["notification"], true);
}

fn handoff_path() -> Vec<Value> {
    vec![
        json!({"entry_id": "e1", "message": {"role": "user", "content": [{"type": "text", "text": "Fix it."}], "timestamp": 0}}),
        json!({"entry_id": "e2", "message": {"role": "assistant", "content": [{"type": "function_call", "id": "q1",
            "function_id": "harness::ask", "arguments": {"questions": [{"header": "Fix", "question": "Patch or rewrite?"}]}}],
            "stop_reason": "function_call", "model": "m", "provider": "acp-fake", "timestamp": 0}}),
        json!({"entry_id": "e3", "message": {"role": "user", "content": [{"type": "text", "text": "Go."}], "timestamp": 0}}),
    ]
}
async fn handoff_render(
    stack: &Stack,
    before: &str,
) -> Result<Option<crate::handoff::Handoff>, HarnessError> {
    let req = crate::handoff::HandoffRequest {
        session_id: "s1".into(),
        before_entry_id: Some(before.into()),
    };
    let nobody = crate::ask_store::RelayCaller::default();
    crate::handoff::render(&stack.deps, req, &nobody).await
}

// Prevents: the card answer missing from the context, or the read pulling image bytes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handoff_render_reads_the_path_and_the_card_answers() {
    let stack = Stack::new().await;
    {
        let mut data = stack.data.lock().unwrap();
        data.messages.insert("s1".into(), handoff_path());
        data.state.insert((crate::ask_store::SCOPE.into(), "s1/q1".into()), json!({
            "session_id": "s1", "question_id": "q1", "turn_id": "t1",
            "questions": [{"header": "Fix", "question": "Patch or rewrite?", "options": [{"label": "Patch"}, {"label": "Rewrite"}]}],
            "about": {}, "asked_at": 0, "on_expiry": "block", "state": "answered", "outcome": "answered",
            "answer_text": "Fix: Patch"}));
    }
    let rendered = handoff_render(&stack, "e3").await.unwrap().unwrap();
    assert!(rendered.text.contains("[person] e1\nFix it.\n\n[card acp-fake] e2\nquestion: Patch or rewrite?\nanswer: Fix: Patch"), "{}", rendered.text);
    assert_eq!(rendered.omitted, None);
    let read = &stack.calls("session::messages")[0];
    assert_eq!(read["include_image_data"], false);
    assert_eq!(handoff_render(&stack, "e1").await.unwrap(), None);
}

// Prevents: a context lost because the ask store is down, or one silently
// empty because the transcript could not be read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handoff_render_fails_only_when_the_transcript_cannot_be_read() {
    let stack = Stack::new().await;
    {
        let mut data = stack.data.lock().unwrap();
        data.messages.insert("s1".into(), handoff_path());
        data.fail_ask_list = true;
    }
    let rendered = handoff_render(&stack, "e3").await.unwrap().unwrap();
    assert!(
        rendered
            .text
            .contains("question: Patch or rewrite?\nanswer: no recorded answer"),
        "{}",
        rendered.text
    );
    stack.data.lock().unwrap().fail_messages = true;
    assert!(handoff_render(&stack, "e3").await.is_err());
}

// ── Claude Code accounts and retry in a foreign harness (H22, H23) ──

/// A harness that declares `accounts` and `retry`, as provider-claude-code's
/// does, running session `s1`.
async fn claude_harness(metadata: Value, tmux: Value) -> Stack {
    let stack = Stack::new()
        .await
        .with_registry(&["cc-fake::harness::describe", "cc-fake::harness::turn"])
        .await;
    {
        let mut data = stack.data.lock().unwrap();
        data.describe.insert(
            "cc-fake".into(),
            json!({"id":"cc-fake","name":"Claude Code","worker":"provider-claude-code",
                "state":"ready","capabilities":{"stop":true,"accounts":true,"retry":true}}),
        );
        data.harness = json!("cc-fake");
        data.metadata = metadata;
        data.tmux = tmux;
    }
    stack
}

fn tmux_accounts() -> Value {
    json!({"available":true,"global":"main","accounts":[
        {"id":"main","name":"Main"},{"id":"work","name":"Work"}]})
}

async fn verbose_status(stack: &Stack) -> Value {
    let report = status(
        &stack.deps,
        &StatusRequest {
            session_id: "s1".into(),
            verbose: true,
        },
    )
    .await
    .unwrap()
    .unwrap();
    serde_json::to_value(report).unwrap()
}

// Prevents: a Claude Code harness turn that runs on the global account while
// the conversation (or its project) names another one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_with_accounts_gets_the_conversation_s_account() {
    let stack = claude_harness(json!({"claude_account":"work"}), tmux_accounts()).await;

    handle(
        &stack.deps,
        request(
            json!({ "session_id": "s1", "message": "hello", "model": "m",
            "provider": "claude-code" }),
        ),
    )
    .await
    .unwrap();

    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["account"], json!({"id":"work","source":"session"}));
    assert!(turns[0].get("retry").is_none());
    let record = stack.record("s1").await;
    assert_eq!(record.account.as_ref().map(|a| a.id.as_str()), Some("work"));
    assert!(record.accounts && record.retry);
    assert_eq!(
        verbose_status(&stack).await["account"],
        json!({"id":"work","source":"session"})
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_that_names_no_account_follows_the_global_one() {
    for metadata in [json!({}), json!({"claude_account":"global"})] {
        let stack = claude_harness(metadata, tmux_accounts()).await;
        handle(
            &stack.deps,
            request(json!({ "session_id": "s1", "message": "hello" })),
        )
        .await
        .unwrap();
        assert_eq!(
            stack.calls("cc-fake::harness::turn")[0]["account"],
            json!({"id":"main","source":"global"})
        );
    }
}

// ── Codex accounts in a foreign harness (harness-hub W8) ──

/// A harness that declares `account_family: "codex"`, as acp-client's
/// built-in Codex does, running session `s1`; the Codex owner answers
/// `owner` (see [`Data::codex_owner`]).
pub(crate) async fn codex_harness(metadata: Value, owner: Value) -> (Stack, tempfile::TempDir) {
    let mut registry = vec!["acp-codex::harness::describe", "acp-codex::harness::turn"];
    if !owner.is_null() {
        registry.push("provider::openai-codex::accounts::describe");
        registry.push("provider::openai-codex::accounts::list");
    }
    let stack = Stack::new().await.with_registry(&registry).await;
    {
        let mut data = stack.data.lock().unwrap();
        data.describe.insert(
            "acp-codex".into(),
            json!({"id":"acp-codex","name":"Codex","worker":"acp-client","state":"ready",
                "account_family":"codex","capabilities":{"stop":true}}),
        );
        data.harness = json!("acp-codex");
        data.metadata = metadata;
        data.codex_owner = owner;
        data.tmux = tmux_accounts();
    }
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.projects_file_path = dir.path().join("projects.json").to_string_lossy().into();
    crate::configuration::apply_config(&stack.deps.config, cfg).await;
    (stack, dir)
}

fn codex_owner_describe() -> Value {
    json!({"contract":1,"owner":true,"can_own":true,"families":[{"id":"codex","name":"Codex",
        "multi":true,"sign_in":["device_code"],
        "can":{"add":true,"set_default":true,"update":true,"remove":true,"sign_out":false,
            "rules":false,"usage":true,"pin":["conversation","project","window"]},
        "runs":["openai-codex","acp-codex"]}]})
}

/// The Codex owner's list: Personal (built in) and Studio, `default` the
/// default account.
pub(crate) fn codex_accounts(default: Value) -> Value {
    let account = |id: &str, name: &str| {
        json!({"id":id,"name":name,"color":"blue","builtin":id == "default","state":"ok",
            "usage":null,"used_by":{"conversations":0,"windows":0}})
    };
    json!({"contract":1,"harnesses":[{"id":"codex","name":"Codex","owner":"provider-openai-codex",
        "state":"ready","runs":["openai-codex","acp-codex"],"multi":true,"sign_in":["device_code"],
        "can":{"add":true,"set_default":true,"update":true,"remove":true,"sign_out":false,
            "rules":false,"usage":true,"pin":["conversation","project","window"]},
        "default":default,"revision":3,
        "accounts":[account("default","Personal"),account("studio","Studio")],"sign_ins":[]}]})
}

/// A project pinned to Codex's `account`; its id.
async fn codex_project(stack: &Stack, account: &str) -> String {
    let path = stack.deps.cfg().await.projects_file_path.clone();
    let projects = &stack.deps.projects;
    let new = crate::projects::NewProject {
        name: "acme-web".into(),
        color: "teal".into(),
        folders: vec!["/home/dev/acme-web".into()],
        account: None,
        autocompact: None,
        skip_permissions: None,
    };
    let id = projects.create(&path, new, None).await.unwrap().project.id;
    let pin = json!({"mode":"pinned","account_id":account});
    let patch = crate::projects::ProjectPatch {
        accounts: Some(BTreeMap::from([("codex".to_string(), pin)])),
        ..Default::default()
    };
    projects.update(&path, &id, patch, None).await.unwrap();
    id
}

async fn codex_turn(stack: &Stack) -> Vec<Value> {
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello" })),
    )
    .await
    .unwrap();
    stack.calls("acp-codex::harness::turn")
}

// Prevents: a Codex conversation that runs on the default account while it,
// or its project, names another one (harness-hub W8), or one that asks tmux
// (Claude Code's accounts) for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_codex_turn_runs_on_its_conversation_s_project_s_or_the_default_account() {
    let (stack, _dir) = codex_harness(json!({}), codex_accounts(json!("default"))).await;
    let project = codex_project(&stack, "studio").await;
    let cases = [
        (
            json!({"accounts":{"codex":"studio"}}),
            "studio",
            "session",
            "Studio",
        ),
        (
            json!({"project_id": project}),
            "studio",
            "project",
            "Studio",
        ),
        (
            json!({"project_id": project, "accounts":{"codex":"global"}}),
            "default",
            "global",
            "Personal",
        ),
        // Claude Code's choice is another family's.
        (
            json!({"claude_account":"studio"}),
            "default",
            "global",
            "Personal",
        ),
        (json!({}), "default", "global", "Personal"),
    ];
    for (metadata, id, source, name) in cases {
        stack.data.lock().unwrap().metadata = metadata.clone();
        stack.data.lock().unwrap().calls.clear();
        let turns = codex_turn(&stack).await;
        assert_eq!(turns.len(), 1, "{metadata}");
        let expected = json!({"id":id,"source":source,"family":"codex","name":name});
        assert_eq!(turns[0]["account"], expected, "{metadata}");
        let record = stack.record("s1").await;
        assert_eq!(record.account_family.as_deref(), Some("codex"));
        assert_eq!(record.account.as_ref().map(|a| a.id.as_str()), Some(id));
        assert_eq!(verbose_status(&stack).await["account"], expected);
        assert!(stack.calls("tmux::accounts::list").is_empty());
        // The turn ends, so the next one starts.
        let turn_id = record.turn_id.clone();
        report(
            &stack.deps,
            report_req(json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed" })),
        )
        .await
        .unwrap();
    }
}

// Prevents: a Codex turn pinned to an account that is gone (or that can't be
// read) running on another account (D308), or the old Claude Code words.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_codex_turn_pinned_to_an_account_that_is_gone_fails_in_words() {
    let (stack, _dir) = codex_harness(
        json!({"accounts":{"codex":"client"}}),
        codex_accounts(json!("default")),
    )
    .await;
    assert!(codex_turn(&stack).await.is_empty());
    let record = stack.record("s1").await;
    assert_eq!(record.status, TurnStatus::Failed);
    let failure = record.failure.as_ref().unwrap();
    assert_eq!(failure.code, "harness.unknown_account");
    assert!(!failure.retryable);
    let row = stack
        .appended("s1")
        .into_iter()
        .find(|e| e["entry_id"] == format!("e_{}_error", record.turn_id))
        .expect("the failure row");
    assert_eq!(
        row["custom"]["data"]["summary"],
        "The Codex account client no longer exists."
    );

    let (stack, _dir) = codex_harness(json!({"accounts":{"codex":"studio"}}), json!("down")).await;
    assert!(codex_turn(&stack).await.is_empty());
    let record = stack.record("s1").await;
    let failure = record.failure.unwrap();
    assert_eq!(failure.code, "harness.accounts_unavailable");
    assert!(failure.retryable);
    assert_eq!(
        stack.calls("provider::openai-codex::accounts::list").len(),
        2,
        "asked once more"
    );
    let row = stack
        .appended("s1")
        .into_iter()
        .find(|e| e["entry_id"] == format!("e_{}_error", record.turn_id))
        .expect("the failure row");
    assert_eq!(
        row["custom"]["data"]["summary"],
        "The Codex account for this turn could not be decided."
    );
}

// Prevents: a Codex turn failed where no worker holds the Codex accounts
// (today's behaviour: the agent's own sign-in), or a pinned one that runs
// there anyway.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_the_codex_owner_only_a_pinned_codex_turn_fails() {
    let (stack, _dir) = codex_harness(json!({}), Value::Null).await;
    let turns = codex_turn(&stack).await;
    assert_eq!(turns.len(), 1);
    assert!(turns[0].get("account").is_none(), "{}", turns[0]);
    assert!(stack.record("s1").await.account.is_none());

    let (stack, _dir) = codex_harness(json!({"accounts":{"codex":"studio"}}), Value::Null).await;
    assert!(codex_turn(&stack).await.is_empty());
    let failure = stack.record("s1").await.failure.unwrap();
    assert_eq!(failure.code, "harness.accounts_unavailable");

    // A default the owner can't name yet: no account, as before.
    let (stack, _dir) = codex_harness(json!({}), codex_accounts(Value::Null)).await;
    let turns = codex_turn(&stack).await;
    assert_eq!(turns.len(), 1);
    assert!(turns[0].get("account").is_none(), "{}", turns[0]);
}

// Prevents: a Codex turn that runs on Codex's own sign-in while the
// conversation reads the default account's name (harness-hub W8, D479): the
// owner left after it listed Studio as the default. One whose last default
// was the built-in account, or that was never heard, runs as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_codex_turn_whose_owner_left_runs_on_the_built_in_account_and_says_so() {
    let (stack, _dir) = codex_harness(json!({}), codex_accounts(json!("studio"))).await;
    let turns = codex_turn(&stack).await;
    assert_eq!(turns[0]["account"]["id"], "studio");
    let turn_id = stack.record("s1").await.turn_id;
    let done = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed" });
    report(&stack.deps, report_req(done)).await.unwrap();

    // The owner goes (a restart, say): no worker holds the family now.
    let stack = stack
        .with_registry(&["acp-codex::harness::describe", "acp-codex::harness::turn"])
        .await;
    stack.data.lock().unwrap().calls.clear();
    let turns = codex_turn(&stack).await;
    assert_eq!(turns.len(), 1);
    let why = "Codex's accounts didn't answer; this ran on the built-in sign-in.";
    let expected =
        json!({"id":"default","source":"fallback","family":"codex","name":"Personal","why":why});
    assert_eq!(turns[0]["account"], expected);
    assert_eq!(verbose_status(&stack).await["account"], expected);
    let record = stack.record("s1").await;
    assert_eq!(
        record.account.as_ref().map(|a| a.id.as_str()),
        Some("default")
    );
    assert!(record.failure.is_none());

    // A pin is never kept on the built-in account instead.
    let turn_id = record.turn_id.clone();
    let done = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed" });
    report(&stack.deps, report_req(done)).await.unwrap();
    stack.data.lock().unwrap().metadata = json!({"accounts":{"codex":"studio"}});
    stack.data.lock().unwrap().calls.clear();
    assert!(codex_turn(&stack).await.is_empty());
    let failure = stack.record("s1").await.failure.unwrap();
    assert_eq!(failure.code, "harness.accounts_unavailable");

    // Its last default was the built-in account: as before, no account.
    let (stack, _dir) = codex_harness(json!({}), codex_accounts(json!("default"))).await;
    codex_turn(&stack).await;
    let turn_id = stack.record("s1").await.turn_id;
    let done = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed" });
    report(&stack.deps, report_req(done)).await.unwrap();
    let stack = stack
        .with_registry(&["acp-codex::harness::describe", "acp-codex::harness::turn"])
        .await;
    stack.data.lock().unwrap().calls.clear();
    let turns = codex_turn(&stack).await;
    assert!(turns[0].get("account").is_none(), "{}", turns[0]);
}

// Prevents: a turn its worker ran on Codex's own sign-in (an owner too old
// to name Studio's folder) kept as Studio's in the record and the status
// (CodeRabbit on #2495, D479).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_its_worker_ran_on_the_built_in_account_is_recorded_so() {
    let (stack, _dir) = codex_harness(json!({}), codex_accounts(json!("studio"))).await;
    let turns = codex_turn(&stack).await;
    assert_eq!(turns[0]["account"]["id"], "studio");
    let turn_id = stack.record("s1").await.turn_id;
    let why = "The worker that holds the Codex accounts doesn't name their folders (update provider-openai-codex); this ran on the built-in sign-in.";
    let ran = json!({"id": "default", "why": why});
    let progress =
        json!({ "session_id": "s1", "turn_id": turn_id, "kind": "progress", "account": ran });
    report(&stack.deps, report_req(progress)).await.unwrap();
    let expected =
        json!({"id":"default","source":"fallback","family":"codex","name":"Personal","why":why});
    assert_eq!(verbose_status(&stack).await["account"], expected);
    let done =
        json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed", "account": ran });
    report(&stack.deps, report_req(done)).await.unwrap();
    let record = stack.record("s1").await;
    assert_eq!(
        serde_json::to_value(record.account.unwrap().public()).unwrap(),
        expected
    );

    // A worker that ran it on the turn's own account changes nothing.
    stack.data.lock().unwrap().calls.clear();
    codex_turn(&stack).await;
    let turn_id = stack.record("s1").await.turn_id;
    let same = json!({"id": "studio"});
    let done =
        json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed", "account": same });
    report(&stack.deps, report_req(done)).await.unwrap();
    let account = stack.record("s1").await.account.unwrap();
    assert_eq!(
        (account.id.as_str(), account.source),
        ("studio", crate::accounts::AccountSource::Global)
    );
}

// Prevents: a Codex turn decided from a listing its owner couldn't read
// (`unavailable`, no default, no accounts): an unpinned one ran on Codex's
// own sign-in, a pinned one failed for good as unknown (CodeRabbit on #2495).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_codex_owner_that_can_t_read_its_accounts_fails_the_turn_for_now() {
    let mut unreadable = codex_accounts(Value::Null);
    let family = &mut unreadable["harnesses"][0];
    family["state"] = json!("unavailable");
    family["detail"] = json!("The accounts file can't be read.");
    family["error"] = json!({"code":"failed","message":"The accounts file can't be read."});
    family["accounts"] = json!([]);
    for metadata in [json!({}), json!({"accounts":{"codex":"studio"}})] {
        let (stack, _dir) = codex_harness(metadata.clone(), unreadable.clone()).await;
        assert!(codex_turn(&stack).await.is_empty(), "{metadata}");
        let record = stack.record("s1").await;
        let failure = record.failure.unwrap();
        assert_eq!(failure.code, "harness.accounts_unavailable", "{metadata}");
        assert!(failure.retryable, "{metadata}");
        // Nothing remembered from it: no fallback reads its missing default.
        assert!(stack.deps.accounts_facade.last_listed("codex").is_none());
    }
}

// Prevents: a harness that declares neither `accounts` nor a family handed
// one, or the Codex owner asked for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_of_no_family_never_asks_the_codex_owner() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    {
        let mut data = stack.data.lock().unwrap();
        data.codex_owner = codex_accounts(json!("default"));
        data.metadata = json!({"accounts":{"codex":"studio"}});
    }
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello" })),
    )
    .await
    .unwrap();
    assert!(
        stack
            .calls("provider::openai-codex::accounts::list")
            .is_empty()
    );
    let turn = &stack.calls("acp-fake::harness::turn")[0];
    assert!(turn.get("account").is_none(), "{turn}");
}

// Prevents: a turn failed, or handed a made-up account, where no tmux runs
// accounts: the worker keeps its own sign-in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_tmux_the_turn_gets_no_account() {
    let stack = claude_harness(json!({"claude_account":"work"}), Value::Null).await;
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello" })),
    )
    .await
    .unwrap();
    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 1);
    assert!(turns[0].get("account").is_none(), "{}", turns[0]);
    assert_eq!(stack.record("s1").await.status, TurnStatus::Running);
}

// Prevents: tmux asked for a harness that does not run accounts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_without_accounts_never_asks_tmux() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    stack.data.lock().unwrap().tmux = tmux_accounts();
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello" })),
    )
    .await
    .unwrap();
    assert!(stack.calls("tmux::accounts::list").is_empty());
    assert!(
        stack.calls("acp-fake::harness::turn")[0]
            .get("account")
            .is_none()
    );
}

// Prevents: a turn pinned to a removed account running on another account's
// quota, or failing without the row the Chat's account card reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pin_to_a_removed_account_fails_before_the_worker_runs() {
    let stack = claude_harness(json!({"claude_account":"gone"}), tmux_accounts()).await;

    let response = handle(
        &stack.deps,
        request(
            json!({ "session_id": "s1", "message": "hello", "model": "m",
            "provider": "claude-code" }),
        ),
    )
    .await
    .unwrap();

    assert!(stack.calls("cc-fake::harness::turn").is_empty());
    let record = stack.record("s1").await;
    assert_eq!(record.turn_id, response.turn_id);
    assert_eq!(record.status, TurnStatus::Failed);
    assert_eq!(record.account.as_ref().map(|a| a.id.as_str()), Some("gone"));
    let row = stack
        .appended("s1")
        .into_iter()
        .find(|e| e["entry_id"] == format!("e_{}_error", record.turn_id))
        .expect("the failure row");
    assert_eq!(row["custom"]["custom_type"], "error");
    let data = &row["custom"]["data"];
    assert_eq!(data["code"], "harness.unknown_account");
    assert_eq!(data["details"], json!({"account":"gone"}));
    assert_eq!(data["retryable"], false);
    assert_eq!(data["phase"], "pre_turn");
    assert_eq!(data["class"], "llm.unknown");
    assert_eq!(data["provider"], "claude-code");
    assert_eq!(data["model"], "m");
    assert_eq!(
        data["summary"],
        "The Claude Code account gone no longer exists."
    );
    let report = verbose_status(&stack).await;
    assert_eq!(report["status"], "failed");
    assert_eq!(report["failure"]["code"], "harness.unknown_account");
    assert_eq!(report["failure"]["details"]["account"], "gone");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accounts_that_cannot_be_read_fail_the_turn_as_retryable() {
    let stack = claude_harness(json!({}), json!("down")).await;
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello" })),
    )
    .await
    .unwrap();

    assert!(stack.calls("cc-fake::harness::turn").is_empty());
    assert_eq!(
        stack.calls("tmux::accounts::list").len(),
        2,
        "asked once more"
    );
    let record = stack.record("s1").await;
    assert_eq!(record.status, TurnStatus::Failed);
    assert!(record.account.is_none());
    let failure = record.failure.unwrap();
    assert_eq!(failure.code, "harness.accounts_unavailable");
    assert!(failure.retryable);
    let row = stack
        .appended("s1")
        .into_iter()
        .find(|e| e["entry_id"] == format!("e_{}_error", record.turn_id))
        .unwrap();
    assert_eq!(row["custom"]["data"]["retryable"], true);
    assert_eq!(row["custom"]["data"]["class"], "llm.transient");
    assert!(
        row["custom"]["data"]["detail"]
            .as_str()
            .unwrap()
            .contains("tmux timed out")
    );
}

async fn fail_by_usage_limit(stack: &Stack, turn_id: &str) {
    let ack = report(
        &stack.deps,
        serde_json::from_value(json!({
            "session_id": "s1", "turn_id": turn_id, "kind": "completed",
            "status": "failed", "reason": "usage limit",
            "failure": {"code":"llm.usage_limit","retryable":false,
                "details":{"usage_limit":true,"window":"five_hour",
                    "resets_at_ms":1_700_000_000_000_u64,"account":"work"}}
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert!(ack.ok);
}

// Prevents: "Continue in" refused on a Claude Code harness conversation, a
// retry that appends a message the person never sent, or one that keeps the
// account that hit its limit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_turn_is_retried_by_its_worker_on_a_new_account() {
    let stack = claude_harness(json!({"claude_account":"work"}), tmux_accounts()).await;
    let first = handle(
        &stack.deps,
        request(
            json!({ "session_id": "s1", "message": "hello", "model": "m",
            "provider": "claude-code", "options": {"thinking_level": "high"} }),
        ),
    )
    .await
    .unwrap();
    fail_by_usage_limit(&stack, &first.turn_id).await;
    let report = verbose_status(&stack).await;
    assert_eq!(report["failure"]["code"], "llm.usage_limit");
    assert_eq!(report["failure"]["details"]["window"], "five_hour");
    let appended = stack.appended("s1").len();
    // The person moves the conversation to the global account.
    stack.data.lock().unwrap().metadata = json!({"claude_account":"main"});

    let retried = crate::accounts::retry(
        &stack.deps,
        crate::accounts::RetryRequest {
            session_id: "s1".into(),
            report_to_parent: None,
        },
    )
    .await
    .unwrap();

    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 2);
    assert_eq!(
        turns[1],
        json!({"session_id":"s1","turn_id":retried.turn_id,"harness":"cc-fake","retry":true,
            "model":"m","provider":"claude-code","thinking_level":"high",
            "cwd": turns[0]["cwd"],
            "account":{"id":"main","source":"session"}})
    );
    assert_eq!(stack.appended("s1").len(), appended, "nothing appended");
    let record = stack.record("s1").await;
    assert_eq!(record.turn_id, retried.turn_id);
    assert_eq!(record.status, TurnStatus::Running);
    assert!(record.failure.is_none());
}

// Prevents: "Continue in" after a pin to a removed account typing "continue"
// into a conversation that never got the person's message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_hands_over_the_message_a_refused_turn_never_delivered() {
    let stack = claude_harness(json!({"claude_account":"gone"}), tmux_accounts()).await;
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello", "model": "m" })),
    )
    .await
    .unwrap();
    assert!(stack.calls("cc-fake::harness::turn").is_empty());
    let user_entry = stack.appended("s1")[0]["entry_id"]
        .as_str()
        .unwrap()
        .to_string();
    let record = stack.record("s1").await;
    assert_eq!(
        record.undelivered_entry_id.as_deref(),
        Some(user_entry.as_str())
    );
    let appended = stack.appended("s1").len();
    // The person picks another account on the card.
    stack.data.lock().unwrap().metadata = json!({"claude_account":"work"});
    let retry = || {
        crate::accounts::retry(
            &stack.deps,
            crate::accounts::RetryRequest {
                session_id: "s1".into(),
                report_to_parent: None,
            },
        )
    };

    let retried = retry().await.unwrap();

    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["turn_id"], retried.turn_id.as_str());
    assert_eq!(turns[0]["user_entry_id"], user_entry.as_str());
    assert_eq!(turns[0]["message"]["content"][0]["text"], "hello");
    assert!(turns[0].get("retry").is_none(), "{}", turns[0]);
    assert_eq!(turns[0]["account"], json!({"id":"work","source":"session"}));
    assert_eq!(stack.appended("s1").len(), appended, "nothing appended");

    // Delivered, a later failure is retried by the worker alone.
    fail_by_usage_limit(&stack, &retried.turn_id).await;
    assert!(stack.record("s1").await.undelivered_entry_id.is_none());
    retry().await.unwrap();
    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1]["retry"], true);
    assert!(turns[1].get("message").is_none());
}

// Prevents: an account's folder deleted under a turn of the Claude Code
// harness, which has no record among iii's own turns.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_turn_keeps_its_account_s_folder() {
    use crate::accounts_facade::conversations::{Taken, reserve};
    let stack = claude_harness(json!({"claude_account":"work"}), tmux_accounts()).await;
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello" })),
    )
    .await
    .unwrap();

    let taken = reserve(&stack.deps, "work").await.unwrap_err();
    assert!(matches!(taken, Taken::Running(1)), "{taken:?}");
    drop(reserve(&stack.deps, "main").await.unwrap());
    let turn_id = stack.record("s1").await.turn_id;
    fail_by_usage_limit(&stack, &turn_id).await;
    drop(reserve(&stack.deps, "work").await.unwrap());
}

// Prevents: a turn that starts Claude Code in a folder that is going.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_on_an_account_being_removed_is_refused_as_retryable() {
    let stack = claude_harness(json!({"claude_account":"work"}), tmux_accounts()).await;
    let removing = crate::accounts_facade::conversations::reserve(&stack.deps, "work")
        .await
        .unwrap();
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello" })),
    )
    .await
    .unwrap();

    assert!(stack.calls("cc-fake::harness::turn").is_empty());
    let record = stack.record("s1").await;
    assert_eq!(record.status, TurnStatus::Failed);
    let failure = record.failure.unwrap();
    assert_eq!(failure.code, "harness.accounts_unavailable");
    assert!(failure.retryable);

    drop(removing);
    crate::accounts::retry(
        &stack.deps,
        crate::accounts::RetryRequest {
            session_id: "s1".into(),
            report_to_parent: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(stack.calls("cc-fake::harness::turn").len(), 1);
}

// Prevents: a queued message lost when the conversation's metadata cannot be
// read as its turn starts: it has left the queue, so its turn must fail with
// it kept for a retry rather than error out with no record.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_metadata_read_that_fails_refuses_the_turn_as_retryable() {
    let stack = claude_harness(json!({}), tmux_accounts()).await;
    stack.data.lock().unwrap().fail_session_get = true;

    let resolved =
        crate::accounts::resolve_foreign(&stack.deps, "s1", crate::accounts::PROVIDER).await;

    let crate::accounts::Resolved::Unavailable(detail) = resolved else {
        panic!("{resolved:?}");
    };
    assert!(detail.contains("store unavailable"), "{detail}");
    assert_eq!(stack.calls("session::get").len(), 2, "asked once more");
    assert!(stack.calls("tmux::accounts::list").is_empty());
}

// Prevents: a retry that types "continue" into a Claude Code session whose
// worker never took the person's message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_hands_over_the_message_a_failed_start_never_delivered() {
    let stack = claude_harness(json!({}), tmux_accounts()).await;
    stack.data.lock().unwrap().fail_turn = true;
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello" })),
    )
    .await
    .unwrap();
    let user_entry = stack.appended("s1")[0]["entry_id"]
        .as_str()
        .unwrap()
        .to_string();
    let record = stack.record("s1").await;
    assert_eq!(record.status, TurnStatus::Failed);
    assert_eq!(
        record.undelivered_entry_id.as_deref(),
        Some(user_entry.as_str())
    );
    stack.data.lock().unwrap().fail_turn = false;

    crate::accounts::retry(
        &stack.deps,
        crate::accounts::RetryRequest {
            session_id: "s1".into(),
            report_to_parent: None,
        },
    )
    .await
    .unwrap();

    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1]["user_entry_id"], user_entry.as_str());
    assert!(turns[1].get("retry").is_none(), "{}", turns[1]);
}

// Prevents: the first of two queued messages lost when accounts cannot be
// read: the second's turn took the record, so the retry handed over only
// the second.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_queued_message_holds_the_queue_until_its_retry() {
    let stack = claude_harness(json!({}), tmux_accounts()).await;
    let first = handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "first" })),
    )
    .await
    .unwrap();
    for text in ["second", "third"] {
        handle(
            &stack.deps,
            request(json!({ "session_id": "s1", "message": text })),
        )
        .await
        .unwrap();
    }
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000)
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    stack.data.lock().unwrap().tmux = json!("down");
    let complete = |turn_id: String| {
        let deps = stack.deps.clone();
        async move {
            let ack = report(
                &deps,
                serde_json::from_value(json!({
                    "session_id": "s1", "turn_id": turn_id, "kind": "completed"
                }))
                .unwrap(),
            )
            .await
            .unwrap();
            assert!(ack.ok);
        }
    };

    complete(first.turn_id.clone()).await;

    assert_eq!(stack.calls("cc-fake::harness::turn").len(), 1);
    let record = stack.record("s1").await;
    assert_eq!(record.status, TurnStatus::Failed);
    assert_eq!(
        record.undelivered_entry_id.as_deref(),
        Some(rows[0].entry_id.as_str())
    );
    let left = crate::state::list_queued(&stack.deps.iii, "s1", 1000)
        .await
        .unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].entry_id, rows[1].entry_id);

    // Accounts are back: the retry hands over the refused message, and its
    // end starts the one still queued.
    stack.data.lock().unwrap().tmux = tmux_accounts();
    let retried = crate::accounts::retry(
        &stack.deps,
        crate::accounts::RetryRequest {
            session_id: "s1".into(),
            report_to_parent: None,
        },
    )
    .await
    .unwrap();
    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1]["user_entry_id"], rows[0].entry_id.as_str());
    complete(retried.turn_id).await;
    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[2]["user_entry_id"], rows[1].entry_id.as_str());
    assert!(
        crate::state::list_queued(&stack.deps.iii, "s1", 1000)
            .await
            .unwrap()
            .is_empty()
    );
}

// Prevents: a retry that types "continue" after the worker failed before it
// typed the person's message (no proxy for a pinned account, say).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failure_the_worker_reports_undelivered_is_retried_with_its_message() {
    let stack = claude_harness(json!({}), tmux_accounts()).await;
    let first = handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello" })),
    )
    .await
    .unwrap();
    let user_entry = stack.appended("s1")[0]["entry_id"]
        .as_str()
        .unwrap()
        .to_string();
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "second" })),
    )
    .await
    .unwrap();
    let ack = report(
        &stack.deps,
        serde_json::from_value(json!({
            "session_id": "s1", "turn_id": first.turn_id, "kind": "completed",
            "status": "failed", "reason": "no proxy", "undelivered": true,
            "failure": {"code":"harness.accounts_unavailable","retryable":true}
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert!(ack.ok);
    assert_eq!(
        stack.record("s1").await.undelivered_entry_id.as_deref(),
        Some(user_entry.as_str())
    );
    assert_eq!(stack.calls("cc-fake::harness::turn").len(), 1);
    assert_eq!(
        crate::state::list_queued(&stack.deps.iii, "s1", 1000)
            .await
            .unwrap()
            .len(),
        1,
        "the next message waits for the retry"
    );

    crate::accounts::retry(
        &stack.deps,
        crate::accounts::RetryRequest {
            session_id: "s1".into(),
            report_to_parent: None,
        },
    )
    .await
    .unwrap();

    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1]["user_entry_id"], user_entry.as_str());
    assert!(turns[1].get("retry").is_none(), "{}", turns[1]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_foreign_retry_needs_a_failed_last_turn() {
    let stack = claude_harness(json!({}), tmux_accounts()).await;
    let retry = || {
        crate::accounts::retry(
            &stack.deps,
            crate::accounts::RetryRequest {
                session_id: "s1".into(),
                report_to_parent: None,
            },
        )
    };
    let code = |error: HarnessError| error.rejected_code();
    assert_eq!(
        code(retry().await.unwrap_err()).as_deref(),
        Some("nothing_to_retry")
    );
    let first = handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello" })),
    )
    .await
    .unwrap();
    assert_eq!(code(retry().await.unwrap_err()).as_deref(), Some("busy"));
    let ack = report(
        &stack.deps,
        serde_json::from_value(json!({
            "session_id": "s1", "turn_id": first.turn_id, "kind": "completed"
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert!(ack.ok);
    assert_eq!(
        code(retry().await.unwrap_err()).as_deref(),
        Some("nothing_to_retry")
    );
    assert_eq!(stack.calls("cc-fake::harness::turn").len(), 1);
}

async fn send_text(stack: &Stack, text: &str) -> SendResponse {
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": text })),
    )
    .await
    .unwrap()
}

async fn complete_turn(stack: &Stack, turn_id: &str) {
    let ack = report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed" })),
    )
    .await
    .unwrap();
    assert!(ack.ok);
}

async fn queued_entries(stack: &Stack) -> Vec<String> {
    crate::state::list_queued(&stack.deps.iii, "s1", 1000)
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.entry_id)
        .collect()
}

fn error_rows(stack: &Stack) -> usize {
    stack
        .appended("s1")
        .iter()
        .filter(|e| e["custom"]["custom_type"] == "error")
        .count()
}

// Prevents: a send after a held refusal that starts at once, takes the
// record (the only reference to the refused message) and runs before it and
// the messages queued behind it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_after_a_held_refusal_waits_behind_its_redelivery() {
    let stack = claude_harness(json!({}), tmux_accounts()).await;
    let first = send_text(&stack, "first").await;
    send_text(&stack, "second").await;
    send_text(&stack, "third").await;
    let queued = queued_entries(&stack).await;
    assert_eq!(queued.len(), 2);
    stack.data.lock().unwrap().tmux = json!("down");
    complete_turn(&stack, &first.turn_id).await;
    let held = stack.record("s1").await;
    assert_eq!(held.status, TurnStatus::Failed);
    assert_eq!(
        held.undelivered_entry_id.as_deref(),
        Some(queued[0].as_str())
    );
    let appended = stack.appended("s1").len();

    // Accounts are back and the person sends again instead of retrying.
    stack.data.lock().unwrap().tmux = tmux_accounts();
    let fourth = send_text(&stack, "fourth").await;

    assert_eq!(fourth.queued, Some(true));
    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1]["user_entry_id"], queued[0].as_str());
    assert!(turns[1].get("retry").is_none(), "{}", turns[1]);
    let record = stack.record("s1").await;
    assert_eq!(record.status, TurnStatus::Running);
    assert_eq!(record.turn_id, fourth.turn_id);
    assert_eq!(turns[1]["turn_id"], fourth.turn_id.as_str());
    assert_eq!(stack.appended("s1").len(), appended, "nothing appended");
    let waiting = queued_entries(&stack).await;
    assert_eq!(waiting.len(), 2);
    assert_eq!(waiting[0], queued[1]);

    // The redelivered message ends, then the queue runs in order.
    complete_turn(&stack, &fourth.turn_id).await;
    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[2]["user_entry_id"], queued[1].as_str());
    let next = stack.record("s1").await.turn_id;
    complete_turn(&stack, &next).await;
    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 4);
    assert_eq!(turns[3]["user_entry_id"], waiting[1].as_str());
    assert!(queued_entries(&stack).await.is_empty());
}

// Prevents: a refused message typed into a Claude Code session that is busy
// with a prompt typed in its terminal (or output it started by itself),
// and that output shown in the Chat after the refused message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_from_the_harness_worker_starts_at_once_while_a_refusal_holds() {
    let stack = claude_harness(json!({}), json!("down")).await;
    send_text(&stack, "first").await;
    assert!(holds_queue(&stack.record("s1").await));
    stack.data.lock().unwrap().tmux = tmux_accounts();
    let caller = iii_sdk::InvocationCtx {
        function_id: "harness::send".into(),
        invocation_id: "i".into(),
        caller: Some(iii_sdk::Caller {
            worker_name: Some("provider-claude-code".into()),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };

    let typed = iii_sdk::scope(
        caller,
        handle(
            &stack.deps,
            request(
                json!({ "session_id": "s1", "message": "typed in the terminal",
                "idempotency_key": "cc_typed" }),
            ),
        ),
    )
    .await
    .unwrap();

    assert_ne!(typed.queued, Some(true));
    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 1, "no redelivery of the refused message");
    assert_eq!(
        turns[0]["user_entry_id"],
        crate::ids::idem_user_entry_id("cc_typed").as_str()
    );
    let record = stack.record("s1").await;
    assert_eq!(record.turn_id, typed.turn_id);
    assert_eq!(record.status, TurnStatus::Running);
}

// Prevents: a redelivery refused again that lets the new message run, or
// one that restarts the refused message again and again within one send.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redelivery_refused_again_keeps_the_new_message_queued() {
    let stack = claude_harness(json!({}), json!("down")).await;
    let first = send_text(&stack, "first").await;
    let user_entry = stack.appended("s1")[0]["entry_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(stack.calls("tmux::accounts::list").len(), 2);

    let second = send_text(&stack, "second").await;

    assert_eq!(second.queued, Some(true));
    assert!(stack.calls("cc-fake::harness::turn").is_empty());
    assert_eq!(
        stack.calls("tmux::accounts::list").len(),
        4,
        "one restart, asked twice"
    );
    let record = stack.record("s1").await;
    assert_eq!(record.status, TurnStatus::Failed);
    assert_ne!(record.turn_id, first.turn_id);
    assert_eq!(record.turn_id, second.turn_id);
    assert_eq!(
        record.undelivered_entry_id.as_deref(),
        Some(user_entry.as_str())
    );
    assert_eq!(error_rows(&stack), 2);
    let waiting = queued_entries(&stack).await;
    assert_eq!(waiting.len(), 1);

    // The explicit retry still hands the refused message over first.
    stack.data.lock().unwrap().tmux = tmux_accounts();
    let retried = crate::accounts::retry(
        &stack.deps,
        crate::accounts::RetryRequest {
            session_id: "s1".into(),
            report_to_parent: None,
        },
    )
    .await
    .unwrap();
    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["user_entry_id"], user_entry.as_str());
    complete_turn(&stack, &retried.turn_id).await;
    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1]["user_entry_id"], waiting[0].as_str());
}

// Prevents: an observer's notification after a held refusal that runs before the
// refused message and leaves it without a turn record to retry from.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notification_after_a_held_refusal_waits_behind_its_redelivery() {
    let stack = claude_harness(json!({}), json!("down")).await;
    send_text(&stack, "first").await;
    let user_entry = stack.appended("s1")[0]["entry_id"]
        .as_str()
        .unwrap()
        .to_string();
    stack.data.lock().unwrap().tmux = tmux_accounts();

    let outcome = notice(&stack, "e_condfail_sub_1").await;

    assert!(outcome.queued && !outcome.deduplicated);
    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["user_entry_id"], user_entry.as_str());
    assert_eq!(stack.record("s1").await.turn_id, outcome.turn_id);
    assert_eq!(queued_entries(&stack).await, vec!["e_condfail_sub_1"]);

    complete_turn(&stack, &outcome.turn_id).await;
    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1]["user_entry_id"], "e_condfail_sub_1");
    assert!(notice(&stack, "e_condfail_sub_1").await.deduplicated);
}

// Prevents: a send stuck behind a held turn whose refused message is gone
// from the transcript, so nothing could ever be handed over first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_turn_whose_message_is_gone_lets_a_send_start() {
    let stack = claude_harness(json!({}), tmux_accounts()).await;
    let mut held = running("t1");
    held.harness = "cc-fake".into();
    held.namespace = "cc-fake".into();
    held.status = TurnStatus::Failed;
    held.retry = true;
    held.accounts = true;
    held.failure = Some(TurnFailure {
        code: crate::accounts::ACCOUNTS_UNAVAILABLE_CODE.into(),
        retryable: true,
        details: None,
    });
    held.undelivered_entry_id = Some("e_gone".into());
    put(&stack, &held).await;

    let response = send_text(&stack, "hello").await;

    assert!(response.queued.is_none());
    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["turn_id"], response.turn_id.as_str());
    assert_eq!(turns[0]["message"]["content"][0]["text"], "hello");
}

// ── Skipping Claude Code's permission prompts (claude-code-skip-permissions §3) ──

/// provider-claude-code's harness, `claude-code`, which runs session `s1`
/// (no tmux, so no account), with the global switch at `global` and the
/// projects in a file of their own.
async fn claude_code_harness(global: bool) -> (Stack, tempfile::TempDir) {
    let stack = Stack::new()
        .await
        .with_registry(&[
            "claude-code::harness::describe",
            "claude-code::harness::turn",
        ])
        .await;
    {
        let mut data = stack.data.lock().unwrap();
        data.describe.insert(
            "claude-code".into(),
            json!({"id":"claude-code","name":"Claude Code","worker":"provider-claude-code",
                "state":"ready","capabilities":{"stop":true,"accounts":true,"retry":true}}),
        );
        data.harness = json!("claude-code");
    }
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.projects_file_path = dir.path().join("projects.json").to_string_lossy().into();
    cfg.claude_code.skip_permissions = global;
    crate::configuration::apply_config(&stack.deps.config, cfg).await;
    (stack, dir)
}

/// A project whose `skip_permissions` is `{mode}`; its id.
pub(crate) async fn project_with(stack: &Stack, name: &str, mode: &str) -> String {
    let path = stack.deps.cfg().await.projects_file_path.clone();
    stack
        .deps
        .projects
        .create(
            &path,
            crate::projects::NewProject {
                name: name.into(),
                color: "teal".into(),
                folders: vec![format!("/home/dev/{name}")],
                account: None,
                autocompact: None,
                skip_permissions: Some(json!({ "mode": mode })),
            },
            None,
        )
        .await
        .unwrap()
        .project
        .id
}

/// The writes that put a conversation into a project. A send also names it, in
/// the background, through the same function.
fn project_stamps(stack: &Stack) -> Vec<Value> {
    let mut patches = stack.calls("session::patch-meta");
    patches.retain(|patch| patch["set"].get("project_id").is_some());
    patches
}

/// Send "hello" to `s1`: the payload `claude-code::harness::turn` got.
async fn claude_code_turn(stack: &Stack) -> Value {
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello" })),
    )
    .await
    .unwrap();
    let turns = stack.calls("claude-code::harness::turn");
    assert_eq!(turns.len(), 1);
    turns[0].clone()
}

// Prevents: a claude-code turn that runs with (or without) the flag against
// what its project or the global switch says, or with no key at all, which
// the provider reads as an older harness.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_claude_code_turn_carries_the_resolved_skip_permissions() {
    for global in [false, true] {
        for mode in [None, Some("inherit"), Some("on"), Some("off")] {
            let (stack, _dir) = claude_code_harness(global).await;
            let metadata = match mode {
                Some(mode) => json!({ "project_id": project_with(&stack, "acme-web", mode).await }),
                None => json!({}),
            };
            stack.data.lock().unwrap().metadata = metadata;

            let turn = claude_code_turn(&stack).await;

            let expected = match mode {
                Some("on") => json!({ "on": true, "source": "project" }),
                Some("off") => json!({ "on": false, "source": "project" }),
                _ => json!({ "on": global, "source": "global" }),
            };
            assert_eq!(
                turn["skip_permissions"], expected,
                "global {global}, project {mode:?}"
            );
            assert_eq!(
                verbose_status(&stack).await["skip_permissions"],
                expected,
                "global {global}, project {mode:?}"
            );
        }
    }
}

// Prevents: the lean status (the model's) growing the key.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_verbose_status_shows_skip_permissions() {
    let (stack, _dir) = claude_code_harness(true).await;
    claude_code_turn(&stack).await;
    let lean = status(
        &stack.deps,
        &StatusRequest {
            session_id: "s1".into(),
            verbose: false,
        },
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        serde_json::to_value(lean)
            .unwrap()
            .get("skip_permissions")
            .is_none()
    );
    assert_eq!(
        stack.record("s1").await.skip_permissions,
        Some(crate::skip_permissions::TurnSkipPermissions {
            on: true,
            source: crate::skip_permissions::SkipPermissionsSource::Global,
            mode: None,
        })
    );
}

// Prevents: iii's Auto-compact size stopping short of a Claude Code chat, or
// Claude Code's own size over one that somebody chose for the chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_claude_code_turn_carries_where_it_compacts() {
    let own = json!({ "tokens": 400_000, "default": true });
    let limit = json!({ "tokens": null });
    let cases = [
        (json!({}), "off", own),
        (json!({}), "tokens", json!({ "tokens": 300_000 })),
        (
            json!({ "autocompact": { "mode": "tokens", "tokens": 160_000 } }),
            "tokens",
            json!({ "tokens": 160_000 }),
        ),
        (json!({ "autocompact": { "mode": "off" } }), "tokens", limit),
    ];
    for (metadata, global, expected) in cases {
        let (stack, _dir) = claude_code_harness(false).await;
        let mut cfg = (*stack.deps.cfg().await).clone();
        cfg.autocompact =
            serde_json::from_value(json!({ "mode": global, "tokens": 300_000 })).unwrap();
        crate::configuration::apply_config(&stack.deps.config, cfg).await;
        stack.data.lock().unwrap().metadata = metadata.clone();
        let turn = claude_code_turn(&stack).await;
        assert_eq!(turn["auto_compact"], expected, "{metadata} {global}");
    }
}

// Prevents: another harness (even one that runs Claude Code accounts) told
// to skip prompts it knows nothing about.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn other_harnesses_get_no_skip_permissions() {
    let stack = claude_harness(json!({}), tmux_accounts()).await;
    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.claude_code.skip_permissions = true;
    crate::configuration::apply_config(&stack.deps.config, cfg).await;
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": "hello" })),
    )
    .await
    .unwrap();
    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 1);
    assert!(turns[0].get("skip_permissions").is_none(), "{}", turns[0]);
    assert!(turns[0].get("auto_compact").is_none(), "{}", turns[0]);
    assert!(stack.record("s1").await.skip_permissions.is_none());
    assert!(
        verbose_status(&stack)
            .await
            .get("skip_permissions")
            .is_none()
    );
}

// Prevents: a sub-agent that follows the copy of the project it got when it
// was spawned instead of its parent's, as its account does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agent_follows_its_parent_s_project() {
    let (stack, _dir) = claude_code_harness(false).await;
    let skips = project_with(&stack, "acme-web", "on").await;
    let asks = project_with(&stack, "acme-api", "off").await;
    {
        let mut data = stack.data.lock().unwrap();
        data.sessions.insert(
            "s1".into(),
            json!({"session_id":"s1","harness":"claude-code",
                "metadata":{"parent_session_id":"p1","project_id":asks}}),
        );
        data.sessions.insert(
            "p1".into(),
            json!({"session_id":"p1","metadata":{"project_id":skips}}),
        );
    }
    let turn = claude_code_turn(&stack).await;
    assert_eq!(
        turn["skip_permissions"],
        json!({ "on": true, "source": "project" })
    );
    // The resolution alone, with the parent named by the turn: a parent in
    // no project follows the global setting.
    stack.data.lock().unwrap().sessions.insert(
        "p2".into(),
        json!({"session_id":"p2","metadata":{"project_id":"none"}}),
    );
    assert_eq!(
        crate::skip_permissions::resolve(&stack.deps, "s1", Some("p2")).await,
        crate::skip_permissions::TurnSkipPermissions {
            on: false,
            source: crate::skip_permissions::SkipPermissionsSource::Global,
            mode: None,
        }
    );
}

// Prevents: a turn failed (or held) because the projects, or the
// conversation's metadata, could not be read; and one that skips the
// prompts then (D10): with the global switch on, an "Ask" project would run
// without them. Doubt asks.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unreadable_projects_ask() {
    let (stack, _dir) = claude_code_harness(true).await;
    let asks = project_with(&stack, "acme-web", "off").await;
    stack.data.lock().unwrap().metadata = json!({ "project_id": asks });
    let path = stack.deps.cfg().await.projects_file_path.clone();
    std::fs::write(&path, b"{ not json").unwrap();

    let turn = claude_code_turn(&stack).await;

    assert_eq!(
        turn["skip_permissions"],
        json!({ "on": false, "source": "unresolved" })
    );
    assert_eq!(stack.record("s1").await.status, TurnStatus::Running);

    stack.data.lock().unwrap().fail_session_get = true;
    assert_eq!(
        crate::skip_permissions::resolve(&stack.deps, "s1", None).await,
        crate::skip_permissions::TurnSkipPermissions::unresolved()
    );
}

// Prevents: a stored mode this harness cannot read (written by hand, or by
// a later harness) read as `inherit`, so the global switch turned the
// prompts off for a project nobody set to skip (D10).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stored_mode_it_cannot_read_asks() {
    let (stack, _dir) = claude_code_harness(true).await;
    let id = project_with(&stack, "acme-web", "inherit").await;
    let path = stack.deps.cfg().await.projects_file_path.clone();
    let mut stored: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    stored["projects"][0]["skip_permissions"] = json!({ "mode": "sometimes" });
    std::fs::write(&path, serde_json::to_vec(&stored).unwrap()).unwrap();
    stack.data.lock().unwrap().metadata = json!({ "project_id": id });

    let turn = claude_code_turn(&stack).await;

    assert_eq!(
        turn["skip_permissions"],
        json!({ "on": false, "source": "project" })
    );
}

// Prevents: a side chat that follows the copy of the project it got when it
// was opened: its conversation moved to an "Ask" project since, and the side
// chat still skipped the prompts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_follows_its_conversation_s_current_project() {
    let (stack, _dir) = claude_code_harness(false).await;
    let skips = project_with(&stack, "acme-web", "on").await;
    let asks = project_with(&stack, "acme-api", "off").await;
    {
        let mut data = stack.data.lock().unwrap();
        // Opened while the conversation was in "acme-web"; the conversation
        // has moved to "acme-api" since.
        data.sessions.insert(
            "s1".into(),
            json!({"session_id":"s1","harness":"claude-code",
                "metadata":{"side_chat_of":"c1","project_id":skips}}),
        );
        data.sessions.insert(
            "c1".into(),
            json!({"session_id":"c1","harness":"claude-code","metadata":{"project_id":asks}}),
        );
    }

    let turn = claude_code_turn(&stack).await;

    assert_eq!(
        turn["skip_permissions"],
        json!({ "on": false, "source": "project" })
    );
    // A side chat kept as a conversation of its own (no `side_chat_of`, the
    // project it was given) follows its own project.
    stack.data.lock().unwrap().sessions.insert(
        "k1".into(),
        json!({"session_id":"k1","metadata":{"project_id":skips}}),
    );
    assert_eq!(
        crate::skip_permissions::resolve(&stack.deps, "k1", None).await,
        crate::skip_permissions::TurnSkipPermissions {
            on: true,
            source: crate::skip_permissions::SkipPermissionsSource::Project,
            mode: None,
        }
    );
}

// Prevents: a sub-agent of a sub-agent that stops at its immediate parent's
// copy of the project: the root moved to an "Ask" project and the grandchild
// still skipped. Also: a loop in the parents hangs the turn instead of
// asking.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agent_chain_follows_its_root_s_project() {
    let (stack, _dir) = claude_code_harness(true).await;
    let skips = project_with(&stack, "acme-web", "on").await;
    let asks = project_with(&stack, "acme-api", "off").await;
    {
        let mut data = stack.data.lock().unwrap();
        // s1 (grandchild) → a1 (child) → r1 (root, moved to "acme-api"); the
        // copies below still say "acme-web".
        data.sessions.insert(
            "s1".into(),
            json!({"session_id":"s1","harness":"claude-code",
                "metadata":{"parent_session_id":"a1","project_id":skips}}),
        );
        data.sessions.insert(
            "a1".into(),
            json!({"session_id":"a1","metadata":{"parent_session_id":"r1","project_id":skips}}),
        );
        data.sessions.insert(
            "r1".into(),
            json!({"session_id":"r1","metadata":{"project_id":asks}}),
        );
    }

    let turn = claude_code_turn(&stack).await;

    assert_eq!(
        turn["skip_permissions"],
        json!({ "on": false, "source": "project" })
    );
    // A sub-agent of a side chat goes on up to the side chat's
    // conversation.
    stack.data.lock().unwrap().sessions.insert(
        "a1".into(),
        json!({"session_id":"a1","metadata":{"side_chat_of":"r1","project_id":skips}}),
    );
    assert_eq!(
        crate::skip_permissions::resolve(&stack.deps, "s1", None).await,
        crate::skip_permissions::TurnSkipPermissions {
            on: false,
            source: crate::skip_permissions::SkipPermissionsSource::Project,
            mode: None,
        }
    );
    // A loop in the parents (r1 → a1 → r1) asks instead of hanging.
    stack.data.lock().unwrap().sessions.insert(
        "r1".into(),
        json!({"session_id":"r1","metadata":{"parent_session_id":"a1","project_id":skips}}),
    );
    assert_eq!(
        crate::skip_permissions::resolve(&stack.deps, "s1", None).await,
        crate::skip_permissions::TurnSkipPermissions::unresolved()
    );
}

// Prevents (QA-2): a claude-code conversation `harness::send` created, or
// one it sent to, that never joined the project of its folder, as an iii
// one does (membership on send, D8): its project's skip_permissions (and
// pinned account) were ignored, the turn followed the global switch.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_claude_code_send_joins_the_project_of_its_folder() {
    let (stack, _dir) = claude_code_harness(true).await;
    stack.data.lock().unwrap().patch_meta = true;
    let asks = project_with(&stack, "acme-web", "off").await;

    // A conversation this send creates, in a folder of the project.
    let sent = handle(
        &stack.deps,
        request(json!({
            "message": "hello", "harness": "claude-code",
            "options": { "metadata": { "fs_scope": { "root": "/home/dev/acme-web/app" } } }
        })),
    )
    .await
    .unwrap();

    let stamps = project_stamps(&stack);
    assert_eq!(stamps.len(), 1);
    assert_eq!(stamps[0]["session_id"], json!(sent.session_id));
    assert_eq!(stamps[0]["set"], json!({ "project_id": asks }));
    let turns = stack.calls("claude-code::harness::turn");
    assert_eq!(turns.len(), 1);
    assert_eq!(
        turns[0]["skip_permissions"],
        json!({ "on": false, "source": "project" })
    );
}

// Prevents (QA-2): a claude-code conversation that exists (opened by a send
// before it had a project) and is sent to again keeps skipping: its stored
// folder decides, as for an iii conversation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_to_an_existing_claude_code_conversation_stamps_its_project() {
    let (stack, _dir) = claude_code_harness(true).await;
    let asks = project_with(&stack, "acme-web", "off").await;
    {
        let mut data = stack.data.lock().unwrap();
        data.patch_meta = true;
        data.sessions.insert(
            "s1".into(),
            json!({"session_id":"s1","harness":"claude-code",
                "metadata":{"fs_scope":{"root":"/home/dev/acme-web"}}}),
        );
    }

    let turn = claude_code_turn(&stack).await;

    assert_eq!(
        stack.data.lock().unwrap().sessions["s1"]["metadata"]["project_id"],
        json!(asks)
    );
    assert_eq!(
        turn["skip_permissions"],
        json!({ "on": false, "source": "project" })
    );
}

// Prevents: membership on send overriding a choice: a conversation kept out
// of every project (`"none"`) or already in one is never stamped, and an
// existing conversation with no folder of its own does not join the project
// of the default folder (an iii send stamps that one only on a new chat).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn membership_on_a_claude_code_send_keeps_a_choice() {
    for (metadata, expected) in [
        (
            json!({"fs_scope":{"root":"/home/dev/acme-web"},"project_id":"none"}),
            json!({ "on": true, "source": "global" }),
        ),
        (json!({}), json!({ "on": true, "source": "global" })),
    ] {
        let (stack, _dir) = claude_code_harness(true).await;
        project_with(&stack, "acme-web", "off").await;
        let mut cfg = (*stack.deps.cfg().await).clone();
        cfg.default_filesystem_root = Some("/home/dev/acme-web".into());
        crate::configuration::apply_config(&stack.deps.config, cfg).await;
        {
            let mut data = stack.data.lock().unwrap();
            data.patch_meta = true;
            data.sessions.insert(
                "s1".into(),
                json!({"session_id":"s1","harness":"claude-code","metadata":metadata}),
            );
        }

        let turn = claude_code_turn(&stack).await;

        assert!(project_stamps(&stack).is_empty(), "{metadata}");
        assert_eq!(turn["skip_permissions"], expected, "{metadata}");
    }
    // Already in a project: that project decides, no stamp.
    let (stack, _dir) = claude_code_harness(false).await;
    project_with(&stack, "acme-web", "off").await;
    let skips = project_with(&stack, "acme-api", "on").await;
    {
        let mut data = stack.data.lock().unwrap();
        data.patch_meta = true;
        data.sessions.insert(
            "s1".into(),
            json!({"session_id":"s1","harness":"claude-code",
                "metadata":{"fs_scope":{"root":"/home/dev/acme-web"},"project_id":skips}}),
        );
    }
    let turn = claude_code_turn(&stack).await;
    assert!(project_stamps(&stack).is_empty());
    assert_eq!(
        turn["skip_permissions"],
        json!({ "on": true, "source": "project" })
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_handed_over_chat_needs_a_worker_that_follows_its_mode() {
    let (stack, _dir) = claude_code_harness(true).await;
    let check = async || {
        crate::handover::owes_mode(&stack.deps, "s1", "claude-code")
            .await
            .unwrap()
    };
    assert_eq!(check().await, OwesMode::No);
    stack.data.lock().unwrap().metadata = json!({"earlier_harnesses": [
        {"harness": "iii", "until": 7, "to": "claude-code"}]});
    assert_eq!(check().await, OwesMode::NotFollowed);
    let mut description = stack
        .data
        .lock()
        .unwrap()
        .describe
        .remove("claude-code")
        .unwrap();
    assert_eq!(check().await, OwesMode::NoAnswer);
    description["follows_chat_mode"] = json!(true);
    stack
        .data
        .lock()
        .unwrap()
        .describe
        .insert("claude-code".into(), description);
    assert_eq!(check().await, OwesMode::Since(7));
    let asked = stack.calls("claude-code::harness::describe");
    assert!(asked.iter().all(|call| call["follow_chat_mode"] == true));
}

/// [`claude_code_harness`] beside an approval-gate that answers `gate`.
async fn with_gate(global: bool, gate: Value) -> (Stack, tempfile::TempDir) {
    let (stack, dir) = claude_code_harness(global).await;
    let stack = stack
        .with_registry(&[
            "claude-code::harness::describe",
            "claude-code::harness::turn",
            "approval::get-settings",
        ])
        .await;
    stack.data.lock().unwrap().gate = gate;
    (stack, dir)
}

// Prevents: the mode a person picked in the chat losing to its project or the
// global switch: Manual or Auto with nothing asked, or Full with prompts. And
// a chat where nobody picked one (an "always allow" wrote its record), or
// confirmed Full, that no longer follows the switch: Full may be the
// deployment's default that a console wrote into the chat it opened.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_mode_picked_in_the_chat_decides_before_its_project_and_the_switch() {
    for (picked, expected) in [
        ("full", json!({ "on": true, "source": "chat" })),
        (
            "manual",
            json!({ "on": false, "source": "chat", "mode": "manual" }),
        ),
        (
            "auto",
            json!({ "on": false, "source": "chat", "mode": "auto" }),
        ),
    ] {
        for (global, project) in [(false, "off"), (true, "on")] {
            let own = json!({ "mode": picked, "mode_set_at": 7, "full_confirmed_at": 7 });
            let gate = json!({ "s1": own });
            let (stack, _dir) = with_gate(global, gate).await;
            let id = project_with(&stack, "acme-web", project).await;
            stack.data.lock().unwrap().metadata = json!({ "project_id": id });
            let turn = claude_code_turn(&stack).await;
            assert_eq!(turn["skip_permissions"], expected, "{picked}, {project}");
            assert_eq!(
                verbose_status(&stack).await["skip_permissions"],
                expected,
                "{picked}, {project}"
            );
        }
    }
    for gate in [
        json!({}),
        json!({ "s1": { "mode": "manual", "mode_set_at": 0 } }),
        json!({ "s1": { "mode": "full", "mode_set_at": 7 } }),
    ] {
        for (global, project, expected) in [
            (true, "off", json!({ "on": false, "source": "project" })),
            (false, "on", json!({ "on": true, "source": "project" })),
            (true, "inherit", json!({ "on": true, "source": "global" })),
            (false, "inherit", json!({ "on": false, "source": "global" })),
        ] {
            let (stack, _dir) = with_gate(global, gate.clone()).await;
            let id = project_with(&stack, "acme-web", project).await;
            stack.data.lock().unwrap().metadata = json!({ "project_id": id });
            let turn = claude_code_turn(&stack).await;
            assert_eq!(turn["skip_permissions"], expected, "{gate}, {project}");
        }
    }
}

// Prevents: prompts skipped by the switch in a chat somebody set to Manual,
// because the gate that knows it failed (also over a function of another
// worker that it did not find) or was late (D10); and a turn that waits for
// it for ever.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_that_fails_or_is_late_asks() {
    for gate in ["down", "hang"] {
        let (stack, _dir) = with_gate(true, json!(gate)).await;
        let turn = claude_code_turn(&stack).await;
        assert_eq!(
            turn["skip_permissions"],
            json!({ "on": false, "source": "unresolved" }),
            "{gate}"
        );
        assert_eq!(stack.record("s1").await.status, TurnStatus::Running);
    }
}

// Prevents: a project set to Ask that no longer asks in a chat on Full that was
// handed over, as the picked mode took its place in the turn; and a gate that
// fails for a moment taken for a project that asks.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_was_handed_over_is_told_what_its_project_says() {
    let picked =
        |mode: &str| json!({ "s1": { "mode": mode, "mode_set_at": 7, "full_confirmed_at": 7 } });
    for gate in [
        picked("full"),
        picked("auto"),
        picked("manual"),
        json!("down"),
    ] {
        for (project, expected) in [
            ("off", json!({ "on": false, "source": "project" })),
            ("on", json!({ "on": true, "source": "project" })),
            ("inherit", json!({ "on": false, "source": "global" })),
        ] {
            let (stack, _dir) = with_gate(false, gate.clone()).await;
            let id = project_with(&stack, "acme-web", project).await;
            {
                let mut data = stack.data.lock().unwrap();
                let described = data.describe.get_mut("claude-code").unwrap();
                described["follows_chat_mode"] = json!(true);
                data.metadata = json!({ "project_id": id, "earlier_harnesses": [
                    { "harness": "iii", "until": 5, "to": "claude-code" }] });
            }
            let turn = claude_code_turn(&stack).await;
            assert_eq!(turn["follow_chat_mode"], true, "{gate}, {project}");
            assert_eq!(turn["handed_over_at"], 5);
            assert_eq!(turn["skip_permissions"], expected, "{gate}, {project}");
        }
    }
}

// Prevents: a sub-agent or a side chat without prompts because somebody
// picked Full in the chat it came from.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agent_and_a_side_chat_do_not_take_over_full() {
    for link in ["parent_session_id", "side_chat_of"] {
        let full = json!({ "mode": "full", "mode_set_at": 7, "full_confirmed_at": 7 });
        let gate = json!({ "p1": full });
        let (stack, _dir) = with_gate(false, gate).await;
        {
            let mut data = stack.data.lock().unwrap();
            data.sessions.insert(
                "s1".into(),
                json!({"session_id":"s1","harness":"claude-code","metadata":{link:"p1"}}),
            );
            data.sessions
                .insert("p1".into(), json!({"session_id":"p1","metadata":{}}));
        }
        let turn = claude_code_turn(&stack).await;
        assert_eq!(
            turn["skip_permissions"],
            json!({ "on": false, "source": "global" }),
            "{link}"
        );
        let asked = stack.calls("approval::get-settings");
        assert!(asked.iter().all(|call| call["session_id"] == "s1"));
    }
}

/// Whether `harness::metrics` reports the tree of `root` complete. It never
/// waits for a session's lock.
async fn metrics_complete(stack: &Stack, root: &str) -> bool {
    let req = serde_json::from_value(
        json!({ "root_session_id": root, "omit_context": true, "omit_traces": true }),
    )
    .unwrap();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        crate::functions::metrics::handle(&stack.deps, req),
    )
    .await
    .expect("metrics does not wait")
    .unwrap()
    .complete
}

/// Session `id`, a child of `parent`, with its own row and `status`.
fn child_session(stack: &Stack, id: &str, parent: &str, status: &str, agent: Option<&str>) {
    let mut row = json!({"session_id": id, "status": status, "harness": "acp-fake",
        "metadata": {"parent_session_id": parent}});
    if let Some(agent) = agent {
        row["metadata"]["agent"] = json!(agent);
    }
    let mut data = stack.data.lock().unwrap();
    data.children = vec![row.clone()];
    data.sessions.insert(id.into(), row);
}

// Prevents: a caller that waits for `complete` waiting for ever on a session
// another harness runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metrics_of_a_foreign_session_are_complete_once_its_turn_ended() {
    for end in ["completed", "cancelled", "failed"] {
        let stack = Stack::new().await.with_fake_worker().await;
        foreign_session(&stack);
        let turn = start(&stack, "hello").await;
        assert!(!metrics_complete(&stack, "s1").await, "{end}: running");

        report(
            &stack.deps,
            report_req(
                json!({ "session_id": "s1", "turn_id": turn, "kind": "completed", "status": end }),
            ),
        )
        .await
        .unwrap();
        assert!(metrics_complete(&stack, "s1").await, "{end}: ended");
    }
}

// Prevents: `complete` meaning something else than in an iii session, where a
// turn that ended on a question is complete (`open_asks` tells of it).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metrics_of_a_foreign_turn_that_ended_on_a_question_are_complete() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    ask_open(&stack.deps, ask_open_req(&turn, json!({})))
        .await
        .unwrap();
    assert!(!metrics_complete(&stack, "s1").await);

    complete_turn(&stack, &turn).await;
    let status = verbose_status(&stack).await;
    assert_eq!(status["open_asks"], 1, "the question is still open");
    assert!(metrics_complete(&stack, "s1").await);
}

// Prevents: a session read as complete while a refused message, and what is
// queued behind it, still waits for its retry.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metrics_of_a_foreign_turn_held_for_a_retry_are_not_complete() {
    let stack = claude_harness(json!({}), json!("down")).await;
    send_text(&stack, "first").await;
    let mut held = stack.record("s1").await;
    assert!(holds_queue(&held));
    assert!(!metrics_complete(&stack, "s1").await);

    // The same end with no retry to wait for.
    let before = held.clone();
    held.retry = false;
    assert!(
        swap_record(&stack.deps, Some(&before), Some(&held))
            .await
            .unwrap()
    );
    assert!(metrics_complete(&stack, "s1").await);
}

// Prevents: a tree that never completes because another harness's agent
// started a sub-agent of its own, which has no turn record at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metrics_settle_a_foreign_agents_own_sub_agent_by_its_status() {
    for (status, agent, complete) in [
        ("working", Some("acp-fake"), false),
        ("idle", Some("acp-fake"), false),
        ("done", Some("acp-fake"), true),
        ("error", Some("acp-fake"), true),
        // No agent owns this one: its status proves nothing.
        ("done", None, false),
    ] {
        let stack = Stack::new().await.with_fake_worker().await;
        foreign_session(&stack);
        let turn = start(&stack, "hello").await;
        complete_turn(&stack, &turn).await;
        child_session(&stack, "native", "s1", status, agent);

        assert_eq!(
            metrics_complete(&stack, "s1").await,
            complete,
            "{status} {agent:?}"
        );
    }
}

// Prevents: an iii conversation that spawned a sub-agent in another harness
// never reading complete.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metrics_of_an_iii_root_follow_its_child_in_another_harness() {
    let stack = Stack::new().await.with_fake_worker().await;
    let mut root = crate::types::turn::tests::record();
    root.session_id = "root".into();
    root.status = TurnStatus::Completed;
    crate::state::put_turn(&stack.deps.iii, &root, 1000)
        .await
        .unwrap();
    child_session(&stack, "s1", "root", "working", None);
    let turn = start(&stack, "hello").await;
    assert!(!metrics_complete(&stack, "root").await);

    complete_turn(&stack, &turn).await;
    assert!(metrics_complete(&stack, "root").await);
}

// Prevents: metrics read between a turn's end and the next queued turn's
// start answering complete, or waiting for the session's lock (a turn's
// finalizer holds it across calls to other workers, and reads metrics too).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metrics_of_a_foreign_session_whose_lock_is_held_are_not_complete() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    complete_turn(&stack, &turn).await;

    let held = stack.deps.locks.guard("s1").await;
    assert!(!metrics_complete(&stack, "s1").await);
    drop(held);
    assert!(metrics_complete(&stack, "s1").await);
}

// Prevents: a session read as complete while a message a failed drain left
// queued still waits for its turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metrics_of_a_foreign_session_with_a_message_still_queued_are_not_complete() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "first").await;
    assert!(notice(&stack, "e_condfail_sub_1").await.queued);
    stack.data.lock().unwrap().fail_append = true;
    let _ = report(
        &stack.deps,
        report_req(json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" })),
    )
    .await;
    stack.data.lock().unwrap().fail_append = false;
    assert_eq!(stack.record("s1").await.status, TurnStatus::Completed);
    assert!(!metrics_complete(&stack, "s1").await, "a message is queued");

    let again = notice(&stack, "e_condfail_sub_1").await;
    complete_turn(&stack, &again.turn_id).await;
    assert!(metrics_complete(&stack, "s1").await, "the queue is empty");
}

// Prevents: a session read as complete with the entries of a turn that
// started while its transcript was read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metrics_of_a_foreign_session_whose_turn_changed_during_the_read_are_not_complete() {
    for change in ["started", "ended"] {
        let stack = Stack::new().await.with_fake_worker().await;
        foreign_session(&stack);
        let key = (SCOPE.to_string(), "s1".to_string());
        let turn = start(&stack, "hello").await;
        let mut next = stack.data.lock().unwrap().state[&key].clone();
        complete_turn(&stack, &turn).await;
        if change == "ended" {
            // Another turn ran from start to end meanwhile.
            next = stack.data.lock().unwrap().state[&key].clone();
        }
        next["turn_id"] = json!("t-next");
        stack.data.lock().unwrap().during_messages = Some((key, next));

        assert!(!metrics_complete(&stack, "s1").await, "{change}");
    }
}

// Prevents: one unreadable record failing the metrics of the whole tree.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metrics_of_a_foreign_session_with_a_malformed_record_are_partial() {
    let stack = Stack::new().await;
    foreign_session(&stack);
    stack
        .data
        .lock()
        .unwrap()
        .state
        .insert((SCOPE.into(), "s1".into()), json!({ "status": 7 }));
    assert!(!metrics_complete(&stack, "s1").await);
}

// Prevents: a session read as complete while an observer will still start a
// turn in it (a child's report not yet delivered, say).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metrics_of_a_foreign_session_with_an_active_observer_are_not_complete() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    complete_turn(&stack, &turn).await;
    let observed = crate::functions::observe::direct_observe(
        &stack.deps,
        direct_observe_req(json!({
            "session_id": "s1", "function_id": "state::on-changed", "namespace": "default",
            "lifecycle": { "once": true, "expires_in_ms": 60_000 }, "_caller_worker_id": "cli"
        })),
    )
    .await
    .unwrap();
    assert!(!metrics_complete(&stack, "s1").await);

    let bindings = stack.deps.bindings().await;
    bindings.delete(&observed.observer_id).await.unwrap();
    assert!(metrics_complete(&stack, "s1").await);
}

#[path = "ext_turn_aloud_tests.rs"]
mod aloud;
#[path = "ext_turn_limits_tests.rs"]
mod limits;
#[path = "ext_turn_steer_tests.rs"]
mod steer;

#[path = "ext_turn_sender_tests.rs"]
mod sender;

/// Prevents: a conversation that refuses its next message after going back to a
/// harness that can't read how its last turn was started, and the mode picked in
/// the chat getting lost on the way through the record.
#[test]
fn an_older_harness_reads_a_turn_whose_mode_was_picked() {
    use crate::skip_permissions::{AskMode, SkipPermissionsSource, TurnSkipPermissions};

    /// The field as the harness read it before a chat's own mode counted.
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum SourceBefore {
        Project,
        Global,
        Unresolved,
    }
    #[derive(serde::Deserialize)]
    struct Before {
        on: bool,
        source: SourceBefore,
    }

    let setting = |on, source, mode| TurnSkipPermissions { on, source, mode };
    for (setting, kept) in [
        (
            setting(true, SkipPermissionsSource::Chat, None),
            json!({ "on": true, "source": "unresolved", "picked_in_chat": true }),
        ),
        (
            setting(false, SkipPermissionsSource::Chat, Some(AskMode::Auto)),
            json!({ "on": false, "source": "unresolved", "mode": "auto", "picked_in_chat": true }),
        ),
        (
            setting(false, SkipPermissionsSource::Unresolved, None),
            json!({ "on": false, "source": "unresolved" }),
        ),
        (
            setting(true, SkipPermissionsSource::Project, None),
            json!({ "on": true, "source": "project" }),
        ),
        (
            setting(false, SkipPermissionsSource::Global, None),
            json!({ "on": false, "source": "global" }),
        ),
    ] {
        let record = ExtTurnRecord {
            skip_permissions: Some(setting),
            ..running("t")
        };
        let row = serde_json::to_value(&record).unwrap();
        assert_eq!(row["skip_permissions"], kept);
        let before: Before = serde_json::from_value(kept.clone()).unwrap();
        assert_eq!(before.on, setting.on);
        assert!(matches!(
            (before.source, kept["source"].as_str().unwrap()),
            (SourceBefore::Project, "project")
                | (SourceBefore::Global, "global")
                | (SourceBefore::Unresolved, "unresolved")
        ));
        assert_eq!(
            serde_json::from_value::<ExtTurnRecord>(row).unwrap(),
            record
        );
    }
    let none = serde_json::to_value(running("t")).unwrap();
    assert_eq!(none.get("skip_permissions"), None);
    let none: ExtTurnRecord = serde_json::from_value(none).unwrap();
    assert_eq!(none.skip_permissions, None);
}
