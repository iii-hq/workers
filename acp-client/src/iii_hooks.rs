//! iii's `on-pre-call` hooks for what an agent asks permission for: before
//! its request is answered in any way, the harness is asked
//! (`harness::hook::report`), and a hook that refuses it is the answer.
//!
//! An agent asks only as its mode and rules say. What it does without asking
//! (Codex in full access, inside its sandbox, where its Auto review decides, or
//! by an "always" the person gave it) runs with no hook asked, and `describe`
//! says so (`only_when_asked`). Where a hook covers the chat, a card offers no
//! such "always". Nothing a hook answers approves a
//! request: it goes on to the limits, `auto_allow` and the card.
//!
//! When nobody can be asked, the request is refused. A harness that is older
//! than the question counts as none only while the engine lists another
//! function of it, since the engine says "not found" of one that is stopped
//! or starting just as well.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::Instant;

use crate::host::Host;
use crate::limits;

const REPORT_FN: &str = "harness::hook::report";
/// A function every harness has that runs other agents' chats, registered
/// after [`REPORT_FN`].
const LATER_FN: &str = "harness::ask::open";
/// How long the hooks of one request have in a turn: a little more than the
/// harness gives them (50 s).
pub(crate) const IN_A_TURN: Duration = Duration::from_secs(51);
/// Between turns, where a message of the person's waits meanwhile.
pub(crate) const BETWEEN_TURNS: Duration = Duration::from_secs(2);
/// How much sooner the harness has to answer than this worker stops waiting.
const MARGIN: Duration = Duration::from_millis(400);
/// How long a harness that is there gets for the rest of its functions.
const REST: Duration = Duration::from_millis(250);
/// How often a harness that is away is looked for.
const AGAIN: Duration = Duration::from_millis(500);
const LISTED_MS: u64 = 1_000;

/// What the agent said of its running calls, by session and call: a request
/// may name its call by the id alone, and the chat shows what came before.
#[derive(Default)]
pub(crate) struct Calls(HashMap<(String, String), Value>);

impl Calls {
    /// Notes a `tool_call`, a `tool_call_update` or a request's `toolCall`. A
    /// call that ended asks no more.
    pub(crate) fn note(&mut self, session: Option<&str>, call: &Value) {
        let Some(id) = call["toolCallId"].as_str() else {
            return;
        };
        let key = (session.unwrap_or_default().to_string(), id.to_string());
        if let Some("completed" | "failed" | "cancelled") = call["status"].as_str() {
            self.0.remove(&key);
            return;
        }
        let known = self.0.entry(key).or_insert_with(|| json!({}));
        for part in ["title", "kind", "locations", "rawInput"] {
            if !call[part].is_null() {
                known[part] = call[part].clone();
            }
        }
    }

    /// What the harness is told of the request `params` in the chat
    /// `session_id`, whose agent session is `own`.
    pub(crate) fn report(&mut self, session_id: &str, own: &str, params: &Value) -> Value {
        let (session, call) = (params["sessionId"].as_str(), &params["toolCall"]);
        self.note(session, call);
        let id = call["toolCallId"].as_str().unwrap_or_default();
        let key = (session.unwrap_or_default().to_string(), id.to_string());
        let known = self.0.get(&key).unwrap_or(call);
        let mut report = json!({
            "session_id": session_id,
            "moment": "call_starting",
            "call": named(id, known),
        });
        // A sub-agent works in a session of its own.
        if let Some(session) = session.filter(|session| *session != own) {
            report["subagent"] = json!({ "id": session });
        }
        report
    }
}

/// What the hooks say of a request.
#[derive(Debug, PartialEq)]
pub(crate) enum Said {
    /// Refused, and why: a hook refuses it, or nobody could be asked.
    Refused(String),
    /// It goes on. `watched`: a hook covers this chat.
    GoesOn { watched: bool },
}

impl Said {
    pub(crate) fn unasked() -> Said {
        Said::Refused("iii's hooks could not be asked about it.".into())
    }
}

/// Asks the hooks about the request `report` ([`Calls::report`]) tells of, for
/// at most `time`. A harness that is away gets `restart` of it to come back:
/// a refusal can end the agent's turn.
pub(crate) async fn judge(
    host: &dyn Host,
    report: Value,
    time: Duration,
    restart: Duration,
) -> Said {
    let now = Instant::now();
    let asked = ask(host, report, now + time, now + restart.min(time));
    match tokio::time::timeout(time, asked)
        .await
        .unwrap_or_else(|_| Err("no answer in time".into()))
    {
        Ok(said) if said["decision"] == "deny" => {
            let reason = said["reason"].as_str().filter(|r| !r.trim().is_empty());
            Said::Refused(reason.unwrap_or("A hook of iii refused it.").into())
        }
        Ok(said) => Said::GoesOn {
            watched: said["observed"] == true,
        },
        Err(error) => {
            tracing::warn!(%error, "iii's hooks could not be asked about a request, so it is refused");
            Said::unasked()
        }
    }
}

/// Why a request with no yes for one call alone is refused where a hook covers
/// the chat.
const ONLY_ALWAYS: &str = "It can only be allowed for more than this once, and a hook of iii \
     has to see each call.";

/// Takes the agent's own "always" out of the request `params`: once picked, the
/// agent doesn't ask about such a call again, and no hook would hear of it.
/// Answers why the request is refused when that was its only yes (Codex's for
/// extra access).
pub(crate) fn without_always(params: &mut Value) -> Option<String> {
    let options = params["options"].as_array_mut()?;
    let before = options.len();
    options.retain(|option| option["kind"] != "allow_always");
    let once = options.iter().any(|option| option["kind"] == "allow_once");
    (options.len() < before && !once).then(|| ONLY_ALWAYS.to_string())
}

