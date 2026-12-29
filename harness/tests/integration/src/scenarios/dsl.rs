//! Small typed vocabulary for authoring checked-in scenarios.
//!
//! Builders remove wire-format repetition but compile directly to the runtime
//! types. Request differences and function history remain explicit at each
//! scenario call site.

use serde_json::{Value, json};

use super::{ScenarioDriver, VerifyFn};
use crate::expand::{ALLOWED_FUNCTIONS_MARKER, RESPONSE_LANGUAGE_MARKER};
use crate::fixtures::{OtherHarnessStep, ScenarioFixture, ScenarioIntervention};
use crate::types::frames::{
    AssistantMessage, AssistantMessageEvent, AssistantRoleTag, ContentBlock, ErrorDetails,
    ErrorKind, ErrorShape, RouterChatResponse, StopReason, Usage,
};
use crate::types::probe::ControlledTargetV1;
use crate::types::scenario::{
    CompiledFaultV1, CompiledFunctionExposureV1, CompiledFunctionPolicyV1, CompiledScenarioV1,
    CompiledSendOptionsV1, CompiledSendV1, DeadlinesV1, FaultKind,
};
use crate::types::script::{
    GenerationMatchV1, JsonMatcherV1, JsonNormalizerV1, ModelFixtureV1, NormalizerOperation,
    RouterDispatchV1, RouterScriptV1, SchemaVersion1, ScriptedGenerationV1, ServeEffectV1,
    ServeGateV1, SteerSendV1,
};

const DEFAULT_SYSTEM_PROMPT: &str = include_str!("../../../../prompts/default.txt");
const PROVIDER: &str = "scripted";
/// The harness-owned execution list, offered to every turn that may call something.
pub(super) const TODO: &str = crate::expand::TODO_ID;

pub(super) struct Model;

impl Model {
    pub(super) fn scripted(id: &str) -> ModelFixtureV1 {
        ModelFixtureV1 {
            id: id.to_string(),
            provider: PROVIDER.to_string(),
            context_window: 32_768,
            max_output_tokens: 4_096,
            supports_thinking: Some(false),
            supports_xhigh: None,
            supports_tools: Some(true),
            supports_vision: Some(false),
            supports_cache: Some(false),
            supports_structured_output: Some(true),
        }
    }

    /// The scripted model served as the `claude-code` provider: the harness
    /// resolves a Claude Code account for each of its turns (D139).
    pub(super) fn claude_code(id: &str) -> ModelFixtureV1 {
        ModelFixtureV1 {
            provider: "claude-code".to_string(),
            ..Self::scripted(id)
        }
    }
}

pub(super) struct Scenario {
    id: String,
    slug: String,
    description: String,
    driver: ScenarioDriver,
    model: ModelFixtureV1,
    send: Option<Send>,
    target: Option<ControlledTargetV1>,
    fault: Option<CompiledFaultV1>,
    deadlines: DeadlinesV1,
    generations: Vec<Generation>,
    expected_turn_statuses: Vec<String>,
    parked_completions: usize,
    terminal_outside_traces: Option<String>,
    child_errors_expected: bool,
    verify: Option<VerifyFn>,
    probe_actions: Vec<crate::fixtures::ProbeAction>,
    harness_env: Vec<(String, String)>,
    await_target_calls: Option<usize>,
    await_generations: bool,
    traces_override: Option<usize>,
    intervention: Option<ScenarioIntervention>,
    agent_files: Vec<(String, String)>,
    skill_files: Vec<(String, String)>,
    stand_in_functions: Vec<crate::fixtures::StandInFunction>,
    stand_in_harnesses: Vec<&'static str>,
    setup_calls: Vec<crate::fixtures::SetupCall>,
    match_any: bool,
}

impl Scenario {
    pub(super) fn new(
        id: &str,
        slug: &str,
        description: &str,
        driver: ScenarioDriver,
        model: ModelFixtureV1,
    ) -> Self {
        Self {
            id: id.to_string(),
            slug: slug.to_string(),
            description: description.to_string(),
            driver,
            model,
            send: None,
            target: None,
            fault: None,
            deadlines: DeadlinesV1::default(),
            generations: Vec::new(),
            expected_turn_statuses: vec!["completed".to_string()],
            parked_completions: 0,
            terminal_outside_traces: None,
            child_errors_expected: false,
            verify: None,
            probe_actions: Vec::new(),
            harness_env: Vec::new(),
            await_target_calls: None,
            await_generations: false,
            traces_override: None,
            intervention: None,
            agent_files: Vec::new(),
            skill_files: Vec::new(),
            stand_in_functions: Vec::new(),
            stand_in_harnesses: Vec::new(),
            setup_calls: Vec::new(),
            match_any: false,
        }
    }

    pub(super) fn send(mut self, send: Send) -> Self {
        self.send = Some(send);
        self
    }

    pub(super) fn function(mut self, function: ControlledFunction) -> Self {
        self.target = Some(function.target);
        self
    }

    pub(super) fn engine_sigkill(
        self,
        function: &ControlledFunction,
        after_target_calls: u64,
        restart_delay_ms: u64,
    ) -> Self {
        self.sigkill(
            FaultKind::EngineSigkill,
            function,
            after_target_calls,
            restart_delay_ms,
        )
    }

    pub(super) fn harness_sigkill(
        self,
        function: &ControlledFunction,
        after_target_calls: u64,
        restart_delay_ms: u64,
    ) -> Self {
        self.sigkill(
            FaultKind::HarnessSigkill,
            function,
            after_target_calls,
            restart_delay_ms,
        )
    }

    fn sigkill(
        mut self,
        kind: FaultKind,
        function: &ControlledFunction,
        after_target_calls: u64,
        restart_delay_ms: u64,
    ) -> Self {
        assert!(
            after_target_calls > 0,
            "fault target call count must be positive"
        );
        self.fault = Some(CompiledFaultV1 {
            kind,
            function_id: function.id().to_string(),
            after_target_calls,
            restart_delay_ms,
        });
        self
    }

    pub(super) fn scenario_timeout_ms(mut self, timeout_ms: u64) -> Self {
        assert!(timeout_ms > 0, "scenario timeout must be positive");
        self.deadlines.scenario_ms = timeout_ms;
        self
    }

    pub(super) fn generation(mut self, generation: Generation) -> Self {
        self.generations.push(generation);
        self
    }

    /// Fire `function_id(payload)` from the probe once `after_turns` terminal
    /// completions are observed — trips a reaction while the tracked session
    /// is idle, so its turn runs alone and ordinal-clean.
    pub(super) fn probe_after(
        mut self,
        after_turns: usize,
        function_id: &str,
        payload: serde_json::Value,
    ) -> Self {
        self.probe_actions.push(crate::fixtures::ProbeAction {
            after_turns,
            after_parked: None,
            after_target_calls: None,
            function_id: function_id.to_string(),
            payload,
            expected_output: None,
        });
        self
    }

    /// Fire a probe call at a completion boundary and require its response to
    /// contain `expected`. This keeps read-contract evidence in the scenario
    /// without adding a bespoke runner intervention.
    pub(super) fn probe_after_matching(
        mut self,
        after_turns: usize,
        function_id: &str,
        payload: serde_json::Value,
        expected: serde_json::Value,
    ) -> Self {
        self.probe_actions.push(crate::fixtures::ProbeAction {
            after_turns,
            after_parked: None,
            after_target_calls: None,
            function_id: function_id.to_string(),
            payload,
            expected_output: Some(JsonMatcherV1::Subset {
                expected,
                normalize: None,
            }),
        });
        self
    }

    /// Fire `function_id(payload)` from the probe once `parked` turns completed with
    /// their session still observing, a boundary `probe_after` cannot see.
    pub(super) fn probe_after_parked(
        mut self,
        parked: usize,
        function_id: &str,
        payload: serde_json::Value,
    ) -> Self {
        self.probe_actions.push(crate::fixtures::ProbeAction {
            after_turns: 0,
            after_parked: Some(parked),
            after_target_calls: None,
            function_id: function_id.to_string(),
            payload,
            expected_output: None,
        });
        self
    }

