//! Whether the model of a schedule can work now, asked before a run starts.
//!
//! The harness knows which chats stand at a usage limit, and until when. What
//! follows from that for a schedule is decided here and nowhere else: who asks
//! hears [`Answer`] only.

use std::time::Duration;

use chrono::Utc;
use serde_json::{Value, json};

use crate::agents::model_of_profile;
use crate::bus::{Bus, Outgoing};
use crate::definition::{AgentWork, Definition, EachRun, Work};
use crate::fire::chat_of;
use crate::log::{Log, Reason, RunStatus};

/// `{ waits }`: one record for each chat whose last answer failed at a usage
/// limit, gone once an answer gets through. A harness without it says nothing
/// about limits.
const LIMITS_FN: &str = "harness::usage-limits::list";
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
    let call = Outgoing::new(LIMITS_FN, json!({}), TIMEOUT);
    let answer = bus.call(call).await.unwrap_or_default();
    let Some(records) = answer["waits"].as_array() else {
        return Answer::Unknown;
    };
    let now = Utc::now().timestamp_millis();
    let chats = chats(definition, agent, log);
    let through = through(definition, log);
    let wait = |agent: &AgentWork| {
        own(agent, &chats, records, now).or_else(|| others(agent, records, through, now))
    };
    let mut answer = wait(agent);
    if answer.is_some()
        && let Some(agent) = as_its_profile(bus, agent).await
    {
        answer = wait(&agent);
    }
    answer.map_or(Answer::Ready, Answer::Wait)
}

/// The agent with the model its profile names by now, for a run in a new chat
/// that names none itself: the chat before it may have been made with another.
async fn as_its_profile(bus: &dyn Bus, agent: &AgentWork) -> Option<AgentWork> {
    if agent.each_run != EachRun::NewChat || agent.model.is_some() {
        return None;
    }
    let model = model_of_profile(bus, agent.profile.as_deref()?, TIMEOUT).await?;
    Some(AgentWork {
        model: Some(model),
        ..agent.clone()
    })
}

/// The chats whose limit is the next run's: the one it goes to or, when each
/// run has a new one, those of the runs in progress and of the last.
fn chats(definition: &Definition, agent: &AgentWork, log: &Log) -> Vec<String> {
    if agent.each_run == EachRun::NewChat {
        let runs = log.active.iter().chain(&log.latest);
        return runs.filter_map(|run| run.session_id.clone()).collect();
    }
    chat_of(definition, None).into_iter().collect()
}

/// When the last run that got an answer started: it says better how the limit
/// stands than what was met before it. One from before the schedule was changed
/// may have run on something else, and says nothing.
fn through(definition: &Definition, log: &Log) -> Option<i64> {
    let ended = log.latest.iter().chain(&log.runs);
    let runs = ended
        .filter(|run| run.status == RunStatus::Ok)
        .filter_map(|run| run.started_at);
    // Where good runs are only counted, one started after its hour began.
    let hours = log.hours.iter().filter(|hour| hour.ok > 0);
    runs.chain(hours.map(|hour| hour.from))
        .filter(|at| *at >= definition.updated_at)
        .max()
}

/// A model as it is named: `provider::model`, or its id alone.
#[derive(Clone, Copy)]
struct Model<'a> {
    provider: Option<&'a str>,
    id: &'a str,
}

impl<'a> Model<'a> {
    /// As the harness splits it.
    fn named(name: &'a str) -> Self {
        let split = name.trim().split_once("::");
        match split.filter(|(provider, id)| !provider.is_empty() && !id.is_empty()) {
            Some((provider, id)) => Self {
                provider: Some(provider),
                id,
            },
            None => Self {
                provider: None,
                id: name.trim(),
            },
        }
    }

    fn of(record: &'a Value) -> Option<Self> {
        let named = Self::named(record["model"].as_str()?);
        Some(Self {
            provider: record["provider"].as_str().or(named.provider),
            ..named
        })
    }

    /// Whether they are two for sure.
    fn is_another_than(self, other: Self) -> bool {
        let providers = self.provider.zip(other.provider);
        self.id != other.id || providers.is_some_and(|(one, two)| one != two)
    }
}

/// Whether the chat of `record` runs in the harness the schedule names.
fn same_harness(agent: &AgentWork, record: &Value) -> bool {
    let harness = record["harness"].as_str();
    harness.filter(|harness| *harness != "iii") == agent.other_harness()
}

/// When the chat of `record` last met its limit, epoch ms.
fn met_at(record: &Value) -> i64 {
    let ms = |field: &str| record[field].as_i64();
    ms("last_tried_at_ms").or(ms("since_ms")).unwrap_or(0)
}

