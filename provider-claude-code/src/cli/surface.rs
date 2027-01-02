//! Wire surface of the Chat harness's `claude-code::*` functions: each
//! function's id, registration description and request/response schemas,
//! derived like the provider's ([`crate::surface`]) and golden-tested next to
//! them in `tests/schemas.rs`. Keep in lockstep with
//! [`crate::cli::worker`]'s registration.
//!
//! The handlers read their payloads as JSON; these types describe them.
//! None denies unknown fields: the engine adds `_caller_worker_id`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cli::accounts::SessAccount;
use crate::surface::{FunctionSpec, spec};

pub const DESCRIBE_ID: &str = "claude-code::harness::describe";
pub const DESCRIBE_DESC: &str = "Internal: the Claude Code harness's entry in the Chat's harness \
     catalogue (harness::harnesses::list).";

pub const TURN_ID: &str = "claude-code::harness::turn";
pub const TURN_DESC: &str = "Internal: runs one Chat turn in the conversation's Claude Code \
     background session, on the turn's Claude Code account; a retry continues after a failed \
     turn with no new message.";

pub const CANCEL_ID: &str = "claude-code::harness::cancel";
pub const CANCEL_DESC: &str = "Internal: stops the running turn (Escape in the session).";

pub const ANSWER_ID: &str = "claude-code::harness::answer";
pub const ANSWER_DESC: &str =
    "Internal: a question card's answer, back to Claude Code through its hook.";

pub const STEER_ID: &str = "claude-code::harness::steer";
pub const STEER_DESC: &str = "Internal: a message sent while a Chat turn runs, typed into Claude \
     Code at once so its model reads it at its next step (chat-harnesses H24); refused, the \
     harness queues it for after the turn.";

pub const ADOPT_ID: &str = "claude-code::harness::adopt";
pub const ADOPT_DESC: &str = "Internal: binds a new Chat conversation to a session of Claude \
     Code's own on this computer, which its next message resumes; until then the conversation \
     shows what happens in it. With `history`, its earlier messages are written into the \
     conversation first.";

pub const TERMINALS_LIST_ID: &str = "claude-code::terminals::list";
pub const TERMINALS_LIST_DESC: &str = "Internal: the Claude Code sessions open in a terminal of \
     this computer that no conversation continues and the person was not asked about, newest \
     first. claude-code::harness::adopt, through the ADE's import, continues one.";

pub const TERMINALS_SET_ID: &str = "claude-code::terminals::set";
pub const TERMINALS_SET_DESC: &str = "Internal: keeps what the person answered: `dismiss`, the \
     sessions not to ask about again, and `ask`, whether to ask about new ones at all. Answers \
     what claude-code::terminals::list does.";

pub const TERMINALS_ON_CHANGED_ID: &str = "claude-code::terminals::on-changed";
pub const TERMINALS_ON_CHANGED_DESC: &str = "Internal: what claude-code::terminals::list answers \
     changed: read it again. Looked for every two seconds while someone observes this. Only this \
     worker calls it.";

pub const RELEASE_ID: &str = "claude-code::harness::release";
pub const RELEASE_DESC: &str = "Internal: between turns, ends the conversation's Claude Code \
     background session and forgets it, so the next turn starts a new one; answers busy, and \
     changes nothing, while something still needs it. With moves: true the conversation goes to \
     another agent: what was always allowed in it ends too. Deletes nothing on disk.";

pub const MODELS_ID: &str = "claude-code::harness::models";
pub const MODELS_DESC: &str = "Internal: Claude Code's models and efforts for the Chat's pickers.";

pub const COMMANDS_ID: &str = "claude-code::harness::commands";
pub const COMMANDS_DESC: &str = "Internal: the slash commands the Chat can send to Claude Code \
     (its own that work from the Chat, and the person's skills and commands), names without the \
     slash.";

pub const ON_SESSION_DELETED_ID: &str = "claude-code::on-session-deleted";
pub const ON_SESSION_DELETED_DESC: &str = "Internal: a Chat conversation was deleted \
     (session::on-deleted); stop following it and end its background session.";

pub const SESSIONS_LIST_ID: &str = "claude-code::sessions::list";
pub const SESSIONS_LIST_DESC: &str = "Lists the Chat conversations this worker runs in Claude \
     Code background sessions, with the command to open each in a terminal.";

pub const BACKGROUND_LIST_ID: &str = "claude-code::background::list";
pub const BACKGROUND_LIST_DESC: &str = "Internal: the background shells and monitors of a \
     claude-code conversation (Claude Code's run_in_background Bash calls, commands moved to the \
     background, and its Monitor tool), chat-harnesses H26: { items: [{ id, kind: shell | monitor, \
     n, tool_call_id, transcript_session_id, subagent_session_id?, command?, ws_url?, \
     description?, state: running | stopping | exited | stopped | lost, exit_code? (exited only, \
     null when unknown), stopped_by? (stopped only: user | agent | timeout | null), stop_error?, \
     started_at_ms, ended_at_ms?, deadline_ms?, stop_requested_at_ms?, last_line?, bytes, \
     event_count? (monitors), output_gen? (shells: up when the output starts over; drop what was \
     read), rev }], now_ms }, oldest first; now_ms is the worker's clock; rev goes up on every \
     change of an item (apply an on-changed notice only when its rev is above the last applied). \
     session_id is the conversation's, or a sub-agent's (its transcript's items only). Default: \
     what runs and what ended in the last minute; all: true adds every item kept.";