    /// [`Self::probe_after_parked`], and the response has to contain `expected`.
    pub(super) fn probe_after_parked_matching(
        self,
        parked: usize,
        function_id: &str,
        payload: serde_json::Value,
        expected: serde_json::Value,
    ) -> Self {
        let mut scenario = self.probe_after_parked(parked, function_id, payload);
        if let Some(action) = scenario.probe_actions.last_mut() {
            action.expected_output = Some(JsonMatcherV1::Subset {
                expected,
                normalize: None,
            });
        }
        scenario
    }

    /// Release `gate` once `parked` turns completed parked and a generation
    /// entered the gate: holds a child until its parent has parked.
    pub(super) fn release_gate_after_parked(self, parked: usize, gate: &str) -> Self {
        self.probe_after_parked(
            parked,
            crate::fixtures::GATE_ACTION,
            serde_json::json!({ "gate": gate }),
        )
    }

    /// Once `parked` turns completed parked and a generation entered `gate`,
    /// call `function_id(payload)`, then release the gate: the held generation
    /// is consumed before the call, and answers only after it.
    pub(super) fn call_at_gate_after_parked(
        self,
        parked: usize,
        gate: &str,
        function_id: &str,
        payload: serde_json::Value,
    ) -> Self {
        self.probe_after_parked(
            parked,
            crate::fixtures::GATE_ACTION,
            serde_json::json!({
                "gate": gate,
                "call": { "function_id": function_id, "payload": payload }
            }),
        )
    }

    /// Fire `function_id(payload)` once the controlled function served `calls`
    /// invocations, with no completion boundary first.
    pub(super) fn probe_after_target_calls(
        mut self,
        calls: usize,
        function_id: &str,
        payload: serde_json::Value,
    ) -> Self {
        self.probe_actions.push(crate::fixtures::ProbeAction {
            after_turns: 0,
            after_parked: None,
            after_target_calls: Some(calls),
            function_id: function_id.to_string(),
            payload,
            expected_output: None,
        });
        self
    }

    /// Observe `function_id` (with `args` for the worker that hosts it) with
    /// `target` from the probe once `after_turns` terminal completions are
    /// observed, and wait until the observer is active.
    pub(super) fn probe_observe_after(
        self,
        after_turns: usize,
        function_id: &str,
        args: serde_json::Value,
        target: &str,
    ) -> Self {
        self.probe_after(
            after_turns,
            crate::fixtures::OBSERVE_ACTION,
            serde_json::json!({ "function_id": function_id, "args": args, "target": target }),
        )
    }

    /// After every terminal turn arrived, additionally await `count`
    /// controlled-function invocations (probe-side, whole-run) before
    /// collecting evidence. Required to observe call-mode reaction dispatches
    /// — they seed no turn and no session trace.
    pub(super) fn await_target_calls(mut self, count: usize) -> Self {
        assert!(count > 0, "await_target_calls must be positive");
        self.await_target_calls = Some(count);
        self
    }

    /// After every terminal turn arrived, additionally await until the
    /// router served every scripted generation. A turn in a session the run
    /// does not track (a side chat the Console opens and sends in) reaches no
    /// completion observer of the run; this is how the run waits for it.
    pub(super) fn await_generations(mut self) -> Self {
        self.await_generations = true;
        self
    }

    /// Override the floor's session-trace count when the driver formula does
    /// not apply (probe actions tripping call-mode reactions leave no trace).
    pub(super) fn expect_traces(mut self, count: usize) -> Self {
        self.traces_override = Some(count);
        self
    }

    /// Run the scenario through the runner's deterministic stop/cascade
    /// intervention. The scripted router holds three concurrent generations
    /// behind `gate` while the runner queues a message, stops the root turn,
    /// and then releases the generation barrier.
    pub(super) fn stop_cancel_cascade(mut self, gate: &str, queued_message: &str) -> Self {
        assert!(!gate.is_empty(), "stop-cascade gate must not be empty");
        assert!(
            !queued_message.is_empty(),
            "stop-cascade queued message must not be empty"
        );
        self.intervention = Some(ScenarioIntervention::StopCancelCascade {
            gate: gate.to_string(),
            expected_in_flight: 3,
            queued_message: queued_message.to_string(),
        });
        self.expected_turn_statuses = vec!["cancelled".to_string(); 3];
        self.traces_override = Some(1);
        self
    }

    /// Stop the turn while the controlled function (`hold_response`) is still
    /// running; the runner releases it only after the turn is cancelled.
    pub(super) fn stop_held_call(mut self) -> Self {
        self.intervention = Some(ScenarioIntervention::StopHeldCall);
        self.expected_turn_statuses = vec!["cancelled".to_string()];
        self
    }

    /// Hold the first generation while the runner queues four messages, edits
    /// one in place, removes another by its client-visible entry id, and then
    /// releases the turn to drain the remaining three in their original order.
    pub(super) fn queued_message_edit_unqueue(
        mut self,
        gate: &str,
        before_message: &str,
        edit_message: &str,
        edit_replacement: &str,
        remove_message: &str,
        after_message: &str,
    ) -> Self {
        assert!(!gate.is_empty(), "queued-edit gate must not be empty");
        for (label, message) in [
            ("before", before_message),
            ("edit", edit_message),
            ("replacement", edit_replacement),
            ("remove", remove_message),
            ("after", after_message),
        ] {
            assert!(
                !message.is_empty(),
                "queued-edit {label} message must not be empty"
            );
        }
        assert_ne!(
            edit_message, edit_replacement,
            "queued-edit replacement must change the message"
        );
        self.intervention = Some(ScenarioIntervention::QueuedMessageEditUnqueue {
            gate: gate.to_string(),
            before_message: before_message.to_string(),
            edit_message: edit_message.to_string(),
            edit_replacement: edit_replacement.to_string(),
            remove_message: remove_message.to_string(),
            after_message: after_message.to_string(),
        });
        self.expected_turn_statuses = vec!["completed".to_string()];
        self.traces_override = Some(1);
        self
    }

    pub(super) fn terminal_turns(mut self, count: usize) -> Self {
        assert!(count > 0, "scenario must expect at least one terminal turn");
        self.expected_turn_statuses = vec!["completed".to_string(); count];
        self
    }

