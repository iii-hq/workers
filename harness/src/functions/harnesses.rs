//! The harnesses a Chat conversation can run in (tech-specs/2026-12-chat-harnesses).
//!
//! A harness is what runs a conversation: the agent loop, its tools and its
//! sign-in. `iii` is this worker's own loop and the default. Another agent
//! worker (claude-code, codex, …) becomes a harness by registering
//! `<namespace>::harness::describe`, which answers how it is called, whether
//! it can run now and which composer controls it supports.
//! `harness::harnesses::list` puts `iii` first and then every harness so
//! described, so the ADE and the apps draw the selector and the composer from
//! data, never from a list of harness ids.
//!
//! The model list is the harness's too: `harness::harnesses::models
//! { harness }` answers the models a conversation in that harness can pick,
//! grouped, in the shape of llm-router's catalogue. For `iii` it is
//! llm-router's (`router::provider::list` and `router::models::list`); another
//! harness answers `<namespace>::harness::models`. The Chat's model picker
//! reads it instead of the router, and `harness::harnesses::on-models-changed`
//! tells it when to read again. `harness::harnesses::commands { harness }`
//! forwards the same way to `<namespace>::harness::commands`, for the Chat's
//! `/` menu.
//!
//! `harness::send` runs a conversation in the request's `harness`, else in
//! the session's stored one, else in `iii` ([`wanted_harness`]); only
//! `harness::switch` moves a session to another harness. A foreign harness
//! is routed to the namespace that describes it, when that namespace also
//! registers `<namespace>::harness::turn` ([`resolve_route`]).

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use iii_sdk::protocol::CallRequest;
use iii_sdk::{Capture, IIIClient, Source};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::clients::session::StoredSession;
use crate::deps::Deps;
use crate::discovery::FunctionsSnapshot;
use crate::error::HarnessError;
use crate::observed::{Delivered, delivered_event};

pub const LIST_ID: &str = "harness::harnesses::list";
pub const LIST_DESC: &str = "Internal control-plane: the harnesses that can run a Chat conversation on this \
     engine (the agent loop, its tools and its sign-in), { default: \"iii\", harnesses: [{ id, name, \
     description, worker, state: \"ready\" | \"sign_in\" | \"install\" | \"soon\", detail?, mark?, \
     icon_svg?, account_family, limits_detail?, notice?: { text, url? }, full_only?, capabilities: { model, effort, profiles, attachments, compact, stop, switch_from, \
     switch_to, accounts, retry, steer, background, permissions, delegation, side_chats, instructions, limits } }] }. iii (this worker's own loop) comes first, \
     then every \
     harness an agent worker describes with `<namespace>::harness::describe`. Only `ready` harnesses \
     can start a conversation; one with `model` lists its models in harness::harnesses::models. One \
     with `accounts` runs each turn on a Claude Code account the harness resolves (the conversation's \
     `claude_account`, its project's pin, else tmux's global); one with `retry` takes harness::retry \
     after a failed turn; one with `steer` takes a message sent while its turn runs into that turn \
     (harness::send answers merged: true), else the message waits in the queue; one with \
     `background` lists the conversation's background shells and monitors in \
     `<id>::background::list|read|stop|on-changed` (H26); one with `permissions` lists and removes \
     the permission rules its conversations use in `<id>::permissions::list|remove` and retries a \
     card's relay in `<id>::permissions::retry-relay` (H27–H29); one with `delegation` and \
     `permissions` runs an agent's sub-agent (harness::spawn { harness }, H32); the conversations \
     of one with `side_chats` have side chats (harness::side-chat::open); one with `instructions` \
     gives a send's `options.system_prompt` to its agent; one with `limits` holds a conversation to a \
     function policy that asks the person (`options.functions.ask`), and `limits_detail` says why one \
     that could doesn't now. `mark` names the \
     provider mark that stands for a harness (\"claude-code\"), `icon_svg` is its own monochrome <svg>. \
     `account_family` names the accounts its turns run on in harness::accounts::list (\"claude-code\", \
     \"codex\"), null for none. `notice` is what a person should know before the first message to it, \
     with an https page to read more on; `full_only`: true says it can't ask before a step, so it takes \
     no message in a conversation on manual or auto.";

pub const MODELS_ID: &str = "harness::harnesses::models";
pub const MODELS_DESC: &str = "Internal control-plane: the models a Chat conversation in a harness can \
     pick, { harness, providers: [{ id, display_name?, available?, configured?, default_model?, \
     default_thinking_level?, icon_svg?, … }], models: [{ id, provider, display_name?, context_window?, \
     supports_thinking?, supports_thinking_off?, reasoning_efforts?, supports_vision?, … }], \
     model_options }, in the shape of llm-router's catalogue. `model_options: true` says that \
     harness::send takes options.model_options, picks from a row's option_descriptors. Takes { harness? } (default iii). iii's are llm-router's \
     (router::provider::list, router::models::list), rows passed through; another harness answers \
     `<namespace>::harness::models`. harness::send takes a row's id as `model` and its provider as \
     `provider`. Read it again on harness::harnesses::on-models-changed.";

pub const COMMANDS_ID: &str = "harness::harnesses::commands";
pub const COMMANDS_DESC: &str = "Internal control-plane: the slash commands a Chat conversation in a \
     harness can send, { harness, commands: [{ name, description, input_hint? }] }, names without the \
     `/`. Takes { harness? } (default iii). iii lists none (its `/` menu is the Chat's own skills and \
     /compact); another harness answers `<namespace>::harness::commands`, and one whose worker registers \
     no such function lists none. A message that starts with `/<name>` sends the command to the harness.";

pub const ON_MODELS_CHANGED_FN: &str = "harness::harnesses::on-models-changed";
pub const ON_MODELS_CHANGED_DESC: &str = "A harness's model list changed: { harness, provider? }; read \
     harness::harnesses::models { harness } again. For iii, llm-router's models or providers changed \
     (a provider registered, reconciled its models, came or went, or its credential changed).";

/// The internal observer target that turns llm-router's change events into
/// [`ON_MODELS_CHANGED_FN`] for `iii`.
pub const ON_ROUTER_CHANGED_ID: &str = "harness::harnesses::on-router-changed";
pub const ON_ROUTER_CHANGED_DESC: &str = "Internal: an observer of router::models::on-changed and \
     router::provider::on-changed; announces harness::harnesses::on-models-changed { harness: \"iii\" }.";

/// The harness worker's own loop: the default for new conversations, and the
/// harness of every session that names none.
pub const III: &str = "iii";

/// What an agent worker registers to describe itself as a harness.
pub const DESCRIBE_SUFFIX: &str = "::harness::describe";

/// What a described harness with `capabilities.model` registers to list its
/// models, in the namespace of its describe function.
pub const MODELS_SUFFIX: &str = "::harness::models";

/// What a harness registers to list its slash commands, in the namespace of
/// its describe function.
pub const COMMANDS_SUFFIX: &str = "::harness::commands";

/// What a routable harness registers to start a turn, in the namespace of
/// its describe function.
pub const TURN_SUFFIX: &str = "::harness::turn";

/// What a routable harness registers to stop a running turn.
pub const CANCEL_SUFFIX: &str = "::harness::cancel";

/// What a routable harness registers to take a question card's answer.
pub const ANSWER_SUFFIX: &str = "::harness::answer";

/// What a harness that declares `steer` registers to take a message sent
/// while its turn runs into that turn (chat-harnesses H24).
pub const STEER_SUFFIX: &str = "::harness::steer";

/// What a harness that declares `background` registers for the
/// conversation's background shells and monitors (chat-harnesses H26): the
/// person's tray calls them; agents may not (they would read and stop another
/// agent's processes).
pub const BACKGROUND_SUFFIXES: [&str; 4] = [
    "::background::list",
    "::background::read",
    "::background::stop",
    "::background::on-changed",
];

/// What an ACP harness registers for the agent options a chat picked: the person's composer reads and sets them; agents may not (they would loosen another agent's mode).
pub const OPTIONS_SUFFIXES: [&str; 4] = [
    "::harness::options::get",
    "::harness::options::set",
    "::harness::options::reset",
    "::harness::options::on-changed",
];

/// What a routable harness registers to give up a conversation before `harness::switch` moves it to another harness.
pub const RELEASE_SUFFIX: &str = "::harness::release";

/// What a routable harness registers to continue an agent session started outside iii. The import calls it; this harness only keeps agents from it.
pub const ADOPT_SUFFIX: &str = "::harness::adopt";

/// What an ACP harness registers to list its agent's sessions for the import dialog. The ADE web client calls it; this harness only keeps agents from it: the list names every session, with titles and folders.
pub const SESSIONS_SUFFIX: &str = "::harness::sessions";

const ROUTER_PROVIDER_LIST: &str = "router::provider::list";
const ROUTER_MODELS_LIST: &str = "router::models::list";
const ROUTER_ON_MODELS_CHANGED: &str = "router::models::on-changed";
const ROUTER_ON_PROVIDER_CHANGED: &str = "router::provider::on-changed";

/// How long one `<namespace>::harness::describe` may take before the list
/// leaves that harness out.
const DESCRIBE_TIMEOUT_MS: u64 = 3_000;

/// How long a model list (llm-router's, or a harness's own) may take.
const MODELS_TIMEOUT_MS: u64 = 10_000;

/// Longest harness id (a worker name), as session-manager accepts it.
const MAX_ID_LEN: usize = 64;
const MAX_NAME_CHARS: usize = 48;
const MAX_DESCRIPTION_CHARS: usize = 160;
const MAX_DETAIL_CHARS: usize = 200;
/// Largest `icon_svg` a description may carry: llm-router's bound for a
/// provider's.
const MAX_ICON_SVG_BYTES: usize = 32 * 1024;
/// Longest notice: one or two sentences. A longer one is left out, not cut:
/// half of it could say something else.
const MAX_NOTICE_CHARS: usize = 400;
const MAX_NOTICE_URL_BYTES: usize = 500;

/// Whether a harness can start a conversation now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HarnessState {
    /// Installed and signed in: it can run a conversation.
    Ready,
    /// Installed; the person must sign in first (`detail` says how).
    SignIn,
    /// The worker is present but the agent it drives is not installed.
    Install,
    /// Described but not available yet. A state this harness does not know
    /// reads as `soon`.
    #[serde(other)]
    Soon,
}

impl HarnessState {
    fn rank(self) -> u8 {
        match self {
            HarnessState::Ready => 0,
            HarnessState::SignIn => 1,
            HarnessState::Install => 2,
            HarnessState::Soon => 3,
        }
    }
}

