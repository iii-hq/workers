//! Two that count the same work, and one sum of it.

use std::sync::{Arc, Mutex};

use iii_sdk::errors::Error;
use iii_usage::days::DAY_MS;
use iii_usage::engine::{Answer, Engine};
use iii_usage::everywhere::{EverywhereRequest, everywhere};
use serde_json::{Value, json};

/// 2026-12-28, noon.
const NOON: i64 = 20_815 * DAY_MS + DAY_MS / 2;

struct World {
    /// The functions there are that have to do with it.
    functions: Vec<&'static str>,
    source: Value,
    harness: Option<Value>,
    asked: Mutex<Vec<(String, Value)>>,
}

struct Wire(Arc<World>);

impl Engine for Wire {
    fn call(&self, function_id: &str, payload: Value) -> Answer<'_> {
        let mut asked = self.0.asked.lock().unwrap();
        asked.push((function_id.to_string(), payload));
        let refused = |code: &str| Error::Remote {
            code: code.into(),
            message: "no".into(),
            stacktrace: None,
        };
        let answer = match function_id {
            "engine::functions::list" => {
                let ids = self.0.functions.iter();
                let ids: Vec<_> = ids.map(|id| json!({ "function_id": id })).collect();
                Ok(json!({ "functions": ids }))
            }
            "harness::metrics::usage" => {
                let answer = self.0.harness.clone();
                answer.ok_or_else(|| refused("function_not_found"))
            }
            id if id.ends_with("::usage::source") => match &self.0.source {
                Value::Null => Err(refused("TIMEOUT")),
                answer => Ok(answer.clone()),
            },
            other => panic!("nobody has {other}"),
        };
        Box::pin(async move { answer })
    }
}

fn world(source: Value, harness: Option<Value>) -> Arc<World> {
    Arc::new(World {
        functions: vec![
            "other::usage::source",
            "other::usage::sources",
            "a::b::usage::source",
        ],
        source,
        harness,
        asked: Mutex::default(),
    })
}

/// A row of the source: only input, and a cost.
fn theirs(provider: &str, model: &str, input: u64, cost: Value) -> Value {
    let mut row = json!({ "provider": provider, "model": model, "requests": 3, "input": input,
        "cache_read": 0, "cache_write": 0, "output": 0 });
    if !cost.is_null() {
        row["cost_usd"] = cost;
    }
    row
}

fn known(days: Value) -> Value {
    json!({
        "title": "All my tools",
        "covers": [
            { "provider": "claude", "agents": ["claude-code", "anthropic"], "whole": true },
            { "provider": "codex", "agents": ["acp-codex"], "whole": true },
        ],
        "until_ms": NOON,
        "days": days,
    })
}

/// A row of the harness.
fn ours(model: &str, input: u64, cost: f64) -> Value {
    json!({ "model": model, "turns": 2, "input_tokens": input, "output_tokens": 0,
        "cache_read_tokens": 0, "cache_write_tokens": 0, "cost_usd": cost })
}

fn harness(days: Value) -> Value {
    json!({ "complete": true, "totals": ours("", 0, 0.0), "providers": [], "days": days })
}

fn ask(from: &str, to: &str) -> EverywhereRequest {
    EverywhereRequest {
        from: Some(from.into()),
        to: Some(to.into()),
        ..EverywhereRequest::default()
    }
}

async fn said(world: &Arc<World>, from: &str, to: &str) -> Value {
    let said = everywhere(&Wire(world.clone()), &ask(from, to), NOON).await;
    json!(said.unwrap())
}

/// Each day as its rows and their tokens, with a `+` for "at least".
fn days(said: &Value) -> Vec<String> {
    let days = said["models"]["days"].as_array().unwrap().iter();
    let days = days.map(|day| {
        let rows = day["by_model"].as_array().unwrap().iter();
        let mut rows: Vec<_> = rows
            .map(|row| format!("{} {}", row["model"].as_str().unwrap(), row["input_tokens"]))
            .collect();
        rows.sort();
        let more = if day["complete"] == true { "" } else { "+" };
        format!(
            "{}{more} {}",
            &day["day"].as_str().unwrap()[8..],
            rows.join(", ")
        )
    });
    days.map(|day| day.trim_end().to_string()).collect()
}