    /// Declare each terminal turn's status, in completion order, including a
    /// run whose final durable outcome is failed or cancelled.
    pub(super) fn terminal_turn_statuses<'a>(
        mut self,
        statuses: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        self.expected_turn_statuses = statuses.into_iter().map(str::to_string).collect();
        assert!(
            !self.expected_turn_statuses.is_empty(),
            "scenario must expect at least one terminal turn"
        );
        self
    }

    /// Declare that the FIRST `count` completions in the statuses list are
    /// PARKED: the turn ended while its session was still observing, or
    /// its finalize drained a queued message and reseeded the session, so
    /// `harness::on-turn-completed` carried `terminal: false`. They appear in
    /// the statuses list and in the traces, but the completion waiter and the
    /// durable terminal check bind only to the remaining terminal turns. The
    /// park-then-notify run (observe once, park, be notified) and a failed turn
    /// that reseeds a parked message are the shapes that need this.
    pub(super) fn parked_completions(mut self, count: usize) -> Self {
        self.parked_completions = count;
        self
    }

    /// The run's terminal completion, with this status, comes from no turn (an
    /// observer's deadline timer), so traces hold only parked ones. The run still waits for it.
    pub(super) fn terminal_outside_traces(mut self, status: &str) -> Self {
        self.terminal_outside_traces = Some(status.to_string());
        self
    }

    /// A spawned child is scripted to fail or be cancelled: the floor accepts
    /// error spans stamped with another session's id.
    pub(super) fn expects_child_failure(mut self) -> Self {
        self.child_errors_expected = true;
        self
    }

    /// Extra environment for the harness process under test — integration
    /// knobs that tune the subject for one scenario without touching the
    /// others. No scenario needs one right now (the expiry scenario's sweep
    /// knob went with the sweep); kept for the next that does.
    #[allow(dead_code)]
    pub(super) fn harness_env(mut self, key: &str, value: &str) -> Self {
        self.harness_env.push((key.to_string(), value.to_string()));
        self
    }

    pub(super) fn verify(mut self, verify: VerifyFn) -> Self {
        self.verify = Some(verify);
        self
    }

    /// Dispatch generations by expectation match instead of strict ordinal.
    /// For scenarios whose concurrent turns race (a spawned child's opening
    /// step vs the parent's next step) — every generation must then be
    /// uniquely matchable (distinct step/prompt/messages).
    pub(super) fn match_any_dispatch(mut self) -> Self {
        self.match_any = true;
        self
    }

    /// Write an agent profile under the run's agents dir before stack boot.
    pub(super) fn agent_file(mut self, path: &str, content: &str) -> Self {
        self.agent_files
            .push((path.to_string(), content.to_string()));
        self
    }

    /// Write a skill under the run's skills dir before stack boot — the
    /// directory scans `<skills_folder>/<ns>/<name>.md` into the id
    /// `<ns>/<name>`.
    pub(super) fn skill_file(mut self, path: &str, content: &str) -> Self {
        self.skill_files
            .push((path.to_string(), content.to_string()));
        self
    }

    /// Register `function_id` from the probe before the harness starts,
    /// answering every call with `response`: a stand-in for a worker the
    /// stack does not run (the tmux worker's `tmux::accounts::list`).
    pub(super) fn stand_in_function(mut self, function_id: &str, response: Value) -> Self {
        self.stand_in_functions
            .push(crate::fixtures::StandInFunction {
                function_id: function_id.to_string(),
                response,
            });
        self
    }

    /// Connect a worker of its own before the harness starts, standing in for
    /// one that runs another harness's agent. It takes every turn and works on
    /// it until an [`OtherHarnessStep::TurnEnds`].
    pub(super) fn stand_in_harness(mut self, id: &'static str) -> Self {
        self.stand_in_harnesses.push(id);
        self
    }

    /// Take `steps` in order after the send. `run.control` holds their answers
    /// by label, and under `turns` what each stand-in harness was given. Their
    /// payloads may name `{{session_id}}`, the chat of the send.
    pub(super) fn other_harness_steps(
        mut self,
        steps: impl IntoIterator<Item = OtherHarnessStep>,
    ) -> Self {
        self.intervention = Some(ScenarioIntervention::OtherHarness {
            steps: steps.into_iter().collect(),
        });
        self
    }

    /// Call `function_id(payload)` once the harness is ready and before the
    /// send, requiring its response to contain `expected`: state the send's
    /// turn depends on (a project its conversation joins).
    pub(super) fn setup_call(mut self, function_id: &str, payload: Value, expected: Value) -> Self {
        self.setup_calls.push(crate::fixtures::SetupCall {
            function_id: function_id.to_string(),
            payload,
            expected_output: Some(JsonMatcherV1::Subset {
                expected,
                normalize: None,
            }),
        });
        self
    }

    pub(super) fn build(self) -> ScenarioFixture {
        let send = self.send.expect("scenario send is required");
        let system_prompt_template = system_prompt(&send.allowed_functions, &self.model.id);
        let compiled_send = send.compile(&self.id, &self.model);
        let generations = self
            .generations
            .into_iter()
            .map(|generation| generation.compile(&self.model))
            .collect();

        assert!(
            self.terminal_outside_traces.is_some()
                || self.parked_completions < self.expected_turn_statuses.len(),
            "at least one completion must be terminal"
        );
        ScenarioFixture {
            slug: self.slug,
            driver: self.driver,
            expected_terminal_turns: self.expected_turn_statuses.len() - self.parked_completions,
            terminal_outside_traces: self.terminal_outside_traces,
            child_errors_expected: self.child_errors_expected,
            expected_turn_statuses: self.expected_turn_statuses,
            scenario: CompiledScenarioV1 {
                schema_version: SchemaVersion1::V1,
                id: self.id.clone(),
                description: self.description,
                send: compiled_send,
                target: self.target,
                fault: self.fault,
                deadlines: self.deadlines,
            },
            script: RouterScriptV1 {
                schema_version: SchemaVersion1::V1,
                scenario_id: self.id,
                model: self.model,
                dispatch: if self.intervention.is_some() || self.match_any {
                    RouterDispatchV1::MatchAny
                } else {
                    RouterDispatchV1::Ordinal
                },
                generations,
            },
            system_prompt_template,
            verify: self.verify.expect("scenario verification is required"),
            probe_actions: self.probe_actions,
            harness_env: self.harness_env,
            await_target_calls: self.await_target_calls,
            await_generations: self.await_generations,
            traces_override: self.traces_override,
            intervention: self.intervention,
            agent_files: self.agent_files,
            skill_files: self.skill_files,
            stand_in_functions: self.stand_in_functions,
            stand_in_harnesses: self.stand_in_harnesses,
            setup_calls: self.setup_calls,
        }
    }
}

impl OtherHarnessStep {
    pub(super) fn call(label: &str, function_id: &str, payload: Value) -> Self {
        Self::Call {
            label: label.to_string(),
            function_id: function_id.to_string(),
            payload,
        }
    }

    pub(super) fn call_until(
        label: &str,
        function_id: &str,
        payload: Value,
        expected: Value,
    ) -> Self {
        Self::CallUntil {
            label: label.to_string(),
            function_id: function_id.to_string(),
            payload,
            expected,
        }
    }

    pub(super) fn run_reaches(schedule_id: &str, harness: &str) -> Self {
        Self::RunReaches {
            schedule_id: schedule_id.to_string(),
            harness: harness.to_string(),
        }
    }

    pub(super) fn turn_completes(harness: &str, reply: &str) -> Self {
        Self::TurnEnds {
            harness: harness.to_string(),
            reply: reply.to_string(),
            failure: None,
        }
    }

    pub(super) fn turn_fails(harness: &str, reply: &str, reason: &str) -> Self {
        Self::TurnEnds {
            harness: harness.to_string(),
            reply: reply.to_string(),
            failure: Some(reason.to_string()),
        }
    }

    pub(super) fn turn_asks(harness: &str, question: &str) -> Self {
        Self::TurnAsks {
            harness: harness.to_string(),
            question: question.to_string(),
        }
    }

    pub(super) fn run_ends(label: &str, schedule_id: &str) -> Self {
        Self::RunEnds {
            label: label.to_string(),
            schedule_id: schedule_id.to_string(),
        }
    }
}

pub(super) struct Send {
    message: String,
    idempotency_key: Option<String>,
    allowed_functions: Vec<String>,
    denied_functions: Vec<String>,
    omit_functions: bool,
    agent: Option<String>,
    expose: CompiledFunctionExposureV1,
    metadata: Option<Value>,
    carry_on: Option<bool>,
}

impl Send {
    pub(super) fn message(message: &str) -> Self {
        Self {
            message: message.to_string(),
            idempotency_key: None,
            allowed_functions: Vec::new(),
            denied_functions: Vec::new(),
            omit_functions: false,
            agent: None,
            expose: CompiledFunctionExposureV1::Native,
            metadata: None,
            carry_on: None,
        }
    }

    pub(super) fn idempotency_key(mut self, key: &str) -> Self {
        self.idempotency_key = Some(key.to_string());
        self
    }

    /// Documentation-only: the send still carries an explicit empty policy
    /// (deny-all), which also keeps the sha-matched system prompt identical
    /// to every other policy-less scenario. To leave the field off the wire
    /// entirely, use [`Send::omit_functions`].
    pub(super) fn without_functions(self) -> Self {
        self
    }

    /// Omit `options.functions` from the wire request entirely, exercising
    /// the harness's own defaulting (deny-all; the configured baseline on an
    /// agent send) instead of an explicit empty policy. The rendered system
    /// prompt differs from the empty-policy template — match prompts by
    /// regex in scenarios using this.
    pub(super) fn omit_functions(mut self) -> Self {
        self.omit_functions = true;
        self
    }

    /// The send's `options.metadata` (e.g. `fs_scope`, whose root files the
    /// conversation into the project that owns that folder, D8). A root
    /// changes the runtime aid in the system prompt: match prompts by regex.
    pub(super) fn metadata(mut self, metadata: Value) -> Self {
        self.metadata = Some(metadata);
        self
    }

    /// Say that nobody sits in front of the message (`options.carry_on`), so the
    /// harness runs its failed answer again where that may pass.
    pub(super) fn carry_on(mut self) -> Self {
        self.carry_on = Some(true);
        self
    }

