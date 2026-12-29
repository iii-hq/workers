//! One run of a saved schedule: the call it makes, and how it went.

use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::bus::{Bus, Outgoing};
use crate::definition::{AgentWork, Authority, Definition, FunctionWork, Work};
use crate::log::Log;

pub const HARNESS_FIRE_FN: &str = "harness::schedules::fire";
pub const HARNESS_RELEASE_FN: &str = "harness::schedules::release";
const HARNESS_SEND_FN: &str = "harness::send";
const HARNESS_STATUS_FN: &str = "harness::status";
const SESSION_GET_FN: &str = "session::get";
pub const FUNCTION_INFO_FN: &str = "engine::functions::info";

/// What the engine answers for a call whose worker went away before its own
/// answer.
const WORKER_GONE: &str = "invocation_stopped";
/// What the harness answers a caller it does not take for the cron worker.
const HARNESS_REFUSAL: &str = "harness/invalid_request";

/// The harness bounds the target's call itself: cron waits a little longer,
/// for its answer about it.
const HARNESS_MARGIN: Duration = Duration::from_secs(15);
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
const STATUS_TIMEOUT: Duration = Duration::from_secs(10);
/// How often an agent's turn is looked at.
const FOLLOW_EVERY: Duration = Duration::from_secs(5);
/// How often a target that is not there yet is looked for.
const LOOK_EVERY: Duration = Duration::from_millis(500);
const CONNECTION_CHECK: Duration = Duration::from_millis(100);

/// Waits until every function a run of `definition` calls is on the engine,
/// for at most `patience`.
///
/// After a restart the workers come back one by one, and this one may be the
/// first: a run that makes up for a missed one would fail for want of its
/// target. Only asks, so it can be done before the run is claimed.
pub async fn target_is_there(bus: &dyn Bus, definition: &Definition, patience: Duration) {
    let mut needed: Vec<(&str, Option<&str>)> = Vec::new();
    match &definition.target {
        Work::Function(target) => {
            needed.push((&target.function_id, target.namespace.as_deref()));
            if definition.authority.is_some() {
                needed.push((HARNESS_FIRE_FN, None));
            }
        }
        Work::Agent { .. } => needed.push((HARNESS_SEND_FN, None)),
    }
    let all_there = async {
        for (function_id, namespace) in needed {
            let mut request = json!({ "function_id": function_id });
            if let Some(namespace) = namespace {
                request["namespace"] = json!(namespace);
            }
            loop {
                let call = Outgoing::new(FUNCTION_INFO_FN, request.clone(), STATUS_TIMEOUT);
                match bus.call(call).await {
                    Err(Error::Remote { code, .. }) if code == "NOT_FOUND" => {}
                    Err(Error::NotConnected | Error::Timeout) => {}
                    // There, or the engine cannot say.
                    _ => break,
                }
                tokio::time::sleep(LOOK_EVERY).await;
            }
        }
    };
    let _ = tokio::time::timeout(patience, all_there).await;
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    Failed(String),
    /// The harness refused to make the call.
    Blocked(String),
    /// The answer will never come: the target may have done its work or not.
    Interrupted(String),
}

/// The run of a schedule, as its target sees it.
pub struct Firing<'a> {
    pub definition: &'a Definition,
    /// The authority this run answers to: the schedule's, or the one a run
    /// asked for by hand came with.
    pub authority: Option<&'a Authority>,
    pub run_id: &'a str,
    /// The chat it goes to, when it starts an agent.
    pub chat: Option<&'a str>,
    /// Epoch ms.
    pub scheduled_at: i64,
}

/// The chat of a schedule that starts an agent: the one it names, or its own,
/// which is where its newest run went.
pub fn chat_of(definition: &Definition, log: &Log) -> Option<String> {
    let Work::Agent { agent } = &definition.target else {
        return None;
    };
    let chosen = agent.session_id.clone();
    Some(chosen.unwrap_or_else(|| {
        let first = format!("cron-{}", definition.id);
        let later = format!("{first}-new-");
        let went_to = log.newest_chat(|chat| chat == first || chat.starts_with(&later));
        went_to.map(str::to_string).unwrap_or(first)
    }))
}

