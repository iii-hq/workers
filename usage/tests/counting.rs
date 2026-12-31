//! The worker over an engine and a State in memory, each step of which can be
//! cut.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use iii_sdk::errors::Error;
use iii_usage::days::DAY_MS;
use iii_usage::engine::{Answer, Engine};
use iii_usage::export::{ExportRequest, export};
use iii_usage::functions::{ForgetRequest, Forgotten, forget};
use iii_usage::keeper::{KEPT_DAYS, Keeper};
use iii_usage::report::{Report, ReportRequest, report};
use serde_json::{Value, json};

const MIN: i64 = 60_000;
/// 2026-12-28, noon.
const NOON: i64 = 20_815 * DAY_MS + DAY_MS / 2;
/// The midnight after it.
const NIGHT: i64 = NOON + DAY_MS / 2;

#[derive(Clone, Default)]
struct World {
    calls: BTreeMap<String, u64>,
    /// When the engine did, ms since epoch.
    started: i64,
    /// The scopes that are the worker's.
    claimed: BTreeSet<String>,
    rows: BTreeMap<(String, String), Value>,
    /// What of it is on disk.
    saved: BTreeMap<(String, String), Value>,
    /// The harness's answer.
    harness: Option<Value>,
    /// The writes until one is in memory, and fails before it is on disk.
    lost_write: Option<usize>,
    no_metrics: bool,
    /// The engine names none of its own workers.
    no_start: bool,
}

fn refused(code: &str) -> Error {
    Error::Remote {
        code: code.into(),
        message: "no".into(),
        stacktrace: None,
    }
}

impl World {
    fn answer(&mut self, function_id: &str, payload: &Value) -> Result<Value, Error> {
        let text = |key: &str| payload[key].as_str().unwrap_or_default().to_string();
        let at = (text("scope"), text("key"));
        if function_id.starts_with("usage::state::") && !self.claimed.contains(&at.0) {
            return Err(refused("function_not_found"));
        }
        match function_id {
            "engine::metrics::list" if self.no_metrics => Err(refused("TIMEOUT")),
            "engine::metrics::list" => Ok(json!({ "engine_metrics": { "invocations": {
                "total": 1, "by_function": self.calls,
            } }, "sdk_metrics": [] })),
            "engine::workers::list" if self.no_start => Ok(json!({ "workers": [
                { "name": "state", "runtime": "rust", "connected_at_ms": 1 },
            ] })),
            "engine::workers::list" => Ok(json!({ "workers": [
                { "name": "state", "runtime": "rust", "connected_at_ms": 1 },
                { "name": "b", "runtime": "engine", "connected_at_ms": self.started + 5 },
                { "name": "a", "runtime": "engine", "connected_at_ms": self.started },
            ] })),
            "state::claim-namespace" => {
                assert_eq!(payload["functions_prefix"], "usage");
                let scopes = payload["scopes"].as_array().unwrap().iter();
                self.claimed = scopes.map(|scope| scope.as_str().unwrap().into()).collect();
                Ok(json!({ "claimed": true }))
            }
            "usage::state::get" => Ok(self.rows.get(&at).cloned().unwrap_or_default()),
            "usage::state::compare-and-set" => {
                assert_eq!(payload["durable"], true);
                let stored = self.rows.get(&at).cloned().unwrap_or_default();
                if stored != payload["expected"] {
                    return Ok(json!({ "swapped": false, "current": stored }));
                }
                let scope = at.0.clone();
                match &payload["value"] {
                    Value::Null => self.rows.remove(&at),
                    value => self.rows.insert(at, value.clone()),
                };
                self.lost_write = self.lost_write.and_then(|left| left.checked_sub(1));
                if self.lost_write == Some(0) {
                    return Err(refused("FLUSH_ERROR"));
                }
                // State saves a scope at a time.
                self.saved.retain(|(of, _), _| *of != scope);
                let rows = self.rows.iter().filter(|((of, _), _)| *of == scope);
                self.saved
                    .extend(rows.map(|(at, row)| (at.clone(), row.clone())));
                Ok(json!({ "swapped": true, "durable": true }))
            }
            "harness::metrics::usage" => {
                fits_the_harness("request_schema", payload);
                let answer = self.harness.clone();
                answer.ok_or_else(|| refused("function_not_found"))
            }
            other => panic!("nobody has {other}"),
        }
    }
}

