//! How the call of a tick went, as the engine's traces have it.
//!
//! `cron::on-tick` answers at once: nothing here hears of its observers. But
//! a tick starts a trace, whose id is the run's, and the SDK of the worker
//! that was called records there the call it got, which names the observer it
//! was for, and what it answered. With `III_DISABLE_TRACE_PAYLOADS` it records
//! neither, but still how the call ended: that is this run's when the tick
//! made one call of the function and no other observer's could be it. This
//! only reads that. A run the engine says nothing of (it still works, nobody
//! was there, traces are off or were dropped) stays [`RunStatus::Sent`]: not
//! known, never "it passed".

use std::collections::HashMap;
use std::time::Duration;

use iii_activity::context::BAGGAGE_STARTED_FROM_REF;
use serde_json::{Value, json};

use crate::bus::{Bus, Outgoing};
use crate::log::{Run, RunStatus, cut};
use crate::on_tick::ON_TICK_FN;
use crate::schedules::HARNESS_DELIVER_FN;

pub const SPANS_FN: &str = "engine::traces::spans";
const TIMEOUT: Duration = Duration::from_secs(3);
/// Of all the runs asked about, the newest first.
const MAX_SPANS: usize = 1500;
/// Whose code made a span. The engine leaves the caller's in what a function
/// of the platform (`state::set`, `configuration::set`) runs.
const RAN_BY: &str = "iii.function.id";

/// What a tick's observer calls.
pub enum Calls<'a> {
    /// A function, by a worker's own observer.
    Function(&'a str),
    /// The harness, which calls this function for a chat.
    ForChat(&'a str),
    /// The harness, which notifies the chat: how its agent did is in the chat.
    WakesChat(Option<&'a str>),
}

/// Says of each of `runs`, ticks sent to `observer_id`, how it went. `twin`:
/// another observer of the same ticks calls the same function.
pub async fn tell(
    bus: &dyn Bus,
    observer_id: &str,
    calls: &Calls<'_>,
    twin: bool,
    runs: &mut [Run],
) {
    if let Calls::WakesChat(session_id) = calls {
        for run in runs.iter_mut() {
            run.session_id = session_id.map(str::to_string);
        }
    }
    let ids: Vec<&str> = runs.iter().map(|run| run.id.as_str()).collect();
    if ids.is_empty() {
        return;
    }
    // The engine's own spans too: the call of a platform's function goes through one.
    let ask = json!({
        "trace_ids": ids, "search_all_spans": true, "include_internal": true,
        "sort_order": "desc", "limit": MAX_SPANS,
    });
    let answer = match bus.call(Outgoing::new(SPANS_FN, ask, TIMEOUT)).await {
        Ok(answer) => answer,
        Err(error) => {
            tracing::debug!(%error, "the engine does not say how the ticks went");
            return;
        }
    };
    let called = match calls {
        Calls::Function(function_id) => function_id,
        Calls::ForChat(_) | Calls::WakesChat(_) => HARNESS_DELIVER_FN,
    };
    let mut traces: HashMap<&str, Vec<&Value>> = HashMap::new();
    for span in answer["spans"].as_array().into_iter().flatten() {
        if let Some(trace) = span["trace_id"].as_str() {
            traces.entry(trace).or_default().push(span);
        }
    }
    for run in runs {
        if let Some(trace) = traces.get(run.id.as_str())
            && let Some(call) = call_for(trace, called, observer_id, twin)
        {
            went(run, trace, call, calls);
        }
    }
}

/// The call of `called` a tick made for `observer_id`.
fn call_for<'a>(
    trace: &[&'a Value],
    called: &str,
    observer_id: &str,
    twin: bool,
) -> Option<&'a Value> {
    let named_by = |span: &Value| {
        let (input, _) = payload(span, "iii.invocation.input")?;
        input["observer_id"].as_str().map(str::to_string)
    };
    if let Some(call) =
        executed(trace, called).find(|span| named_by(span).as_deref() == Some(observer_id))
    {
        return Some(call);
    }
    let tick = executed(trace, ON_TICK_FN).next()?;
    if twin && !made_for(tick, observer_id) {
        return None;
    }
    let calls = under(trace, tick, called).into_iter();
    only(calls.filter(|span| named_by(span).is_none()))
}

/// Whether a tick was made on behalf of one schedule, and it is this one.
fn made_for(tick: &Value, observer_id: &str) -> bool {
    attribute(tick, BAGGAGE_STARTED_FROM_REF)
        .and_then(|activity| activity.strip_suffix(observer_id))
        .is_some_and(|before| before.ends_with(':'))
}

fn attribute<'a>(span: &'a Value, key: &str) -> Option<&'a str> {
    let mut all = span["attributes"].as_array().into_iter().flatten();
    all.find(|pair| pair[0] == key)?[1].as_str()
}

