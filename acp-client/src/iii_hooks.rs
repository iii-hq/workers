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
//!
//! Where a hook had to agree and none has to any more, the person is asked on
//! the request's card, whatever would allow it, and a yes goes back to the
//! hooks first: it may be there again. The session row keeps that it had to.
//!
//! A call that ended is told to the hooks too, asked about or not, while the
//! turn says that one hears of it (`reports`).

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use iii_helpers::observability::opentelemetry::{Context, trace::FutureExt as _};
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::host::Host;
use crate::limits;
use crate::permission::{self, Card};
use crate::transcript;
use crate::wire;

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
/// How long it gets to be complete again.
const HOOKS_BACK: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });
/// How often a harness that is away is looked for.
const AGAIN: Duration = Duration::from_millis(500);
const LISTED_MS: u64 = 1_000;
/// What a turn's `reports` calls a call that ended, and its report too.
const ENDED: &str = "call_ended";
/// How long the harness may take to hear of one.
const TOLD_MS: u64 = 5_000;

/// What the agent said of its running calls, by session and call: a request
/// may name its call by the id alone, and the chat shows what came before.
#[derive(Default)]
pub(crate) struct Calls {
    running: VecDeque<(Key, Value)>,
    /// A hook hears of each call that ended, as the last turn said (`reports`).
    hears_ended: bool,
    /// The calls that are told, or that never ran since a hook refused them.
    settled: VecDeque<Key>,
    /// What the hooks said of the chat when they were last asked about a request.
    pub(crate) covers: Covers,
}

/// How iii's hooks cover a chat.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Covers {
    /// A hook hears of its requests.
    pub(crate) watched: bool,
    /// One has to agree to them: it refuses when it fails.
    pub(crate) must_agree: bool,
}

impl Covers {
    fn said(answer: &Value) -> Covers {
        Covers {
            watched: answer["observed"] == true,
            must_agree: answer["must_answer"] == true,
        }
    }

    /// Whether one that was there is missing from `now`.
    fn lost(self, now: Covers) -> bool {
        self.watched && !now.watched || self.must_agree && !now.must_agree
    }
}

/// The agent's session and its id for the call.
type Key = (String, String);

/// The running and the settled calls kept, the newest: an agent may begin more
/// than it ends.
const CALLS_KEPT: usize = 2_000;

impl Calls {
    /// Of a chat in which a hook `needs` to agree, as its row keeps it.
    pub(crate) fn new(needs: bool) -> Self {
        let covers = Covers {
            watched: needs,
            must_agree: needs,
        };
        Self {
            covers,
            ..Self::default()
        }
    }

    /// What the hooks want to hear of the turn that starts (`reports`).
    pub(crate) fn hear(&mut self, reports: &[String]) {
        self.hears_ended = reports.iter().any(|moment| moment == ENDED);
        self.settled.clear();
    }

    /// Notes a `tool_call`, a `tool_call_update` or a request's `toolCall`. A
    /// call that ended asks no more; it is what comes back, the first time,
    /// while a hook hears of it.
    fn note(&mut self, session: Option<&str>, call: &Value) -> Option<Value> {
        let id = call["toolCallId"].as_str()?;
        let key = (session.unwrap_or_default().to_string(), id.to_string());
        let at = self.running.iter().position(|(kept, _)| *kept == key);
        let at = at.unwrap_or_else(|| {
            keep(&mut self.running, (key.clone(), json!({})));
            self.running.len() - 1
        });
        let known = &mut self.running[at].1;
        for part in ["title", "kind", "locations", "rawInput"] {
            if !call[part].is_null() {
                known[part] = call[part].clone();
            }
        }
        if self.hears_ended {
            note_output(known, call);
        }
        let ends = matches!(
            call["status"].as_str(),
            Some("completed" | "failed" | "cancelled")
        );
        if !ends {
            return None;
        }
        let (_, ended) = self.running.remove(at)?;
        (self.hears_ended && self.settle(key)).then_some(ended)
    }

