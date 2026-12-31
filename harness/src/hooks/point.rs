//! iii's hook points, each defined once: its name, its function, what an
//! observer may answer, what a failing observer means, and its input. The
//! rest of the harness, `harness::hooks::list` and the tests read this table,
//! so a new point is one entry here plus the place that runs it.
//!
//! A name says when the point runs: `pre-<moment>` before it, where an
//! observer may still stop it, and `post-<moment>` after it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    CallRefusedInput, FileChangeInput, FolderChangeInput, FolderOpenedInput, ModelSwitchInput,
    PostCallBatchInput, PostCallInput, PostGenerateInput, PostInstallInput, PostSessionStartInput,
    PostTurnInput, PreCallInput, PreCommandInput, PreCompactInput, PreGenerateInput,
    PreMessageShownInput, PreSubagentInput, PreTaskInput, PreTurnInput, TurnFailedInput,
};
use crate::surface::schema_value;

pub const ON_POST_INSTALL_FN: &str = "harness::hook::on-post-install";
pub const ON_PRE_COMMAND_FN: &str = "harness::hook::on-pre-command";
pub const ON_PRE_MODEL_SWITCH_FN: &str = "harness::hook::on-pre-model-switch";
pub const ON_POST_MODEL_SWITCH_FN: &str = "harness::hook::on-post-model-switch";
pub const ON_PRE_TURN_FN: &str = "harness::hook::on-pre-turn";
pub const ON_POST_SESSION_START_FN: &str = "harness::hook::on-post-session-start";
pub const ON_POST_FILE_CHANGE_FN: &str = "harness::hook::on-post-file-change";
pub const ON_POST_FOLDER_OPENED_FN: &str = "harness::hook::on-post-folder-opened";
pub const ON_PRE_GENERATE_FN: &str = "harness::hook::on-pre-generate";
pub const ON_POST_GENERATE_FN: &str = "harness::hook::on-post-generate";
pub const ON_PRE_CALL_FN: &str = "harness::hook::on-pre-call";
pub const ON_POST_CALL_FN: &str = "harness::hook::on-post-call";
pub const ON_POST_CALL_BATCH_FN: &str = "harness::hook::on-post-call-batch";
pub const ON_POST_CALL_REFUSED_FN: &str = "harness::hook::on-post-call-refused";
pub const ON_POST_FOLDER_CHANGE_FN: &str = "harness::hook::on-post-folder-change";
pub const ON_PRE_MESSAGE_SHOWN_FN: &str = "harness::hook::on-pre-message-shown";
pub const ON_PRE_SUBAGENT_FN: &str = "harness::hook::on-pre-subagent";
pub const ON_PRE_TASK_CREATE_FN: &str = "harness::hook::on-pre-task-create";
pub const ON_PRE_TASK_COMPLETE_FN: &str = "harness::hook::on-pre-task-complete";
pub const ON_POST_TURN_FN: &str = "harness::hook::on-post-turn";
pub const ON_POST_TURN_FAILED_FN: &str = "harness::hook::on-post-turn-failed";
pub const ON_PRE_COMPACT_FN: &str = "harness::hook::on-pre-compact";

/// What an observer of a hook point may answer besides `continue`. A point
/// with none is watched only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HookAnswer {
    /// `decision: deny`: what was about to happen does not. After a call: its
    /// result is withheld.
    Deny,
    /// `decision: hold`: it waits until the holder releases it.
    Hold,
    /// `mutations`: it goes on with something changed.
    Mutate,
}

/// One row of the table.
struct HookSpec {
    function_id: &'static str,
    /// The `point` of the hook input: the function's name in snake_case.
    name: &'static str,
    answers: &'static [HookAnswer],
    /// The default `on_error`: whether an observer that fails denies.
    fail_closed: bool,
    description: &'static str,
    input_format: fn() -> Value,
}

