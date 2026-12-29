use std::sync::Mutex;
use std::time::Duration;

use anyhow::Context;
use serde_json::{Map, Value, json};

use crate::client::DEFAULT_CALL_TIMEOUT_MS;
use crate::deadline::Deadline;
use crate::discovery;
use crate::expand::Placeholders;
use crate::fixtures::OtherHarnessStep;
use crate::matcher;
use crate::runtime::{RunError, RunErrorKind, RunPhase};
use crate::services::RunServices;
use crate::stand_in_harness::StandInHarness;
use crate::types::script::JsonMatcherV1;

use super::super::runner::ScenarioRunner;
use super::super::state::ActiveTurn;

const LIST_FN: &str = "cron::schedules::list";
const POLL_INTERVAL: Duration = Duration::from_millis(100);

impl ScenarioRunner<'_> {
    /// Take the steps in order. The answers are the run's control evidence, by
    /// label, with every turn each stand-in was given under `turns`.
    pub(super) async fn run_other_harness_steps(
        &self,
        services: &RunServices,
        active: &ActiveTurn,
        steps: &[OtherHarnessStep],
    ) -> Result<(Value, Vec<String>), RunError> {
        let deadline = active.deadline;
        let mut control = Map::new();
        schedules_can_be_saved(services, deadline)
            .await
            .map_err(|error| {
                RunError::runner(RunPhase::Intervene, "wait for cron to find State", error)
            })?;
        let placeholders = Placeholders::new(&self.run_id, &self.session_id);
        for step in steps {
            let answer = take_step(services, step, &placeholders, deadline)
                .await
                .map_err(|error| {
                    RunError::with_source(
                        RunPhase::Intervene,
                        RunErrorKind::Contract,
                        format!("other-harness step {step:?}"),
                        error,
                    )
                })?;
            if let Some((label, answer)) = answer {
                control.insert(label.clone(), answer);
            }
        }
        let turns = services
            .probe()
            .stand_in_harnesses()
            .iter()
            .map(|stand_in| (stand_in.id().to_string(), Value::Array(stand_in.turns())))
            .collect::<Map<_, _>>();
        control.insert("turns".to_string(), Value::Object(turns));
        Ok((Value::Object(control), vec![self.session_id.clone()]))
    }
}

async fn take_step<'a>(
    services: &RunServices,
    step: &'a OtherHarnessStep,
    placeholders: &Placeholders,
    deadline: Deadline,
) -> anyhow::Result<Option<(&'a String, Value)>> {
    match step {
        OtherHarnessStep::Call {
            label,
            function_id,
            payload,
        } => {
            let mut payload = payload.clone();
            placeholders.expand_value(&mut payload)?;
            let answer = call(services, function_id, payload, deadline).await?;
            Ok(Some((label, answer)))
        }
        OtherHarnessStep::CallUntil {
            label,
            function_id,
            payload,
            expected,
        } => {
            let mut payload = payload.clone();
            placeholders.expand_value(&mut payload)?;
            let expected = JsonMatcherV1::Subset {
                expected: expected.clone(),
                normalize: None,
            };
            let seen = Mutex::new(String::from("no answer"));
            let answer = deadline
                .poll_until("the answer a step waits for", POLL_INTERVAL, || async {
                    let answer = call(services, function_id, payload.clone(), deadline).await?;
                    let matched = matcher::evaluate(label, &expected, Some(&answer));
                    if matched.passed {
                        return Ok(Some(answer));
                    }
                    *seen.lock().expect("last answer") = format!("{}: {answer}", matched.detail);
                    Ok(None)
                })
                .await;
            let answer =
                answer.with_context(|| format!("at last {}", seen.lock().expect("last answer")))?;
            Ok(Some((label, answer)))
        }
        OtherHarnessStep::RunReaches {
            schedule_id,
            harness,
        } => {
            let stand_in = stand_in(services, harness)?;
            let given = stand_in.turns().len();
            call(
                services,
                "cron::schedules::run",
                json!({ "id": schedule_id }),
                deadline,
            )
            .await?;
            tokio::select! {
                turn = stand_in.wait_for_turns(given + 1, deadline) => turn.map(|()| None),
                run = run_end(services, schedule_id, deadline) => {
                    anyhow::bail!("the run ended before {harness} was given a turn: {}", run?)
                }
            }
        }
        OtherHarnessStep::TurnEnds {
            harness,
            reply,
            failure,
        } => {
            stand_in(services, harness)?
                .end_turn(reply, failure.as_deref(), deadline)
                .await?;
            Ok(None)
        }
        OtherHarnessStep::TurnAsks { harness, question } => {
            stand_in(services, harness)?.ask(question, deadline).await?;
            Ok(None)
        }
        OtherHarnessStep::RunEnds { label, schedule_id } => {
            let run = run_end(services, schedule_id, deadline).await?;
            Ok(Some((label, run)))
        }
    }
}

fn stand_in(services: &RunServices, id: &str) -> anyhow::Result<StandInHarness> {
    services
        .probe()
        .stand_in_harnesses()
        .into_iter()
        .find(|stand_in| stand_in.id() == id)
        .ok_or_else(|| anyhow::anyhow!("no stand-in harness {id}"))
}

/// Cron starts beside the state worker and refuses to save a schedule until it
/// has found it.
async fn schedules_can_be_saved(services: &RunServices, deadline: Deadline) -> anyhow::Result<()> {
    discovery::wait_for_functions(services.client(), &[LIST_FN], deadline).await?;
    deadline
        .poll_until("cron's saved schedules", POLL_INTERVAL, || async {
            let listed = call(services, LIST_FN, json!({}), deadline).await?;
            Ok((listed["store"] == "ready").then_some(()))
        })
        .await
}

/// The schedule's latest run, once it is over.
async fn run_end(
    services: &RunServices,
    schedule_id: &str,
    deadline: Deadline,
) -> anyhow::Result<Value> {
    deadline
        .poll_until("the end of a schedule's run", POLL_INTERVAL, || async {
            let listed = call(
                services,
                "cron::runs::list",
                json!({ "id": schedule_id, "limit": 1 }),
                deadline,
            )
            .await?;
            let run = listed["runs"][0].clone();
            Ok((run.is_object() && run["status"] != "running").then_some(run))
        })
        .await
}

async fn call(
    services: &RunServices,
    function_id: &str,
    payload: Value,
    deadline: Deadline,
) -> anyhow::Result<Value> {
    services
        .client()
        .call_with_deadline(function_id, payload, deadline, DEFAULT_CALL_TIMEOUT_MS)
        .await
        .map_err(anyhow::Error::msg)
}