/// What the records of its own `chats` say.
fn own(agent: &AgentWork, chats: &[String], records: &[Value], now: i64) -> Option<Wait> {
    let wanted = agent.model.as_deref().map(Model::named);
    // A chat somebody chose carries on with its own answer first, whatever
    // model the run names, and however long the harness takes to start it.
    let carries_on_first =
        |record: &Value| agent.session_id.is_some() && record["state"] == "waiting";
    let concerns = |record: &&Value| {
        let chat = record["session_id"].as_str();
        if !chats.iter().any(|own| Some(own.as_str()) == chat) {
            return false;
        }
        if carries_on_first(record) {
            return true;
        }
        // The harness of a chosen chat is its own: the schedule names none.
        if agent.session_id.is_none() && !same_harness(agent, record) {
            // The schedule's lasting chat was moved there, and runs on that
            // one's model. A new chat starts in the harness the schedule names.
            return agent.each_run != EachRun::NewChat;
        }
        // The schedule may have been given another model since.
        let models = wanted.zip(Model::of(record));
        !models.is_some_and(|(wanted, met)| wanted.is_another_than(met))
    };
    let waits = records.iter().filter(concerns);
    waits
        .filter_map(|record| {
            let soon = Wait {
                reason: Reason::Limit,
                until: None,
                provider_named: false,
            };
            until(record, now).or_else(|| carries_on_first(record).then_some(soon))
        })
        .max_by_key(|wait| wait.until)
}

/// How long the chat of `record` stands at its limit. `None` once its time is
/// past, also for one that something else holds.
fn until(record: &Value, now: i64) -> Option<Wait> {
    let ms = |field: &str| record[field].as_i64();
    let carries_on = ms("due_at_ms").filter(|_| record["state"] == "waiting");
    let wait = |until, provider_named| Wait {
        reason: Reason::Limit,
        until,
        provider_named,
    };
    match carries_on.or(ms("resets_at_ms")) {
        // `step`: the harness's own time for its next try.
        Some(at) => {
            let named = carries_on.is_none() || record["step"].is_null();
            (at > now).then(|| wait(Some(at), named))
        }
        None => {
            let tried = ms("last_tried_at_ms").or(ms("since_ms"))?;
            let holds = (0..UNNAMED_HOLDS_MS).contains(&(now - tried));
            holds.then(|| wait(None, false))
        }
    }
}