/// The worker's way to the world.
struct Wire(Arc<Mutex<World>>);

impl Engine for Wire {
    fn call(&self, function_id: &str, payload: Value) -> Answer<'_> {
        let answer = self.0.lock().unwrap().answer(function_id, &payload);
        Box::pin(async move { answer })
    }
}

/// The harness's golden schemas are made of the types it takes and answers
/// with, and its own tests hold them together.
fn fits_the_harness(schema: &str, value: &Value) {
    let golden = include_str!("../../harness/tests/golden/schemas/harness.metrics.usage.json");
    let golden: Value = serde_json::from_str(golden).unwrap();
    let compiled = jsonschema::JSONSchema::compile(&golden[schema]).unwrap();
    if let Err(errors) = compiled.validate(value) {
        let errors: Vec<_> = errors.map(|e| format!("{} {e}", e.instance_path)).collect();
        panic!("not the harness's {schema}: {errors:#?}");
    }
    // A field it doesn't know, it ignores: a wrong name would go unnoticed.
    if schema == "request_schema" {
        for field in ["from_ms", "to_ms"] {
            assert!(golden[schema]["properties"][field].is_object(), "{field}");
            assert!(value[field].is_i64(), "{field}");
        }
    }
}

/// `answer`, if the harness could give it.
fn from_the_harness(answer: Value) -> Value {
    fits_the_harness("response_schema", &answer);
    answer
}

/// What starts again after a write that failed.
#[derive(Debug, Clone, Copy)]
enum After {
    Nothing,
    Worker,
    State,
}

/// A worker, and the world it is in.
struct Usage {
    world: Arc<Mutex<World>>,
    keeper: Arc<Keeper>,
}

impl Usage {
    fn new() -> Self {
        let world = Arc::default();
        let keeper = Keeper::new(Arc::new(Wire(Arc::clone(&world))));
        Self { world, keeper }
    }

    fn start_again(&mut self) {
        self.keeper = Keeper::new(Arc::new(Wire(self.world.clone())));
    }

    fn world(&self, change: impl FnOnce(&mut World)) {
        change(&mut self.world.lock().unwrap());
    }

    fn called(&self, function: &str, times: u64) {
        self.world(|world| *world.calls.entry(function.into()).or_default() += times);
    }

    async fn read(&self, now: i64) {
        self.keeper.read(now).await.unwrap();
    }

    /// As the worker reads: once more after a failure.
    async fn read_again(&mut self, now: i64, after: After) {
        while self.keeper.read(now).await.is_err() {
            match after {
                After::Nothing => {}
                After::Worker => self.start_again(),
                // It knows what was on disk.
                After::State => self.world(|world| world.rows = world.saved.clone()),
            }
        }
    }

    async fn ask(&self, from: Option<&str>, to: Option<&str>, now: i64) -> Result<Report, Error> {
        let asked = ReportRequest {
            from: from.map(str::to_string),
            to: to.map(str::to_string),
            ..ReportRequest::default()
        };
        report(&Wire(self.world.clone()), &self.keeper, &asked, now).await
    }

    async fn report(&self, now: i64) -> Report {
        self.ask(None, None, now).await.unwrap()
    }

    /// The days of a report, each as its calls, with a `+` for "at least".
    async fn days(&self, now: i64) -> Vec<String> {
        let days = self.report(now).await.calls.days;
        let days = days.iter().map(|day| {
            let more = if day.complete { "" } else { "+" };
            format!("{} {}{more}", &day.day[5..], day.calls)
        });
        days.collect()
    }

    async fn forget(&self, from: &str, to: &str, now: i64) -> Result<Forgotten, Error> {
        let given = |text: &str| (!text.is_empty()).then(|| text.to_string());
        let asked = ForgetRequest {
            from: given(from),
            to: given(to),
            all: from.is_empty() && to.is_empty(),
            ..ForgetRequest::default()
        };
        forget(&self.keeper, &asked, now).await
    }
}

fn code<T>(answer: Result<T, Error>) -> String {
    match answer {
        Err(Error::Remote { code, .. }) => code,
        _ => panic!("not refused"),
    }
}

