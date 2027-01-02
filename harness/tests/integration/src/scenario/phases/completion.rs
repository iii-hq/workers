use std::time::Duration;

use serde_json::{Value, json};

use crate::client::DEFAULT_CALL_TIMEOUT_MS;
use crate::deadline::Deadline;
use crate::discovery;
use crate::probe::latest_terminal_observation;
use crate::runtime::{RunError, RunPhase};
use crate::services::RunServices;
use crate::stack::Stack;

use super::super::runner::ScenarioRunner;
use super::super::state::ActiveTurn;

const FINAL_STATUS_TIMEOUT: Duration = Duration::from_secs(10);

impl ScenarioRunner<'_> {
    pub(in crate::scenario) async fn r#await(
        &mut self,
        // `None` in a playground, whose processes are not the scenario's to kill.
        mut stack: Option<&mut Stack>,
        services: &RunServices,
        active: &mut ActiveTurn,
    ) -> Result<(), RunError> {
        let phase = RunPhase::Await;
        let deadline = active.deadline;

        // The event only prompts collection; trace evidence verifies the
        // lifecycle delivery itself. Status remains the durable-state check.
        //
        // A single send can still produce more than one terminal turn when the
        // harness seeds a follow-on turn from it (a reseed after a message
        // parks mid-final-step). Such a scenario declares `terminal_turns(n)`;
        // wait for all n and bind evidence to the latest, mirroring how
        // Playground awaits its externally driven turns.
        let expected = self.fixture.expected_terminal_turns;

        // Probe-driven actions fire at completion boundaries: wait for their
        // `after_turns` count, invoke the function, then continue. A reaction
        // the action trips therefore runs while the tracked session is idle,
        // so its turn is the only active one and the scripted (strict-ordinal)
        // router matches it deterministically. Sorted so earlier boundaries
        // fire first; `wait_for_completion_turns` accumulates, so re-waiting a
        // higher count only blocks on the not-yet-seen turns.
        if !self.fixture.probe_actions.is_empty() {
            let mut actions = self.fixture.probe_actions.clone();
            actions.sort_by_key(|a| a.after_turns);
            for (place, action) in actions.iter().enumerate() {
                let boundary = match action.after_parked {
                    Some(parked) => {
                        services
                            .probe()
                            .wait_for_parked_completions(parked, deadline)
                            .await
                    }
                    // A call-count action alone waits on no completion.
                    None if action.after_turns == 0 => Ok(()),
                    None => services
                        .probe()
                        .wait_for_completion_turns(action.after_turns, deadline)
                        .await
                        .map(drop),
                };
                if let Err(error) = boundary {
                    if deadline.is_expired() {
                        active.timed_out = true;
                        return Ok(());
                    }
                    return Err(RunError::runner(
                        phase,
                        "wait for probe-action completion boundary",
                        error,
                    ));
                }
                // A second, call-count boundary: an untracked session's only
                // observable milestone is a controlled-function call (e.g. a
                // call-mode reaction on its completion), so an action can gate
                // on that instead of tracked-session turns alone.
                if let Some(calls) = action.after_target_calls
                    && let Err(error) = services
                        .probe()
                        .wait_for_target_calls(calls, deadline)
                        .await
                {
                    if deadline.is_expired() {
                        active.timed_out = true;
                        return Ok(());
                    }
                    return Err(RunError::runner(
                        phase,
                        "wait for probe-action call boundary",
                        error,
                    ));
                }
                if action.function_id == crate::fixtures::RESTART_HARNESS_ACTION {
                    let stack = stack.as_deref_mut().ok_or_else(|| {
                        let error = anyhow::anyhow!("the scenario restarts the harness");
                        RunError::runner(phase, "a playground keeps its harness", error)
                    })?;
                    let down_ms = action.payload["down_ms"].as_u64().unwrap_or_default();
                    // A turn tells of its end before its step is over: killed in
                    // between, the step never says in the traces how it ended.
                    crate::trace_evidence::collect_for_sessions(
                        services.client(),
                        services.probe(),
                        std::slice::from_ref(&self.session_id),
                        action.after_turns,
                        action.after_turns + action.after_parked.unwrap_or_default(),
                        active.trace_generation,
                        None,
                        deadline,
                    )
                    .await
                    .map_err(|error| {
                        RunError::runner(phase, "wait for the end of the last step", error)
                    })?;
                    self.restart_harness(stack, services, active, down_ms)
                        .await?;
                    // It registers its functions one by one.
                    let next: Vec<&str> = actions[place + 1..]
                        .iter()
                        .map(|action| action.function_id.as_str())
                        .filter(|id| id.starts_with("harness::"))
                        .collect();
                    discovery::wait_for_functions(services.client(), &next, deadline)
                        .await
                        .map_err(|error| {
                            RunError::runner(phase, "wait for the restarted harness", error)
                        })?;
                    continue;
                }
                self.fire_probe_action(services, action, deadline).await?;
            }
        }

        let tree_run = active.tree_sessions.len() > 1;
        let latest_turn_id = if expected > 1 {
            services
                .probe()
                .wait_for_completion_turns(expected, deadline)
                .await
                .map(|events| latest_terminal_observation(&events).map(|o| o.event.turn_id.clone()))
        } else {
            services
                .probe()
                .wait_for_completion(deadline)
                .await
                .map(|observation| Some(observation.event.turn_id))
        };
        // Evidence binds to the LATEST terminal turn whenever the run has
        // more completions than the send's own turn: harness-seeded follow-on
        // turns (expected > 1), and equally a PARKED send turn whose notified
        // successor is the single terminal one — there Send's turn id is the
        // first completion, never the terminal it must bind to.
        //
        // A TREE run is the exception: the latest completion there may belong
        // to a spawned child, and the evidence must stay bound to the root.
        let rebind = (expected > 1 || self.fixture.expected_turn_statuses.len() > 1) && !tree_run;
        match latest_turn_id {
            Ok(Some(turn_id)) if rebind => active.turn_id = Some(turn_id),
            Ok(turn_id) => {
                if active.turn_id.is_none() {
                    active.turn_id = turn_id;
                }
            }
            Err(error) if deadline.is_expired() => {
                active.timed_out = true;
                tracing::error!(
                    target: "harness_integration::scenario",
                    "await timed out: {error:#}"
                );
                return Ok(());
            }
            Err(error) => {
                return Err(RunError::runner(
                    phase,
                    "wait for harness::on-turn-completed signal(s)",
                    error,
                ));
            }
        }

        // Turn completions can't witness call-mode reaction dispatches (no
        // turn is ever seeded), so a scenario that expects them declares a
        // probe-side call count and the run holds here until the controlled
        // function served that many — including a trailing coalesced fire
        // that only lands after the rate-cap window frees.
        if let Some(expected_calls) = self.fixture.await_target_calls {
            if let Err(error) = services
                .probe()
                .wait_for_target_calls(expected_calls, deadline)
                .await
            {
                if deadline.is_expired() {
                    active.timed_out = true;
                    tracing::error!(
                        target: "harness_integration::scenario",
                        "await timed out waiting for {expected_calls} controlled-function \
                         call(s): {error:#}"
                    );
                    return Ok(());
                }
                return Err(RunError::runner(
                    phase,
                    "wait for controlled-function call count",
                    error,
                ));
            }
            // The awaited call may land mid-turn in an UNTRACKED session (the
            // whole reason this await exists), with the script's tail still
            // streaming. Hold until every generation is consumed so collect
            // doesn't race that turn's finish — the floor requires full
            // consumption anyway.
            while services.router().generations_consumed() < services.router().total_generations() {
                if deadline.is_expired() {
                    active.timed_out = true;
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }

        // A turn in an untracked session (a side chat the Console opened and
        // sent in) has no completion here: the router's count is its only
        // milestone. In the playground this holds the run open until the
        // Console's send was served.
        if self.fixture.await_generations {
            while services.router().generations_consumed() < services.router().total_generations() {
                if deadline.is_expired() {
                    active.timed_out = true;
                    tracing::error!(
                        target: "harness_integration::scenario",
                        "await timed out with {} of {} scripted generations served",
                        services.router().generations_consumed(),
                        services.router().total_generations()
                    );
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }

        self.confirm_terminal_status(services, active).await?;
        if tree_run {
            let status_deadline = Deadline::after(FINAL_STATUS_TIMEOUT);
            active.tree_statuses = vec![active.final_status.clone()];
            for session_id in active.tree_sessions.iter().skip(1) {
                let status = services
                    .client()
                    .call_with_deadline(
                        "harness::status",
                        json!({ "session_id": session_id, "verbose": true }),
                        status_deadline,
                        DEFAULT_CALL_TIMEOUT_MS,
                    )
                    .await
                    .map_err(|error| {
                        RunError::runner(
                            phase,
                            format!("collect terminal status for child session {session_id}"),
                            anyhow::anyhow!(error),
                        )
                    })?;
                active.tree_statuses.push(status);
            }
            if let Some(control) = active.control.as_object_mut() {
                control.insert(
                    "terminal_statuses".to_string(),
                    Value::Array(active.tree_statuses.clone()),
                );
            }
        }
        Ok(())
    }

    /// Playground may keep running after its first completed turn. On
    /// shutdown, wait for every turn declared by the fixture, bind evidence
    /// to the latest one, and refresh the durable session status.
    pub(in crate::scenario) async fn refresh_external_completion(
        &mut self,
        services: &RunServices,
        active: &mut ActiveTurn,
    ) -> Result<(), RunError> {
        let deadline = Deadline::after(FINAL_STATUS_TIMEOUT);
        let events = services
            .probe()
            .wait_for_completion_turns(self.fixture.expected_terminal_turns, deadline)
            .await
            .map_err(|error| {
                RunError::runner(
                    RunPhase::Await,
                    "wait for every playground completion signal",
                    error,
                )
            })?;
        if let Some(observation) = latest_terminal_observation(&events) {
            active.turn_id = Some(observation.event.turn_id.clone());
        }
        self.confirm_terminal_status(services, active).await
    }

    /// Invoke a probe action, expanding `{{run_id}}`/`{{session_id}}` in its
    /// payload first. A failed dispatch is a runner error — the scenario's
    /// premise (the reaction it should trip) can't hold without it.
    async fn fire_probe_action(
        &mut self,
        services: &RunServices,
        action: &crate::fixtures::ProbeAction,
        deadline: Deadline,
    ) -> Result<(), RunError> {
        let mut payload = action.payload.clone();
        crate::expand::Placeholders::new(&self.run_id, &self.session_id)
            .expand_value(&mut payload)
            .map_err(|error| {
                RunError::runner(RunPhase::Await, "expand probe-action payload", error)
            })?;
        if action.function_id == crate::fixtures::OBSERVE_ACTION {
            return observe_probe_action(services, &payload, deadline).await;
        }
        if action.function_id == crate::fixtures::SIDE_CHAT_ACTION {
            return side_chat_probe_action(services, &self.session_id, &payload, deadline).await;
        }
        if action.function_id == crate::fixtures::GATE_ACTION {
            return gate_probe_action(services, &payload, deadline).await;
        }
        if action.function_id == crate::fixtures::CALL_WHEN_PARKED_ACTION {
            return call_when_parked_probe_action(services, &payload, deadline).await;
        }
        let output = if action.function_id == crate::fixtures::ANSWER_RACE_ACTION {
            let (first, second) = tokio::join!(
                services.client().call_until_deadline(
                    "harness::ask::answer",
                    payload.clone(),
                    deadline,
                ),
                services
                    .client()
                    .call_until_deadline("harness::ask::answer", payload, deadline,),
            );
            self.write_artifact(
                &self.fixture.scenario.id,
                "answer-race.json",
                &(&first, &second),
                RunPhase::Await,
            )?;
            answer_race_output(first, second).map_err(|error| {
                RunError::with_source(
                    RunPhase::Await,
                    crate::runtime::RunErrorKind::Contract,
                    "concurrent answers must have one winner and one already-answered refusal",
                    error,
                )
            })?
        } else {
            services
                .client()
                .call_until_deadline(&action.function_id, payload, deadline)
                .await
                .map_err(|error| {
                    RunError::runner(RunPhase::Await, "fire probe action", anyhow::anyhow!(error))
                })?
        };
        if let Some(expected) = &action.expected_output {
            let matched = crate::matcher::evaluate("probe output", expected, Some(&output));
            if !matched.passed {
                return Err(RunError::new(
                    RunPhase::Await,
                    crate::runtime::RunErrorKind::Contract,
                    matched.detail,
                ));
            }
        }
        Ok(())
    }

    async fn confirm_terminal_status(
        &self,
        services: &RunServices,
        active: &mut ActiveTurn,
    ) -> Result<(), RunError> {
        let evidence_deadline = Deadline::after(FINAL_STATUS_TIMEOUT);
        active.final_status = services
            .client()
            .call_with_deadline(
                "harness::status",
                json!({ "session_id": self.session_id, "verbose": true }),
                evidence_deadline,
                DEFAULT_CALL_TIMEOUT_MS,
            )
            .await
            .map_err(|error| {
                RunError::runner(
                    RunPhase::Await,
                    "confirm terminal harness status",
                    anyhow::anyhow!(error),
                )
            })?;
        Ok(())
    }
}

/// Open a side chat of `session_id`, send the payload's `message` in it, and
/// wait until its turn is terminal ([`crate::fixtures::SIDE_CHAT_ACTION`]).
/// Its completion reaches no observer of the run, so its status is read.
async fn side_chat_probe_action(
    services: &RunServices,
    session_id: &str,
    payload: &Value,
    deadline: Deadline,
) -> Result<(), RunError> {
    let failed = |what: &str, error: String| {
        RunError::runner(
            RunPhase::Await,
            "side chat probe action",
            anyhow::anyhow!("{what}: {error}"),
        )
    };
    let opened = services
        .client()
        .call_until_deadline(
            "harness::side-chat::open",
            json!({ "session_id": session_id }),
            deadline,
        )
        .await
        .map_err(|error| failed("harness::side-chat::open", error))?;
    let side_chat = opened["session_id"]
        .as_str()
        .ok_or_else(|| {
            failed(
                "harness::side-chat::open",
                format!("no session_id: {opened}"),
            )
        })?
        .to_string();
    services
        .client()
        .call_until_deadline(
            "harness::send",
            json!({ "session_id": side_chat, "message": payload["message"] }),
            deadline,
        )
        .await
        .map_err(|error| failed("harness::send in the side chat", error))?;
    loop {
        let status = services
            .client()
            .call_with_deadline(
                "harness::status",
                json!({ "session_id": side_chat }),
                deadline,
                DEFAULT_CALL_TIMEOUT_MS,
            )
            .await
            .map_err(|error| failed("harness::status of the side chat", error))?;
        if matches!(
            status["status"].as_str(),
            Some("completed" | "failed" | "cancelled")
        ) {
            return Ok(());
        }
        if deadline.is_expired() {
            return Err(failed(
                "side chat turn",
                format!("not terminal before the deadline: {status}"),
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Wait for a generation at the payload's `gate`, make its optional `call`,
/// then release the gate ([`crate::fixtures::GATE_ACTION`]).
async fn gate_probe_action(
    services: &RunServices,
    payload: &Value,
    deadline: Deadline,
) -> Result<(), RunError> {
    let gate = payload["gate"].as_str().ok_or_else(|| {
        RunError::runner(
            RunPhase::Await,
            "gate probe action",
            anyhow::anyhow!("needs a gate: {payload}"),
        )
    })?;
    services
        .router()
        .wait_for_gate(gate, 1, deadline)
        .await
        .map_err(|error| RunError::runner(RunPhase::Await, "wait for the probe gate", error))?;
    if !payload["call"].is_null() {
        probe_call(services, &payload["call"], deadline).await?;
    }
    services
        .router()
        .release_gate(gate)
        .map_err(|error| RunError::runner(RunPhase::Await, "release the probe gate", error))
}

/// Poll the payload session's status until it is parked (`completed` with
/// `observing: true`), then make the payload's `call`
/// ([`crate::fixtures::CALL_WHEN_PARKED_ACTION`]).
async fn call_when_parked_probe_action(
    services: &RunServices,
    payload: &Value,
    deadline: Deadline,
) -> Result<(), RunError> {
    let failed = |error: anyhow::Error| {
        RunError::runner(RunPhase::Await, "call-when-parked probe action", error)
    };
    let session_id = payload["session_id"]
        .as_str()
        .ok_or_else(|| failed(anyhow::anyhow!("needs a session_id: {payload}")))?;
    loop {
        let status = services
            .client()
            .call_with_deadline(
                "harness::status",
                json!({ "session_id": session_id }),
                deadline,
                DEFAULT_CALL_TIMEOUT_MS,
            )
            .await
            .map_err(|error| failed(anyhow::anyhow!(error)))?;
        if status["status"].as_str() == Some("completed") && status["observing"] == json!(true) {
            break;
        }
        if deadline.is_expired() {
            return Err(failed(anyhow::anyhow!(
                "{session_id} did not park before the deadline: {status}"
            )));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    probe_call(services, &payload["call"], deadline).await
}

/// Make one `{function_id, payload}` call for a probe action.
async fn probe_call(
    services: &RunServices,
    call: &Value,
    deadline: Deadline,
) -> Result<(), RunError> {
    let function_id = call["function_id"].as_str().ok_or_else(|| {
        RunError::runner(
            RunPhase::Await,
            "probe call",
            anyhow::anyhow!("needs a function_id: {call}"),
        )
    })?;
    services
        .client()
        .call_until_deadline(function_id, call["payload"].clone(), deadline)
        .await
        .map(drop)
        .map_err(|error| RunError::runner(RunPhase::Await, "probe call", anyhow::anyhow!(error)))
}

fn answer_race_output(
    first: Result<Value, String>,
    second: Result<Value, String>,
) -> anyhow::Result<Value> {
    match (first, second) {
        (Ok(entry), Err(error)) | (Err(error), Ok(entry))
            if entry["by"]["channel"].as_str().is_some_and(|channel| {
                error.contains(&format!("already answered by {channel}"))
            }) =>
        {
            Ok(entry)
        }
        results => anyhow::bail!("unexpected answer race results: {results:?}"),
    }
}

/// Create the observer an [`crate::fixtures::OBSERVE_ACTION`] describes and
/// wait until it is active. The probe keeps no handle: the observer lives
/// with the probe connection for the rest of the run.
async fn observe_probe_action(
    services: &RunServices,
    payload: &Value,
    deadline: Deadline,
) -> Result<(), RunError> {
    let invalid = |what: &str| {
        RunError::runner(
            RunPhase::Await,
            "observe probe action",
            anyhow::anyhow!("probe observe action needs {what}: {payload}"),
        )
    };
    let function_id = payload["function_id"]
        .as_str()
        .ok_or_else(|| invalid("a function_id"))?;
    let target = payload["target"]
        .as_str()
        .ok_or_else(|| invalid("a target"))?;
    let mut source = iii_sdk::Source::function(function_id);
    if !payload["args"].is_null() {
        source = source.args(payload["args"].clone());
    }
    if !payload["filters"].is_null() {
        source = source.filters(payload["filters"].clone());
    }
    let handle = services.client().inner().observe(source, target);
    deadline
        .timeout("probe observer activation", handle.ready())
        .await
        .map_err(|error| RunError::runner(RunPhase::Await, "observe probe action", error))?
        .map_err(|error| {
            RunError::runner(
                RunPhase::Await,
                "observe probe action",
                anyhow::anyhow!("observer {} failed: {error}", handle.id()),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answer_race_requires_one_winner_and_one_already_answered_refusal() {
        let entry = json!({ "state": "answered", "by": { "channel": "control-plane" } });
        let refused = Err("invalid request: already answered by control-plane".to_string());
        assert_eq!(
            answer_race_output(Ok(entry.clone()), refused.clone()).unwrap(),
            entry
        );
        assert_eq!(
            answer_race_output(refused.clone(), Ok(entry.clone())).unwrap(),
            entry
        );
        assert!(answer_race_output(Ok(entry.clone()), Ok(entry.clone())).is_err());
        assert!(answer_race_output(refused.clone(), refused).is_err());
        assert!(
            answer_race_output(Ok(entry.clone()), Err("already answered by chat".into())).is_err()
        );
        assert!(answer_race_output(Ok(entry), Err("transport failed".into())).is_err());
    }
}