pub const BACKGROUND_READ_ID: &str = "claude-code::background::read";
pub const BACKGROUND_READ_DESC: &str = "Internal: part of a background item's output; session_id \
     is the conversation's or the sub-agent's whose transcript holds the item. A shell: { id, \
     kind, state, exit_code?, stopped_by?, stop_error?, rev, output_gen, from, next, text, more, \
     truncated }, bytes from the byte offset after (default: the last limit bytes); read on from \
     next. A monitor: { id, kind, state, exit_code?, stopped_by?, stop_error?, rev, events: [{ \
     seq, at_ms, line, stderr? }], next, more, truncated }, the events after the seq after.";

pub const BACKGROUND_STOP_ID: &str = "claude-code::background::stop";
pub const BACKGROUND_STOP_DESC: &str = "Internal: ends a background shell or monitor of the \
     conversation: the worker signals the task's own process group (SIGTERM, then SIGKILL), \
     never another process, with no model step. session_id is the conversation's or the \
     sub-agent's whose transcript holds the item. Answers { id, state: stopping, via: signal | \
     pending } at once; the item reads stopping until it ends (stopped, stopped_by user; \
     on-changed tells), and running again, with stop_error on the item, when no process of the \
     task could be found or stopped.";

pub const BACKGROUND_ON_CHANGED_ID: &str = "claude-code::background::on-changed";
pub const BACKGROUND_ON_CHANGED_DESC: &str = "Internal: a background shell or monitor of a \
     claude-code conversation changed: added, new output, new monitor events, or a new state. \
     Observers filter on input.session_id (the conversation) or input.transcript_session_id (the \
     transcript that holds the call, a sub-agent's included). The payload is the item as \
     claude-code::background::list answers it, plus session_id, change (added | output | events \
     | state), now_ms (the worker's clock) and, for a monitor, its new events (at most 20) and \
     next, the last event seq. Apply a notice only when its rev is above the last applied for \
     that item. Output and events notices come at most 4 times a second per item.";

pub const PERMISSIONS_LIST_ID: &str = "claude-code::permissions::list";
pub const PERMISSIONS_LIST_DESC: &str = "Internal: the permission rules that apply to a \
     claude-code conversation (permission-requests D3, D15), in four groups: session (This \
     conversation: the rules the Chat allowed for it, kept by Claude Code until its session \
     ends; state active | removing), local (This project · this machine: \
     .claude/settings.local.json), team (.claude/settings.json, read-only) and global (the \
     conversation's Claude Code folder's settings.json, read-only). Each rule: { id, text, \
     plain, behavior: allow | deny | ask, state?, by?, at_ms?, outside_app?, kind? \
     (peer_messages: other conversations' messages, held-messages §3) }. Also mode (the \
     conversation's Claude Code permission mode) and directories (its added folders).";

pub const PERMISSIONS_CHECK_ID: &str = "claude-code::permissions::check";
pub const PERMISSIONS_CHECK_DESC: &str = "Internal, read-only: whether a claude-code conversation \
     could make a call now without asking (chat-harnesses H38), for the iii side chat that consults \
     it. { session_id, tool: Bash | Read | Grep | Glob | Edit | WebFetch, input: Bash { argv: the \
     words the program gets, cwd? }, Read, Grep, Glob and Edit { file_path }, WebFetch { url }, \
     allow?: rules the person gave that side chat } answers { decision: allow | deny | ask, reads: \
     it changes nothing, reason?, card?: the permission object of a card (ask), rule?: the rule \
     that would allow this call alone from now on (ask), leaves_out?: files and folders (`…/`) a \
     Grep must leave out, runs?: the words a Bash must run in place of its own }. In Claude Code's \
     order (deny, ask, allow, mode); what it cannot tell, a hook's answer or the auto mode's \
     classifier, is ask.";

pub const PERMISSIONS_REMOVE_ID: &str = "claude-code::permissions::remove";
pub const PERMISSIONS_REMOVE_DESC: &str = "Internal: removes a permission rule that \
     claude-code::permissions::list named. A local rule leaves settings.local.json at once \
     (every other key kept; state removed). A conversation rule reads removing until Claude \
     Code's session restarts without it at its next idle point (state removing), or is removed \
     at once when Claude Code is not running. Errors: not_removable (team or global rules), \
     rule_changed (the rule the id names is no longer in its place: read the list again), \
     not_found; an error that names the gate's file leaves a conversation rule removing \
     (removing it again retries).";

pub const PERMISSIONS_RETRY_RELAY_ID: &str = "claude-code::permissions::retry-relay";
pub const PERMISSIONS_RETRY_RELAY_DESC: &str = "Internal: gives a permission card's answer to \
     Claude Code's terminal again after its relay failed (the card's Try again). Answers { \
     state: applied | failed }; the card's relay state follows through harness::ask::relay. \
     Error not_found when no answer to that card waits to be given.";

pub const INBOX_GET_ID: &str = "claude-code::inbox::get";
pub const INBOX_GET_DESC: &str = "Internal: whether what other Claude Code sessions send reaches \
     Claude without the person's review (held-messages §4), in every conversation of this \
     computer: Claude Code's own crossSessionInbound setting, read in the user settings of every \
     Claude Code folder known here (the main one and each account's). Answers { v, always: all \
     of them accept, value: accept | hold | refuse | null (accept with always false: some \
     accept and some do not), locked: null | { text } (the organization's settings decide) }. \
     Error invocation_failed when one of the files cannot be read.";

pub const INBOX_SET_ID: &str = "claude-code::inbox::set";
pub const INBOX_SET_DESC: &str = "Internal: turns claude-code::inbox::get's always on (writes \
     accept in each of those files, or in none when one cannot be written; Claude Code delivers \
     what it holds at once) or off (removes the key where it is accept; a hold or refuse the \
     person wrote stays). Every other byte of a file stays, and a link is written at its target. \
     Answers the state read back. Errors: locked, and invocation_failed when a file could not be \
     read or written (after off, that one may still accept).";

