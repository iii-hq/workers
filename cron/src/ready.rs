//! Whether the model of a schedule can work now, asked before a run starts.
//!
//! The harness knows which limits were met, where, and until when they hold.
//! What follows from its answer for a schedule is decided here and nowhere
//! else: who asks hears [`Answer`] only.

use std::sync::Once;
use std::time::Duration;

use chrono::Utc;
use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::agents::model_of_profile;
use crate::bus::{Bus, Outgoing};
use crate::definition::{AgentWork, Definition, EachRun, Work};
use crate::fire::chat_of;
use crate::log::{Log, Reason, RunStatus};

/// `{ ready }`, or why not and until when. A harness without it says nothing
/// about limits.
const CHECK_FN: &str = "harness::usage-limits::check";
/// A fire waits for the answer.
const TIMEOUT: Duration = Duration::from_secs(5);
/// How long a limit counts as used up when nobody named a time. Nothing but
/// another try says that it is back, and a chat nobody writes in stays on
/// record until somebody tries.
const UNNAMED_HOLDS_MS: i64 = 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Ready,
    /// Nobody can say. No reason to wait, and none to end a wait before its
    /// time.
    Unknown,
    Wait(Wait),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wait {
    pub reason: Reason,
    /// Epoch ms, and to come. `None` when nobody can say.
    pub until: Option<i64>,
    pub provider_named: bool,
}

/// Whether a run of `definition`, which did what `log` says, can start now.
pub async fn now(bus: &dyn Bus, definition: &Definition, log: &Log) -> Answer {
    let Work::Agent { agent } = &definition.target else {
        return Answer::Ready;
    };
    let answer = answer_for(bus, definition, agent, log).await;
    if matches!(answer, Answer::Wait(_))
        && let Some(agent) = as_its_profile(bus, agent).await
    {
        return answer_for(bus, definition, &agent, log).await;
    }
    answer
}

async fn answer_for(
    bus: &dyn Bus,
    definition: &Definition,
    agent: &AgentWork,
    log: &Log,
) -> Answer {
    let call = Outgoing::new(CHECK_FN, asked(definition, agent, log), TIMEOUT);
    let answer = bus.call(call).await.unwrap_or_else(|error| {
        unanswered(&error);
        Value::Null
    });
    understood(agent, &answer, Utc::now().timestamp_millis())
}

/// The agent with the model its profile names by now, for a run in a new chat
/// that names none itself: the chat before it may have been made with another.
async fn as_its_profile(bus: &dyn Bus, agent: &AgentWork) -> Option<AgentWork> {
    if agent.each_run != Some(EachRun::NewChat) || agent.model.is_some() {
        return None;
    }
    let model = model_of_profile(bus, agent.profile.as_deref()?, TIMEOUT).await?;
    Some(AgentWork {
        model: Some(model),
        ..agent.clone()
    })
}

/// The run starts all the same: that nobody can say is no reason to wait.
fn unanswered(error: &Error) {
    // Each run would say it again.
    static TOO_OLD: Once = Once::new();
    if matches!(error, Error::Remote { code, .. } if code == "function_not_found") {
        TOO_OLD.call_once(|| {
            tracing::warn!(
                function_id = CHECK_FN,
                "the harness worker does not have it, so runs start also when their model is at \
                 its usage limit: update the harness worker"
            );
        });
    } else {
        tracing::warn!(function_id = CHECK_FN, %error, "nobody says whether a limit holds");
    }
}

/// What the next run would go to and run on, as far as the schedule says.
fn asked(definition: &Definition, agent: &AgentWork, log: &Log) -> Value {
    let mut asked = json!({});
    let mut say = |field: &str, value: Option<&str>| {
        if let Some(value) = value {
            asked[field] = json!(value);
        }
    };
    let chat = match agent.each_run.unwrap_or_default() {
        // The limit its latest run met is the next one's too, unless it was
        // changed since, to another harness perhaps.
        EachRun::NewChat => {
            let runs = log.active.iter().rev().chain(&log.latest);
            runs.filter(|run| run.started_at >= Some(definition.updated_at))
                .find_map(|run| run.session_id.clone())
        }
        EachRun::SameChat | EachRun::FreshSession => chat_of(definition, log, None),
    };
    say("session_id", chat.as_deref());
    say("harness", agent.other_harness());
    let (provider, model) = agent.model.as_deref().map_or((None, None), named);
    say("provider", provider);
    say("model", model);
    if let Some(at) = through(log) {
        asked["answered_at_ms"] = json!(at);
    }
    asked
}

/// `provider::model`, or a model's id alone, split as the harness does.
fn named(name: &str) -> (Option<&str>, Option<&str>) {
    let split = name.trim().split_once("::");
    match split.filter(|(provider, id)| !provider.is_empty() && !id.is_empty()) {
        Some((provider, id)) => (Some(provider), Some(id)),
        None => (None, Some(name.trim())),
    }
}