/// The spans of the workers that ran `function_id`.
fn executed<'a>(trace: &[&'a Value], function_id: &str) -> impl Iterator<Item = &'a Value> {
    let name = format!("execute {function_id}");
    trace
        .iter()
        .copied()
        .filter(move |span| span["name"] == name.as_str())
}

/// The calls of `function_id` that `caller` made itself: what the function
/// calls in its turn is not. The worker that ran it says how a call ended; of
/// one that the engine runs itself, or whose worker's span is not there, the
/// engine's own span does.
fn under<'a>(trace: &[&'a Value], caller: &Value, function_id: &str) -> Vec<&'a Value> {
    let through = format!("call {function_id}");
    let made = |span: &&Value| made_by(trace, span, caller, &through);
    let ran: Vec<_> = executed(trace, function_id).filter(made).collect();
    if !ran.is_empty() {
        return ran;
    }
    let calls = trace.iter().copied();
    calls
        .filter(|span| span["name"] == through.as_str())
        .filter(made)
        .collect()
}

/// Whether `span` is of a call that `caller` made itself: between the two
/// there is no other function, at most what the call went `through`.
fn made_by(trace: &[&Value], span: &Value, caller: &Value, through: &str) -> bool {
    let mut span = span;
    // At most once each: what a trace says of itself may go around.
    for _ in trace {
        let parent = &span["parent_span_id"];
        if *parent == caller["span_id"] {
            return true;
        }
        let Some(above) = trace.iter().find(|one| one["span_id"] == *parent) else {
            // The engine does not have it. A function of the platform still says for whom it ran,
            // and nobody else ran as the caller here.
            let runs = caller["name"].as_str().unwrap_or_default();
            let alone = trace.iter().filter(|one| one["name"] == runs).count() == 1;
            return alone
                && attribute(span, RAN_BY).is_some_and(|by| runs == format!("execute {by}"));
        };
        let name = above["name"].as_str().unwrap_or_default();
        if name.starts_with("execute ") || (name.starts_with("call ") && name != through) {
            return false;
        }
        span = above;
    }
    false
}

fn only<'a>(mut spans: impl Iterator<Item = &'a Value>) -> Option<&'a Value> {
    let first = spans.next()?;
    spans.next().is_none().then_some(first)
}

fn went(run: &mut Run, trace: &[&Value], call: &Value, calls: &Calls<'_>) {
    let answer = payload(call, "iii.invocation.output");
    if answer.is_none() && ended_well(call).is_none() {
        return;
    }
    let nanos = |key: &str| call[key].as_u64();
    run.took_ms = nanos("end_time_unix_nano")
        .zip(nanos("start_time_unix_nano"))
        .map(|(end, start)| end.saturating_sub(start) / 1_000_000);
    match answer {
        Some((output, ok)) => answered(run, &output, ok, calls),
        None => ended(run, trace, call, calls),
    }
}

/// By how the call ended, where its answer is kept out of the trace.
fn ended(run: &mut Run, trace: &[&Value], call: &Value, calls: &Calls<'_>) {
    let says = match calls {
        // The harness ends well whatever came of the call it made, which says it.
        Calls::ForChat(function_id) if ended_well(call) == Some(true) => {
            only(under(trace, call, function_id).into_iter())
        }
        _ => Some(call),
    };
    let Some(says) = says else { return };
    match ended_well(says) {
        Some(false) => {
            run.status = RunStatus::Failed;
            run.error = says["status_description"].as_str().map(cut);
        }
        Some(true) if !matches!(calls, Calls::WakesChat(_)) => run.status = RunStatus::Ok,
        _ => {}
    }
}

