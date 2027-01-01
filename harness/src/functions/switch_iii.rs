//! A chat of iii's own loop that goes to another harness. No worker lets go of
//! it: this one looks at the chat's last turn itself. What was chosen for the
//! chat (its profile, instructions, skills and hooks) stays with iii, and the
//! chat's line names it. A limit on what the chat may call or spend holds in
//! iii alone, so a chat with one stays.
//!
//! And one that comes to iii, or back: on which model, when nobody picked one.

use iii_sdk::protocol::CallRequest;
use serde_json::{Map, Value, json};

use super::ext_turn::RanModel;
use super::switch::{Ids, is_gone, not_switchable, refused};
use crate::clients::router::ModelLookup;
use crate::compaction::Running;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::III;
use crate::handover::{Agent, NotBack, PAST_KEY};
use crate::side_chat::{HELD_TO_READS, SIDE_CHAT_OF};
use crate::types::turn::{FunctionPolicy, TurnOptions, TurnRecord};

const LIMITS_UNREAD: &str =
    "The harness couldn't check what this chat may call. Try again in a moment.";
const COPIED_FROM_NOTHING: &str = "This chat is a copy of one that is deleted, so the harness can't check what it may call. Send it a message in iii first, then switch.";

/// The chat's last turn, once nothing of it holds the chat back, and the claim
/// that keeps a compaction from starting until the move is over. `to_name` is
/// the harness it goes to.
pub(super) async fn last_turn(
    deps: &Deps,
    metadata: &Map<String, Value>,
    to_name: &str,
    ids: Ids<'_>,
) -> Result<(Option<TurnRecord>, Running), HarnessError> {
    let id = ids.0;
    let unread = |detail: String, message: &str| {
        tracing::warn!(session_id = id, %detail, "harness switch: the chat's limits were not read");
        refused("limits_unread", message.into(), None, ids)
    };
    if metadata.contains_key(SIDE_CHAT_OF) {
        return Err(not_switchable(
            "side_chat",
            "This is a side chat, so its harness can't change. Switch the chat it belongs to instead.".into(),
            ids,
        ));
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, id, timeout).await?;
    let held = metadata.contains_key(HELD_TO_READS)
        || super::send::is_held(deps, id, turn.as_ref())
            .await
            .map_err(|error| unread(error.to_string(), LIMITS_UNREAD))?;
    if held {
        return Err(not_switchable(
            "held",
            format!(
                "This chat is held to its folder and to what it was opened with, and {to_name} would be held to neither. Start a new chat in {to_name} instead."
            ),
            ids,
        ));
    }
    let copied = match turn {
        Some(_) => None,
        None => match copied_options(deps, id).await {
            Ok(Copied::Options(options)) => Some(options),
            Ok(Copied::Nothing) => None,
            Ok(Copied::Gone) => {
                return Err(unread("its source is deleted".into(), COPIED_FROM_NOTHING));
            }
            Err(error) => return Err(unread(error.to_string(), LIMITS_UNREAD)),
        },
    };
    let own = turn.as_ref().map(|turn| &turn.options);
    if let Some(options) = own.or(copied.as_deref()) {
        let what = if options.max_total_tokens.is_some()
            || options.max_cost_usd.is_some()
            || options.budget_ledger.is_some()
        {
            "has a limit on its tokens or its cost"
        } else if options.functions.as_ref().is_some_and(FunctionPolicy::asks) {
            "asks you first about some functions"
        } else {
            match is_limited(deps, options.functions.as_ref()).await {
                Ok(false) => "",
                Ok(true) => "could only call some functions",
                Err(detail) => return Err(unread(detail, LIMITS_UNREAD)),
            }
        };
        if !what.is_empty() {
            return Err(not_switchable(
                "limited",
                format!(
                    "This chat {what}, and {to_name} doesn't keep to a limit of iii's. Start a new chat in {to_name} instead."
                ),
                ids,
            ));
        }
    }
    if let Some(turn) = &turn
        && (!turn.status.is_terminal() || turn.continues)
    {
        if waits_for_permission(deps, id, timeout).await {
            return Err(refused(
                "open_card",
                "iii is waiting for your permission on a card in this chat. Allow or decline it, then switch.".into(),
                Some(("card", json!("permission"))),
                ids,
            ));
        }
        return Err(refused(
            "turn_running",
            "iii is still working on this chat. Wait for the turn to end or stop it, then switch."
                .into(),
            None,
            ids,
        ));
    }
    let busy = |message: &str| refused("agent_busy", message.into(), None, ids);
    if turn.as_ref().is_some_and(|turn| turn.owes_completion) {
        return Err(busy(
            "iii is still finishing its last turn. Try again in a moment.",
        ));
    }
    let Some(claim) = deps.compactions.begin_move(id) else {
        return Err(busy(
            "iii is compacting this chat. Wait until it is done, then switch.",
        ));
    };
    Ok((turn, claim))
}