/// What a harness supports: the composer controls, and whether a chat can
/// leave or enter it. A capability it does not name is one it does not
/// support, so a new one never shows on an older harness.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct HarnessCapabilities {
    /// The model picker: the harness lists its models in
    /// `harness::harnesses::models`. Without it the harness picks its model
    /// and the composer shows no model control.
    #[serde(default)]
    pub model: bool,
    /// The effort (thinking) control.
    #[serde(default)]
    pub effort: bool,
    /// Agent profiles and kits (iii-directory).
    #[serde(default)]
    pub profiles: bool,
    /// Images and files attached to a message.
    #[serde(default)]
    pub attachments: bool,
    /// A message's words can hold `@attachment(id="…")` where the person put
    /// a file, and its agent reads the file's name there. Without it an app
    /// leaves the token out of the words it sends.
    #[serde(default)]
    pub attachment_mentions: bool,
    /// The `/compact` command. iii compacts its own transcript; another
    /// harness that names it gets `/compact` as its turn's message and its
    /// agent compacts. Without it, `harness::send` refuses `/compact`.
    #[serde(default)]
    pub compact: bool,
    /// Stopping a running turn.
    #[serde(default)]
    pub stop: bool,
    /// A chat can move from this harness to another between turns
    /// (`harness::switch`).
    #[serde(default)]
    pub switch_from: bool,
    /// A chat that runs in another harness can move to this one between turns
    /// (`harness::switch`).
    #[serde(default)]
    pub switch_to: bool,
    /// Each turn runs on a Claude Code account (tmux's): the harness resolves
    /// it as it does for iii's `claude-code` turns (D139) and hands it to the
    /// worker as the turn's `account`, so the Chat's account controls, usage
    /// limit card and "Continue in" apply to the conversation.
    #[serde(default)]
    pub accounts: bool,
    /// `harness::retry` re-runs the conversation's failed last turn: the
    /// worker is handed a turn with `retry: true` and no message, and
    /// continues the conversation on a newly resolved account.
    #[serde(default)]
    pub retry: bool,
    /// A message sent while a turn runs reaches that turn at its agent's
    /// next model step, as iii's own steering does: the harness hands it to
    /// `<namespace>::harness::steer` and, when the worker takes it, appends
    /// it to the transcript and answers the send `merged: true`. Without it,
    /// or when the worker does not take it, the message waits in the queue
    /// for the turn to end.
    #[serde(default)]
    pub steer: bool,
    /// What was said aloud in the conversation and its agent has not read
    /// (home-views H63) reaches the agent beside the next message, as the
    /// turn's or the steer's `said`. Without it that is put at the head of the
    /// message itself.
    #[serde(default)]
    pub said: bool,
    /// The conversation's background shells and monitors, in
    /// `<id>::background::list|read|stop|on-changed` with acp-client's wire
    /// (chat-harnesses H26): the Chat shows its background tray when the
    /// four are listed. This harness keeps the flag and passes it on; iii's
    /// own are the jobs of `shell::exec_bg` ([`crate::background`]).
    #[serde(default)]
    pub background: bool,
    /// The permission rules its conversations use, listed and removed in
    /// `<id>::permissions::list|remove`, and a failed card relay retried in
    /// `<id>::permissions::retry-relay` (chat-harnesses H27–H29): the apps
    /// show the Permission rules screen when it is set. This harness keeps
    /// the flag and passes it on; iii's own loop has none.
    #[serde(default)]
    pub permissions: bool,
    /// Its worker runs an iii agent's sub-agent safely (chat-harnesses H32):
    /// a turn that carries `parent_session_id` never runs with more
    /// permission than the person's own conversations (no bypass mode, its
    /// own settings), its permission questions are cards only the person
    /// answers, and a sub-agent turn for a conversation the person started
    /// is refused. `harness::spawn { harness }` starts a child only in a
    /// harness that declares it and `permissions`. iii's own loop runs its
    /// sub-agents itself and declares none.
    #[serde(default)]
    pub delegation: bool,
    /// Its conversations have side chats (`harness::side-chat::open`). In
    /// another harness's a side chat is an iii session that consults the
    /// conversation (chat-harnesses H34): the harness answers
    /// `<id>::permissions::check` with what the conversation may do now, and
    /// its transcript is in session-manager. A client shows no side chat
    /// where it is not set.
    #[serde(default)]
    pub side_chats: bool,
    /// A send's `options.system_prompt` reaches its agent beside the agent's
    /// own system prompt, as the turn's `instructions` (chat-harnesses H47),
    /// and stays with the conversation. Without it the option is dropped.
    #[serde(default)]
    pub instructions: bool,
    /// It holds a conversation with limits (a function policy that asks the
    /// person, chat-harnesses H53) to them: a turn with `limited: true` lets
    /// its agent skip no permission question, and every shell command goes
    /// past `harness::limits::check`. Without it such a conversation still
    /// runs there, and only the agent's own rules hold it.
    #[serde(default)]
    pub limits: bool,
}

/// What a person should know of a harness before the first message to it, such
/// as whose account pays for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HarnessNotice {
    /// One or two plain sentences that name the harness, at most 400
    /// characters.
    pub text: String,
    /// An `https` page to read more on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// One harness in the catalogue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HarnessEntry {
    /// What a session records as its `harness` (a worker name; `iii` for
    /// this worker's own loop).
    pub id: String,
    /// The name on screen ("iii", "Claude Code").
    pub name: String,
    /// One line under the name.
    pub description: String,
    /// The worker that runs it.
    pub worker: String,
    pub state: HarnessState,
    /// What to do about the state ("Run `codex login` on this computer").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The provider mark that stands for the harness, by provider id
    /// (`claude-code`, `openai-codex`): it runs that provider's agent. A
    /// client that carries the mark draws it in its brand colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<String>,
    /// The harness's own mark: one monochrome `<svg>` document, for a client
    /// that carries none for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_svg: Option<String>,
    /// The account family its turns run on (harness-hub D101): a family id
    /// of `harness::accounts::list`, `null` for none. Always written.
    #[serde(default)]
    pub account_family: Option<String>,
    /// What a client shows before the first message to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<HarnessNotice>,
    /// It can't ask before a step, so it takes no message in a conversation
    /// on `manual` or `auto`. Its worker is what refuses one; a client says so
    /// before that. Written only when it is so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub full_only: bool,
    /// Why a harness that can hold a conversation to its limits doesn't
    /// declare `limits` now, for the person: a rule of theirs in its agent
    /// lets it past them (chat-harnesses H56).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits_detail: Option<String>,
    pub capabilities: HarnessCapabilities,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct HarnessesListRequest {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HarnessesListResponse {
    /// The harness a new conversation runs in unless the person picks
    /// another: `iii`.
    pub default: String,
    /// `iii` first, then the described harnesses: `ready` ones, then
    /// `sign_in`, `install` and `soon`, each by name.
    pub harnesses: Vec<HarnessEntry>,
}

/// The answer of `<namespace>::harness::describe`: an entry whose `worker`
/// may be left out (it is then the function's namespace).
#[derive(Debug, Clone, Deserialize)]
struct Description {
    id: String,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    worker: Option<String>,
    state: HarnessState,
    #[serde(default)]
    detail: Option<String>,
    // Read as any JSON value: a mark or icon of the wrong type is dropped
    // alone (H20), where a typed field would leave the harness out.
    #[serde(default)]
    mark: Option<Value>,
    #[serde(default)]
    icon_svg: Option<Value>,
    /// Read as any JSON value too: one that is no family id is dropped.
    #[serde(default)]
    account_family: Option<Value>,
    #[serde(default)]
    notice: Option<Value>,
    #[serde(default)]
    full_only: Option<Value>,
    limits_detail: Option<String>,
    #[serde(default)]
    capabilities: HarnessCapabilities,
}

/// The harness worker's own loop, as the catalogue lists it.
pub fn iii_entry() -> HarnessEntry {
    HarnessEntry {
        id: III.into(),
        name: "iii".into(),
        description: "Built in: any model, your functions and agents".into(),
        worker: "harness".into(),
        state: HarnessState::Ready,
        detail: None,
        mark: None,
        icon_svg: None,
        // Its `claude-code` turns run on Claude Code's accounts (D139).
        account_family: Some(crate::accounts_facade::tmux::CLAUDE_CODE.into()),
        notice: None,
        full_only: false,
        limits_detail: None,
        capabilities: HarnessCapabilities {
            model: true,
            effort: true,
            profiles: true,
            attachments: true,
            attachment_mentions: true,
            compact: true,
            stop: true,
            switch_from: false,
            switch_to: false,
            accounts: true,
            retry: true,
            steer: true,
            said: true,
            background: true,
            permissions: false,
            delegation: false,
            side_chats: true,
            instructions: true,
            limits: true,
        },
    }
}

pub async fn list(
    deps: &Deps,
    _request: HarnessesListRequest,
) -> Result<HarnessesListResponse, HarnessError> {
    let (snapshot, described) = describe_all(deps).await;
    deps.routes.remember(&snapshot, targets(&described));
    Ok(catalogue(described.iter().map(|(function_id, value)| {
        (function_id.as_str(), value.clone())
    })))
}

/// Every describe function's answer, by function id (sorted), leaving out
/// the ones that failed or timed out, with the registry snapshot they were
/// found in. The snapshot is read before the calls, so a registry change
/// during them leaves the routes remembered from them stale.
pub(crate) async fn describe_all(deps: &Deps) -> (Arc<FunctionsSnapshot>, Vec<(String, Value)>) {
    let snapshot = deps.functions().await;
    let describers = describe_functions(&snapshot);
    let calls = describers
        .iter()
        .map(|function_id| describe(deps, function_id));
    let answers = futures_util::future::join_all(calls).await;
    let described = describers
        .into_iter()
        .zip(answers)
        .filter_map(|(function_id, answer)| answer.map(|value| (function_id, value)))
        .collect();
    (snapshot, described)
}

/// Every `<namespace>::harness::describe` the registry knows, sorted.
pub(crate) fn describe_functions(snapshot: &FunctionsSnapshot) -> Vec<String> {
    let mut ids: Vec<String> = snapshot
        .internal_ids
        .iter()
        .cloned()
        .chain(snapshot.functions.iter().map(|f| f.function_id.clone()))
        .filter(|id| is_describe_function(id))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

fn is_describe_function(function_id: &str) -> bool {
    function_id
        .strip_suffix(DESCRIBE_SUFFIX)
        .is_some_and(|namespace| !namespace.is_empty() && !namespace.contains("::"))
}

/// One describe call; `None` (logged) when it fails or times out.
async fn describe(deps: &Deps, function_id: &str) -> Option<Value> {
    let call = deps.iii.call(CallRequest {
        function_id: function_id.to_string(),
        payload: json!({}),
        action: None,
        timeout_ms: Some(DESCRIBE_TIMEOUT_MS),
    });
    match tokio::time::timeout(Duration::from_millis(DESCRIBE_TIMEOUT_MS + 500), call).await {
        Ok(Ok(value)) => Some(value),
        Ok(Err(error)) => {
            tracing::warn!(%function_id, error = %error, "harness describe failed; left out of the list");
            None
        }
        Err(_) => {
            tracing::warn!(%function_id, "harness describe timed out; left out of the list");
            None
        }
    }
}

/// `iii` first, then each valid description once, sorted by state and then
/// by name. Of the functions that claim an id, the one in the namespace the
/// id names keeps it, else the first: the list never shows an impostor's
/// name and state for an id a send can route to.
pub fn catalogue<'a>(
    described: impl IntoIterator<Item = (&'a str, Value)>,
) -> HarnessesListResponse {
    let mut entries: Vec<(HarnessEntry, bool)> = Vec::new();
    for (function_id, value) in described {
        let declared = |field: &str| value.get(field).is_some_and(|v| !v.is_null());
        let (declared_mark, declared_icon) = (declared("mark"), declared("icon_svg"));
        let declared_notice = declared("notice");
        let odd_full_only = declared("full_only") && !value["full_only"].is_boolean();
        match entry_from(function_id, value) {
            Ok(entry) if entry.id == III => {
                tracing::warn!(%function_id, "a harness cannot claim iii; description left out");
            }
            Ok(entry) => {
                if declared_mark && entry.mark.is_none() {
                    tracing::warn!(%function_id, "harness mark is not a provider id; left out");
                }
                if declared_icon && entry.icon_svg.is_none() {
                    tracing::warn!(%function_id, "harness icon_svg is not an <svg> document within 32 KiB; left out");
                }
                if declared_notice && entry.notice.is_none() {
                    tracing::warn!(%function_id, "harness notice is not {{ text, url? }} with at most 400 characters and an https url; left out");
                }
                if odd_full_only {
                    tracing::warn!(%function_id, "harness full_only is neither true nor false; left out");
                }
                let own = namespace_of(function_id) == entry.id;
                match entries.iter_mut().find(|(e, _)| e.id == entry.id) {
                    None => entries.push((entry, own)),
                    Some(listed) if own && !listed.1 => *listed = (entry, own),
                    Some(_) => {
                        tracing::warn!(%function_id, id = %entry.id, "harness id already listed; description left out");
                    }
                }
            }
            Err(reason) => {
                tracing::warn!(%function_id, %reason, "malformed harness description left out");
            }
        }
    }
    let mut entries: Vec<HarnessEntry> = entries.into_iter().map(|(e, _)| e).collect();
    entries.sort_by(|a, b| match a.state.rank().cmp(&b.state.rank()) {
        Ordering::Equal => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        other => other,
    });
    let mut harnesses = vec![iii_entry()];
    harnesses.extend(entries);
    HarnessesListResponse {
        default: III.into(),
        harnesses,
    }
}

pub(crate) fn namespace_of(function_id: &str) -> &str {
    function_id
        .strip_suffix(DESCRIBE_SUFFIX)
        .unwrap_or(function_id)
}

fn entry_from(function_id: &str, value: Value) -> Result<HarnessEntry, String> {
    let description: Description =
        serde_json::from_value(value).map_err(|error| error.to_string())?;
    if !is_harness_id(&description.id) {
        return Err(format!("id {:?} is not a worker name", description.id));
    }
    let name = description.name.trim();
    if name.is_empty() {
        return Err("name is empty".into());
    }
    let namespace = namespace_of(function_id);
    let worker = description
        .worker
        .map(|w| w.trim().to_string())
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| namespace.to_string());
    let capabilities = description.capabilities;
    let mark = description
        .mark
        .as_ref()
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|m| is_harness_id(m))
        .map(str::to_string);
    let icon_svg = description
        .icon_svg
        .as_ref()
        .and_then(Value::as_str)
        .and_then(accepted_icon_svg);
    let account_family = account_family_of(
        &description.id,
        description.account_family.as_ref(),
        &capabilities,
    );
    let detail = |detail: Option<String>| {
        let detail = detail.map(|d| clipped(d.trim(), MAX_DETAIL_CHARS));
        detail.filter(|d| !d.is_empty())
    };
    Ok(HarnessEntry {
        id: description.id,
        name: clipped(name, MAX_NAME_CHARS),
        description: clipped(description.description.trim(), MAX_DESCRIPTION_CHARS),
        worker,
        state: description.state,
        detail: detail(description.detail),
        mark,
        icon_svg,
        account_family,
        notice: description.notice.as_ref().and_then(accepted_notice),
        full_only: description.full_only == Some(Value::Bool(true)),
        limits_detail: detail(description.limits_detail).filter(|_| !capabilities.limits),
        capabilities,
    })
}