pub const TERMINAL_NEEDS_ID: &str = "claude-code::terminal::needs";
pub const TERMINAL_NEEDS_DESC: &str = "Internal: each time Claude Code waited on the person \
     outside its hooks, newest first: what it showed, the Claude Code version, whether the Chat \
     could answer it (answer_in: chat, a card with the dialog's options | terminal) and how it \
     ended. answer_in: terminal lists the cases that sent the person to Claude Code's terminal, \
     for the worker to learn. total counts the ones that fit; file holds them all, one JSON \
     object a line (a later line of the same id replaces it).";

pub const SWITCH_NOW_ID: &str = "claude-code::accounts::switch-now";
pub const SWITCH_NOW_DESC: &str = "Internal: \"Switch now\" for one claude-code conversation \
     (harness-hub D393), which the harness calls: moves its Claude Code to the chosen account \
     at once instead of with the next message that finds it idle. The target account (account, \
     as a turn names it; default: the last turn's) is checked first: tmux lists it \
     (unknown_target), signed in (not_signed_in), with no switch of the global account or \
     sign-in of it under way (busy). Only then does it stop the answer under way (ended as \
     the person's Stop ends it), its sub-agents (Claude Code's own stop of background agents) \
     and the background commands and monitors that end with Claude Code, and starts Claude \
     Code on that account, idle: the conversation goes on with the person's next message, and \
     its metadata.account_in_use says the account. Answers { state: moved | unchanged, \
     account (an account id, or global for the default account's place), stopped: { answer, \
     sub_agents, commands } }; unchanged when it already runs there. Errors are one JSON \
     object { code, message, retry? }: those above, and failed (nothing moved; or Claude Code \
     stopped and did not start on the account: the message says so, and the person's next \
     message starts it there). Two at once make one move; the second gets the first's answer.";

pub const STOP_HOLDERS_ID: &str = "claude-code::accounts::stop-holders";
pub const STOP_HOLDERS_DESC: &str = "Internal: for a switch of the global account that waits \
     (harness-hub D394), which the harness calls with set_default's now: in this worker's \
     conversations named in conversations (the ones the person was shown) whose Claude Code \
     runs in the account's folder, stops what holds the switch (the answer under way, as the \
     person's Stop ends it, and sub-agents); their Claude Code \
     and its background commands go on, and each moves with its next message. Never anything \
     this worker does not run. Answers { conversations: [{ session_id, stopped: { answer, \
     sub_agents, commands: 0 } }] } for the conversations it stopped something in.";

/// What "Switch now" stopped (D393).
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stopped {
    /// The answer under way was stopped.
    pub answer: bool,
    /// Sub-agents stopped.
    pub sub_agents: u32,
    /// Background commands and monitors that ended with Claude Code.
    pub commands: u32,
}

/// `claude-code::accounts::switch-now`'s request.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwitchNowRequest {
    /// The conversation's iii session.
    pub session_id: String,
    /// The account it is to run on, as a turn names it (`{ id, source }`);
    /// default: the one its last turn named.
    #[serde(default)]
    pub account: Option<SessAccount>,
}

/// `claude-code::accounts::switch-now`'s answer.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct SwitchNowAnswer {
    /// moved | unchanged
    pub state: String,
    /// The account in use now: an account id, or `global`.
    pub account: Option<String>,
    pub stopped: Stopped,
}

/// `claude-code::accounts::stop-holders`' request.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct StopHoldersRequest {
    /// The account becoming global: its folder's conversations.
    pub account: String,
    /// The conversations (session ids) the person was shown as holding the
    /// switch: only these are stopped.
    pub conversations: Vec<String>,
}

/// One conversation `stop-holders` stopped something in.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct StoppedIn {
    pub session_id: String,
    pub stopped: Stopped,
}

/// `claude-code::accounts::stop-holders`' answer.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct StopHoldersAnswer {
    pub conversations: Vec<StoppedIn>,
}

/// `claude-code::terminal::needs`'s request.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct NeedsRequest {
    /// Only this conversation's (its iii session).
    pub session_id: Option<String>,
    /// Only these: chat | terminal.
    pub answer_in: Option<String>,
    /// At most this many (default 50).
    pub limit: Option<u32>,
}

/// `claude-code::terminal::needs`'s answer.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NeedsAnswer {
    pub needs: Vec<crate::cli::needs::Need>,
    pub total: u32,
    pub file: String,
}

/// `claude-code::inbox::set`'s request.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct InboxSetRequest {
    /// Messages from other conversations reach Claude without the person's
    /// review.
    pub always: bool,
}

/// The answer of `claude-code::inbox::*`, for the schemas the functions
/// register (built as JSON by `inbox.rs`).
pub mod inbox_shape {
    #![allow(dead_code)]

    use schemars::JsonSchema;

    #[derive(JsonSchema)]
    pub struct Locked {
        /// Why it cannot change, for the person.
        pub text: String,
    }

    #[derive(JsonSchema)]
    pub struct InboxAnswer {
        /// 1
        pub v: u32,
        pub always: bool,
        /// accept | hold | refuse
        pub value: Option<String>,
        pub locked: Option<Locked>,
    }
}

/// `claude-code::permissions::list`'s request.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PermissionsListRequest {
    /// The conversation's iii session (a sub-agent's names its parent's rules).
    pub session_id: String,
}

