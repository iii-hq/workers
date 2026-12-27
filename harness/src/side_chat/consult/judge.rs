//! What a side chat may do: what the conversation it consults may do at that
//! moment, asked of the harness that runs the conversation
//! (`claude-code::permissions::check`), once for every call.
//!
//! [`translate`] says a call in that harness's words, and what the harness
//! judged is what runs: `verdict` answers with the arguments to run it with.
//! A call the conversation would run runs; one it would refuse is refused;
//! for one it would ask about, the person gets a permission card in the side
//! chat and the call is held. What the harness has no name for, what is not
//! understood in full, and anything it does not answer, is a card. A call is
//! judged again when its card is allowed ([`release`]): what the conversation
//! refuses by then does not run. approval-gate, where an engine runs it, still
//! judges the call after this: the stricter of the two wins.

use std::time::Duration;

use iii_sdk::protocol::CallRequest;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::ConsultRecord;
use super::translate::{ToolCall, running, translate, without};
use crate::ask::{AskAbout, AskClass, AskOption, AskQuestion, AskRequest, CardObjects};
use crate::ask_store::{Entry, WithdrawReason, WithdrawRequest};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::function_resolve::FunctionResolveRequest;
use crate::hooks::changed::ChangedByHook;
use crate::hooks::runner::PreCallOutcome;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;
use crate::types::turn::{CallState, TurnRecord};

/// Who holds a call that waits for the person's card.
pub const HOLDER: &str = "harness::side-chat::judge";
/// `deliver_to` of its cards: the answer comes back here, to no worker.
pub const DELIVER_TO: &str = "harness::side-chat";
/// `<harness>::permissions::check`.
const CHECK_SUFFIX: &str = "::permissions::check";
const CHECK_TIMEOUT: Duration = Duration::from_secs(8);

const ALLOW_ONCE: &str = "Allow once";
const ALLOW_HERE: &str = "Always allow in this side chat";
const DENY: &str = "Deny";

/// Functions of iii that only tell what iii has: no conversation's rules
/// speak of them, and they read nothing of the person's.
const TELLS_OF_III: [&str; 4] = [
    "engine::functions::list",
    "engine::functions::info",
    "engine::workers::list",
    "engine::workers::info",
];

/// The functions that "always" may be said of by their name: each only tells
/// what its name says, whatever it is given, and changes nothing. For any
/// other, what a call does is in what it is given (a command, a query, a
/// page, another function): the person is asked each time, unless the
/// conversation's harness offers a rule of its own.
const REMEMBERED: [&str; 12] = [
    "cron::runs::list",
    "cron::schedules::get",
    "cron::schedules::list",
    "github::issue::list",
    "github::issue::view",
    "github::pr::diff",
    "github::pr::files",
    "github::pr::list",
    "github::pr::view",
    "github::repo::view",
    "kanban::ticket::get",
    "kanban::ticket::list",
];

