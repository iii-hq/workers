//! Whether the model of a schedule can work now, asked before a run starts.
//!
//! The harness knows which chats stand at a usage limit, and until when. What
//! follows from that for a schedule is decided here and nowhere else: who asks
//! hears [`Answer`] only.

use std::time::Duration;

use chrono::Utc;
use serde_json::{Value, json};

use crate::bus::{Bus, Outgoing};
use crate::definition::{AgentWork, Definition, EachRun, Work};
use crate::fire::chat_of;
use crate::log::{Log, Reason};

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
    let wait = own(agent, &chats, records, now).or_else(|| others(agent, records, now));
    wait.map_or(Answer::Ready, Answer::Wait)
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

/// What the records of its own `chats` say.
fn own(agent: &AgentWork, chats: &[String], records: &[Value], now: i64) -> Option<Wait> {
    let wanted = agent.model.as_deref().map(Model::named);
    let concerns = |record: &&Value| {
        let chat = record["session_id"].as_str();
        if !chats.iter().any(|own| Some(own.as_str()) == chat) {
            return false;
        }
        // A chat somebody chose carries on with its own answer first, whatever
        // model the run names.
        if agent.session_id.is_some() && record["state"] == "waiting" {
            return true;
        }
        // The schedule may have been given another model since.
        let models = wanted.zip(Model::of(record));
        !models.is_some_and(|(wanted, met)| wanted.is_another_than(met))
    };
    let waits = records.iter().filter(concerns);
    waits
        .filter_map(|record| until(record, now))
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
fn others(agent: &AgentWork, records: &[Value], now: i64) -> Option<Wait> {
    let wanted = Model::named(agent.model.as_deref()?);
    wanted.provider?;
    let harness = |record: &Value| {
        let harness = record["harness"].as_str();
        harness.filter(|harness| *harness != "iii") == agent.other_harness()
    };
    let same: Vec<&Value> = records
        .iter()
        .filter(|record| harness(record))
        .filter(|record| {
            Model::of(record)
                .is_some_and(|met| met.provider.is_some() && !met.is_another_than(wanted))
        })
        .collect();
    if same.iter().any(|record| !record["account"].is_null()) {
        return None;
    }
    let ends = same.iter().filter_map(|one| one["resets_at_ms"].as_i64());
    let until = ends.filter(|at| *at > now).max()?;
    Some(Wait {
        reason: Reason::Limit,
        until: Some(until),
        provider_named: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn another_chats_limit_counts_only_when_it_is_the_same_for_sure() {
        let named = json!({ "provider": "acme", "model": "small", "resets_at_ms": LATER });
        let but = |fields: Value| {
            let mut one = record(named.clone());
            let more = fields.as_object().unwrap().clone();
            one.as_object_mut().unwrap().extend(more);
            one
        };
        let same = agent(json!({ "model": "acme::small" }));
        let says = |records: &[Value]| others(&same, records, NOW);
        assert_eq!(says(&[but(json!({}))]), at(LATER, true));
        assert_eq!(
            says(&[but(json!({ "provider": null, "model": "acme::small" }))]),
            at(LATER, true)
        );
        // The longest of them.
        let one = |ms: i64| but(json!({ "resets_at_ms": ms }));
        assert_eq!(says(&[one(LATER + 5), one(LATER)]), at(LATER + 5, true));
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
            assert_eq!(others(&agent(vague), &[but(json!({}))], NOW), None);
        }
        let there = agent(json!({ "model": "acme::small", "harness": "codex" }));
        let records = [but(json!({ "harness": "codex" }))];
        assert_eq!(others(&there, &records, NOW), at(LATER, true));
    }
}