    /// Run the session as a directory agent profile (`options.agent`),
    /// resolved server-side from the run's `agents/*.md` fixtures.
    pub(super) fn agent(mut self, id: &str) -> Self {
        self.agent = Some(id.to_string());
        self
    }

    pub(super) fn allow_function(mut self, function: &ControlledFunction) -> Self {
        if !self
            .allowed_functions
            .contains(&function.target.function_id)
        {
            self.allowed_functions
                .push(function.target.function_id.clone());
        }
        self
    }

    /// Allow a function the scripted worker does NOT provide — a real engine
    /// or harness builtin (e.g. `harness::observe`) the scenario
    /// drives through the model.
    pub(super) fn allow_id(mut self, function_id: &str) -> Self {
        if !self.allowed_functions.iter().any(|id| id == function_id) {
            self.allowed_functions.push(function_id.to_string());
        }
        self
    }

    /// Deny a function id on top of the allow list. The template never renders
    /// the prompt's "Deny-listed on top" clause: match prompts by regex.
    pub(super) fn deny_id(mut self, function_id: &str) -> Self {
        if !self.denied_functions.iter().any(|id| id == function_id) {
            self.denied_functions.push(function_id.to_string());
        }
        self
    }

    /// Expose the harness's single `agent_call` wrapper while retaining
    /// the concrete target in the compiled allow-list. This is the public
    /// model surface for harness-owned functions such as `harness::spawn`.
    pub(super) fn agent_call(mut self) -> Self {
        self.expose = CompiledFunctionExposureV1::AgentCall;
        self
    }

    fn compile(self, scenario_id: &str, model: &ModelFixtureV1) -> CompiledSendV1 {
        CompiledSendV1 {
            session_id: "{{session_id}}".to_string(),
            message: self.message,
            model: model.id.clone(),
            provider: model.provider.clone(),
            idempotency_key: self
                .idempotency_key
                .unwrap_or_else(|| format!("{{{{run_id}}}}:{}", scenario_id.to_ascii_lowercase())),
            options: CompiledSendOptionsV1 {
                functions: (!self.omit_functions).then_some(CompiledFunctionPolicyV1 {
                    allow: self.allowed_functions,
                    deny: self.denied_functions,
                    expose: self.expose,
                }),
                agent: self.agent,
                metadata: self.metadata,
                carry_on: self.carry_on,
            },
        }
    }
}

#[derive(Clone)]
pub(super) struct ControlledFunction {
    target: ControlledTargetV1,
}

impl ControlledFunction {
    pub(super) fn new(function_id: &str, description: &str) -> Self {
        Self {
            target: ControlledTargetV1 {
                function_id: function_id.to_string(),
                description: description.to_string(),
                request_schema: serde_json::Map::new(),
                response: Value::Null,
                hold_response: false,
            },
        }
    }

    pub(super) fn request_schema(mut self, schema: Value) -> Self {
        self.target.request_schema = schema
            .as_object()
            .unwrap_or_else(|| panic!("controlled function schema must be an object: {schema}"))
            .clone();
        self
    }

    pub(super) fn returns_text(mut self, text: &str) -> Self {
        self.target.response = json!({
            "content": [{ "type": "text", "text": text }],
            "is_error": false
        });
        self
    }

    pub(super) fn returns_error(mut self, text: &str) -> Self {
        self.target.response = json!({
            "content": [{ "type": "text", "text": text }],
            "is_error": true
        });
        self
    }

    /// Answer every invocation with this exact value instead of a
    /// function-result envelope — e.g. a hook decision `{ "decision": "hold" }`
    /// when the function is bound as a harness hook.
    pub(super) fn returns_json(mut self, response: Value) -> Self {
        self.target.response = response;
        self
    }

    pub(super) fn hold_response(mut self) -> Self {
        self.target.hold_response = true;
        self
    }

    pub(super) fn id(&self) -> &str {
        &self.target.function_id
    }

    pub(super) fn tool(&self) -> Value {
        json!({
            "name": self.target.function_id,
            "description": self.target.description,
            "parameters": self.target.request_schema,
            "execution_mode": "sequential"
        })
    }
}

pub(super) struct Request {
    turn_request: bool,
    /// context-manager's summariser call (`router::chat` from
    /// `context::compact`), not a turn step: it carries no request id.
    summary: bool,
    /// The request names no provider.
    no_provider: bool,
    turn_steps: Option<Vec<u64>>,
    system_prompt: Option<JsonMatcherV1>,
    messages: Option<JsonMatcherV1>,
    tools: Option<JsonMatcherV1>,
    provider_options: Option<JsonMatcherV1>,
}

impl Request {
    pub(super) fn new() -> Self {
        Self {
            turn_request: false,
            summary: false,
            no_provider: false,
            turn_steps: None,
            system_prompt: None,
            messages: None,
            tools: None,
            provider_options: None,
        }
    }

    /// Require the request's `provider_options` to contain `expected` (e.g.
    /// the Claude Code account the harness resolved). Unset, the request must
    /// carry none.
    pub(super) fn provider_options_subset(mut self, expected: Value) -> Self {
        self.provider_options = Some(JsonMatcherV1::Subset {
            expected,
            normalize: None,
        });
        self
    }

    pub(super) fn turn_request(mut self) -> Self {
        self.turn_request = true;
        self
    }

    /// context-manager's summariser request (`context::compact`): no request
    /// id, a system prompt, one user message holding the transcript to
    /// summarise, no tools and no provider options. The scenario's `verify`
    /// reads what the transcript held from the router evidence.
    pub(super) fn summary() -> Self {
        Self {
            summary: true,
            system_prompt: Some(JsonMatcherV1::Regex {
                pattern: "(?s).+".into(),
            }),
            messages: Some(JsonMatcherV1::Subset {
                expected: json!([{ "role": "user", "content": [{ "type": "text" }] }]),
                normalize: None,
            }),
            tools: Some(JsonMatcherV1::Exact {
                expected: json!([]),
                normalize: None,
            }),
            ..Self::new()
        }
    }

    /// A send that names a model and no provider leaves the choice to the
    /// router: a schedule's in a chat of its own, for instance.
    pub(super) fn without_provider(mut self) -> Self {
        self.no_provider = true;
        self
    }

    pub(super) fn turn_request_step(self, step: u64) -> Self {
        self.turn_request_steps([step])
    }

    pub(super) fn turn_request_steps(mut self, steps: impl IntoIterator<Item = u64>) -> Self {
        let mut steps: Vec<_> = steps.into_iter().collect();
        steps.sort_unstable();
        steps.dedup();
        assert!(!steps.is_empty(), "at least one turn step is required");
        self.turn_request = true;
        self.turn_steps = Some(steps);
        self
    }

    pub(super) fn system_prompt_sha256(mut self, expected: &str) -> Self {
        self.system_prompt = Some(JsonMatcherV1::Sha256 {
            expected: expected.to_string(),
        });
        self
    }

    pub(super) fn system_prompt_regex(mut self, pattern: &str) -> Self {
        self.system_prompt = Some(JsonMatcherV1::Regex {
            pattern: pattern.to_string(),
        });
        self
    }

    pub(super) fn messages_exact(mut self, messages: impl IntoIterator<Item = Value>) -> Self {
        let messages: Vec<Value> = messages.into_iter().collect();
        let normalize = (0..messages.len())
            .map(|index| JsonNormalizerV1 {
                pointer: format!("/{index}/timestamp"),
                operation: NormalizerOperation::Delete,
            })
            .collect();
        self.messages = Some(JsonMatcherV1::Exact {
            expected: Value::Array(messages),
            normalize: Some(normalize),
        });
        self
    }

    /// Positional subset match over the assembled history: element `i` of
    /// `messages` is compared as a subset of history element `i` — pin the
    /// stable keys (`role`, `function_call_id`, `is_error`) of each entry and
    /// leave nondeterministic content (subscription ids, …) unmatched. The
    /// history must still have at least `messages.len()` entries.
    pub(super) fn messages_subset(mut self, messages: impl IntoIterator<Item = Value>) -> Self {
        self.messages = Some(JsonMatcherV1::Subset {
            expected: Value::Array(messages.into_iter().collect()),
            normalize: None,
        });
        self
    }