/// Prevents: work that both counted being added up.
#[tokio::test]
async fn for_each_provider_and_day_one_of_them_counts() {
    let source = known(json!([
        { "day": "2026-12-26", "complete": true, "models": [
            theirs("claude", "opus", 1_000, json!(5.0)),
            theirs("grok", "grok-4.7", 7, json!(0.5)),
        ] },
        // It knows this day in part.
        { "day": "2026-12-27", "complete": false, "models": [
            theirs("claude", "opus", 50, json!(0.2)),
            theirs("codex", "gpt-5.5", 90, json!(0.3)),
        ] },
    ]));
    let harness = harness(json!([
        { "day": "2026-12-26", "complete": true, "models": [
            ours("claude-code::opus", 300, 1.0), ours("anthropic::opus", 100, 1.0),
            ours("llamacpp::models/Ana/x.gguf", 11, 0.0),
        ] },
        { "day": "2026-12-27", "complete": true, "models": [
            ours("claude-code::opus", 60, 0.1), ours("anthropic::opus", 10, 0.1),
            ours("acp-codex::gpt-5.5", 80, 0.0),
        ] },
        { "day": "2026-12-28", "complete": true, "models": [ours("claude-code::opus", 5, 0.1)] },
    ]));
    let world = world(source, Some(harness));
    let said = said(&world, "2026-12-26", "2026-12-28").await;
    assert_eq!(
        days(&said),
        [
            "26 claude::opus 1000, grok::grok-4.7 7, llamacpp::x.gguf 11",
            "27+ claude::opus 70, codex::gpt-5.5 90",
            "28+ claude::opus 5",
        ]
    );
    assert_eq!(said["models"]["input_tokens"], 1_000 + 7 + 11 + 70 + 90 + 5);
    assert_eq!(said["models"]["complete"], false);
    let source = &said["source"];
    assert_eq!(source["worker"], "other");
    assert_eq!(source["providers"], json!(["claude", "codex", "grok"]));
    // Of the day that it knows all of.
    assert_eq!(
        source["in_iii"],
        json!({ "providers": ["claude"], "tokens": 400, "of": 1_000 })
    );
    assert!(!said.to_string().contains("Ana"));

    let asked = world.asked.lock().unwrap();
    let to_source = asked.iter().find(|(id, _)| id == "other::usage::source");
    let days_only = json!({ "from": "2026-12-26", "to": "2026-12-28" });
    assert_eq!(to_source.unwrap().1, days_only);
}

#[tokio::test]
async fn what_is_not_known_is_said() {
    let day = |models: Value| json!([{ "day": "2026-12-26", "complete": true, "models": models }]);
    let one = "2026-12-26";
    // Nobody knows the price of a model.
    let source = known(day(json!([theirs("claude", "opus", 10, Value::Null)])));
    assert_eq!(
        days(&said(&world(source, None), one, one).await),
        ["26+ claude::opus 10"]
    );
    // One of iii's agents also goes past the source: at least the higher one.
    let mut source = known(day(json!([theirs("claude", "opus", 10, json!(1.0))])));
    source["covers"][0]["whole"] = json!(false);
    let more = harness(day(json!([ours("claude-code::opus", 25, 1.0)])));
    let part = said(&world(source.clone(), Some(more.clone())), one, one).await;
    assert_eq!(days(&part), ["26+ claude::opus 25"]);
    assert_eq!(
        (&part["source"]["fits"], &part["source"]["in_iii"]),
        (&json!(true), &Value::Null)
    );
    // It says that it saw them all, and iii has more: something is wrong.
    source["covers"][0]["whole"] = json!(true);
    let wrong = said(&world(source, Some(more)), one, one).await;
    assert_eq!(days(&wrong), ["26+ claude::opus 25"]);
    assert_eq!(
        (&wrong["source"]["fits"], &wrong["source"]["in_iii"]),
        (&json!(false), &Value::Null)
    );
}