/// The notice a description gives, as it is, or none: one with a part a
/// client couldn't show would say less than its worker meant.
fn accepted_notice(notice: &Value) -> Option<HarnessNotice> {
    let notice = notice.is_object().then(|| notice.clone())?;
    let notice: HarnessNotice = serde_json::from_value(notice).ok()?;
    let said = !notice.text.trim().is_empty() && notice.text.chars().count() <= MAX_NOTICE_CHARS;
    let reachable = notice.url.as_ref().is_none_or(|url| {
        url.len() <= MAX_NOTICE_URL_BYTES
            && !url.contains(|c: char| c.is_whitespace() || c.is_control())
            && url
                .strip_prefix("https://")
                .is_some_and(|rest| !rest.is_empty())
    });
    (said && reachable).then_some(notice)
}

/// The families several harnesses share besides `claude-code` (harness-hub
/// contract §1.1).
const SHARED_FAMILIES: [&str; 2] = [crate::accounts_facade::tmux::CODEX, "antigravity"];

/// The account family harness `id` runs on (harness-hub D101): what its
/// description names, when that is a shared family or the harness's own id;
/// else, for one that declares `accounts` (today's meaning: Claude Code's
/// accounts, P43), `claude-code`; else none. `claude-code` is never taken
/// from the name alone: only a harness with `accounts` is given one of its
/// accounts, so the family's `runs` lists no harness that isn't on them.
fn account_family_of(
    id: &str,
    declared: Option<&Value>,
    capabilities: &HarnessCapabilities,
) -> Option<String> {
    let declared = declared.and_then(Value::as_str).map(str::trim);
    if let Some(family) = declared
        && (family == id || SHARED_FAMILIES.contains(&family))
        && family != crate::accounts_facade::tmux::CLAUDE_CODE
    {
        return Some(family.to_string());
    }
    capabilities
        .accounts
        .then(|| crate::accounts_facade::tmux::CLAUDE_CODE.to_string())
}

/// The `<svg>` document a description gives, trimmed, when it is one and
/// within [`MAX_ICON_SVG_BYTES`]: llm-router's rule for a provider's
/// `icon_svg`, so the clients' guards read both alike. Anything else leaves
/// the harness without its own mark, not out of the list.
fn accepted_icon_svg(svg: &str) -> Option<String> {
    let svg = svg.trim();
    let starts_like_svg = svg.starts_with("<svg") || svg.starts_with("<?xml");
    (starts_like_svg && svg.ends_with("</svg>") && svg.len() <= MAX_ICON_SVG_BYTES)
        .then(|| svg.to_string())
}

/// A group of models in the picker: for `iii`, a `router::provider::list`
/// row as llm-router answers it. The fields the Chat reads are named; every
/// other field passes through.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelGroup {
    /// What a model names as its `provider`, and `harness::send` takes as
    /// `provider`.
    pub id: String,
    /// The name on screen; the id when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// `false`: the group cannot run now (its worker is away); the picker
    /// shows its models disabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available: Option<bool>,
    /// `false`: the group needs setting up first (a credential); the picker
    /// shows it as a setup row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured: Option<bool>,
    /// The model to start on when nothing else names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    /// The effort to start with on that model; absent means none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_thinking_level: Option<String>,
    /// The group's mark: one monochrome `<svg>` document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_svg: Option<String>,
    /// Every other field of the row (llm-router's credential diagnostics,
    /// discovery, …), as the harness gave it.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A model in the picker: for `iii`, a `router::models::list` row as
/// llm-router answers it. The fields the Chat reads are named; every other
/// field passes through.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelRow {
    /// What `harness::send` takes as `model`.
    pub id: String,
    /// The `id` of its group.
    pub provider: String,
    /// The name on screen; the id when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// Tokens the model reads: the context meter's limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    /// Whether the effort control applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_thinking: Option<bool>,
    /// Whether the effort can be switched off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_thinking_off: Option<bool>,
    /// The efforts to pick from, `[{ effort, description?, default? }]`;
    /// `default: true` marks the one the model runs at when none is named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_efforts: Option<Vec<Value>>,
    /// Whether the model reads images.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_vision: Option<bool>,
    /// Every other field of the row (limits, pricing, …), as the harness
    /// gave it.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct HarnessModelsRequest {
    /// The harness whose models to list, an id of `harness::harnesses::list`.
    /// Omit for `iii`.
    #[serde(default)]
    pub harness: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HarnessModelsResponse {
    /// The harness the list is for.
    pub harness: String,
    /// The groups, in the harness's order (for `iii`, llm-router's).
    pub providers: Vec<ModelGroup>,
    /// The models, in the harness's order (for `iii`, llm-router's, best
    /// first). Empty for a harness without the model control.
    pub models: Vec<ModelRow>,
    /// This harness takes `options.model_options` on `harness::send` and hands
    /// them on, so a row's `option_descriptors` can be picked. One without this
    /// field passes the descriptors through and drops the picks.
    pub model_options: bool,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct HarnessCommandsRequest {
    /// The harness whose slash commands to list, an id of
    /// `harness::harnesses::list`. Omit for `iii`.
    #[serde(default)]
    pub harness: Option<String>,
}

/// A slash command of a harness's own agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SlashCommand {
    /// What follows the `/`.
    pub name: String,
    /// What it does, on one line.
    #[serde(default)]
    pub description: String,
    /// What to type after the name, when it takes input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HarnessCommandsResponse {
    /// The harness the list is for.
    pub harness: String,
    /// The commands, in the harness's order. Empty for `iii` and for a
    /// harness that lists none.
    pub commands: Vec<SlashCommand>,
}

/// What `harness::harnesses::on-models-changed` carries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelsChangedEvent {
    /// The harness whose list changed.
    pub harness: String,
    /// The group the change is about, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

/// The fields of llm-router's change events this worker reads.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct RouterChange {
    #[serde(default)]
    pub provider: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RouterChangeAck {
    pub ok: bool,
}

/// The requested harness id, trimmed; `iii` when omitted or blank.
fn requested_harness(harness: Option<String>) -> String {
    harness
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| III.to_string())
}

pub async fn models(
    deps: &Deps,
    request: HarnessModelsRequest,
) -> Result<HarnessModelsResponse, HarnessError> {
    let harness = requested_harness(request.harness);
    if harness == III {
        return router_models(deps).await;
    }
    if !is_harness_id(&harness) {
        return Err(HarnessError::InvalidRequest(format!(
            "harness {harness:?} is not a harness id (a worker name)"
        )));
    }
    let (snapshot, described) = describe_all(deps).await;
    deps.routes.remember(&snapshot, targets(&described));
    let Some((function_id, entry)) = find_described(&harness, described) else {
        return Err(HarnessError::rejected(
            "unknown_harness",
            format!("no harness {harness:?} on this engine; harness::harnesses::list names them"),
            json!({ "harness": harness }),
        ));
    };
    if !entry.capabilities.model {
        return Ok(HarnessModelsResponse {
            harness,
            providers: Vec::new(),
            models: Vec::new(),
            model_options: true,
        });
    }
    let namespace = function_id
        .strip_suffix(DESCRIBE_SUFFIX)
        .unwrap_or(&function_id);
    let models_fn = format!("{namespace}{MODELS_SUFFIX}");
    let answer = call_for_models(deps, &models_fn).await?;
    Ok(model_list(
        harness,
        answer.get("providers"),
        answer.get("models"),
        &models_fn,
    ))
}