    pub(super) fn without_tools(mut self) -> Self {
        self.tools = Some(exact(json!([])));
        self
    }

    pub(super) fn tools_exact(mut self, tools: impl IntoIterator<Item = Value>) -> Self {
        self.tools = Some(exact(Value::Array(tools.into_iter().collect())));
        self
    }

    /// Native exposure publishes the harness's own tools (the intercepted
    /// observe controls of `observe::native_control_tools` and
    /// `harness::todo`) sorted by name with the registry functions this
    /// turn's policy allows, so they come AHEAD of a fixture's functions,
    /// whose run-id prefix sorts after `harness::`. Their descriptions and
    /// schemas live in the harness crate, which fixtures cannot import, so
    /// the leading harness functions are pinned by name while the registry functions
    /// that follow stay byte-exact. Still an exact match on the list as a
    /// whole: an unexpected extra tool keeps its prose and fails the
    /// comparison.
    pub(super) fn tools_exact_after_controls(
        mut self,
        controls: impl IntoIterator<Item = &'static str>,
        tools: impl IntoIterator<Item = Value>,
    ) -> Self {
        let controls: Vec<&str> = controls.into_iter().collect();
        let normalize = (0..controls.len())
            .flat_map(|index| {
                ["description", "parameters"].map(|field| JsonNormalizerV1 {
                    pointer: format!("/{index}/{field}"),
                    operation: NormalizerOperation::Delete,
                })
            })
            .collect::<Vec<_>>();
        let expected = controls
            .iter()
            .map(|name| json!({ "name": name, "execution_mode": "sequential" }))
            .chain(tools)
            .collect();
        self.tools = Some(JsonMatcherV1::Exact {
            expected: Value::Array(expected),
            normalize: Some(normalize),
        });
        self
    }

    pub(super) fn tools_subset(mut self, tools: impl IntoIterator<Item = Value>) -> Self {
        self.tools = Some(JsonMatcherV1::Subset {
            expected: Value::Array(tools.into_iter().collect()),
            normalize: None,
        });
        self
    }

    fn compile(self, model: &ModelFixtureV1, ordinal: u64) -> GenerationMatchV1 {
        assert!(
            self.turn_request || self.summary,
            "request id matcher is required"
        );
        let summary = self.summary;
        GenerationMatchV1 {
            writer_ref: JsonMatcherV1::Subset {
                expected: json!({ "direction": "write" }),
                normalize: None,
            },
            request_id: if summary {
                JsonMatcherV1::Absent
            } else {
                JsonMatcherV1::Regex {
                    pattern: self.turn_steps.map_or_else(
                        || {
                            if ordinal == 1 {
                                "^t_[0-9a-f]{32}:[0-9]+$".to_string()
                            } else {
                                format!("^t_[0-9a-f]{{32}}:{}$", ordinal - 1)
                            }
                        },
                        |steps| {
                            let suffix = steps
                                .iter()
                                .map(u64::to_string)
                                .collect::<Vec<_>>()
                                .join("|");
                            if steps.len() == 1 {
                                format!("^t_[0-9a-f]{{32}}:{suffix}$")
                            } else {
                                format!("^t_[0-9a-f]{{32}}:(?:{suffix})$")
                            }
                        },
                    ),
                }
            },
            model: exact(json!(model.id)),
            provider: if self.no_provider {
                JsonMatcherV1::Absent
            } else {
                exact(json!(model.provider))
            },
            system_prompt: self
                .system_prompt
                .expect("system prompt matcher is required"),
            messages: self.messages.expect("message matcher is required"),
            tools: self.tools.expect("tool matcher is required"),
            response_format: JsonMatcherV1::Absent,
            thinking_level: JsonMatcherV1::Absent,
            max_output_tokens: JsonMatcherV1::Absent,
            provider_options: self.provider_options.unwrap_or(JsonMatcherV1::Absent),
            metadata: JsonMatcherV1::Absent,
        }
    }
}

pub(super) struct Generation {
    ordinal: u64,
    request: Option<Request>,
    response: Option<Response>,
    parked_message: Option<String>,
    failure: Option<String>,
    captures: Vec<(String, String)>,
    gate: Option<String>,
    limit_resets_in_ms: Option<u64>,
}

impl Generation {
    pub(super) fn new(ordinal: u64) -> Self {
        Self {
            ordinal,
            request: None,
            response: None,
            parked_message: None,
            failure: None,
            captures: Vec::new(),
            gate: None,
            limit_resets_in_ms: None,
        }
    }

    /// Capture a runtime value from this generation's matched request: the
    /// regex's first group is stored under `name`, and later frames may echo
    /// it as `[[cap:<name>]]` — e.g. a `sub_…` subscription id from a
    /// registration function_result in the history.
    ///
    /// Authored by no checked-in fixture right now (INT-008, the scenario the
    /// serve-time capture engine was built for, died with the lineage
    /// unregister grant); the engine stays tested in `types::script`, and this
    /// remains its authoring surface for the next runtime-id scenario.
    #[allow(dead_code)]
    pub(super) fn capture(mut self, name: &str, pattern: &str) -> Self {
        self.captures.push((name.to_string(), pattern.to_string()));
        self
    }

    pub(super) fn expect(mut self, request: Request) -> Self {
        self.request = Some(request);
        self
    }

    pub(super) fn respond(mut self, response: Response) -> Self {
        self.response = Some(response);
        self
    }

    /// Before this generation resolves, steer the scenario session with
    /// `text`. Because the harness is blocked awaiting this generation (turn
    /// `Running`), the message parks durably in the turn's queue before the
    /// generation's outcome — streamed frames or a scripted failure —
    /// proceeds.
    pub(super) fn parked_message(mut self, text: &str) -> Self {
        self.parked_message = Some(text.to_string());
        self
    }

    /// Instead of streaming, fail this generation with a handler error. The
    /// harness treats a router handler error as permanent and finalizes the
    /// turn `failed` WITHOUT the completed path's steering check — the only
    /// deterministic public-path route into the finalize drain with a parked
    /// message present (a park during a *completing* terminal generation is
    /// always seen first by the steering check and delivered by an advance).
    pub(super) fn fails(mut self, message: &str) -> Self {
        self.failure = Some(message.to_string());
        self
    }

    /// Hold the router call after it matches and before it emits any frame.
    /// The runner releases the named gate as part of a synchronized
    /// intervention.
    pub(super) fn gate(mut self, name: &str) -> Self {
        assert!(!name.is_empty(), "generation gate name must not be empty");
        self.gate = Some(name.to_string());
        self
    }

    /// The [`Response::usage_limit`] it fails at ends `after_ms` after it was served.
    pub(super) fn limit_resets_in_ms(mut self, after_ms: u64) -> Self {
        self.limit_resets_in_ms = Some(after_ms);
        self
    }

    fn compile(self, model: &ModelFixtureV1) -> ScriptedGenerationV1 {
        let (frames, response) = match (self.response, &self.failure) {
            (Some(response), None) => response.compile(model, self.ordinal),
            (None, Some(message)) => (Vec::new(), failure_response(model, message)),
            _ => panic!("generation needs exactly one of respond/fails"),
        };
        ScriptedGenerationV1 {
            ordinal: self.ordinal,
            match_: self
                .request
                .expect("generation request is required")
                .compile(model, self.ordinal),
            captures: self
                .captures
                .into_iter()
                .map(|(name, pattern)| crate::types::script::CaptureV1 { name, pattern })
                .collect(),
            frames,
            response,
            limit_resets_in_ms: self.limit_resets_in_ms,
            on_serve: self.parked_message.map(|message| ServeEffectV1 {
                steer: SteerSendV1 {
                    session_id: "{{session_id}}".to_string(),
                    message,
                },
            }),
            gate: self.gate.map(|name| ServeGateV1 { name }),
            failure: self.failure,
        }
    }
}

pub(super) struct Response {
    kind: ResponseKind,
    usage: Usage,
}