/// `claude-code::permissions::check`'s request.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PermissionsCheckRequest {
    /// The conversation's iii session.
    pub session_id: String,
    /// Bash | Read | Grep | Glob | Edit | WebFetch
    pub tool: String,
    /// The tool's input: `{ argv, cwd? }` (the words the program gets, with
    /// no shell between), `{ file_path }` or `{ url }` (a plain GET that
    /// follows no redirect).
    pub input: Value,
    /// Rules the person gave the asker, beside the conversation's
    /// (`Bash(npm test)`).
    #[serde(default)]
    pub allow: Vec<String>,
}

/// `claude-code::permissions::remove`'s request.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PermissionsRemoveRequest {
    pub session_id: String,
    /// The rule's id from `claude-code::permissions::list`.
    pub id: String,
}

/// `claude-code::permissions::retry-relay`'s request.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct RetryRelayRequest {
    pub session_id: String,
    /// The permission card's question id.
    pub question_id: String,
}

/// The answers of `claude-code::permissions::*`, for the schemas the
/// functions register (built as JSON by `rules.rs` and `permit.rs`).
pub mod permissions_shape {
    #![allow(dead_code)]

    use schemars::JsonSchema;

    #[derive(JsonSchema)]
    pub struct Rule {
        pub id: String,
        pub text: String,
        pub plain: Option<String>,
        /// allow | deny | ask
        pub behavior: String,
        /// A conversation rule: active | removing.
        pub state: Option<String>,
        /// Who allowed it from the Chat (the device label).
        pub by: Option<String>,
        pub at_ms: Option<u64>,
        /// A local rule the Chat did not add.
        pub outside_app: Option<bool>,
        /// A conversation rule that is no permission: peer_messages (what
        /// other conversations of this computer send is delivered without
        /// the person's review; removed at once).
        pub kind: Option<String>,
    }

    #[derive(JsonSchema)]
    pub struct Group {
        /// session | local | team | global
        #[serde(rename = "where")]
        pub where_: String,
        pub title: String,
        pub subtitle: String,
        /// The settings file (local, team, global).
        pub file: Option<String>,
        pub removable: bool,
        pub rules: Vec<Rule>,
    }

    #[derive(JsonSchema)]
    pub struct ListAnswer {
        pub groups: Vec<Group>,
        /// default | acceptEdits | plan | auto | bypassPermissions
        pub mode: String,
        pub directories: Vec<String>,
    }

    #[derive(JsonSchema)]
    pub struct CheckAnswer {
        /// allow | deny | ask
        pub decision: String,
        /// It changes nothing.
        pub reads: bool,
        /// Why not allow.
        pub reason: Option<String>,
        /// ask: the permission object of a card.
        pub card: Option<serde_json::Value>,
        /// ask: the rule that would allow this call alone from now on.
        pub rule: Option<String>,
        /// Grep: files and folders (`…/`) under the folder that the
        /// conversation may not read. The search runs only without them.
        pub leaves_out: Option<Vec<String>>,
        /// Bash: the words that must run in place of its own: the same
        /// command, with what it would read or run besides turned off.
        pub runs: Option<Vec<String>>,
    }

    #[derive(JsonSchema)]
    pub struct RemoveAnswer {
        pub removed: bool,
        /// removed | removing
        pub state: String,
    }

    #[derive(JsonSchema)]
    pub struct RetryAnswer {
        /// applied | failed
        pub state: String,
    }
}

/// No input.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct NoInput {}

/// Who asks.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct DescribeRequest {
    /// The harness says in each turn of a conversation that was handed over that
    /// it goes by the chat's permission mode (`follow_chat_mode`). Only then
    /// conversations come and go (`switch_to`, `switch_from`).
    #[serde(default)]
    pub follow_chat_mode: bool,
}

/// The harness's catalogue entry.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Description {
    /// `claude-code`.
    pub id: String,
    pub name: String,
    pub description: String,
    /// The worker that runs it.
    pub worker: String,
    /// `ready`, or `install` while Claude Code is missing or cannot run
    /// background sessions (`detail` says why).
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The mark the apps draw for it.
    pub mark: String,
    pub capabilities: Capabilities,
    /// A conversation that was handed over here asks as the chat's permission
    /// mode says (`follow_chat_mode` of its turns, `handed_over.rs`).
    pub follows_chat_mode: bool,
}

/// What the Chat offers in a `claude-code` conversation.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Capabilities {
    pub model: bool,
    pub effort: bool,
    pub attachments: bool,
    /// `@attachment(id="…")` in a message's words is read as the file's name
    /// (`cli/attachments/named.rs`).
    pub attachment_mentions: bool,
    pub stop: bool,
    /// `/compact` runs Claude Code's own (`harness.compact`).
    pub compact: bool,
    /// A started chat can go to another agent (`claude-code::harness::release`).
    pub switch_from: bool,
    /// One of another agent can come here: Claude Code gets its earlier part
    /// with the first message (`earlier.rs`).
    pub switch_to: bool,
    /// Each turn runs on the conversation's Claude Code account: the stream
    /// proxy signs its requests.
    pub accounts: bool,
    /// `harness::retry` re-runs a failed turn.
    pub retry: bool,
    /// A message sent while a turn runs goes into it
    /// (`claude-code::harness::steer`).
    pub steer: bool,
    /// What was said aloud in the conversation reaches Claude Code beside the
    /// next message, as a turn's `said`.
    pub said: bool,
    /// The conversation's background shells and monitors
    /// (`claude-code::background::*`, H26).
    pub background: bool,
    /// Permission cards v2, their relay states and the rules screen
    /// (`claude-code::permissions::*`, permission-requests §7.3).
    pub permissions: bool,
    /// An iii agent's sub-agent runs here safely (chat-harnesses H32): a turn
    /// with `parent_session_id` never runs with more permission than the
    /// person's own conversations (`cli/delegated.rs`). The harness starts a
    /// sub-agent only in a harness that declares it.
    pub delegation: bool,
    /// Its conversations have side chats, iii sessions that may do what the
    /// conversation may (`claude-code::permissions::check`, chat-harnesses
    /// H34, H38).
    pub side_chats: bool,
    /// Claude Code is told a turn's `instructions` (chat-harnesses Part 9,
    /// H47).
    pub instructions: bool,
    /// The iii functions of a conversation with limits (`limited: true` in
    /// its turns) are held to them: `harness::limits::check` judges each
    /// shell command that calls one (chat-harnesses Part 9, H53).
    pub limits: bool,
}