/// The schedule's own chat from the run `run_id` on, when the one before was
/// deleted: no chat gets the id of a deleted one again.
pub fn new_chat_of(definition: &Definition, run_id: &str) -> String {
    format!("cron-{}-new-{run_id}", definition.id)
}

/// Whether a chat was deleted. `false` when nobody can say.
pub async fn is_gone(bus: &dyn Bus, session_id: &str) -> bool {
    let request = json!({ "session_id": session_id });
    let call = Outgoing::new(SESSION_GET_FN, request, STATUS_TIMEOUT);
    bus.call(call).await.is_ok_and(|chat| chat.is_null())
}

impl Firing<'_> {
    /// Makes the call and waits for how it went.
    pub async fn run(&self, bus: &dyn Bus) -> Outcome {
        let work = async {
            match (&self.definition.target, self.authority) {
                (Work::Function(target), None) => self.call(bus, target).await,
                (Work::Function(target), Some(authority)) => {
                    self.through_the_harness(bus, target, authority.grant())
                        .await
                }
                (Work::Agent { agent }, None) => self.wake(bus, agent).await,
                (Work::Agent { .. }, Some(_)) => {
                    Outcome::Blocked("only a person's schedule starts an agent".to_string())
                }
            }
        };
        // The engine answers the connection that asked. When that one is
        // gone the answer is too, and the SDK would wait for it until the
        // run's timeout.
        tokio::select! {
            outcome = work => outcome,
            () = disconnected(bus) => Outcome::Interrupted(
                "the connection to the engine was lost before the answer".to_string(),
            ),
        }
    }

    fn timeout(&self) -> Duration {
        Duration::from_millis(self.definition.timeout_ms)
    }

    async fn call(&self, bus: &dyn Bus, target: &FunctionWork) -> Outcome {
        let call = Outgoing::new(
            target.function_id.clone(),
            target.input.clone(),
            self.timeout(),
        )
        .in_namespace(target.namespace.clone())
        .traced(self.run_id);
        match bus.call(call).await {
            Ok(_) => Outcome::Ok,
            Err(error) => failed(&error, self.timeout()),
        }
    }

    /// A schedule an agent made: the harness checks that the agent may still
    /// make this call, and makes it. Without its word nothing is called.
    async fn through_the_harness(
        &self,
        bus: &dyn Bus,
        target: &FunctionWork,
        grant: &str,
    ) -> Outcome {
        let mut request = json!({
            "grant": grant,
            "schedule_id": self.definition.id,
            "scheduled_at": self.scheduled_at,
            "function_id": target.function_id,
            "input": target.input,
            "timeout_ms": self.definition.timeout_ms,
        });
        if let Some(namespace) = &target.namespace {
            request["namespace"] = json!(namespace);
        }
        let call = Outgoing::new(HARNESS_FIRE_FN, request, self.timeout() + HARNESS_MARGIN)
            .traced(self.run_id);
        let answer = match bus.call(call).await {
            Ok(answer) => answer,
            Err(error) => return unchecked(&error, self.timeout()),
        };
        let why = || match &answer["error"] {
            Value::String(error) => error.clone(),
            Value::Null => "the harness gave no reason".to_string(),
            error => error.to_string(),
        };
        match answer["status"].as_str() {
            Some("ok") => Outcome::Ok,
            Some("blocked") => Outcome::Blocked(why()),
            Some("failed") => Outcome::Failed(why()),
            _ => Outcome::Failed(format!("{HARNESS_FIRE_FN} answered {answer}")),
        }
    }

    /// Sends the prompt to the schedule's chat, and follows the chat until it
    /// stops working: all of it within the run's timeout.
    async fn wake(&self, bus: &dyn Bus, agent: &AgentWork) -> Outcome {
        let deadline = Instant::now() + self.timeout();
        let within = |most: Duration| most.min(deadline.duration_since(Instant::now()));
        let Some(session_id) = self.chat.map(str::to_string) else {
            return Outcome::Failed("the schedule has no chat".to_string());
        };
        // Without an `idempotency_key`: the harness takes a send with one for a
        // person's own message, which answers what the chat is asking. A run
        // is sent once.
        let mut request = json!({
            "session_id": session_id,
            "message": agent.prompt,
        });
        if let Some(model) = &agent.model {
            request["model"] = json!(model);
        }
        if agent.session_id.is_some() {
            // A chat somebody deleted is not made again.
            request["options"] = json!({ "require_existing_session": true });
        } else {
            request["session"] = json!({
                "title": self.definition.name,
                "kind": "automation",
                "metadata": { "cron_schedule": self.definition.id },
            });
            // As a person's own chat: what it may do is the approval gate's
            // to say, and what it must ask for waits for a person.
            request["options"] = json!({ "functions": { "allow": ["*"] } });
            // A chat takes a profile when it is made, and only then.
            if let Some(profile) = &agent.profile
                && status(bus, &session_id, within(STATUS_TIMEOUT))
                    .await
                    .is_none_or(|s| s.is_null())
            {
                request["options"]["agent"] = json!(profile);
            }
        }
        let patience = within(SEND_TIMEOUT);
        // The engine counts in milliseconds.
        if patience.as_millis() == 0 {
            return Outcome::Failed(no_answer(self.timeout()));
        }
        let sent = bus
            .call(Outgoing::new(HARNESS_SEND_FN, request, patience).traced(self.run_id))
            .await;
        if let Err(error) = sent {
            let out_of_time = patience < SEND_TIMEOUT;
            let waited = if out_of_time {
                self.timeout()
            } else {
                patience
            };
            return failed(&error, waited);
        }
        let follow = async {
            loop {
                tokio::time::sleep(FOLLOW_EVERY).await;
                let status = status(bus, &session_id, STATUS_TIMEOUT).await;
                if let Some(outcome) = status.as_ref().and_then(ended) {
                    return outcome;
                }
                // Its turn went with it: nothing is left that could end.
                if status.is_some_and(|s| s.is_null()) && is_gone(bus, &session_id).await {
                    return Outcome::Failed("its chat was deleted".to_string());
                }
            }
        };
        tokio::time::timeout_at(deadline, follow)
            .await
            .unwrap_or_else(|_| {
                Outcome::Failed(format!(
                    "the agent was still working after {}; its chat goes on",
                    spoken(self.timeout())
                ))
            })
    }
}