    /// Notes `update` of the agent's `session` in the chat `session_id`, whose
    /// agent session is `own`, and tells the hooks of the call it ended. Nobody
    /// waits for them.
    pub(crate) fn follow(
        &mut self,
        host: &Arc<dyn Host>,
        (session_id, own): (&str, &str),
        session: Option<&str>,
        update: &Value,
    ) {
        let Some(ended) = self.note(session, update) else {
            return;
        };
        let id = update["toolCallId"].as_str().unwrap_or_default();
        let mut report = told(session_id, ENDED, named(id, &ended), session, own);
        report["result"] = json!({
            "content": text_of(&ended),
            "is_error": update["status"] != "completed",
        });
        let host = host.clone();
        let telling = async move {
            if let Err(error) = host.call(REPORT_FN, report, TOLD_MS).await {
                tracing::warn!(%error, "iii's hooks did not hear of a call that ended");
            }
        };
        // In the turn's trace, as the calls it makes itself are.
        tokio::spawn(telling.with_context(Context::current()));
    }

    /// A hook refused the request `params`: its call ends without having run.
    pub(crate) fn refused(&mut self, params: &Value) {
        let session = params["sessionId"].as_str().unwrap_or_default();
        if let Some(id) = params["toolCall"]["toolCallId"].as_str() {
            self.settle((session.to_string(), id.to_string()));
        }
    }

    /// Whether the call `key` was not settled before.
    fn settle(&mut self, key: Key) -> bool {
        let new = !self.settled.contains(&key);
        if new {
            keep(&mut self.settled, key);
        }
        new
    }

    /// What the harness is told of the request `params` in the chat
    /// `session_id`, whose agent session is `own`.
    pub(crate) fn report(&mut self, session_id: &str, own: &str, params: &Value) -> Value {
        let (session, call) = (params["sessionId"].as_str(), &params["toolCall"]);
        self.note(session, call);
        let id = call["toolCallId"].as_str().unwrap_or_default();
        let key = (session.unwrap_or_default().to_string(), id.to_string());
        let known = self.running.iter().find(|(kept, _)| *kept == key);
        let known = known.map_or(call, |(_, known)| known);
        told(session_id, "call_starting", named(id, known), session, own)
    }
}

/// Adds `item` to `kept`, which forgets its oldest past [`CALLS_KEPT`].
fn keep<T>(kept: &mut VecDeque<T>, item: T) {
    if kept.len() == CALLS_KEPT {
        kept.pop_front();
    }
    kept.push_back(item);
}

/// The report of `call` at `moment` in the chat `session_id`, whose agent
/// session is `own`; made in the agent's `session`.
fn told(session_id: &str, moment: &str, call: Value, session: Option<&str>, own: &str) -> Value {
    let mut report = json!({ "session_id": session_id, "moment": moment, "call": call });
    // A sub-agent works in a session of its own.
    if let Some(session) = session.filter(|session| *session != own) {
        report["subagent"] = json!({ "id": session });
    }
    report
}

/// Keeps what `update` says a running call put out, without its pictures.
fn note_output(known: &mut Value, update: &Value) {
    if let Some(content) = update["content"].as_array() {
        let picture =
            |item: &&Value| item["type"] == "content" && item["content"]["type"] == "image";
        known["pictures"] = json!(content.iter().any(|item| picture(&item)));
        let text: Vec<&Value> = content.iter().filter(|item| !picture(item)).collect();
        known["content"] = json!(text);
    }
    if !update["rawOutput"].is_null() {
        known["rawOutput"] = update["rawOutput"].clone();
    }
    if let Some(data) = (update.pointer("/_meta/terminal_output/data")).and_then(Value::as_str) {
        let mut output = known["terminal"].as_str().unwrap_or_default().to_string();
        transcript::keep_tail(&mut output, data);
        known["terminal"] = json!(output);
    }
}

