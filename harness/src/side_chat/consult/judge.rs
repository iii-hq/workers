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
use crate::ask_store::Entry;
use crate::call_card::{self, Always, CallCard, function_name};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::hooks::changed::ChangedByHook;
use crate::hooks::runner::PreCallOutcome;
use crate::types::turn::TurnRecord;

/// Who holds a call that waits for the person's card.
pub const HOLDER: &str = "harness::side-chat::judge";
/// `deliver_to` of its cards: the answer comes back here, to no worker.
pub const DELIVER_TO: &str = "harness::side-chat";
/// `<harness>::permissions::check`.
const CHECK_SUFFIX: &str = "::permissions::check";
const CHECK_TIMEOUT: Duration = Duration::from_secs(8);

const ALLOW_HERE: &str = "Always allow in this side chat";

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
    let here = call_card::is_here(function_id, namespace);
    if here && TELLS_OF_III.contains(&function_id) {
        return (Verdict::Run { reads: true }, args.clone());
    }
    // Another machine's files and commands are not the conversation's.
    let plan = here.then(|| translate(function_id, args, root)).flatten();
    let plan = match plan {
        Some(Ok(plan)) => plan,
        Some(Err(refused)) => return (Verdict::Refuse(refused), args.clone()),
        None => {
            let named = function_name(function_id, namespace);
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
            let card =
                card.unwrap_or_else(|| call_card::of_function(function_id, namespace, &arguments));
            let opened = open_card(deps, record, call_id, function_id, namespace, card);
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

async fn open_card(
    deps: &Deps,
    record: &TurnRecord,
    call_id: &str,
    function_id: &str,
    namespace: &str,
    card: Map<String, Value>,
) -> Result<(), HarnessError> {
    let rule = card
        .get("side_chat_rule")
        .and_then(Value::as_str)
        .map(str::to_string);
    let translated = card.get("kind") != Some(&json!("function"));
    let high = card.get("risk").and_then(|risk| risk.get("level")) == Some(&json!("high"));
    let kept = match (&rule, translated) {
        _ if high => None,
        (Some(rule), true) => Some(json!({ "text": rule, "plain": rule })),
        (None, false) if allowed_by_name(function_id) => {
            let named = function_name(function_id, namespace);
            Some(json!({ "text": named, "plain": format!("every call of {named}") }))
        }
        _ => None,
    };
    let asked = CallCard {
        record,
        call_id,
        question_id: call_card::question_id("sc_", record, call_id),
        card,
        // What the harness's own card offers (a rule in the conversation, a
        // saved one) would change the conversation: this one stays in here.
        always: kept.map(|rule| Always {
            id: "always_side_chat",
            label: ALLOW_HERE,
            scope: "side_chat",
            offered: "side_chat_only",
            rule,
        }),
        asker: "The side chat asks",
        on_deny: "The side chat goes on without it",
        deliver_to: DELIVER_TO,
    };
    call_card::open(deps, asked).await
}

/// The person answered a card of [`open_card`]: the held call runs, or ends
/// with their no. `false`: nothing waits for it any more.
pub(crate) async fn answered(deps: &Deps, entry: &Entry) -> bool {
    let Some(answer) = call_card::answer(deps, entry).await else {
        return false;
    };
    if let Some(permission) = &entry.card.permission
        && let Some(rule) = answer.always.as_deref()
        && let Err(error) = allow_here(deps, &entry.session_id, permission, rule).await
    {
        // It still runs this once: the person said yes to it.
        tracing::warn!(session_id = %entry.session_id, %error, "could not keep what the side chat may do");
    }
    call_card::settle(deps, entry, answer);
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
    call_card::withdraw(deps, session_id, turn_id, DELIVER_TO).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_held_here_runs_the_whole_chain_when_it_is_released() {
        assert_eq!(resumes_after(HOLDER), None);
        assert_eq!(resumes_after("approval::gate"), Some("approval::gate"));
    }
}
