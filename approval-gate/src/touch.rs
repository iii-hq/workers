//! What a call can touch: the person who decides on a held call reads it in
//! plain words, and a deployment may let calls run by it instead of by name
//! (`allowed_effects`).
//!
//! The engine answers both (`engine::fx::check`), from the effects that
//! functions of every language declare or prove. Nothing here guesses: a
//! function whose effects nobody knows is shown that way, and no effect set
//! lets it run unasked.

use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::policy::{self, PolicyClient};

const FX_CHECK: &str = "engine::fx::check";
/// Starts workers, with the limits that the call gives them.
const COMPOSE_ADD: &str = "compose::add";
/// How long the engine may take. It looks its own graph up, and runs nothing.
pub const TOUCH_BUDGET_MS: u64 = 500;
/// What a person can read before they decide. The rest is counted.
const MOST_SHOWN: usize = 24;

/// One thing that a call can touch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Touch {
    /// `delete`, `write`, `read`, `observe`, `connect`, `io`, or `unknown`:
    /// nobody knows what this function does.
    pub kind: String,
    /// The resource, connection or function. Absent when it has no name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The same, for people: `changes Entry of state`.
    pub text: String,
}

/// What a worker that the call starts may touch from then on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Grant {
    pub worker: String,
    /// The call gives it limits, and the engine holds it to them.
    pub limited: bool,
    /// Each thing it may do, for people.
    pub may: Vec<String>,
}

/// What the person who decides on a held call should know about it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Reach {
    /// What the call itself can touch, also through the functions it calls.
    /// Absent when the engine could not say. Empty: it touches nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touches: Option<Vec<Touch>>,
    /// The workers that the call starts, with what each may touch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grants: Vec<Grant>,
}

/// The call that is looked at.
#[derive(Debug, Clone, Copy)]
pub struct Subject<'a> {
    pub function_id: &'a str,
    pub namespace: Option<&'a str>,
    pub arguments: &'a Value,
}

/// The engine's decision on one call. `None`: no answer in time, or an engine
/// that does not know the question. An older engine ignores the fields it does
/// not know and then says that the call is allowed, so an answer counts only
/// when it carries what was asked for.
async fn check(
    client: &dyn PolicyClient,
    subject: &Subject<'_>,
    allowed_effects: Option<&[Value]>,
    budget: Duration,
) -> Option<Value> {
    let ms = u64::try_from(budget.as_millis())
        .unwrap_or(u64::MAX)
        .min(TOUCH_BUDGET_MS);
    if ms == 0 {
        return None;
    }
    let mut call = json!({ "function_id": subject.function_id, "payload": subject.arguments });
    if let Some(namespace) = subject.namespace {
        call["namespace"] = json!(namespace);
    }
    let mut question = json!({ "calls": [call], "touches": true });
    if let Some(sets) = allowed_effects {
        question["allowed_effects"] = json!(sets);
    }
    let asked = policy::detached(client.ask(FX_CHECK, question, ms));
    let answer = match tokio::time::timeout(Duration::from_millis(ms), asked).await {
        Ok(Ok(answer)) => answer,
        Ok(Err(kind)) => {
            tracing::debug!(error_kind = %kind, function_id = %subject.function_id, "the engine did not say what a call touches");
            return None;
        }
        Err(_elapsed) => return None,
    };
    let decision = answer.get("decisions")?.get(0)?;
    decision.get("touches")?.as_array()?;
    Some(decision.clone())
}

/// Whether everything that the call can touch is within `allowed_effects`.
/// Only a clear yes of the engine counts.
pub async fn within(
    client: &dyn PolicyClient,
    subject: &Subject<'_>,
    allowed_effects: &[Value],
) -> bool {
    if allowed_effects.is_empty() {
        return false;
    }
    let budget = Duration::from_millis(TOUCH_BUDGET_MS);
    check(client, subject, Some(allowed_effects), budget)
        .await
        .is_some_and(|decision| decision.get("allowed") == Some(&Value::Bool(true)))
}

