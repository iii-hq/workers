use std::time::Duration;

use serde_json::{Value, json};

use crate::deadline::Deadline;
use crate::discovery;
use crate::runtime::{RunError, RunErrorKind, RunPhase};
use crate::services::RunServices;
use crate::stack::Stack;
use crate::types::scenario::FaultKind;

use super::super::report::rpc_failure;
use super::super::runner::ScenarioRunner;
use super::super::state::{ActiveTurn, PreparedRun};

const SEND_TIMEOUT_MS: u64 = 30_000;
const BOOT_RACE_DEPENDENCY_GAP: Duration = Duration::from_secs(3);

impl ScenarioRunner<'_> {
    pub(in crate::scenario) async fn send(
        &mut self,
        services: &RunServices,
        prepared: &PreparedRun,
    ) -> Result<ActiveTurn, RunError> {
        let phase = RunPhase::Send;
        let deadline = Deadline::after(Duration::from_millis(
            prepared.scenario.deadlines.scenario_ms,
        ));
        let trace_generation = services.probe().current_trace_generation();

        self.write_artifact(
            &prepared.scenario.id,
            "request.json",
            &prepared.scenario.send,
            phase,
        )?;
        let response = services
            .client()
            .call_with_deadline(
                "harness::send",
                serde_json::to_value(&prepared.scenario.send).map_err(|error| {
                    RunError::runner(phase, "serialize compiled harness::send request", error)
                })?,
                deadline,
                SEND_TIMEOUT_MS,
            )
            .await;
        match response {
            Ok(value) => {
                self.write_artifact(&prepared.scenario.id, "send-response.json", &value, phase)?;
                let turn_id = value
                    .get("turn_id")
                    .and_then(Value::as_str)
                    .map(String::from);
                Ok(ActiveTurn::new(deadline, turn_id, value, trace_generation))
            }
            Err(error) => {
                self.write_artifact(
                    &prepared.scenario.id,
                    "send-response.json",
                    &json!({ "error": error }),
                    phase,
                )?;
                Err(rpc_failure(
                    phase,
                    RunErrorKind::Contract,
                    "harness::send failed",
                    error,
                ))
            }
        }
    }

    pub(in crate::scenario) async fn fault(
        &mut self,
        stack: &mut Stack,
        services: &RunServices,
        prepared: &PreparedRun,
        active: &mut ActiveTurn,
    ) -> Result<(), RunError> {
        let Some(fault) = &prepared.scenario.fault else {
            return Ok(());
        };
        let phase = RunPhase::Fault;
        let deadline = active.deadline;

        let expected_calls = usize::try_from(fault.after_target_calls)
            .map_err(|error| RunError::runner(phase, "convert fault target call count", error))?;
        if let Err(error) = services
            .probe()
            .wait_for_target_calls(expected_calls, deadline)
            .await
        {
            services.probe().release_target_response();
            let kind = if deadline.is_expired() {
                RunErrorKind::Contract
            } else {
                RunErrorKind::Runner
            };
            return Err(RunError::with_source(
                phase,
                kind,
                format!(
                    "fewer than {} controlled-function calls observed before fault",
                    fault.after_target_calls
                ),
                error,
            ));
        }
        if fault.kind == FaultKind::HarnessSigkill {
            return self
                .restart_harness(stack, services, active, fault.restart_delay_ms)
                .await;
        }

        // Keep context::assemble unavailable after the engine comes back so
        // the restored harness::turn must exercise its boot-race retry path.
        stack
            .kill_worker("context-manager")
            .await
            .map_err(|error| {
                RunError::runner(phase, "stop context manager for boot race", error)
            })?;
        let kill_result = stack.kill_engine().await;
        services.probe().release_target_response();
        kill_result
            .map_err(|error| RunError::runner(phase, "kill engine for fault injection", error))?;
        services
            .probe()
            .forget_observer_bindings()
            .await
            .map_err(|error| {
                RunError::runner(phase, "discard pre-restart observer bindings", error)
            })?;

        deadline
            .timeout(
                "fault restart delay",
                tokio::time::sleep(Duration::from_millis(fault.restart_delay_ms)),
            )
            .await
            .map_err(|error| {
                RunError::runner(
                    phase,
                    "fault restart delay exceeded scenario deadline",
                    error,
                )
            })?;
        stack
            .respawn_engine()
            .map_err(|error| RunError::runner(phase, "respawn engine after fault", error))?;

        // Observe through the probe connection first: its replayed function
        // registrations are ordered before these observers, and the harness's
        // observers stay pending until its functions return. This minimizes
        // the post-restart completion race.
        services
            .probe()
            .bind_observers(&self.session_id, deadline)
            .await
            .map_err(|error| {
                RunError::runner(phase, "restore observers after engine restart", error)
            })?;

        let mut required = vec![
            "harness::turn",
            "harness::send",
            "session::messages",
            "router::chat",
        ];
        if let Some(target) = &prepared.scenario.target {
            required.push(target.function_id.as_str());
        }
        discovery::wait_for_functions(services.client(), &required, deadline)
            .await
            .map_err(|error| {
                RunError::runner(
                    phase,
                    "wait for turn dependencies after engine restart",
                    error,
                )
            })?;

        deadline
            .timeout(
                "hold context manager out of the boot-race window",
                tokio::time::sleep(BOOT_RACE_DEPENDENCY_GAP),
            )
            .await
            .map_err(|error| {
                RunError::runner(
                    phase,
                    "boot-race dependency gap exceeded scenario deadline",
                    error,
                )
            })?;
        stack
            .respawn_worker(self.bins, "context-manager")
            .map_err(|error| RunError::runner(phase, "respawn context manager", error))?;
        required.push("context::assemble");
        discovery::wait_for_functions(services.client(), &required, deadline)
            .await
            .map_err(|error| {
                RunError::runner(
                    phase,
                    "wait for turn dependencies after boot-race gap",
                    error,
                )
            })?;
        services
            .probe()
            .confirm_completion_binding(&self.session_id, deadline)
            .await
            .map_err(|error| {
                RunError::runner(
                    phase,
                    "confirm completion observer after engine restart",
                    error,
                )
            })?;
        Ok(())
    }

    /// Kill the harness while its step waits on the held call, or between two
    /// turns, then start a new harness process: the engine and every other
    /// worker stay up, so a turn can only go on if the queue delivers the
    /// interrupted step again.
    pub(super) async fn restart_harness(
        &mut self,
        stack: &mut Stack,
        services: &RunServices,
        active: &mut ActiveTurn,
        restart_delay_ms: u64,
    ) -> Result<(), RunError> {
        let phase = RunPhase::Fault;
        let deadline = active.deadline;
        let kill_result = stack.kill_worker("harness").await;
        active.harness_killed_at = Some(unix_nanos_now());
        services.probe().release_target_response();
        kill_result
            .map_err(|error| RunError::runner(phase, "kill harness for fault injection", error))?;
        deadline
            .timeout(
                "fault restart delay",
                tokio::time::sleep(Duration::from_millis(restart_delay_ms)),
            )
            .await
            .map_err(|error| {
                RunError::runner(
                    phase,
                    "fault restart delay exceeded scenario deadline",
                    error,
                )
            })?;
        stack
            .spawn_harness(self.bins, &self.fixture.harness_env)
            .map_err(|error| RunError::runner(phase, "respawn harness after fault", error))?;
        discovery::wait_for_functions(
            services.client(),
            &["harness::turn", "harness::send"],
            deadline,
        )
        .await
        .map_err(|error| RunError::runner(phase, "wait for the respawned harness", error))?;
        services
            .probe()
            .confirm_completion_binding(&self.session_id, deadline)
            .await
            .map_err(|error| {
                RunError::runner(
                    phase,
                    "confirm completion observer after harness restart",
                    error,
                )
            })
    }
}

fn unix_nanos_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX)
        })
}