/// Give the side chats of a chat that is about to move the options of its last
/// turn, which goes with the move.
pub(super) async fn settle_side_chats(
    deps: &Deps,
    turn: Option<&TurnRecord>,
    ids: Ids<'_>,
) -> Result<(), HarnessError> {
    if turn.is_some() && !crate::side_chat::lock_side_chats(deps, ids.0).await? {
        let message = "A side chat of this chat is busy. Try again in a moment.";
        return Err(refused("agent_busy", message.into(), None, ids));
    }
    Ok(())
}

/// What a chat with no turn of its own was copied with.
enum Copied {
    /// No copy, or one of a chat that never ran in iii.
    Nothing,
    /// The options of the last turn of the chat it comes from.
    Options(Box<TurnOptions>),
    /// The chat it comes from is deleted.
    Gone,
}

/// The options the words of an unwritten copy were written under: its source's,
/// or, when nobody wrote in that one either, its source's source's.
async fn copied_options(deps: &Deps, session_id: &str) -> Result<Copied, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let session = deps.session().await;
    let mut seen = std::collections::BTreeSet::new();
    let mut at = session_id.to_string();
    while seen.insert(at.clone()) {
        let Some((source, _)) = session.origin(&at).await? else {
            return Ok(Copied::Gone);
        };
        let Some(source) = source else {
            return Ok(Copied::Nothing);
        };
        let turn = crate::state::get_turn_unhydrated(&deps.iii, &source, timeout).await?;
        if let Some(turn) = turn {
            return Ok(Copied::Options(Box::new(turn.options)));
        }
        at = source;
    }
    Ok(Copied::Nothing)
}

/// Whether the approval gate holds a call of the chat for the person. Only
/// for the words of a refusal: without an answer the turn just runs.
async fn waits_for_permission(deps: &Deps, session_id: &str, timeout_ms: u64) -> bool {
    let request = CallRequest {
        function_id: "approval::list-pending".into(),
        payload: json!({ "session_id": session_id, "limit": 1 }),
        action: None,
        timeout_ms: Some(timeout_ms),
    };
    deps.iii.call(request).await.is_ok_and(|answer| {
        answer["pending"]
            .as_array()
            .is_some_and(|held| !held.is_empty())
    })
}

/// iii as the agent that had the chat: with its model and, when it ran as one,
/// its profile.
pub(super) async fn old_agent(deps: &Deps, mut agent: Agent, turn: Option<&TurnRecord>) -> Agent {
    let Some(turn) = turn else { return agent };
    if let Some(model) = ran_model(deps, &turn.options).await {
        agent.model = Some(model);
    }
    agent.profile = turn
        .options
        .agent
        .as_ref()
        .map(|profile| profile.name.as_ref().unwrap_or(&profile.id).clone());
    agent
}

/// The model of a turn of iii's, as a person knows it.
pub(crate) async fn ran_model(deps: &Deps, options: &TurnOptions) -> Option<RanModel> {
    let id = &options.model;
    if id.is_empty() {
        return None;
    }
    Some(RanModel {
        name: model_name(deps, options.provider.as_deref(), id).await,
        id: id.clone(),
    })
}

/// The chat's metadata that says what it runs on, for iii's agent.
const RUNS_ON: [&str; 3] = ["model", "thinking_level", "speed"];
/// The chat's metadata of what was chosen for it in iii before: its profile,
/// instructions and skills. They stayed behind when it left and do not come
/// back, so the chat must not go on showing them.
pub(super) const CHOSEN_HERE: [&str; 3] = ["agent_profile", "system_prompt", "skills"];

/// The profile of a plain chat of iii's.
const PLAIN_PROFILE: &str = "default";