/// One Chat turn, as the harness hands it over.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct TurnRequest {
    pub session_id: String,
    pub turn_id: String,
    /// The conversation's harness (`claude-code`).
    pub harness: String,
    /// The person's message (the transcript's user message); absent on a
    /// retry.
    #[serde(default)]
    pub message: Option<Value>,
    /// The transcript entry of `message`.
    #[serde(default)]
    pub user_entry_id: Option<String>,
    /// Continue after the failed last turn, with no new message
    /// (`harness::retry`).
    #[serde(default)]
    pub retry: bool,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub thinking_level: Option<String>,
    /// The conversation's folder.
    #[serde(default)]
    pub cwd: Option<String>,
    /// The Claude Code account the harness resolved for the turn.
    #[serde(default)]
    pub account: Option<SessAccount>,
    /// The iii session whose agent started this conversation as its
    /// sub-agent (`harness::spawn { harness: "claude-code" }`); on every
    /// turn of it. Such a conversation never starts in `bypassPermissions`,
    /// and a turn is never typed as the answer to its open card: only the
    /// person answers its cards (`delegated.rs`).
    #[serde(default)]
    pub parent_session_id: Option<String>,
    /// What the conversation's client tells the agent about it, for the
    /// system prompt; on every turn of it.
    #[serde(default)]
    pub instructions: Option<String>,
    /// The conversation has limits: the harness judges each iii call of its
    /// agent (`harness::limits::check`), on every turn of it (`limited.rs`).
    #[serde(default)]
    pub limited: bool,
    /// The conversation was handed over: it asks as the chat's permission mode
    /// says from now on (`handed_over.rs`), on every turn of it.
    #[serde(default)]
    pub follow_chat_mode: bool,
    /// When that was, in ms: what the worker has of the conversation from before
    /// is over (`whose.rs`).
    #[serde(default)]
    pub handed_over_at: Option<i64>,
    /// A person wrote `message`; said in a conversation with limits alone,
    /// where any other one is no command of Claude Code's and answers no card.
    #[serde(default)]
    pub person: bool,
    /// What was said aloud in the conversation before `message`, for Claude
    /// Code to know: never typed.
    #[serde(default)]
    pub said: Option<String>,
}

/// Whether the worker took the turn.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TurnResponse {
    pub accepted: bool,
    /// Why it was not taken, as the person reads it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A message sent while the turn `turn_id` runs.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SteerRequest {
    pub session_id: String,
    pub turn_id: String,
    /// The conversation's harness (`claude-code`).
    pub harness: String,
    /// The person's message, as a turn gets it (attachments included).
    pub message: Value,
    /// The transcript entry the harness appends for `message` once it is
    /// taken.
    pub user_entry_id: String,
    /// As a turn's.
    #[serde(default)]
    pub person: bool,
    /// As a turn's.
    #[serde(default)]
    pub said: Option<String>,
}

/// Whether the message went into the turn.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SteerResponse {
    /// Taken: it is typed into Claude Code now. Otherwise the harness
    /// queues it.
    pub accepted: bool,
    /// Why it was not taken, for the logs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The turn to stop.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct CancelRequest {
    pub session_id: String,
    pub turn_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CancelResponse {
    /// The turn was running and Escape was sent.
    pub cancelling: bool,
}

/// The conversation to let go of.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReleaseRequest {
    pub session_id: String,
    /// It goes to another agent. Else it stays, and starts a fresh session.
    #[serde(default)]
    pub moves: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ReleaseResponse {
    Released {
        /// For one that goes: whether Claude Code asked about more in it than
        /// the chat's permission mode says. Absent when nobody can say.
        #[serde(skip_serializing_if = "Option::is_none")]
        asks: Option<bool>,
    },
    /// Nothing changed.
    Busy {
        reason: BusyReason,
        /// What still runs, by name, where that is known: the commands and
        /// monitors of `background`.
        #[serde(skip_serializing_if = "Option::is_none")]
        what: Option<String>,
    },
}

impl From<BusyReason> for ReleaseResponse {
    fn from(reason: BusyReason) -> Self {
        Self::Busy { reason, what: None }
    }
}

/// What still needs the conversation's Claude Code session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BusyReason {
    /// A turn, or Claude Code can't be asked.
    Turn,
    /// One of Claude Code's own sub-agents.
    Subagent,
    /// A command or a monitor in the background.
    Background,
    /// A question or a permission waits for the person.
    Card,
    /// A message that waits, the person's or another session's.
    Message,
}

/// A question card's answer.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AnswerRequest {
    pub session_id: String,
    pub question_id: String,
    /// One answer per question, as the card collected them.
    #[serde(default)]
    pub answers: Option<Vec<Value>>,
    /// An answer written instead of a choice.
    #[serde(default)]
    pub answer_text: Option<String>,
    /// The person closed the card.
    #[serde(default)]
    pub dismissed: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AnswerResponse {
    /// A card of this worker was waiting for it.
    pub delivered: bool,
}