async fn status(bus: &dyn Bus, session_id: &str, patience: Duration) -> Option<Value> {
    let request = json!({ "session_id": session_id });
    bus.call(Outgoing::new(HARNESS_STATUS_FN, request, patience))
        .await
        .ok()
}

/// How an agent's work ended, from `harness::status`. `None` while it works,
/// is observing something, or waits for a person. A harness from before the
/// rename reports `observing` as `expects_wake`.
fn ended(status: &Value) -> Option<Outcome> {
    let waits = status["observing"] == json!(true)
        || status["expects_wake"] == json!(true)
        || status["open_asks"].as_u64().is_some_and(|asks| asks > 0);
    match status["status"].as_str()? {
        "cancelled" => Some(Outcome::Failed("the agent was stopped".to_string())),
        "completed" if !waits => Some(Outcome::Ok),
        "failed" if !waits => {
            let why = status["result_error"]
                .as_str()
                .or_else(|| status["failure"]["message"].as_str())
                .or_else(|| status["failure"]["code"].as_str())
                .unwrap_or("the agent's turn failed");
            Some(Outcome::Failed(why.to_string()))
        }
        _ => None,
    }
}

/// How a call to a target ended that gave no answer of its own.
fn failed(error: &Error, timeout: Duration) -> Outcome {
    match error {
        Error::Timeout => Outcome::Failed(no_answer(timeout)),
        Error::NotConnected => Outcome::Interrupted("the engine is not there".to_string()),
        Error::Remote { code, .. } if code == WORKER_GONE => {
            Outcome::Interrupted("its worker stopped before the answer".to_string())
        }
        Error::Remote { code, message, .. } => Outcome::Failed(format!("{code}: {message}")),
        error => Outcome::Failed(error.to_string()),
    }
}