/// What a chat that comes back to iii had of [`CHOSEN_HERE`], for its line to say
/// that it is not in force any more.
pub(super) fn not_brought_back(metadata: &Map<String, Value>) -> Option<NotBack> {
    let past = metadata.get(PAST_KEY).and_then(Value::as_array)?;
    if !past.iter().any(|past| past["harness"] == III) {
        return None;
    }
    let [profile, prompt, skills] = CHOSEN_HERE.map(|key| metadata.get(key));
    let profile = profile.filter(|p| p["id"].is_string() && p["id"] != PLAIN_PROFILE);
    let has = [
        ("profile", profile.is_some()),
        (
            "instructions",
            profile.is_none() && prompt.is_some_and(|prompt| !prompt.is_null()),
        ),
        (
            "skills",
            skills
                .and_then(Value::as_array)
                .is_some_and(|s| !s.is_empty()),
        ),
    ];
    let has = has.into_iter().filter(|(_, there)| *there);
    let kinds: Vec<String> = has.map(|(kind, _)| kind.to_string()).collect();
    let name = profile.and_then(|p| p["name"].as_str().or(p["id"].as_str()));
    (!kinds.is_empty()).then(|| NotBack {
        kinds,
        profile: name.map(str::to_string),
    })
}

/// Note in `past`, the list of earlier agents that ends with iii, what the chat
/// ran on here, for the day it comes back: the chat's own settings, else its
/// last turn's.
pub(super) fn remember(past: &mut Value, metadata: &Map<String, Value>, turn: Option<&TurnRecord>) {
    let Some(iii) = past.as_array_mut().and_then(|past| past.last_mut()) else {
        return;
    };
    let chosen = |key: &str| {
        let value = metadata.get(key)?;
        value
            .as_str()
            .is_some_and(|text| !text.is_empty())
            .then(|| value.clone())
    };
    if chosen("model").is_some() {
        for key in RUNS_ON {
            if let Some(value) = chosen(key) {
                iii[key] = value;
            }
        }
    } else if let Some(options) = turn
        .map(|turn| &turn.options)
        .filter(|o| !o.model.is_empty())
    {
        let provider = options.provider.as_deref();
        iii["model"] = json!(super::send::session_model_key(&options.model, provider));
        if let Some(level) = options.thinking_level {
            iii["thinking_level"] = json!(level);
        }
    }
}

/// What a chat runs on that comes to iii without a pick: what it last ran on
/// here, else what new chats start with. Empty when neither is known; then the
/// next message has to name a model.
pub(super) async fn last_choice(deps: &Deps, metadata: &Map<String, Value>) -> Map<String, Value> {
    let past = metadata.get(PAST_KEY).and_then(Value::as_array);
    let mut past = past.into_iter().flatten().rev();
    if let Some(iii) = past.find(|past| past["harness"] == III && past["model"].is_string()) {
        let kept = |key: &str| Some((key.to_string(), iii.get(key)?.clone()));
        return RUNS_ON.into_iter().filter_map(kept).collect();
    }
    let Some(default) = deps.cfg().await.default_model.clone() else {
        return Map::new();
    };
    let level = default
        .thinking_level
        .map(|level| ("thinking_level", level));
    [Some(("model", default.model)), level]
        .into_iter()
        .flatten()
        .map(|(key, value)| (key.to_string(), Value::String(value)))
        .collect()
}

/// What the router's list calls a model; `None` when it lists none by that id,
/// gives it no name, or does not answer.
async fn model_name(deps: &Deps, provider: Option<&str>, id: &str) -> Option<String> {
    let model = match deps.router().await.model_lookup(provider, id).await {
        ModelLookup::Found(model) => *model,
        // Several providers serve it: one model, whoever ran it.
        ModelLookup::Shared(rows) => rows.into_iter().next()?,
        ModelLookup::Unlisted | ModelLookup::Failed(_) => return None,
    };
    model.display_name.filter(|name| !name.trim().is_empty())
}

/// What was chosen for the chat in iii and no other agent takes over, by kind.
/// What every chat of iii's has, its default prompt and the list of skills, is
/// nobody's choice.
pub(super) async fn left_behind(
    deps: &Deps,
    session_id: &str,
    turn: Option<&TurnRecord>,
) -> Vec<String> {
    let Some(options) = turn.map(|turn| &turn.options) else {
        return Vec::new();
    };
    let profile = options.agent.as_ref().map(|agent| agent.id.as_str());
    let filtered = options
        .skill_context
        .as_ref()
        .is_some_and(|skills| skills.filter.is_some());
    [
        ("profile", options.agent.is_some()),
        (
            "instructions",
            options.agent.is_none() && has_own_prompt(deps, session_id).await,
        ),
        ("skills", filtered || options.skills_prompt.is_some()),
        ("hooks", deps.hooks.any_bound_to(session_id, profile)),
    ]
    .into_iter()
    .filter(|(_, there)| *there)
    .map(|(kind, _)| kind.to_string())
    .collect()
}

