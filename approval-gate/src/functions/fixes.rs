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

use std::time::{Duration, Instant};

use iii_sdk::CallRequest;
use serde_json::json;

use super::{Deps, gate};
use crate::config::WorkerConfig;
use crate::ladder::CallView;
use crate::types::{Did, FixDid, HookInput, WithoutOk};

const ALLOWS: &str = "iii-cloud::handoff::allows";
const SENDS: &str = "iii-cloud::handoff::push";
const CHANGES: [&str; 4] = [
    "coder::create-file",
    "coder::update-file",
    "coder::delete-file",
    "coder::move",
];

/// How long the gate waits: the worker reads its own records, the copy and,
/// for a send, the chat.
const ANSWER_BUDGET: Duration = Duration::from_secs(2);

/// Why `call`, which nothing decided, goes on without a person; `None`: it asks.
pub async fn pass(
    deps: &Deps,
    cfg: &WorkerConfig,
    input: &HookInput,
    call: &CallView<'_>,
    started: Instant,
) -> Option<WithoutOk> {
    let did = match call.function_id {
        SENDS => Did::SentByTheFix,
        function if CHANGES.contains(&function) => Did::FileChangedByTheFix,
        _ => return None,
    };
    // Another namespace is another machine. A `rules` list that is not valid
    // as a whole might have decided the call.
    if call.namespace != call.implicit_namespace || cfg.rules_if_valid().is_none() {
        return None;
    }
    let budget = gate::time_left(started).min(ANSWER_BUDGET);
    let request = CallRequest {
        function_id: ALLOWS.into(),
        payload: json!({
            "session_id": call.session_id,
            "turn_id": input.turn_id,
            "parent": input.parent,
            "function_id": call.function_id,
            "arguments": call.arguments,
        }),
        action: None,
        timeout_ms: Some(budget.as_millis() as u64),
    };
    let answer = tokio::time::timeout(budget, deps.iii.call(request)).await;
    let answer = answer.ok()?.ok()?;
    let handoff_id = answer["handoff_id"].as_str()?.to_owned();
    (answer["allowed"] == json!(true)).then_some(WithoutOk {
        without_ok: FixDid { did, handoff_id },
    })
}