#[tokio::test]
async fn calls_are_counted_by_day_function_and_group() {
    let usage = Usage::new();
    usage.called("home::look", 9);
    usage.read(NOON).await;
    usage.called("home::look", 2);
    usage.called("home::apply", 1);
    usage.read(NIGHT - 4 * MIN).await;
    usage.read(NIGHT + 1).await;
    usage.called("queue::publish", 5);
    usage.read(NIGHT + 5 * MIN).await;
    usage.called("queue::publish", 1);

    // A report reads what came since.
    let now = NIGHT + 6 * MIN;
    assert_eq!(usage.days(now).await, ["12-28 3+", "12-29 6"]);
    let said = usage.report(now).await;
    assert_eq!((&*said.from, &*said.to), ("2026-11-30", "2026-12-29"));
    assert_eq!(said.calls.total, 9);
    assert!(!said.calls.complete, "most of the days were not counted");
    assert_eq!(
        json!(said.calls.groups),
        json!([{ "group": "queue", "calls": 6 }, { "group": "home", "calls": 3 }])
    );
    let looked = json!({ "function": "home::look", "calls": 2 });
    assert_eq!(json!(said.calls.functions)[1], looked);

    let days_to_come = usage.ask(Some("2026-12-29"), Some("2027-05-01"), now);
    let today = days_to_come.await.unwrap();
    assert!(today.calls.complete);
    assert_eq!(today.to, "2026-12-29", "the days to come are left out");
}

/// Prevents: a call counted twice or a wrong `complete`, whichever write's
/// answer is lost, whether the worker goes on or starts again.
#[tokio::test]
async fn a_lost_answer_changes_nothing() {
    // The day ends as it should, or is not read around its end.
    for (last, first) in [(-1, 1), (-30, 10)] {
        let mut without = None;
        for cut in 0..=9 {
            for after in [After::Nothing, After::Worker, After::State] {
                let mut usage = Usage::new();
                usage.read(NOON - DAY_MS).await;
                for (at, calls) in [
                    (NOON - DAY_MS / 2 - MIN, 1),
                    (NOON - DAY_MS / 2 + MIN, 10),
                    (NIGHT + last * MIN, 100),
                    (NIGHT + first * MIN, 1_000),
                    (NIGHT + (first + 1) * MIN, 10_000),
                ] {
                    if at == NIGHT + last * MIN {
                        usage.world(|world| world.lost_write = (cut > 0).then_some(cut));
                    }
                    usage.called("a::b", calls);
                    usage.read_again(at, after).await;
                }
                // A report whose own reading loses its answer says "at least",
                // and the one after it is right.
                let now = NIGHT + (first + 2) * MIN;
                if usage
                    .world
                    .lock()
                    .unwrap()
                    .lost_write
                    .is_some_and(|left| left == 1)
                {
                    assert!(usage.days(now).await[2].ends_with('+'));
                }
                usage.world(|world| world.lost_write = None);
                let days = usage.days(now).await;
                usage.world(|world| assert_eq!(world.saved, world.rows, "cut {cut}: not on disk"));
                let without = without.get_or_insert_with(|| days.clone());
                assert_eq!(&days, without, "cut {cut}, then {after:?}");
            }
        }
        let days = without.unwrap();
        let known = ["12-27 1+", "12-28 110", "12-29 11000"];
        let unknown = ["12-27 1+", "12-28 110+", "12-29 10000+"];
        assert_eq!(days, if first == 1 { known } else { unknown });
    }
}

#[tokio::test]
async fn a_restart_of_the_engine_is_said() {
    let usage = Usage::new();
    usage.called("a::b", 1);
    usage.read(NOON - DAY_MS).await;
    usage.read(NOON - DAY_MS / 2 - MIN).await;
    usage.read(NOON - DAY_MS / 2 + 2 * MIN).await;
    usage.called("a::b", 4);
    assert_eq!(usage.days(NOON).await, ["12-27 0+", "12-28 4"]);
    // It is past the 5 calls of before when it is read again.
    usage.world(|world| {
        world.started = NOON + MIN;
        world.calls = BTreeMap::from([("a::b".into(), 7)]);
    });
    assert_eq!(usage.days(NOON + 2 * MIN).await, ["12-27 0+", "12-28 6+"]);
}