/// The session a new conversation continues.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AdoptRequest {
    pub session_id: String,
    /// Claude Code's own session id.
    pub agent_session_id: String,
    /// The folder the session was started in, where the conversation resumes
    /// it.
    pub cwd: String,
    /// Write the session's earlier messages into the conversation, when it
    /// has no message yet.
    #[serde(default)]
    pub history: bool,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AdoptResponse {
    Adopted {
        /// Only when `history` was asked for.
        #[serde(skip_serializing_if = "Option::is_none")]
        history: Option<AdoptHistory>,
        /// The person's and Claude's messages written, those with words.
        messages: usize,
        /// The results of commands and other calls written.
        commands: usize,
        /// The person's first message, on one line.
        #[serde(skip_serializing_if = "Option::is_none")]
        first_message: Option<String>,
    },
    Refused {
        reason: AdoptRefusal,
        /// Why, for the person.
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdoptHistory {
    Loaded,
    /// The conversation had messages already.
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdoptRefusal {
    /// Not a Claude Code session id.
    InvalidId,
    /// The folder is not there.
    NoFolder,
    /// Claude Code has no messages of it here.
    CannotResume,
    /// The conversation ran already.
    Started,
    /// Another conversation continues the session.
    InUse,
}

/// `harness::harnesses::models`' rows: one provider row (`claude-code`,
/// with the person's default model and effort) and its models.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelList {
    pub providers: Vec<Value>,
    pub models: Vec<Value>,
}

/// The slash commands, names without the slash.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CommandList {
    pub commands: Vec<Command>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Command {
    pub name: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_hint: Option<String>,
}

/// The `session::on-deleted` observation: its input and output, each with
/// the deleted conversation's `session_id`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SessionDeleted {
    #[serde(default)]
    pub input: Option<Value>,
    #[serde(default)]
    pub output: Option<Value>,
}

/// The sessions in terminals to ask the person about.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct TerminalSessions {
    /// Whether the person is asked about new sessions; off, none is listed.
    pub ask: bool,
    pub sessions: Vec<TerminalSession>,
}

/// A Claude Code session open in a terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct TerminalSession {
    /// Claude Code's own session id.
    pub agent_session_id: String,
    /// Claude Code's name for it, else the start of the person's first prompt.
    pub title: String,
    pub cwd: String,
    pub started_at_ms: u64,
}

/// What the person answered about the sessions in their terminals.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct TerminalsSetRequest {
    /// Claude Code's own ids of the sessions not to ask about again.
    #[serde(default)]
    pub dismiss: Vec<String>,
    /// Whether to ask about new sessions; as it is when absent.
    #[serde(default)]
    pub ask: Option<bool>,
}

/// The event of a change: it says only that the list changed.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct TerminalsChanged {}

/// The conversations this worker runs.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SessionList {
    pub sessions: Vec<SessionRow>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SessionRow {
    pub session_id: String,
    /// The conversation's folder.
    pub cwd: String,
    /// Claude Code's background session id.
    pub background_id: Option<String>,
    /// Claude Code's own session id (its transcript).
    pub claude_session_id: Option<String>,
    /// This worker is attached to the session.
    pub running: bool,
    /// The Chat turn running in it.
    pub turn_id: Option<String>,
    /// The command that opens it in a terminal: `claude attach <id>`, after
    /// `env CLAUDE_CONFIG_DIR=<folder>` when it runs in a Claude Code
    /// account's folder (or the harness's `config_dir`).
    pub attach: Option<String>,
    /// Its sub-agents that run now (harness-hub D395: what "Switch now"
    /// would stop).
    pub sub_agents: u32,
    /// Its background shells and monitors that run now (D395: they end
    /// with a move).
    pub commands: u32,
}

/// `claude-code::background::list`'s request.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct BackgroundListRequest {
    /// The conversation's iii session, or a sub-agent's in it: then only
    /// the items whose call is in that sub-agent's transcript.
    pub session_id: String,
    /// Every item kept, the ended ones too; default: what runs, and what
    /// ended in the last minute.
    #[serde(default)]
    pub all: bool,
}

/// `claude-code::background::read`'s request.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct BackgroundReadRequest {
    /// The conversation's iii session, or the sub-agent's whose transcript
    /// holds the item.
    pub session_id: String,
    /// Claude Code's task id.
    pub id: String,
    /// A shell: the byte offset to read from (default: the last `limit`
    /// bytes). A monitor: the last event `seq` already seen (default: 0).
    pub after: Option<u64>,
    /// A shell: bytes, default 65536, at most 262144. A monitor: events, at
    /// most 500.
    pub limit: Option<u64>,
}

/// `claude-code::background::stop`'s request.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct BackgroundStopRequest {
    /// The conversation's iii session, or the sub-agent's whose transcript
    /// holds the item.
    pub session_id: String,
    /// Claude Code's task id.
    pub id: String,
}

/// The answers of `claude-code::background::{list, read, stop}` and the
/// `on-changed` notice, for the schemas the functions register: acp-client
/// 0.1.9's background wire (H26), with `via: signal`. The answers are
/// built as JSON (`background::Item::json`); the tests check them against
/// these.
pub mod background_shape {
    #![allow(dead_code)]

    use schemars::JsonSchema;

    #[derive(JsonSchema)]
    #[serde(rename_all = "lowercase")]
    pub enum Kind {
        Shell,
        Monitor,
    }