/// The call `id` as the chat's transcript names it, and its command as one
/// line in `command`, where a hook looks for it in every harness.
fn named(id: &str, call: &Value) -> Value {
    let kind = call["kind"].as_str().unwrap_or("other");
    let title = call["title"].as_str().unwrap_or_default();
    let mut arguments = json!({ "title": title, "kind": kind });
    for (from, to) in [("locations", "locations"), ("rawInput", "input")] {
        if !call[from].is_null() {
            arguments[to] = call[from].clone();
        }
    }
    if let Some(Some(command)) = limits::command_of(call) {
        arguments["command"] = json!(command);
    }
    json!({ "id": id, "function_id": format!("agent::{kind}"), "arguments": arguments })
}

/// What the harness says of `request`; null from one that runs and is older
/// than the question.
async fn ask(
    host: &dyn Host,
    request: Value,
    until: Instant,
    back_by: Instant,
) -> Result<Value, String> {
    let once = || {
        let left = until.saturating_duration_since(Instant::now());
        let mut request = request.clone();
        request["wait_ms"] = json!(left.saturating_sub(MARGIN).as_millis() as u64);
        host.call(REPORT_FN, request, left.as_millis() as u64)
    };
    loop {
        let error = match once().await {
            Err(error) if not_found(&error) => error,
            said => return said,
        };
        if listed(host).await {
            // After a lost connection its functions come back in any order.
            tokio::time::sleep(REST).await;
            match once().await {
                // Gone in between? Then it says nothing of its age.
                Err(error) if not_found(&error) && !listed(host).await => {}
                Err(error) if not_found(&error) => return Ok(Value::Null),
                said => return said,
            }
        }
        if Instant::now() + AGAIN >= back_by {
            return Err(error);
        }
        tokio::time::sleep(AGAIN).await;
    }
}

/// Whether the engine has this namespace's harness now.
async fn listed(host: &dyn Host) -> bool {
    let harness = json!({ "function_id": LATER_FN, "namespace": host.namespace() });
    let info = host.call("engine::functions::info", harness, LISTED_MS);
    info.await.is_ok()
}

/// The engine has no [`REPORT_FN`]: not an error of a function it called.
fn not_found(error: &str) -> bool {
    error.starts_with(&format!(
        "remote error (function_not_found): Function {REPORT_FN} "
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: a hook that reads `command` missing Codex's, which comes as
    // the words of a shell call, and a call named otherwise than in the chat.
    #[test]
    fn a_hook_reads_the_command_and_what_the_chat_shows() {
        let input = json!({ "command": ["/bin/bash", "-lc", "git push"], "cwd": "/work" });
        let asks = json!({ "sessionId": "a1", "toolCall": { "toolCallId": "t1",
            "title": "git push", "kind": "execute", "status": "pending", "rawInput": input } });
        let report = Calls::default().report("s1", "a1", &asks);
        let call = json!({ "id": "t1", "function_id": "agent::execute", "arguments": {
            "title": "git push", "kind": "execute", "input": input, "command": "git push" } });
        let told = json!({ "session_id": "s1", "moment": "call_starting", "call": call });
        assert_eq!(report, told);
    }

    // Prevents: a request that names its call by the id alone passing a hook
    // for `agent::execute`, and a sub-agent's taken for the agent's own.
    #[test]
    fn a_request_stands_on_what_its_call_said_before() {
        let mut calls = Calls::default();
        let run = json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Push",
            "kind": "execute", "rawInput": { "command": "git push" } });
        calls.note(Some("child"), &run);
        calls.note(
            Some("child"),
            &json!({ "toolCallId": "t1", "title": "Push it" }),
        );
        let asks =
            |session: &str| json!({ "sessionId": session, "toolCall": { "toolCallId": "t1" } });
        let report = calls.report("s1", "a1", &asks("child"));
        assert_eq!(report["call"]["function_id"], "agent::execute");
        assert_eq!(report["call"]["arguments"]["command"], "git push");
        assert_eq!(report["call"]["arguments"]["title"], "Push it");
        assert_eq!(report["subagent"], json!({ "id": "child" }));

        // Another session's call of that id is another one, and one that
        // ended is forgotten.
        let own = calls.report("s1", "a1", &asks("a1"));
        assert_eq!(own["call"]["function_id"], "agent::other");
        assert!(own.get("subagent").is_none());
        calls.note(
            Some("child"),
            &json!({ "toolCallId": "t1", "status": "completed" }),
        );
        let after = calls.report("s1", "a1", &asks("child"));
        assert_eq!(after["call"]["function_id"], "agent::other");
    }

    #[test]
    fn a_watched_chat_keeps_the_once_and_the_no() {
        let kinds = ["allow_once", "allow_always", "reject_once"];
        let options: Vec<Value> = kinds.iter().map(|kind| json!({ "kind": kind })).collect();
        let mut params = json!({ "options": options });
        without_always(&mut params);
        assert_eq!(
            params["options"],
            json!([{ "kind": "allow_once" }, { "kind": "reject_once" }])
        );
        without_always(&mut json!({}));
    }

    #[test]
    fn only_the_question_itself_is_not_found() {
        let missing = |what: &str| {
            format!("remote error (function_not_found): Function {what} not found in namespace x.")
        };
        assert!(not_found(&missing(REPORT_FN)));
        assert!(!not_found(&missing("session::get")));
        let within = format!("remote error (invocation_failed): {}", missing(REPORT_FN));
        assert!(!not_found(&within));
    }
}