#[tokio::test]
async fn without_a_source_or_with_two_nothing_is_taken() {
    let day = json!([]);
    let mut none = world(known(day.clone()), None);
    Arc::get_mut(&mut none).unwrap().functions.clear();
    let empty = said(&none, "2026-12-26", "2026-12-28").await;
    assert_eq!(
        empty,
        json!({ "sources": [], "source": null, "models": null })
    );

    let mut two = world(known(day), None);
    Arc::get_mut(&mut two)
        .unwrap()
        .functions
        .push("second::usage::source");
    let open = said(&two, "2026-12-26", "2026-12-28").await;
    assert_eq!(
        (&open["sources"], &open["source"]),
        (&json!(["other", "second"]), &Value::Null)
    );
    assert_eq!(two.asked.lock().unwrap().len(), 1, "neither was asked");
    let named = |source: &str| EverywhereRequest {
        source: Some(source.into()),
        ..EverywhereRequest::default()
    };
    let wire = Wire(two.clone());
    let picked = everywhere(&wire, &named("second"), NOON).await.unwrap();
    assert_eq!(picked.source.unwrap().worker, "second");
    assert!(everywhere(&wire, &named("harness::x"), NOON).await.is_err());
    let slip = serde_json::from_value(json!({ "form": "2026-12-01" })).unwrap();
    assert!(everywhere(&wire, &slip, NOON).await.is_err());
}

/// Prevents: more of somebody than their numbers on the page, or a sum that is
/// wrong because an answer was.
#[tokio::test]
async fn an_answer_of_another_form_is_refused_whole() {
    let row = theirs("claude", "opus", 10, json!(1.0));
    let day = |day: &str, models: Value| json!({ "day": day, "complete": true, "models": models });
    let good = day("2026-12-26", json!([row]));
    let with = |change: &dyn Fn(&mut Value)| {
        let mut answer = known(json!([good]));
        change(&mut answer);
        answer
    };
    for (what, answer) in [
        ("no answer", Value::Null),
        (
            "an account",
            with(&|a| a["days"][0]["models"][0]["account"] = json!("ana@example.com")),
        ),
        ("an hour", with(&|a| a["days"][0]["hour"] = json!(7))),
        ("a day twice", with(&|a| a["days"] = json!([good, good]))),
        (
            "a day nobody asked for",
            with(&|a| a["days"][0]["day"] = json!("2026-11-01")),
        ),
        (
            "a model twice",
            with(&|a| a["days"][0]["models"] = json!([row, row])),
        ),
        (
            "an agent twice",
            with(&|a| a["covers"][1]["agents"] = json!(["claude-code"])),
        ),
        (
            "a cost below nothing",
            with(&|a| a["days"][0]["models"][0]["cost_usd"] = json!(-1.0)),
        ),
        (
            "a number without end",
            with(&|a| a["days"][0]["models"][0]["input"] = json!(u64::MAX)),
        ),
        (
            "a time to come",
            with(&|a| a["until_ms"] = json!(NOON + DAY_MS)),
        ),
        (
            "a path as a provider",
            with(&|a| a["covers"][0]["provider"] = json!("/home/ana")),
        ),
        (
            "a name without end",
            with(&|a| a["title"] = json!("x".repeat(1_000))),
        ),
    ] {
        let said = said(&world(answer, None), "2026-12-26", "2026-12-28").await;
        assert!(
            said["models"].is_null() && said["source"].is_null(),
            "{what}"
        );
        let why = said["models_missing"].as_str().unwrap();
        assert!(
            why.starts_with("The worker `other` ") && !why.contains("ana"),
            "{what}: {why}"
        );
    }
    let fine = said(
        &world(known(json!([good])), Some(harness(json!([])))),
        "2026-12-26",
        "2026-12-26",
    )
    .await;
    assert_eq!(days(&fine), ["26 claude::opus 10"]);
}

/// Prevents: "all of it" while iii's own chats could not be asked for.
#[tokio::test]
async fn without_the_harness_it_is_at_least() {
    let row = theirs("claude", "opus", 10, json!(1.0));
    let day = json!([{ "day": "2026-12-26", "complete": true, "models": [row] }]);
    let mut old = harness(json!([]));
    old.as_object_mut().unwrap().remove("days");
    for (harness, why) in [(None, "isn't on this engine"), (Some(old), "too old")] {
        let world = world(known(day.clone()), harness);
        let said = said(&world, "2026-12-26", "2026-12-26").await;
        assert_eq!(days(&said), ["26+ claude::opus 10"]);
        let source = &said["source"];
        assert!(source["iii_missing"].as_str().unwrap().contains(why));
        assert_eq!(
            (&source["in_iii"], &source["iii_from"]),
            (&Value::Null, &Value::Null)
        );
    }
}