/// Whether the chat's prompt is another than iii's default one. A prompt that
/// cannot be read names nothing.
async fn has_own_prompt(deps: &Deps, session_id: &str) -> bool {
    let timeout = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn(&deps.iii, session_id, timeout).await;
    let prompt = turn
        .ok()
        .flatten()
        .and_then(|turn| turn.options.system_prompt);
    let Some(prompt) = prompt.filter(|prompt| prompt != crate::prompt::DEFAULT) else {
        return false;
    };
    prompt != crate::prompt::effective_default(&deps.iii).await.identity
}

/// What every client of iii's keeps from its chats' agents, whatever the chat:
/// the console's `FALLBACK_FUNCTION_POLICY`.
const CLIENTS_DENY: [&str; 4] = [
    "approval::*",
    "configuration::register",
    "configuration::ensure",
    "shell::workspace::*",
];

/// Whether this chat could call less than the deployment's other chats: not
/// every function, or something denied that neither the clients nor the
/// deployment's own rules deny everywhere. A deny nobody can place counts. No
/// policy, or one that does not compile, lets a chat call nothing. An error
/// when it hangs on the deployment's rules and they cannot be read.
async fn is_limited(deps: &Deps, functions: Option<&FunctionPolicy>) -> Result<bool, String> {
    let Some(policy) = functions.filter(|policy| crate::policy::compiles(policy)) else {
        return Ok(true);
    };
    if !policy.allow.iter().any(|pattern| pattern == "*") {
        return Ok(true);
    }
    let own: Vec<&String> = policy
        .deny
        .iter()
        .filter(|pattern| !CLIENTS_DENY.contains(&pattern.as_str()))
        .collect();
    if own.is_empty() {
        return Ok(false);
    }
    let deployment = deployment_denies(deps).await?;
    Ok(own.iter().any(|pattern| !deployment.contains(pattern)))
}

/// The approval gate's configuration entry, when the gate is not there to name
/// its own.
pub(super) const GATE_ENTRY: &str = "approval-gate";

/// The deny rules of the approval gate, which the console adds to every chat,
/// as they are stored: none on a deployment that has no gate. A gate that is
/// only stopped still has its entry.
async fn deployment_denies(deps: &Deps) -> Result<Vec<String>, String> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let call = |function_id: &str, payload: Value| {
        deps.iii.call(CallRequest {
            function_id: function_id.into(),
            payload,
            action: None,
            timeout_ms: Some(timeout),
        })
    };
    let named = call("approval-gate::configuration-id", json!({})).await;
    let id = match named.map_err(|error| error.to_string()) {
        Ok(named) => named["id"]
            .as_str()
            .ok_or("the approval gate did not name its entry")?
            .to_string(),
        Err(error) if is_gone(&error) => GATE_ENTRY.to_string(),
        Err(error) => return Err(error),
    };
    let entry = call("configuration::get", json!({ "id": id, "raw": true })).await;
    match entry.map_err(|error| error.to_string()) {
        Ok(entry) => Ok(deny_rules(&entry["value"]["rules"])),
        Err(error) if crate::configuration::is_not_found(&error) => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

/// The patterns `rules` deny, read as the console reads them: `"!<pattern>"`,
/// or `{ function, action: "deny" }`.
fn deny_rules(rules: &Value) -> Vec<String> {
    let rules = rules.as_array().into_iter().flatten();
    rules
        .filter_map(|rule| match rule {
            Value::String(rule) => rule.strip_prefix('!'),
            rule if rule["action"] == "deny" => rule["function"].as_str(),
            _ => None,
        })
        .map(str::to_string)
        .collect()
}

/// The chat has moved: iii's record of its last turn goes, so that
/// `harness::status` speaks of the new agent's turns alone. A send repeated
/// later is still known.
pub(super) async fn forget(deps: &Deps, session_id: &str, turn: Option<&TurnRecord>) {
    if let Err(error) = remove(deps, session_id, turn).await {
        tracing::warn!(session_id, %error, "harness switch: iii's turn record not cleared");
    }
}

/// Remove a record that outlived the move: gone in most chats.
pub(crate) async fn forget_leftover(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
    remove(deps, session_id, turn.as_ref()).await
}

async fn remove(
    deps: &Deps,
    session_id: &str,
    turn: Option<&TurnRecord>,
) -> Result<(), HarnessError> {
    let Some(turn) = turn else { return Ok(()) };
    let timeout = deps.cfg().await.session_timeout_ms;
    crate::state::note_sends(&deps.iii, turn.taken(), timeout).await;
    crate::state::delete_turn(&deps.iii, session_id, timeout).await
}

#[cfg(test)]
#[path = "switch_to_iii_tests.rs"]
mod to_iii_tests;