/// How a run ended that the harness gave no answer for. It makes the call to
/// the target itself, so only an answer from before that call says that
/// nothing was called.
fn unchecked(error: &Error, timeout: Duration) -> Outcome {
    let nothing = |why: String| Outcome::Failed(format!("{why}. Nothing was called"));
    match error {
        Error::Timeout => Outcome::Failed(no_answer(timeout)),
        Error::NotConnected => Outcome::Interrupted("the engine is not there".to_string()),
        Error::Remote { code, message, .. } if code == "function_not_found" => {
            // The engine names the namespaces that do have it.
            nothing(match message.split_once("registered in namespace(s): ") {
                Some((_, others)) => format!(
                    "the harness that checks an agent's schedule is in another namespace ({}): \
                     the cron worker must be in the same one",
                    others.trim_end_matches('.')
                ),
                None => "there is no harness to check this agent's schedule".to_string(),
            })
        }
        Error::Remote { code, message, .. } if code == HARNESS_REFUSAL => nothing(format!(
            "the harness does not take this run from here ({message}): the cron worker must be in \
             its namespace, and the only one there"
        )),
        error => {
            let why = match error {
                Error::Remote { code, .. } if code == WORKER_GONE => "the harness stopped".into(),
                error => format!("the harness gave no answer ({error})"),
            };
            Outcome::Interrupted(format!(
                "{why} in the middle of this run: what it calls may have run or not"
            ))
        }
    }
}

fn no_answer(timeout: Duration) -> String {
    format!("no answer after {}", spoken(timeout))
}

/// `30 s`, `10 min`, `1 h`.
fn spoken(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds >= 3600 && seconds.is_multiple_of(3600) {
        format!("{} h", seconds / 3600)
    } else if seconds >= 60 && seconds.is_multiple_of(60) {
        format!("{} min", seconds / 60)
    } else {
        format!("{seconds} s")
    }
}

