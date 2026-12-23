//! How the call of a tick went, as the engine's traces have it.
//!
//! `cron::on-tick` answers at once: nothing here hears of its observers. But
//! a tick starts a trace, whose id is the run's, and the SDK of the worker
//! that was called records there the call it got, which names the observer it
//! was for, and what it answered. This only reads that. A run the engine says
//! nothing of (it still works, nobody was there, traces are off or were
//! dropped) stays [`RunStatus::Sent`]: not known, never "it passed".

use std::collections::HashMap;
use std::time::Duration;

use serde_json::{Value, json};

use crate::bus::{Bus, Outgoing};
use crate::log::{Run, RunStatus, cut};
use crate::schedules::HARNESS_DELIVER_FN;

pub const SPANS_FN: &str = "engine::traces::spans";
const TIMEOUT: Duration = Duration::from_secs(3);
/// Of all the runs asked about, the newest first.
const MAX_SPANS: usize = 1000;

/// What a tick's observer calls.
pub enum Calls<'a> {
    /// A function, by a worker's own observer.
    Function(&'a str),
    /// The harness, which calls a function for a chat.
    ForChat,
    /// The harness, which notifies the chat: how its agent did is in the chat.
    WakesChat(Option<&'a str>),
}

/// Says of each of `runs`, ticks sent to `observer_id`, how it went.
pub async fn tell(bus: &dyn Bus, observer_id: &str, calls: &Calls<'_>, runs: &mut [Run]) {
    if let Calls::WakesChat(session_id) = calls {
        for run in runs.iter_mut() {
            run.session_id = session_id.map(str::to_string);
        }
    }
    let ids: Vec<&str> = runs.iter().map(|run| run.id.as_str()).collect();
    if ids.is_empty() {
        return;
    }
    let ask = json!({ "trace_ids": ids, "search_all_spans": true, "sort_order": "desc", "limit": MAX_SPANS });
    let answer = match bus.call(Outgoing::new(SPANS_FN, ask, TIMEOUT)).await {
        Ok(answer) => answer,
        Err(error) => {
            tracing::debug!(%error, "the engine does not say how the ticks went");
            return;
        }
    };
    let called = match calls {
        Calls::Function(function_id) => function_id,
        Calls::ForChat | Calls::WakesChat(_) => HARNESS_DELIVER_FN,
    };
    let name = format!("execute {called}");
    let spans: HashMap<&str, &Value> = answer["spans"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|span| span["name"] == name.as_str())
        .filter(|span| {
            payload(span, "iii.invocation.input")
                .is_some_and(|(input, _)| input["observer_id"] == observer_id)
        })
        .filter_map(|span| Some((span["trace_id"].as_str()?, span)))
        .collect();
    for run in runs {
        if let Some(span) = spans.get(run.id.as_str()) {
            went(run, span, calls);
        }
    }
}

fn went(run: &mut Run, span: &Value, calls: &Calls<'_>) {
    let Some((output, ok)) = payload(span, "iii.invocation.output") else {
        return;
    };
    let nanos = |key: &str| span[key].as_u64();
    run.took_ms = nanos("end_time_unix_nano")
        .zip(nanos("start_time_unix_nano"))
        .map(|(end, start)| end.saturating_sub(start) / 1_000_000);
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
        Some(true) if matches!(calls, Calls::ForChat) => run.status = RunStatus::Ok,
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
        tell(&Engine(engine), "o1", &calls, &mut runs).await;
        runs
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
        let runs = told(Ok(spans.clone()), Calls::ForChat, &ids).await;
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