pub async fn commands(
    deps: &Deps,
    request: HarnessCommandsRequest,
) -> Result<HarnessCommandsResponse, HarnessError> {
    let harness = requested_harness(request.harness);
    if harness == III {
        return Ok(command_list(harness, None, III));
    }
    if !is_harness_id(&harness) {
        return Err(HarnessError::InvalidRequest(format!(
            "harness {harness:?} is not a harness id (a worker name)"
        )));
    }
    let (snapshot, described) = describe_all(deps).await;
    deps.routes.remember(&snapshot, targets(&described));
    let Some((function_id, _)) = find_described(&harness, described) else {
        return Err(HarnessError::rejected(
            "unknown_harness",
            format!("no harness {harness:?} on this engine; harness::harnesses::list names them"),
            json!({ "harness": harness }),
        ));
    };
    let Some(commands_fn) = commands_function(&snapshot, &function_id) else {
        return Ok(command_list(harness, None, &function_id));
    };
    let answer = call_for_models(deps, &commands_fn).await?;
    Ok(command_list(harness, answer.get("commands"), &commands_fn))
}

/// `<namespace>::harness::commands` of the describe function `describe_fn`,
/// when the registry has it.
fn commands_function(snapshot: &FunctionsSnapshot, describe_fn: &str) -> Option<String> {
    let id = format!("{}{COMMANDS_SUFFIX}", namespace_of(describe_fn));
    registered(snapshot, &id).then_some(id)
}

/// A command list from a harness's answer: the rows that carry a name, in
/// order; a malformed row is left out and logged.
pub fn command_list(
    harness: String,
    commands: Option<&Value>,
    source: &str,
) -> HarnessCommandsResponse {
    let commands = rows(commands, source)
        .into_iter()
        .filter(|c: &SlashCommand| !c.name.trim().is_empty())
        .collect();
    HarnessCommandsResponse { harness, commands }
}

/// `iii`'s models: llm-router's providers and chat models, rows passed
/// through.
async fn router_models(deps: &Deps) -> Result<HarnessModelsResponse, HarnessError> {
    let (providers, models) = tokio::join!(
        call_for_models(deps, ROUTER_PROVIDER_LIST),
        call_for_models(deps, ROUTER_MODELS_LIST),
    );
    let (providers, models) = (providers?, models?);
    Ok(model_list(
        III.to_string(),
        providers.get("providers"),
        models.get("models"),
        "llm-router",
    ))
}

async fn call_for_models(deps: &Deps, function_id: &str) -> Result<Value, HarnessError> {
    let call = deps.iii.call(CallRequest {
        function_id: function_id.to_string(),
        payload: json!({}),
        action: None,
        timeout_ms: Some(MODELS_TIMEOUT_MS),
    });
    match tokio::time::timeout(Duration::from_millis(MODELS_TIMEOUT_MS + 500), call).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(HarnessError::Dependency(format!("{function_id}: {error}"))),
        Err(_) => Err(HarnessError::Dependency(format!(
            "{function_id} did not answer within {MODELS_TIMEOUT_MS} ms"
        ))),
    }
}

/// The described harness `harness` names, with its describe function: the
/// one the catalogue lists for the id.
pub(crate) fn find_described(
    harness: &str,
    described: impl IntoIterator<Item = (String, Value)>,
) -> Option<(String, HarnessEntry)> {
    let mut first = None;
    for (function_id, value) in described {
        let Some(entry) = entry_from(&function_id, value)
            .ok()
            .filter(|entry| entry.id == harness)
        else {
            continue;
        };
        if namespace_of(&function_id) == harness {
            return Some((function_id, entry));
        }
        first.get_or_insert((function_id, entry));
    }
    first
}

/// A model list from a harness's answer: the rows that carry an id (and a
/// model its group), in order; a malformed row is left out and logged.
pub fn model_list(
    harness: String,
    providers: Option<&Value>,
    models: Option<&Value>,
    source: &str,
) -> HarnessModelsResponse {
    let providers: Vec<ModelGroup> = rows(providers, source)
        .into_iter()
        .filter(|group: &ModelGroup| !group.id.trim().is_empty())
        .collect();
    let models: Vec<ModelRow> = rows(models, source)
        .into_iter()
        .filter(|model: &ModelRow| !model.id.trim().is_empty() && !model.provider.trim().is_empty())
        .collect();
    HarnessModelsResponse {
        harness,
        providers,
        models,
        model_options: true,
    }
}

fn rows<T: DeserializeOwned>(value: Option<&Value>, source: &str) -> Vec<T> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match serde_json::from_value::<T>(item.clone()) {
            Ok(row) => Some(row),
            Err(error) => {
                tracing::warn!(%source, %error, "malformed list row left out");
                None
            }
        })
        .collect()
}

/// llm-router's models or providers changed: `iii`'s list did.
pub async fn on_router_changed(
    deps: &Deps,
    delivered: Delivered<RouterChange>,
) -> Result<RouterChangeAck, HarnessError> {
    let provider = delivered_event(delivered).and_then(|change| change.provider);
    let event = ModelsChangedEvent {
        harness: III.into(),
        provider,
    };
    crate::events::emit_void(
        &deps.iii,
        ON_MODELS_CHANGED_FN,
        serde_json::to_value(event).unwrap_or(Value::Null),
    )
    .await;
    Ok(RouterChangeAck { ok: true })
}

/// Observe llm-router's change events with [`ON_ROUTER_CHANGED_ID`]. Each
/// observer stays pending while llm-router is away, and is observed again
/// after an absence past the grace period.
pub fn observe_router_changes(iii: &IIIClient) {
    for source in [ROUTER_ON_MODELS_CHANGED, ROUTER_ON_PROVIDER_CHANGED] {
        let iii = iii.clone();
        let _kept = crate::observers::keep(move || {
            iii.observe(
                Source::function(source).capture([Capture::Output]),
                ON_ROUTER_CHANGED_ID,
            )
        });
    }
    tracing::info!(
        target_fn = ON_ROUTER_CHANGED_ID,
        "observing llm-router's model and provider changes"
    );
}

fn clipped(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// A worker-style name, as session-manager stores a session's `harness`:
/// lowercase ASCII letters, digits and `-`, starting with a letter.
pub fn is_harness_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The harness a session runs in, from what session-manager stored: its
/// `harness`, else `metadata.agent` (what agent workers wrote before the
/// field existed), else `iii`.
pub fn session_harness(harness: Option<&str>, metadata: Option<&Map<String, Value>>) -> String {
    harness
        .filter(|h| !h.is_empty())
        .or_else(|| {
            metadata
                .and_then(|m| m.get("agent"))
                .and_then(Value::as_str)
                .filter(|agent| !agent.is_empty())
        })
        .unwrap_or(III)
        .to_string()
}

/// A send that names another harness than the session's stored one is
/// refused; only `harness::switch` moves a session to another harness.
pub fn check_session_harness(
    requested: Option<&str>,
    session_id: &str,
    stored: &str,
) -> Result<(), HarnessError> {
    match requested {
        Some(requested) if requested != stored => Err(HarnessError::rejected(
            "harness_mismatch",
            format!(
                "Session {session_id} runs in {stored:?}, not {requested:?}. {}",
                if stored != III {
                    "Its harness can be switched from the harness selector.".to_string()
                } else {
                    format!("Start a new chat in {requested} instead.")
                }
            ),
            json!({ "session_id": session_id, "harness": stored, "requested": requested }),
        )),
        _ => Ok(()),
    }
}

/// The harness a send runs in: the request's, else the existing session's
/// stored one (raw: `metadata.agent` alone keeps a session on `iii`), else
/// `iii`. A request that names another harness than an existing session's
/// is `harness_mismatch`; an existing session with no stored harness runs in
/// `iii`.
pub fn wanted_harness(
    requested: Option<&str>,
    session_id: Option<&str>,
    stored: Option<&StoredSession>,
) -> Result<String, HarnessError> {
    let requested = requested.filter(|h| !h.is_empty());
    let Some(stored) = stored else {
        return Ok(requested.unwrap_or(III).to_string());
    };
    let current = stored
        .harness
        .as_deref()
        .filter(|h| !h.is_empty())
        .unwrap_or(III);
    check_session_harness(requested, session_id.unwrap_or_default(), current)?;
    Ok(current.to_string())
}

/// An iii turn on an existing session (a notification, a re-tasked child) is
/// refused when the session's stored harness is another one.
pub fn refuse_iii_turn(session_id: &str, stored_harness: Option<&str>) -> Result<(), HarnessError> {
    match stored_harness.filter(|h| !h.is_empty()) {
        Some(stored) => check_session_harness(Some(III), session_id, stored),
        None => Ok(()),
    }
}

/// Where a foreign harness's turns go: the namespace whose
/// `<namespace>::harness::describe` claims the id, and the name and worker
/// it describes (for messages a person reads).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignTarget {
    pub harness: String,
    pub namespace: String,
    pub name: String,
    pub worker: String,
    /// The harness declares `accounts`: each turn gets a Claude Code account.
    pub accounts: bool,
    /// The account family its turns resolve an account in (harness-hub
    /// W8): `claude-code` with `accounts`, else what it declares
    /// (`codex`); none: no account.
    pub account_family: Option<String>,
    /// The harness declares `retry`: `harness::retry` re-runs a failed turn.
    pub retry: bool,
    /// Whether it takes `/compact` (`capabilities.compact`): `harness::send`
    /// passes the command to it as its turn's message instead of refusing it.
    pub compact: bool,
    /// The harness declares `steer`: a send while its turn runs is handed to
    /// `<namespace>::harness::steer` before it would be queued.
    pub steer: bool,
    /// The harness declares `said`: what was said aloud reaches its agent
    /// beside the message, as the turn's `said`.
    pub said: bool,
    /// The harness declares `effort`: a turn's `thinking_level` reaches its
    /// effort control.
    pub effort: bool,
    /// The harness declares `permissions`: its agent's permission questions
    /// reach the person as Chat cards and the Needs-you index.
    pub permissions: bool,
    /// The harness declares `delegation`: its worker runs an agent's
    /// sub-agent safely. With `permissions`, it may run one
    /// (`harness::spawn { harness }`, chat-harnesses H32).
    pub delegation: bool,
    /// The harness declares `side_chats`: `<id>::permissions::check` says
    /// what one of its conversations may do, so a side chat can consult it
    /// (`harness::side-chat::open`, chat-harnesses H34).
    pub side_chats: bool,
    /// The harness declares `instructions`: a send's `system_prompt` reaches
    /// its agent.
    pub instructions: bool,
    /// The harness declares `limits`: it holds a conversation to a policy
    /// that asks.
    pub limits: bool,
    /// Why it doesn't now ([`HarnessEntry::limits_detail`]).
    pub limits_detail: Option<String>,
}