fn answered(run: &mut Run, output: &Value, ok: bool, calls: &Calls<'_>) {
    let said = |key: &str| output[key].as_str().map(cut);
    if !ok {
        run.status = RunStatus::Failed;
        run.error = said("error");
        return;
    }
    if let Calls::Function(_) = calls {
        run.status = RunStatus::Ok;
        return;
    }
    // The harness answers without an error whatever came of it, and says it.
    match output["delivered"].as_bool() {
        Some(true) if matches!(calls, Calls::ForChat(_)) => run.status = RunStatus::Ok,
        Some(false) => {
            run.error = said("note");
            run.status = match output["gate"].as_str() {
                Some("dispatch" | "store") => RunStatus::Failed,
                // A condition of the schedule, or its chat is gone: nothing was called.
                _ => RunStatus::Skipped,
            };
        }
        _ => {}
    }
}

/// `None` while a span does not say it.
fn ended_well(span: &Value) -> Option<bool> {
    match span["status"].as_str()? {
        "ok" => Some(true),
        "error" => Some(false),
        _ => None,
    }
}

/// The payload a span has under `event`, and whether it is of a call that
/// went well.
fn payload(span: &Value, event: &str) -> Option<(Value, bool)> {
    let event = span["events"]
        .as_array()?
        .iter()
        .find(|one| one["name"] == event)?;
    let attribute = |key: &str| {
        event["attributes"]
            .as_array()?
            .iter()
            .find(|pair| pair[0] == key)
            .map(|pair| &pair[1])
    };
    let text = attribute("iii.payload.json")?.as_str()?;
    let ok = attribute("iii.payload.ok").is_some_and(|ok| ok == "true" || ok == true);
    // One too long to keep whole does not parse; that it went well is known.
    Some((serde_json::from_str(text).unwrap_or(Value::Null), ok))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iii_sdk::errors::Error;

    struct Engine(Result<Value, ()>);

    impl Bus for Engine {
        fn call(&self, call: Outgoing) -> crate::bus::Answer<'_, Result<Value, Error>> {
            assert_eq!(call.function_id, SPANS_FN);
            let answer = self.0.clone().map_err(|()| Error::Timeout);
            Box::pin(std::future::ready(answer))
        }
        fn emit(&self, _: &'static str, _: Value) {}
        fn connected(&self) -> bool {
            true
        }
    }

    fn span(
        trace: &str,
        function_id: &str,
        observer: &str,
        output: Option<(Value, &str)>,
    ) -> Value {
        let mut events = vec![json!({ "name": "iii.invocation.input", "attributes": [
            ["iii.payload.json", json!({ "observer_id": observer, "function_id": "cron::on-tick" }).to_string()],
        ] })];
        if let Some((output, ok)) = output {
            events.push(json!({ "name": "iii.invocation.output", "attributes": [
                ["iii.payload.json", output.to_string()], ["iii.payload.ok", ok],
            ] }));
        }
        json!({
            "trace_id": trace, "name": format!("execute {function_id}"), "events": events,
            "start_time_unix_nano": 1_798_040_160_007_941_438_u64,
            "end_time_unix_nano": 1_798_040_161_508_905_348_u64,
        })
    }

    async fn told(engine: Result<Value, ()>, calls: Calls<'_>, ids: &[&str]) -> Vec<Run> {
        let run = |id: &&str| Run::new(id.to_string(), RunStatus::Sent, Some(1));
        let mut runs: Vec<Run> = ids.iter().map(run).collect();
        tell(&Engine(engine), "o1", &calls, false, &mut runs).await;
        runs
    }

    /// A span of a worker whose traces keep nothing of what calls got and
    /// answered.
    fn bare(trace: &str, id: &str, under: &str, function_id: &str, status: &str) -> Value {
        json!({
            "trace_id": trace, "span_id": id, "parent_span_id": under, "events": [],
            "name": format!("execute {function_id}"), "attributes": [], "status": status,
            "start_time_unix_nano": 1_000_000_000_u64, "end_time_unix_nano": 1_250_000_000_u64,
        })
    }

    fn tick(trace: &str) -> Value {
        bare(trace, "t", "", ON_TICK_FN, "ok")
    }

    #[tokio::test]
    async fn without_what_was_answered_a_run_ended_as_its_one_call_did() {
        let daily = |trace, id, under, status| bare(trace, id, under, "app::daily", status);
        let mut failed = daily("b", "1", "t", "error");
        failed["status_description"] = json!("no such table");
        let spans = json!({ "spans": [
            tick("a"), daily("a", "1", "t", "ok"), bare("a", "2", "t", "app::other", "error"),
            tick("b"), failed,
            // It still works, and what it calls in its turn is done; two were made;
            // nobody was there; it does not say how it ended; the tick is not known.
            tick("c"), daily("c", "2", "1", "ok"),
            tick("d"), daily("d", "1", "t", "ok"), daily("d", "2", "t", "ok"),
            tick("e"),
            tick("f"), daily("f", "1", "t", "unset"),
            daily("g", "1", "t", "ok"),
        ] });
        let ids = ["a", "b", "c", "d", "e", "f", "g"];
        let runs = told(Ok(spans), Calls::Function("app::daily"), &ids).await;
        assert_eq!(
            (runs[0].status, runs[0].took_ms),
            (RunStatus::Ok, Some(250))
        );
        assert_eq!(runs[1].status, RunStatus::Failed);
        assert_eq!(runs[1].error.as_deref(), Some("no such table"));
        for run in &runs[2..] {
            assert_eq!(
                (run.status, run.took_ms),
                (RunStatus::Sent, None),
                "{}",
                run.id
            );
        }
    }

    /// A span of `function_id`'s call as the engine and State write it, which
    /// ran for `by`: State's hangs from the engine's.
    fn platform(trace: &str, id: &str, under: &str, name: &str, by: &str) -> Value {
        let mut span = bare(trace, id, under, "", "ok");
        span["name"] = json!(name);
        span["attributes"] = json!([[RAN_BY, by]]);
        span
    }

    /// A chat's schedule that calls `state::set`, with its spans as the engine
    /// has them on a machine (D-185): the engine's own span between the
    /// harness's call and State's.
    fn backup(trace: &str) -> Vec<Value> {
        let deliver = HARNESS_DELIVER_FN;
        let mut delivered = bare(trace, "95e208db", "t", deliver, "ok");
        delivered["attributes"] = json!([[RAN_BY, deliver]]);
        vec![
            tick(trace),
            delivered,
            platform(trace, "a997717c", "95e208db", "call state::get", deliver),
            platform(trace, "a08444f0", "a997717c", "execute state::get", deliver),
            bare(trace, "695423d0", "95e208db", "approval::evaluate", "ok"),
            platform(trace, "2cc1121f", "95e208db", "call state::set", deliver),
            platform(trace, "b805947a", "2cc1121f", "execute state::set", deliver),
            bare(trace, "7b735987", "95e208db", "session::append", "ok"),
        ]
    }

    fn without(spans: Vec<Value>, id: &str) -> Vec<Value> {
        spans.into_iter().filter(|s| s["span_id"] != id).collect()
    }

    async fn backed_up(spans: Vec<Value>) -> (RunStatus, Option<String>) {
        let calls = Calls::ForChat("state::set");
        let mut runs = told(Ok(json!({ "spans": spans })), calls, &["a"]).await;
        (runs[0].status, runs[0].error.take())
    }

    #[tokio::test]
    async fn a_call_of_the_platforms_function_is_found_through_the_engines_span() {
        let (ok, sent) = ((RunStatus::Ok, None), (RunStatus::Sent, None));
        assert_eq!(backed_up(backup("a")).await, ok);
        let mut failed = backup("a");
        failed[6]["status"] = json!("error");
        failed[6]["status_description"] = json!("disk full");
        let why = Some("disk full".to_string());
        assert_eq!(backed_up(failed).await, (RunStatus::Failed, why));
        // The engine does not have its own span, or State's; or neither is there yet.
        assert_eq!(backed_up(without(backup("a"), "2cc1121f")).await, ok);
        assert_eq!(backed_up(without(backup("a"), "b805947a")).await, ok);
        let neither = without(without(backup("a"), "2cc1121f"), "b805947a");
        assert_eq!(backed_up(neither).await, sent);
    }

    /// Whatever else in the trace called the same function: another schedule's
    /// delivery, another function of this one, or the function itself.
    #[tokio::test]
    async fn a_call_that_is_not_the_schedules_own_is_never_taken_for_it() {
        let deliver = HARNESS_DELIVER_FN;
        let mine = || without(without(backup("a"), "2cc1121f"), "b805947a");
        for (what, others) in [
            (
                "a chat that observes State, delivered in its turn",
                vec![
                    bare("a", "o1", "95e208db", "state::on-changed", "ok"),
                    bare("a", "o2", "o1", deliver, "ok"),
                    platform("a", "o3", "o2", "call state::set", deliver),
                    platform("a", "o4", "o3", "execute state::set", deliver),
                ],
            ),
            (
                "the same, with no engine's span",
                vec![
                    bare("a", "o2", "gone", deliver, "ok"),
                    platform("a", "o4", "gone too", "execute state::set", deliver),
                ],
            ),
            (
                "another function it called",
                vec![
                    platform(
                        "a",
                        "o3",
                        "695423d0",
                        "call state::set",
                        "approval::evaluate",
                    ),
                    platform("a", "o4", "o3", "execute state::set", "approval::evaluate"),
                ],
            ),
            (
                "the same, with no engine's span",
                vec![platform(
                    "a",
                    "o4",
                    "gone",
                    "execute state::set",
                    "approval::evaluate",
                )],
            ),
            (
                "one that the engine runs",
                vec![
                    platform("a", "o1", "95e208db", "call iii::batch", deliver),
                    platform("a", "o4", "o1", "execute state::set", deliver),
                ],
            ),
            (
                "spans that go around",
                vec![
                    platform("a", "o1", "o2", "call state::set", deliver),
                    platform("a", "o2", "o1", "call state::set", deliver),
                ],
            ),
        ] {
            let spans = mine().into_iter().chain(others).collect();
            assert_eq!(backed_up(spans).await, (RunStatus::Sent, None), "{what}");
        }
        // The function still works, and what it called in its turn is done: itself, for one.
        let spans = json!({ "spans": [
            tick("a"), bare("a", "h", "t", deliver, "ok"),
            platform("a", "2", "1", "execute app::daily", "app::daily"),
        ] });
        let runs = told(Ok(spans), Calls::ForChat("app::daily"), &["a"]).await;
        assert_eq!(runs[0].status, RunStatus::Sent);
    }

    /// Two schedules of one expression call the same function, and one call of
    /// a tick is there: whose, only a run asked for by hand says.
    #[tokio::test]
    async fn a_call_that_may_be_anothers_says_nothing() {
        let mut by_hand = tick("b");
        by_hand["attributes"] = json!([[BAGGAGE_STARTED_FROM_REF, "default:cron:schedule:o1"]]);
        let daily = |trace| bare(trace, "1", "t", "app::daily", "ok");
        let spans = json!({ "spans": [tick("a"), daily("a"), by_hand, daily("b")] });
        let run = |id: &str| Run::new(id.to_string(), RunStatus::Sent, Some(1));
        let mut runs = [run("a"), run("b")];
        let calls = Calls::Function("app::daily");
        tell(&Engine(Ok(spans)), "o1", &calls, true, &mut runs).await;
        assert_eq!(
            [runs[0].status, runs[1].status],
            [RunStatus::Sent, RunStatus::Ok]
        );
    }

    #[tokio::test]
    async fn without_what_was_answered_a_chats_schedule_ended_as_the_harness_s_call_did() {
        let deliver = |trace, status| bare(trace, "h", "t", HARNESS_DELIVER_FN, status);
        let daily = |trace, status| bare(trace, "1", "h", "app::daily", status);
        let spans = json!({ "spans": [
            tick("a"), deliver("a", "ok"), daily("a", "ok"),
            tick("b"), deliver("b", "ok"), daily("b", "error"),
            // It called nothing; it failed itself.
            tick("c"), deliver("c", "ok"),
            tick("d"), deliver("d", "error"),
        ] });
        let ids = ["a", "b", "c", "d"];
        let runs = told(Ok(spans.clone()), Calls::ForChat("app::daily"), &ids).await;
        let statuses: Vec<_> = runs.iter().map(|run| run.status).collect();
        let (ok, failed, sent) = (RunStatus::Ok, RunStatus::Failed, RunStatus::Sent);
        assert_eq!(statuses, [ok, failed, sent, failed]);
        let runs = told(Ok(spans), Calls::WakesChat(Some("s1")), &ids).await;
        let statuses: Vec<_> = runs.iter().map(|run| run.status).collect();
        assert_eq!(statuses, [sent, sent, sent, failed]);
    }

    #[tokio::test]
    async fn a_run_passed_or_failed_only_when_the_engine_says_so_of_its_own_call() {
        let spans = json!({ "spans": [
            span("a", "app::daily", "o1", Some((json!({ "rows": 3 }), "true"))),
            span("b", "app::daily", "o1", Some((json!({ "error": "no such table" }), "false"))),
            // It still works; another schedule's call; another function's in the same trace.
            span("c", "app::daily", "o1", None),
            span("d", "app::daily", "o2", Some((json!({}), "true"))),
            span("e", "state::set", "o1", Some((json!({}), "true"))),
        ] });
        let runs = told(
            Ok(spans),
            Calls::Function("app::daily"),
            &["a", "b", "c", "d", "e", "f"],
        )
        .await;
        assert_eq!(
            (runs[0].status, runs[0].took_ms),
            (RunStatus::Ok, Some(1500))
        );
        assert_eq!(runs[1].status, RunStatus::Failed);
        assert_eq!(runs[1].error.as_deref(), Some("no such table"));
        for run in &runs[2..] {
            assert_eq!(run.status, RunStatus::Sent, "{}", run.id);
        }
        // An engine without traces, or that does not answer.
        let runs = told(Err(()), Calls::Function("app::daily"), &["a"]).await;
        assert_eq!(runs[0].status, RunStatus::Sent);
    }

    /// The harness answers its delivery without an error even when the
    /// function it called failed.
    #[tokio::test]
    async fn a_chats_schedule_says_what_the_harness_said_of_it() {
        let says = |trace, output| span(trace, HARNESS_DELIVER_FN, "o1", Some((output, "true")));
        let spans = json!({ "spans": [
            says("a", json!({ "delivered": true })),
            says("b", json!({ "delivered": false, "gate": "dispatch", "note": "disk full" })),
            says("c", json!({ "delivered": false, "gate": "deleting", "note": "owner session is being deleted" })),
        ] });
        let ids = ["a", "b", "c"];
        let runs = told(Ok(spans.clone()), Calls::ForChat("app::daily"), &ids).await;
        let statuses: Vec<_> = runs.iter().map(|run| run.status).collect();
        assert_eq!(
            statuses,
            [RunStatus::Ok, RunStatus::Failed, RunStatus::Skipped]
        );
        assert_eq!(runs[1].error.as_deref(), Some("disk full"));
        // Notified, the agent may still fail: only its chat says how it did.
        let runs = told(Ok(spans), Calls::WakesChat(Some("s1")), &ids).await;
        assert_eq!(
            (runs[0].status, runs[1].status),
            (RunStatus::Sent, RunStatus::Failed)
        );
        assert_eq!(runs[0].session_id.as_deref(), Some("s1"));
    }
}