macro_rules! hook_points {
    ($($(#[$doc:meta])* $point:ident => $spec:expr,)+) => {
        /// A hook point, in the order a turn reaches them.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum HookPoint {
            $($(#[$doc])* $point,)+
        }

        impl HookPoint {
            const ALL: &'static [HookPoint] = &[$(HookPoint::$point,)+];

            fn spec(self) -> HookSpec {
                match self {
                    $(HookPoint::$point => $spec,)+
                }
            }
        }
    };
}

hook_points! {
    PostInstall => HookSpec {
        function_id: ON_POST_INSTALL_FN,
        name: "post_install",
        answers: &[],
        fail_closed: false,
        description: "Hook: once per installation, to prepare the machine or a test run: install a tool, pull an image, fill a database. Needs no conversation, and neither the harness's start nor a turn waits for it. A target runs when the harness starts or when its observer is added later, one after another in priority order; once it finished without an error it does not run again until the observer's args name another `version`. Must be safe to repeat: one that failed, denied or ran out of time is called again at the next start or when it is observed again. Set timeout_ms to what the work needs (5 minutes otherwise, at most 10). The args `sessions` and `functions` do not apply. Each observer's target is called with { point, own_namespace, version?, first }, `first` being false when it already ran here with another version; what it answers is not used.",
        input_format: schema_value::<PostInstallInput>,
    },
    PreCommand => HookSpec {
        function_id: ON_PRE_COMMAND_FN,
        name: "pre_command",
        answers: &[HookAnswer::Deny],
        fail_closed: true,
        description: "Synchronous hook: before a harness::send whose message starts with a slash command (`/compact keep the ids`) does anything, in iii or in another harness, whether the harness carries the command out or the agent reads it. May deny, which refuses the send with command_refused and stores nothing. Words said aloud are no command, and neither is a path of several parts (`/etc/hosts`); any other first word after a slash counts, known or not. A direct harness::compact is no command either; on-pre-compact sees it. Each matching observer's target is called with { point, session_id?, turn_id?, step?, depth?, metadata?, own_namespace, agent_id? }, the turn being the conversation's latest in iii, plus `command` { name, arguments?, harness }; the harness gets back the merged outcome { decision, reason? }.",
        input_format: schema_value::<PreCommandInput>,
    },
    PreModelSwitch => HookSpec {
        function_id: ON_PRE_MODEL_SWITCH_FN,
        name: "pre_model_switch",
        answers: &[HookAnswer::Deny],
        fail_closed: true,
        description: "Synchronous hook: before a harness::send, or a harness::spawn that names an existing session, gives an iii conversation between turns another model than its last turn had. May deny, which refuses the call with model_switch_refused and starts nothing. A message that joins a running turn keeps that turn's model and does not ask. The first turn of a copied conversation asks too, compared with the model of the copy's last reply. A compaction names its own model, so a rule about models observes on-pre-compact (`compact.model`) too. Each matching observer's target is called with the hook input, the turn being the conversation's last one (for a copy, that of the conversation it was copied from; `turn_id` is empty when no turn of that one is left), plus `switch` { from, to }, each { model, provider? }; the harness gets back the merged outcome { decision, reason? }.",
        input_format: schema_value::<ModelSwitchInput>,
    },
    PostModelSwitch => HookSpec {
        function_id: ON_POST_MODEL_SWITCH_FN,
        name: "post_model_switch",
        answers: &[],
        fail_closed: false,
        description: "Hook: after an iii conversation's new turn took another model than its last one had, or a copied conversation's first turn another than wrote the copy's last reply, whatever started it. Observe only, and the turn does not wait for it. Each matching observer's target is called with the hook input of the new turn plus `switch` { from, to }, each { model, provider? }.",
        input_format: schema_value::<ModelSwitchInput>,
    },
    PreTurn => HookSpec {
        function_id: ON_PRE_TURN_FN,
        name: "pre_turn",
        answers: &[HookAnswer::Deny],
        fail_closed: true,
        description: "Synchronous hook: first step of a turn, before any model spend. May veto. Observe it with args { sessions?, priority?, timeout_ms?, on_error? }. Each matching observer's target is called with the hook input { point, session_id, turn_id, step, depth, own_namespace, metadata?, agent_id? } plus `prompt`, the messages the turn opens with [{ entry_id, text, attachments?: [{ id?, name?, mime }], origin? }], and answers { decision, reason?, mutations?, annotations? }; the harness gets back the merged outcome { decision, reason? }.",
        input_format: schema_value::<PreTurnInput>,
    },
    PostFileChange => HookSpec {
        function_id: ON_POST_FILE_CHANGE_FN,
        name: "post_file_change",
        answers: &[],
        fail_closed: false,
        description: "Hook: after the harness found that files the agent of an iii conversation read with coder::read-file have changed since, other than by a file function of the conversation or its sub-agents. Observe only, and the turn does not wait for it. It is no file watcher: the harness looks at a turn's first step, at the 50 files read last, and before a coder::update-file, at the files that call edits. For every change in a folder observe shell::on-changed. Each matching observer's target is called with the hook input plus `files` [{ path, writer?: { session_id }, changed_at }], all that one look found, `writer` being the other conversation known to have written the file.",
        input_format: schema_value::<FileChangeInput>,
    },
    PostFolderOpened => HookSpec {
        function_id: ON_POST_FOLDER_OPENED_FN,
        name: "post_folder_opened",
        answers: &[HookAnswer::Mutate],
        fail_closed: false,
        description: "Synchronous hook: once for each folder, the first time an iii conversation works there, before the model is asked: install its dependencies, copy its settings. A new git worktree is a folder of its own; folders are told apart by their path. Set timeout_ms to what the work needs (5 seconds otherwise). The turn waits, and so does another conversation that opens the folder meanwhile, so the target must not wait for one there. Must be safe to repeat: an observer that failed, denied or ran out of time is called again by the next turn there, and one bound later runs for every folder once. May tell the model something with mutations.append_messages, as on-post-session-start does. Each matching observer's target is called with the hook input plus `folder` { path }; the harness gets back the merged outcome { decision, append_messages? }.",
        input_format: schema_value::<FolderOpenedInput>,
    },
    PostSessionStart => HookSpec {
        function_id: ON_POST_SESSION_START_FN,
        name: "post_session_start",
        answers: &[HookAnswer::Mutate],
        fail_closed: false,
        description: "Synchronous hook: at a session's start, before the model is asked for the first time, after on-pre-turn let the turn begin; a sub-agent's session starts too. Must be safe to repeat: a turn that ended before the model was asked, or a step delivered again, may ask it once more. May tell the model something with mutations.append_messages: its text, at most 10,000 characters from all hooks together, stays in the conversation, marked as a hook's. A deny is ignored; on-pre-turn can stop the turn. Not called for a copy of a conversation that contains a reply, nor for a session in another harness. Each matching observer's target is called with the hook input plus `session` { model, provider?, working_directory? }, and on a sub-agent's turn `parent` / `parent_session_id` as harness::on-turn-completed reports them; the harness gets back the merged outcome { decision, append_messages? }.",
        input_format: schema_value::<PostSessionStartInput>,
    },
    PreGenerate => HookSpec {
        function_id: ON_PRE_GENERATE_FN,
        name: "pre_generate",
        answers: &[HookAnswer::Deny, HookAnswer::Mutate],
        fail_closed: true,
        description: "Synchronous hook: after context assembly, before generation. May extend the system prompt, append messages, or veto. Each matching observer's target is called with the hook input plus `generate` { system_prompt, messages, model, provider, functions_generation, tools, expose } as the previous target left it, and on a sub-agent's turn `parent` / `parent_session_id` as harness::on-turn-completed reports them; the harness gets back the merged outcome { decision, reason?, system_prompt?, append_messages?, annotations? }. An observer whose contribution is static passes it as args.inject_prompt; it joins the prompt before assembly of the turns its `sessions` globs and filters select, and its target is not called. A target that reads a few fields lists them as args.input (dotted paths, `[]` maps a list) and gets those plus the envelope.",
        input_format: schema_value::<PreGenerateInput>,
    },
    PreMessageShown => HookSpec {
        function_id: ON_PRE_MESSAGE_SHOWN_FN,
        name: "pre_message_shown",
        answers: &[HookAnswer::Deny, HookAnswer::Mutate],
        fail_closed: true,
        description: "Synchronous hook: before the text of a model reply is shown, to hide or rewrite some of it: a customer's number, a style. mutations.text replaces it; a deny shows the reason instead. While an observer judges a conversation its replies are not shown as they are written, only finished. The model goes on from what it wrote, which stays in the transcript as a `reply_as_written` row, so this hides text from people who read the conversation, not from a worker or client that reads its raw records, and a compaction's summary may repeat it. The model's reasoning, its calls and the results are not part of it. Each matching observer's target is called with the hook input plus `message` { entry_id, text }, the text as the previous target left it; the harness gets back the merged outcome { decision, reason?, text? }.",
        input_format: schema_value::<PreMessageShownInput>,
    },
    PostGenerate => HookSpec {
        function_id: ON_POST_GENERATE_FN,
        name: "post_generate",
        answers: &[],
        fail_closed: false,
        description: "Synchronous hook: after the final assistant message update. Observe only: each matching observer's target is called with the hook input plus `generated` { message }; the harness gets back { decision: continue }.",
        input_format: schema_value::<PostGenerateInput>,
    },
    PreCall => HookSpec {
        function_id: ON_PRE_CALL_FN,
        name: "pre_call",
        answers: &[HookAnswer::Deny, HookAnswer::Hold, HookAnswer::Mutate],
        fail_closed: true,
        description: "Synchronous hook: after the allow/deny policy passes, before the called function runs. May deny, hold, or rewrite arguments. Args `functions` globs select the called functions. Each matching observer's target is called with the hook input plus `call` { id, function_id, namespace, implicit_namespace, arguments }, the arguments as the previous target left them; the harness gets back the merged outcome { decision, reason?, held_by?, arguments?, annotations? }.",
        input_format: schema_value::<PreCallInput>,
    },
    PostCall => HookSpec {
        function_id: ON_POST_CALL_FN,
        name: "post_call",
        answers: &[HookAnswer::Deny, HookAnswer::Hold, HookAnswer::Mutate],
        fail_closed: false,
        description: "Synchronous hook: after the called function returns, before the result is appended. May rewrite content/details/is_error, or withhold the result with `deny`. New content without details drops the old details. Args `functions` globs select the called functions. Each matching observer's target is called with the hook input plus `call` and `result` { function_call_id, function_id, content, is_error, details }; the harness gets back the merged outcome { decision, held_by?, result?, annotations? }. A `shell::*`/`coder::*` target may answer mutations.fs_scope.root on a `shell::*`/`coder::*` call to move the session's working directory.",
        input_format: schema_value::<PostCallInput>,
    },
    PostCallRefused => HookSpec {
        function_id: ON_POST_CALL_REFUSED_FN,
        name: "post_call_refused",
        answers: &[HookAnswer::Mutate],
        fail_closed: false,
        description: "Synchronous hook: after a function call of an iii conversation was refused: by the turn's own rules, by a pre-call hook, or by whoever held it. May tell the model something about it with mutations.note, such as what to try instead or that it may ask again: the note stands below the refusal, under the hook's name. The call stays refused, and another one is judged like any call. No note is added when whoever held the call refused it, such as a person who said no: the turn does not wait then. Each matching observer's target is called with the hook input plus `call` { id, function_id, namespace, implicit_namespace, arguments } and `refusal` { by: rule | hook | holder, held_by?, reason }; the harness gets back the merged outcome { decision, note? }.",
        input_format: schema_value::<CallRefusedInput>,
    },
    PostCallBatch => HookSpec {
        function_id: ON_POST_CALL_BATCH_FN,
        name: "post_call_batch",
        answers: &[HookAnswer::Deny, HookAnswer::Mutate],
        fail_closed: false,
        description: "Synchronous hook: once after every call of a model reply is done, held ones included, before the model reads the results; run a linter once instead of after each edit. Not called when the turn ends there, nor when the reply only kept the description or the execution list. May deny, which ends the turn, or tell the model something with mutations.append_messages. Args `functions` globs select the replies with at least one matching call. Each matching observer's target is called with the hook input plus `calls` [{ id, function_id, namespace, arguments, is_error, content }], the arguments as the model wrote them and the content as the model reads it; the harness gets back the merged outcome { decision, reason?, append_messages?, annotations? }.",
        input_format: schema_value::<PostCallBatchInput>,
    },
    PostFolderChange => HookSpec {
        function_id: ON_POST_FOLDER_CHANGE_FN,
        name: "post_folder_change",
        answers: &[],
        fail_closed: false,
        description: "Hook: after an iii conversation moved to another working directory, by a message that names one or by a call that moved it (a new git worktree). Observe only, and the turn does not wait for it. A new conversation's first folder is no change. Each matching observer's target is called with the hook input of the turn that works there now plus `folder` { from?, to? }, one absent where the conversation had or has none.",
        input_format: schema_value::<FolderChangeInput>,
    },
    PreSubagent => HookSpec {
        function_id: ON_PRE_SUBAGENT_FN,
        name: "pre_subagent",
        answers: &[HookAnswer::Deny, HookAnswer::Mutate],
        fail_closed: true,
        description: "Synchronous hook: before harness::spawn starts a sub-agent or gives one another task, from a turn or by a direct call, in iii or in another harness; a message sent to a sub-agent with harness::send does not ask it. May deny, which starts nothing and tells the caller why, or add to the task with mutations.append_task. Each matching observer's target is called with { point, session_id?, turn_id?, step?, depth?, metadata?, own_namespace, agent_id? } of the parent, absent where a direct spawn has none, plus `subagent` { task, harness, agent?, model?, provider?, session_id?, function_call_id? }, the task as the previous target left it; the harness gets back the merged outcome { decision, reason?, append_task? }. The end of an iii sub-agent is on-post-turn, whose input names the parent.",
        input_format: schema_value::<PreSubagentInput>,
    },
    PreTaskCreate => HookSpec {
        function_id: ON_PRE_TASK_CREATE_FN,
        name: "pre_task_create",
        answers: &[HookAnswer::Deny],
        fail_closed: true,
        description: "Synchronous hook: before the agent's execution list (harness::todo) takes new tasks. May deny, which saves nothing of that call and tells the agent why. Each matching observer's target is called with the hook input plus `tasks`, the tasks the call adds, and `items`, the whole list it wants to save, each { label, status, group?, detail? }; the harness gets back the merged outcome { decision, reason? }.",
        input_format: schema_value::<PreTaskInput>,
    },
    PreTaskComplete => HookSpec {
        function_id: ON_PRE_TASK_COMPLETE_FN,
        name: "pre_task_complete",
        answers: &[HookAnswer::Deny],
        fail_closed: true,
        description: "Synchronous hook: before the agent marks tasks of its execution list (harness::todo) completed, so the work can be checked first. May deny, which saves nothing of that call, tells the agent why and keeps the turn going, unless the same step submits the turn's structured result or asks the person. Each matching observer's target is called with the hook input plus `tasks`, the tasks the call completes, and `items`, the whole list it wants to save, each { label, status, group?, detail? }; the harness gets back the merged outcome { decision, reason? }.",
        input_format: schema_value::<PreTaskInput>,
    },
    /// Fail-closed despite the name: it GATES completion the way `pre_*`
    /// hooks gate spend. An erroring validator must nudge the bounded retry
    /// budget, never silently pass a result.
    PostTurn => HookSpec {
        function_id: ON_POST_TURN_FN,
        name: "post_turn",
        answers: &[HookAnswer::Deny],
        fail_closed: true,
        description: "Synchronous hook: at finalize, after the output contract validated the result, before the turn completes. Deny re-prompts the turn (bounded by max_validation_retries). Args `sessions` globs scope it; args `payload`+`result_into` call a plain composition function (fp::pipe) as the validator. Each matching observer's target is called with the hook input plus the turn's `result`, and on a sub-agent's turn `parent` / `parent_session_id` as harness::on-turn-completed reports them (or the template with the result injected); the harness gets back the merged outcome { decision, reason?, prompt? }.",
        input_format: schema_value::<PostTurnInput>,
    },
    PostTurnFailed => HookSpec {
        function_id: ON_POST_TURN_FAILED_FN,
        name: "post_turn_failed",
        answers: &[],
        fail_closed: false,
        description: "Hook: after a turn of an iii conversation failed or was stopped. Observe only, and nothing waits for it. Each matching observer's target is called with the hook input plus `failure` { outcome: failed | stopped, reason?, code?, retryable?, details?, continues }.",
        input_format: schema_value::<TurnFailedInput>,
    },
    PreCompact => HookSpec {
        function_id: ON_PRE_COMPACT_FN,
        name: "pre_compact",
        answers: &[HookAnswer::Deny, HookAnswer::Mutate],
        fail_closed: true,
        description: "Synchronous hook: before a conversation is compacted: by /compact, harness::compact, autocompact at the end of a turn or inside one, or at the model's limit (`compact.trigger`). May deny, or say what the summary keeps with mutations.instructions, which replaces the instructions. At the model's limit (`limit`) a deny is ignored, since the turn could not go on. Each matching observer's target is called with { point, session_id, turn_id?, step?, depth?, metadata?, own_namespace, agent_id? }, the turn being the conversation's latest, plus `compact` { compaction_id, trigger, model, provider?, instructions?, threshold_tokens?, context_before? }, the instructions as the previous target left them; the harness gets back the merged outcome { decision, reason?, instructions? }.",
        input_format: schema_value::<PreCompactInput>,
    },
}

impl HookPoint {
    pub fn all() -> impl Iterator<Item = HookPoint> {
        Self::ALL.iter().copied()
    }

    /// The point's hook function.
    pub fn function_id(self) -> &'static str {
        self.spec().function_id
    }

    /// The `HookInput.point` field value (snake_case, per the spec contract).
    pub fn input_name(self) -> &'static str {
        self.spec().name
    }

    /// What an observer may answer besides `continue`.
    pub fn answers(self) -> &'static [HookAnswer] {
        self.spec().answers
    }

    /// Default `on_error` policy (harness.md § Chain, hold, and failure
    /// semantics): closed where the point gates something, else open.
    pub fn default_fail_closed(self) -> bool {
        self.spec().fail_closed
    }

    /// An observer's default `timeout_ms`. Nobody waits for `post_install`, and
    /// what it does takes long.
    pub(super) fn default_timeout_ms(self) -> u64 {
        match self {
            HookPoint::PostInstall => 300_000,
            _ => 5_000,
        }
    }

    pub(super) fn description(self) -> &'static str {
        self.spec().description
    }

    /// The schema of the point's hook input: what the harness calls the hook
    /// function with, what the function returns, and so what observers of
    /// the function observe.
    pub fn input_format(self) -> Value {
        (self.spec().input_format)()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_function_is_named_after_its_point() {
        for point in HookPoint::all() {
            assert_eq!(
                point.function_id(),
                format!("harness::hook::on-{}", point.input_name().replace('_', "-"))
            );
        }
    }

    #[test]
    fn a_point_that_fails_closed_can_be_denied() {
        for point in HookPoint::all() {
            assert!(
                !point.default_fail_closed() || point.answers().contains(&HookAnswer::Deny),
                "{point:?}: a failing observer denies what no observer may deny"
            );
        }
    }
}