/// What to show the person. Never fails: what is not known is absent.
pub async fn reach(
    client: &dyn PolicyClient,
    subject: &Subject<'_>,
    budget: Duration,
) -> Option<Reach> {
    let touches = check(client, subject, None, budget)
        .await
        .and_then(|mut decision| {
            serde_json::from_value::<Vec<Touch>>(decision["touches"].take()).ok()
        })
        .map(shorten);
    let grants = grants(subject);
    (touches.is_some() || !grants.is_empty()).then_some(Reach { touches, grants })
}

fn shorten(mut touches: Vec<Touch>) -> Vec<Touch> {
    let more = touches.len().saturating_sub(MOST_SHOWN);
    if more > 0 {
        touches.truncate(MOST_SHOWN);
        touches.push(Touch {
            kind: "unknown".into(),
            name: None,
            text: format!("and {more} more"),
        });
    }
    touches
}

/// The workers that a `compose::add` starts. Read from the call's own
/// arguments: what the person reads is what Compose gets.
fn grants(subject: &Subject<'_>) -> Vec<Grant> {
    if subject.function_id != COMPOSE_ADD {
        return Vec::new();
    }
    let args = subject.arguments;
    let many = args.get("workers").and_then(Value::as_array);
    many.into_iter()
        .flatten()
        .chain(args.get("worker").filter(|worker| !worker.is_null()))
        .map(|entry| {
            let worker = entry
                .as_str()
                .or_else(|| entry.get("worker").and_then(Value::as_str))
                .unwrap_or("a worker")
                .to_owned();
            let sets = entry
                .get("fx")
                .and_then(|fx| fx.get("allowed_effects"))
                .and_then(Value::as_array)
                .filter(|sets| !sets.is_empty());
            let Some(sets) = sets else {
                return Grant {
                    worker,
                    limited: false,
                    may: vec![
                        "The call gives it no limits: a worker that is new here may touch \
                         anything."
                            .into(),
                    ],
                };
            };
            let mut may = Vec::new();
            for set in sets {
                match set.as_str() {
                    Some(name) => may.push(format!("whatever the effect set {name} allows")),
                    None => describe(set, &mut may),
                }
            }
            if may.is_empty() {
                may.push("nothing of other workers".into());
            }
            let more = may.len().saturating_sub(MOST_SHOWN);
            if more > 0 {
                may.truncate(MOST_SHOWN);
                may.push(format!("and {more} more"));
            }
            Grant {
                worker,
                limited: true,
                may,
            }
        })
        .collect()
}

/// An effect set in words, the most far-reaching first.
fn describe(set: &Value, may: &mut Vec<String>) {
    let effects = &set["effects"];
    for (key, verb, all) in [
        ("delete", "delete", "delete anything"),
        ("write", "change", "change anything"),
        ("read", "read", "read anything"),
        (
            "connects",
            "connect to the address in",
            "connect to any address",
        ),
    ] {
        match &effects[key] {
            // Below `confirmed`, a limit can not name the addresses, so this is no choice of the
            // one who wrote it.
            Value::String(word)
                if word == "all"
                    && key == "connects"
                    && !matches!(set["grade"].as_str(), Some("confirmed" | "enforced")) =>
            {
                may.push(format!(
                    "{all}: the functions that it calls do not prove where they connect to"
                ));
            }
            Value::String(word) if word == "all" => may.push(all.into()),
            Value::Array(names) => may.extend(
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|name| format!("{verb} {}", plain(name))),
            ),
            Value::Null => {}
            other => may.push(format!("{verb} {other}")),
        }
    }
    if effects["io"] == Value::Bool(true) {
        may.push("reach the outside world, such as files, processes or the network".into());
    }
    match &set["unknown"] {
        Value::String(word) if word == "all" => {
            may.push("call functions that nobody knows the effects of".into());
        }
        Value::Array(names) => may.extend(
            names
                .iter()
                .filter_map(Value::as_str)
                .map(|name| format!("call {name}, and nobody knows what that does")),
        ),
        _ => {}
    }
}