/// The call a cut stream leaves behind: what streamed, and what the provider
/// salvaged from it.
pub(super) struct TruncatedCall<'a> {
    pub(super) call_id: &'a str,
    pub(super) function: &'a ControlledFunction,
    /// The argument bytes delivered before the cut, as the delta frame.
    pub(super) argument_delta: &'a str,
    /// The provider's degraded arguments (`_partial` or `_raw`).
    pub(super) degraded_arguments: Value,
}

enum ResponseKind {
    StartupError {
        message: String,
        kind: ErrorKind,
        details: Option<ErrorDetails>,
    },
    StreamedText {
        text: String,
        chunks: Vec<String>,
    },
    Text(String),
    FunctionCall {
        call_id: String,
        function_id: String,
        arguments: Value,
    },
    FunctionCalls {
        calls: Vec<(String, String, Value)>,
    },
    TextAndFunctionCall {
        text: String,
        call_id: String,
        function_id: String,
        arguments: Value,
    },
    TerminalError {
        text: String,
        chunks: Vec<String>,
        message: String,
        kind: ErrorKind,
    },
    TruncatedFunctionCall {
        text: String,
        call_id: String,
        function_id: String,
        argument_delta: String,
        degraded_arguments: Value,
        message: String,
    },
}

impl Response {
    /// An accepted stream that sends only keepalives before failing.
    pub(super) fn startup_error(message: &str, kind: ErrorKind) -> Self {
        Self {
            kind: ResponseKind::StartupError {
                message: message.to_string(),
                kind,
                details: None,
            },
            usage: usage(0, 0),
        }
    }

    /// The account's usage limit before the first token: a `rate_limited`
    /// whose `error_details` say it is the limit of `window` (D147), on both
    /// the error frame and the RPC response.
    pub(super) fn usage_limit(message: &str, window: &str, resets_at_ms: u64) -> Self {
        Self {
            kind: ResponseKind::StartupError {
                message: message.to_string(),
                kind: ErrorKind::RateLimited,
                details: Some(ErrorDetails {
                    usage_limit: true,
                    window: Some(window.to_string()),
                    resets_at_ms: Some(resets_at_ms),
                }),
            },
            usage: usage(0, 0),
        }
    }

    pub(super) fn streamed_text<I, S>(
        text: &str,
        chunks: I,
        input_tokens: u64,
        output_tokens: u64,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            kind: ResponseKind::StreamedText {
                text: text.to_string(),
                chunks: chunks.into_iter().map(Into::into).collect(),
            },
            usage: usage(input_tokens, output_tokens),
        }
    }

    pub(super) fn text(text: &str, input_tokens: u64, output_tokens: u64) -> Self {
        Self {
            kind: ResponseKind::Text(text.to_string()),
            usage: usage(input_tokens, output_tokens),
        }
    }

    /// Stream a partial text response through keepalive noise, then terminate
    /// with the router's authoritative error frame and failed RPC response.
    pub(super) fn terminal_error_after_text<I, S>(
        text: &str,
        chunks: I,
        message: &str,
        kind: ErrorKind,
        input_tokens: u64,
        output_tokens: u64,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            kind: ResponseKind::TerminalError {
                text: text.to_string(),
                chunks: chunks.into_iter().map(Into::into).collect(),
                message: message.to_string(),
                kind,
            },
            usage: usage(input_tokens, output_tokens),
        }
    }

    /// A body cut mid-arguments: text, an open call, the argument bytes the
    /// stream delivered, then one transient error whose partial carries the
    /// call with the provider's degraded arguments.
    pub(super) fn truncated_function_call(
        text: &str,
        cut: TruncatedCall<'_>,
        message: &str,
        input_tokens: u64,
        output_tokens: u64,
    ) -> Self {
        Self {
            kind: ResponseKind::TruncatedFunctionCall {
                text: text.to_string(),
                call_id: cut.call_id.to_string(),
                function_id: cut.function.id().to_string(),
                argument_delta: cut.argument_delta.to_string(),
                degraded_arguments: cut.degraded_arguments,
                message: message.to_string(),
            },
            usage: usage(input_tokens, output_tokens),
        }
    }

    pub(super) fn function_call(
        call_id: &str,
        function: &ControlledFunction,
        arguments: Value,
        input_tokens: u64,
        output_tokens: u64,
    ) -> Self {
        Self::function_call_raw(
            call_id,
            function.id(),
            arguments,
            input_tokens,
            output_tokens,
        )
    }

    /// A scripted call to a function id the scripted worker does not own —
    /// a real engine/harness builtin (pair with [`Send::allow_id`]).
    pub(super) fn function_call_raw(
        call_id: &str,
        function_id: &str,
        arguments: Value,
        input_tokens: u64,
        output_tokens: u64,
    ) -> Self {
        Self {
            kind: ResponseKind::FunctionCall {
                call_id: call_id.to_string(),
                function_id: function_id.to_string(),
                arguments,
            },
            usage: usage(input_tokens, output_tokens),
        }
    }

    /// One assistant message with reply text and then one call, the shape
    /// of a reply that also updates the conversation's description.
    pub(super) fn text_and_function_call_raw(
        text: &str,
        call_id: &str,
        function_id: &str,
        arguments: Value,
        input_tokens: u64,
        output_tokens: u64,
    ) -> Self {
        Self {
            kind: ResponseKind::TextAndFunctionCall {
                text: text.to_string(),
                call_id: call_id.to_string(),
                function_id: function_id.to_string(),
                arguments,
            },
            usage: usage(input_tokens, output_tokens),
        }
    }

    /// Compile one assistant message containing several function calls. This
    /// is used by the stop-cascade fixture so both child checkpoints exist
    /// before the root enters its held generation.
    pub(super) fn function_calls_raw(
        calls: Vec<(&str, &str, Value)>,
        input_tokens: u64,
        output_tokens: u64,
    ) -> Self {
        assert!(!calls.is_empty(), "a function-call response needs one call");
        Self {
            kind: ResponseKind::FunctionCalls {
                calls: calls
                    .into_iter()
                    .map(|(call_id, function_id, arguments)| {
                        (call_id.to_string(), function_id.to_string(), arguments)
                    })
                    .collect(),
            },
            usage: usage(input_tokens, output_tokens),
        }
    }

    fn compile(
        self,
        model: &ModelFixtureV1,
        ordinal: u64,
    ) -> (Vec<AssistantMessageEvent>, RouterChatResponse) {
        let usage = self.usage;
        let timestamp = i64::try_from(ordinal).expect("generation ordinal fits i64");
        let (frames, stop_reason, ok, error) = match self.kind {
            ResponseKind::StreamedText { text, chunks } => (
                streamed_text_frames(&text, &chunks, &usage, model, timestamp),
                StopReason::End,
                true,
                None,
            ),
            ResponseKind::Text(text) => (
                vec![AssistantMessageEvent::Done {
                    message: assistant_message(
                        vec![ContentBlock::Text { text }],
                        StopReason::End,
                        Some(usage.clone()),
                        model,
                        timestamp,
                    ),
                }],
                StopReason::End,
                true,
                None,
            ),
            ResponseKind::FunctionCall {
                call_id,
                function_id,
                arguments,
            } => (
                vec![AssistantMessageEvent::Done {
                    message: assistant_message(
                        vec![ContentBlock::FunctionCall {
                            id: call_id,
                            function_id,
                            arguments,
                        }],
                        StopReason::FunctionCall,
                        Some(usage.clone()),
                        model,
                        timestamp,
                    ),
                }],
                StopReason::FunctionCall,
                true,
                None,
            ),
            ResponseKind::FunctionCalls { calls } => (
                vec![AssistantMessageEvent::Done {
                    message: assistant_message(
                        calls
                            .into_iter()
                            .map(|(id, function_id, arguments)| ContentBlock::FunctionCall {
                                id,
                                function_id,
                                arguments,
                            })
                            .collect(),
                        StopReason::FunctionCall,
                        Some(usage.clone()),
                        model,
                        timestamp,
                    ),
                }],
                StopReason::FunctionCall,
                true,
                None,
            ),
            ResponseKind::TextAndFunctionCall {
                text,
                call_id,
                function_id,
                arguments,
            } => (
                vec![AssistantMessageEvent::Done {
                    message: assistant_message(
                        vec![
                            ContentBlock::Text { text },
                            ContentBlock::FunctionCall {
                                id: call_id,
                                function_id,
                                arguments,
                            },
                        ],
                        StopReason::FunctionCall,
                        Some(usage.clone()),
                        model,
                        timestamp,
                    ),
                }],
                StopReason::FunctionCall,
                true,
                None,
            ),
            ResponseKind::StartupError {
                message,
                kind,
                details,
            } => {
                let mut error = assistant_message(
                    Vec::new(),
                    StopReason::Error,
                    Some(usage.clone()),
                    model,
                    timestamp,
                );
                error.error_message = Some(message.clone());
                error.error_kind = Some(kind);
                error.error_details = details.clone();
                (
                    vec![
                        AssistantMessageEvent::Start {
                            partial: assistant_message(
                                Vec::new(),
                                StopReason::End,
                                None,
                                model,
                                timestamp,
                            ),
                        },
                        AssistantMessageEvent::Ping,
                        AssistantMessageEvent::Error { error },
                    ],
                    StopReason::Error,
                    false,
                    Some(ErrorShape {
                        code: error_kind_code(kind).to_string(),
                        message,
                        error_details: details,
                    }),
                )
            }
            ResponseKind::TerminalError {
                text,
                chunks,
                message,
                kind,
            } => (
                streamed_error_frames(&text, &chunks, &message, kind, &usage, model, timestamp),
                StopReason::Error,
                false,
                Some(ErrorShape {
                    code: error_kind_code(kind).to_string(),
                    message,
                    error_details: None,
                }),
            ),
            ResponseKind::TruncatedFunctionCall {
                text,
                call_id,
                function_id,
                argument_delta,
                degraded_arguments,
                message,
            } => (
                truncated_function_call_frames(
                    &text,
                    &call_id,
                    &function_id,
                    &argument_delta,
                    degraded_arguments,
                    &message,
                    &usage,
                    model,
                    timestamp,
                ),
                StopReason::Error,
                false,
                Some(ErrorShape {
                    code: error_kind_code(ErrorKind::Transient).to_string(),
                    message,
                    error_details: None,
                }),
            ),
        };
        let response = RouterChatResponse {
            ok,
            provider: model.provider.clone(),
            model: model.id.clone(),
            stop_reason: Some(stop_reason),
            usage: Some(usage),
            error,
        };
        (frames, response)
    }
}