/// Prevents: a restart that goes unnoticed, and a day that says it is complete.
#[tokio::test]
async fn without_the_engines_start_nothing_is_counted_as_complete() {
    let usage = Usage::new();
    usage.read(NIGHT - MIN).await;
    usage.read(NIGHT + MIN).await;
    usage.world(|world| world.no_start = true);
    usage.called("a::b", 3);
    assert_eq!(
        code(usage.keeper.read(NIGHT + 2 * MIN).await),
        "USAGE_FAILED"
    );
    assert_eq!(usage.days(NIGHT + 2 * MIN).await, ["12-28 0+", "12-29 0+"]);
    usage.world(|world| world.no_start = false);
    assert_eq!(usage.days(NIGHT + 3 * MIN).await, ["12-28 0+", "12-29 3"]);
}

#[tokio::test]
async fn a_day_that_is_not_read_says_at_least() {
    let usage = Usage::new();
    usage.read(NIGHT - MIN).await;
    usage.read(NIGHT + MIN).await;
    usage.world(|world| world.no_metrics = true);
    assert_eq!(usage.days(NIGHT + 5 * MIN).await, ["12-28 0+", "12-29 0+"]);
    assert_eq!(usage.days(NIGHT + 30 * MIN).await, ["12-28 0+", "12-29 0+"]);
    let tomorrow = NIGHT + DAY_MS + MIN;
    assert_eq!(usage.days(tomorrow).await, ["12-28 0+", "12-29 0+"]);
}

#[tokio::test]
async fn what_is_of_one_tab_is_not_kept() {
    let usage = Usage::new();
    usage.read(NOON).await;
    usage.called("ui::on::qwertyui::console-mjq2vxab-asdfghjk", 1);
    usage.called("ui::on::console-77b03f2a-9c1e-4c55-9a51-0f6a2b1c9d10", 2);
    let said = usage.report(NOON + MIN).await;
    let both = json!([{ "function": "ui::*", "calls": 3 }]);
    assert_eq!(json!(said.calls.functions), both);
    let rows = format!("{:?}", usage.world.lock().unwrap().rows);
    assert!(!rows.contains("console"), "{rows}");
}

#[tokio::test]
async fn what_is_thrown_away_stays_away_and_counting_goes_on() {
    let mut usage = Usage::new();
    for day in [2, 1, 0] {
        usage.called("a::b", 5);
        usage.read(NOON - day * DAY_MS).await;
    }
    for (from, to) in [
        ("2026-12-01", ""),
        ("yesterday", "2026-12-28"),
        ("2026-12-28", "2026-12-27"),
    ] {
        assert_eq!(
            code(usage.forget(from, to, NOON).await),
            "USAGE_BAD_REQUEST"
        );
    }
    let one = usage.forget("2026-12-27", "2026-12-27", NOON).await;
    assert_eq!(one.unwrap().days, 1);
    assert_eq!(usage.days(NOON).await.len(), 2);
    // Also what was called since the last reading.
    usage.called("a::secret", 5);
    assert_eq!(usage.forget("", "", NOON + MIN).await.unwrap().days, 2);
    assert_eq!(usage.days(NOON + MIN).await, ["12-28 0+"]);
    usage.called("a::b", 2);
    usage.start_again();
    assert_eq!(usage.days(NOON + 2 * MIN).await, ["12-28 2+"]);
    assert_eq!(usage.world.lock().unwrap().rows.len(), 1);
}

/// Prevents: the day that just ended coming back after it was thrown away, or
/// going with another one.
#[tokio::test]
async fn the_day_that_just_ended_goes_only_when_it_is_asked_for() {
    for (thrown, left) in [
        ("2026-12-28", ["12-27 0+", "12-29 0+"]),
        ("2026-12-27", ["12-28 5+", "12-29 0+"]),
    ] {
        let mut usage = Usage::new();
        usage.read(NOON - DAY_MS).await;
        usage.read(NOON).await;
        usage.called("a::b", 5);
        usage.read(NOON + MIN).await;
        // The 28th ends with the reading that throwing away begins with.
        let now = NIGHT + DAY_MS / 2;
        assert_eq!(usage.forget(thrown, thrown, now).await.unwrap().days, 1);
        usage.world(|world| world.rows = world.saved.clone());
        usage.start_again();
        assert_eq!(usage.days(now + MIN).await, left, "without {thrown}");
        assert_eq!(usage.days(now + 2 * MIN).await, left, "without {thrown}");
    }
}

