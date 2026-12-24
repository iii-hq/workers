//! Calls that need no person because a fix one of them began covers them: the
//! last question of `approval::gate`, for a call that no rule, grant, floor or
//! policy decided and that does not only read.
//!
//! A person who presses "Fix with your agent" on this machine, or "Fix on
//! <machine>" in iii cloud, lets the fix change the files of its own copy of
//! the code ([`CHANGES`]) and send them to a branch of its own with its pull
//! request ([`SENDS`]). Whether a call is that is for the worker that keeps
//! the fix to say (`iii-cloud`): the gate tells it which session calls, by
//! what the harness says, and asks. No answer in time, an error or no such
//! worker: the call holds, as it would without this.
//!
//! The same answer may say that the arguments of a [`SENDS`] can't be read.
//! Such a call would do nothing, so whatever held it (`always_ask` and the
//! policy included), it goes back to the agent with the reason, and no person
//! is asked. That only ever turns a hold into a refusal.
//!
//! Of a [`SENDS`] that a person decides, the same answer says what it would do
//! ([`Answer::Asks`]): the number of the fix and its pull request are that
//! worker's to know. Without it, the call's own arguments say it.
//!
//! "Deploy the fix" is the person's, and [`goes_live`] is their asking for it in
//! words: the control plane takes that press from the agent of a conversation
//! they opened, when their own words began the turn, and refuses it to any other
//! caller. A question here would ask for what they just asked.
//!
//! A rule, a mode or the policy may let a fix's call go on before that
//! question ([`did`]). Nobody was asked then either, so it is told as what the
//! fix did, as the others are; the answer changes nothing of the call.

use std::time::{Duration, Instant};

use iii_sdk::CallRequest;
use serde_json::{Value, json};

use super::{Deps, gate};
use crate::config::WorkerConfig;
use crate::ladder::CallView;
use crate::types::{Did, FixDid, HookInput, WithoutOk};

/// What the worker says of a call that is about to ask a person.
pub enum Answer {
    /// A fix covers it: it goes on.
    Covered(WithoutOk),
    /// Its arguments can't be read, and why, in words for the agent.
    Unreadable(String),
    /// A sending that a person decides, as the worker that makes it writes it for them.
    Asks(Value),
}

const ALLOWS: &str = "iii-cloud::handoff::allows";
const SENDS: &str = "iii-cloud::handoff::push";
const CHANGES: [&str; 4] = [
    "coder::create-file",
    "coder::update-file",
    "coder::delete-file",
    "coder::move",
];

const RESPOND: &str = "control-plane::attention::respond";
/// What the id of a ready fix begins with, among what waits for the person.
const FIX_ITEM: &str = "control-plane:fix:";

/// Whether `call` puts a ready fix live, which the control plane decides.
pub fn goes_live(cfg: &WorkerConfig, call: &CallView<'_>) -> bool {
    let item = call.arguments["item_id"].as_str();
    call.function_id == RESPOND
        && call.arguments["action_id"] == json!("deploy")
        && item.is_some_and(|id| id.starts_with(FIX_ITEM))
        // Another namespace is another machine. A `rules` list that is not
        // valid as a whole might have decided the call.
        && call.namespace == call.implicit_namespace
        && cfg.rules_if_valid().is_some()
}

/// Changes files too, wherever they are: never what the press covers.
const CHANGES_ANYWHERE: &str = "shell::fs::write";

/// How long a call that goes on anyway waits for whose it is.
const NOTE_BUDGET: Duration = Duration::from_millis(500);
/// How long the gate waits: the worker reads its own records and the copy.
const ANSWER_BUDGET: Duration = Duration::from_secs(2);
/// The same for a send, when it reads the chat too, and looks at GitHub for what
/// would refuse the send after the person's OK.
const SEND_BUDGET: Duration = Duration::from_secs(3);

/// Why `call` asks no person; `None`: it asks. `undecided`: no rule, floor or
/// policy says that a person decides it, so a fix may cover it.
pub async fn ask(
    deps: &Deps,
    cfg: &WorkerConfig,
    input: &HookInput,
    call: &CallView<'_>,
    undecided: bool,
    started: Instant,
) -> Option<Answer> {
    let did = what(call.function_id)?;
    // A `rules` list that is not valid as a whole might have decided the call.
    let may_cover = undecided && cfg.rules_if_valid().is_some();
    // Another namespace is another machine.
    if call.namespace != call.implicit_namespace || !(may_cover || call.function_id == SENDS) {
        return None;
    }
    let question = json!({
        "session_id": call.session_id,
        "turn_id": input.turn_id,
        "parent": input.parent,
        "function_id": call.function_id,
        "arguments": call.arguments,
    });
    let budget = match call.function_id == SENDS {
        true => SEND_BUDGET,
        false => ANSWER_BUDGET,
    };
    let answer = answer(deps, question, budget, started).await?;
    if let Some(why) = answer["unreadable"].as_str()
        && call.function_id == SENDS
    {
        return Some(Answer::Unreadable(why.to_owned()));
    }
    if may_cover
        && answer["allowed"] == json!(true)
        && let Some(handoff_id) = answer["handoff_id"].as_str()
    {
        let handoff_id = handoff_id.to_owned();
        return Some(Answer::Covered(WithoutOk {
            without_ok: FixDid { did, handoff_id },
        }));
    }
    let sends = &answer["sends"];
    (call.function_id == SENDS && sends["title"].is_string()).then(|| Answer::Asks(sends.clone()))
}

/// What a call that goes on with nobody asked is, when a fix makes it. `None`:
/// it is no change and no sending, it is not a fix's, or that is not known.
pub async fn did(
    deps: &Deps,
    input: &HookInput,
    call: &CallView<'_>,
    started: Instant,
) -> Option<WithoutOk> {
    let did = match call.function_id {
        CHANGES_ANYWHERE => Did::FileChangedByTheFix,
        function => what(function)?,
    };
    if call.namespace != call.implicit_namespace {
        return None;
    }
    let question = json!({
        "session_id": call.session_id,
        "turn_id": input.turn_id,
        "parent": input.parent,
        "function_id": call.function_id,
        "arguments": {},
        "decided": true,
    });
    let answer = answer(deps, question, NOTE_BUDGET, started).await?;
    let handoff_id = answer["handoff_id"].as_str()?.to_owned();
    Some(WithoutOk {
        without_ok: FixDid { did, handoff_id },
    })
}

fn what(function_id: &str) -> Option<Did> {
    match function_id {
        SENDS => Some(Did::SentByTheFix),
        function if CHANGES.contains(&function) => Some(Did::FileChangedByTheFix),
        _ => None,
    }
}

async fn answer(deps: &Deps, question: Value, budget: Duration, started: Instant) -> Option<Value> {
    let budget = gate::time_left(started).min(budget);
    let request = CallRequest {
        function_id: ALLOWS.into(),
        payload: question,
        action: None,
        timeout_ms: Some(budget.as_millis() as u64),
    };
    let answer = tokio::time::timeout(budget, deps.iii.call(request)).await;
    answer.ok()?.ok()
}