pub(super) struct Message;

impl Message {
    pub(super) fn user(text: &str) -> Value {
        json!({
            "role": "user",
            "content": [{ "type": "text", "text": text }]
        })
    }

    pub(super) fn function_call(
        call_id: &str,
        function: &ControlledFunction,
        arguments: Value,
        model: &ModelFixtureV1,
        input_tokens: u64,
        output_tokens: u64,
    ) -> Value {
        json!({
            "role": "assistant",
            "content": [{
                "type": "function_call",
                "id": call_id,
                "function_id": function.id(),
                "arguments": arguments
            }],
            "stop_reason": "function_call",
            "model": model.id,
            "provider": model.provider,
            "usage": usage(input_tokens, output_tokens)
        })
    }

    pub(super) fn function_calls<'a>(
        calls: impl IntoIterator<Item = (&'a str, &'a ControlledFunction, Value)>,
        model: &ModelFixtureV1,
        input_tokens: u64,
        output_tokens: u64,
    ) -> Value {
        json!({
            "role": "assistant",
            "content": calls
                .into_iter()
                .map(|(id, function, arguments)| json!({
                    "type": "function_call",
                    "id": id,
                    "function_id": function.id(),
                    "arguments": arguments
                }))
                .collect::<Vec<_>>(),
            "stop_reason": "function_call",
            "model": model.id,
            "provider": model.provider,
            "usage": usage(input_tokens, output_tokens)
        })
    }

    pub(super) fn assistant_text(
        text: &str,
        model: &ModelFixtureV1,
        input_tokens: u64,
        output_tokens: u64,
    ) -> Value {
        json!({
            "role": "assistant",
            "content": [{ "type": "text", "text": text }],
            "stop_reason": "end",
            "model": model.id,
            "provider": model.provider,
            "usage": usage(input_tokens, output_tokens)
        })
    }

    pub(super) fn function_result(
        call_id: &str,
        function: &ControlledFunction,
        text: &str,
    ) -> Value {
        json!({
            "role": "function_result",
            "function_call_id": call_id,
            "function_id": function.id(),
            "content": [{ "type": "text", "text": text }],
            "details": function.target.response,
            "is_error": false
        })
    }
}

pub(super) struct Tool;

impl Tool {
    pub(super) fn named(name: &str) -> Value {
        json!({ "name": name })
    }
}

/// The response slot of a scripted-failure generation. Never sent — the
/// router fails the call before responding — but kept honest in the fixture.
fn failure_response(model: &ModelFixtureV1, message: &str) -> RouterChatResponse {
    RouterChatResponse {
        ok: false,
        provider: model.provider.clone(),
        model: model.id.clone(),
        stop_reason: None,
        usage: None,
        error: Some(ErrorShape {
            code: "scripted_failure".to_string(),
            message: message.to_string(),
            error_details: None,
        }),
    }
}

fn usage(input: u64, output: u64) -> Usage {
    Usage {
        input: Some(input),
        output: Some(output),
        ..Default::default()
    }
}

fn exact(expected: Value) -> JsonMatcherV1 {
    JsonMatcherV1::Exact {
        expected,
        normalize: None,
    }
}

fn assistant_message(
    content: Vec<ContentBlock>,
    stop_reason: StopReason,
    usage: Option<Usage>,
    model: &ModelFixtureV1,
    timestamp: i64,
) -> AssistantMessage {
    AssistantMessage {
        role: AssistantRoleTag::Assistant,
        content,
        stop_reason,
        native_stop_reason: None,
        error_message: None,
        error_kind: None,
        error_details: None,
        warnings: None,
        usage,
        model: model.id.clone(),
        provider: model.provider.clone(),
        timestamp,
    }
}

fn streamed_text_frames(
    text: &str,
    chunks: &[String],
    usage: &Usage,
    model: &ModelFixtureV1,
    timestamp: i64,
) -> Vec<AssistantMessageEvent> {
    let final_message = assistant_message(
        vec![ContentBlock::Text {
            text: text.to_string(),
        }],
        StopReason::End,
        Some(usage.clone()),
        model,
        timestamp,
    );
    if chunks.is_empty() {
        return vec![AssistantMessageEvent::Done {
            message: final_message,
        }];
    }
    let mut frames = vec![
        AssistantMessageEvent::Start {
            partial: assistant_message(Vec::new(), StopReason::End, None, model, timestamp),
        },
        AssistantMessageEvent::TextStart {
            partial: assistant_message(
                vec![ContentBlock::Text {
                    text: String::new(),
                }],
                StopReason::End,
                None,
                model,
                timestamp,
            ),
        },
    ];
    frames.extend(
        chunks
            .iter()
            .cloned()
            .map(|delta| AssistantMessageEvent::TextDelta {
                partial: None,
                delta,
            }),
    );
    frames.extend([
        AssistantMessageEvent::TextEnd {
            partial: assistant_message(
                vec![ContentBlock::Text {
                    text: text.to_string(),
                }],
                StopReason::End,
                None,
                model,
                timestamp,
            ),
        },
        AssistantMessageEvent::Usage {
            usage: usage.clone(),
        },
        AssistantMessageEvent::Stop {
            stop_reason: StopReason::End,
            error_message: None,
            error_kind: None,
        },
        AssistantMessageEvent::Done {
            message: final_message,
        },
    ]);
    frames
}