/// Prevents: a slip in a field's name that throws away or shows something else.
#[tokio::test]
async fn a_field_that_does_not_exist_is_refused() {
    let usage = Usage::new();
    usage.read(NOON).await;
    let slip = json!({ "all": true, "form": "2026-12-01" });
    let slip = serde_json::from_value(slip).unwrap();
    assert_eq!(
        code(forget(&usage.keeper, &slip, NOON).await),
        "USAGE_BAD_REQUEST"
    );
    let slip = serde_json::from_value(json!({ "form": "2026-12-01" })).unwrap();
    let wire = Wire(usage.world.clone());
    assert_eq!(
        code(report(&wire, &usage.keeper, &slip, NOON).await),
        "USAGE_BAD_REQUEST"
    );
    let slip = serde_json::from_value(json!({ "week": 12 })).unwrap();
    assert_eq!(code(export(&wire, &slip, NOON).await), "USAGE_BAD_REQUEST");
    // The engine says who calls.
    let engines = json!({ "all": true, "_caller_worker_id": "w" });
    let engines = serde_json::from_value(engines).unwrap();
    let forgotten = forget(&usage.keeper, &engines, NOON).await;
    assert_eq!(forgotten.unwrap().days, 1);
}

/// Prevents: calls counted twice or lost when a clock goes back to a day before
/// and a write fails, whoever starts again after it.
#[tokio::test]
async fn a_clock_that_goes_back_and_a_lost_write_change_nothing() {
    let mut without = None;
    for cut in 0..=14 {
        for after in [After::Nothing, After::Worker, After::State] {
            let mut usage = Usage::new();
            usage.read(NOON).await;
            usage.read(NIGHT - 2 * MIN).await;
            usage.world(|world| world.lost_write = (cut > 0).then_some(cut));
            // Over midnight and back, twice.
            for (minute, calls) in [(1, 10), (-2, 100), (1, 1_000), (-1, 10_000), (2, 100_000)] {
                usage.called("a::b", calls);
                usage.read_again(NIGHT + minute * MIN, after).await;
            }
            usage.world(|world| world.lost_write = None);
            let days = usage.days(NIGHT + 3 * MIN).await;
            usage.world(|world| assert_eq!(world.saved, world.rows, "cut {cut}: not on disk"));
            let without = without.get_or_insert_with(|| days.clone());
            assert_eq!(&days, without, "cut {cut}, then {after:?}");
        }
    }
    // What was called while the clock went back is of no day.
    assert_eq!(without.unwrap(), ["12-28 1010+", "12-29 100000+"]);
}

/// Prevents: a clock that is wrong once taking away what was kept.
#[tokio::test]
async fn the_oldest_days_go_and_a_wrong_clock_takes_no_more() {
    let usage = Usage::new();
    let days = KEPT_DAYS as i64;
    for day in 0..=days {
        usage.read(NOON + day * DAY_MS).await;
    }
    let kept = || usage.world.lock().unwrap().rows.len();
    assert_eq!(kept(), KEPT_DAYS);
    usage.read(NOON + 9 * days * DAY_MS).await;
    usage.read(NOON + (days + 1) * DAY_MS).await;
    assert_eq!(kept(), KEPT_DAYS);
    let said = usage.report(NOON + (days + 1) * DAY_MS).await;
    assert_eq!(said.calls.days.len(), 30);
}

/// Prevents: the oldest day going when the clock goes back to it and the write
/// of the open one is lost.
#[tokio::test]
async fn a_clock_that_goes_back_to_the_oldest_day_keeps_it() {
    let full = Usage::new();
    full.read(NOON).await;
    full.called("a::b", 5);
    full.read(NOON + MIN).await;
    for day in 1..KEPT_DAYS as i64 {
        full.read(NOON + day * DAY_MS).await;
    }
    for cut in 0..=5 {
        for after in [After::Nothing, After::Worker, After::State] {
            let mut usage = Usage::new();
            let world = full.world.lock().unwrap().clone();
            usage.world(|its| *its = world);
            usage.world(|world| world.lost_write = (cut > 0).then_some(cut));
            usage.read_again(NOON + 2 * MIN, after).await;
            usage.world(|world| world.lost_write = None);
            let days = usage.days(NOON + 3 * MIN).await;
            assert_eq!(days, ["12-28 5+"], "cut {cut}, then {after:?}");
        }
    }
}