    #[derive(JsonSchema)]
    #[serde(rename_all = "lowercase")]
    pub enum State {
        Running,
        /// Asked to stop; it still runs.
        Stopping,
        Exited,
        Stopped,
        /// No longer followed: its file never ended, nothing writes it any
        /// more, or it is gone.
        Lost,
    }

    /// Who stopped it: this worker's `stop`, the agent's own TaskStop, or
    /// the deadline (inferred).
    #[derive(JsonSchema)]
    #[serde(rename_all = "lowercase")]
    pub enum StoppedBy {
        User,
        Agent,
        Timeout,
    }

    /// A background shell or monitor, as `list` answers it.
    #[derive(JsonSchema)]
    pub struct Item {
        /// Claude Code's task id.
        pub id: String,
        pub kind: Kind,
        /// Numbers the conversation's shells and its monitors apart (shell
        /// 1, monitor 1).
        pub n: u32,
        /// The Bash or Monitor call that started it.
        pub tool_call_id: String,
        /// The iii session whose transcript holds that call: the
        /// conversation's, or a sub-agent's.
        pub transcript_session_id: String,
        /// The sub-agent's iii session, when a sub-agent started it.
        pub subagent_session_id: Option<String>,
        /// Cut to 2 KiB.
        pub command: Option<String>,
        /// A WebSocket monitor's address, cut to 2 KiB.
        pub ws_url: Option<String>,
        /// Cut to 2 KiB.
        pub description: Option<String>,
        pub state: State,
        /// Only when `exited`; null when unknown.
        pub exit_code: Option<i64>,
        /// Only when `stopped`; null when nothing says why.
        pub stopped_by: Option<StoppedBy>,
        /// Why the last stop failed, until the state changes again.
        pub stop_error: Option<String>,
        pub started_at_ms: u64,
        pub ended_at_ms: Option<u64>,
        /// When Claude Code stops a monitor (`timeout_ms`); a persistent
        /// monitor and a shell have none.
        pub deadline_ms: Option<u64>,
        pub stop_requested_at_ms: Option<u64>,
        /// The last line of output, or a monitor's last event, without
        /// terminal escapes.
        pub last_line: Option<String>,
        /// The output `read` can serve so far.
        pub bytes: u64,
        /// Monitors only: the events so far.
        pub event_count: Option<u64>,
        /// Up on every change of the item, kept across restarts: apply a
        /// notice only when its `rev` is above the last applied.
        pub rev: u64,
        /// Shells only: up each time the output starts over (its file
        /// replaced or rewritten); a viewer drops what it read and reads
        /// again from the start when it changes.
        pub output_gen: Option<u64>,
    }

    /// `claude-code::background::list`'s answer.
    #[derive(JsonSchema)]
    pub struct ListAnswer {
        /// Oldest first.
        pub items: Vec<Item>,
        /// The worker's clock.
        pub now_ms: u64,
    }

    /// A monitor's event.
    #[derive(JsonSchema)]
    pub struct Event {
        pub seq: u64,
        pub at_ms: u64,
        /// At most 500 characters, without terminal escapes.
        pub line: String,
        /// Present, and true, for a line Claude Code marked `[stderr]`.
        pub stderr: Option<bool>,
    }

    /// What every `read` answer starts with.
    #[derive(JsonSchema)]
    pub struct ReadHead {
        pub id: String,
        pub kind: Kind,
        pub state: State,
        pub exit_code: Option<i64>,
        pub stopped_by: Option<StoppedBy>,
        pub stop_error: Option<String>,
        pub rev: u64,
    }

    /// A shell's output from the byte offset `from` to `next`.
    #[derive(JsonSchema)]
    pub struct ShellRead {
        #[serde(flatten)]
        pub head: ReadHead,
        /// The output's generation, as on the item.
        pub output_gen: u64,
        pub from: u64,
        /// Read on from here.
        pub next: u64,
        /// As the command wrote it, escapes included.
        pub text: String,
        /// More output after `next`.
        pub more: bool,
        /// Output before `from` was not served.
        pub truncated: bool,
    }

    /// A monitor's events after the `seq` asked for.
    #[derive(JsonSchema)]
    pub struct MonitorRead {
        #[serde(flatten)]
        pub head: ReadHead,
        pub events: Vec<Event>,
        /// The last event's `seq`: read on after it.
        pub next: u64,
        /// More events after `next`.
        pub more: bool,
        /// Events before the first served are no longer kept.
        pub truncated: bool,
    }

    /// `claude-code::background::read`'s answer.
    #[derive(JsonSchema)]
    #[serde(untagged)]
    pub enum ReadAnswer {
        Shell(ShellRead),
        Monitor(MonitorRead),
    }

    /// The answer of a stop is always `stopping`.
    #[derive(JsonSchema)]
    #[serde(rename_all = "lowercase")]
    pub enum Stopping {
        Stopping,
    }

    /// How the stop went out.
    #[derive(JsonSchema)]
    #[serde(rename_all = "snake_case")]
    pub enum Via {
        /// The worker signalled the task's process group.
        Signal,
        /// A stop asked before is still on its way.
        Pending,
    }

    /// `claude-code::background::stop`'s answer.
    #[derive(JsonSchema)]
    pub struct StopAnswer {
        pub id: String,
        pub state: Stopping,
        pub via: Via,
    }

    #[derive(JsonSchema)]
    #[serde(rename_all = "lowercase")]
    pub enum Change {
        Added,
        Output,
        Events,
        State,
    }

    /// `claude-code::background::on-changed`'s payload: the item as `list`
    /// answers it, and what changed.
    #[derive(JsonSchema)]
    pub struct Notice {
        #[serde(flatten)]
        pub item: Item,
        /// The conversation's iii session.
        pub session_id: String,
        pub change: Change,
        /// The worker's clock.
        pub now_ms: u64,
        /// A monitor's new events, at most 20.
        pub events: Option<Vec<Event>>,
        /// With `events`: the last event's `seq`.
        pub next: Option<u64>,
    }
}