fn streamed_error_frames(
    text: &str,
    chunks: &[String],
    message: &str,
    kind: ErrorKind,
    usage: &Usage,
    model: &ModelFixtureV1,
    timestamp: i64,
) -> Vec<AssistantMessageEvent> {
    let mut error = assistant_message(
        vec![ContentBlock::Text {
            text: text.to_string(),
        }],
        StopReason::Error,
        Some(usage.clone()),
        model,
        timestamp,
    );
    error.error_message = Some(message.to_string());
    error.error_kind = Some(kind);

    let mut frames = vec![
        AssistantMessageEvent::Start {
            partial: assistant_message(Vec::new(), StopReason::End, None, model, timestamp),
        },
        AssistantMessageEvent::TextStart {
            partial: assistant_message(
                vec![ContentBlock::Text {
                    text: String::new(),
                }],
                StopReason::End,
                None,
                model,
                timestamp,
            ),
        },
    ];
    for (index, delta) in chunks.iter().cloned().enumerate() {
        frames.push(AssistantMessageEvent::TextDelta {
            partial: None,
            delta,
        });
        if index + 1 < chunks.len() {
            frames.push(AssistantMessageEvent::Ping);
        }
    }
    frames.extend([
        AssistantMessageEvent::TextEnd {
            partial: assistant_message(
                vec![ContentBlock::Text {
                    text: text.to_string(),
                }],
                StopReason::End,
                None,
                model,
                timestamp,
            ),
        },
        AssistantMessageEvent::Usage {
            usage: usage.clone(),
        },
        AssistantMessageEvent::Stop {
            stop_reason: StopReason::Error,
            error_message: Some(message.to_string()),
            error_kind: Some(kind),
        },
        AssistantMessageEvent::Ping,
        AssistantMessageEvent::Error { error },
    ]);
    frames
}

#[allow(clippy::too_many_arguments)]
fn truncated_function_call_frames(
    text: &str,
    call_id: &str,
    function_id: &str,
    argument_delta: &str,
    degraded_arguments: Value,
    message: &str,
    usage: &Usage,
    model: &ModelFixtureV1,
    timestamp: i64,
) -> Vec<AssistantMessageEvent> {
    let text_block = ContentBlock::Text {
        text: text.to_string(),
    };
    let open_call = ContentBlock::FunctionCall {
        id: call_id.to_string(),
        function_id: function_id.to_string(),
        arguments: json!({}),
    };
    let mut error = assistant_message(
        vec![
            text_block.clone(),
            ContentBlock::FunctionCall {
                id: call_id.to_string(),
                function_id: function_id.to_string(),
                arguments: degraded_arguments,
            },
        ],
        StopReason::Error,
        Some(usage.clone()),
        model,
        timestamp,
    );
    error.error_message = Some(message.to_string());
    error.error_kind = Some(ErrorKind::Transient);

    vec![
        AssistantMessageEvent::Start {
            partial: assistant_message(Vec::new(), StopReason::End, None, model, timestamp),
        },
        AssistantMessageEvent::TextStart {
            partial: assistant_message(
                vec![ContentBlock::Text {
                    text: String::new(),
                }],
                StopReason::End,
                None,
                model,
                timestamp,
            ),
        },
        AssistantMessageEvent::TextDelta {
            partial: None,
            delta: text.to_string(),
        },
        AssistantMessageEvent::TextEnd {
            partial: assistant_message(
                vec![text_block.clone()],
                StopReason::End,
                None,
                model,
                timestamp,
            ),
        },
        AssistantMessageEvent::FunctioncallStart {
            partial: assistant_message(
                vec![text_block, open_call],
                StopReason::End,
                None,
                model,
                timestamp,
            ),
        },
        AssistantMessageEvent::FunctioncallDelta {
            partial: None,
            delta: argument_delta.to_string(),
            id: call_id.to_string(),
        },
        AssistantMessageEvent::Ping,
        AssistantMessageEvent::Error { error },
    ]
}

fn error_kind_code(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::AuthExpired => "auth_expired",
        ErrorKind::RateLimited => "rate_limited",
        ErrorKind::ContextOverflow => "context_overflow",
        ErrorKind::Transient => "transient",
        ErrorKind::Permanent => "permanent",
    }
}

fn system_prompt(allowed_functions: &[String], model: &str) -> String {
    let base = DEFAULT_SYSTEM_PROMPT
        .strip_suffix('\n')
        .unwrap_or(DEFAULT_SYSTEM_PROMPT);
    let policy = if allowed_functions.is_empty() {
        "Function dispatch is entirely disabled this turn — do not call any function.".to_string()
    } else {
        // Scenario allow lists are exact ids with no deny list, so `contains`
        // matches the harness policy matcher here.
        let observe = if allowed_functions.iter().any(|id| id == "harness::observe") {
            ""
        } else {
            " harness::observe is not available in this turn, so the guidance to observe future \
             work and not to poll does not apply: if an outcome depends on future events, wait for \
             it inside your allowed calls before you end the turn."
        };
        format!(
            "Your dispatch policy allows ONLY these functions: {}. This narrowed-policy \
             instruction OVERRIDES the general discovery requirement for this turn: call the \
             listed target ids directly when the task already supplies their arguments. Anything \
             else — including discovery (engine::functions::list / ::info) unless listed above — \
             is denied. Do not probe: if the task genuinely needs an unlisted function or an \
             unknown contract, report that blocker and finish.{observe}",
            ALLOWED_FUNCTIONS_MARKER
        )
    };
    // The response-language line sits between the session id and the policy,
    // exactly where the harness's runtime context puts it (the working
    // directory, between them in production, is off in this stack). The
    // co-author line closes it: `co_author` defaults on (MOT-5364).
    format!(
        "{base}\n\nYour session id is {{{{session_id}}}}.\n{RESPONSE_LANGUAGE_MARKER}{policy}\n\
         End every git commit message you write with a blank line, then the trailer \
         `Co-authored-by: iii harness ({model}) <noreply@iii.dev>`."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamed_response_has_one_terminal_frame() {
        let model = Model::scripted("fixture-model");
        let (frames, response) =
            Response::streamed_text("complete", ["com", "plete"], 2, 1).compile(&model, 1);
        assert_eq!(frames.iter().filter(|frame| frame.is_terminal()).count(), 1);
        assert!(frames.last().unwrap().is_terminal());
        assert_eq!(response.stop_reason, Some(StopReason::End));
    }

    #[test]
    fn adversarial_terminal_error_keeps_partial_and_has_one_terminal_frame() {
        let model = Model::scripted("fixture-model");
        let (frames, response) = Response::terminal_error_after_text(
            "partial answer",
            ["partial ", "answer"],
            "provider disappeared after content",
            ErrorKind::Permanent,
            5,
            2,
        )
        .compile(&model, 1);

        assert_eq!(frames.iter().filter(|frame| frame.is_terminal()).count(), 1);
        assert!(
            frames
                .iter()
                .filter(|frame| matches!(frame, AssistantMessageEvent::Ping))
                .count()
                >= 2
        );
        let Some(AssistantMessageEvent::Error { error }) = frames.last() else {
            panic!("terminal frame must be error")
        };
        assert_eq!(error.stop_reason, StopReason::Error);
        assert_eq!(error.error_kind, Some(ErrorKind::Permanent));
        assert_eq!(
            error.error_message.as_deref(),
            Some("provider disappeared after content")
        );
        assert_eq!(
            error.content,
            vec![ContentBlock::Text {
                text: "partial answer".to_string()
            }]
        );
        assert!(!response.ok);
        assert_eq!(response.stop_reason, Some(StopReason::Error));
        assert_eq!(
            response.error.as_ref().map(|error| error.code.as_str()),
            Some("permanent")
        );
    }

    #[test]
    fn controlled_function_uses_one_contract_for_tool_and_target() {
        let function = ControlledFunction::new("{{run_id}}::record", "Record value")
            .request_schema(json!({ "type": "object" }))
            .returns_text("recorded");
        let tool = function.tool();
        let fixture = Scenario::new(
            "INT-DSL",
            "dsl",
            "DSL fixture",
            ScenarioDriver::Direct,
            Model::scripted("fixture-model"),
        )
        .send(Send::message("test").allow_function(&function))
        .function(function.clone())
        .generation(
            Generation::new(1)
                .expect(
                    Request::new()
                        .turn_request()
                        .system_prompt_sha256("{{system_prompt_sha256}}")
                        .messages_exact([Message::user("test")])
                        .tools_exact([function.tool()]),
                )
                .respond(Response::text("done", 1, 1)),
        )
        .verify(|_| Ok(()))
        .build();
        let target = fixture.scenario.target.unwrap();
        assert_eq!(tool["name"], target.function_id);
        assert_eq!(
            tool["parameters"],
            Value::Object(target.request_schema.clone())
        );
        assert_eq!(function.target.response, target.response);
    }
}