/// The text the chat shows as the result of the call `ended`, cut where it cuts.
fn text_of(ended: &Value) -> Vec<Value> {
    let pictures = ended["pictures"] == true;
    let mut output = json!({ "content": ended["content"] });
    // It may hold their bytes.
    if !pictures {
        output["rawOutput"] = ended["rawOutput"].clone();
    }
    let terminal = ended["terminal"].as_str().map(wire::shown);
    let text = transcript::result_text(&output, terminal, pictures);
    let block = |text| json!({ "type": "text", "text": transcript::cap(text) });
    text.map(block).into_iter().collect()
}

/// What the hooks say of a request.
#[derive(Debug, PartialEq)]
pub(crate) enum Said {
    /// Refused, and why: a hook refuses it, or nobody could be asked.
    Refused(String),
    /// It goes on, in a chat the hooks cover so.
    GoesOn(Covers),
    /// None refuses it, and one that had to agree is gone: the person decides.
    Missing,
}

impl Said {
    pub(crate) fn unasked() -> Said {
        Said::Refused("iii's hooks could not be asked about it.".into())
    }
}

/// Asks the hooks about the request `report` ([`Calls::report`]) tells of, for
/// at most `time`. A harness that is away gets `restart` of it to come back:
/// a refusal can end the agent's turn. `before`: how the hooks covered the chat.
pub(crate) async fn judge(
    host: &dyn Host,
    report: Value,
    time: Duration,
    restart: Duration,
    before: Covers,
) -> Said {
    let now = Instant::now();
    let asked = ask(host, report, now + time, now + restart.min(time), before);
    match tokio::time::timeout(time, asked)
        .await
        .unwrap_or_else(|_| Err("no answer in time".into()))
    {
        Ok(said) if said["decision"] == "deny" => {
            let reason = said["reason"].as_str().filter(|r| !r.trim().is_empty());
            Said::Refused(reason.unwrap_or("A hook of iii refused it.").into())
        }
        Ok(said) => match Covers::said(&said) {
            now if before.must_agree && !now.must_agree => Said::Missing,
            now => Said::GoesOn(now),
        },
        Err(error) => {
            tracing::warn!(%error, "iii's hooks could not be asked about a request, so it is refused");
            Said::unasked()
        }
    }
}

/// Why the person is asked where the hook that had to agree is gone.
pub(crate) const GONE: &str =
    "A hook of iii had to agree to this chat's requests and isn't there any more.";
const WITHOUT_IT: &str = "Go on without the hook";
const WITHOUT_IT_PLAIN: &str = "This chat's later requests too, until a hook has to agree again";