/// Resolves when the engine goes away.
async fn disconnected(bus: &dyn Bus) {
    while bus.connected() {
        tokio::time::sleep(CONNECTION_CHECK).await;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use chrono::Utc;

    use super::*;
    use crate::bus::Answer;
    use crate::definition::Wanted;

    /// A harness that answers each `harness::status` from a list, the last
    /// one over and over.
    struct Harness {
        sends: Result<Value, &'static str>,
        statuses: Mutex<VecDeque<Value>>,
        /// What `session::get` answers.
        chat: Result<Value, Error>,
        calls: Mutex<Vec<Outgoing>>,
        /// How long each answer takes.
        slow: Duration,
    }

    impl Harness {
        fn with(statuses: &[Value]) -> Self {
            Self {
                sends: Ok(json!({ "accepted": true })),
                statuses: Mutex::new(statuses.iter().cloned().collect()),
                chat: Ok(json!({ "meta": {} })),
                calls: Mutex::default(),
                slow: Duration::ZERO,
            }
        }

        fn sent(&self) -> Value {
            let calls = self.calls.lock().unwrap();
            let sent: Vec<_> = calls
                .iter()
                .filter(|call| call.function_id == HARNESS_SEND_FN)
                .collect();
            assert_eq!(sent.len(), 1, "one message a run");
            sent[0].payload.clone()
        }
    }

    impl Bus for Harness {
        fn call(&self, call: Outgoing) -> Answer<'_, Result<Value, Error>> {
            let answer = if call.function_id == HARNESS_STATUS_FN {
                let mut statuses = self.statuses.lock().unwrap();
                let next = statuses.front().cloned().unwrap_or(Value::Null);
                if statuses.len() > 1 {
                    statuses.pop_front();
                }
                Ok(next)
            } else if call.function_id == SESSION_GET_FN {
                self.chat.clone()
            } else {
                self.sends.clone().map_err(|message| Error::Remote {
                    code: "INVALID_REQUEST".to_string(),
                    message: message.to_string(),
                    stacktrace: None,
                })
            };
            let (slow, timeout) = (self.slow, call.timeout);
            self.calls.lock().unwrap().push(call);
            Box::pin(async move {
                let answered = tokio::time::timeout(timeout, tokio::time::sleep(slow)).await;
                answered.map_or(Err(Error::Timeout), |()| answer)
            })
        }

        fn emit(&self, _: &'static str, _: Value) {}

        fn connected(&self) -> bool {
            true
        }
    }

    fn schedule(session_id: Option<&str>, profile: Option<&str>) -> Definition {
        let wanted = Wanted {
            name: Some("Morning check".to_string()),
            expression: Some("0 0 9 * * *".to_string()),
            target: Some(Work::Agent {
                agent: AgentWork {
                    prompt: "Look at the failed runs".to_string(),
                    session_id: session_id.map(str::to_string),
                    profile: profile.map(str::to_string),
                    model: Some("acme/small".to_string()),
                },
            }),
            ..Wanted::default()
        };
        Definition::new("s1".into(), wanted, "Acme".into(), Utc::now()).unwrap()
    }

    async fn run(harness: &Harness, definition: &Definition) -> Outcome {
        Firing {
            definition,
            authority: None,
            run_id: "r1",
            chat: chat_of(definition, &Log::default()).as_deref(),
            scheduled_at: 1000,
        }
        .run(harness)
        .await
    }

    #[tokio::test(start_paused = true)]
    async fn an_agent_gets_the_prompt_in_the_schedules_own_chat() {
        let harness = Harness::with(&[
            Value::Null,
            json!({ "status": "running" }),
            json!({ "status": "completed", "observing": true }),
            json!({ "status": "completed", "open_asks": 1 }),
            json!({ "status": "completed" }),
        ]);
        let outcome = run(&harness, &schedule(None, Some("ops"))).await;
        assert_eq!(outcome, Outcome::Ok);
        assert_eq!(
            harness.sent(),
            json!({
                "session_id": "cron-s1",
                "message": "Look at the failed runs",
                "model": "acme/small",
                "session": {
                    "title": "Morning check",
                    "kind": "automation",
                    "metadata": { "cron_schedule": "s1" },
                },
                "options": { "functions": { "allow": ["*"] }, "agent": "ops" },
            })
        );
        // The chat exists by the second run, and keeps its profile.
        let harness = Harness::with(&[json!({ "status": "completed" })]);
        run(&harness, &schedule(None, Some("ops"))).await;
        assert_eq!(
            harness.sent()["options"],
            json!({ "functions": { "allow": ["*"] } })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_agent_in_a_chat_that_is_named_keeps_that_chats_settings() {
        let harness = Harness::with(&[json!({ "status": "completed" })]);
        run(&harness, &schedule(Some("chat-7"), None)).await;
        let sent = harness.sent();
        assert_eq!(sent["session_id"], "chat-7");
        assert_eq!(sent["options"], json!({ "require_existing_session": true }));
        assert!(sent.get("session").is_none());
        // Nobody's answer to a question open in that chat.
        assert!(sent.get("idempotency_key").is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn an_agents_run_fails_as_its_turn_does() {
        for (status, why) in [
            (
                json!({ "status": "cancelled", "expects_wake": true }),
                "the agent was stopped",
            ),
            (
                json!({ "status": "failed", "result_error": "no credit" }),
                "no credit",
            ),
            (
                json!({ "status": "failed", "failure": { "code": "rate_limited" } }),
                "rate_limited",
            ),
            (
                json!({ "status": "running" }),
                "the agent was still working after 1 h; its chat goes on",
            ),
        ] {
            let harness = Harness::with(&[status]);
            let outcome = run(&harness, &schedule(None, None)).await;
            assert_eq!(outcome, Outcome::Failed(why.to_string()));
        }
        let refusing = Harness {
            sends: Err("no model"),
            ..Harness::with(&[])
        };
        let outcome = run(&refusing, &schedule(None, None)).await;
        assert_eq!(
            outcome,
            Outcome::Failed("INVALID_REQUEST: no model".to_string())
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_run_ends_when_its_chat_is_deleted() {
        let running = json!({ "status": "running" });
        let goes_on = "the agent was still working after 1 h; its chat goes on";
        for (chat, why, after) in [
            (Ok(Value::Null), "its chat was deleted", 10),
            // Without a turn, or with nobody to ask, it may still begin.
            (Ok(json!({ "meta": {} })), goes_on, 3600),
            (Err(Error::Timeout), goes_on, 3600),
        ] {
            let started = Instant::now();
            let harness = Harness {
                chat,
                ..Harness::with(&[running.clone(), Value::Null])
            };
            let outcome = run(&harness, &schedule(Some("chat-7"), None)).await;
            assert_eq!(outcome, Outcome::Failed(why.to_string()));
            assert_eq!(started.elapsed().as_secs(), after);
        }
    }

    /// The time a run may take is of all of it, the asking included.
    #[tokio::test(start_paused = true)]
    async fn a_slow_harness_takes_no_longer_than_the_run_may() {
        let started = tokio::time::Instant::now();
        let slow = |seconds| Harness {
            slow: Duration::from_secs(seconds),
            ..Harness::with(&[json!({ "status": "running" })])
        };
        let mut schedule = schedule(None, Some("ops"));
        schedule.timeout_ms = 20_000;
        // 8 s to look for the chat, 8 s to send, and 4 s to follow it.
        let outcome = run(&slow(8), &schedule).await;
        assert_eq!(started.elapsed(), Duration::from_secs(20));
        let Outcome::Failed(why) = outcome else {
            panic!("{outcome:?}")
        };
        assert_eq!(
            why,
            "the agent was still working after 20 s; its chat goes on"
        );
        // The prompt is not sent once the time is up.
        schedule.timeout_ms = 5_000;
        let harness = slow(8);
        let started = tokio::time::Instant::now();
        assert_eq!(
            run(&harness, &schedule).await,
            Outcome::Failed("no answer after 5 s".to_string())
        );
        assert_eq!(started.elapsed(), Duration::from_secs(5));
        assert_eq!(harness.calls.lock().unwrap().len(), 1);
        // 10 s for a look without an answer, and what is left for sending.
        schedule.timeout_ms = 35_000;
        let started = tokio::time::Instant::now();
        assert_eq!(
            run(&slow(26), &schedule).await,
            Outcome::Failed("no answer after 35 s".to_string())
        );
        assert_eq!(started.elapsed(), Duration::from_secs(35));
    }

    /// Only an answer from before the target is called may say that nothing
    /// was: for any other the target may have run.
    #[test]
    fn a_harness_that_does_not_answer_may_have_made_the_call() {
        let remote = |code: &str, message: &str| Error::Remote {
            code: code.to_string(),
            message: message.to_string(),
            stacktrace: None,
        };
        let ended = |error: Error| unchecked(&error, Duration::from_secs(60));
        for (error, why) in [
            (
                remote(
                    "function_not_found",
                    "Function harness::schedules::fire not found in namespace default.",
                ),
                "there is no harness to check this agent's schedule. Nothing was called",
            ),
            (
                remote(
                    "function_not_found",
                    "Function harness::schedules::fire not found in namespace jobs. It is registered in namespace(s): acme, default.",
                ),
                "the harness that checks an agent's schedule is in another namespace (acme, default): \
                 the cron worker must be in the same one. Nothing was called",
            ),
            (
                remote("harness/invalid_request", "only cron may call it"),
                "the harness does not take this run from here (only cron may call it): the cron \
                 worker must be in its namespace, and the only one there. Nothing was called",
            ),
            (Error::Timeout, "no answer after 1 min"),
        ] {
            assert_eq!(ended(error), Outcome::Failed(why.to_string()));
        }
        for error in [
            remote("invocation_stopped", "Invocation stopped"),
            remote("invocation_failed", "a handler that panicked"),
            Error::WebSocket("reset".to_string()),
        ] {
            let Outcome::Interrupted(why) = ended(error) else {
                panic!("it may have run");
            };
            assert!(why.ends_with("what it calls may have run or not"), "{why}");
        }
    }

    #[test]
    fn a_wait_is_said_in_its_largest_unit() {
        let said = |seconds| spoken(Duration::from_secs(seconds));
        assert_eq!(
            [said(1), said(90), said(600), said(7200)],
            ["1 s", "90 s", "10 min", "2 h"]
        );
    }
}