/// Prevents: a model that one agent ran for another provider counted under both.
#[tokio::test]
async fn a_model_counts_for_the_provider_that_has_it() {
    let (one, two) = ("2026-12-26", "2026-12-27");
    let day = |day: &str, models: Value| json!({ "day": day, "complete": true, "models": models });
    let row = |provider: &str, model: &str, input: u64| theirs(provider, model, input, json!(1.0));
    let source = known(json!([
        day(
            one,
            json!([
                row("claude", "opus", 100),
                row("codex", "GPT-5.5", 50),
                row("antigravity", "gemini-3", 30)
            ])
        ),
        // Two of them have this one: the agent's own provider wins.
        day(
            two,
            json!([row("claude", "opus", 100), row("antigravity", "opus", 5)])
        ),
    ]));
    let mine = |model: &str, input: u64| ours(&format!("claude-code::{model}"), input, 1.0);
    let harness = harness(json!([
        // More of the one than the source has, and one of a provider that is in no `covers`.
        day(
            one,
            json!([mine("opus", 40), mine("gpt-5.5", 70), mine("gemini-3", 20)])
        ),
        // And one that the source doesn't name.
        day(two, json!([mine("opus", 9), mine("new-one", 3)])),
    ]));
    let said = said(&world(source, Some(harness)), one, two).await;
    assert_eq!(
        days(&said),
        [
            "26+ antigravity::gemini-3 30, claude::opus 100, codex::gpt-5.5 70",
            "27 antigravity::opus 5, claude::opus 100",
        ]
    );
    let providers = json!(["antigravity", "claude", "codex"]);
    assert_eq!(said["source"]["providers"], providers);
}

/// Prevents: a day of which the source misses something, made up for by another
/// one on which more was used outside iii.
#[tokio::test]
async fn one_day_that_does_not_fit_is_said() {
    let day = |day: &str, row: Value| json!({ "day": day, "complete": true, "models": [row] });
    let (one, two) = ("2026-12-26", "2026-12-27");
    let row = |input: u64| theirs("claude", "opus", input, json!(1.0));
    let source = known(json!([day(one, row(100)), day(two, row(400))]));
    let mine = |input: u64| ours("claude-code::opus", input, 1.0);
    let harness = harness(json!([day(one, mine(200)), day(two, mine(100))]));
    let said = said(&world(source, Some(harness)), one, two).await;
    assert_eq!(days(&said), ["26+ claude::opus 200", "27 claude::opus 400"]);
    let source = &said["source"];
    assert_eq!(
        (&source["fits"], &source["in_iii"]),
        (&json!(false), &Value::Null)
    );
}

/// Prevents: a number that looks like all of a day, of which one of the two
/// knows only a part.
#[tokio::test]
async fn a_day_that_somebody_knows_in_part_is_at_least() {
    let row = |provider: &str, input: u64| theirs(provider, "m", input, json!(1.0));
    let day = |day: &str, complete: bool, models: Value| json!([{ "day": day, "complete": complete, "models": models }]);
    let (one, today) = ("2026-12-26", "2026-12-28");
    let ask = async |source: Value, iii: Value, on: &'static str| {
        days(&said(&world(source, Some(harness(iii))), on, on).await)
    };
    // The source looked at six this morning, and iii has more since.
    let mut early = known(day(today, true, json!([row("claude", 10)])));
    early["until_ms"] = json!(NOON - DAY_MS / 4);
    let more = day(today, true, json!([ours("claude-code::m", 12, 1.0)]));
    assert_eq!(
        ask(early.clone(), more.clone(), today).await,
        ["28+ claude::m 12"]
    );
    early["until_ms"] = json!(NOON - 60_000);
    let less = day(today, true, json!([ours("claude-code::m", 9, 1.0)]));
    assert_eq!(ask(early, less, today).await, ["28 claude::m 10"]);

    // iii misses something of the day. Only what the source counts explains it.
    let source = known(day(one, true, json!([row("claude", 10)])));
    let part = day(one, false, json!([]));
    assert_eq!(ask(source.clone(), part, one).await, ["26+ claude::m 10"]);
    let part = day(one, false, json!([ours("claude-code::m", 4, 0.0)]));
    assert_eq!(ask(source, part, one).await, ["26 claude::m 10"]);

    // Both have a `deepseek`, and nobody said whether it is the same work.
    let source = known(day(one, true, json!([row("deepseek", 10)])));
    let same = day(one, true, json!([ours("deepseek::m", 7, 1.0)]));
    assert_eq!(ask(source, same, one).await, ["26+ deepseek::m 10"]);
}