/// The card for the request `params` where that hook is gone; the harness's
/// place for an "always" is the yes for the rest of the chat.
pub(crate) fn missing_card(params: &Value, name: &str) -> Option<Card> {
    let once = permission::allow_once_option(params);
    let mut card = permission::card(params, name)?;
    let question = &mut card.request["questions"][0]["question"];
    let asked = question.as_str().unwrap_or_default();
    *question = json!(format!("{GONE} Go on without it? {asked}"));
    if let Some(once) = once {
        card.offer_here(WITHOUT_IT, Some(WITHOUT_IT_PLAIN), once, json!({}));
    }
    Some(card)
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
    before: Covers,
) -> Result<Value, String> {
    let once = || {
        let left = until.saturating_duration_since(Instant::now());
        let mut request = request.clone();
        request["wait_ms"] = json!(left.saturating_sub(MARGIN).as_millis() as u64);
        host.call(REPORT_FN, request, left.as_millis() as u64)
    };
    let lost = |said: &Value| said["decision"] != "deny" && before.lost(Covers::said(said));
    let mut hooks_by = None;
    loop {
        let error = match once().await {
            Err(error) if not_found(&error) || stopped(&error) => error,
            // It may just be back, and the hook not yet.
            Ok(said) if lost(&said) => {
                let by = *hooks_by.get_or_insert_with(|| Instant::now() + HOOKS_BACK);
                if Instant::now() + AGAIN >= by {
                    return Ok(said);
                }
                tokio::time::sleep(AGAIN).await;
                continue;
            }
            said => return said,
        };
        if listed(host).await {
            // After a lost connection its functions come back in any order.
            tokio::time::sleep(REST).await;
            match once().await {
                // Gone in between? Then it says nothing of its age.
                Err(error) if stopped(&error) => {}
                Err(error) if not_found(&error) && !listed(host).await => {}
                Err(error) if not_found(&error) => return Ok(Value::Null),
                Ok(said) if lost(&said) => {}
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

/// The harness went away while it was asked.
fn stopped(error: &str) -> bool {
    error.starts_with("remote error (invocation_stopped)")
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
        assert!(calls.note(Some("child"), &run).is_none());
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

    // Prevents: a hook told of another text than the chat shows, of a picture's
    // bytes, or twice of one call.
    #[test]
    fn a_call_that_ended_has_the_text_the_chat_shows() {
        let text =
            |text: &str| json!({ "type": "content", "content": { "type": "text", "text": text } });
        let picture = json!({ "type": "content", "content": { "type": "image", "data": "QUJD" } });
        let raw = json!({ "exit_code": 1 });
        let output = |data: &str| json!({ "terminal_output": { "data": data } });
        for (updates, shown) in [
            (
                vec![
                    json!({ "content": [text("old")] }),
                    json!({ "content": [text("a.txt")] }),
                ],
                Some("a.txt"),
            ),
            (
                vec![json!({ "rawOutput": raw })],
                Some(r#"{"exit_code":1}"#),
            ),
            (
                vec![json!({ "content": [picture], "rawOutput": { "data": "QUJD" } })],
                None,
            ),
            (
                vec![json!({ "content": [picture, text("a cat")] })],
                Some("a cat"),
            ),
            (
                vec![
                    json!({ "_meta": output("one\n") }),
                    json!({ "_meta": output("two\n") }),
                ],
                Some("one\ntwo\n"),
            ),
            (vec![], Some("(no output)")),
        ] {
            let mut calls = Calls::default();
            calls.hear(&[ENDED.to_string()]);
            for mut update in updates {
                update["toolCallId"] = json!("t1");
                assert!(calls.note(Some("a1"), &update).is_none());
            }
            let end = json!({ "toolCallId": "t1", "status": "completed" });
            let ended = calls.note(Some("a1"), &end).unwrap();
            let blocks: Vec<Value> = (shown.into_iter())
                .map(|shown| json!({ "type": "text", "text": shown }))
                .collect();
            assert_eq!(text_of(&ended), blocks);
            assert!(calls.note(Some("a1"), &end).is_none(), "once");
        }
    }

    #[test]
    fn a_call_is_told_only_when_it_ran_and_somebody_listens() {
        let end = json!({ "toolCallId": "t1", "status": "failed" });
        assert!(Calls::default().note(None, &end).is_none());
        let mut calls = Calls::default();
        calls.hear(&[ENDED.to_string()]);
        calls.refused(&json!({ "sessionId": "a1", "toolCall": { "toolCallId": "t1" } }));
        assert!(calls.note(Some("a1"), &end).is_none());
        assert!(calls.note(Some("child"), &end).is_some(), "another one");
        calls.hear(&["another_moment".to_string()]);
        assert!(calls.note(Some("a2"), &end).is_none());
    }

    // Prevents: an agent that begins calls and ends none filling the memory.
    #[test]
    fn only_the_newest_calls_are_kept() {
        let mut calls = Calls::default();
        calls.hear(&[ENDED.to_string()]);
        let call = |n: usize| json!({ "toolCallId": format!("t{n}"), "title": format!("Run {n}") });
        for n in 0..=CALLS_KEPT {
            assert!(calls.note(Some("a1"), &call(n)).is_none());
            calls.refused(&json!({ "sessionId": "b", "toolCall": call(n) }));
        }
        assert_eq!(calls.running.len(), CALLS_KEPT);
        assert_eq!(calls.settled.len(), CALLS_KEPT);
        let newest = json!({ "toolCallId": format!("t{CALLS_KEPT}"), "status": "completed" });
        let ended = calls.note(Some("a1"), &newest).unwrap();
        assert_eq!(ended["title"], format!("Run {CALLS_KEPT}"));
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