/// Whether `answer` is about another model than the schedule names, for sure.
fn of_another_model(agent: &AgentWork, answer: &Value) -> bool {
    let met = answer["model"].as_str().map_or((None, None), named);
    let met = (answer["provider"].as_str().or(met.0), met.1);
    let wanted = agent.model.as_deref().map_or((None, None), named);
    let differ = |one: Option<&str>, two: Option<&str>| one.zip(two).is_some_and(|(a, b)| a != b);
    differ(met.0, wanted.0) || differ(met.1, wanted.1)
}

/// When the last run whose agent got an answer started: it says better how the
/// limit stands than what was met before it. One that called a function, before
/// the schedule was given an agent, says nothing.
fn through(log: &Log) -> Option<i64> {
    let ended = log.latest.iter().chain(&log.runs);
    let runs = ended
        .filter(|run| run.status == RunStatus::Ok && run.session_id.is_some())
        .filter_map(|run| run.started_at);
    // Of a schedule that fires often the good runs are only counted.
    let counted = log.hours.iter().filter_map(|hour| hour.answered_at);
    runs.chain(counted).max()
}

/// What the harness's `answer` means for a run that would start `now`.
fn understood(agent: &AgentWork, answer: &Value, now: i64) -> Answer {
    let ms = |field: &str| answer[field].as_i64();
    // A harness that knows limits only gives no reason.
    let reason = Reason::named(&answer["reason"]).unwrap_or(Reason::Limit);
    let wait = |until, provider_named| {
        Answer::Wait(Wait {
            reason,
            until,
            provider_named,
        })
    };
    match answer["ready"].as_bool() {
        None => Answer::Unknown,
        // A limit was met, and nobody said until when.
        Some(true) => match ms("met_at_ms") {
            Some(met) if (0..UNNAMED_HOLDS_MS).contains(&(now - met)) => wait(None, false),
            _ => Answer::Ready,
        },
        // While its own chat waits to carry on, on the model it had before.
        Some(false) if agent.session_id.is_none() && of_another_model(agent, answer) => {
            Answer::Ready
        }
        Some(false) => match ms("until_ms").filter(|until| *until > now) {
            Some(until) => wait(Some(until), answer["provider_named"] == true),
            // Its time is past, and something else holds the chat, an open
            // question say. One that somebody chose carries on with its own
            // answer first; in the schedule's own that is an earlier run's.
            None if agent.session_id.is_some() => wait(None, false),
            None => Answer::Ready,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::definition::Wanted;
    use crate::log::Run;

    const NOW: i64 = 1_000_000_000;
    const LATER: i64 = NOW + 3_600_000;

    fn schedule(fields: Value) -> Definition {
        let mut agent = json!({ "prompt": "Look", "model": "small" });
        let more = fields.as_object().unwrap().clone();
        agent.as_object_mut().unwrap().extend(more);
        let wanted = Wanted {
            name: Some("Look".to_string()),
            expression: Some("0 0 9 * * *".to_string()),
            target: Some(serde_json::from_value(json!({ "agent": agent })).unwrap()),
            ..Wanted::default()
        };
        Definition::draft("s1".to_string(), wanted, "Acme".to_string(), Utc::now())
            .unwrap_or_else(|refusal| panic!("{refusal:?}"))
    }

    fn agent_of(definition: &Definition) -> &AgentWork {
        match &definition.target {
            Work::Agent { agent } => agent,
            Work::Function(_) => panic!("it starts an agent"),
        }
    }

    fn run(status: RunStatus, at: i64) -> Run {
        let mut run = Run::new("r".to_string(), status, Some(at));
        run.started_at = Some(at);
        run.session_id = Some(format!("cron-s1-{at}"));
        run
    }

    #[test]
    fn it_asks_about_what_the_next_run_goes_to_and_runs_on() {
        let asks = |fields: Value, log: &Log| {
            let definition = schedule(fields);
            asked(&definition, agent_of(&definition), log)
        };
        let new = Log::default();
        assert_eq!(
            asks(json!({}), &new),
            json!({ "session_id": "cron-s1", "model": "small" })
        );
        assert_eq!(
            asks(
                json!({ "model": "acme::small", "session_id": "main" }),
                &new
            ),
            json!({ "session_id": "main", "provider": "acme", "model": "small" })
        );
        assert_eq!(
            asks(json!({ "harness": "codex", "model": "acme::small" }), &new),
            json!({
                "session_id": "cron-s1-codex", "harness": "codex", "provider": "acme",
                "model": "small",
            })
        );
        assert_eq!(
            asks(json!({ "each_run": "fresh_session" }), &new),
            asks(json!({}), &new)
        );
        // A new chat each time: what the latest run met is the next one's too.
        let each = json!({ "each_run": "new_chat" });
        assert_eq!(asks(each.clone(), &new), json!({ "model": "small" }));
        let since = Utc::now().timestamp_millis() + 60_000;
        let mut log = Log {
            latest: Some(run(RunStatus::Failed, since)),
            runs: vec![run(RunStatus::Failed, since), run(RunStatus::Ok, since - 1)],
            ..Log::default()
        };
        let mut wanted = json!({
            "session_id": format!("cron-s1-{since}"), "model": "small",
            "answered_at_ms": since - 1,
        });
        assert_eq!(asks(each.clone(), &log), wanted);
        log.active = vec![run(RunStatus::Running, since + 1)];
        wanted["session_id"] = json!(format!("cron-s1-{}", since + 1));
        assert_eq!(asks(each.clone(), &log), wanted);
        // It was changed since.
        log = Log {
            latest: Some(run(RunStatus::Failed, 9)),
            ..Log::default()
        };
        assert_eq!(asks(each, &log), json!({ "model": "small" }));
    }

    #[test]
    fn a_failure_of_its_own_does_not_hide_the_answer_before_it() {
        let failed = run(RunStatus::Failed, 9);
        let log = Log {
            latest: Some(failed.clone()),
            runs: vec![failed, run(RunStatus::Ok, 7), run(RunStatus::Ok, 5)],
            ..Log::default()
        };
        assert_eq!(through(&log), Some(7));
        assert_eq!(through(&Log::default()), None);
        // One that called a function had no model.
        let mut called = run(RunStatus::Ok, 8);
        called.session_id = None;
        let called = Log {
            latest: Some(called),
            ..log.clone()
        };
        assert_eq!(through(&called), Some(7));
        // One that fires often only counts its good runs.
        let hour = |answered_at: Option<i64>| crate::log::Hour {
            ok: 1,
            answered_at,
            ..Default::default()
        };
        let often = Log {
            hours: vec![hour(None), hour(Some(20)), hour(Some(10))],
            ..log
        };
        assert_eq!(through(&often), Some(20));
    }

    #[test]
    fn it_waits_as_long_as_the_answer_says() {
        let own = schedule(json!({}));
        let chosen = schedule(json!({ "session_id": "main" }));
        let wait = |until: Option<i64>, provider_named: bool| {
            Answer::Wait(Wait {
                reason: Reason::Limit,
                until,
                provider_named,
            })
        };
        let of = |reason: Reason| {
            Answer::Wait(Wait {
                reason,
                until: Some(LATER),
                provider_named: false,
            })
        };
        let hour_ago = NOW - UNNAMED_HOLDS_MS;
        for (answer, means) in [
            (json!({ "ready": true }), Answer::Ready),
            (
                json!({ "ready": false, "reason": "limit", "until_ms": LATER, "provider_named": true }),
                wait(Some(LATER), true),
            ),
            (
                json!({ "ready": false, "reason": "limit", "until_ms": LATER }),
                wait(Some(LATER), false),
            ),
            (
                json!({ "ready": false, "reason": "provider_away", "until_ms": LATER }),
                of(Reason::ProviderAway),
            ),
            (
                json!({ "ready": false, "reason": "signed_out", "until_ms": LATER }),
                of(Reason::SignedOut),
            ),
            // A reason of a newer harness.
            (
                json!({ "ready": false, "reason": "asleep", "until_ms": LATER }),
                of(Reason::Unknown),
            ),
            (
                json!({ "ready": false, "until_ms": LATER }),
                of(Reason::Limit),
            ),
            // Nobody named a time: an hour from when it was met.
            (
                json!({ "ready": true, "met_at_ms": NOW - 5 }),
                wait(None, false),
            ),
            (
                json!({ "ready": true, "met_at_ms": hour_ago }),
                Answer::Ready,
            ),
            // No such function, or another answer.
            (Value::Null, Answer::Unknown),
            (json!({ "waits": [] }), Answer::Unknown),
        ] {
            for definition in [&own, &chosen] {
                assert_eq!(
                    understood(agent_of(definition), &answer, NOW),
                    means,
                    "{answer}"
                );
            }
        }
        // The model it had before: only a chosen chat goes first.
        for (model, means) in [
            (json!("large"), Answer::Ready),
            (json!("acme::large"), Answer::Ready),
            (json!("acme::small"), wait(Some(LATER), true)),
            (json!(null), wait(Some(LATER), true)),
        ] {
            let answer = json!({
                "ready": false, "reason": "limit", "until_ms": LATER, "provider_named": true,
                "model": model,
            });
            assert_eq!(understood(agent_of(&own), &answer, NOW), means, "{model}");
            let waits = wait(Some(LATER), true);
            assert_eq!(
                understood(agent_of(&chosen), &answer, NOW),
                waits,
                "{model}"
            );
        }
        // Something else than the limit holds the chat.
        for held in [
            json!({ "ready": false, "reason": "limit" }),
            json!({ "ready": false, "reason": "limit", "until_ms": NOW }),
        ] {
            assert_eq!(understood(agent_of(&own), &held, NOW), Answer::Ready);
            assert_eq!(understood(agent_of(&chosen), &held, NOW), wait(None, false));
        }
    }
}