/// `state:Entry` is the resource `Entry` of the worker `state`, and a bare
/// `state` is everything of it.
fn plain(name: &str) -> String {
    match name.split_once(':') {
        Some((worker, what)) if !what.starts_with(':') => format!("{what} of {worker}"),
        _ => format!("everything of {name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ladder::tests::FakePolicy;

    fn subject<'a>(function_id: &'a str, arguments: &'a Value) -> Subject<'a> {
        Subject {
            function_id,
            namespace: None,
            arguments,
        }
    }

    fn sets() -> Vec<Value> {
        vec![json!({"name": "reads", "grade": "confirmed", "effects": {"read": "all"}})]
    }

    #[tokio::test]
    async fn only_a_clear_yes_about_these_sets_lets_a_call_run() {
        let args = json!({"key": "a"});
        let call = subject("state::get", &args);
        let reads =
            json!([{"kind": "read", "name": "state:Entry", "text": "reads Entry of state"}]);
        for (reply, passes) in [
            (
                json!({"decisions": [{"allowed": true, "touches": reads}]}),
                true,
            ),
            (
                json!({"decisions": [{"allowed": false, "touches": reads}]}),
                false,
            ),
            // An engine that does not know the question ignored the sets.
            (json!({"decisions": [{"allowed": true}]}), false),
            (json!({"decisions": []}), false),
            (json!(null), false),
        ] {
            let engine = FakePolicy::replying(reply.clone());
            assert_eq!(within(&engine, &call, &sets()).await, passes, "{reply}");
            let asked = engine.asked.lock().unwrap();
            assert_eq!(asked[0].0, FX_CHECK);
            assert_eq!(asked[0].1["allowed_effects"], json!(sets()));
            assert_eq!(asked[0].1["calls"][0]["payload"], args);
        }
        let failing = FakePolicy::failing("timed out");
        assert!(!within(&failing, &call, &sets()).await);
        // No sets: the engine is not even asked.
        let engine = FakePolicy::replying(json!({"decisions": [{"allowed": true, "touches": []}]}));
        assert!(!within(&engine, &call, &[]).await);
        assert!(engine.asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_person_reads_what_a_new_worker_may_touch() {
        let args = json!({"workers": [
            {"worker": "./orders", "fx": {"allowed_effects": ["read-only", {
                "name": "orders", "grade": "confirmed",
                "effects": {"read": ["http", "state:Entry"], "write": ["state:Entry"], "connects": "all"}
            }]}},
            "state"
        ]});
        let silent = FakePolicy::failing("not connected");
        let call = subject("compose::add", &args);
        let reach = reach(&silent, &call, Duration::from_secs(1)).await.unwrap();
        assert_eq!(reach.touches, None);
        assert_eq!(reach.grants[0].worker, "./orders");
        assert!(reach.grants[0].limited);
        assert_eq!(
            reach.grants[0].may,
            [
                "whatever the effect set read-only allows",
                "change Entry of state",
                "read everything of http",
                "read Entry of state",
                "connect to any address"
            ]
        );
        assert_eq!(reach.grants[1].worker, "state");
        assert!(!reach.grants[1].limited);

        let of = |grade: &str, connects: Value| {
            let mut may = vec![];
            let set = json!({"grade": grade, "effects": {"connects": connects}});
            describe(&set, &mut may);
            may
        };
        assert_eq!(
            of("self-declared", json!("all")),
            [
                "connect to any address: the functions that it calls do not prove where they \
                 connect to"
            ]
        );
        assert_eq!(
            of("confirmed", json!(["state:REDIS_URL"])),
            ["connect to the address in REDIS_URL of state"]
        );
    }

    #[tokio::test]
    async fn nothing_known_is_absent_and_not_harmless() {
        let args = json!({});
        let silent = FakePolicy::failing("timed out");
        let call = subject("mail::send", &args);
        assert_eq!(reach(&silent, &call, Duration::from_secs(1)).await, None);
    }
}