/// Whether "always" may mean every call of `function_id`.
fn allowed_by_name(function_id: &str) -> bool {
    REMEMBERED.contains(&function_id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Decision {
    Allow,
    Deny,
    Ask,
}

/// The answer of `<harness>::permissions::check`.
#[derive(Debug, Clone, Deserialize)]
struct Checked {
    decision: Decision,
    #[serde(default)]
    reason: Option<String>,
    /// It only reads.
    #[serde(default)]
    reads: bool,
    /// The rule that would allow it from now on.
    #[serde(default)]
    rule: Option<String>,
    /// For `ask`: the permission card, as the harness draws its own.
    #[serde(default)]
    card: Option<Map<String, Value>>,
    /// For a search: files it must leave out, and folders (`…/`).
    #[serde(default)]
    leaves_out: Vec<String>,
    /// For a command: the words that must run in place of its own.
    #[serde(default)]
    runs: Option<Vec<String>>,
}

/// What becomes of a call.
#[derive(Debug, Clone, PartialEq)]
enum Verdict {
    /// It runs; `reads`: it changes nothing.
    Run {
        reads: bool,
    },
    Refuse(String),
    /// The person is asked, with the harness's card or, when it has none,
    /// one of the call itself.
    Card(Option<Map<String, Value>>),
}

async fn check(deps: &Deps, consult: &ConsultRecord, call: &ToolCall) -> Result<Checked, String> {
    let function_id = format!("{}{CHECK_SUFFIX}", consult.harness);
    let request = CallRequest {
        function_id: function_id.clone(),
        payload: json!({
            "session_id": consult.conversation_id,
            "tool": call.tool,
            "input": call.input,
            "allow": consult.allowed,
        }),
        action: None,
        timeout_ms: Some(CHECK_TIMEOUT.as_millis() as u64),
    };
    let answer = tokio::time::timeout(CHECK_TIMEOUT, deps.iii.call(request))
        .await
        .map_err(|_| format!("{function_id} timed out"))?
        .map_err(|error| format!("{function_id}: {error}"))?;
    serde_json::from_value(answer).map_err(|error| format!("{function_id}: {error}"))
}

/// What becomes of a call, and the arguments it runs with when it does.
async fn verdict(
    deps: &Deps,
    consult: &ConsultRecord,
    function_id: &str,
    namespace: &str,
    args: &Value,
    root: Option<&str>,
) -> (Verdict, Value) {
    let here = is_here(function_id, namespace);
    if here && TELLS_OF_III.contains(&function_id) {
        return (Verdict::Run { reads: true }, args.clone());
    }
    // Another machine's files and commands are not the conversation's.
    let plan = here.then(|| translate(function_id, args, root)).flatten();
    let plan = match plan {
        Some(Ok(plan)) => plan,
        Some(Err(refused)) => return (Verdict::Refuse(refused), args.clone()),
        None => {
            let named = function_name(function_id, namespace, here);
            let allowed =
                allowed_by_name(function_id) && consult.allowed_functions.contains(&named);
            let verdict = if allowed {
                Verdict::Run { reads: false }
            } else {
                Verdict::Card(None)
            };
            return (verdict, args.clone());
        }
    };
    let mut arguments = plan.arguments;
    let mut reads = true;
    // The card of each call that is asked about.
    let mut asks: Vec<Map<String, Value>> = Vec::new();
    for call in &plan.calls {
        match check(deps, consult, call).await {
            Ok(checked) => {
                let folder = call.input["file_path"].as_str().unwrap_or_default();
                if without(function_id, &mut arguments, folder, &checked.leaves_out).is_none() {
                    let refused = "The conversation may not read some files in there, and they \
                                   could not be left out: search a narrower folder.";
                    return (Verdict::Refuse(refused.into()), args.clone());
                }
                if let Some(argv) = &checked.runs
                    && running(function_id, &mut arguments, argv).is_none()
                {
                    let refused = "It could not be made to run as the conversation allows it.";
                    return (Verdict::Refuse(refused.into()), args.clone());
                }
                match checked.decision {
                    Decision::Allow => reads &= checked.reads,
                    Decision::Deny => {
                        let refused = checked.reason.unwrap_or_else(|| {
                            format!("{} does not allow this in the conversation.", consult.name)
                        });
                        return (Verdict::Refuse(refused), args.clone());
                    }
                    Decision::Ask => {
                        let mut card = checked.card.unwrap_or_default();
                        match checked.rule {
                            Some(rule) => card.insert("side_chat_rule".into(), json!(rule)),
                            None => card.remove("side_chat_rule"),
                        };
                        asks.push(card);
                    }
                }
            }
            Err(error) => {
                tracing::warn!(session_id = %consult.session_id, %error, "the conversation's harness did not say whether a side chat's call may run; the person is asked");
                asks.push(Map::new());
            }
        }
    }
    let verdict = match asks.len() {
        // The harness's card would not show what is not in its words.
        _ if !plan.sure => Verdict::Card(None),
        0 => Verdict::Run { reads },
        // All that is asked about, and the rule that would allow it all.
        1 => Verdict::Card(asks.pop().filter(|card| card.contains_key("plain"))),
        // It would show one of the things alone.
        _ => Verdict::Card(None),
    };
    (verdict, Value::Object(arguments))
}

/// Whether `namespace` is the machine the side chat's conversation is on.
fn is_here(function_id: &str, namespace: &str) -> bool {
    namespace == crate::clients::engine::resolve_namespace(function_id, None)
}

/// A function as `allowed_functions` keeps it: of another machine, with the
/// machine.
fn function_name(function_id: &str, namespace: &str, here: bool) -> String {
    if here {
        function_id.to_string()
    } else {
        format!("{function_id} on {namespace}")
    }
}

/// The hooks a released call resumes after: the holder's place in the chain,
/// or all of them when it was held here, before the chain.
pub fn resumes_after(held_by: &str) -> Option<&str> {
    (held_by != HOLDER).then_some(held_by)
}

/// [`crate::hooks::HookRegistry::run_pre_call`], with this judgement before
/// it in a side chat that consults a conversation. `may_hold` is false where
/// nothing could be shown to the person: the call is then refused.
#[allow(clippy::too_many_arguments)]
pub async fn pre_call(
    deps: &Deps,
    record: &TurnRecord,
    step: u64,
    call_id: &str,
    function_id: &str,
    namespace: &str,
    arguments: &Value,
    description: Option<&str>,
    may_hold: bool,
) -> PreCallOutcome {
    let consult = match super::of_turn(deps, record).await {
        Ok(consult) => consult,
        Err(error) => return PreCallOutcome::Deny(error.to_string()),
    };
    let given = arguments;
    let mut arguments = given.clone();
    // An app's picture gets the arguments the chat shows, or none.
    let mut changed = ChangedByHook::default();
    if let Some(consult) = consult {
        let root = record.options.filesystem_root();
        let (verdict, judged) =
            verdict(deps, &consult, function_id, namespace, &arguments, root).await;
        arguments = judged;
        changed.input = arguments != *given;
        if let Verdict::Refuse(reason) = verdict {
            return PreCallOutcome::Deny(reason);
        }
        if verdict != (Verdict::Run { reads: true })
            && let Err(reason) = super::talk::settled(deps, record).await
        {
            return PreCallOutcome::Deny(reason);
        }
        if let Verdict::Card(card) = verdict {
            if !may_hold {
                return PreCallOutcome::Deny(
                    "The person would have to allow this, and cannot be asked from here.".into(),
                );
            }
            let card = card.unwrap_or_else(|| plain_card(function_id, namespace, &arguments));
            let opened = open_card(
                deps,
                record,
                &consult,
                call_id,
                function_id,
                namespace,
                card,
            );
            return match opened.await {
                Ok(()) => PreCallOutcome::Hold {
                    held_by: HOLDER.into(),
                    arguments,
                    annotations: Map::new(),
                    changed_by_hook: changed,
                },
                Err(error) => PreCallOutcome::Deny(format!(
                    "The person would have to allow this, and could not be asked: {error}"
                )),
            };
        }
    }
    deps.hooks
        .run_pre_call(
            record,
            step,
            call_id,
            function_id,
            namespace,
            &arguments,
            description,
            None,
        )
        .await
        .noting(changed)
}

/// A held call the person allowed, about to run: what the conversation
/// refuses by now is refused, whoever held it. The arguments it runs with, or
/// why it does not.
pub async fn release(
    deps: &Deps,
    record: &TurnRecord,
    function_id: &str,
    namespace: &str,
    arguments: Value,
) -> Result<Value, String> {
    let consult = super::of_turn(deps, record)
        .await
        .map_err(|error| error.to_string())?;
    let Some(consult) = consult else {
        return Ok(arguments);
    };
    let root = record.options.filesystem_root();
    match verdict(deps, &consult, function_id, namespace, &arguments, root).await {
        (Verdict::Refuse(reason), _) => Err(reason),
        (Verdict::Run { .. } | Verdict::Card(_), arguments) => Ok(arguments),
    }
}

/// The card of a call the conversation's harness has no name for: the
/// function and what it is given.
fn plain_card(function_id: &str, namespace: &str, args: &Value) -> Map<String, Value> {
    let mut shown = args.clone();
    if let Some(map) = shown.as_object_mut() {
        map.remove("fs_scope");
    }
    let mut text = shown.to_string();
    let bytes = text.len();
    text.truncate(text.floor_char_boundary(6_000));
    let named = function_name(function_id, namespace, is_here(function_id, namespace));
    let mut card = json!({
        "v": 2,
        "kind": "function",
        "kind_label": "iii function",
        "tool": function_id,
        "plain": format!("Call {named}"),
        "details": { "input": text, "truncated": bytes > 6_000, "bytes_total": bytes },
        "risk": { "level": "normal", "marks": [] },
    });
    match card.take() {
        Value::Object(card) => card,
        _ => Map::new(),
    }
}

async fn open_card(
    deps: &Deps,
    record: &TurnRecord,
    consult: &ConsultRecord,
    call_id: &str,
    function_id: &str,
    namespace: &str,
    mut card: Map<String, Value>,
) -> Result<(), HarnessError> {
    let rule = card
        .get("side_chat_rule")
        .and_then(Value::as_str)
        .map(str::to_string);
    // What the harness's own card offers (a rule in the conversation, a
    // saved one) would change the conversation: this one stays in here.
    let mut choices =
        vec![json!({ "id": "allow_once", "label": ALLOW_ONCE, "kind": "allow_once" })];
    let translated = card.get("kind") != Some(&json!("function"));
    let high = card.get("risk").and_then(|risk| risk.get("level")) == Some(&json!("high"));
    let always = match (&rule, translated) {
        _ if high => None,
        (Some(rule), true) => Some(json!({ "text": rule, "plain": rule })),
        (None, false) if allowed_by_name(function_id) => {
            let here = is_here(function_id, namespace);
            let named = function_name(function_id, namespace, here);
            Some(json!({ "text": named, "plain": format!("every call of {named}") }))
        }
        _ => None,
    };
    if let Some(rule) = &always {
        choices.push(json!({ "id": "always_side_chat", "label": ALLOW_HERE,
            "kind": "allow_always", "scope": "side_chat", "rule": rule }));
    }
    choices.push(json!({ "id": "deny", "label": DENY, "kind": "deny" }));
    let plain = card
        .get("plain")
        .and_then(Value::as_str)
        .unwrap_or(function_id)
        .to_string();
    let offered = if always.is_some() {
        "side_chat_only"
    } else {
        "none"
    };
    card.insert("choices".into(), json!(choices));
    card.insert("always".into(), json!(offered));
    card.insert("request_id".into(), json!(call_id));
    card.insert("tool_use_id".into(), json!(call_id));
    card.insert("asked_ms".into(), json!(AgentMessage::now_ms()));
    let options = choices
        .iter()
        .map(|choice| AskOption {
            label: choice["label"].as_str().unwrap_or_default().into(),
            description: Some(match choice["kind"].as_str() {
                Some("allow_once") => "This time only".to_string(),
                Some("deny") => "The side chat goes on without it".to_string(),
                _ => choice["rule"]["plain"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            }),
            recommended: false,
        })
        .collect();
    let request = AskRequest {
        questions: vec![AskQuestion {
            header: "Permission".into(),
            question: format!("The side chat asks: {plain}"),
            multi_select: false,
            options,
            free_text: false,
        }],
        about: AskAbout {
            class: AskClass::Security,
            why: Some(plain),
            ..AskAbout::default()
        },
        expires_in_min: None,
        on_expiry: Default::default(),
    };
    let card = CardObjects {
        permission: Some(card),
        ..CardObjects::default()
    };
    card.validate().map_err(HarnessError::InvalidRequest)?;
    crate::ask_store::accept_card(
        deps,
        &record.session_id,
        &record.turn_id,
        &question_id(&consult.session_id, &record.turn_id, call_id),
        &request,
        &card,
        Some(DELIVER_TO.into()),
    )
    .await
    .map(|_| ())
}

fn question_id(session_id: &str, turn_id: &str, call_id: &str) -> String {
    crate::ids::function_result_entry_id(&format!("{session_id}_{turn_id}"), call_id)
        .replacen("e_", "sc_", 1)
}

/// The person answered a card of [`open_card`]: the held call runs, or ends
/// with their no. `false`: nothing waits for it any more. The call itself is
/// not waited for (a command may take minutes).
pub(crate) async fn answered(deps: &Deps, entry: &Entry) -> bool {
    let Some(permission) = &entry.card.permission else {
        return false;
    };
    let call_id = permission
        .get("tool_use_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let chosen = entry
        .answers
        .as_ref()
        .and_then(|answers| answers.first())
        .and_then(|answer| answer.choice.clone());
    let choice = permission
        .get("choices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|choice| choice["label"].as_str() == chosen.as_deref());
    let kind = choice
        .and_then(|choice| choice["kind"].as_str())
        .unwrap_or("deny");
    let timeout = deps.cfg().await.session_timeout_ms;
    let waits = match crate::state::get_turn_unhydrated(&deps.iii, &entry.session_id, timeout).await
    {
        Ok(Some(turn)) => {
            turn.turn_id == entry.turn_id
                && !turn.status.is_terminal()
                && turn
                    .calls
                    .get(&call_id)
                    .is_some_and(|call| call.state == CallState::Pending)
        }
        Ok(None) => false,
        Err(error) => {
            tracing::warn!(session_id = %entry.session_id, %error, "could not read the turn a permission was given to");
            false
        }
    };
    if !waits {
        return false;
    }
    if kind == "allow_always"
        && let Some(rule) = choice.and_then(|choice| choice["rule"]["text"].as_str())
        && let Err(error) = allow_here(deps, &entry.session_id, permission, rule).await
    {
        // It still runs this once: the person said yes to it.
        tracing::warn!(session_id = %entry.session_id, %error, "could not keep what the side chat may do");
    }
    let mut resolve = FunctionResolveRequest {
        session_id: entry.session_id.clone(),
        turn_id: entry.turn_id.clone(),
        function_call_id: call_id,
        action: Some("execute".into()),
        ..FunctionResolveRequest::default()
    };
    if !matches!(kind, "allow_once" | "allow_always") {
        let message = "The person said no to this. Do not try it another way; go on without it, or \
                       say what you would need.";
        resolve.action = Some("deliver".into());
        resolve.content = Some(vec![ContentBlock::text(message)]);
        resolve.is_error = Some(true);
        resolve.details = Some(json!({ "error": "denied_by_person", "message": message }));
    }
    let deps = deps.clone();
    tokio::spawn(async move {
        let session_id = resolve.session_id.clone();
        if let Err(error) = crate::deferred::resolve(&deps, resolve).await {
            tracing::error!(session_id, %error, "a call the person decided on could not go on");
        }
    });
    true
}

async fn allow_here(
    deps: &Deps,
    session_id: &str,
    permission: &Map<String, Value>,
    rule: &str,
) -> Result<(), HarnessError> {
    let keep = |consult: &mut ConsultRecord| {
        let list = if permission.get("kind") == Some(&json!("function")) {
            &mut consult.allowed_functions
        } else {
            &mut consult.allowed
        };
        if !list.iter().any(|kept| kept == rule) {
            list.push(rule.to_string());
        }
    };
    super::change(deps, session_id, keep).await.map(|_| ())
}

/// A turn of a side chat ended: its open cards ask about nothing any more.
pub(crate) async fn withdraw_cards(deps: &Deps, session_id: &str, turn_id: &str) {
    match super::record(deps, session_id).await {
        Ok(Some(_)) => {}
        Ok(None) => return,
        Err(error) => {
            tracing::warn!(session_id, %error, "could not tell whether a side chat has open cards");
            return;
        }
    }
    let entries = match crate::ask_store::all(deps).await {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(session_id, %error, "could not list a side chat's open cards");
            return;
        }
    };
    for entry in entries.into_iter().filter(|entry| {
        entry.session_id == session_id
            && entry.turn_id == turn_id
            && entry.deliver_to.as_deref() == Some(DELIVER_TO)
            && entry.is_open()
    }) {
        let request = WithdrawRequest {
            session_id: entry.session_id,
            question_id: entry.question_id,
            reason: Some(WithdrawReason::TurnStopped),
            detail: None,
        };
        if let Err(error) = crate::ask_store::withdraw(deps, request).await {
            tracing::warn!(session_id, %error, "could not withdraw a side chat's card");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_held_here_runs_the_whole_chain_when_it_is_released() {
        assert_eq!(resumes_after(HOLDER), None);
        assert_eq!(resumes_after("approval::gate"), Some("approval::gate"));
    }

    #[test]
    fn a_function_card_shows_what_it_is_given_and_no_harness_stamp() {
        let card = plain_card(
            "database::query",
            "default",
            &json!({ "sql": "delete from orders", "fs_scope": { "root": "/w" } }),
        );
        let shown = card["details"]["input"].as_str().unwrap();
        assert!(shown.contains("delete from orders") && !shown.contains("fs_scope"));
        let card = plain_card("shell::exec", "laptop", &json!({}));
        assert_eq!(card["plain"], "Call shell::exec on laptop");
    }
}