/// The full catalogue, in registration order.
pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<DescribeRequest, Description>(DESCRIBE_ID, DESCRIBE_DESC),
        spec::<TurnRequest, TurnResponse>(TURN_ID, TURN_DESC),
        spec::<CancelRequest, CancelResponse>(CANCEL_ID, CANCEL_DESC),
        spec::<ReleaseRequest, ReleaseResponse>(RELEASE_ID, RELEASE_DESC),
        spec::<AnswerRequest, AnswerResponse>(ANSWER_ID, ANSWER_DESC),
        spec::<SteerRequest, SteerResponse>(STEER_ID, STEER_DESC),
        spec::<AdoptRequest, AdoptResponse>(ADOPT_ID, ADOPT_DESC),
        spec::<NoInput, ModelList>(MODELS_ID, MODELS_DESC),
        spec::<NoInput, CommandList>(COMMANDS_ID, COMMANDS_DESC),
        spec::<SessionDeleted, ()>(ON_SESSION_DELETED_ID, ON_SESSION_DELETED_DESC),
        spec::<NoInput, SessionList>(SESSIONS_LIST_ID, SESSIONS_LIST_DESC),
        spec::<BackgroundListRequest, background_shape::ListAnswer>(
            BACKGROUND_LIST_ID,
            BACKGROUND_LIST_DESC,
        ),
        spec::<BackgroundReadRequest, background_shape::ReadAnswer>(
            BACKGROUND_READ_ID,
            BACKGROUND_READ_DESC,
        ),
        spec::<BackgroundStopRequest, background_shape::StopAnswer>(
            BACKGROUND_STOP_ID,
            BACKGROUND_STOP_DESC,
        ),
        spec::<background_shape::Notice, background_shape::Notice>(
            BACKGROUND_ON_CHANGED_ID,
            BACKGROUND_ON_CHANGED_DESC,
        ),
        spec::<PermissionsListRequest, permissions_shape::ListAnswer>(
            PERMISSIONS_LIST_ID,
            PERMISSIONS_LIST_DESC,
        ),
        spec::<PermissionsCheckRequest, permissions_shape::CheckAnswer>(
            PERMISSIONS_CHECK_ID,
            PERMISSIONS_CHECK_DESC,
        ),
        spec::<PermissionsRemoveRequest, permissions_shape::RemoveAnswer>(
            PERMISSIONS_REMOVE_ID,
            PERMISSIONS_REMOVE_DESC,
        ),
        spec::<RetryRelayRequest, permissions_shape::RetryAnswer>(
            PERMISSIONS_RETRY_RELAY_ID,
            PERMISSIONS_RETRY_RELAY_DESC,
        ),
        spec::<NoInput, inbox_shape::InboxAnswer>(INBOX_GET_ID, INBOX_GET_DESC),
        spec::<InboxSetRequest, inbox_shape::InboxAnswer>(INBOX_SET_ID, INBOX_SET_DESC),
        spec::<NeedsRequest, NeedsAnswer>(TERMINAL_NEEDS_ID, TERMINAL_NEEDS_DESC),
        spec::<SwitchNowRequest, SwitchNowAnswer>(SWITCH_NOW_ID, SWITCH_NOW_DESC),
        spec::<StopHoldersRequest, StopHoldersAnswer>(STOP_HOLDERS_ID, STOP_HOLDERS_DESC),
        spec::<NoInput, TerminalSessions>(TERMINALS_LIST_ID, TERMINALS_LIST_DESC),
        spec::<TerminalsSetRequest, TerminalSessions>(TERMINALS_SET_ID, TERMINALS_SET_DESC),
        spec::<TerminalsChanged, TerminalsChanged>(
            TERMINALS_ON_CHANGED_ID,
            TERMINALS_ON_CHANGED_DESC,
        ),
    ]
}

/// The registration of `id`: its description and schemas.
pub fn register_spec(id: &str) -> FunctionSpec {
    catalog()
        .into_iter()
        .find(|spec| spec.function_id == id)
        .unwrap_or_else(|| panic!("{id} is not in the harness's surface"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::config::NS;

    #[test]
    fn every_function_is_in_the_harness_namespace() {
        for spec in catalog() {
            assert!(
                spec.function_id.starts_with(&format!("{NS}::")),
                "{}",
                spec.function_id
            );
        }
    }

    #[test]
    fn a_turn_reads_as_the_harness_sends_it() {
        let turn: TurnRequest = serde_json::from_value(serde_json::json!({
            "session_id": "s1", "turn_id": "t1", "harness": "claude-code", "retry": true,
            "model": "claude-opus-5-5", "account": { "id": "work", "source": "session" },
            "_caller_worker_id": "harness"
        }))
        .unwrap();
        assert!(turn.retry && turn.message.is_none());
        assert_eq!(turn.account.unwrap().id, "work");
    }

    #[test]
    fn a_steer_reads_as_the_harness_sends_it() {
        let steer: SteerRequest = serde_json::from_value(serde_json::json!({
            "session_id": "s1", "turn_id": "t1", "harness": "claude-code",
            "message": { "role": "user", "content": [{ "type": "text", "text": "hi" }] },
            "user_entry_id": "e_1", "_caller_worker_id": "harness"
        }))
        .unwrap();
        assert_eq!(steer.user_entry_id, "e_1");
        assert_eq!(steer.message["content"][0]["text"], "hi");
    }
}