/// Prevents: one day counted as two when it is thrown away.
#[tokio::test]
async fn a_day_the_clock_went_back_to_is_one_day() {
    let usage = Usage::new();
    usage.read(NIGHT - 2 * MIN).await;
    usage.read(NIGHT + MIN).await;
    usage.read(NIGHT - MIN).await;
    let one = usage.forget("2026-12-28", "2026-12-28", NIGHT - MIN).await;
    assert_eq!(one.unwrap().days, 1);
}

#[tokio::test]
async fn the_models_come_from_the_harness_without_its_chats() {
    let usage = Usage::new();
    let said = usage.report(NOON).await;
    assert!(said.models.is_none());
    assert!(
        said.models_missing
            .unwrap()
            .contains("isn't on this engine")
    );

    let used = |cost: f64| {
        json!({ "turns": 1, "input_tokens": 2, "output_tokens": 3, "cache_read_tokens": 4,
            "cache_write_tokens": 5, "cost_usd": cost })
    };
    let with = |cost: f64, more: Value| {
        let mut row = used(cost);
        row.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        row
    };
    let model = |name: &str, cost: f64| with(cost, json!({ "model": name }));
    let answer = from_the_harness(json!({
        "from_ms": 0, "to_ms": 1, "complete": false, "totals": used(3.0),
        "providers": [
            with(1.0, json!({ "provider": "a", "models": [model("a::/home/Ana/x.gguf", 1.0)] })),
            with(2.0, json!({ "provider": "b", "models": [model("b::y", 2.0)] })),
        ],
        "conversations": [with(3.0, json!({
            "session_id": "s_1", "title": "Ana's plans", "project_id": "prj_1",
            "subagents": { "count": 0, "cost_usd": 0.0 },
        }))],
        "conversations_truncated": 0,
        "side_chats": { "count": 0, "cost_usd": 0.0 },
        "projects": [{ "project_id": "prj_1", "name": "Ana's", "conversations": 1, "cost_usd": 3.0 }],
    }));
    usage.world(|world| world.harness = Some(answer));
    let said = json!(usage.report(NOON).await);
    assert_eq!(said["models"]["cost_usd"], 3.0);
    assert_eq!(said["models"]["complete"], false);
    let shown = json!([model("b::y", 2.0), model("a::x.gguf", 1.0)]);
    assert_eq!(said["models"]["by_model"], shown);
    assert!(!said.to_string().contains("Ana"));
    assert!(!said.to_string().contains("s_1"));
    assert!(!said.to_string().contains("prj_1"));
}

#[tokio::test]
async fn a_window_that_makes_no_sense_is_refused() {
    let usage = Usage::new();
    for (from, to) in [
        ("2026-12-28", "2026-12-01"),
        ("2027-01-01", "2027-01-02"),
        ("2025-12-01", "2026-12-28"),
        ("28.12.2026", "2026-12-28"),
    ] {
        let asked = usage.ask(Some(from), Some(to), NOON).await;
        assert_eq!(code(asked), "USAGE_BAD_REQUEST", "{from} to {to}");
    }
}

#[tokio::test]
async fn the_models_by_day_come_when_asked_for() {
    let usage = Usage::new();
    let used = json!({ "turns": 1, "input_tokens": 2, "output_tokens": 3, "cache_read_tokens": 4,
        "cache_write_tokens": 5, "cost_usd": 1.0 });
    let mut model = used.clone();
    model["model"] = json!("a::/home/Ana/x.gguf");
    let mut answer = json!({ "complete": true, "totals": used, "providers": [] });
    let asked = ReportRequest {
        by_day: true,
        ..ReportRequest::default()
    };
    let ask = async || {
        let said = report(&Wire(usage.world.clone()), &usage.keeper, &asked, NOON).await;
        json!(said.unwrap().models)
    };
    // A harness that is too old for it.
    usage.world(|world| world.harness = Some(answer.clone()));
    assert!(ask().await.get("days").is_none());

    answer["days"] = json!([
        { "day": "2026-12-27", "complete": true, "models": [] },
        { "day": "2026-12-28", "complete": false, "models": [model] },
    ]);
    usage.world(|world| world.harness = Some(answer));
    let days = &ask().await["days"];
    assert_eq!(
        days[0],
        json!({ "day": "2026-12-27", "complete": true, "by_model": [] })
    );
    assert_eq!(days[1]["complete"], false);
    assert_eq!(days[1]["by_model"][0]["model"], "a::x.gguf");
}