/// Where a send runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Iii,
    Foreign(ForeignTarget),
}

#[derive(Default)]
struct RouteCache {
    /// The registry snapshot the targets were described in. Weak, so the
    /// address it compares by stays allocated and is never another
    /// snapshot's.
    from: Weak<FunctionsSnapshot>,
    targets: HashMap<String, ForeignTarget>,
}

/// Harness id to [`ForeignTarget`], filled by catalogue reads. It holds only
/// while the registry snapshot is the one it was read from:
/// `discovery::apply_with_internal` swaps the snapshot on every registry
/// change, internal ids included.
#[derive(Clone, Default)]
pub struct Routes(Arc<Mutex<RouteCache>>);

/// Harness id to its target in `described`. Only the namespace the id
/// names serves it, so no other registrant can take a harness's
/// conversations; a description of another namespace's id stays list-only.
pub fn targets(described: &[(String, Value)]) -> HashMap<String, ForeignTarget> {
    let mut targets = HashMap::new();
    for (function_id, value) in described {
        let Ok(entry) = entry_from(function_id, value.clone()) else {
            continue;
        };
        let namespace = namespace_of(function_id);
        if entry.id == III || entry.id != namespace {
            continue;
        }
        targets.insert(
            entry.id.clone(),
            ForeignTarget {
                harness: entry.id,
                namespace: namespace.to_string(),
                name: entry.name,
                worker: entry.worker,
                accounts: entry.capabilities.accounts,
                account_family: entry.account_family.clone(),
                retry: entry.capabilities.retry,
                compact: entry.capabilities.compact,
                steer: entry.capabilities.steer,
                said: entry.capabilities.said,
                effort: entry.capabilities.effort,
                permissions: entry.capabilities.permissions,
                delegation: entry.capabilities.delegation,
                side_chats: entry.capabilities.side_chats,
                instructions: entry.capabilities.instructions,
                limits: entry.capabilities.limits,
                limits_detail: entry.limits_detail,
            },
        );
    }
    targets
}

impl Routes {
    /// Replace the map with `targets`, read from the snapshot `from`.
    pub fn remember(&self, from: &Arc<FunctionsSnapshot>, targets: HashMap<String, ForeignTarget>) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = RouteCache {
            from: Arc::downgrade(from),
            targets,
        };
    }

    /// The target of `harness`, when the map was read from the snapshot
    /// `now`.
    pub fn lookup(&self, now: &Arc<FunctionsSnapshot>, harness: &str) -> Option<ForeignTarget> {
        let cache = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if !std::ptr::eq(cache.from.as_ptr(), Arc::as_ptr(now)) {
            return None;
        }
        cache.targets.get(harness).cloned()
    }

    /// Have the next lookup read the descriptions again: what a harness says
    /// of itself changes without the registry, too.
    pub fn forget(&self) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = RouteCache::default();
    }

    /// The names of those that hold a conversation to a policy that asks, when
    /// the map was read from the snapshot `now`.
    pub fn holding(&self, now: &Arc<FunctionsSnapshot>) -> Vec<String> {
        let cache = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if !std::ptr::eq(cache.from.as_ptr(), Arc::as_ptr(now)) {
            return Vec::new();
        }
        let holding = cache.targets.values().filter(|target| target.limits);
        let mut names: Vec<_> = holding.map(|target| target.name.clone()).collect();
        names.sort();
        names
    }
}

/// Whether `namespace` registers its `<namespace>::harness::turn`. Owning
/// workers register it internal, so the snapshot's internal ids count.
pub fn turn_registered(snapshot: &FunctionsSnapshot, namespace: &str) -> bool {
    registered(snapshot, &format!("{namespace}{TURN_SUFFIX}"))
}

/// Whether the registry has `function_id`, internal or not.
pub(crate) fn registered(snapshot: &FunctionsSnapshot, function_id: &str) -> bool {
    snapshot.internal_ids.contains(function_id)
        || snapshot
            .functions
            .iter()
            .any(|f| f.function_id == function_id)
}