/// What the records of any chat say about the model the run names.
///
/// Certain is only: the same harness, provider and model, both sides named, at
/// a limit whose end is named and to come. An id alone may be served by another
/// provider than the one that is used up. And a limit is an account's: does any
/// of the records name one, the run may go on another that has room, and nothing
/// here says on which it goes.
///
/// A record stays until its own chat gets an answer, so the one that met the
/// limit last says how it stands, and none does once a run of the schedule got
/// `through` after it.
fn others(agent: &AgentWork, records: &[Value], through: Option<i64>, now: i64) -> Option<Wait> {
    let wanted = Model::named(agent.model.as_deref()?);
    wanted.provider?;
    let same: Vec<&Value> = records
        .iter()
        .filter(|record| same_harness(agent, record))
        .filter(|record| {
            Model::of(record)
                .is_some_and(|met| met.provider.is_some() && !met.is_another_than(wanted))
        })
        .collect();
    if same.iter().any(|record| !record["account"].is_null()) {
        return None;
    }
    let last = same.iter().max_by_key(|record| met_at(record))?;
    if through.is_some_and(|at| at > met_at(last)) {
        return None;
    }
    let until = last["resets_at_ms"].as_i64().filter(|at| *at > now)?;
    Some(Wait {
        reason: Reason::Limit,
        until: Some(until),
        provider_named: true,
    })
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;

    use super::*;
    use crate::definition::Wanted;
    use crate::log::Run;

    const NOW: i64 = 1_000_000_000;
    const LATER: i64 = NOW + 3_600_000;

    fn agent(fields: Value) -> AgentWork {
        let mut agent = json!({ "prompt": "Look" });
        let more = fields.as_object().unwrap().clone();
        agent.as_object_mut().unwrap().extend(more);
        serde_json::from_value(agent).unwrap()
    }

    fn record(fields: Value) -> Value {
        let mut record = json!({ "session_id": "elsewhere", "turn_id": "t", "state": "off" });
        let more = fields.as_object().unwrap().clone();
        record.as_object_mut().unwrap().extend(more);
        record
    }

    fn at(until: i64, provider_named: bool) -> Option<Wait> {
        Some(Wait {
            reason: Reason::Limit,
            until: Some(until),
            provider_named,
        })
    }

    #[test]
    fn its_own_chat_says_until_when() {
        let unnamed = Some(Wait {
            reason: Reason::Limit,
            until: None,
            provider_named: false,
        });
        let agent = agent(json!({ "model": "small" }));
        for (fields, wait) in [
            (json!({ "resets_at_ms": LATER }), at(LATER, true)),
            (
                json!({ "state": "waiting", "due_at_ms": LATER, "resets_at_ms": NOW + 5 }),
                at(LATER, true),
            ),
            (
                json!({ "state": "waiting", "due_at_ms": LATER, "step": 1 }),
                at(LATER, false),
            ),
            // Its time is past: also of one that something else holds.
            (json!({ "resets_at_ms": NOW }), None),
            (json!({ "state": "waiting", "due_at_ms": NOW - 5 }), None),
            // Nobody named a time: until somebody would try again.
            (json!({ "since_ms": NOW - 5 }), unnamed.clone()),
            (
                json!({ "state": "gave_up", "since_ms": 5, "last_tried_at_ms": NOW - 5 }),
                unnamed,
            ),
            (json!({ "since_ms": NOW - UNNAMED_HOLDS_MS }), None),
            (json!({}), None),
        ] {
            let record = Value::Object({
                let mut own = record(fields).as_object().unwrap().clone();
                own.insert("session_id".into(), json!("cron-s1"));
                own
            });
            let records = [record];
            let says = |chat: &str| own(&agent, &[chat.to_string()], &records, NOW);
            assert_eq!(says("cron-s1"), wait, "{records:?}");
            assert_eq!(says("cron-s2"), None);
        }
    }

    #[test]
    fn a_limit_of_the_model_it_had_before_is_not_its_own() {
        let chats = ["c".to_string()];
        let met = |state: &str| {
            [record(json!({
                "session_id": "c", "state": state, "due_at_ms": LATER, "resets_at_ms": LATER,
                "provider": "acme", "model": "small",
            }))]
        };
        for (model, waits) in [
            (json!("small"), true),
            (json!("acme::small"), true),
            (json!(null), true),
            (json!("large"), false),
            (json!("other::small"), false),
        ] {
            let own_chat = agent(json!({ "model": model }));
            for state in ["off", "waiting"] {
                let wait = own(&own_chat, &chats, &met(state), NOW);
                assert_eq!(wait.is_some(), waits, "{model} {state}");
            }
            // Nothing goes into a chosen chat before its own answer did.
            let chosen = agent(json!({ "model": model, "session_id": "c" }));
            assert!(own(&chosen, &chats, &met("waiting"), NOW).is_some());
            assert_eq!(own(&chosen, &chats, &met("off"), NOW).is_some(), waits);
        }
    }

    #[test]
    fn a_chosen_chat_goes_first_however_long_it_takes_to_start() {
        let chats = ["c".to_string()];
        let of = |state: &str, due: i64| {
            [record(
                json!({ "session_id": "c", "state": state, "due_at_ms": due }),
            )]
        };
        let soon = Some(Wait {
            reason: Reason::Limit,
            until: None,
            provider_named: false,
        });
        let chosen = agent(json!({ "session_id": "c" }));
        assert_eq!(own(&chosen, &chats, &of("waiting", NOW - 5), NOW), soon);
        assert_eq!(own(&chosen, &chats, &of("late", NOW - 5), NOW), None);
        // What waits in the schedule's own chat is an answer to an earlier run.
        let its_own = agent(json!({ "model": "small" }));
        assert_eq!(own(&its_own, &chats, &of("waiting", NOW - 5), NOW), None);
    }

    #[test]
    fn a_chat_moved_to_another_harness_stands_at_that_ones_limit() {
        let chats = ["c".to_string()];
        let moved = [record(json!({
            "session_id": "c", "harness": "codex", "model": "other", "resets_at_ms": LATER,
        }))];
        let agent = agent(json!({ "model": "acme::small" }));
        assert_eq!(own(&agent, &chats, &moved, NOW), at(LATER, true));
    }

    #[test]
    fn another_harness_or_model_set_since_ends_the_wait() {
        let chats = ["c".to_string()];
        let met = [record(json!({
            "session_id": "c", "harness": "claude-code", "model": "large", "resets_at_ms": LATER,
        }))];
        let says = |fields: Value| own(&agent(fields), &chats, &met, NOW).is_some();
        for (harness, waits) in [("claude-code", true), ("codex", false)] {
            let fields = json!({ "each_run": "new_chat", "harness": harness });
            assert_eq!(says(fields), waits, "{harness}");
        }
        for (model, waits) in [("large", true), ("small", false)] {
            let fields = json!({ "session_id": "c", "model": model });
            assert_eq!(says(fields), waits, "{model}");
        }
    }

    #[test]
    fn a_failure_of_its_own_does_not_hide_the_answer_before_it() {
        let run = |status: RunStatus, at: i64| {
            let mut run = Run::new("r".to_string(), status, Some(at));
            run.started_at = Some(at);
            run
        };
        let failed = run(RunStatus::Failed, 9);
        let runs = vec![failed.clone(), run(RunStatus::Ok, 7), run(RunStatus::Ok, 5)];
        let log = Log {
            latest: Some(failed),
            runs,
            ..Log::default()
        };
        let changed = |at: i64| {
            let wanted = Wanted {
                name: Some("Look".to_string()),
                expression: Some("0 0 9 * * *".to_string()),
                target: Some(Work::Agent {
                    agent: agent(json!({ "model": "small" })),
                }),
                ..Wanted::default()
            };
            let at = DateTime::from_timestamp_millis(at).unwrap();
            Definition::draft("s1".to_string(), wanted, "Acme".to_string(), at)
                .unwrap_or_else(|refusal| panic!("{refusal:?}"))
        };
        assert_eq!(through(&changed(1), &log), Some(7));
        assert_eq!(through(&changed(1), &Log::default()), None);
        // What ran before a change may have been something else.
        assert_eq!(through(&changed(8), &log), None);
        // One that fires often only counts its good runs, by the hour.
        let hour = |from: i64, ok: u64| crate::log::Hour {
            from,
            ok,
            failed: 1,
            ..Default::default()
        };
        let often = Log {
            hours: vec![hour(30, 0), hour(20, 4), hour(10, 1)],
            ..log
        };
        assert_eq!(through(&changed(1), &often), Some(20));
    }

    #[test]
    fn another_chats_limit_counts_only_when_it_is_the_same_for_sure() {
        let named = json!({ "provider": "acme", "model": "small", "resets_at_ms": LATER });
        let but = |fields: Value| {
            let mut one = record(named.clone());
            let more = fields.as_object().unwrap().clone();
            one.as_object_mut().unwrap().extend(more);
            one
        };
        let same = agent(json!({ "model": "acme::small" }));
        let says = |records: &[Value]| others(&same, records, None, NOW);
        assert_eq!(says(&[but(json!({}))]), at(LATER, true));
        assert_eq!(
            says(&[but(json!({ "provider": null, "model": "acme::small" }))]),
            at(LATER, true)
        );
        // The one that met it last, not the one that waits longest.
        let one = |ms: i64| but(json!({ "resets_at_ms": ms }));
        let met = |ms: i64, tried: i64| {
            but(json!({ "resets_at_ms": ms, "since_ms": 1, "last_tried_at_ms": tried }))
        };
        let both = [met(LATER + 5, NOW - 9), met(LATER, NOW - 5)];
        assert_eq!(says(&both), at(LATER, true));
        assert_eq!(says(&[met(LATER, NOW - 9), met(NOW, NOW - 5)]), None);
        // A run got through since: the limit was lifted early.
        assert_eq!(others(&same, &both, Some(NOW - 4), NOW), None);
        assert_eq!(others(&same, &both, Some(NOW - 6), NOW), at(LATER, true));
        for (what, records) in [
            ("no record", vec![]),
            (
                "another provider",
                vec![but(json!({ "provider": "other" }))],
            ),
            ("no provider", vec![but(json!({ "provider": null }))]),
            ("another model", vec![but(json!({ "model": "large" }))]),
            ("another harness", vec![but(json!({ "harness": "codex" }))]),
            ("past", vec![but(json!({ "resets_at_ms": NOW }))]),
            ("no time", vec![but(json!({ "resets_at_ms": null }))]),
            (
                "an account, when the run may go on another",
                vec![but(json!({ "account": "a" }))],
            ),
            (
                "an account beside a record without one",
                vec![one(LATER), but(json!({ "account": "a" }))],
            ),
        ] {
            assert_eq!(says(&records), None, "{what}");
        }
        // An id alone, or a profile, does not say whose model it is.
        for vague in [json!({ "model": "small" }), json!({ "profile": "ops" })] {
            assert_eq!(others(&agent(vague), &[but(json!({}))], None, NOW), None);
        }
        let there = agent(json!({ "model": "acme::small", "harness": "codex" }));
        let records = [but(json!({ "harness": "codex" }))];
        assert_eq!(others(&there, &records, None, NOW), at(LATER, true));
    }
}