/// The export says what an estimate needs, and nothing that says more of
/// somebody.
#[tokio::test]
async fn an_export_has_weeks_and_names_from_our_lists() {
    let usage = Usage::new();
    let ask = async |by_day: bool| {
        let asked = ExportRequest {
            weeks: Some(2),
            by_day,
            ..ExportRequest::default()
        };
        export(&Wire(usage.world.clone()), &asked, NOON).await
    };
    assert_eq!(code(ask(false).await), "USAGE_UNAVAILABLE");
    let model = |name: &str, tokens: u64, cost: f64| {
        json!({ "model": name, "turns": 3, "input_tokens": tokens, "output_tokens": 400,
            "cache_read_tokens": 0, "cache_write_tokens": 0, "cost_usd": cost })
    };
    let total = model("", 0, 0.0);
    let mut answer = json!({ "complete": false, "totals": total, "providers": [] });
    usage.world(|world| world.harness = Some(answer.clone()));
    assert_eq!(
        code(ask(false).await),
        "USAGE_UNAVAILABLE",
        "an older harness"
    );

    let day = |day: i64| json!({ "day": format!("2026-12-{day}"), "complete": true, "models": [] });
    let mut days: Vec<_> = (16..=27).map(day).collect();
    // The 22nd and the 23rd.
    days[6]["models"] = json!([
        model("anthropic::claude-opus-5-6", 12_345, 1.004),
        model("llamacpp::/home/Ana/plans.gguf", 700, 0.0),
        model("ana-gateway::gpt-99-secret", 800, 0.1),
    ]);
    days[7]["models"] = json!([
        model("anthropic::anthropic/Claude-Opus-5-6-high", 50_000, 2.0),
        model("llamacpp::ana.gguf", 900, 0.0),
    ]);
    answer["days"] = json!(days);
    usage.world(|world| world.harness = Some(answer));

    let said = json!(ask(false).await.unwrap());
    let row = |provider: &str, model: &str, input: u64, output: u64, cost: f64| {
        json!({ "provider": provider, "model": model, "input": input, "cached_input": 0,
            "cache_write": 0, "output": output, "cost_usd": cost })
    };
    assert_eq!(said["format"], "iii-usage/1");
    let weeks = said["weeks"].as_array().unwrap();
    assert_eq!(weeks.len(), 2);
    assert_eq!(weeks[0]["week"], "2026-W51");
    let began = "the harness began on its third day";
    assert_eq!(weeks[0]["complete"], false, "{began}");
    assert_eq!(weeks[0]["days_counted"], 5);
    assert_eq!(weeks[0]["by_model"], json!([]));
    assert_eq!(weeks[1]["week"], "2026-W52");
    assert_eq!(weeks[1]["complete"], true);
    assert_eq!(weeks[1]["days_counted"], 7);
    assert_eq!(
        weeks[1]["by_model"],
        json!([
            row("anthropic", "claude-opus-5-6", 62_000, 1_000, 3.0),
            row("llamacpp", "other model", 2_000, 1_000, 0.0),
            row("other", "other model", 1_000, 0, 0.1),
        ])
    );
    let busiest = json!({ "input": 51_000, "cached_input": 0, "cache_write": 0, "output": 1_000,
        "cost_usd": 2.0 });
    assert_eq!(weeks[1]["busiest_day"], busiest);
    // Nothing says when somebody worked, whose it is, or what they called a
    // thing.
    let text = said.to_string();
    for word in [
        "Ana", "ana", "secret", "gguf", "home", "12-22", "12-23", "turns", "calls",
    ] {
        assert!(!text.contains(word), "{word}: {text}");
    }
    let whose = "The sums of everybody who uses this engine.";
    assert_eq!(said["notes"][0], whose);

    let said = json!(ask(true).await.unwrap());
    let days = said["weeks"][1]["days"].as_array().unwrap();
    assert_eq!(days.len(), 7);
    assert_eq!(days[1]["day"], "2026-12-22");
    let first = row("anthropic", "claude-opus-5-6", 12_000, 0, 1.0);
    assert_eq!(days[1]["by_model"][0], first);
}