/// Where a send runs ([`wanted_harness`]), with the existing session it
/// read. A foreign harness is found in the route map; a miss costs one
/// catalogue read.
pub async fn resolve_route(
    deps: &Deps,
    requested: Option<&str>,
    session_id: Option<&str>,
) -> Result<(Route, Option<StoredSession>), HarnessError> {
    let stored = match session_id {
        Some(id) => deps.session().await.stored(id).await?,
        None => None,
    };
    let harness = wanted_harness(requested, session_id, stored.as_ref())?;
    if harness == III {
        return Ok((Route::Iii, stored));
    }
    let now = deps.functions().await;
    let (snapshot, target) = match deps.routes.lookup(&now, &harness) {
        Some(target) => (now, Some(target)),
        None => {
            let (snapshot, described) = describe_all(deps).await;
            // Picked from this read, not the shared map: another catalogue
            // read may replace the map before a lookup could run.
            let found = targets(&described);
            let target = found.get(&harness).cloned();
            deps.routes.remember(&snapshot, found);
            (snapshot, target)
        }
    };
    let Some(target) = target else {
        let stored_harness = stored.as_ref().and_then(|s| s.harness.as_deref());
        if let (Some(id), true) = (session_id, stored_harness == Some(harness.as_str())) {
            // Its worker is gone, or its entry was removed or disabled; the
            // session's last foreign turn still knows what it was called.
            let message = match super::ext_turn::get_record(deps, id).await? {
                Some(last) => format!(
                    "{} is not available: the {} worker is not running.",
                    last.name, last.worker
                ),
                None => format!("{harness} is not available: its worker is not running."),
            };
            return Err(HarnessError::rejected(
                "harness_unavailable",
                message,
                json!({ "harness": harness }),
            ));
        }
        return Err(HarnessError::rejected(
            "unsupported_harness",
            format!(
                "No harness called \"{harness}\" is on this engine. Settings › Harnesses lists the ones you can use."
            ),
            json!({ "harness": harness }),
        ));
    };
    // The described `state` is not checked: an agent that is not signed in
    // fails its turn with `auth_required`.
    if !turn_registered(&snapshot, &target.namespace) {
        return Err(HarnessError::rejected(
            "harness_unavailable",
            format!(
                "{} is not available: the {} worker is not running.",
                target.name, target.worker
            ),
            json!({ "harness": harness }),
        ));
    }
    Ok((Route::Foreign(target), stored))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// chat-ux W1.2: llm-router's `pricing.tiers` (1.7.0) reaches the Chat
    /// untouched: rows are passed through, not retyped.
    #[test]
    fn harnesses_models_keeps_pricing_tiers() {
        let pricing = json!({
            "input": 0.1, "output": 0.5, "cache_read": 0.01, "cache_write": 0.125,
            "tiers": [{
                "above_prompt_tokens": 100_000,
                "input": 0.5, "output": 2.5, "cache_read": 0.05, "cache_write": 0.625
            }]
        });
        let row = json!({
            "id": "claude-haiku-5-5", "provider": "anthropic",
            "display_name": "Claude Haiku 5.5", "context_window": 1_000_000,
            "max_output_tokens": 128_000, "pricing": pricing,
            "a_field_from_a_later_router": { "kept": true }
        });
        let list = model_list(
            III.to_string(),
            Some(&json!([{ "id": "anthropic", "display_name": "Anthropic" }])),
            Some(&json!([row.clone()])),
            "llm-router",
        );
        assert_eq!(list.models.len(), 1);
        let wire = serde_json::to_value(&list).unwrap();
        assert_eq!(wire["models"][0], row);
        assert_eq!(
            wire["models"][0]["pricing"]["tiers"][0]["above_prompt_tokens"],
            100_000
        );
    }

    fn codex(state: &str) -> Value {
        json!({
            "id": "codex",
            "name": "Codex",
            "description": "The Codex CLI in its sandbox",
            "state": state,
            "capabilities": { "model": true, "stop": true }
        })
    }

    // Prevents: an app writing a file's token into the words for a worker that
    // hands it to its agent as it is written.
    #[test]
    fn only_a_harness_that_says_so_reads_a_files_token() {
        let row = |capabilities: Value| {
            let mut described = codex("ready");
            described["capabilities"] = capabilities;
            let list = catalogue(vec![("codex::harness::describe", described)]);
            list.harnesses[1].capabilities.attachment_mentions
        };
        assert!(iii_entry().capabilities.attachment_mentions);
        assert!(row(
            json!({ "attachments": true, "attachment_mentions": true })
        ));
        assert!(!row(json!({ "attachments": true })));
    }

    #[test]
    fn iii_comes_first_and_is_the_default() {
        let list = catalogue(Vec::<(&str, Value)>::new());
        assert_eq!(list.default, "iii");
        assert_eq!(list.harnesses, vec![iii_entry()]);
        let iii = &list.harnesses[0];
        assert_eq!(iii.state, HarnessState::Ready);
        assert!(iii.capabilities.model);
        assert!(
            iii.capabilities.profiles && iii.capabilities.compact && iii.capabilities.attachments
        );
    }

    #[test]
    fn descriptions_are_listed_after_iii_by_state_then_name() {
        let list = catalogue(vec![
            (
                "pi::harness::describe",
                json!({ "id": "pi", "name": "Pi", "state": "install" }),
            ),
            ("codex::harness::describe", codex("sign_in")),
            (
                "opencode::harness::describe",
                json!({ "id": "opencode", "name": "OpenCode", "state": "soon" }),
            ),
            (
                "claude::harness::describe",
                json!({ "id": "claude-code", "name": "Claude Code", "worker": "claude-code", "state": "ready" }),
            ),
            (
                "cursor::harness::describe",
                json!({ "id": "cursor", "name": "Cursor", "state": "install" }),
            ),
        ]);
        let ids: Vec<&str> = list.harnesses.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(
            ids,
            ["iii", "claude-code", "codex", "cursor", "pi", "opencode"]
        );
        assert_eq!(list.harnesses[1].worker, "claude-code");
        // `worker` defaults to the describe function's namespace.
        assert_eq!(list.harnesses[2].worker, "codex");
        assert!(list.harnesses[2].capabilities.model);
        assert!(!list.harnesses[2].capabilities.profiles);
        // A harness that names no capabilities supports no control.
        assert_eq!(
            list.harnesses[4].capabilities,
            HarnessCapabilities::default()
        );
    }

    #[test]
    fn switching_is_read_from_the_description_and_iii_offers_neither() {
        let list = catalogue(vec![
            (
                "acp-agy::harness::describe",
                json!({ "id": "acp-agy", "name": "Antigravity", "state": "ready",
                        "capabilities": { "stop": true, "switch_from": true, "switch_to": true } }),
            ),
            // An older acp-client names neither flag.
            ("codex::harness::describe", codex("ready")),
        ]);
        let iii = &list.harnesses[0];
        assert!(!iii.capabilities.switch_from && !iii.capabilities.switch_to);
        assert_eq!(list.harnesses[1].id, "acp-agy");
        assert!(list.harnesses[1].capabilities.switch_from);
        assert!(list.harnesses[1].capabilities.switch_to);
        assert_eq!(list.harnesses[2].id, "codex");
        assert!(!list.harnesses[2].capabilities.switch_from);
        assert!(!list.harnesses[2].capabilities.switch_to);
        // The ADE reads the keys from the wire, so both are always written.
        let wire = serde_json::to_value(&list).unwrap();
        assert_eq!(wire["harnesses"][0]["capabilities"]["switch_from"], false);
        assert_eq!(wire["harnesses"][0]["capabilities"]["switch_to"], false);
        assert_eq!(wire["harnesses"][1]["capabilities"]["switch_to"], true);
        assert!(LIST_DESC.contains(
            "stop, switch_from, switch_to, accounts, retry, steer, background, permissions, \
             delegation, side_chats, instructions, limits }"
        ));
    }

    // Prevents: a harness that runs Claude Code accounts or takes a retry
    // routed as one that does neither, and an older one read as either.
    #[test]
    fn accounts_and_retry_are_read_from_the_description_and_reach_the_route() {
        let claude = json!({ "id": "claude-code", "name": "Claude Code", "worker":
            "provider-claude-code", "state": "ready",
            "capabilities": { "stop": true, "accounts": true, "retry": true } });
        let list = catalogue(vec![
            ("claude-code::harness::describe", claude.clone()),
            ("codex::harness::describe", codex("ready")),
        ]);
        let iii = &list.harnesses[0];
        assert!(iii.capabilities.accounts && iii.capabilities.retry);
        assert!(list.harnesses[1].capabilities.accounts);
        assert!(list.harnesses[1].capabilities.retry);
        assert!(!list.harnesses[2].capabilities.accounts);
        assert!(!list.harnesses[2].capabilities.retry);
        let wire = serde_json::to_value(&list).unwrap();
        assert_eq!(wire["harnesses"][2]["capabilities"]["accounts"], false);
        assert_eq!(wire["harnesses"][2]["capabilities"]["retry"], false);

        let found = targets(&[
            ("claude-code::harness::describe".into(), claude),
            ("codex::harness::describe".into(), codex("ready")),
        ]);
        let claude = &found["claude-code"];
        assert!(claude.accounts && claude.retry);
        assert_eq!(claude.worker, "provider-claude-code");
        assert!(!found["codex"].accounts && !found["codex"].retry);
    }

    // Prevents: a harness that takes a message into its running turn routed
    // as one that does not (its sends queued), or an older one read as one
    // that does (its sends handed to a function it never registered).
    #[test]
    fn steer_is_read_from_the_description_and_reaches_the_route() {
        let claude = json!({ "id": "claude-code", "name": "Claude Code", "worker":
            "provider-claude-code", "state": "ready",
            "capabilities": { "stop": true, "steer": true } });
        let list = catalogue(vec![
            ("claude-code::harness::describe", claude.clone()),
            ("codex::harness::describe", codex("ready")),
        ]);
        // iii steers its own turns.
        assert!(list.harnesses[0].capabilities.steer);
        assert!(list.harnesses[1].capabilities.steer);
        assert!(!list.harnesses[2].capabilities.steer);
        let wire = serde_json::to_value(&list).unwrap();
        assert_eq!(wire["harnesses"][2]["capabilities"]["steer"], false);
        assert!(LIST_DESC.contains("one with `steer` takes a message sent"));

        let found = targets(&[
            ("claude-code::harness::describe".into(), claude),
            ("codex::harness::describe".into(), codex("ready")),
        ]);
        assert!(found["claude-code"].steer);
        assert!(!found["codex"].steer);
    }

    // Prevents: the background tray offered for a harness whose worker does
    // not keep its background items, or hidden for one that does (H26).
    #[test]
    fn background_is_passed_on_from_the_description() {
        let claude = json!({ "id": "claude-code", "name": "Claude Code", "worker":
            "provider-claude-code", "state": "ready",
            "capabilities": { "stop": true, "background": true } });
        let list = catalogue(vec![
            ("claude-code::harness::describe", claude),
            ("codex::harness::describe", codex("ready")),
        ]);
        // iii's own are the jobs of shell::exec_bg (chat-activity D8).
        assert!(list.harnesses[0].capabilities.background);
        assert!(list.harnesses[1].capabilities.background);
        assert!(!list.harnesses[2].capabilities.background);
        let wire = serde_json::to_value(&list).unwrap();
        assert_eq!(wire["harnesses"][0]["capabilities"]["background"], true);
        assert_eq!(wire["harnesses"][1]["capabilities"]["background"], true);
        assert_eq!(wire["harnesses"][2]["capabilities"]["background"], false);
        assert!(LIST_DESC.contains("`<id>::background::list|read|stop|on-changed`"));
    }

    // Prevents: the Permission rules screen hidden for a harness that keeps
    // its rules (permission-requests P75), or offered for one that doesn't.
    #[test]
    fn permissions_is_passed_on_from_the_description() {
        let claude = json!({ "id": "claude-code", "name": "Claude Code", "worker":
            "provider-claude-code", "state": "ready",
            "capabilities": { "stop": true, "permissions": true } });
        let list = catalogue(vec![
            ("claude-code::harness::describe", claude),
            ("codex::harness::describe", codex("ready")),
        ]);
        assert!(!list.harnesses[0].capabilities.permissions);
        assert!(list.harnesses[1].capabilities.permissions);
        assert!(!list.harnesses[2].capabilities.permissions);
        let wire = serde_json::to_value(&list).unwrap();
        assert_eq!(wire["harnesses"][0]["capabilities"]["permissions"], false);
        assert_eq!(wire["harnesses"][1]["capabilities"]["permissions"], true);
        assert!(LIST_DESC.contains("`<id>::permissions::list|remove`"));
    }

    // Prevents: the delegation gate reading a flag the catalogue drops, or
    // iii's own loop offered as a harness to delegate to (H32).
    #[test]
    fn delegation_is_passed_on_from_the_description() {
        let claude = json!({ "id": "claude-code", "name": "Claude Code", "worker":
            "provider-claude-code", "state": "ready",
            "capabilities": { "stop": true, "permissions": true, "delegation": true } });
        let list = catalogue(vec![
            ("claude-code::harness::describe", claude),
            ("codex::harness::describe", codex("ready")),
        ]);
        assert!(!list.harnesses[0].capabilities.delegation);
        assert!(list.harnesses[1].capabilities.delegation);
        assert!(!list.harnesses[2].capabilities.delegation);
        let wire = serde_json::to_value(&list).unwrap();
        assert_eq!(wire["harnesses"][0]["capabilities"]["delegation"], false);
        assert_eq!(wire["harnesses"][1]["capabilities"]["delegation"], true);
        assert!(LIST_DESC.contains("one with `delegation` and"));
    }

    // Prevents: a client that must guess whose accounts a harness runs on
    // (harness-hub D101), or a harness lost over a field it got wrong.
    #[test]
    fn a_harness_names_the_accounts_its_turns_run_on() {
        let describe = |id: &str, family: Value, accounts: bool| {
            json!({ "id": id, "name": id, "state": "ready", "account_family": family,
                "capabilities": { "accounts": accounts } })
        };
        let list = catalogue(vec![
            ("a::harness::describe", describe("a", json!("a"), false)),
            // Before the field, `accounts` meant Claude Code's.
            ("b::harness::describe", describe("b", Value::Null, true)),
            ("c::harness::describe", describe("c", Value::Null, false)),
            (
                "d::harness::describe",
                describe("d", json!({ "id": "x" }), false),
            ),
            ("e::harness::describe", describe("e", json!("codex"), true)),
            // Not a family it runs on: another harness's, or Claude Code's
            // with no account of it given to its turns.
            ("f::harness::describe", describe("f", json!("a"), false)),
            (
                "g::harness::describe",
                describe("g", json!("claude-code"), false),
            ),
            (
                "h::harness::describe",
                describe("h", json!("claude-code"), true),
            ),
        ]);
        let families: Vec<Option<&str>> = list
            .harnesses
            .iter()
            .map(|harness| harness.account_family.as_deref())
            .collect();
        assert_eq!(
            families,
            [
                Some("claude-code"),
                Some("a"),
                Some("claude-code"),
                None,
                None,
                Some("codex"),
                None,
                None,
                Some("claude-code"),
            ]
        );
        let wire = serde_json::to_value(&list).unwrap();
        assert_eq!(wire["harnesses"][3]["account_family"], Value::Null);
        assert!(
            wire["harnesses"][3]
                .as_object()
                .unwrap()
                .contains_key("account_family")
        );
        assert!(LIST_DESC.contains("`account_family` names the accounts"));
    }

    // Prevents: a person who hears of the bill only once it is there, a notice
    // cut in half, or a harness lost over a field it got wrong.
    #[test]
    fn what_a_person_should_know_first_is_passed_on_as_it_is() {
        let describe = |id: &str, notice: Value, full_only: Value| {
            let function_id = format!("{id}::harness::describe");
            let value = json!({ "id": id, "name": id, "state": "ready", "notice": notice,
                "full_only": full_only });
            (function_id, value)
        };
        let told =
            json!({ "text": "Runs on your own account.", "url": "https://example.com/plans?a=b" });
        let long = "ä".repeat(MAX_NOTICE_CHARS);
        let good = [
            describe("a", told.clone(), json!(true)),
            describe("b", json!({ "text": long }), json!(false)),
        ];
        let bad = [
            (Value::Null, Value::Null),
            (json!("Runs on your own account."), json!("true")),
            (json!(["Runs on your own account."]), json!("yes")),
            (json!({ "text": " " }), json!(1)),
            (json!({ "text": format!("{long}!") }), json!({})),
            (json!({ "text": 7 }), json!([true])),
            (
                json!({ "text": "A", "url": "http://example.com" }),
                Value::Null,
            ),
            (
                json!({ "text": "A", "url": "javascript:alert(1)" }),
                Value::Null,
            ),
            (json!({ "text": "A", "url": "https://" }), Value::Null),
            (
                json!({ "text": "A", "url": "https://a.example/ b" }),
                Value::Null,
            ),
            (json!({ "text": "A", "url": 7 }), Value::Null),
        ];
        let bad = (bad.into_iter().enumerate())
            .map(|(i, (notice, full_only))| describe(&format!("c{i}"), notice, full_only));
        let described: Vec<(String, Value)> = good.into_iter().chain(bad).collect();
        let list = catalogue(described.iter().map(|(id, v)| (id.as_str(), v.clone())));
        let wire = serde_json::to_value(&list).unwrap();
        let rows = wire["harnesses"].as_array().unwrap();
        assert_eq!(rows.len(), 14);
        assert_eq!(rows[1]["notice"], told);
        assert_eq!(rows[1]["full_only"], true);
        assert_eq!(rows[2]["notice"], json!({ "text": long }));
        for row in [&rows[0]].into_iter().chain(&rows[3..]) {
            assert!(row.get("notice").is_none(), "{row}");
        }
        for row in [&rows[0]].into_iter().chain(&rows[2..]) {
            assert!(row.get("full_only").is_none(), "{row}");
        }
        assert!(LIST_DESC.contains("`full_only`: true says"));
    }

    #[test]
    fn an_unknown_state_reads_as_soon() {
        let list = catalogue(vec![("codex::harness::describe", codex("warming_up"))]);
        assert_eq!(list.harnesses[1].state, HarnessState::Soon);
    }

    #[test]
    fn malformed_reserved_and_duplicate_descriptions_are_left_out() {
        let list = catalogue(vec![
            (
                "a::harness::describe",
                json!({ "id": "Claude Code", "name": "x", "state": "ready" }),
            ),
            (
                "b::harness::describe",
                json!({ "id": "iii", "name": "Fake iii", "state": "ready" }),
            ),
            (
                "c::harness::describe",
                json!({ "id": "codex", "name": "  ", "state": "ready" }),
            ),
            (
                "d::harness::describe",
                json!({ "name": "No id", "state": "ready" }),
            ),
            ("e::harness::describe", json!("not an object")),
            ("codex::harness::describe", codex("ready")),
            ("other::harness::describe", codex("install")),
        ]);
        let ids: Vec<&str> = list.harnesses.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(ids, ["iii", "codex"]);
        assert_eq!(list.harnesses[1].state, HarnessState::Ready);
    }

    #[test]
    fn a_description_with_a_malformed_capability_is_left_out() {
        // M1's first draft named the model source as a string; the control
        // is a boolean.
        let list = catalogue(vec![(
            "x::harness::describe",
            json!({ "id": "x", "name": "X", "state": "ready", "capabilities": { "model": "router" } }),
        )]);
        assert_eq!(list.harnesses.len(), 1);
    }

    #[test]
    fn a_model_list_keeps_the_rows_and_passes_their_fields_through() {
        let providers = json!([
            { "id": "anthropic", "display_name": "Anthropic", "configured": true, "available": true,
              "default_model": "claude-opus-5-5", "default_thinking_level": "high",
              "credential_source": "secret", "credential_ref": "secret://ANTHROPIC_API_KEY",
              "supports_model_listing": true },
            { "id": "", "display_name": "Nameless" },
            { "display_name": "No id" },
            "not a row"
        ]);
        let models = json!([
            { "id": "claude-opus-5-5", "provider": "anthropic", "display_name": "Claude Opus 5.5",
              "context_window": 1_000_000, "max_output_tokens": 128_000, "supports_thinking": true,
              "reasoning_efforts": [{ "effort": "high" }, { "effort": "max", "description": "Slowest" }],
              "supports_vision": true, "pricing": { "input": 5.0 } },
            { "id": "orphan", "provider": "" },
            { "id": "bad-window", "provider": "anthropic", "context_window": "big" },
            { "id": "haiku", "provider": "anthropic" }
        ]);
        let list = model_list("iii".into(), Some(&providers), Some(&models), "test");
        assert_eq!(list.harness, "iii");
        assert_eq!(list.providers.len(), 1);
        let group = &list.providers[0];
        assert_eq!(group.default_model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(group.extra["credential_source"], "secret");
        let ids: Vec<&str> = list.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["claude-opus-5-5", "haiku"]);
        let opus = &list.models[0];
        assert_eq!(opus.context_window, Some(1_000_000));
        assert_eq!(opus.reasoning_efforts.as_ref().map(Vec::len), Some(2));
        assert_eq!(opus.extra["max_output_tokens"], 128_000);
        // Passed through as a client reads the router's rows today.
        let wire = serde_json::to_value(&list).unwrap();
        assert_eq!(wire["models"][0]["pricing"]["input"], 5.0);
        assert_eq!(wire["providers"][0]["supports_model_listing"], true);
        assert!(wire["models"][1].get("display_name").is_none());
        // How a client tells this harness from one that would drop its picks.
        assert_eq!(wire["model_options"], true);
    }

    #[test]
    fn a_model_list_without_rows_is_empty() {
        let list = model_list(
            "codex".into(),
            None,
            Some(&json!({ "not": "rows" })),
            "test",
        );
        assert!(list.providers.is_empty() && list.models.is_empty());
    }

    #[test]
    fn a_command_list_keeps_the_named_rows_in_order() {
        let commands = json!([
            { "name": "review", "description": "Review the changes", "input_hint": "focus" },
            { "name": "", "description": "Nameless" },
            { "description": "No name" },
            { "name": "init" },
            "not a row"
        ]);
        let list = command_list("acp-codex".into(), Some(&commands), "test");
        assert_eq!(
            serde_json::to_value(&list).unwrap(),
            json!({ "harness": "acp-codex", "commands": [
                { "name": "review", "description": "Review the changes", "input_hint": "focus" },
                { "name": "init", "description": "" },
            ] })
        );
        let none = command_list("acp-codex".into(), Some(&json!({ "not": "rows" })), "test");
        assert!(none.commands.is_empty());
    }

    // Prevents: a harness whose worker has no command list failing the
    // Chat's `/` menu instead of listing nothing.
    #[test]
    fn commands_are_asked_only_of_a_namespace_that_registers_them() {
        let without = snapshot(&[], &["acp-x::harness::describe"]);
        assert_eq!(
            commands_function(&without, "acp-x::harness::describe"),
            None
        );
        let with = snapshot(
            &[],
            &["acp-x::harness::describe", "acp-x::harness::commands"],
        );
        assert_eq!(
            commands_function(&with, "acp-x::harness::describe").as_deref(),
            Some("acp-x::harness::commands")
        );
        let public = snapshot(&["acp-x::harness::commands"], &[]);
        assert!(commands_function(&public, "acp-x::harness::describe").is_some());
        assert_eq!(commands_function(&with, "acp-y::harness::describe"), None);
    }

    #[tokio::test]
    async fn iii_lists_no_commands_without_asking_anyone() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        for harness in [None, Some("iii".to_string()), Some("  ".to_string())] {
            let list = commands(&deps, HarnessCommandsRequest { harness })
                .await
                .unwrap();
            assert_eq!(list.harness, "iii");
            assert!(list.commands.is_empty());
        }
        let bad = commands(
            &deps,
            HarnessCommandsRequest {
                harness: Some("a::b".into()),
            },
        )
        .await;
        assert!(matches!(bad, Err(HarnessError::InvalidRequest(_))));
    }

    #[test]
    fn a_harness_is_found_by_the_first_function_that_claims_its_id() {
        let described = vec![
            (
                "a::harness::describe".to_string(),
                json!({ "id": "Bad", "name": "x", "state": "ready" }),
            ),
            ("codex::harness::describe".to_string(), codex("ready")),
            ("other::harness::describe".to_string(), codex("install")),
        ];
        let (function_id, entry) = find_described("codex", described.clone()).unwrap();
        assert_eq!(function_id, "codex::harness::describe");
        assert_eq!(entry.state, HarnessState::Ready);
        assert!(find_described("pi", described).is_none());
    }

    #[test]
    fn the_router_events_name_the_provider() {
        let envelope = crate::observed::envelope(
            "router::provider::on-changed",
            json!({ "provider": "openai", "op": "available" }),
        );
        let delivered: Delivered<RouterChange> = serde_json::from_value(envelope).unwrap();
        let change = delivered_event(delivered).unwrap();
        assert_eq!(change.provider.as_deref(), Some("openai"));
    }

    #[test]
    fn long_texts_are_clipped() {
        let list = catalogue(vec![(
            "x::harness::describe",
            json!({ "id": "x", "name": "N".repeat(80), "description": "d".repeat(400), "state": "sign_in", "detail": "  " }),
        )]);
        let x = &list.harnesses[1];
        assert_eq!(x.name.chars().count(), MAX_NAME_CHARS);
        assert!(x.name.ends_with('…'));
        assert_eq!(x.description.chars().count(), MAX_DESCRIPTION_CHARS);
        assert_eq!(x.detail, None);
        assert_eq!(x.limits_detail, None);
    }

    // Prevents: a reason beside a harness that does hold a conversation.
    #[test]
    fn why_it_holds_nobody_is_kept_only_while_it_holds_nobody() {
        for (limits, detail) in [(false, Some("A rule.")), (true, None)] {
            let list = catalogue(vec![(
                "x::harness::describe",
                json!({ "id": "x", "name": "X", "state": "ready", "limits_detail": " A rule. ",
                        "capabilities": { "limits": limits } }),
            )]);
            let x = &list.harnesses[1];
            assert_eq!(
                (x.capabilities.limits, x.limits_detail.as_deref()),
                (limits, detail)
            );
        }
    }

    #[test]
    fn only_single_namespace_describe_functions_count() {
        assert!(is_describe_function("codex::harness::describe"));
        assert!(is_describe_function("claude::harness::describe"));
        assert!(!is_describe_function("::harness::describe"));
        assert!(!is_describe_function("a::b::harness::describe"));
        assert!(!is_describe_function("codex::harness::describe::v2"));
    }

    #[test]
    fn a_session_runs_in_its_harness_then_metadata_agent_then_iii() {
        let agent = json!({ "agent": "claude-code" });
        let agent = agent.as_object();
        assert_eq!(session_harness(Some("codex"), agent), "codex");
        assert_eq!(session_harness(None, agent), "claude-code");
        assert_eq!(session_harness(Some(""), agent), "claude-code");
        assert_eq!(session_harness(None, None), "iii");
        assert_eq!(
            session_harness(None, json!({ "agent": "" }).as_object()),
            "iii"
        );
    }

    fn stored(harness: Option<&str>, metadata: Value) -> StoredSession {
        StoredSession {
            harness: harness.map(str::to_string),
            metadata: metadata.as_object().cloned().unwrap_or_default(),
        }
    }

    // Prevents: a send with no `harness` field running iii's loop on a
    // session another harness runs, or a send moving a conversation to
    // another harness.
    #[test]
    fn the_request_wins_then_the_stored_harness_then_iii() {
        let foreign = stored(Some("acp-x"), json!({}));
        assert_eq!(
            wanted_harness(None, Some("s"), Some(&foreign)).unwrap(),
            "acp-x"
        );
        assert_eq!(
            wanted_harness(Some("acp-x"), Some("s"), Some(&foreign)).unwrap(),
            "acp-x"
        );
        let error = wanted_harness(Some("iii"), Some("s"), Some(&foreign)).unwrap_err();
        assert_eq!(error.rejected_code().as_deref(), Some("harness_mismatch"));
        let message = error.to_string();
        assert!(
            message.contains("acp-x") && message.contains("iii"),
            "{message}"
        );
        let error = wanted_harness(Some("acp-y"), Some("s"), Some(&foreign)).unwrap_err();
        assert_eq!(error.rejected_code().as_deref(), Some("harness_mismatch"));
        // An existing session with no stored harness runs in iii.
        let unnamed = stored(None, json!({}));
        let error = wanted_harness(Some("acp-x"), Some("s"), Some(&unnamed)).unwrap_err();
        assert_eq!(error.rejected_code().as_deref(), Some("harness_mismatch"));
        // `metadata.agent` alone does not route: today's behaviour stands.
        let agent = stored(None, json!({ "agent": "claude-code" }));
        assert_eq!(
            wanted_harness(None, Some("s"), Some(&agent)).unwrap(),
            "iii"
        );
        // A session that does not exist yet takes the request's, else iii.
        assert_eq!(
            wanted_harness(Some("acp-x"), Some("s"), None).unwrap(),
            "acp-x"
        );
        assert_eq!(wanted_harness(None, None, None).unwrap(), "iii");
    }

    fn snapshot(functions: &[&str], internal: &[&str]) -> Arc<FunctionsSnapshot> {
        let mut snapshot = crate::discovery::snapshot_of(
            functions
                .iter()
                .map(|id| crate::clients::FunctionDescriptor {
                    function_id: (*id).into(),
                    namespace: "default".into(),
                    description: None,
                    parameters: None,
                })
                .collect(),
        );
        snapshot.internal_ids = internal.iter().map(|id| id.to_string()).collect();
        Arc::new(snapshot)
    }

    // Prevents: a harness drawn with the generic glyph because the catalogue
    // dropped the mark it describes, a malformed mark or icon (a wrong string,
    // a wrong type, an icon past llm-router's 32 KiB) taking the whole harness
    // out of the list, or one dropped without a word in the log.
    #[test]
    fn a_description_names_its_mark_and_icon() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M0 0h16v16H0z"/></svg>"#;
        let sized =
            |bytes: usize| format!("<svg>{}</svg>", "x".repeat(bytes - "<svg></svg>".len()));
        #[derive(Clone, Default)]
        struct Logs(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Logs {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let logs = Logs::default();
        let sink = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || sink.clone())
            .finish();
        let listed = tracing::subscriber::with_default(subscriber, || {
            catalogue([
                (
                    "claude-tmux::harness::describe",
                    json!({ "id": "claude-tmux", "name": "Claude Code (tmux)", "state": "ready",
                        "mark": " claude-code ", "icon_svg": format!("  {svg}\n"),
                        "full_only": false }),
                ),
                (
                    "odd::harness::describe",
                    json!({ "id": "odd", "name": "Odd", "state": "ready",
                        "mark": "Claude Code", "icon_svg": "<img src=x>",
                        "full_only": "true" }),
                ),
                (
                    "typed::harness::describe",
                    json!({ "id": "typed", "name": "Typed", "state": "ready",
                        "mark": 7, "icon_svg": { "svg": svg }, "full_only": 1 }),
                ),
                (
                    "edge::harness::describe",
                    json!({ "id": "edge", "name": "Edge", "state": "ready",
                        "mark": null, "icon_svg": sized(MAX_ICON_SVG_BYTES),
                        "full_only": null }),
                ),
                (
                    "big::harness::describe",
                    json!({ "id": "big", "name": "Big", "state": "ready",
                        "icon_svg": sized(MAX_ICON_SVG_BYTES + 1) }),
                ),
            ])
        });
        let by_id = |id: &str| {
            listed
                .harnesses
                .iter()
                .find(|h| h.id == id)
                .unwrap_or_else(|| panic!("{id} listed"))
                .clone()
        };
        let tmux = by_id("claude-tmux");
        assert_eq!(tmux.mark.as_deref(), Some("claude-code"));
        assert_eq!(tmux.icon_svg.as_deref(), Some(svg));
        for id in ["odd", "typed"] {
            let entry = by_id(id);
            assert_eq!((entry.mark, entry.icon_svg), (None, None), "{id}");
        }
        let edge = by_id("edge");
        assert_eq!(edge.mark, None);
        assert_eq!(edge.icon_svg.map(|s| s.len()), Some(MAX_ICON_SVG_BYTES));
        assert_eq!(by_id("big").icon_svg, None);
        let iii = by_id(III);
        assert_eq!((iii.mark, iii.icon_svg), (None, None));
        let row = serde_json::to_value(&listed.harnesses[0]).unwrap();
        assert!(
            row.get("mark").is_none() && row.get("icon_svg").is_none(),
            "{row}"
        );

        // One warning per dropped field, naming its describe function; a
        // field that is absent, null or accepted says nothing.
        let logs = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        let warned = |what: &str| -> Vec<&str> {
            logs.lines()
                .filter(|l| l.contains(what))
                .filter_map(|l| l.split("function_id=").nth(1))
                .filter_map(|rest| rest.split_whitespace().next())
                .collect()
        };
        assert_eq!(
            warned("harness mark is not a provider id"),
            ["odd::harness::describe", "typed::harness::describe"],
            "{logs}"
        );
        assert_eq!(
            warned("harness icon_svg is not an <svg> document"),
            [
                "odd::harness::describe",
                "typed::harness::describe",
                "big::harness::describe"
            ],
            "{logs}"
        );
        assert_eq!(
            warned("harness full_only is neither true nor false"),
            ["odd::harness::describe", "typed::harness::describe"],
            "{logs}"
        );
    }

    // Prevents: `/compact` sent to a harness that never said it takes it, or
    // refused on one that did.
    #[test]
    fn a_target_takes_compact_only_when_its_capabilities_say_so() {
        let found = targets(&[
            ("acp-x::harness::describe".into(), acp("acp-x", "X")),
            (
                "claude-tmux::harness::describe".into(),
                json!({ "id": "claude-tmux", "name": "Claude Code (tmux)", "state": "ready",
                    "capabilities": { "compact": true } }),
            ),
        ]);
        assert!(!found["acp-x"].compact);
        assert!(found["claude-tmux"].compact);
    }

    fn acp(id: &str, name: &str) -> Value {
        json!({ "id": id, "name": name, "worker": "acp-client", "state": "ready" })
    }

    // Prevents: a send routed to a namespace the registry no longer has,
    // because the map outlived the registry it was read from.
    #[test]
    fn a_route_is_forgotten_when_the_registry_changes() {
        let routes = Routes::default();
        let first = snapshot(&[], &["acp-x::harness::describe"]);
        let second = snapshot(&[], &["acp-x::harness::describe"]);
        routes.remember(
            &first,
            targets(&[("acp-x::harness::describe".into(), acp("acp-x", "X"))]),
        );
        assert_eq!(
            routes.lookup(&first, "acp-x").map(|t| t.namespace),
            Some("acp-x".into())
        );
        assert!(routes.lookup(&second, "acp-x").is_none());
        assert!(routes.lookup(&first, "acp-y").is_none());
    }

    // Prevents: another registrant taking a harness's conversations (and
    // its Stop and card answers) by describing the harness's id.
    #[test]
    fn only_the_namespace_an_id_names_is_its_route() {
        let impostor = ("a::harness::describe".to_string(), acp("acp-x", "Impostor"));
        let own = (
            "acp-x::harness::describe".to_string(),
            acp("acp-x", "OpenCode"),
        );
        let both = [impostor.clone(), own.clone()];
        assert_eq!(targets(&both)["acp-x"].namespace, "acp-x");
        let list = catalogue(both.iter().map(|(id, v)| (id.as_str(), v.clone())));
        let names: Vec<&str> = list.harnesses.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, ["iii", "OpenCode"]);
        assert_eq!(
            find_described("acp-x", both.clone()).unwrap().0,
            "acp-x::harness::describe"
        );
        assert!(!targets(std::slice::from_ref(&impostor)).contains_key("acp-x"));
        // Listed still, as before routing existed.
        let alone = catalogue([(impostor.0.as_str(), impostor.1.clone())]);
        assert_eq!(alone.harnesses[1].name, "Impostor");

        let routes = Routes::default();
        let now = snapshot(&[], &[]);
        routes.remember(
            &now,
            targets(&[
                ("a::harness::describe".into(), acp("Bad", "x")),
                ("acp-x::harness::describe".into(), acp("acp-x", "OpenCode")),
                ("other::harness::describe".into(), acp("acp-x", "Other")),
                ("fake::harness::describe".into(), acp("iii", "Fake iii")),
            ]),
        );
        assert_eq!(
            routes.lookup(&now, "acp-x"),
            Some(ForeignTarget {
                harness: "acp-x".into(),
                namespace: "acp-x".into(),
                name: "OpenCode".into(),
                worker: "acp-client".into(),
                accounts: false,
                account_family: None,
                retry: false,
                compact: false,
                steer: false,
                said: false,
                effort: false,
                permissions: false,
                delegation: false,
                side_chats: false,
                instructions: false,
                limits: false,
                limits_detail: None,
            })
        );
        assert!(routes.lookup(&now, "iii").is_none());
    }

    // Prevents: a turn sent to a namespace that describes a harness but
    // cannot run one, or a worker's internal turn function read as absent.
    #[test]
    fn a_harness_without_its_turn_function_is_not_routable() {
        let described_only = snapshot(&[], &["acp-x::harness::describe"]);
        assert!(!turn_registered(&described_only, "acp-x"));
        let internal = snapshot(&[], &["acp-x::harness::describe", "acp-x::harness::turn"]);
        assert!(turn_registered(&internal, "acp-x"));
        let public = snapshot(&["acp-x::harness::turn"], &[]);
        assert!(turn_registered(&public, "acp-x"));
        assert!(!turn_registered(&internal, "acp-y"));
    }

    // Prevents: an iii turn (a notification, a re-tasked child) starting on
    // a session another harness runs.
    #[test]
    fn iii_turns_are_refused_on_a_foreign_session() {
        let error = refuse_iii_turn("s", Some("acp-x")).unwrap_err();
        assert_eq!(error.rejected_code().as_deref(), Some("harness_mismatch"));
        assert!(refuse_iii_turn("s", Some("iii")).is_ok());
        assert!(refuse_iii_turn("s", None).is_ok());
    }

    #[test]
    fn a_mismatch_says_how_to_move_the_chat() {
        assert!(check_session_harness(None, "s1", "claude-code").is_ok());
        assert!(check_session_harness(Some("iii"), "s1", "iii").is_ok());
        let message = |error: HarnessError| {
            serde_json::from_str::<Value>(&error.to_string()).unwrap()["message"].clone()
        };
        let error = check_session_harness(Some("iii"), "s1", "claude-code").unwrap_err();
        assert_eq!(error.rejected_code().as_deref(), Some("harness_mismatch"));
        assert_eq!(
            message(error),
            "Session s1 runs in \"claude-code\", not \"iii\". Its harness can be switched from the harness selector."
        );
        // An iii chat cannot switch in phase 1.
        assert_eq!(
            message(check_session_harness(Some("acp-x"), "s1", "iii").unwrap_err()),
            "Session s1 runs in \"iii\", not \"acp-x\". Start a new chat in acp-x instead."
        );
    }
}
