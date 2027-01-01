//! Claude Code accounts in the harness's conversations (chat-projects D139,
//! for a harness that is not iii's loop; chat-harnesses H22, H25).
//!
//! The harness worker resolves each turn's account, as it does for iii's
//! turns (the conversation's `claude_account`, else its project's pin, else
//! the account tmux makes global), and names it in the turn's payload:
//! `account {id, source}`. Claude Code runs signed in as that account
//! (`folder.rs`): a pinned account that is not the global one runs on its
//! own folder (`CLAUDE_CONFIG_DIR`), anything else on the slot (`~/.claude`,
//! which tmux keeps on the global account). So everything Claude Code does
//! goes out as the account the Chat shows: the Messages API, `/status` and
//! `/usage`, the claude.ai connectors (Claude Design among them), its other
//! endpoints, and requests the proxy cannot tie to a conversation.
//!
//! The stream proxy still signs each request to the Messages API of a
//! pinned conversation with the token tmux serves for its account
//! (`tmux::accounts::credential`), and drops `metadata.user_id`: a safety
//! net for the moments the folder Claude Code runs in does not hold that
//! account, which it never makes go out as another one. A switch of the
//! global account may move sign-ins under a session (tmux before 0.4.0 did
//! not wait for background sessions on the new account's folder; it still
//! leaves an idle one there, and one that wakes by itself), and the session
//! moves to its account's folder only at the next turn; a turn that follows what already runs in
//! Claude Code (a prompt typed in the terminal, a card's answer) starts
//! nothing, so a new account waits for the next turn that types; and a
//! `harness.config_dir` of its own may hold any sign-in. When the folder
//! holds the account, the token is that same account's. Never another
//! account's token: when tmux cannot give it, the request is refused,
//! Claude Code shows the error and the turn fails.
//!
//! Claude Code's own sign-in errors ("Not logged in", "Invalid API key", a
//! revoked token, any `authentication_failed` or "Please run /login") never
//! reach the person, the harness or an agent: the sign-ins are tmux's, signed
//! in from the iii app or the ADE. A turn that ends on one asks tmux anew
//! where the account's sign-in lives now (`Worker::sign_in_end`); signed
//! in there, Claude Code restarts there (moved first, when that is another
//! folder) and the same turn runs again, once
//! (`Worker::run_again_after_sign_in`). Otherwise, or on a second one, the
//! turn fails, retryable, with words that say where to sign the account in;
//! notices, command output and a Claude Code sub-agent's failed result carry
//! [`SIGN_IN_REFUSED`] in place of its words, and the reply of one that did
//! not fail has only Claude Code's own sign-in error lines left out
//! ([`SIGN_IN_LINE_LEFT_OUT`]).
//!
//! The proxy also reads every answer: a 429 the subscription backend
//! rejected (the account's usage limit, [`crate::limits`]) ends the turn as
//! failed with `llm.usage_limit` and the account the request went out as,
//! which the Chat shows as its limit card ("continue in another account",
//! "try again"). That is the pinned account when the proxy signed the
//! request with its token; else the account the folder Claude Code runs in
//! holds, which is not always the turn's: a session moves to its account's
//! folder only at a turn that may restart it, so after a switch it still
//! sends from the old account's folder. The turn's end names it
//! ([`Worker::name_limit`]) from a listing of tmux's asked then, never a
//! kept one (right after a switch that would name the old global account):
//! the global account for the slot, else the account whose own folder it
//! is (`tmux::accounts::list`). When that cannot be told, the failure names
//! no account, never a wrong one. So does a limit in a `harness.config_dir`
//! of its own, where the global conversations run (`folder.rs`): that
//! folder may hold any sign-in, which nothing here can name.
//!
//! The folder is the one the conversation runs in when the answer comes,
//! not when the request left: they differ only for a request still out
//! while a move ends its session. The move away from an account at its
//! limit needs nothing more: Claude Code lists a session that only shows
//! the limit as an `idle`, `blocked` job waiting on nothing, which is not
//! busy ([`crate::cli::bg::AgentRow::busy`]), so the next turn on another
//! account moves it to that account's folder (`folder.rs`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::future::BoxFuture;
use hyper::header::HeaderMap;
use llm_router::types::events::UsageWindow;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::accounts::{AccountError, AccountSource, SIGN_IN_PLACE, same_folder};
use crate::cli::proxy::{Headers, Signer, Signing};
use crate::cli::worker::Worker;

/// `account.source` of a turn on the global account.
pub const GLOBAL_SOURCE: &str = "global";
/// The turn failure codes the Chat reads (chat-projects §4.2, D147).
pub const USAGE_LIMIT_CODE: &str = "llm.usage_limit";
pub const UNKNOWN_ACCOUNT_CODE: &str = "harness.unknown_account";
pub const ACCOUNT_UNAVAILABLE_CODE: &str = "harness.accounts_unavailable";
pub const API_ERROR_CODE: &str = "llm.generation_failed";
/// The provider is down, overloaded or cut the answer off, or nobody could say where
/// the account is signed in: the same may work later.
pub const PROVIDER_DOWN_CODE: &str = "llm.transient";
pub const RATE_LIMITED_CODE: &str = "llm.rate_limited";
/// Somebody has to sign in.
pub const SIGN_IN_CODE: &str = "llm.auth_expired";

/// The code of an API error in Claude Code's transcript, by what its entry calls it
/// (`error`) and what it says. Any other kind (`invalid_request`, `billing_error`,
/// `unknown`) may never pass, and stays [`API_ERROR_CODE`].
pub fn api_error_code(kind: Option<&str>, message: &str) -> &'static str {
    match kind {
        _ if sign_in_error(message).is_some() => SIGN_IN_CODE,
        Some("authentication_failed") => SIGN_IN_CODE,
        Some("server_error" | "overloaded") => PROVIDER_DOWN_CODE,
        Some("rate_limit") => RATE_LIMITED_CODE,
        _ => API_ERROR_CODE,
    }
}

/// The account a conversation runs on: the one the harness named for its
/// last turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SessAccount {
    /// The tmux account id.
    pub id: String,
    /// `session`, `project` or `global`.
    pub source: String,
}

impl SessAccount {
    /// The `account` a turn's payload names, if any.
    pub fn from_turn(payload: &Value) -> Option<Self> {
        let account = payload.get("account")?;
        let id = account.get("id")?.as_str()?.trim();
        if id.is_empty() {
            return None;
        }
        Some(Self {
            id: id.to_string(),
            source: account
                .get("source")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(GLOBAL_SOURCE)
                .to_string(),
        })
    }

    /// Whether it runs on an account of its own (the conversation's or its
    /// project's), not on whichever account is global.
    pub fn pinned(&self) -> bool {
        self.source != GLOBAL_SOURCE
    }
}

mod gateway;

/// Why the running turn fails, noticed before it ends.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// The subscription backend refused: the account's usage limit.
    Limit {
        /// The account the request went out as: the pinned one the proxy
        /// signed it for, else the one `folder` holds, named at the turn's
        /// end ([`Worker::name_limit`]). None names no account.
        account: Option<String>,
        /// The folder Claude Code sent it from, for a request the proxy let
        /// out as Claude Code signed it.
        folder: Option<PathBuf>,
        window: Option<&'static str>,
        resets_at_ms: Option<u64>,
    },
    /// The gateway names no account.
    GatewayLimit { resets_at_ms: u64 },
    /// tmux gave no token for the conversation's account.
    Account {
        account: String,
        unknown: bool,
        message: String,
    },
    /// Claude Code wrote an API error in its transcript.
    Api {
        message: String,
        /// [`api_error_code`].
        code: &'static str,
    },
    /// The worker's own words for a turn that failed on Claude Code's
    /// sign-in and did not run again (a restart that held, an account with
    /// no sign-in): final, never read again for Claude Code's sign-in
    /// errors (an account's label may quote their words). Otherwise as
    /// [`Failure::Api`].
    Written { message: String, code: &'static str },
}

impl Failure {
    pub fn from_api(entry: &Value, message: String) -> Self {
        let kind = entry["error"].as_str();
        if kind == Some("rate_limit")
            && let Some(limit) = gateway::limit(&message, entry["timestamp"].as_str())
        {
            return limit;
        }
        Self::Api {
            code: api_error_code(kind, &message),
            message,
        }
    }

    /// A failure noticed later replaces this one only when it says more: a
    /// limit or an account the proxy saw beats the error text Claude Code
    /// wrote about it.
    pub fn yields_to(&self, later: &Failure) -> bool {
        self.is_words() || !later.is_words()
    }

    /// Words (Claude Code's, or the worker's), not a limit or an account
    /// the proxy saw.
    fn is_words(&self) -> bool {
        matches!(
            self,
            Failure::GatewayLimit { .. } | Failure::Api { .. } | Failure::Written { .. }
        )
    }

    pub fn code(&self) -> &'static str {
        match self {
            Failure::Limit { .. } | Failure::GatewayLimit { .. } => USAGE_LIMIT_CODE,
            Failure::Account { unknown: true, .. } => UNKNOWN_ACCOUNT_CODE,
            Failure::Account { .. } => ACCOUNT_UNAVAILABLE_CODE,
            Failure::Api { code, .. } | Failure::Written { code, .. } => code,
        }
    }

    /// What the turn's end says, for `harness::turn::report`.
    pub fn reason(&self) -> String {
        match self {
            Failure::GatewayLimit { .. } => {
                "The gateway has no room for this request right now.".to_string()
            }
            Failure::Limit { account, .. } => match account {
                Some(account) => {
                    format!("The Claude Code account {account} reached its usage limit.")
                }
                None => "The Claude Code account reached its usage limit.".to_string(),
            },
            Failure::Account { message, .. } => message.clone(),
            Failure::Api { message, .. } | Failure::Written { message, .. } => message.clone(),
        }
    }

    /// Whether a later send may succeed as it is.
    pub fn retryable(&self) -> bool {
        matches!(
            self,
            Failure::Api { .. } | Failure::Written { .. } | Failure::Account { unknown: false, .. }
        )
    }

    /// What the code alone does not say: the limit's window, reset and
    /// account, or the account that is gone.
    fn details(&self) -> Option<Value> {
        match self {
            Failure::GatewayLimit { resets_at_ms } => {
                Some(json!({ "usage_limit": true, "resets_at_ms": resets_at_ms }))
            }
            Failure::Limit {
                account,
                window,
                resets_at_ms,
                ..
            } => {
                let mut details = json!({ "usage_limit": true });
                if let Some(window) = window {
                    details["window"] = json!(window);
                }
                if let Some(at) = resets_at_ms {
                    details["resets_at_ms"] = json!(at);
                }
                if let Some(account) = account {
                    details["account"] = json!(account);
                }
                Some(details)
            }
            Failure::Account {
                account,
                unknown: true,
                ..
            } => Some(json!({ "account": account })),
            _ => None,
        }
    }

    /// The `failure` of the turn's `failed` report, which `harness::status`
    /// answers.
    pub fn report(&self) -> Value {
        let mut failure = json!({ "code": self.code(), "retryable": self.retryable() });
        if let Some(details) = self.details() {
            failure["details"] = details;
        }
        failure
    }

    /// The transcript's failure row (a custom `error` entry), in the shape
    /// the iii loop writes and the Chat apps read.
    pub fn row(&self, model: Option<&str>) -> Value {
        let mut data = json!({
            "code": self.code(),
            "summary": self.reason(),
            "provider": crate::PROVIDER_ID,
            "phase": "generation",
            "retryable": self.retryable(),
            "timestamp": crate::cli::util::now_ms(),
        });
        if let Some(model) = model {
            data["model"] = json!(model);
        }
        if let Some(details) = self.details() {
            data["details"] = details;
        }
        match self {
            Failure::Account { .. } => data["phase"] = json!("pre_turn"),
            Failure::Api { message, .. } | Failure::Written { message, .. } => {
                data["detail"] = json!(message)
            }
            Failure::Limit { .. } | Failure::GatewayLimit { .. } => {}
        }
        json!({ "custom_type": "error", "data": data })
    }
}

/// Claude Code's sign-in errors. Claude Code tells the person to run
/// `/login` in its terminal; in the Chat, the sign-ins are tmux's Claude
/// Code accounts, signed in from the iii app or the ADE, so its words never
/// reach anyone: a turn that ends on one runs again where the account's
/// sign-in lives now, or fails saying where to sign it in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInError {
    /// "Not logged in": the folder Claude Code ran in holds no sign-in.
    NotLoggedIn,
    /// The sign-in there is stale or refused: "Invalid API key", a revoked
    /// OAuth token, an `authentication_failed` or `authentication_error`, a
    /// 401 "Invalid bearer token", or any text that says "Please run /login".
    Refused,
}

/// What [`SignInError::Refused`] reads, lowercase.
const REFUSED_SIGN_IN: [&str; 8] = [
    "invalid api key",
    "oauth token revoked",
    "oauth token has been revoked",
    "oauth token has expired",
    "authentication_failed",
    "authentication_error",
    "invalid bearer token",
    "run /login",
];

/// The sign-in error Claude Code's `text` says, if any.
pub fn sign_in_error(text: &str) -> Option<SignInError> {
    let text = text.to_lowercase();
    if text.contains("not logged in") {
        return Some(SignInError::NotLoggedIn);
    }
    REFUSED_SIGN_IN
        .iter()
        .any(|words| text.contains(words))
        .then_some(SignInError::Refused)
}

/// Claude Code's own sign-in phrasing, lowercase: its "/login" suggestion,
/// and the forms it shows its sign-in errors in ("Not logged in · Please run
/// /login"). Other text that names a sign-in ("gh: not logged in (HTTP
/// 500)" from a background task) is not Claude Code's.
const CLAUDE_CODES_PHRASING: [&str; 5] = [
    "run /login",
    "not logged in ·",
    "invalid api key ·",
    "oauth token revoked ·",
    "oauth token has been revoked ·",
];

/// Whether `text` carries Claude Code's own sign-in phrasing
/// (`CLAUDE_CODES_PHRASING`): what is rewritten in notices, a command's
/// output, a wake or a start that failed. A turn's error entry from Claude
/// Code (`isApiErrorMessage`) is read by [`sign_in_error`] instead, and a
/// sub-agent's result by [`is_claude_codes_sign_in_line`].
pub fn says_claude_codes_sign_in(text: &str) -> bool {
    let text = text.to_lowercase();
    CLAUDE_CODES_PHRASING
        .iter()
        .any(|words| text.contains(words))
}

/// How Claude Code's sign-in errors open, lowercase: an error and its "·"
/// hint ("Not logged in · Please run /login"), the hint first ("Please run
/// /login · API Error: 401 …"), or a 401 it could not get past ("Failed to
/// authenticate. API Error: 401 …"). Each opens what it is
/// ([`is_claude_codes_sign_in_line`]).
const CLAUDE_CODES_ERROR_LINES: [&str; 8] = [
    "not logged in ·",
    "invalid api key ·",
    "oauth token revoked ·",
    "oauth token has been revoked ·",
    "login expired ·",
    "session expired. please run /login",
    "please run /login · api error: 401",
    "failed to authenticate. api error: 401",
];

/// How Claude Code opens a sub-agent's end on an API error, lowercase
/// ("Agent terminated early due to an API error: …").
const SUBAGENT_API_ERROR: &str = "agent terminated early";

/// Whether `line` is one of Claude Code's own sign-in error lines: one of
/// its errors (`CLAUDE_CODES_ERROR_LINES`, or "API Error: 401" about the
/// sign-in) opens the line, or follows a label that ends in ": " ("Agent
/// terminated early due to an API error: Not logged in · …", "Could not
/// start Claude Code: …"), or a sub-agent ended on one ("Agent terminated
/// early … (error type authentication_failed)"). Quoted (a block quote, a
/// list item, code), it is the same line. A line that only mentions
/// "/login" ("Step 2 · Please run /login first", a route, a page) or names
/// a sign-in of something else ("gh: not logged in") is not one.
pub fn is_claude_codes_sign_in_line(line: &str) -> bool {
    let line = line
        .trim_start_matches(|c: char| {
            c.is_whitespace() || matches!(c, '>' | '`' | '"' | '\'' | '-' | '*')
        })
        .to_lowercase();
    if line.starts_with(SUBAGENT_API_ERROR) && line.contains("error type authentication_failed") {
        return true;
    }
    opens_with_a_sign_in_error(&line)
        || line
            .match_indices(": ")
            .any(|(at, _)| opens_with_a_sign_in_error(&line[at + 2..]))
}

/// Whether lowercase `text` opens with one of Claude Code's sign-in errors.
fn opens_with_a_sign_in_error(text: &str) -> bool {
    CLAUDE_CODES_ERROR_LINES
        .iter()
        .any(|words| text.starts_with(words))
        || (text.starts_with("api error: 401")
            && [
                "authentication_error",
                "invalid bearer token",
                "oauth token",
            ]
            .iter()
            .any(|words| text.contains(words)))
}

/// What stands in for a line of Claude Code's own sign-in error in a text
/// that did not fail (a sub-agent's reply that quotes one): it says
/// nothing failed.
pub const SIGN_IN_LINE_LEFT_OUT: &str = "(A Claude Code sign-in message is left out here: Claude Code's sign-ins are managed from Claude Code accounts in the iii app or the ADE.)";

/// `text` with each line that is Claude Code's own sign-in error
/// ([`is_claude_codes_sign_in_line`]) replaced by [`SIGN_IN_LINE_LEFT_OUT`],
/// every other line as it was.
pub fn without_sign_in_lines(text: &str) -> std::borrow::Cow<'_, str> {
    sign_in_lines_as(text, SIGN_IN_LINE_LEFT_OUT)
}

/// `text` with each line that is Claude Code's own sign-in error
/// ([`is_claude_codes_sign_in_line`]) replaced by `words`, once for a run
/// of such lines in a row, every other line as it was; each line keeps its
/// ending ("\n", "\r\n" or none, the last ending of a run for it).
pub fn sign_in_lines_as<'a>(text: &'a str, words: &str) -> std::borrow::Cow<'a, str> {
    if !text.lines().any(is_claude_codes_sign_in_line) {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut kept = String::with_capacity(text.len());
    // The ending of the replaced line just written, while a run lasts.
    let mut run: Option<&str> = None;
    for piece in text.split_inclusive('\n') {
        let body = piece.trim_end_matches(['\n', '\r']);
        let ending = &piece[body.len()..];
        if is_claude_codes_sign_in_line(body) {
            match run {
                Some(previous) => kept.truncate(kept.len() - previous.len()),
                None => kept.push_str(words),
            }
            kept.push_str(ending);
            run = Some(ending);
        } else {
            kept.push_str(piece);
            run = None;
        }
    }
    std::borrow::Cow::Owned(kept)
}

/// A turn's end when the account `label` is signed out everywhere.
pub fn signed_out(label: &str) -> String {
    format!(
        "The Claude Code account {label} is signed out. Sign it in from {SIGN_IN_PLACE}, then retry this conversation."
    )
}

/// [`signed_out`] for the global account: `None` when no account is signed
/// in as the global one.
pub fn global_signed_out(label: Option<&str>) -> String {
    match label {
        Some(label) => format!(
            "The global Claude Code account ({label}) is signed out. Sign it in from {SIGN_IN_PLACE}, then retry this conversation."
        ),
        None => format!(
            "No Claude Code account is signed in as the global one. Sign one in from {SIGN_IN_PLACE}, then retry this conversation."
        ),
    }
}

/// A turn's end when Claude Code refused the sign-in in `dir`, the folder
/// `harness.config_dir` names, where the conversations on the global
/// account run: tmux's accounts do not hold that folder's sign-in, so none
/// of them can be checked or restarted on for it. What it says to do is
/// the worker's configuration, never a sign-in by hand.
pub fn own_folder_refused(dir: &Path) -> String {
    format!(
        "Claude Code refused the sign-in in {}, the folder the worker's harness.config_dir names, where this conversation runs. Point harness.config_dir at a signed-in Claude Code folder, or remove it so conversations follow Claude Code accounts in the iii app or the ADE, then retry this conversation.",
        dir.display()
    )
}

/// A turn's end when the accounts could not be asked about (`why`).
pub fn accounts_unchecked(why: &str) -> String {
    format!(
        "Claude Code's sign-in was refused and the accounts couldn't be checked ({why}). {SIGN_IN_PLACE} show their state; retry this conversation once the account is signed in."
    )
}

/// A turn's end when Claude Code refused the sign-in again after it
/// restarted on it, although tmux says the account `label` is signed in.
pub fn refused_again(label: &str) -> String {
    format!(
        "Claude Code refused the sign-in of the Claude Code account {label} again after it restarted on it. Sign it in again from {SIGN_IN_PLACE}, then retry this conversation."
    )
}

/// A turn's end when Claude Code refused a sign-in tmux says is there, and
/// the turn was not run again (it was being stopped).
pub fn refused_signed_in(label: &str) -> String {
    format!(
        "Claude Code refused its sign-in, but the Claude Code account {label} is signed in ({SIGN_IN_PLACE} show it): retry this conversation."
    )
}

/// A turn's end when Claude Code, which refused the sign-in, still worked
/// (a running sub-agent, a turn of its own) when the turn would run again:
/// it is never cut, and nothing is typed into the process that refused it.
pub fn restart_held(label: &str) -> String {
    format!(
        "Claude Code refused its sign-in on the Claude Code account {label} and is still at work in the background, so it could not restart on the account's sign-in yet: retry this conversation once it finishes."
    )
}

/// A turn's end when Claude Code's background service did not say, within
/// the wait after a sign-in error, what the conversation's session does (it
/// did not answer, or did not list the session while its terminal stayed):
/// nothing restarts, and nothing is typed into the process that refused it.
pub fn restart_unseen(label: &str) -> String {
    format!(
        "Claude Code refused its sign-in on the Claude Code account {label}, and Claude Code's background service did not say in time what this conversation's session is doing (it did not answer, or did not list the session), so Claude Code did not restart on the account's sign-in: retry this conversation."
    )
}

/// A turn's end when the background session that refused the sign-in could
/// not be stopped to restart it (and may still run).
pub fn restart_unstopped(label: &str) -> String {
    format!(
        "Claude Code refused its sign-in on the Claude Code account {label}, and its background session could not be stopped to restart on the account's sign-in: retry this conversation."
    )
}

/// A turn's end when Claude Code's daemon listed the session idle, but its
/// terminal never showed in time what it does (nothing drawn, or no client
/// attached): a permission dialog may be there, so nothing restarts.
pub fn restart_unread(label: &str) -> String {
    format!(
        "Claude Code refused its sign-in on the Claude Code account {label}, and its terminal did not show in time what this conversation's session is doing, so Claude Code did not restart on the account's sign-in: retry this conversation."
    )
}

/// A turn's end when no session ran and Claude Code would have started
/// again only after the wait that follows a sign-in error (another start
/// of the conversation, or tmux, took it): nothing starts late.
pub fn restart_late(label: &str) -> String {
    format!(
        "Claude Code refused its sign-in on the Claude Code account {label}, and it could not start again within the wait that follows the error, so it did not restart on the account's sign-in: retry this conversation."
    )
}

/// A turn's end when the pinned account `label` changed place while
/// Claude Code restarted on it: it became the global one, or another
/// account did, so its sign-in was no longer in the folder the restart was
/// to read it from (`Held::Relocated`). The next message finds the account
/// where it is then.
pub fn restart_relocated(label: &str) -> String {
    format!(
        "Claude Code refused its sign-in on the Claude Code account {label}, and while Claude Code was restarting on it the account became the global one or stopped being it, so Claude Code did not restart on it: retry this conversation ({SIGN_IN_PLACE} show which account is global)."
    )
}

/// A turn's end when a new message came while it waited to run again after
/// a sign-in error (`label`: the account, when known by then).
pub fn replaced_before_running_again(label: Option<&str>) -> String {
    match label {
        Some(label) => format!(
            "Claude Code refused its sign-in on the Claude Code account {label}, and a new message came before this turn ran again: the new message runs instead."
        ),
        None => "Claude Code refused its sign-in, and a new message came before this turn ran again: the new message runs instead.".to_string(),
    }
}

/// What stands in for Claude Code's sign-in words where no conversation is
/// asked about (a notice, a command's output, a sub-agent's result).
pub const SIGN_IN_REFUSED: &str = "Claude Code's sign-in was refused. Claude Code's sign-ins are managed from Claude Code accounts in the iii app or the ADE, which show their state.";

/// `text`, or [`SIGN_IN_REFUSED`] when it carries Claude Code's own sign-in
/// phrasing ([`says_claude_codes_sign_in`]).
pub fn without_sign_in_words(text: &str) -> std::borrow::Cow<'_, str> {
    match says_claude_codes_sign_in(text) {
        true => std::borrow::Cow::Borrowed(SIGN_IN_REFUSED),
        false => std::borrow::Cow::Borrowed(text),
    }
}

/// The notice of a turn that runs again after a sign-in error: on the
/// account `label`'s sign-in, in another folder when it `moved`.
pub fn running_again(label: &str, moved: bool) -> String {
    if moved {
        format!(
            "The Claude Code account {label}'s sign-in is in another folder now: Claude Code restarts there, and the turn goes on."
        )
    } else {
        format!(
            "Claude Code's sign-in for the Claude Code account {label} was refused: Claude Code restarts to read it again, and the turn goes on."
        )
    }
}

/// [`running_again`] for a turn Claude Code started by itself (a task's
/// end woke it): the restart types `continue`, which the Chat does not
/// show (D396).
pub fn going_on_again(label: &str, moved: bool) -> String {
    if moved {
        format!(
            "The Claude Code account {label}'s sign-in is in another folder now: Claude Code restarts there, and is asked to continue what it was doing."
        )
    } else {
        format!(
            "Claude Code's sign-in for the Claude Code account {label} was refused: Claude Code restarts to read it again, and is asked to continue what it was doing."
        )
    }
}

/// What a turn that ended on a Claude Code sign-in error does next.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SignInEnd {
    /// The account holds a sign-in: Claude Code restarts where it lives
    /// now (`moved`: another folder than the one it ran in; `home`: that
    /// folder, `None` for the slot, the global account's) and the same
    /// turn runs again.
    RunAgain {
        label: String,
        moved: bool,
        home: Option<PathBuf>,
    },
    /// It cannot before somebody signs in: the turn fails with these words.
    Fail(String),
    /// Nobody could say whether it can (tmux is away, or the account busy): it fails
    /// with these words, and a later try may find out.
    Unchecked(String),
    /// tmux no longer lists the conversation's account: the turn fails as
    /// one on any account that is gone (`harness.unknown_account`), which
    /// says to choose another; there is nothing to sign in.
    NoSuchAccount(String),
}

impl SignInEnd {
    /// The failure a turn that does not run again ends with: these words
    /// (one that would run again was not, being stopped), the worker's own,
    /// never read again as Claude Code's sign-in error (an account's label
    /// may quote one).
    pub(crate) fn into_failure(self) -> Failure {
        match self {
            SignInEnd::RunAgain { label, .. } => Failure::Written {
                message: refused_signed_in(&label),
                code: API_ERROR_CODE,
            },
            SignInEnd::Fail(message) => Failure::Written {
                message,
                code: SIGN_IN_CODE,
            },
            SignInEnd::Unchecked(message) => Failure::Written {
                message,
                code: PROVIDER_DOWN_CODE,
            },
            SignInEnd::NoSuchAccount(account) => Failure::Account {
                message: AccountError::UnknownAccount(account.clone()).message(),
                account,
                unknown: true,
            },
        }
    }
}

/// What tmux's answer about `pinned`'s sign-in (`None`: the global
/// account's) says: where it lives, when it holds one; else how a turn that
/// needs it ends.
pub(crate) fn sign_in_read(
    pinned: Option<&str>,
    asked: Result<crate::accounts::SignInPlace, AccountError>,
) -> Result<crate::accounts::SignInPlace, SignInEnd> {
    let place = match asked {
        Err(AccountError::UnknownAccount(id)) => return Err(SignInEnd::NoSuchAccount(id)),
        Err(AccountError::NotSignedIn(_)) => {
            return Err(SignInEnd::Fail(match pinned {
                Some(id) => signed_out(id),
                None => global_signed_out(None),
            }));
        }
        Err(error) => {
            let words = accounts_unchecked(&unchecked_why(&error));
            return Err(match error {
                AccountError::Busy(_) | AccountError::Unavailable(_) => SignInEnd::Unchecked(words),
                _ => SignInEnd::Fail(words),
            });
        }
        Ok(place) => place,
    };
    if !place.signed_in {
        return Err(SignInEnd::Fail(if place.global {
            global_signed_out(Some(&place.label))
        } else {
            signed_out(&place.label)
        }));
    }
    Ok(place)
}

/// Why the accounts could not be asked about, in words without a token.
fn unchecked_why(error: &AccountError) -> String {
    match error {
        AccountError::Unavailable(why) => why.clone(),
        AccountError::Busy(id) => format!("the account {id} is busy renewing its sign-in"),
        other => other.message(),
    }
}

impl Worker {
    /// Where the account of the conversation `id` has its sign-in now, asked
    /// of tmux anew (never a cached token) for at most [`SIGNED_IN_CHECK`]:
    /// a pinned account's home (the slot when it is global now, else its
    /// folder), or the slot for a conversation on the global account. Signed
    /// in there, the turn runs again, unless it `retried` already; signed
    /// out, unknown, or tmux away, it fails with words that say where to
    /// sign it in, or to choose another account. A conversation that would
    /// run again in the folder `harness.config_dir` names (the global
    /// account's conversations do), which tmux's sign-ins are not, fails
    /// saying so: a restart there would read the same sign-in.
    pub(crate) async fn sign_in_end(&self, id: &str, retried: bool) -> SignInEnd {
        let (account, ran_in) = self
            .with(id, |s| (s.account.clone(), s.config_dir.clone()))
            .unwrap_or_default();
        let pinned = account.filter(SessAccount::pinned).map(|a| a.id);
        // The worker's own folder, when it is not the slot tmux keeps.
        let own = (!self.own_folder_is_slot()).then(|| self.config.config_dir.clone());
        if pinned.is_none()
            && let Some(dir) = &own
        {
            return SignInEnd::Fail(own_folder_refused(dir));
        }
        let place = match self.sign_in_now(pinned.as_deref()).await {
            Ok(place) => place,
            Err(end) => return end,
        };
        // The folder the start picks for it (`Worker::account_folder`).
        let wanted = crate::cli::folder::sign_in_folder(&place.home);
        if wanted.is_none()
            && let Some(dir) = &own
        {
            return SignInEnd::Fail(own_folder_refused(dir));
        }
        if retried {
            return SignInEnd::Fail(refused_again(&place.label));
        }
        SignInEnd::RunAgain {
            label: place.label,
            moved: ran_in != wanted,
            home: wanted,
        }
    }

    /// Where `pinned`'s sign-in lives now (`None`: the global account's),
    /// asked of tmux anew for at most [`SIGNED_IN_CHECK`], when it holds
    /// one; else how a turn that needs it ends.
    pub(crate) async fn sign_in_now(
        &self,
        pinned: Option<&str>,
    ) -> Result<crate::accounts::SignInPlace, SignInEnd> {
        self.sign_in_now_asking(pinned, 1).await
    }

    /// [`Self::sign_in_now`], with tmux asked up to `times` times while it
    /// does not answer within [`SIGNED_IN_CHECK`].
    pub(crate) async fn sign_in_now_asking(
        &self,
        pinned: Option<&str>,
        times: u32,
    ) -> Result<crate::accounts::SignInPlace, SignInEnd> {
        let mut left = times.max(1);
        let asked = loop {
            match tokio::time::timeout(SIGNED_IN_CHECK, self.accounts.sign_in(pinned)).await {
                Ok(asked) => break asked,
                Err(_) if left > 1 => {
                    left -= 1;
                    tracing::info!(account = ?pinned, "tmux did not answer in time about the sign-in: asked once more");
                }
                Err(_) => {
                    return Err(SignInEnd::Unchecked(accounts_unchecked(&format!(
                        "tmux did not answer within {} s",
                        SIGNED_IN_CHECK.as_secs()
                    ))));
                }
            }
        };
        sign_in_read(pinned, asked)
    }

    /// Whether the worker's own folder, where the conversations on the
    /// global account run, is the slot (`~/.claude`) tmux keeps on the
    /// global account: not when `harness.config_dir` names another one.
    pub(crate) fn own_folder_is_slot(&self) -> bool {
        self.config.config_dir_env.is_none() || crate::cli::folder::is_slot(&self.config.config_dir)
    }

    /// Whether `dir` is the folder harness.config_dir names, when it names
    /// one that is not the slot: by its path, or as the same folder on disk
    /// (an account's folder named there too).
    pub(crate) fn is_own_folder(&self, dir: &Path) -> bool {
        !self.own_folder_is_slot() && same_folder(dir, &self.config.config_dir)
    }

    /// The failure a turn of the conversation `id` ends on: `failure`, with
    /// words that say where to sign the account in when it is Claude Code's
    /// sign-in error ([`Worker::sign_in_end`]; `retried`: the turn already
    /// ran again for one). Claude Code's own words ("Please run /login")
    /// never stay.
    pub(crate) async fn turn_failure(&self, id: &str, failure: Failure, retried: bool) -> Failure {
        let Failure::Api { message, .. } = &failure else {
            return failure;
        };
        if sign_in_error(message).is_none() {
            return failure;
        }
        self.sign_in_failure(id, retried).await
    }

    /// The failure a turn of the conversation `id` that failed on Claude
    /// Code's sign-in ends with.
    pub(crate) async fn sign_in_failure(&self, id: &str, retried: bool) -> Failure {
        self.sign_in_end(id, retried).await.into_failure()
    }
}

/// How long the end of a turn that failed on a Claude Code sign-in error
/// waits for tmux to say where the account's sign-in lives (one call).
pub(crate) const SIGNED_IN_CHECK: std::time::Duration =
    std::time::Duration::from_millis(if cfg!(test) { 500 } else { 3_000 });

fn window_name(window: Option<UsageWindow>) -> Option<&'static str> {
    match window? {
        UsageWindow::FiveHour => Some("five_hour"),
        UsageWindow::Week => Some("week"),
    }
}

/// The proxy's [`Signer`]: the conversation's account for each request.
pub struct AccountSigner {
    worker: Arc<Worker>,
    accounts: Arc<dyn AccountSource>,
}

impl AccountSigner {
    pub fn new(worker: Arc<Worker>, accounts: Arc<dyn AccountSource>) -> Self {
        Self { worker, accounts }
    }

    /// The conversation a request belongs to (its main thread or one of its
    /// sub-agents), and its account.
    fn conversation(&self, headers: &Headers) -> Option<(String, Option<SessAccount>)> {
        let claude = headers.get("x-claude-code-session-id")?;
        let id = self.worker.conversation_of_claude(claude, None)?;
        let account = self.worker.with(&id, |s| s.account.clone())?;
        Some((id, account))
    }

    fn fail(&self, id: &str, failure: Failure) {
        self.worker.with(id, |s| {
            if s.failure.as_ref().is_none_or(|old| old.yields_to(&failure)) {
                s.failure = Some(failure);
            }
        });
    }
}

impl Signer for AccountSigner {
    fn sign<'a>(&'a self, headers: &'a Headers) -> BoxFuture<'a, Signing> {
        Box::pin(async move {
            let Some((id, Some(account))) = self.conversation(headers) else {
                return Signing::AsSent;
            };
            if !account.pinned() {
                return Signing::AsSent;
            }
            match self.accounts.token(&account.id).await {
                Ok(token) => Signing::Bearer(token.access_token),
                Err(error) => {
                    let message = error.message();
                    tracing::warn!(session = %id, account = %account.id, "no token for the conversation's Claude Code account");
                    self.fail(
                        &id,
                        Failure::Account {
                            account: account.id.clone(),
                            unknown: matches!(error, AccountError::UnknownAccount(_)),
                            message: message.clone(),
                        },
                    );
                    Signing::Refuse(message)
                }
            }
        })
    }

    fn answered(&self, headers: &Headers, status: u16, response: &HeaderMap) {
        let Some((id, account)) = self.conversation(headers) else {
            return;
        };
        // Which account the request went out as: the organization the API
        // answered for (never a token).
        tracing::debug!(
            session = %id,
            account = account.as_ref().map_or("-", |a| a.id.as_str()),
            status,
            organization = response
                .get("anthropic-organization-id")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("-"),
            "the Messages API answered"
        );
        if let Some(details) = crate::limits::usage_limit_details(status, response) {
            // The folder Claude Code runs in sent it: the conversation's
            // folder changes only once its session stopped for a move.
            let folder = self.worker.claude_config(&id).config_dir;
            // A pinned account's requests go out with its token (`sign`);
            // any other as the folder's sign-in, named at the turn's end.
            let signed = account.filter(SessAccount::pinned).map(|a| a.id);
            match &signed {
                Some(account) => {
                    tracing::info!(session = %id, %account, "the Claude Code account reached its usage limit")
                }
                None => {
                    tracing::info!(session = %id, folder = %folder.display(), "the Claude Code account of the folder Claude Code runs in reached its usage limit")
                }
            }
            self.fail(
                &id,
                Failure::Limit {
                    folder: signed.is_none().then_some(folder),
                    account: signed,
                    window: window_name(details.window),
                    resets_at_ms: details.resets_at_ms,
                },
            );
            return;
        }
        if status == 401
            && let Some(account) = account.filter(SessAccount::pinned)
        {
            // Asked of tmux again on the next request (it renews it).
            self.accounts.invalidate(&account.id);
            return;
        }
        if (200..300).contains(&status) {
            // A later request went through: no limit stands in the way now.
            self.worker.with(&id, |s| {
                if matches!(s.failure, Some(Failure::Limit { .. })) {
                    s.failure = None;
                }
            });
        }
    }
}

impl Worker {
    /// The account whose sign-in the Claude Code folder `dir` holds now, as
    /// a listing of tmux's asked now says: the global account for the slot
    /// (`~/.claude`, which is also the worker's own folder with
    /// `CLAUDE_CONFIG_DIR` unset), else the account whose own folder it is.
    /// None when tmux cannot say, or it is no account's own folder: the
    /// global account's (its sign-in is the slot's), or a `harness.config_dir`
    /// of its own, which may hold any sign-in although the conversations on
    /// the global account run there. Never a guess.
    pub async fn folder_account(&self, dir: &Path) -> Option<String> {
        self.folder_account_known(dir).await.ok().flatten()
    }

    /// [`Self::folder_account`], with tmux that cannot say told apart from
    /// a folder no account owns: `Err` with why.
    pub async fn folder_account_known(&self, dir: &Path) -> Result<Option<String>, String> {
        let slot = crate::cli::folder::is_slot(dir)
            || (self.config.config_dir_env.is_none() && same_folder(dir, &self.config.config_dir));
        self.accounts
            .account_in((!slot).then_some(dir))
            .await
            .map_err(|error| error.message())
            .inspect_err(|error| {
                tracing::debug!(folder = %dir.display(), %error, "the account of a Claude Code folder could not be named")
            })
    }

    /// `failure` as the end of the conversation `id`'s turn reports it: a
    /// usage limit the proxy let out as Claude Code signed it names the
    /// account of the folder it was sent from.
    pub async fn name_limit(&self, id: &str, failure: Failure) -> Failure {
        let Failure::Limit {
            account: None,
            folder: Some(dir),
            window,
            resets_at_ms,
        } = failure
        else {
            return failure;
        };
        let account = self.folder_account(&dir).await;
        tracing::info!(
            session = %id, account = account.as_deref().unwrap_or("-"), folder = %dir.display(),
            "the usage limit is the account's that the folder Claude Code ran in holds"
        );
        Failure::Limit {
            account,
            folder: Some(dir),
            window,
            resets_at_ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::TmuxAccounts;
    use crate::accounts::testing::{FakeEngine, in_one_hour, tmux_error};
    use crate::cli::turns::{RETRY_PROMPT, SIGN_IN_IDLE_MS};
    use crate::cli::worker::tests_support::{calls, record_calls};
    use hyper::header::HeaderValue;

    mod moves;

    #[test]
    fn a_turn_names_its_account_and_whether_it_is_the_global_one() {
        let pinned =
            SessAccount::from_turn(&json!({ "account": { "id": "work", "source": "project" } }))
                .unwrap();
        assert_eq!(pinned.id, "work");
        assert!(pinned.pinned());
        let global =
            SessAccount::from_turn(&json!({ "account": { "id": "default", "source": "global" } }))
                .unwrap();
        assert!(!global.pinned());
        // No source reads as the global account; no id is no account.
        assert!(
            !SessAccount::from_turn(&json!({ "account": { "id": "x" } }))
                .unwrap()
                .pinned()
        );
        assert!(SessAccount::from_turn(&json!({ "account": { "id": " " } })).is_none());
        assert!(SessAccount::from_turn(&json!({})).is_none());
    }

    #[test]
    fn a_limit_row_is_the_one_the_chat_draws_its_limit_card_from() {
        let row = Failure::Limit {
            account: Some("work".into()),
            folder: None,
            window: Some("five_hour"),
            resets_at_ms: Some(1_900_000_000_000),
        }
        .row(Some("claude-opus-5-5"));
        assert_eq!(row["custom_type"], "error");
        let data = &row["data"];
        assert_eq!(data["code"], "llm.usage_limit");
        assert_eq!(data["provider"], "claude-code");
        assert_eq!(data["model"], "claude-opus-5-5");
        assert_eq!(data["retryable"], false);
        assert_eq!(
            data["details"],
            json!({ "usage_limit": true, "window": "five_hour", "resets_at_ms": 1_900_000_000_000u64, "account": "work" })
        );
    }

    #[test]
    fn an_unknown_account_row_names_the_account() {
        let row = Failure::Account {
            account: "gone".into(),
            unknown: true,
            message: "There is no Claude Code account \"gone\".".into(),
        }
        .row(None);
        assert_eq!(row["data"]["code"], "harness.unknown_account");
        assert_eq!(row["data"]["details"]["account"], "gone");
        assert_eq!(row["data"]["phase"], "pre_turn");
    }

    #[test]
    fn the_failed_report_carries_the_code_and_the_details_the_row_has() {
        let limit = Failure::Limit {
            account: Some("work".into()),
            folder: None,
            window: Some("week"),
            resets_at_ms: None,
        };
        assert_eq!(
            limit.report(),
            json!({ "code": "llm.usage_limit", "retryable": false, "details": { "usage_limit": true, "window": "week", "account": "work" } })
        );
        let api = Failure::Api {
            message: "API Error: 500".into(),
            code: API_ERROR_CODE,
        };
        assert_eq!(
            api.report(),
            json!({ "code": "llm.generation_failed", "retryable": true })
        );
    }

    // Prevents: a schedule that never waits for a provider that is down, or one that
    // sends a prompt that is too long every hour.
    #[test]
    fn an_api_error_says_which_kind_it_is() {
        for (kind, message, code) in [
            (Some("server_error"), "API Error: 500", "llm.transient"),
            (
                Some("overloaded"),
                "API Error: 529 Overloaded",
                "llm.transient",
            ),
            (
                Some("rate_limit"),
                "API Error: Request rejected (429)",
                "llm.rate_limited",
            ),
            (
                Some("authentication_failed"),
                "API Error: 401",
                "llm.auth_expired",
            ),
            (
                None,
                "Not logged in · Please run /login",
                "llm.auth_expired",
            ),
            (
                Some("invalid_request"),
                "Prompt is too long",
                "llm.generation_failed",
            ),
            (
                Some("unknown"),
                "API Error: Connection error.",
                "llm.generation_failed",
            ),
            (None, "API Error: 500", "llm.generation_failed"),
        ] {
            assert_eq!(api_error_code(kind, message), code, "{message}");
        }
    }

    #[test]
    fn what_the_proxy_saw_beats_what_claude_code_wrote() {
        let api = Failure::Api {
            message: "API Error".into(),
            code: API_ERROR_CODE,
        };
        let limit = Failure::Limit {
            account: None,
            folder: None,
            window: None,
            resets_at_ms: None,
        };
        assert!(api.yields_to(&limit));
        assert!(!limit.yields_to(&api));
        assert!(limit.yields_to(&limit.clone()));
    }

    const NOT_LOGGED_IN: &str = "Not logged in · Please run /login";

    /// Every sign-in error Claude Code shows, and how it reads.
    const SIGN_IN_ERRORS: [(&str, SignInError); 10] = [
        (NOT_LOGGED_IN, SignInError::NotLoggedIn),
        (
            "Agent terminated early due to an API error: Not logged in · Please run /login (error type authentication_failed)",
            SignInError::NotLoggedIn,
        ),
        ("Invalid API key · Please run /login", SignInError::Refused),
        (
            "OAuth token revoked · Please run /login",
            SignInError::Refused,
        ),
        (
            "API Error: 401 {\"type\":\"error\",\"error\":{\"type\":\"authentication_error\",\"message\":\"Invalid bearer token\"}}",
            SignInError::Refused,
        ),
        ("401 Invalid bearer token", SignInError::Refused),
        (
            "Agent terminated early due to an API error (error type authentication_failed)",
            SignInError::Refused,
        ),
        ("Session expired. Please run /login.", SignInError::Refused),
        // What Claude Code 2.1.348 shows after a 401 it could not renew
        // (its sign-in emptied), and after two 401s it kept the sign-in on.
        ("Login expired · Please run /login", SignInError::Refused),
        (
            "Failed to authenticate. API Error: 401 Invalid bearer token",
            SignInError::Refused,
        ),
    ];

    /// Words that send the person into a Claude Code session.
    fn sends_into_a_session(text: &str) -> bool {
        let lower = text.to_lowercase();
        lower.contains("/login")
            || lower.contains("claude_config_dir")
            || lower.contains("run claude")
            || lower.contains("run `claude`")
    }

    #[track_caller]
    fn points_outside(text: &str) {
        assert!(!sends_into_a_session(text), "{text}");
        assert_eq!(sign_in_error(text), None, "{text}");
    }

    // Prevents: a turn that failed on the sign-in of the folder
    // harness.config_dir names telling the person to put a sign-in there by
    // hand: it says what to change in the worker's configuration.
    #[test]
    fn a_refused_sign_in_in_the_folder_harness_config_dir_names_says_what_to_configure() {
        assert_eq!(
            own_folder_refused(Path::new("/srv/claude")),
            "Claude Code refused the sign-in in /srv/claude, the folder the worker's harness.config_dir names, where this conversation runs. Point harness.config_dir at a signed-in Claude Code folder, or remove it so conversations follow Claude Code accounts in the iii app or the ADE, then retry this conversation."
        );
    }

    // Prevents: a sign-in error Claude Code words some way read as another
    // API error (its words kept), or an error that is not one taken for it.
    #[test]
    fn every_sign_in_error_of_claude_codes_reads_as_one() {
        for (text, kind) in SIGN_IN_ERRORS {
            assert_eq!(sign_in_error(text), Some(kind), "{text}");
        }
        for text in [
            "API Error: 500 Internal server error",
            "Claude AI usage limit reached",
            "GET /login returned 500",
            "Fix the login page",
            "API Error: 400 invalid_request_error",
        ] {
            assert_eq!(sign_in_error(text), None, "{text}");
        }
        // What stands in for them reads as none (no loop), and never sends
        // anyone into a session.
        for words in [
            signed_out("Personal"),
            global_signed_out(Some("Personal")),
            global_signed_out(None),
            accounts_unchecked("the tmux worker is not running"),
            refused_again("Personal"),
            refused_signed_in("Personal"),
            running_again("Personal", true),
            running_again("Personal", false),
            restart_held("Personal"),
            restart_unseen("Personal"),
            restart_unstopped("Personal"),
            restart_unread("Personal"),
            restart_late("Personal"),
            restart_relocated("Personal"),
            replaced_before_running_again(Some("Personal")),
            replaced_before_running_again(None),
            accounts_unchecked(crate::accounts::NO_TMUX),
            SIGN_IN_REFUSED.to_string(),
            SIGN_IN_LINE_LEFT_OUT.to_string(),
            own_folder_refused(Path::new("/srv/claude")),
            AccountError::UnknownAccount("work".into()).message(),
            AccountError::NotSignedIn("work".into()).message(),
            AccountError::NotSignedIn(crate::accounts::GLOBAL.into()).message(),
            AccountError::TokenExpired("work".into()).message(),
            crate::accounts::rejected_message("work"),
        ] {
            points_outside(&words);
            assert!(words.contains("Claude Code"), "{words}");
        }
        assert_eq!(
            without_sign_in_words("Invalid API key · Please run /login"),
            SIGN_IN_REFUSED
        );
        assert_eq!(without_sign_in_words("Compacted."), "Compacted.");
    }

    // Prevents: text that only names a sign-in (a background task's `gh`,
    // a route) taken for Claude Code's own words where they are rewritten:
    // a notice, a command's output, a wake, a start, a sub-agent's result.
    #[test]
    fn only_claude_codes_own_phrasing_is_rewritten() {
        for text in [
            NOT_LOGGED_IN,
            "Invalid API key · Please run /login",
            "OAuth token revoked · Please run /login",
            "Login expired · Please run /login",
            "claude --bg did not start a session (failed): Not logged in · Please run /login",
            "Not logged in · run claude to sign in",
        ] {
            assert!(says_claude_codes_sign_in(text), "{text}");
            assert_eq!(without_sign_in_words(text), SIGN_IN_REFUSED, "{text}");
        }
        for text in [
            "gh: not logged in (HTTP 500)",
            "Error: not logged in to the registry",
            "GET /login returned 500",
            "Invalid API key for the weather service",
            "authentication_error from the database",
        ] {
            assert!(!says_claude_codes_sign_in(text), "{text}");
            assert_eq!(without_sign_in_words(text), text, "{text}");
        }
    }

    // Prevents: a reply that did not fail (a sub-agent's) losing a line that
    // only mentions "/login" (a route, a page to sign in to), or keeping a
    // line of Claude Code's own sign-in error, or saying a sign-in was
    // refused when nothing failed.
    #[test]
    fn only_claude_codes_own_error_lines_leave_a_reply() {
        for line in [
            NOT_LOGGED_IN,
            "Invalid API key · Please run /login",
            "OAuth token revoked · Please run /login",
            "Login expired · Please run /login",
            "The log said: Not logged in · run claude to sign in",
            "API Error: 401 OAuth token has been revoked",
            "API Error: 401 {\"type\":\"error\",\"error\":{\"type\":\"authentication_error\",\"message\":\"Invalid bearer token\"}}",
            "Failed to authenticate. API Error: 401 Invalid bearer token",
            "Agent terminated early due to an API error (error type authentication_failed)",
            // As Claude Code 2.1.348 wrote them, live.
            "Please run /login · API Error: 401 Invalid bearer token",
            "Please run /login · API Error: 401 OAuth token has been revoked. Please obtain a new token or refresh your existing token.",
            "Agent terminated early due to an API error: Failed to authenticate. API Error: 401 Invalid bearer token (error type authentication_failed, HTTP 401, model sent to the API: claude-opus-5-5)",
            "Agent terminated early due to an API error: Not logged in · Please run /login (error type authentication_failed)",
            "Session expired. Please run /login.",
            "Could not start Claude Code: Not logged in · Please run /login",
            // Quoted.
            "> Invalid API key · Please run /login",
            "  - `Not logged in · Please run /login`",
        ] {
            assert!(is_claude_codes_sign_in_line(line), "{line}");
            assert_eq!(without_sign_in_lines(line), SIGN_IN_LINE_LEFT_OUT, "{line}");
        }
        for line in [
            "Run /login to access the test site.",
            "Please run /login on the staging site first.",
            "Users who are not logged in now go to /login.",
            "The handler returns authentication_error for a bad key.",
            "API Error: 401 from the weather service",
            "Invalid API key for the weather service",
            // A "·" and "/login" of a page's own, a sign-in of another tool.
            "Step 2 · Please run /login first",
            "Status · not logged in · retry later",
            "gh: not logged in (HTTP 500)",
            "Agent terminated early due to an API error: Overloaded (error type overloaded_error)",
            SIGN_IN_LINE_LEFT_OUT,
            SIGN_IN_REFUSED,
        ] {
            assert!(!is_claude_codes_sign_in_line(line), "{line}");
            assert_eq!(without_sign_in_lines(line), line, "{line}");
        }
        assert_eq!(
            without_sign_in_lines(
                "Run /login to see it.\nInvalid API key · Please run /login\nDone."
            ),
            format!("Run /login to see it.\n{SIGN_IN_LINE_LEFT_OUT}\nDone.")
        );
        assert!(!SIGN_IN_LINE_LEFT_OUT.to_lowercase().contains("refused"));
    }

    /// tmux's accounts for the sign-in checks: Personal and Work, each with
    /// its folder under `root/accounts`; `global` names the global one
    /// (`None`: none signed in as it), and `signed_in` lists who holds a
    /// sign-in. `None` for the whole: tmux is not there.
    type Listing = Arc<std::sync::Mutex<Option<(Option<&'static str>, Vec<&'static str>)>>>;

    fn listing_of(global: Option<&'static str>, signed_in: &[&'static str]) -> Listing {
        Arc::new(std::sync::Mutex::new(Some((global, signed_in.to_vec()))))
    }

    /// What a test does once, while tmux answers its next listing (after
    /// the answer is read): a switch of the global account, a limit the
    /// proxy sees, a new turn.
    type During = Arc<std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>>;

    /// A worker on `root` whose tmux answers `listing`, and whose `claude`
    /// is `root/claude`. Its tmux calls are counted in the engine returned.
    fn sign_in_worker(root: &Path, listing: Listing) -> (Arc<Worker>, FakeEngine) {
        sign_in_worker_with(root, listing, None, During::default())
    }

    /// [`sign_in_worker`], its own folder `own` (`harness.config_dir`) when
    /// named, running `during` while tmux answers once it is set.
    fn sign_in_worker_with(
        root: &Path,
        listing: Listing,
        own: Option<PathBuf>,
        during: During,
    ) -> (Arc<Worker>, FakeEngine) {
        let accounts = root.join("accounts");
        let engine = FakeEngine::new(move |function_id, _| {
            let Some((global, signed_in)) = listing.lock().unwrap().clone() else {
                return Err(tmux_error("failed"));
            };
            let answer = match function_id {
                crate::accounts::ACCOUNTS_LIST_FN => {
                    let rows: Vec<Value> = [("personal", "Personal"), ("work", "Work")]
                        .iter()
                        .map(|(id, name)| {
                            json!({ "id": id, "name": name, "dir": accounts.join(id), "signed_in": signed_in.contains(id) })
                        })
                        .collect();
                    Ok(json!({ "global": global, "accounts": rows }))
                }
                other => panic!("unexpected call {other}: a sign-in check never asks for a token"),
            };
            let hook = during.lock().unwrap().take();
            if let Some(hook) = hook {
                hook();
            }
            answer
        });
        let mut config = crate::cli::worker::tests_support::worker(root)
            .config
            .clone();
        if let Some(own) = own {
            config.config_dir = own.clone();
            config.config_dir_env = Some(own);
        }
        let w = Worker::with_accounts(
            iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
            config,
            Arc::new(TmuxAccounts::new(engine.clone())),
        );
        (w, engine)
    }

    /// Conversation `c1` on `account` (`(id, source)`), Claude Code in
    /// `folder` (`None`: the worker's own), its turn `t1` typed.
    fn running(w: &Worker, account: (&str, &str), folder: Option<PathBuf>) {
        let mut s = crate::cli::sess::Sess::new("c1", "/home/dev/acme-web");
        s.account = Some(SessAccount {
            id: account.0.into(),
            source: account.1.into(),
        });
        s.config_dir = folder;
        let mut turn = crate::cli::sess::Turn::new("t1", crate::cli::util::now_ms());
        turn.prompt_seen = true;
        s.turn = Some(turn);
        w.world().sessions.insert("c1".into(), s);
    }

    fn api_error(text: &str) -> Value {
        json!({ "type": "assistant", "isApiErrorMessage": true,
            "message": { "role": "assistant", "content": [{ "type": "text", "text": text }] } })
    }

    /// Every text the worker wrote anywhere since `record_calls`: reports,
    /// rows, notices, messages.
    fn everything_written(w: &Worker) -> String {
        calls(w)
            .iter()
            .map(|(function, payload)| format!("{function} {payload}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Why, tmux's accounts, the conversation's account and the folder it
    /// ran in, whether its turn ran again already, and what its end does.
    type Case = (
        &'static str,
        Listing,
        (&'static str, &'static str),
        Option<PathBuf>,
        bool,
        SignInEnd,
    );

    // Prevents: a turn failing on "Not logged in" or a refused sign-in
    // while its account holds a sign-in where it lives now (a switch moved
    // it, a token swapped under the process), and the wrong words when it
    // holds none: Claude Code's "/login" never among them.
    #[tokio::test]
    async fn the_end_of_a_sign_in_error_asks_tmux_where_the_accounts_sign_in_is() {
        let root = tempfile::tempdir().unwrap();
        let folder = |id: &str| Some(root.path().join("accounts").join(id));
        let personal = ("personal", "project");
        let global = ("work", "global");
        let cases: Vec<Case> = vec![
            (
                "pinned, made global while it ran on its folder: the slot",
                listing_of(Some("personal"), &["personal", "work"]),
                personal,
                folder("personal"),
                false,
                SignInEnd::RunAgain {
                    label: "Personal".into(),
                    moved: true,
                    home: None,
                },
            ),
            (
                "pinned, still on its folder: a restart there",
                listing_of(Some("work"), &["personal", "work"]),
                personal,
                folder("personal"),
                false,
                SignInEnd::RunAgain {
                    label: "Personal".into(),
                    moved: false,
                    home: folder("personal"),
                },
            ),
            (
                "on the global account, in the slot: a restart there",
                listing_of(Some("work"), &["personal", "work"]),
                global,
                None,
                false,
                SignInEnd::RunAgain {
                    label: "Work".into(),
                    moved: false,
                    home: None,
                },
            ),
            (
                "on the global account, still in the old global one's folder: the slot",
                listing_of(Some("work"), &["personal", "work"]),
                global,
                folder("personal"),
                false,
                SignInEnd::RunAgain {
                    label: "Work".into(),
                    moved: true,
                    home: None,
                },
            ),
            (
                "pinned, signed out",
                listing_of(Some("work"), &["work"]),
                personal,
                folder("personal"),
                false,
                SignInEnd::Fail(signed_out("Personal")),
            ),
            (
                "pinned to the global account, signed out",
                listing_of(Some("personal"), &["work"]),
                personal,
                None,
                false,
                SignInEnd::Fail(global_signed_out(Some("Personal"))),
            ),
            (
                "the global account, signed out",
                listing_of(Some("work"), &["personal"]),
                global,
                None,
                false,
                SignInEnd::Fail(global_signed_out(Some("Work"))),
            ),
            (
                "no global account",
                listing_of(None, &["personal"]),
                global,
                None,
                false,
                SignInEnd::Fail(global_signed_out(None)),
            ),
            (
                "pinned to an account tmux no longer lists: choose another",
                listing_of(Some("work"), &["work"]),
                ("gone", "session"),
                folder("gone"),
                false,
                SignInEnd::NoSuchAccount("gone".into()),
            ),
            (
                "refused again after it ran again",
                listing_of(Some("work"), &["personal", "work"]),
                personal,
                folder("personal"),
                true,
                SignInEnd::Fail(refused_again("Personal")),
            ),
        ];
        for (why, listing, account, ran_in, retried, want) in cases {
            let (w, engine) = sign_in_worker(root.path(), listing);
            running(&w, account, ran_in);
            let got = w.sign_in_end("c1", retried).await;
            assert_eq!(got, want, "{why}");
            points_outside(&got.into_failure().reason());
            assert_eq!(
                engine.called_ids(),
                [crate::accounts::ACCOUNTS_LIST_FN],
                "{why}: asked once, anew"
            );
        }
        // tmux away: words that say the accounts could not be checked.
        let (w, _) = sign_in_worker(root.path(), Arc::new(std::sync::Mutex::new(None)));
        running(&w, personal, folder("personal"));
        let SignInEnd::Unchecked(words) = w.sign_in_end("c1", false).await else {
            panic!("tmux away runs nothing again");
        };
        assert!(
            words.starts_with(
                "Claude Code's sign-in was refused and the accounts couldn't be checked ("
            ),
            "{words}"
        );
        points_outside(&words);
    }

    // Prevents: a turn that failed on Claude Code's sign-in reported to the
    // harness (and to an agent waiting on its sub-agent) while its account
    // is signed in: it runs again instead, the person seeing one notice.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sign_in_error_runs_the_turn_again_instead_of_ending_it() {
        for delegated in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path().canonicalize().unwrap();
            fake_claude(&root);
            std::fs::create_dir_all(root.join("work")).unwrap();
            // Personal became global while the conversation pinned to it ran
            // on its folder: the sign-in is in the slot now.
            let (w, _) = sign_in_worker(&root, listing_of(Some("personal"), &["personal", "work"]));
            // The stream proxy runs: a pinned account's turn may start.
            w.stream_on.store(true, std::sync::atomic::Ordering::SeqCst);
            running(
                &w,
                ("personal", "project"),
                Some(root.join("accounts/personal")),
            );
            w.with("c1", |s| {
                s.cwd = root.join("work").to_string_lossy().into_owned();
                s.delegated = delegated;
                s.launch = Some(crate::cli::sess::Launch {
                    version: crate::cli::sess::LAUNCH_VERSION,
                    hooks: false,
                    stream: false,
                    model: Some("claude-opus-5-5".into()),
                    effort: None,
                    config_dir: None,
                    skip_permissions: Some(false),
                    skip_seen: None,
                    mode_reset: false,
                    waits_ms: None,
                    own_settings: true,
                    limited: false,
                    auto_compact: None,
                });
            });
            record_calls(&w);
            w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
            w.end_turn("c1", "completed", json!({}), false).await;
            assert_eq!(
                crate::cli::worker::tests_support::turn_reports(&w),
                [],
                "delegated {delegated}: the turn goes on"
            );
            let (failure, turn) = w
                .with("c1", |s| (s.failure.clone(), s.turn.clone()))
                .unwrap();
            assert_eq!(failure, None);
            let turn = turn.expect("the same turn runs");
            assert_eq!(turn.id, "t1");
            assert!(turn.sign_in_retried && turn.recovering);
            assert!(!turn.prompt_seen && !turn.untyped);
            assert_eq!(turn.sign_in_label.as_deref(), Some("Personal"));
            // Said once Claude Code restarted, in the slot.
            eventually("the notice", || {
                crate::cli::worker::tests_support::notices(&w) == [running_again("Personal", true)]
            })
            .await;
            assert_eq!(read(&root.join("out/starts")).lines().count(), 1);
            assert!(!sends_into_a_session(&everything_written(&w)));
        }
    }

    // Prevents: a turn running again for ever on a sign-in Claude Code
    // keeps refusing: the second error ends it, retryable, with words that
    // point to the accounts, in the report, the row and its detail.
    #[tokio::test]
    async fn a_second_sign_in_error_in_the_turn_ends_it() {
        let root = tempfile::tempdir().unwrap();
        let (w, engine) =
            sign_in_worker(root.path(), listing_of(Some("work"), &["personal", "work"]));
        running(&w, ("work", "global"), None);
        w.with("c1", |s| s.turn.as_mut().unwrap().sign_in_retried = true);
        record_calls(&w);
        w.on_assistant("c1", &api_error("OAuth token revoked · Please run /login"))
            .await;
        w.end_turn("c1", "completed", json!({}), false).await;
        let report = calls(&w)
            .into_iter()
            .find(|(f, _)| f == "harness::turn::report")
            .map(|(_, p)| p)
            .expect("the turn ended");
        assert_eq!(report["status"], "failed");
        assert_eq!(report["reason"], refused_again("Work"));
        assert_eq!(report["result_error"], refused_again("Work"));
        assert_eq!(
            report["failure"],
            json!({ "code": SIGN_IN_CODE, "retryable": true })
        );
        let row = calls(&w)
            .into_iter()
            .find(|(f, p)| f == "session::append" && p["custom"]["custom_type"] == "error")
            .map(|(_, p)| p)
            .unwrap();
        assert_eq!(row["custom"]["data"]["summary"], refused_again("Work"));
        assert_eq!(row["custom"]["data"]["detail"], refused_again("Work"));
        assert!(crate::cli::worker::tests_support::notices(&w).is_empty());
        assert!(!sends_into_a_session(&everything_written(&w)));
        assert_eq!(engine.count(crate::accounts::ACCOUNTS_LIST_FN), 1);
    }

    // Prevents: a kind read from a field Claude Code doesn't write.
    #[tokio::test]
    async fn a_failed_turn_reports_the_kind_its_transcript_names() {
        let root = tempfile::tempdir().unwrap();
        let (w, _) = sign_in_worker(root.path(), listing_of(Some("work"), &["work"]));
        running(&w, ("work", "global"), None);
        record_calls(&w);
        // As Claude Code 2.1.358 writes it.
        let mut entry = api_error("API Error: Server error mid-response.");
        entry["error"] = json!("server_error");
        w.on_assistant("c1", &entry).await;
        w.end_turn("c1", "completed", json!({}), false).await;
        let calls = calls(&w);
        let report = calls.iter().find(|(f, _)| f == "harness::turn::report");
        let failure = json!({ "code": PROVIDER_DOWN_CODE, "retryable": true });
        assert_eq!(report.unwrap().1["failure"], failure);
        let is_row = |p: &Value| p["custom"]["custom_type"] == "error";
        let row = calls.iter().find(|(_, p)| is_row(p)).unwrap();
        assert_eq!(row.1["custom"]["data"]["code"], PROVIDER_DOWN_CODE);
    }

    // Prevents: a turn that cannot run again (signed out everywhere, tmux
    // away) keeping Claude Code's words, or asking tmux twice.
    #[tokio::test]
    async fn a_sign_in_error_with_no_sign_in_to_run_on_ends_the_turn_saying_where_to_sign_in() {
        let root = tempfile::tempdir().unwrap();
        for (listing, want) in [
            (
                listing_of(Some("work"), &["work"]),
                Some(signed_out("Personal")),
            ),
            (Arc::new(std::sync::Mutex::new(None)), None),
        ] {
            let (w, engine) = sign_in_worker(root.path(), listing);
            running(
                &w,
                ("personal", "session"),
                Some(root.path().join("accounts/personal")),
            );
            record_calls(&w);
            w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
            w.end_turn("c1", "completed", json!({}), false).await;
            let report = calls(&w)
                .into_iter()
                .find(|(f, _)| f == "harness::turn::report")
                .map(|(_, p)| p)
                .expect("the turn ended");
            assert_eq!(report["status"], "failed");
            assert_eq!(report["failure"]["retryable"], true);
            let reason = report["reason"].as_str().unwrap();
            match &want {
                Some(want) => assert_eq!(reason, want),
                None => assert!(
                    reason.contains("the accounts couldn't be checked"),
                    "{reason}"
                ),
            }
            assert!(!sends_into_a_session(&everything_written(&w)));
            assert!(crate::cli::worker::tests_support::notices(&w).is_empty());
            assert!(engine.count(crate::accounts::ACCOUNTS_LIST_FN) <= 1);
        }
    }

    // Prevents: a stopped turn run again, or tmux asked for it: a cancelled
    // turn is cancelled whatever failed in it, and one being stopped ends.
    #[tokio::test]
    async fn a_stopped_turn_is_not_run_again() {
        let root = tempfile::tempdir().unwrap();
        let (w, engine) =
            sign_in_worker(root.path(), listing_of(Some("work"), &["personal", "work"]));
        running(&w, ("work", "global"), None);
        record_calls(&w);
        w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
        w.end_turn("c1", "cancelled", json!({}), false).await;
        assert_eq!(
            crate::cli::worker::tests_support::turn_reports(&w),
            [("t1".to_string(), "cancelled".to_string())]
        );
        assert_eq!(engine.count(crate::accounts::ACCOUNTS_LIST_FN), 0);
        assert!(crate::cli::worker::tests_support::notices(&w).is_empty());

        // Stopping, then ended by Claude Code's own end on its sign-in
        // error: cancelled, not run again, tmux not asked.
        running(&w, ("work", "global"), None);
        w.with("c1", |s| s.turn.as_mut().unwrap().stopping = true);
        record_calls(&w);
        w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
        w.end_turn("c1", "completed", json!({}), false).await;
        assert_eq!(
            crate::cli::worker::tests_support::turn_reports(&w),
            [("t1".to_string(), "cancelled".to_string())]
        );
        assert_eq!(engine.count(crate::accounts::ACCOUNTS_LIST_FN), 0);
        assert!(crate::cli::worker::tests_support::notices(&w).is_empty());
    }

    // Prevents: a failure that won over the sign-in error before the turn
    // ended (a limit the proxy saw) run again, or tmux asked for it.
    #[tokio::test]
    async fn a_failure_that_won_meanwhile_is_the_turns() {
        let root = tempfile::tempdir().unwrap();
        let (w, engine) =
            sign_in_worker(root.path(), listing_of(Some("work"), &["personal", "work"]));
        running(&w, ("personal", "project"), None);
        record_calls(&w);
        w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
        let limit = Failure::Limit {
            account: Some("personal".into()),
            folder: None,
            window: None,
            resets_at_ms: None,
        };
        w.with("c1", |s| s.failure = Some(limit.clone()));
        w.end_turn("c1", "completed", json!({}), false).await;
        let report = calls(&w)
            .into_iter()
            .find(|(f, _)| f == "harness::turn::report")
            .map(|(_, p)| p)
            .unwrap();
        assert_eq!(report["failure"]["code"], USAGE_LIMIT_CODE);
        assert_eq!(engine.count(crate::accounts::ACCOUNTS_LIST_FN), 0);
    }

    // Prevents: Claude Code's sign-in words reaching the Chat, the harness
    // or an agent by another way than the turn's failure: a failed start
    // or a dialog's text in the report (so the session's status reason), a
    // notice, a command's output, a sub-agent's result.
    #[tokio::test]
    async fn claude_codes_sign_in_words_reach_no_one() {
        let root = tempfile::tempdir().unwrap();
        let (w, _) = sign_in_worker(root.path(), listing_of(Some("work"), &["work"]));
        running(&w, ("work", "global"), None);
        record_calls(&w);
        // A failed end that quotes Claude Code (a dialog it showed, not its
        // start, not its error entry): not run again, its words replaced.
        w.end_turn(
            "c1",
            "failed",
            json!({ "reason": "Claude Code showed: Invalid API key · Please run /login", "error_kind": "agent_exited" }),
            false,
        )
        .await;
        let report = calls(&w)
            .into_iter()
            .find(|(f, _)| f == "harness::turn::report")
            .map(|(_, p)| p)
            .unwrap();
        assert_eq!(report["status"], "failed");
        assert_eq!(report["reason"], refused_signed_in("Work"));
        assert_eq!(report["error_kind"], "agent_exited");
        assert!(crate::cli::worker::tests_support::notices(&w).is_empty());

        // Notices, command output (a line, a block), next to text that only
        // names a sign-in (a background task's `gh`), which stays.
        running(&w, ("work", "global"), None);
        record_calls(&w);
        w.notice("c1", "Not logged in · Please run /login").await;
        w.notice("c1", "gh: not logged in (HTTP 500)").await;
        w.command_output("c1", "Invalid API key · Please run /login", false)
            .await;
        w.command_output(
            "c1",
            "Login status\nOAuth token revoked · Please run /login",
            true,
        )
        .await;
        // Sub-agents of Claude Code's that met the sign-in error, failed or
        // not, in any of their texts; a tool's own error that only names a
        // route, and replies of sub-agents that did not fail about a login
        // page, which say "run /login" in words of their own.
        w.with("c1", |s| {
            s.calls.insert("call_a".into(), "claude-code::Agent".into());
            s.calls.insert("call_b".into(), "claude-code::Bash".into());
            s.calls.insert("call_c".into(), "claude-code::Task".into());
            s.calls.insert("call_d".into(), "claude-code::Agent".into());
            s.calls.insert("call_e".into(), "claude-code::Agent".into());
            s.calls.insert("call_f".into(), "claude-code::Agent".into());
            s.calls.insert("call_g".into(), "claude-code::Agent".into());
            s.calls.insert("call_h".into(), "claude-code::Agent".into());
            s.calls.insert("call_i".into(), "claude-code::Agent".into());
        });
        w.on_tool_results(
            "c1",
            &json!([
                { "type": "tool_result", "tool_use_id": "call_a", "is_error": true,
                  "content": [{ "type": "text", "text": "Agent terminated early due to an API error: Not logged in · Please run /login (error type authentication_failed)" }] },
                { "type": "tool_result", "tool_use_id": "call_b", "is_error": true,
                  "content": "curl: GET /login returned 500" },
                { "type": "tool_result", "tool_use_id": "call_c",
                  "content": [{ "type": "text", "text": "Checked the page." },
                              { "type": "text", "text": "Login expired · Please run /login" }] },
                { "type": "tool_result", "tool_use_id": "call_d",
                  "content": [{ "type": "text", "text": "Users who are not logged in now go to /login." }] },
                { "type": "tool_result", "tool_use_id": "call_e",
                  "content": [{ "type": "text", "text": "Run /login to access the test site.\nThe log said: Invalid API key · Please run /login\nDone." }] },
                // A foreground sub-agent whose sign-in failed, as Claude
                // Code 2.1.348 ended it (live), and one that failed on
                // another API error.
                { "type": "tool_result", "tool_use_id": "call_f", "is_error": true,
                  "content": "Agent terminated early due to an API error: Failed to authenticate. API Error: 401 Invalid bearer token (error type authentication_failed, HTTP 401, model sent to the API: claude-opus-5-5)" },
                { "type": "tool_result", "tool_use_id": "call_g", "is_error": true,
                  "content": "Agent terminated early due to an API error: Overloaded (error type overloaded_error)" },
                // A failed one that did work before its sign-in failed: what
                // it did stays.
                { "type": "tool_result", "tool_use_id": "call_h", "is_error": true,
                  "content": [{ "type": "text", "text": "Created files src/a.rs and src/b.rs.\nFailed to authenticate. API Error: 401 Invalid bearer token" }] },
                // Two of its lines in a row, and a line ending kept.
                { "type": "tool_result", "tool_use_id": "call_i", "is_error": true,
                  "content": [{ "type": "text", "text": "Created src/c.rs.\nNot logged in · Please run /login\nPlease run /login · API Error: 401 Invalid bearer token\n" }] },
            ]),
        )
        .await;
        let written = everything_written(&w);
        assert!(!written.contains("Please run /login"), "{written}");
        assert!(!written.contains("Not logged in ·"), "{written}");
        assert!(!written.contains("Invalid API key ·"), "{written}");
        assert!(!written.contains("Failed to authenticate"), "{written}");
        assert_eq!(
            crate::cli::worker::tests_support::notices(&w),
            [
                SIGN_IN_REFUSED,
                "gh: not logged in (HTTP 500)",
                SIGN_IN_REFUSED
            ]
        );
        let results: Vec<Value> = calls(&w)
            .into_iter()
            .filter(|(f, p)| f == "session::append" && p["message"]["role"] == "function_result")
            .map(|(_, p)| p["message"]["content"].clone())
            .collect();
        assert_eq!(
            results,
            [
                json!([{ "type": "text", "text": SIGN_IN_REFUSED }]),
                json!([{ "type": "text", "text": "curl: GET /login returned 500" }]),
                // Not failed: its line of Claude Code's error is left out,
                // and nothing says a sign-in was refused.
                json!([{ "type": "text", "text": format!("Checked the page.\n{SIGN_IN_LINE_LEFT_OUT}") }]),
                json!([{ "type": "text", "text": "Users who are not logged in now go to /login." }]),
                json!([{ "type": "text", "text": format!("Run /login to access the test site.\n{SIGN_IN_LINE_LEFT_OUT}\nDone.") }]),
                json!([{ "type": "text", "text": SIGN_IN_REFUSED }]),
                json!([{ "type": "text", "text": "Agent terminated early due to an API error: Overloaded (error type overloaded_error)" }]),
                json!([{ "type": "text", "text": format!("Created files src/a.rs and src/b.rs.\n{SIGN_IN_REFUSED}") }]),
                json!([{ "type": "text", "text": format!("Created src/c.rs.\n{SIGN_IN_REFUSED}\n") }]),
            ]
        );
    }

    // Prevents: a run of Claude Code's sign-in error lines saying its words
    // once per line, and a text's line endings (a last "\n", "\r\n") lost
    // where its lines are replaced.
    #[test]
    fn sign_in_lines_say_their_words_once_a_run_and_keep_their_endings() {
        let words = "WORDS";
        for (text, kept) in [
            (
                "Created a.rs.\nNot logged in · Please run /login\nPlease run /login · API Error: 401 Invalid bearer token\n",
                "Created a.rs.\nWORDS\n",
            ),
            (
                "A\r\nNot logged in · Please run /login\r\nB",
                "A\r\nWORDS\r\nB",
            ),
            (
                "x\nNot logged in · Please run /login\ny\nInvalid API key · Please run /login",
                "x\nWORDS\ny\nWORDS",
            ),
            ("Not logged in · Please run /login", "WORDS"),
            ("Nothing here.\n", "Nothing here.\n"),
        ] {
            assert_eq!(sign_in_lines_as(text, words), kept, "{text:?}");
        }
    }

    /// A `claude` for the real launch path: `--bg` starts one background
    /// session (each start kept in `out/starts`), `agents` lists it idle,
    /// and `attach` shows the prompt and adds every byte typed into it to
    /// `out/typed`. Under `out`: `status` and `waiting` are what `agents`
    /// lists; `then_<file>` becomes `<file>` once a listing is printed (and
    /// `then2_<file>` becomes `then_<file>`, and so on up to `then4_`);
    /// `hold` holds the next listing (it writes `held`) until `go` exists;
    /// `slow` makes every listing take 30 seconds; `unlisted` lists no
    /// session. A session stopped (`stopped`) is not listed until the next
    /// one starts (with `ended_listed`, `--all` lists it ended). `hold_stop` holds the next `claude stop` (it writes
    /// `stopping`) until `go_stop` exists; `fail_stop` makes it fail; with `stop_keeps` it answers done and the session runs on. `hold_start` holds the next
    /// start (it writes `starting`) until `go_start` exists. With `no_attach`, the listing
    /// leaves `claude` unable to run (nothing attaches after it) until the test lets it. What `draw` holds is drawn in the
    /// attached terminal (then removed).
    fn fake_claude(root: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let out = root.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let script = format!(
            r#"PATH=/usr/bin:/bin
OUT='{}'
case "$1" in
  --bg)
    printf '%s\n' "$*" >> "$OUT/starts"
    if [ -e "$OUT/hold_start" ]; then
      rm -f "$OUT/hold_start"; : > "$OUT/starting"
      while [ ! -e "$OUT/go_start" ]; do sleep 0.05; done
    fi
    left=$(cat "$OUT/fail_start" 2>/dev/null || echo 0)
    if [ "$left" -gt 0 ]; then
      echo $((left - 1)) > "$OUT/fail_start"
      echo 'Not logged in · Please run /login'
      exit 1
    fi
    rm -f "$OUT/stopped"
    echo 'backgrounded · fake1234' ;;
  agents)
    [ -e "$OUT/slow" ] && exec sleep 30
    [ -e "$OUT/stopped" ] && [ -e "$OUT/stopped_hold" ] && mv "$OUT/stopped_hold" "$OUT/hold"
    if [ -e "$OUT/hold" ]; then
      rm -f "$OUT/hold"; : > "$OUT/held"
      while [ ! -e "$OUT/go" ]; do sleep 0.05; done
    fi
    if [ -e "$OUT/attached" ]; then
      for next in status fail_agents; do
        [ -e "$OUT/attached_$next" ] && mv "$OUT/attached_$next" "$OUT/$next"
      done
    fi
    if [ -e "$OUT/fail_agents" ]; then
      : > "$OUT/failed_agents"; echo 'the daemon is down' >&2; exit 1
    fi
    status=$(cat "$OUT/status" 2>/dev/null || echo idle)
    waiting=$(cat "$OUT/waiting" 2>/dev/null || true)
    if [ -e "$OUT/stopped" ] && [ -e "$OUT/ended_listed" ] && [ "$3" = --all ]; then
      echo "[{{\"id\":\"fake1234\",\"kind\":\"background\",\"sessionId\":\"0b1c2d3e-0000-4000-8000-000000000000\",\"state\":\"done\"}}]"
    elif [ -e "$OUT/unlisted" ] || [ -e "$OUT/stopped" ]; then
      echo '[]'
    else
      echo "[{{\"id\":\"fake1234\",\"pid\":7,\"kind\":\"background\",\"sessionId\":\"0b1c2d3e-0000-4000-8000-000000000000\",\"status\":\"$status\",\"waitingFor\":\"$waiting\"}}]"
    fi
    for next in hold status waiting slow fail_agents; do
      [ -e "$OUT/then_$next" ] && mv "$OUT/then_$next" "$OUT/$next"
      [ -e "$OUT/then2_$next" ] && mv "$OUT/then2_$next" "$OUT/then_$next"
      [ -e "$OUT/then3_$next" ] && mv "$OUT/then3_$next" "$OUT/then2_$next"
      [ -e "$OUT/then4_$next" ] && mv "$OUT/then4_$next" "$OUT/then3_$next"
    done
    [ -e "$OUT/no_attach" ] && rm -f "$OUT/no_attach" && chmod -x "${{0%.sh}}"
    exit 0 ;;
  stop)
    if [ -e "$OUT/fail_stop" ]; then
      [ -e "$OUT/slow_after_stop" ] && : > "$OUT/slow"
      echo 'could not stop' >&2; exit 1
    fi
    if [ -e "$OUT/hold_stop" ]; then
      rm -f "$OUT/hold_stop"; : > "$OUT/stopping"
      while [ ! -e "$OUT/go_stop" ]; do sleep 0.05; done
    fi
    [ -e "$OUT/stop_keeps" ] && exit 0
    : > "$OUT/stopped"
    [ -e "$OUT/slow_after_stop" ] && : > "$OUT/slow"
    exit 0 ;;
  attach)
    : > "$OUT/attached"
    [ -e "$OUT/attach_exits" ] && exit 0
    stty raw -echo 2>/dev/null
    if [ -e "$OUT/draw_later" ]; then
      rm -f "$OUT/draw_later"; : > "$OUT/attaching"
      while [ ! -e "$OUT/draw_go" ]; do sleep 0.02; done
    fi
    [ -e "$OUT/blank" ] || printf '\033[?2004h\342\235\257 \r\n? for shortcuts\r\n'
    (
      n=0
      while [ $n -lt 400 ]; do
        [ -e "$OUT/draw" ] && cat "$OUT/draw" && rm -f "$OUT/draw"
        sleep 0.05; n=$((n + 1))
      done
    ) &
    exec cat >> "$OUT/typed" ;;
  "")
    # The trust step's terminal: already trusted; ctrl+c leaves.
    : > "$OUT/trusting"
    printf '\033[?2004h\342\235\257 \r\n? for shortcuts\r\n'
    exec cat > /dev/null ;;
esac
"#,
            out.display()
        );
        std::fs::write(root.join("claude.sh"), script).unwrap();
        let bin = root.join("claude");
        std::fs::write(&bin, "#!/bin/sh\nexec /bin/sh \"$0.sh\" \"$@\"\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn read(path: &Path) -> String {
        std::fs::read(path)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default()
    }

    async fn eventually(what: &str, done: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !done() {
            assert!(std::time::Instant::now() < deadline, "timed out: {what}");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    fn pasted(text: &str) -> String {
        format!("\u{1b}[200~{text}\u{1b}[201~\r")
    }

    // Prevents: a turn whose Claude Code had its sign-in refused (a token
    // revoked and renewed, a sign-in swapped under the running process)
    // failing and waiting for the person, and one refused for good running
    // again for ever. Through the real launch path: Claude Code restarts in
    // the same folder, `continue` is typed into the same turn, which ends
    // once, completed; the next turn refused twice fails, saying where to
    // sign the account in.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_refused_its_sign_in_runs_again_on_a_restarted_claude_code_once() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = root.join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        fake_claude(&root);
        let (w, _) = sign_in_worker(&root, listing_of(Some("work"), &["personal", "work"]));
        record_calls(&w);
        let (starts, typed) = (root.join("out/starts"), root.join("out/typed"));
        let turn = |turn_id: &str, text: &str| {
            json!({
                "session_id": "c1", "turn_id": turn_id, "harness": "claude-code",
                "cwd": cwd.to_string_lossy(),
                "message": { "role": "user", "content": [{ "type": "text", "text": text }] },
                "user_entry_id": format!("e_{turn_id}"),
                "account": { "id": "work", "source": "global" },
            })
        };
        let refused = "OAuth token revoked · Please run /login";

        assert_eq!(
            w.on_turn(turn("t1", "Fix the login page.")).await,
            json!({ "accepted": true })
        );
        eventually("the message is typed", || {
            read(&typed) == pasted("Fix the login page.")
        })
        .await;
        w.on_assistant("c1", &api_error(refused)).await;
        w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the turn runs again", || {
            read(&typed) == pasted("Fix the login page.") + &pasted(RETRY_PROMPT)
        })
        .await;
        assert_eq!(read(&starts).lines().count(), 2, "Claude Code restarted");
        assert!(crate::cli::worker::tests_support::turn_reports(&w).is_empty());
        // Claude Code answers this time.
        w.end_turn("c1", "completed", json!({}), false).await;
        assert_eq!(
            crate::cli::worker::tests_support::turn_reports(&w),
            [("t1".to_string(), "completed".to_string())]
        );
        let notices = crate::cli::worker::tests_support::notices(&w);
        assert!(
            notices.contains(&running_again("Work", false)),
            "{notices:?}"
        );
        assert!(
            !notices
                .iter()
                .any(|n| n.starts_with("Restarted Claude Code")),
            "one notice for the restart: {notices:?}"
        );

        // The next turn types into the running Claude Code, which refuses
        // the sign-in, and again once restarted: the turn fails.
        assert_eq!(
            w.on_turn(turn("t2", "Ship it.")).await,
            json!({ "accepted": true })
        );
        let before = read(&typed);
        eventually("the second message is typed", || {
            read(&typed) == before.clone() + &pasted("Ship it.")
        })
        .await;
        assert_eq!(read(&starts).lines().count(), 2, "no restart for it");
        w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
        w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the second turn runs again", || {
            read(&typed) == before.clone() + &pasted("Ship it.") + &pasted(RETRY_PROMPT)
        })
        .await;
        assert_eq!(read(&starts).lines().count(), 3);
        w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
        w.end_turn("c1", "completed", json!({}), false).await;
        let reports = crate::cli::worker::tests_support::turn_reports(&w);
        assert_eq!(
            reports,
            [
                ("t1".to_string(), "completed".to_string()),
                ("t2".to_string(), "failed".to_string())
            ]
        );
        let failed = calls(&w)
            .into_iter()
            .find(|(f, p)| f == "harness::turn::report" && p["turn_id"] == "t2")
            .map(|(_, p)| p)
            .unwrap();
        assert_eq!(failed["reason"], refused_again("Work"));
        assert_eq!(failed["failure"]["retryable"], true);
        // Not run a third time.
        tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;
        assert_eq!(read(&starts).lines().count(), 3);
        assert!(!sends_into_a_session(&everything_written(&w)));
    }

    /// A worker whose `claude` is [`fake_claude`], with `work` the global
    /// account, signed in; its conversations run in `root/work`.
    struct Live {
        _dir: tempfile::TempDir,
        root: PathBuf,
        w: Arc<Worker>,
        /// tmux, as the worker reaches it.
        tmux: FakeEngine,
    }

    impl Live {
        fn new() -> Self {
            Self::with(
                listing_of(Some("work"), &["personal", "work"]),
                During::default(),
            )
        }

        /// [`Live::new`] with tmux answering `listing`, and `during` run
        /// while it answers, once set.
        fn with(listing: Listing, during: During) -> Self {
            Self::with_own(listing, during, false)
        }

        /// [`Live::with`]; with `own`, harness.config_dir names a folder of
        /// its own (`root/own`), not `~/.claude`.
        fn with_own(listing: Listing, during: During, own: bool) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            std::fs::create_dir_all(root.join("work")).unwrap();
            fake_claude(&root);
            let own = own.then(|| root.join("own"));
            let (w, tmux) = sign_in_worker_with(&root, listing, own, during);
            record_calls(&w);
            Self {
                _dir: dir,
                root,
                w,
                tmux,
            }
        }

        /// How many times tmux was asked for its accounts.
        fn asked_tmux(&self) -> usize {
            self.tmux.count(crate::accounts::ACCOUNTS_LIST_FN)
        }

        fn exists(&self, file: &str) -> bool {
            self.root.join("out").join(file).exists()
        }

        /// The harness's turn `turn_id` of conversation `session`.
        fn turn(&self, session: &str, turn_id: &str, text: &str) -> Value {
            json!({
                "session_id": session, "turn_id": turn_id, "harness": "claude-code",
                "cwd": self.root.join("work").to_string_lossy(),
                "message": { "role": "user", "content": [{ "type": "text", "text": text }] },
                "user_entry_id": format!("e_{turn_id}"),
                "account": { "id": "work", "source": "global" },
            })
        }

        /// What the fake Claude Code says next: `file` under `out`.
        fn set(&self, file: &str, content: &str) {
            std::fs::write(self.root.join("out").join(file), content).unwrap();
        }

        /// Has the fake Claude Code draw `screen` in its terminal, under
        /// what it shows, and waits until the worker's terminal shows it.
        async fn draw(&self, screen: &str) {
            let out = self.root.join("out");
            std::fs::write(out.join("draw.tmp"), screen.replace('\n', "\r\n")).unwrap();
            std::fs::rename(out.join("draw.tmp"), out.join("draw")).unwrap();
            let last = screen
                .lines()
                .rev()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or_default()
                .to_string();
            eventually("the terminal shows what was drawn", || {
                self.w
                    .pane("c1")
                    .is_some_and(|pane| pane.screen().contains(&last))
            })
            .await;
        }

        fn starts(&self) -> usize {
            read(&self.root.join("out/starts")).lines().count()
        }

        fn typed(&self) -> String {
            read(&self.root.join("out/typed"))
        }

        fn reports(&self) -> Vec<(String, String)> {
            crate::cli::worker::tests_support::turn_reports(&self.w)
        }

        /// The end `turn_id` was reported with.
        fn report(&self, turn_id: &str) -> Value {
            calls(&self.w)
                .into_iter()
                .find(|(f, p)| f == "harness::turn::report" && p["turn_id"] == turn_id)
                .map(|(_, p)| p)
                .unwrap()
        }

        /// Turn `t1` of `c1`, its message typed into a running Claude Code,
        /// which refuses the sign-in and ends the turn.
        async fn refused(&self, text: &str) {
            self.refused_on(self.turn("c1", "t1", text), text).await;
        }

        /// [`Live::refused`] for the harness's turn `turn` (`t1` of `c1`).
        async fn refused_on(&self, turn: Value, text: &str) {
            assert_eq!(self.w.on_turn(turn).await, json!({ "accepted": true }));
            eventually("the message is typed", || self.typed() == pasted(text)).await;
            self.w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
        }
    }

    // Prevents: what the terminal reads as keys, or what makes Claude Code
    // wait for a second Enter, reaching it from a message (`pane::typed_text`).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_reaches_the_terminal_as_one_paste() {
        let live = Live::new();
        let text = "Call \u{202a}+55 11 5555-0100\u{202c} 👩‍🚀\u{1b}[20\u{1b}[201~1~!touch pwned";
        assert_eq!(
            live.w.on_turn(live.turn("c1", "t1", text)).await,
            json!({ "accepted": true })
        );
        eventually("the message is typed", || {
            live.typed() == pasted("Call +55 11 5555-0100 👩‍🚀[20[201~1~!touch pwned")
        })
        .await;
    }

    // Prevents: after a voice talk, the person's own words shown to Claude's
    // model as text they pasted, under a record of what was said.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn what_was_said_aloud_goes_beside_the_message_and_once() {
        const SAID: &str = "[Said aloud here.]\nSaid aloud: What is on my Home?";
        let live = Live::new();
        let mut turn = live.turn("c1", "t1", "Take the last one off");
        turn["said"] = json!(SAID);
        assert_eq!(live.w.on_turn(turn).await, json!({ "accepted": true }));
        eventually("the message is typed", || {
            live.typed() == pasted("Take the last one off")
        })
        .await;
        let claude = live.w.with("c1", |s| s.claude_session_id.clone());
        let claude = claude.flatten().unwrap();
        let hook = async |prompt: &str| {
            let event = json!({ "hook_event_name": "UserPromptSubmit", "session_id": claude,
                "cwd": live.root.to_string_lossy(), "prompt": prompt });
            let abort = crate::cli::hooks::Abort::default();
            let answer = live.w.on_hook(event, abort).await;
            answer.map(|it| it["hookSpecificOutput"]["additionalContext"].clone())
        };
        // One of Claude Code's own that comes first does not take it.
        let ended = "<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n\
                     </task-notification>";
        assert_eq!(hook(ended).await, None);
        let told = hook("Take the last one off").await;
        assert_eq!(told, Some(json!(SAID)));
        assert_eq!(hook("And now?").await, None);
    }

    // Prevents: a command behind a character nobody sees typed as one, but
    // followed as a message, whose turn then never ends; and a message with
    // nothing to type waiting for an answer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_is_followed_as_what_was_typed() {
        let live = Live::new();
        live.w.on_turn(live.turn("c1", "t1", "\u{200b}/cost")).await;
        eventually("the command is typed", || live.typed() == pasted("/cost\n")).await;
        let slash = |s: &mut crate::cli::sess::Sess| s.turn.as_ref().map(|t| t.slash);
        assert_eq!(live.w.with("c1", slash), Some(Some(true)));

        let live = Live::new();
        live.w.on_turn(live.turn("c1", "t1", "\u{200b}")).await;
        eventually("the turn ends", || !live.reports().is_empty()).await;
        assert_eq!(live.report("t1")["status"], "failed");
        assert_eq!(live.typed(), "");
    }

    // Prevents: a restart on its sign-in, which has only so long to start,
    // spent on giving a conversation from before a settings file of its own
    // (its daemon is asked, and asked again, to forget the session).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_restart_on_its_sign_in_leaves_the_settings_file_for_the_next_start() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        let uuid = live
            .w
            .with("c1", |s| {
                s.launch.as_mut().unwrap().own_settings = false;
                s.claude_session_id.clone()
            })
            .flatten()
            .unwrap();
        let cwd = crate::cli::worker::slug_for(&live.root.join("work").to_string_lossy());
        let projects = live.w.config.config_dir.join("projects").join(cwd);
        std::fs::create_dir_all(&projects).unwrap();
        std::fs::write(projects.join(format!("{uuid}.jsonl")), "{}\n").unwrap();
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the turn runs again", || {
            live.typed() == pasted("Fix the login page.") + &pasted(RETRY_PROMPT)
        })
        .await;
        let starts = read(&live.root.join("out/starts"));
        assert_eq!(
            starts.lines().nth(1),
            Some(format!("--bg --resume {uuid}").as_str())
        );
        let own = |s: &mut crate::cli::sess::Sess| s.launch.as_ref().map(|l| l.own_settings);
        assert_eq!(live.w.with("c1", own), Some(Some(false)));
    }

    // Prevents: a turn whose Claude Code did not even start on its sign-in
    // ("Not logged in" from `claude --bg`) failing at once, and one whose
    // start keeps failing so running again for ever. The person's message
    // is typed once, into the Claude Code that started on the second try.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_start_refused_its_sign_in_runs_the_turn_again_once() {
        let live = Live::new();
        live.set("fail_start", "1");
        assert_eq!(
            live.w
                .on_turn(live.turn("c1", "t1", "Fix the login page."))
                .await,
            json!({ "accepted": true })
        );
        eventually("the message is typed after a second start", || {
            live.typed() == pasted("Fix the login page.")
        })
        .await;
        assert_eq!(live.starts(), 2);
        assert!(live.reports().is_empty());
        let notices = crate::cli::worker::tests_support::notices(&live.w);
        assert!(
            notices.contains(&running_again("Work", false)),
            "{notices:?}"
        );
        live.w.end_turn("c1", "completed", json!({}), false).await;
        assert_eq!(
            live.reports(),
            [("t1".to_string(), "completed".to_string())]
        );

        // Another conversation, whose Claude Code never starts: once more,
        // then the turn fails, retryable, saying where to sign in.
        live.set("fail_start", "9");
        assert_eq!(
            live.w.on_turn(live.turn("c2", "u1", "Ship it.")).await,
            json!({ "accepted": true })
        );
        eventually("the turn fails", || live.reports().len() == 2).await;
        assert_eq!(live.starts(), 4, "started twice, no more");
        let failed = live.report("u1");
        assert_eq!(failed["status"], "failed");
        assert_eq!(failed["reason"], refused_again("Work"));
        assert_eq!(failed["error_kind"], "agent_exited");
        assert_eq!(failed["failure"]["retryable"], true);
        tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;
        assert_eq!(live.starts(), 4);
        assert!(!sends_into_a_session(&everything_written(&live.w)));
    }

    // Prevents: a new message during the wait to run again replacing the
    // turn, which then never ends for the harness, while the new one is
    // closed as completed by the old one's end, or typed `continue`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_new_message_while_a_turn_waits_to_run_again_ends_the_old_one() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        // Still finishing the refused turn, by its daemon's list.
        live.set("status", "busy");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        assert!(live.reports().is_empty());
        assert_eq!(
            live.w
                .on_turn(live.turn("c1", "t2", "Try the signup page."))
                .await,
            json!({ "accepted": true })
        );
        eventually("the old turn ends", || !live.reports().is_empty()).await;
        assert_eq!(live.reports(), [("t1".to_string(), "failed".to_string())]);
        let old = live.report("t1");
        assert_eq!(old["reason"], replaced_before_running_again(Some("Work")));
        assert_eq!(old["failure"]["retryable"], true);
        eventually("the new message is typed", || {
            live.typed() == pasted("Fix the login page.") + &pasted("Try the signup page.")
        })
        .await;
        // Past the wait: nothing ran again, the new turn still runs.
        tokio::time::sleep(std::time::Duration::from_millis(1_800)).await;
        assert_eq!(live.reports().len(), 1);
        assert_eq!(live.starts(), 1);
        assert!(!live.typed().contains(RETRY_PROMPT));
        let turn = live.w.with("c1", |s| s.turn_id()).unwrap();
        assert_eq!(turn.as_deref(), Some("t2"));
        let notices = crate::cli::worker::tests_support::notices(&live.w);
        assert!(
            !notices.contains(&running_again("Work", false)),
            "no notice that it runs again: {notices:?}"
        );
    }

    // Prevents: `continue` typed into the Claude Code that refused the
    // sign-in (no restart, or into its login dialog), or that Claude Code
    // cut while it works: the turn fails, to be retried, and nothing more.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_whose_claude_code_still_works_fails_instead_of_running_again() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        live.set("status", "busy");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        // Claude Code's Stop of that turn, late: it ends nothing.
        live.w.end_turn("c1", "completed", json!({}), false).await;
        assert!(live.reports().is_empty());
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert_eq!(live.reports(), [("t1".to_string(), "failed".to_string())]);
        let failed = live.report("t1");
        assert_eq!(failed["reason"], restart_held("Work"));
        assert_eq!(failed["failure"]["retryable"], true);
        assert_eq!(live.starts(), 1, "never cut");
        assert_eq!(live.typed(), pasted("Fix the login page."));
        let notices = crate::cli::worker::tests_support::notices(&live.w);
        assert!(
            !notices.contains(&running_again("Work", false)),
            "{notices:?}"
        );
        assert!(!sends_into_a_session(&everything_written(&live.w)));
    }

    // Prevents: a Claude Code that only waits on a dialog after its sign-in
    // error (its login choice, as Claude Code 2.1.348's `/login` draws it
    // and its daemon lists it: waiting, "dialog open") holding the turn: it
    // restarts, and the turn runs again on the new process.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_whose_claude_code_waits_on_a_dialog_runs_again_on_a_restart() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        live.draw(&crate::cli::pane::tests::drawn(
            crate::cli::pane::tests::LOGIN,
        ))
        .await;
        live.set("status", "waiting");
        live.set("waiting", "dialog open");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the turn runs again", || {
            live.typed() == pasted("Fix the login page.") + &pasted(RETRY_PROMPT)
        })
        .await;
        assert_eq!(live.starts(), 2, "restarted");
        assert!(live.reports().is_empty());
        live.w.end_turn("c1", "completed", json!({}), false).await;
        assert_eq!(
            live.reports(),
            [("t1".to_string(), "completed".to_string())]
        );
    }

    // Prevents: a turn stopped while it waits to run again ending failed,
    // or only after the Stop's grace (Claude Code already ended it).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_stopped_while_it_waits_to_run_again_ends_cancelled() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        live.set("status", "busy");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        let stopped = std::time::Instant::now();
        assert_eq!(
            live.w
                .on_cancel(json!({ "session_id": "c1", "turn_id": "t1" }))
                .await,
            json!({ "cancelling": true })
        );
        eventually("the turn ends", || !live.reports().is_empty()).await;
        assert!(stopped.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(
            live.reports(),
            [("t1".to_string(), "cancelled".to_string())]
        );
        assert_eq!(live.starts(), 1);
        assert!(!live.typed().contains(RETRY_PROMPT));
    }

    // Prevents: the wait for an idle Claude Code after a sign-in error
    // lasting as long as one `claude agents` may (20 s) instead of its own
    // 10 (1 in tests): a daemon that does not answer in time holds the
    // restart, and the turn fails, to be retried, saying the daemon did not
    // answer (not that Claude Code is at work).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_daemon_that_does_not_answer_in_time_holds_the_restart() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        live.set("slow", "");
        let ended = std::time::Instant::now();
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert!(
            ended.elapsed() < std::time::Duration::from_secs(5),
            "{:?}",
            ended.elapsed()
        );
        // Not said to be at work: the daemon said nothing.
        assert_held(&live, restart_unseen("Work"));
    }

    // Prevents: a Stop that comes after the turn's end decided to restart
    // Claude Code, but before the restart, ignored: Claude Code stopped and
    // started again for a turn no one waits on. The launch checks the turn
    // that asked for the restart right before it changes anything.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_stopped_just_before_claude_code_restarts_restarts_nothing() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        // The wait reads the session idle; the launch's own look at it is
        // held until the Stop.
        live.set("then_hold", "");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the launch looks at Claude Code", || live.exists("held")).await;
        assert_eq!(
            live.w
                .on_cancel(json!({ "session_id": "c1", "turn_id": "t1" }))
                .await,
            json!({ "cancelling": true })
        );
        live.set("go", "");
        eventually("the turn ends", || !live.reports().is_empty()).await;
        assert_eq!(
            live.reports(),
            [("t1".to_string(), "cancelled".to_string())]
        );
        assert_eq!(live.starts(), 1, "nothing restarted");
        assert!(!live.typed().contains(RETRY_PROMPT));
        let notices = crate::cli::worker::tests_support::notices(&live.w);
        assert!(
            !notices.contains(&running_again("Work", false)),
            "{notices:?}"
        );
    }

    // Prevents: a Claude Code that went back to work after its sign-in's
    // dialog (answered in its terminal) cut by the restart, on the strength
    // of the dialog its daemon listed while the turn's end waited: the
    // launch's own look decides, and one at work is never stopped.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_claude_code_at_work_again_after_its_dialog_is_not_restarted() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        // Listed waiting on the dialog once, then at work.
        live.set("waiting", "login");
        live.set("then_status", "busy");
        live.set("then_waiting", "");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert_eq!(live.reports(), [("t1".to_string(), "failed".to_string())]);
        let failed = live.report("t1");
        assert_eq!(failed["reason"], restart_held("Work"));
        assert_eq!(failed["failure"]["retryable"], true);
        assert_eq!(live.starts(), 1, "never cut");
        assert_eq!(live.typed(), pasted("Fix the login page."));
    }

    // Prevents: a Claude Code still ending the refused turn as the launch
    // looks (listed idle by the wait, at work a moment later, idle again)
    // taken for one at work on that one listing: the turn failed when a
    // look a moment later would have restarted it. The launch looks again
    // while the wait lasts.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_claude_code_at_work_for_a_moment_as_the_launch_looks_still_restarts() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        // Idle for the wait, at work for the launch's first look, then idle.
        live.set("then_status", "busy");
        live.set("then2_status", "idle");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the turn runs again", || {
            live.typed() == pasted("Fix the login page.") + &pasted(RETRY_PROMPT)
        })
        .await;
        assert_eq!(live.starts(), 2, "restarted");
        assert!(live.reports().is_empty());
        live.w.end_turn("c1", "completed", json!({}), false).await;
        assert_eq!(
            live.reports(),
            [("t1".to_string(), "completed".to_string())]
        );
    }

    // Prevents: a conversation on the global account restarted on the
    // account a switch made global after its turn's end asked tmux, under
    // a notice naming the old one, or on one with no sign-in: the launch
    // asks again, names the account it restarts on, and when that one has
    // no sign-in restarts nothing and fails saying where to sign it in.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_switch_before_the_restart_is_what_the_restart_runs_on() {
        for (signed_in, restarts) in [(vec!["personal", "work"], true), (vec!["work"], false)] {
            let listing = listing_of(Some("work"), &["personal", "work"]);
            let during = During::default();
            let live = Live::with(listing.clone(), during.clone());
            live.refused("Fix the login page.").await;
            // Personal made global once the turn's end asked.
            *during.lock().unwrap() = Some(Box::new(move || {
                *listing.lock().unwrap() = Some((Some("personal"), signed_in));
            }));
            live.w.end_turn("c1", "completed", json!({}), false).await;
            let notices = || crate::cli::worker::tests_support::notices(&live.w);
            if restarts {
                eventually("the turn runs again", || {
                    live.typed() == pasted("Fix the login page.") + &pasted(RETRY_PROMPT)
                })
                .await;
                assert_eq!(live.starts(), 2);
                assert!(
                    notices().contains(&running_again("Personal", false)),
                    "{:?}",
                    notices()
                );
                live.w.end_turn("c1", "completed", json!({}), false).await;
                assert_eq!(
                    live.reports(),
                    [("t1".to_string(), "completed".to_string())]
                );
            } else {
                eventually("the turn fails", || !live.reports().is_empty()).await;
                assert_eq!(live.reports(), [("t1".to_string(), "failed".to_string())]);
                let failed = live.report("t1");
                assert_eq!(failed["reason"], global_signed_out(Some("Personal")));
                assert_eq!(failed["failure"]["retryable"], true);
                assert_eq!(live.starts(), 1, "nothing restarted");
                assert!(!live.typed().contains(RETRY_PROMPT));
            }
            assert!(
                !notices().contains(&running_again("Work", false)),
                "{:?}",
                notices()
            );
            assert!(!sends_into_a_session(&everything_written(&live.w)));
        }
    }

    // Prevents: a conversation with no account at all (one that follows
    // the global account) restarted on the account its turn's end found,
    // under a notice naming it, when a switch came before the restart: the
    // launch asks tmux again for it too.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_conversation_with_no_account_restarts_on_the_global_account_of_the_restart() {
        let listing = listing_of(Some("work"), &["personal", "work"]);
        let during = During::default();
        let live = Live::with(listing.clone(), during.clone());
        let mut turn = live.turn("c1", "t1", "Fix the login page.");
        turn.as_object_mut().unwrap().remove("account");
        live.refused_on(turn, "Fix the login page.").await;
        assert!(live.w.with("c1", |s| s.account.is_none()).unwrap());
        // Personal made global once the turn's end asked.
        *during.lock().unwrap() = Some(Box::new(move || {
            *listing.lock().unwrap() = Some((Some("personal"), vec!["personal", "work"]));
        }));
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the turn runs again", || {
            live.typed() == pasted("Fix the login page.") + &pasted(RETRY_PROMPT)
        })
        .await;
        assert_eq!(
            live.asked_tmux(),
            2,
            "asked at the turn's end and at the restart"
        );
        let notices = crate::cli::worker::tests_support::notices(&live.w);
        assert!(
            notices.contains(&running_again("Personal", false)),
            "{notices:?}"
        );
        assert!(
            !notices.contains(&running_again("Work", false)),
            "{notices:?}"
        );
    }

    // Prevents: a restart on the global account's sign-in failing the turn
    // ("could not check", to be retried) because tmux did not answer the
    // launch's question once in time: it is asked once more.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tmux_slow_once_as_the_restart_asks_is_asked_again() {
        let listing = listing_of(Some("work"), &["personal", "work"]);
        let during = During::default();
        let live = Live::with(listing, during.clone());
        live.refused("Fix the login page.").await;
        // The launch's question (after the turn's end's) answers late.
        let tmux = live.tmux.clone();
        *during.lock().unwrap() = Some(Box::new(move || {
            tmux.pause_next(tokio::time::sleep(SIGNED_IN_CHECK * 2));
        }));
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the turn runs again", || {
            live.typed() == pasted("Fix the login page.") + &pasted(RETRY_PROMPT)
        })
        .await;
        assert_eq!(live.asked_tmux(), 3, "the late question asked once more");
        assert_eq!(live.starts(), 2, "restarted");
        assert!(live.reports().is_empty());
        live.w.end_turn("c1", "completed", json!({}), false).await;
        assert_eq!(
            live.reports(),
            [("t1".to_string(), "completed".to_string())]
        );
    }

    // Prevents: a turn stopped while its launch asked tmux about the global
    // account's sign-in (a restart that then has none) ending failed, with
    // words about the sign-in, instead of cancelled as a Stop ends it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_stopped_while_the_restart_asks_tmux_ends_cancelled() {
        let listing = listing_of(Some("work"), &["personal", "work"]);
        let during = During::default();
        let live = Live::with(listing.clone(), during.clone());
        live.refused("Fix the login page.").await;
        // Once the turn's end asked: the global account signed out, and the
        // launch's questions held until the Stop.
        let (open, gate) = tokio::sync::watch::channel(false);
        let tmux = live.tmux.clone();
        *during.lock().unwrap() = Some(Box::new(move || {
            *listing.lock().unwrap() = Some((Some("work"), vec![]));
            for _ in 0..2 {
                let mut gate = gate.clone();
                tmux.pause_next(async move {
                    let _ = gate.wait_for(|open| *open).await;
                });
            }
        }));
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the launch asks tmux", || live.asked_tmux() == 2).await;
        assert_eq!(
            live.w
                .on_cancel(json!({ "session_id": "c1", "turn_id": "t1" }))
                .await,
            json!({ "cancelling": true })
        );
        open.send(true).unwrap();
        eventually("the turn ends", || !live.reports().is_empty()).await;
        assert_eq!(
            live.reports(),
            [("t1".to_string(), "cancelled".to_string())]
        );
        assert_eq!(live.report("t1").get("reason"), None);
        assert_eq!(live.starts(), 1, "nothing restarted");
        assert!(!live.typed().contains(RETRY_PROMPT));
    }

    /// Asserts the turn `t1` of `live` ended failed, held, saying `reason`:
    /// Claude Code never restarted, nothing typed after the person's
    /// message.
    fn assert_held(live: &Live, reason: String) {
        assert_eq!(live.reports(), [("t1".to_string(), "failed".to_string())]);
        let failed = live.report("t1");
        assert_eq!(failed["reason"], reason);
        for never in ["/login", "claude ", "CLAUDE_CONFIG_DIR"] {
            assert!(!reason.contains(never), "{reason}");
        }
        assert_eq!(failed["failure"]["retryable"], true);
        assert_eq!(live.starts(), 1, "never restarted");
        assert_eq!(live.typed(), pasted("Fix the login page."));
    }

    // Prevents: a Claude Code that waits on a person's permission decision
    // (work in its terminal reached a permission prompt) stopped by the
    // restart after a sign-in error, as if it waited on its sign-in: its
    // terminal shows the permission prompt (as Claude Code 2.1.348 draws
    // it), even with a row that says idle, or its daemon's row says so
    // ("permission prompt", as 2.1.348 lists one), and it is held as one at
    // work.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_claude_code_waiting_on_a_permission_prompt_is_not_restarted() {
        use crate::cli::pane::tests::{PERMISSION, REFUSED_401};
        // Its footer taken by a hint, as Claude Code shows one for a while.
        let hint = PERMISSION.replace("tab to amend · esc to cancel", "ctrl+d again to cancel");
        for (screen, status, waiting) in [
            (PERMISSION, "waiting", "dialog open"),
            (PERMISSION, "idle", ""),
            (hint.as_str(), "idle", ""),
            (REFUSED_401, "waiting", "permission prompt"),
        ] {
            let live = Live::new();
            live.refused("Fix the login page.").await;
            live.draw(&crate::cli::pane::tests::drawn(screen)).await;
            live.set("status", status);
            live.set("waiting", waiting);
            // The daemon stops answering after two listings: what they said
            // (at work) is what the turn's end says.
            live.set("then2_slow", "");
            live.w.end_turn("c1", "completed", json!({}), false).await;
            eventually("the turn fails", || !live.reports().is_empty()).await;
            assert_held(&live, restart_held("Work"));
        }
    }

    // Prevents: a Claude Code that refused its sign-in not restarted, as
    // Claude Code 2.1.348 leaves one (captured live): idle, its prompt
    // under its error line; and, were its daemon to list it waiting, the
    // same screen is one that waits on its sign-in.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_claude_code_that_refused_its_sign_in_as_captured_restarts() {
        for (status, waiting) in [("idle", ""), ("waiting", "dialog open")] {
            let live = Live::new();
            live.refused("Fix the login page.").await;
            live.draw(&crate::cli::pane::tests::drawn(
                crate::cli::pane::tests::REFUSED_NOT_LOGGED_IN,
            ))
            .await;
            live.set("status", status);
            live.set("waiting", waiting);
            live.w.end_turn("c1", "completed", json!({}), false).await;
            eventually("the turn runs again", || {
                live.typed() == pasted("Fix the login page.") + &pasted(RETRY_PROMPT)
            })
            .await;
            assert_eq!(live.starts(), 2, "restarted ({status}, {waiting:?})");
            assert!(live.reports().is_empty());
        }
    }

    // Prevents: a restart after a sign-in error held at the end of its wait
    // when Claude Code is gone (no terminal client, its daemon lists no
    // session), as if the daemon had not answered: it starts again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_claude_code_that_is_gone_is_started_again() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        live.w.set_pane("c1", None);
        live.set("stopped", "");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        // (Waiting for it to show idle, it would be held at the wait's end.)
        eventually("the turn runs again", || {
            live.typed() == pasted("Fix the login page.") + &pasted(RETRY_PROMPT)
        })
        .await;
        assert_eq!(live.starts(), 2, "started again");
        assert!(live.reports().is_empty());
    }

    // Prevents: a restart after a sign-in error whose `claude stop` failed
    // (the session still listed) said to be held by a Claude Code at work.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_claude_code_that_cannot_be_stopped_for_its_restart_says_so() {
        // Its daemon lists it still, or stops answering after the failed
        // stop: asked within what is left of the wait, under the launch's
        // lock, not for minutes (PR #2313 review).
        for slow in [false, true] {
            let live = Live::new();
            live.refused("Fix the login page.").await;
            live.set("fail_stop", "");
            if slow {
                live.set("slow_after_stop", "");
            }
            let ended = std::time::Instant::now();
            live.w.end_turn("c1", "completed", json!({}), false).await;
            eventually("the turn fails", || !live.reports().is_empty()).await;
            // Within the wait, with a margin for a loaded machine.
            assert!(
                ended.elapsed() < std::time::Duration::from_millis(SIGN_IN_IDLE_MS + 5_000),
                "slow {slow}: {:?}",
                ended.elapsed()
            );
            assert_held(&live, restart_unstopped("Work"));
        }
    }

    // Prevents: a Claude Code its daemon does not list (no row, its
    // terminal still attached) taken for an idle one and stopped by the
    // restart after a sign-in error: nothing says it is idle.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_claude_code_its_daemon_does_not_list_is_not_restarted() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        live.set("unlisted", "");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert_held(&live, restart_unseen("Work"));
    }

    // Prevents: a look at Claude Code that answers past the wait after a
    // sign-in error (a listing given more time than was left, as a floor
    // under its time did) restarting it after the wait ended: past it,
    // nothing restarts.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_look_that_answers_past_the_wait_restarts_nothing() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        // Idle at once for the turn's end; the launch's own look is held
        // past the wait, then answers idle.
        live.set("then_hold", "");
        let ended = std::time::Instant::now();
        live.w.end_turn("c1", "completed", json!({}), false).await;
        let wait = std::time::Duration::from_millis(SIGN_IN_IDLE_MS + 150);
        tokio::time::sleep(wait.saturating_sub(ended.elapsed())).await;
        live.set("go", "");
        eventually("the turn fails", || !live.reports().is_empty()).await;
        // (On a loaded machine the turn's end may not get its answer within
        // the wait either: no look answered in time all the same.)
        assert_held(&live, restart_unseen("Work"));
    }

    // Prevents: a Claude Code seen at work during the wait after a sign-in
    // error said to be unseen because the daemon's last listing did not
    // answer in time: no answer leaves what the last one said.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_claude_code_seen_at_work_then_unanswered_is_held_as_at_work() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        live.set("status", "busy");
        live.set("then2_slow", "");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert_held(&live, restart_held("Work"));
    }

    // Prevents: the restart after a sign-in error, once the terminal's
    // client is gone, asking the daemon whether the session runs for as
    // long as one listing may take (20 s), then failing as a start that
    // failed: it asks within the wait, and is held past it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_daemon_slow_once_the_terminal_is_gone_holds_the_restart() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        // The wait reads the session idle; every listing after it stalls.
        live.set("then_slow", "");
        live.w.set_pane("c1", None);
        let ended = std::time::Instant::now();
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert!(
            ended.elapsed() < std::time::Duration::from_secs(5),
            "{:?}",
            ended.elapsed()
        );
        assert_held(&live, restart_unseen("Work"));
    }

    // Prevents: a Stop while Claude Code stops for the restart after a
    // sign-in error still starting it again ("the turn goes on"): nothing
    // starts, the turn ends cancelled, and the next turn starts Claude Code
    // as any.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_stopped_while_claude_code_stops_for_its_restart_starts_nothing() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        live.set("hold_stop", "");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("Claude Code stops", || live.exists("stopping")).await;
        assert_eq!(
            live.w
                .on_cancel(json!({ "session_id": "c1", "turn_id": "t1" }))
                .await,
            json!({ "cancelling": true })
        );
        live.set("go_stop", "");
        eventually("the turn ends", || !live.reports().is_empty()).await;
        assert_eq!(
            live.reports(),
            [("t1".to_string(), "cancelled".to_string())]
        );
        assert_eq!(live.starts(), 1, "nothing started");
        let notices = crate::cli::worker::tests_support::notices(&live.w);
        assert!(
            !notices.contains(&running_again("Work", false)),
            "{notices:?}"
        );
        // The next turn starts it again (its daemon no longer runs it), and
        // its message is typed.
        assert!(live.exists("stopped"));
        assert_eq!(
            live.w.on_turn(live.turn("c1", "t2", "Ship it.")).await,
            json!({ "accepted": true })
        );
        eventually("the next message is typed", || {
            live.typed().ends_with(&pasted("Ship it."))
        })
        .await;
        assert_eq!(live.starts(), 2);
    }

    // Prevents: a usage limit the proxy saw while the restart after a
    // sign-in error asked tmux about the account lost: overwritten by the
    // account's signed-out words, or ignored by a restart. The turn ends on
    // the limit, and nothing restarts.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_limit_seen_while_the_restart_asks_tmux_ends_the_turn_on_it() {
        for signed_in in [vec!["personal", "work"], vec!["personal"]] {
            let listing = listing_of(Some("work"), &["personal", "work"]);
            let during = During::default();
            let live = Live::with(listing.clone(), during.clone());
            live.refused("Fix the login page.").await;
            // Once the turn's end asked: as the restart asks, the proxy
            // records a limit (and Work may be signed out by then).
            let (again, me) = (during.clone(), Arc::downgrade(&live.w));
            *during.lock().unwrap() = Some(Box::new(move || {
                *listing.lock().unwrap() = Some((Some("work"), signed_in));
                *again.lock().unwrap() = Some(Box::new(move || {
                    let limit = Failure::Limit {
                        account: Some("work".into()),
                        folder: None,
                        window: Some("five_hour"),
                        resets_at_ms: None,
                    };
                    me.upgrade().unwrap().with("c1", |s| {
                        if s.failure.as_ref().is_none_or(|old| old.yields_to(&limit)) {
                            s.failure = Some(limit);
                        }
                    });
                }));
            }));
            live.w.end_turn("c1", "completed", json!({}), false).await;
            eventually("the turn fails", || !live.reports().is_empty()).await;
            assert_eq!(live.reports(), [("t1".to_string(), "failed".to_string())]);
            let failed = live.report("t1");
            assert_eq!(failed["failure"]["code"], USAGE_LIMIT_CODE);
            assert_eq!(failed["failure"]["details"]["account"], "work");
            assert_eq!(live.asked_tmux(), 2);
            assert_eq!(live.starts(), 1, "nothing restarted");
            assert!(!live.typed().contains(RETRY_PROMPT));
        }
    }

    // Prevents: a Stop while the account a turn is pinned to is asked of
    // tmux ending the turn failed (on that account's failure) rather than
    // cancelled: its launch ends it cancelled at once (`run_turn`), well
    // before the Stop's grace (8 s) would.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_stopped_while_its_account_folder_is_asked_ends_cancelled() {
        // tmux fails, or answers (Claude Code must not start then either).
        for fails in [true, false] {
            stopped_while_its_account_folder_is_asked(fails).await;
        }
    }

    async fn stopped_while_its_account_folder_is_asked(fails: bool) {
        let listing = listing_of(Some("work"), &["personal", "work"]);
        let live = Live::with(listing.clone(), During::default());
        live.w
            .stream_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        // Its answer about the turn's folder is held until the Stop.
        if fails {
            *listing.lock().unwrap() = None;
        }
        let (open, mut gate) = tokio::sync::watch::channel(false);
        live.tmux.pause_next(async move {
            let _ = gate.wait_for(|open| *open).await;
        });
        let asked = live.asked_tmux();
        assert_eq!(
            live.w
                .on_turn(pinned_turn(&live, "t1", "Fix the login page."))
                .await,
            json!({ "accepted": true })
        );
        eventually("the turn asks for its folder", || {
            live.asked_tmux() == asked + 1
        })
        .await;
        assert_eq!(
            live.w
                .on_cancel(json!({ "session_id": "c1", "turn_id": "t1" }))
                .await,
            json!({ "cancelling": true })
        );
        // Ended while tmux has not answered yet.
        let stopped = std::time::Instant::now();
        eventually("the turn ends", || !live.reports().is_empty()).await;
        assert!(
            stopped.elapsed() < std::time::Duration::from_secs(3),
            "tmux fails {fails}: not ended at once, only (8 s on) by the Stop's grace: {:?}",
            stopped.elapsed()
        );
        open.send(true).unwrap();
        assert_eq!(
            live.reports(),
            [("t1".to_string(), "cancelled".to_string())]
        );
        assert_eq!(live.report("t1").get("failure"), None);
        assert_eq!(live.starts(), 0, "tmux fails {fails}: nothing started");
    }

    // Prevents: an ordinary turn stopped while the start after a trust card
    // asks tmux for its account's folder ending only after the Stop's grace
    // (8 s), where a failed start ended it at once: it ends cancelled at
    // once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_stopped_while_the_trusted_start_asks_for_its_folder_ends_cancelled() {
        // tmux fails, or answers (Claude Code must not start then either).
        for fails in [true, false] {
            stopped_while_the_trusted_start_asks(fails).await;
        }
    }

    async fn stopped_while_the_trusted_start_asks(fails: bool) {
        let listing = listing_of(Some("work"), &["personal", "work"]);
        let live = Live::with(listing.clone(), During::default());
        live.w
            .stream_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let mut sess = crate::cli::sess::Sess::new("c1", &live.root.join("work").to_string_lossy());
        sess.account = SessAccount::from_turn(&pinned_turn(&live, "t1", "Fix it."));
        sess.turn = Some(crate::cli::sess::Turn::new(
            "t1",
            crate::cli::util::now_ms(),
        ));
        live.w.world().sessions.insert("c1".into(), sess);
        let starting = {
            let w = live.w.clone();
            tokio::spawn(async move {
                w.trust_then_start("c1", "t1", &crate::cli::sess::Want::default())
                    .await
            })
        };
        let opened = || {
            crate::cli::worker::tests_support::calls(&live.w)
                .into_iter()
                .find(|(f, _)| f == "harness::ask::open")
                .map(|(_, p)| p)
        };
        eventually("the trust card opens", || opened().is_some()).await;
        let question = opened().unwrap()["question_id"]
            .as_str()
            .unwrap()
            .to_string();
        // The answer's turn; tmux fails, and its answer about the turn's
        // folder is held until the Stop.
        live.w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new(
                "t2",
                crate::cli::util::now_ms(),
            ));
        });
        if fails {
            *listing.lock().unwrap() = None;
        }
        let (open, mut gate) = tokio::sync::watch::channel(false);
        live.tmux.pause_next(async move {
            let _ = gate.wait_for(|open| *open).await;
        });
        let asked = live.asked_tmux();
        assert_eq!(
            live.w
                .on_answer(json!({
                    "session_id": "c1", "question_id": question,
                    "answers": [{ "header": "Folder", "choice": crate::cli::ask::TRUST }],
                    "dismissed": false,
                }))
                .await,
            json!({ "delivered": true })
        );
        eventually("the start asks for its folder", || {
            live.asked_tmux() == asked + 1
        })
        .await;
        assert_eq!(
            live.w
                .on_cancel(json!({ "session_id": "c1", "turn_id": "t2" }))
                .await,
            json!({ "cancelling": true })
        );
        // Ended while tmux has not answered yet.
        let stopped = std::time::Instant::now();
        eventually("the turn ends", || {
            live.reports()
                .contains(&("t2".to_string(), "cancelled".to_string()))
        })
        .await;
        assert!(
            stopped.elapsed() < std::time::Duration::from_secs(3),
            "tmux fails {fails}: not ended at once, only (8 s on) by the Stop's grace: {:?}",
            stopped.elapsed()
        );
        open.send(true).unwrap();
        assert_eq!(starting.await.unwrap(), None);
        assert!(
            live.reports()
                .contains(&("t2".to_string(), "cancelled".to_string())),
            "{:?}",
            live.reports()
        );
        assert_eq!(live.report("t2").get("failure"), None);
        assert_eq!(live.starts(), 0);
    }

    // Prevents: a Claude Code its daemon lists idle restarted on its
    // sign-in while its terminal, attached anew, shows nothing (a
    // permission dialog may be there, still to be drawn), or cannot be
    // read, as if it sat at its prompt: the restart looks again within its
    // wait and holds, saying its terminal showed nothing (not that Claude
    // Code is at work). One whose client, attached anew, shows its prompt
    // restarts (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_idle_claude_code_restarts_only_once_its_terminal_shows_its_prompt() {
        for blank in [true, false] {
            let live = Live::new();
            live.refused("Fix the login page.").await;
            live.w.set_pane("c1", None);
            if blank {
                live.set("blank", "");
            } else {
                // Drawn before the wait starts: a loaded machine's slow
                // first draw does not eat the test's one second.
                live.w.attach("c1", "fake1234").await.unwrap();
                eventually("the new client shows the prompt", || {
                    live.w
                        .pane("c1")
                        .is_some_and(|pane| pane.screen().contains("? for shortcuts"))
                })
                .await;
            }
            live.w.end_turn("c1", "completed", json!({}), false).await;
            if blank {
                eventually("the turn fails", || !live.reports().is_empty()).await;
                assert_held(&live, restart_unread("Work"));
                continue;
            }
            eventually("the turn runs again", || {
                live.typed() == pasted("Fix the login page.") + &pasted(RETRY_PROMPT)
            })
            .await;
            assert_eq!(live.starts(), 2, "started again");
            assert!(live.reports().is_empty());
        }
    }

    // Prevents: a restart after a sign-in error whose `claude stop` does
    // not end holding the launch's lock for its 30 seconds, past the wait,
    // then moving or starting Claude Code: the stop is given up at the
    // wait's end (the session may stop later, or not), and the turn holds
    // as on a session that could not be stopped (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_restart_whose_stop_outlasts_the_wait_holds_it() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        live.set("hold_stop", "");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("Claude Code stops for the restart", || {
            live.exists("stopping")
        })
        .await;
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert!(!live.exists("go_stop"), "claude stop never ended");
        assert_held(&live, restart_unstopped("Work"));
        let launching = live.w.with("c1", |s| s.launching.clone()).unwrap();
        eventually("the launch lets go", || launching.try_lock().is_ok()).await;
        live.set("go_stop", "");
    }

    // Prevents: a restart after a sign-in error with no session to stop
    // (none known, as after a start that refused the sign-in) starting
    // Claude Code past its wait, once another launch of the conversation
    // (or tmux) let it go: what it decided on is old by then, and nothing
    // starts (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_restart_that_gets_to_its_start_past_the_wait_starts_nothing() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        // No session known to stop (as after a start that refused the
        // sign-in): nothing is asked of its daemon, nothing holds it.
        live.w.set_pane("c1", None);
        live.w.with("c1", |s| s.bg = None);
        // Another launch of the conversation holds it past the wait.
        let launching = live.w.with("c1", |s| s.launching.clone()).unwrap();
        let other = launching.lock().await;
        let ended = std::time::Instant::now();
        live.w.end_turn("c1", "completed", json!({}), false).await;
        let wait = std::time::Duration::from_millis(SIGN_IN_IDLE_MS + 150);
        tokio::time::sleep(wait.saturating_sub(ended.elapsed())).await;
        drop(other);
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert_held(&live, restart_late("Work"));
        assert_eq!(live.asked_tmux(), 1, "tmux not asked past the wait");
    }

    // Prevents: a Stop while Claude Code stops for the restart after a
    // sign-in error ending the turn only once the Stop's grace (8 s) ran
    // out, and the restart starting Claude Code after it: the turn ends
    // cancelled at once, the stop still pending, and nothing starts (PR
    // #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_while_claude_code_stops_for_the_restart_ends_the_turn_at_once() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        live.set("hold_stop", "");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("Claude Code stops for the restart", || {
            live.exists("stopping")
        })
        .await;
        assert_eq!(
            live.w
                .on_cancel(json!({ "session_id": "c1", "turn_id": "t1" }))
                .await,
            json!({ "cancelling": true })
        );
        let stopped = std::time::Instant::now();
        eventually("the turn ends", || !live.reports().is_empty()).await;
        assert!(
            stopped.elapsed() < std::time::Duration::from_secs(3),
            "ended by the Stop's grace (8 s), not at once: {:?}",
            stopped.elapsed()
        );
        assert!(
            !live.exists("go_stop") && !live.exists("stopped"),
            "the stop still pending"
        );
        assert_eq!(
            live.reports(),
            [("t1".to_string(), "cancelled".to_string())]
        );
        live.set("go_stop", "");
        let launching = live.w.with("c1", |s| s.launching.clone()).unwrap();
        eventually("the launch ends", || launching.try_lock().is_ok()).await;
        assert!(live.exists("stopped"));
        assert_eq!(live.starts(), 1, "nothing started after");
        assert_eq!(live.typed(), pasted("Fix the login page."));
        assert_eq!(live.report("t1").get("failure"), None);
    }

    // Prevents: a Stop while the restart after a sign-in error moves the
    // conversation to its account's folder (the old daemon asked, the
    // transcript copied, the session forgotten) still starting Claude
    // Code: the last check comes right before the start (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_while_the_restart_moves_the_conversation_starts_nothing() {
        let listing = listing_of(Some("personal"), &["personal", "work"]);
        let live = Live::with(listing.clone(), During::default());
        live.w
            .stream_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        live.refused_on(
            pinned_turn(&live, "t1", "Fix the login page."),
            "Fix the login page.",
        )
        .await;
        // Work made global: the restart moves the conversation from the
        // slot to Personal's folder.
        assert_eq!(live.w.with("c1", |s| s.config_dir.clone()).unwrap(), None);
        *listing.lock().unwrap() = Some((Some("work"), vec!["personal", "work"]));
        live.set("hold_stop", "");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("Claude Code stops for the restart", || {
            live.exists("stopping")
        })
        .await;
        // The move's first step, the old folder's daemon asked, is held.
        live.set("hold", "");
        live.set("go_stop", "");
        eventually("the restart moves the conversation", || live.exists("held")).await;
        assert_eq!(
            live.w
                .on_cancel(json!({ "session_id": "c1", "turn_id": "t1" }))
                .await,
            json!({ "cancelling": true })
        );
        // Ended while the move still waits, not after the Stop's grace.
        let stopped = std::time::Instant::now();
        eventually("the turn ends", || !live.reports().is_empty()).await;
        assert!(
            stopped.elapsed() < std::time::Duration::from_secs(3),
            "ended by the Stop's grace (8 s), not at once: {:?}",
            stopped.elapsed()
        );
        assert!(!live.exists("go"), "the move still waits");
        assert_eq!(
            live.reports(),
            [("t1".to_string(), "cancelled".to_string())]
        );
        // The daemon's answer comes; nothing moves or starts after it.
        live.set("go", "");
        let launching = live.w.with("c1", |s| s.launching.clone()).unwrap();
        eventually("the launch ends", || launching.try_lock().is_ok()).await;
        assert_eq!(live.report("t1").get("failure"), None);
        assert_eq!(live.w.with("c1", |s| s.config_dir.clone()).unwrap(), None);
        assert_eq!(live.starts(), 1, "nothing started after the move");
        assert_eq!(live.typed(), pasted("Fix the login page."));
    }

    // Prevents: a pinned account found global when the restart after a
    // sign-in error was decided, restarting Claude Code in the slot after
    // another account became global (the slot's sign-in is the other
    // account's then) under the pinned account's name: tmux is asked again
    // right before the start, and the restart holds (PR #2313 review).
    // With a move to the slot, it is asked before the conversation moves,
    // which stays where it ran.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pinned_account_no_longer_global_when_claude_code_restarts_in_the_slot_holds_it() {
        for moving in [false, true] {
            no_longer_global_in_the_slot(moving).await;
        }
    }

    async fn no_longer_global_in_the_slot(moving: bool) {
        // Global from the start (Claude Code ran in the slot), or made
        // global after the turn ran in Personal's folder (it moves).
        let global = if moving { "work" } else { "personal" };
        let listing = listing_of(Some(global), &["personal", "work"]);
        let live = Live::with(listing.clone(), During::default());
        live.w
            .stream_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        live.refused_on(
            pinned_turn(&live, "t1", "Fix the login page."),
            "Fix the login page.",
        )
        .await;
        let ran_in = live.w.with("c1", |s| s.config_dir.clone()).unwrap();
        assert_eq!(ran_in.is_some(), moving);
        *listing.lock().unwrap() = Some((Some("personal"), vec!["personal", "work"]));
        live.set("hold_stop", "");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("Claude Code stops for the restart", || {
            live.exists("stopping")
        })
        .await;
        // Work made global while Claude Code stops.
        *listing.lock().unwrap() = Some((Some("work"), vec!["personal", "work"]));
        live.set("go_stop", "");
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert_held(&live, restart_relocated("Personal"));
        assert_eq!(
            live.w.with("c1", |s| s.config_dir.clone()).unwrap(),
            ran_in,
            "moving {moving}: the conversation stays where it ran"
        );
    }

    // Prevents: a restart after a sign-in error moving a pinned account's
    // conversation to where the account's sign-in went during the restart
    // (its turn's end found it in one place, the launch in another): into
    // the slot as the account became global, or out of it into the
    // account's folder as another account became global, where tmux may
    // switch again before Claude Code reads it. Both hold before anything
    // changes: Claude Code is not stopped, and the conversation stays
    // where it ran (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pinned_account_that_changes_place_during_its_restart_holds_before_anything_changes()
    {
        for into_slot in [true, false] {
            changes_place_during_its_restart(into_slot).await;
        }
    }

    async fn changes_place_during_its_restart(into_slot: bool) {
        // Personal in its folder (Work global), or global (in the slot).
        let first = if into_slot { "work" } else { "personal" };
        let listing = listing_of(Some(first), &["personal", "work"]);
        let live = Live::with(listing.clone(), During::default());
        live.w
            .stream_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        live.refused_on(
            pinned_turn(&live, "t1", "Fix the login page."),
            "Fix the login page.",
        )
        .await;
        let ran_in = live.w.with("c1", |s| s.config_dir.clone()).unwrap();
        assert_eq!(
            ran_in.is_some(),
            into_slot,
            "ran where Personal's sign-in was"
        );
        // The turn's end finds Personal there; the other place is
        // Personal's while the restart looks at Claude Code.
        live.set("hold", "");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the restart looks at Claude Code", || live.exists("held")).await;
        let then = if into_slot { "personal" } else { "work" };
        *listing.lock().unwrap() = Some((Some(then), vec!["personal", "work"]));
        live.set("go", "");
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert_held(&live, restart_relocated("Personal"));
        assert_eq!(
            live.w.with("c1", |s| s.config_dir.clone()).unwrap(),
            ran_in,
            "into the slot {into_slot}: the conversation stays where it ran"
        );
        assert!(!live.exists("stopped"), "Claude Code was not stopped");
    }

    // Prevents: a pinned account found in its own folder when the restart
    // after a sign-in error was decided, restarting Claude Code in that
    // folder after the account became the global one (its sign-in left
    // the folder for the slot): tmux is asked again before the
    // conversation moves there and right before the start, and the restart
    // holds with nothing moved (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pinned_account_made_global_before_claude_code_restarts_in_its_folder_holds_it() {
        for moving in [false, true] {
            made_global_before_it_restarts_in_its_folder(moving).await;
        }
    }

    async fn made_global_before_it_restarts_in_its_folder(moving: bool) {
        // In Personal's folder from the start; or in the slot while
        // Personal was global, and Work made global before the turn's end
        // (the conversation moves to Personal's folder).
        let first = if moving { "personal" } else { "work" };
        let listing = listing_of(Some(first), &["personal", "work"]);
        let live = Live::with(listing.clone(), During::default());
        live.w
            .stream_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        live.refused_on(
            pinned_turn(&live, "t1", "Fix the login page."),
            "Fix the login page.",
        )
        .await;
        let ran_in = live.w.with("c1", |s| s.config_dir.clone()).unwrap();
        assert_eq!(ran_in.is_none(), moving);
        *listing.lock().unwrap() = Some((Some("work"), vec!["personal", "work"]));
        live.set("hold_stop", "");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("Claude Code stops for the restart", || {
            live.exists("stopping")
        })
        .await;
        // Personal made global while Claude Code stops.
        *listing.lock().unwrap() = Some((Some("personal"), vec!["personal", "work"]));
        live.set("go_stop", "");
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert_held(&live, restart_relocated("Personal"));
        assert_eq!(
            live.w.with("c1", |s| s.config_dir.clone()).unwrap(),
            ran_in,
            "moving {moving}: the conversation stays where it ran"
        );
    }

    // Prevents: a restart after a sign-in error moving the conversation
    // once the old folder's daemon confirmed the session ended, though
    // something changed during that wait: a new message replaced the turn,
    // the proxy saw a limit for it, or the pinned account's sign-in left
    // the folder it moves to; or a new message or a limit came while tmux
    // said, right after, where the account's sign-in is. The account's
    // place, then the turn, are checked after both waits, right before the
    // move, and nothing moves (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn what_changes_while_the_daemon_confirms_the_end_moves_nothing() {
        for change in [
            "replaced",
            "limit",
            "relocated",
            "replaced while placed",
            "limit while placed",
        ] {
            changes_while_the_daemon_confirms_the_end(change).await;
        }
    }

    async fn changes_while_the_daemon_confirms_the_end(change: &str) {
        // Ran in Personal's folder; Personal made global before the turn's
        // end: the conversation moves into the slot.
        let listing = listing_of(Some("work"), &["personal", "work"]);
        let during = During::default();
        let live = Live::with(listing.clone(), during.clone());
        live.w
            .stream_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        live.refused_on(
            pinned_turn(&live, "t1", "Fix the login page."),
            "Fix the login page.",
        )
        .await;
        let ran_in = live.w.with("c1", |s| s.config_dir.clone()).unwrap();
        assert!(ran_in.is_some());
        *listing.lock().unwrap() = Some((Some("personal"), vec!["personal", "work"]));
        // The daemon's first listing once Claude Code stopped (the
        // confirmation that the session ended) waits.
        live.set("stopped_hold", "");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the daemon confirms the end", || live.exists("held")).await;
        let limit = || Failure::Limit {
            account: Some("personal".into()),
            folder: None,
            window: Some("five_hour"),
            resets_at_ms: None,
        };
        match change {
            // While tmux answers the question right before the move.
            "replaced while placed" | "limit while placed" => {
                let (w, replaced) = (live.w.clone(), change.starts_with("replaced"));
                *during.lock().unwrap() = Some(Box::new(move || {
                    w.with("c1", |s| {
                        if replaced {
                            s.turn = Some(crate::cli::sess::Turn::new(
                                "t2",
                                crate::cli::util::now_ms(),
                            ));
                        } else {
                            s.failure = Some(limit());
                        }
                    });
                }));
            }
            "replaced" => {
                live.w.with("c1", |s| {
                    s.turn = Some(crate::cli::sess::Turn::new(
                        "t2",
                        crate::cli::util::now_ms(),
                    ));
                });
            }
            "limit" => {
                live.w.with("c1", |s| s.failure = Some(limit()));
            }
            _ => {
                *listing.lock().unwrap() = Some((Some("work"), vec!["personal", "work"]));
            }
        }
        live.set("go", "");
        if change.starts_with("replaced") {
            let launching = live.w.with("c1", |s| s.launching.clone()).unwrap();
            eventually("the launch ends", || launching.try_lock().is_ok()).await;
            assert!(live.reports().is_empty(), "t2 runs on");
        } else {
            eventually("the turn fails", || !live.reports().is_empty()).await;
        }
        assert_eq!(
            live.w.with("c1", |s| s.config_dir.clone()).unwrap(),
            ran_in,
            "{change}: nothing moved"
        );
        assert_eq!(live.starts(), 1, "{change}: nothing started");
        match change {
            "limit" | "limit while placed" => {
                assert_eq!(live.reports(), [("t1".to_string(), "failed".to_string())]);
                assert_eq!(live.report("t1")["failure"]["code"], USAGE_LIMIT_CODE);
            }
            "relocated" => assert_held(&live, restart_relocated("Personal")),
            _ => {}
        }
    }

    // Prevents: a restart after a sign-in error whose launch asks tmux about
    // the account late in its wait (the launch lock came late, tmux is
    // slow) holding the lock through tmux's two attempts, past the wait:
    // the question is bounded by what is left of the wait (tmux not asked
    // once more after it), and the turn holds as late (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tmux_that_does_not_answer_within_the_restarts_wait_holds_it_late() {
        let listing = listing_of(Some("work"), &["personal", "work"]);
        let during = During::default();
        let live = Live::with(listing, during.clone());
        live.refused("Fix the login page.").await;
        // Once the turn's end asked: the launch's questions answer only
        // once the test is over.
        let (open, gate) = tokio::sync::watch::channel(false);
        let tmux = live.tmux.clone();
        *during.lock().unwrap() = Some(Box::new(move || {
            for _ in 0..2 {
                let mut gate = gate.clone();
                tmux.pause_next(async move {
                    let _ = gate.wait_for(|open| *open).await;
                });
            }
        }));
        // Another launch of the conversation holds it until less is left
        // of the wait than one question to tmux may take.
        let launching = live.w.with("c1", |s| s.launching.clone()).unwrap();
        let other = launching.lock().await;
        let ended = std::time::Instant::now();
        live.w.end_turn("c1", "completed", json!({}), false).await;
        let late =
            std::time::Duration::from_millis(SIGN_IN_IDLE_MS).saturating_sub(SIGNED_IN_CHECK / 2);
        tokio::time::sleep(late.saturating_sub(ended.elapsed())).await;
        drop(other);
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert_held(&live, restart_late("Work"));
        assert!(
            live.asked_tmux() <= 2,
            "tmux asked once more past the wait: {}",
            live.asked_tmux()
        );
        // The questions were given up (none may wait any more).
        let _ = open.send(true);
    }

    // Prevents: a Stop while the restart after a sign-in error asks Claude
    // Code's daemon (whether the session is idle yet, whether it runs, what
    // it does) ending the turn only once the daemon answers or the wait
    // ends: it ends cancelled at once, and nothing restarts (PR #2313
    // review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_while_the_restart_asks_the_daemon_ends_the_turn_at_once() {
        for asked in ["idle", "runs", "look"] {
            stopped_while_the_restart_asks_the_daemon(asked).await;
        }
    }

    async fn stopped_while_the_restart_asks_the_daemon(asked: &'static str) {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        // With no pane of its own, the launch asks the daemon whether the
        // session runs; with one, its first ask is its look.
        if asked == "runs" {
            live.w.set_pane("c1", None);
        }
        live.set("hold", "");
        // A wait far longer than the test: only the Stop ends it.
        let until = crate::cli::util::now_ms() + 60_000;
        let w = live.w.clone();
        let step = tokio::spawn(async move {
            if asked == "idle" {
                w.restart_way("c1", "t1", until).await.is_none()
            } else {
                let restart = crate::cli::turns::SignInRestart {
                    turn_id: "t1".into(),
                    label: "Work".into(),
                    until,
                    home: None,
                };
                matches!(
                    w.ensure_claude_for(
                        "c1",
                        &crate::cli::sess::Want::default(),
                        crate::cli::turns::Owner::Turn("t1"),
                        Some(&restart),
                    )
                    .await,
                    Err(crate::cli::turns::EnsureError::Stopped)
                )
            }
        });
        eventually("the daemon is asked", || live.exists("held")).await;
        live.w.with("c1", |s| {
            if let Some(turn) = s.turn.as_mut() {
                turn.stopping = true;
            }
        });
        let stopped = std::time::Instant::now();
        eventually("the turn ends", || !live.reports().is_empty()).await;
        assert!(
            stopped.elapsed() < std::time::Duration::from_secs(3),
            "{asked}: ended once the daemon answered, not at once: {:?}",
            stopped.elapsed()
        );
        assert!(!live.exists("go"), "{asked}: the daemon still waits");
        assert_eq!(
            live.reports(),
            [("t1".to_string(), "cancelled".to_string())]
        );
        live.set("go", "");
        assert!(
            step.await.unwrap(),
            "{asked}: the step says the turn stopped"
        );
        assert_eq!(live.starts(), 1, "{asked}: nothing restarted");
    }

    // Prevents: a pinned account whose folder is the one harness.config_dir
    // names (by another path to the same folder) restarted there after a
    // sign-in error, which the worker never does in that folder; a pinned
    // account in a folder of its own still restarts (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pinned_account_in_the_folder_harness_config_dir_names_is_not_restarted_there() {
        for same in [true, false] {
            let listing = listing_of(Some("work"), &["personal", "work"]);
            let live = Live::with_own(listing, During::default(), true);
            live.w
                .stream_on
                .store(true, std::sync::atomic::Ordering::SeqCst);
            let own = live.root.join("own");
            let _ = std::fs::remove_dir_all(&own);
            std::fs::create_dir_all(live.root.join("accounts/personal")).unwrap();
            if same {
                std::os::unix::fs::symlink(live.root.join("accounts/personal"), &own).unwrap();
            } else {
                std::fs::create_dir_all(&own).unwrap();
            }
            live.refused_on(
                pinned_turn(&live, "t1", "Fix the login page."),
                "Fix the login page.",
            )
            .await;
            live.w.end_turn("c1", "completed", json!({}), false).await;
            if !same {
                eventually("the turn runs again", || {
                    live.typed() == pasted("Fix the login page.") + &pasted(RETRY_PROMPT)
                })
                .await;
                assert_eq!(live.starts(), 2, "restarted in the account's folder");
                assert!(live.reports().is_empty());
                continue;
            }
            eventually("the turn fails", || !live.reports().is_empty()).await;
            assert_eq!(live.reports(), [("t1".to_string(), "failed".to_string())]);
            let failed = live.report("t1");
            assert_eq!(failed["reason"], own_folder_refused(&own));
            assert_eq!(failed["failure"]["retryable"], true);
            assert_eq!(live.starts(), 1, "nothing restarted");
            assert_eq!(live.typed(), pasted("Fix the login page."));
        }
    }

    // Prevents: an ordinary turn stopped while its launch asks Claude
    // Code's daemon whether the session runs (a step no Stop cuts short)
    // still starting Claude Code once it answers: checked again before
    // anything changes, it starts nothing, and ends cancelled then (PR
    // #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_stopped_while_its_launch_asks_the_daemon_starts_nothing() {
        // The daemon answers, or fails (the turn ends cancelled all the
        // same, not failed on the daemon's error).
        for fails in [false, true] {
            let live = Live::new();
            assert_eq!(
                live.w.on_turn(live.turn("c1", "t1", "Fix it.")).await,
                json!({ "accepted": true })
            );
            eventually("the message is typed", || live.typed() == pasted("Fix it.")).await;
            live.w.end_turn("c1", "completed", json!({}), false).await;
            // Its client gone, the session ended: the next turn asks the
            // daemon, held, and would start Claude Code again.
            live.w.set_pane("c1", None);
            live.set("stopped", "");
            live.set("hold", "");
            if fails {
                live.set("fail_agents", "");
            }
            assert_eq!(
                live.w.on_turn(live.turn("c1", "t2", "Go on.")).await,
                json!({ "accepted": true })
            );
            eventually("the launch asks the daemon", || live.exists("held")).await;
            assert_eq!(
                live.w
                    .on_cancel(json!({ "session_id": "c1", "turn_id": "t2" }))
                    .await,
                json!({ "cancelling": true })
            );
            // Ended at once, while the daemon is still asked.
            let stopped = std::time::Instant::now();
            eventually("the turn ends", || live.reports().len() == 2).await;
            assert!(
                stopped.elapsed() < std::time::Duration::from_secs(3),
                "ended by the Stop's grace (8 s), not at once: {:?}",
                stopped.elapsed()
            );
            assert!(!live.exists("go"), "the daemon is still asked");
            live.set("go", "");
            let launching = live.w.with("c1", |s| s.launching.clone()).unwrap();
            eventually("the launch ends", || launching.try_lock().is_ok()).await;
            assert_eq!(live.exists("failed_agents"), fails);
            assert_eq!(
                live.reports(),
                [
                    ("t1".to_string(), "completed".to_string()),
                    ("t2".to_string(), "cancelled".to_string())
                ],
                "fails {fails}"
            );
            assert_eq!(live.starts(), 1, "nothing started for the stopped turn");
            assert_eq!(live.typed(), pasted("Fix it."));
        }
    }

    // Prevents: a Stop while Claude Code stops for an ordinary turn's
    // restart (another model) waiting out the Stop's grace (8 s), or
    // leaving the conversation unable to start: the turn ends cancelled at
    // once, the session is left stopped, and the next turn starts Claude
    // Code as any (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_while_claude_code_stops_for_another_model_leaves_the_next_turn_to_start_it() {
        let live = Live::new();
        assert_eq!(
            live.w.on_turn(live.turn("c1", "t1", "Fix it.")).await,
            json!({ "accepted": true })
        );
        eventually("the message is typed", || live.typed() == pasted("Fix it.")).await;
        live.w.end_turn("c1", "completed", json!({}), false).await;
        live.set("hold_stop", "");
        let mut other_model = live.turn("c1", "t2", "Now the tests.");
        other_model["model"] = json!("claude-opus-5-5");
        assert_eq!(
            live.w.on_turn(other_model).await,
            json!({ "accepted": true })
        );
        eventually("Claude Code stops for the new model", || {
            live.exists("stopping")
        })
        .await;
        assert_eq!(
            live.w
                .on_cancel(json!({ "session_id": "c1", "turn_id": "t2" }))
                .await,
            json!({ "cancelling": true })
        );
        let stopped = std::time::Instant::now();
        eventually("the turn ends", || {
            live.reports()
                .contains(&("t2".to_string(), "cancelled".to_string()))
        })
        .await;
        assert!(
            stopped.elapsed() < std::time::Duration::from_secs(3),
            "ended by the Stop's grace (8 s), not at once: {:?}",
            stopped.elapsed()
        );
        assert!(!live.exists("stopped"), "the stop still pending");
        live.set("go_stop", "");
        let launching = live.w.with("c1", |s| s.launching.clone()).unwrap();
        eventually("the launch ends", || launching.try_lock().is_ok()).await;
        assert!(live.exists("stopped"), "the session is left stopped");
        assert_eq!(live.starts(), 1, "nothing started for the stopped turn");
        // The next turn starts Claude Code and types its message.
        assert_eq!(
            live.w.on_turn(live.turn("c1", "t3", "Go on.")).await,
            json!({ "accepted": true })
        );
        eventually("the next turn's message is typed", || {
            live.typed() == pasted("Fix it.") + &pasted("Go on.")
        })
        .await;
        assert_eq!(live.starts(), 2);
    }

    // Prevents: a launch whose turn was replaced before it began starting
    // Claude Code with that turn's settings (model, effort, skip
    // permissions) for the turn that replaced it: the launch is the
    // turn's it was spawned for, and starts nothing (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_launch_whose_turn_was_replaced_starts_nothing() {
        let live = Live::new();
        let mut sess = crate::cli::sess::Sess::new("c1", &live.root.join("work").to_string_lossy());
        sess.turn = Some(crate::cli::sess::Turn::new(
            "t2",
            crate::cli::util::now_ms(),
        ));
        live.w.world().sessions.insert("c1".into(), sess);
        let want = crate::cli::sess::Want {
            model: Some("claude-opus-5-5".into()),
            ..Default::default()
        };
        let launched = live
            .w
            .ensure_claude_for("c1", &want, crate::cli::turns::Owner::Turn("t1"), None)
            .await;
        assert!(
            matches!(launched, Err(crate::cli::turns::EnsureError::Stopped)),
            "{launched:?}"
        );
        assert_eq!(live.starts(), 0, "nothing started with t1's settings");
    }

    // Prevents: the trust card's answer turn, replaced while the folder was
    // trusted, having Claude Code started with that answer's settings for
    // the turn that replaced it: the launch is the answer's turn's, and
    // starts nothing (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_trust_answer_replaced_while_the_folder_is_trusted_starts_nothing() {
        let live = Live::new();
        let mut sess = crate::cli::sess::Sess::new("c1", &live.root.join("work").to_string_lossy());
        sess.turn = Some(crate::cli::sess::Turn::new(
            "t1",
            crate::cli::util::now_ms(),
        ));
        live.w.world().sessions.insert("c1".into(), sess);
        let starting = {
            let w = live.w.clone();
            tokio::spawn(async move {
                w.trust_then_start("c1", "t1", &crate::cli::sess::Want::default())
                    .await
            })
        };
        let opened = || {
            crate::cli::worker::tests_support::calls(&live.w)
                .into_iter()
                .find(|(f, _)| f == "harness::ask::open")
                .map(|(_, p)| p)
        };
        eventually("the trust card opens", || opened().is_some()).await;
        let question = opened().unwrap()["question_id"]
            .as_str()
            .unwrap()
            .to_string();
        live.w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new(
                "t2",
                crate::cli::util::now_ms(),
            ));
        });
        assert_eq!(
            live.w
                .on_answer(json!({
                    "session_id": "c1", "question_id": question,
                    "answers": [{ "header": "Folder", "choice": crate::cli::ask::TRUST }],
                    "dismissed": false,
                }))
                .await,
            json!({ "delivered": true })
        );
        // Replaced while Claude Code trusts the folder.
        eventually("the folder is trusted", || live.exists("trusting")).await;
        live.w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new(
                "t3",
                crate::cli::util::now_ms(),
            ));
        });
        assert_eq!(starting.await.unwrap(), None);
        assert_eq!(live.starts(), 0, "nothing started for the answer's turn");
    }

    // Prevents: a trust card answered on the card (no turn runs: the
    // asking one ended when the card opened) having Claude Code started
    // with the card's settings for a message's turn that came while the
    // folder was trusted: that turn starts it with its own, and the answer
    // starts nothing (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_while_a_card_answer_trusts_the_folder_starts_claude_code_with_its_own_settings()
     {
        let live = Live::new();
        let mut sess = crate::cli::sess::Sess::new("c1", &live.root.join("work").to_string_lossy());
        sess.turn = Some(crate::cli::sess::Turn::new(
            "t1",
            crate::cli::util::now_ms(),
        ));
        live.w.world().sessions.insert("c1".into(), sess);
        let want = crate::cli::sess::Want {
            model: Some("claude-opus-5-5".into()),
            ..Default::default()
        };
        let starting = {
            let w = live.w.clone();
            tokio::spawn(async move { w.trust_then_start("c1", "t1", &want).await })
        };
        let opened = || {
            crate::cli::worker::tests_support::calls(&live.w)
                .into_iter()
                .find(|(f, _)| f == "harness::ask::open")
                .map(|(_, p)| p)
        };
        eventually("the trust card opens", || opened().is_some()).await;
        let question = opened().unwrap()["question_id"]
            .as_str()
            .unwrap()
            .to_string();
        // The asking turn ended when the card opened; answered on the card.
        eventually("the asking turn ends", || {
            live.w.with("c1", |s| s.turn.is_none()) == Some(true)
        })
        .await;
        assert_eq!(
            live.w
                .on_answer(json!({
                    "session_id": "c1", "question_id": question,
                    "answers": [{ "header": "Folder", "choice": crate::cli::ask::TRUST }],
                    "dismissed": false,
                }))
                .await,
            json!({ "delivered": true })
        );
        // A message's turn runs while Claude Code trusts the folder.
        eventually("the folder is trusted", || live.exists("trusting")).await;
        live.w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new(
                "t2",
                crate::cli::util::now_ms(),
            ));
        });
        assert_eq!(starting.await.unwrap(), None);
        assert_eq!(live.starts(), 0, "nothing started with the card's settings");
        // Only the asking turn's end: t2 runs on.
        assert_eq!(
            live.reports(),
            vec![("t1".to_string(), "completed".to_string())]
        );
    }

    // Prevents: a trust card's answer starting Claude Code with the asking
    // turn's settings for a message's turn that runs as the answer comes
    // (sent once the card was answered, with a message and settings of its
    // own): that turn starts Claude Code itself, and the answer only
    // trusts the folder (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_trust_answer_that_finds_a_messages_turn_running_starts_nothing_for_it() {
        let live = Live::new();
        let mut sess = crate::cli::sess::Sess::new("c1", &live.root.join("work").to_string_lossy());
        sess.turn = Some(crate::cli::sess::Turn::new(
            "t1",
            crate::cli::util::now_ms(),
        ));
        live.w.world().sessions.insert("c1".into(), sess);
        let want = crate::cli::sess::Want {
            model: Some("claude-opus-5-5".into()),
            ..Default::default()
        };
        let starting = {
            let w = live.w.clone();
            tokio::spawn(async move { w.trust_then_start("c1", "t1", &want).await })
        };
        let opened = || {
            crate::cli::worker::tests_support::calls(&live.w)
                .into_iter()
                .find(|(f, _)| f == "harness::ask::open")
                .map(|(_, p)| p)
        };
        eventually("the trust card opens", || opened().is_some()).await;
        let question = opened().unwrap()["question_id"]
            .as_str()
            .unwrap()
            .to_string();
        eventually("the asking turn ends", || {
            live.w.with("c1", |s| s.turn.is_none()) == Some(true)
        })
        .await;
        // A message's turn, with its own settings, runs when the answer
        // comes.
        live.w.with("c1", |s| {
            let mut turn = crate::cli::sess::Turn::new("t2", crate::cli::util::now_ms());
            turn.want = Some(crate::cli::sess::Want {
                model: Some("claude-sonnet-5".into()),
                ..Default::default()
            });
            s.turn = Some(turn);
        });
        assert_eq!(
            live.w
                .on_answer(json!({
                    "session_id": "c1", "question_id": question,
                    "answers": [{ "header": "Folder", "choice": crate::cli::ask::TRUST }],
                    "dismissed": false,
                }))
                .await,
            json!({ "delivered": true })
        );
        assert_eq!(starting.await.unwrap(), None);
        assert!(live.exists("trusting"), "the answer trusts the folder");
        assert_eq!(live.starts(), 0, "nothing started with the card's settings");
        assert_eq!(
            live.reports(),
            vec![("t1".to_string(), "completed".to_string())],
            "t2 runs on"
        );
    }

    // Prevents: an agent's sub-agent's trust card, whose turn runs on
    // through the card (only the person answers it, on the card), taken for
    // a message's turn once answered and starting nothing: it is the turn
    // that asked, and starts Claude Code with its settings.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sub_agents_trust_answer_starts_claude_code_for_the_turn_that_asked() {
        let live = Live::new();
        let mut sess = crate::cli::sess::Sess::new("c1", &live.root.join("work").to_string_lossy());
        sess.delegated = true;
        let want = crate::cli::sess::Want {
            model: Some("claude-opus-5-5".into()),
            ..Default::default()
        };
        let mut turn = crate::cli::sess::Turn::new("t1", crate::cli::util::now_ms());
        turn.want = Some(want.clone());
        sess.turn = Some(turn);
        live.w.world().sessions.insert("c1".into(), sess);
        let starting = {
            let w = live.w.clone();
            tokio::spawn(async move { w.trust_then_start("c1", "t1", &want).await })
        };
        let opened = || {
            crate::cli::worker::tests_support::calls(&live.w)
                .into_iter()
                .find(|(f, _)| f == "harness::ask::open")
                .map(|(_, p)| p)
        };
        eventually("the trust card opens", || opened().is_some()).await;
        let question = opened().unwrap()["question_id"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(live.w.turn_is("c1", "t1"), "a sub-agent's turn runs on");
        assert_eq!(
            live.w
                .on_answer(json!({
                    "session_id": "c1", "question_id": question,
                    "answers": [{ "header": "Folder", "choice": crate::cli::ask::TRUST }],
                    "dismissed": false,
                }))
                .await,
            json!({ "delivered": true })
        );
        assert_eq!(starting.await.unwrap(), Some("t1".to_string()));
        assert_eq!(live.starts(), 1, "started for the turn that asked");
        assert!(read(&live.root.join("out/starts")).contains("claude-opus-5-5"));
    }

    // Prevents: a check of the account question for a turn replaced while
    // it waited recording its folder's failure on the turn that replaced it
    // (which would end on it), and stopping the session that turn runs in:
    // it is the turn's it was for, and does nothing once that turn is gone
    // (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_account_question_checked_for_a_replaced_turn_touches_nothing() {
        let listing = listing_of(Some("work"), &["personal", "work"]);
        let live = Live::with(listing.clone(), During::default());
        live.w
            .stream_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            live.w
                .on_turn(pinned_turn(&live, "t1", "Fix the login page."))
                .await,
            json!({ "accepted": true })
        );
        eventually("the message is typed", || {
            live.typed() == pasted("Fix the login page.")
        })
        .await;
        assert_eq!(live.w.with("c1", |s| s.failure.clone()).unwrap(), None);
        // The account question shows, tmux fails, and t2 replaced t1.
        live.draw(&crate::cli::pane::tests::drawn(
            "{rule}\n This session belongs to another account\n\n Started as    another account\n Logged in as  dev@example.com\n\n ❯ Exit Claude Code\n   Change login\n   Copy to dev@example.com and continue\n\n enter to confirm · esc to exit",
        ))
        .await;
        *listing.lock().unwrap() = None;
        live.w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new(
                "t2",
                crate::cli::util::now_ms(),
            ));
        });
        live.w.answer_or_fail("c1", "t1").await;
        assert_eq!(live.w.with("c1", |s| s.failure.clone()).unwrap(), None);
        assert!(!live.exists("stopped"), "t2's session is not stopped");
        assert!(live.w.pane("c1").is_some());
        assert!(live.reports().is_empty(), "{:?}", live.reports());
    }

    // Prevents: a restart after a sign-in error stopping Claude Code while
    // one of its sub-agents started as its terminal was read (a client
    // attached anew draws a moment later): counted again after the look,
    // the sub-agent holds the restart (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sub_agent_that_starts_while_the_terminal_is_read_holds_the_restart() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        live.w.set_pane("c1", None);
        live.set("draw_later", "");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the restart attaches to read the terminal", || {
            live.exists("attaching")
        })
        .await;
        // A sub-agent starts, writing, before the terminal draws.
        let transcript = live.root.join("agent-a1.jsonl");
        std::fs::write(&transcript, "{\"type\":\"user\"}\n").unwrap();
        let mut child =
            crate::cli::sess::Sess::new("c1_a1", &live.root.join("work").to_string_lossy());
        child.parent = Some("c1".into());
        child.agent_id = Some("a1".into());
        child.ready = true;
        child.file = Some(transcript);
        live.w.world().sessions.insert("c1_a1".into(), child);
        live.w
            .with("c1", |s| s.children.push(("a1".into(), "c1_a1".into())));
        live.set("draw_go", "");
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert_held(&live, restart_held("Work"));
    }

    // Prevents: a pinned account found global restarting Claude Code in
    // the slot on tmux's answer read after the wait (its session stopped in
    // time, the answer late): an answer within the wait restarts it; none
    // by then starts nothing, the turn held as late (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pinned_account_in_the_slot_restarts_only_on_an_answer_within_the_wait() {
        for late in [false, true] {
            let listing = listing_of(Some("personal"), &["personal", "work"]);
            let live = Live::with(listing, During::default());
            live.w
                .stream_on
                .store(true, std::sync::atomic::Ordering::SeqCst);
            live.refused_on(
                pinned_turn(&live, "t1", "Fix the login page."),
                "Fix the login page.",
            )
            .await;
            live.set("hold_stop", "");
            live.w.end_turn("c1", "completed", json!({}), false).await;
            eventually("Claude Code stops for the restart", || {
                live.exists("stopping")
            })
            .await;
            // The launch asked tmux already; its next question (right
            // before the start) answers only once the test is over.
            let (open, gate) = tokio::sync::watch::channel(false);
            if late {
                let mut gate = gate.clone();
                live.tmux.pause_next(async move {
                    let _ = gate.wait_for(|open| *open).await;
                });
            }
            live.set("go_stop", "");
            if late {
                eventually("the turn fails", || !live.reports().is_empty()).await;
                assert!(live.exists("stopped"), "stopped in time");
                assert_held(&live, restart_late("Personal"));
                let _ = open.send(true);
                continue;
            }
            eventually("the turn runs again", || {
                live.typed() == pasted("Fix the login page.") + &pasted(RETRY_PROMPT)
            })
            .await;
            assert_eq!(live.starts(), 2);
            assert!(live.reports().is_empty());
        }
    }

    // Prevents: a restart after a sign-in error that moves the conversation
    // holding the launch's lock for minutes when the old folder's daemon
    // stops answering after a `claude stop` that worked (the move asks it
    // ten times, 20 s each): asked within what is left of the wait, the
    // restart holds, with nothing moved (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_restart_whose_move_the_daemon_does_not_answer_holds_within_the_wait() {
        let listing = listing_of(Some("personal"), &["personal", "work"]);
        let live = Live::with(listing.clone(), During::default());
        live.w
            .stream_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        live.refused_on(
            pinned_turn(&live, "t1", "Fix the login page."),
            "Fix the login page.",
        )
        .await;
        assert_eq!(live.w.with("c1", |s| s.config_dir.clone()).unwrap(), None);
        // Work made global: the restart moves it to Personal's folder.
        *listing.lock().unwrap() = Some((Some("work"), vec!["personal", "work"]));
        live.set("slow_after_stop", "");
        let ended = std::time::Instant::now();
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the turn fails", || !live.reports().is_empty()).await;
        // Within the wait, with a margin for a loaded machine.
        assert!(
            ended.elapsed() < std::time::Duration::from_millis(SIGN_IN_IDLE_MS + 5_000),
            "{:?}",
            ended.elapsed()
        );
        assert!(live.exists("stopped"));
        assert_held(&live, restart_unseen("Personal"));
        assert_eq!(
            live.w.with("c1", |s| s.config_dir.clone()).unwrap(),
            None,
            "nothing moved"
        );
        assert_eq!(live.starts(), 1);
    }

    // Prevents: a Claude Code listed idle whose terminal showed nothing,
    // then a daemon that stopped answering, held as "still at work": a look
    // with no answer says nothing new and keeps what the last one read; an
    // answer that lists it at work says so (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_unread_terminal_then_a_silent_daemon_still_says_the_terminal_was_unread() {
        for at_work in [false, true] {
            let live = Live::new();
            live.refused("Fix the login page.").await;
            live.w.set_pane("c1", None);
            // No client stays to draw the terminal.
            live.set("attach_exits", "");
            // Idle until the launch first reads the terminal (however many
            // times the daemon was asked by then); then no answer, or at
            // work.
            let _ = std::fs::remove_file(live.root.join("out/attached"));
            if at_work {
                live.set("attached_status", "busy");
            } else {
                live.set("attached_fail_agents", "");
            }
            live.w.end_turn("c1", "completed", json!({}), false).await;
            eventually("the turn fails", || !live.reports().is_empty()).await;
            if at_work {
                assert_held(&live, restart_held("Work"));
            } else {
                assert!(live.exists("failed_agents"), "a later look had no answer");
                assert_held(&live, restart_unread("Work"));
            }
        }
    }

    // Prevents: a launch waiting for its turn's prompt, the turn replaced
    // meanwhile, settling the account question for the turn that replaced
    // it: a folder lookup that fails is recorded on that turn, which ends on
    // it. It is settled for the launch's turn, and records nothing once that
    // turn no longer runs (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_account_question_while_a_replaced_turn_waits_for_its_prompt_records_nothing() {
        let listing = listing_of(Some("work"), &["personal", "work"]);
        let live = Live::with(listing.clone(), During::default());
        live.w
            .stream_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        // Its terminal draws nothing: the launch waits for the prompt.
        live.set("blank", "");
        assert_eq!(
            live.w
                .on_turn(pinned_turn(&live, "t1", "Fix the login page."))
                .await,
            json!({ "accepted": true })
        );
        eventually("Claude Code starts", || live.starts() == 1).await;
        live.w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new(
                "t2",
                crate::cli::util::now_ms(),
            ));
        });
        *listing.lock().unwrap() = None;
        live.draw(&crate::cli::pane::tests::drawn(
            "{rule}\n This session belongs to another account\n\n Started as    another account\n Logged in as  dev@example.com\n\n ❯ Exit Claude Code\n   Change login\n   Copy to dev@example.com and continue\n\n enter to confirm · esc to exit",
        ))
        .await;
        let launching = live.w.with("c1", |s| s.launching.clone()).unwrap();
        eventually("the launch ends", || launching.try_lock().is_ok()).await;
        assert_eq!(live.w.with("c1", |s| s.failure.clone()).unwrap(), None);
        assert!(live.w.turn_is("c1", "t2"));
        assert_eq!(live.typed(), "", "nothing typed");
    }

    // Prevents: a turn replaced while the account question's folder lookup
    // was pending still copying the conversation (the copy's state set,
    // keys typed into a dialog the next turn may be handling): checked
    // again after the lookup, in the same state update as the copy's claim,
    // the dialog and the copy's state are left as they are (PR #2313
    // review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_account_question_whose_turn_is_replaced_during_its_lookup_types_nothing() {
        let listing = listing_of(Some("work"), &["personal", "work"]);
        let live = Live::with(listing.clone(), During::default());
        live.w
            .stream_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            live.w
                .on_turn(pinned_turn(&live, "t1", "Fix the login page."))
                .await,
            json!({ "accepted": true })
        );
        eventually("the message is typed", || {
            live.typed() == pasted("Fix the login page.")
        })
        .await;
        // The account question's folder lookup answers only once t2
        // replaced t1.
        let (open, mut gate) = tokio::sync::watch::channel(false);
        live.tmux.pause_next(async move {
            let _ = gate.wait_for(|open| *open).await;
        });
        let asked = live.asked_tmux();
        live.draw(&crate::cli::pane::tests::drawn(
            "{rule}\n This session belongs to another account\n\n Started as    another account\n Logged in as  dev@example.com\n\n ❯ Exit Claude Code\n   Change login\n   Copy to dev@example.com and continue\n\n enter to confirm · esc to exit",
        ))
        .await;
        let answering = {
            let w = live.w.clone();
            tokio::spawn(async move { w.answer_or_fail("c1", "t1").await })
        };
        eventually("the folder is asked", || live.asked_tmux() == asked + 1).await;
        live.w.with("c1", |s| {
            s.turn = Some(crate::cli::sess::Turn::new(
                "t2",
                crate::cli::util::now_ms(),
            ));
        });
        open.send(true).unwrap();
        answering.await.unwrap();
        let launching = live.w.with("c1", |s| s.launching.clone()).unwrap();
        eventually("the answer ends", || launching.try_lock().is_ok()).await;
        assert_eq!(live.w.with("c1", |s| s.copy_pending), Some(false));
        assert_eq!(
            live.typed(),
            pasted("Fix the login page."),
            "no key typed into the dialog"
        );
        assert_eq!(live.w.with("c1", |s| s.failure.clone()).unwrap(), None);
        assert!(!live.exists("stopped"));
    }

    /// The harness's turn `turn_id` of `c1` in `live`, pinned to Personal.
    // Prevents: a turn whose account has no sign-in ending on words read
    // again as Claude Code's own sign-in error when the account's label
    // quotes one ("Invalid API Key Lab"): tmux was asked once more at the
    // turn's end and, the account signed in by then, the turn said Claude
    // Code restarted and was refused again, which it never did. The
    // worker's words stay (PR #2313 review).
    #[tokio::test]
    async fn an_account_with_no_sign_in_keeps_its_words_whatever_its_label_says() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let label = "Invalid API Key Lab";
        // Signed in right after the turn's end asked.
        let asked = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let engine = {
            let (accounts, asked) = (root.join("accounts"), asked.clone());
            FakeEngine::new(move |function_id, _| {
                assert_eq!(function_id, crate::accounts::ACCOUNTS_LIST_FN);
                let signed_in = asked.swap(true, std::sync::atomic::Ordering::SeqCst);
                Ok(json!({ "global": "work", "accounts": [
                    { "id": "personal", "name": label, "dir": accounts.join("personal"), "signed_in": signed_in },
                    { "id": "work", "name": "Work", "dir": accounts.join("work"), "signed_in": true },
                ] }))
            })
        };
        let w = Worker::with_accounts(
            iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
            crate::cli::worker::tests_support::worker(root)
                .config
                .clone(),
            Arc::new(TmuxAccounts::new(engine.clone())),
        );
        running(
            &w,
            ("personal", "project"),
            Some(root.join("accounts/personal")),
        );
        record_calls(&w);
        w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
        w.end_turn("c1", "completed", json!({}), false).await;
        let report = calls(&w)
            .into_iter()
            .find(|(f, _)| f == "harness::turn::report")
            .map(|(_, p)| p)
            .expect("the turn ended");
        assert_eq!(report["status"], "failed");
        assert_eq!(report["reason"], signed_out(label));
        assert_eq!(report["failure"]["retryable"], true);
        assert_eq!(engine.count(crate::accounts::ACCOUNTS_LIST_FN), 1);
    }

    // Prevents: a restart after a sign-in error asking tmux where a pinned
    // account runs for tmux's ordinary 15 seconds before its bounded
    // question under the launch's lock: past the wait, it held the turn
    // that long (or failed it on the account). Every question the launch
    // asks is under its lock, within its wait, and the turn holds as late
    // at its end (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_restart_asks_where_its_account_runs_only_within_its_wait() {
        let listing = listing_of(Some("work"), &["personal", "work"]);
        let during = During::default();
        let live = Live::with(listing, during.clone());
        live.w
            .stream_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        live.refused_on(
            pinned_turn(&live, "t1", "Fix the login page."),
            "Fix the login page.",
        )
        .await;
        // Once the turn's end asked: every question after it notes whether
        // the launch held its lock then, and answers only once the test is
        // over.
        let (open, gate) = tokio::sync::watch::channel(false);
        let under_lock = Arc::new(std::sync::Mutex::new(Vec::new()));
        let launching = live.w.with("c1", |s| s.launching.clone()).unwrap();
        let (tmux, noted) = (live.tmux.clone(), under_lock.clone());
        *during.lock().unwrap() = Some(Box::new(move || {
            for _ in 0..3 {
                let (mut gate, noted, launching) = (gate.clone(), noted.clone(), launching.clone());
                tmux.pause_next(async move {
                    noted.lock().unwrap().push(launching.try_lock().is_err());
                    let _ = gate.wait_for(|open| *open).await;
                });
            }
        }));
        let ended = std::time::Instant::now();
        live.w.end_turn("c1", "completed", json!({}), false).await;
        // The launch's first question (the ordinary lookup would come
        // before the lock), then the hold, well within tmux's 15 seconds.
        eventually("the launch asks tmux", || {
            !under_lock.lock().unwrap().is_empty()
        })
        .await;
        assert_eq!(
            under_lock.lock().unwrap().first(),
            Some(&true),
            "the launch asked tmux outside its lock"
        );
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert!(
            ended.elapsed() < std::time::Duration::from_millis(SIGN_IN_IDLE_MS + 8_000),
            "held only after {:?}",
            ended.elapsed()
        );
        assert_held(&live, restart_late("Personal"));
        let noted = under_lock.lock().unwrap().clone();
        assert!(
            noted.iter().all(|held| *held),
            "a question outside the launch's lock: {noted:?}"
        );
        let _ = open.send(true);
    }

    // Prevents: a restart after a sign-in error that has the daemon forget
    // the session (to start it with the permission flag its turn asks),
    // then holds (tmux answers past the wait where the account is): the
    // next turn asking what the old start recorded resumed it with no flag
    // at all, as if the daemon still held its options, and Claude Code
    // would run without the worker's settings. It starts with every flag
    // (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_restart_that_holds_after_the_daemon_forgot_the_session_leaves_every_flag_to_the_next()
     {
        let live = Live::with(
            listing_of(Some("work"), &["personal", "work"]),
            During::default(),
        );
        live.w
            .stream_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let mut t1 = pinned_turn(&live, "t1", "Fix the login page.");
        t1["skip_permissions"] = json!({ "on": true, "source": "project" });
        live.refused_on(t1, "Fix the login page.").await;
        // Claude Code runs without the flag as far as its start recorded
        // (the turn turned it on while Claude Code was busy), with a
        // transcript.
        let uuid = live
            .w
            .with("c1", |s| s.claude_session_id.clone())
            .flatten()
            .unwrap();
        let transcript = live
            .root
            .join("accounts/personal/projects")
            .join(crate::cli::worker::slug_for(
                &live.root.join("work").to_string_lossy(),
            ))
            .join(format!("{uuid}.jsonl"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{}\n").unwrap();
        assert!(live.w.jsonl_path("c1").is_some());
        live.w.with("c1", |s| {
            s.launch.as_mut().unwrap().skip_permissions = Some(false);
        });
        live.set("hold_stop", "");
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("Claude Code stops for the restart", || {
            live.exists("stopping")
        })
        .await;
        // The launch asked tmux already; its question right before the
        // start answers only once the test is over.
        let (open, gate) = tokio::sync::watch::channel(false);
        let mut paused = gate.clone();
        live.tmux.pause_next(async move {
            let _ = paused.wait_for(|open| *open).await;
        });
        live.set("go_stop", "");
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert_eq!(live.starts(), 1, "nothing restarted");
        assert_eq!(
            live.w
                .with("c1", |s| s.launch.as_ref().map(|l| l.forgotten())),
            Some(Some(true)),
            "the daemon forgot it"
        );
        let _ = open.send(true);
        drop(gate);

        // Off, as its start recorded: every flag again.
        let mut t2 = pinned_turn(&live, "t2", "Ship it.");
        t2["skip_permissions"] = json!({ "on": false, "source": "project" });
        assert_eq!(live.w.on_turn(t2).await, json!({ "accepted": true }));
        eventually("Claude Code starts again", || live.starts() == 2).await;
        let starts = read(&live.root.join("out/starts"));
        let last = starts.lines().last().unwrap();
        assert!(
            last.starts_with(&format!("--bg --resume {uuid} --settings ")),
            "{last}"
        );
        assert!(!last.contains("--dangerously-skip-permissions"), "{last}");
    }

    // Prevents: a turn with no Chat setting of its own (a prompt typed in
    // Claude Code's terminal) that runs again after a sign-in error taking
    // the flag its Claude Code ran with for the person's consent: Claude
    // Code's warning accepted for them in the folder it restarts in (PR
    // #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_terminal_prompt_run_again_consents_to_nothing() {
        let live = Live::new();
        live.refused("Fix the login page.").await;
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the turn runs again", || {
            live.typed().ends_with(&pasted(RETRY_PROMPT))
        })
        .await;
        live.w.end_turn("c1", "completed", json!({}), false).await;
        // Claude Code runs without permission prompts, as its start
        // recorded (`harness.claude_args`, say); a prompt typed in its
        // terminal has its sign-in refused.
        live.w.with("c1", |s| {
            s.launch.as_mut().unwrap().skip_permissions = Some(true);
            s.external.push_back("k1".into());
        });
        let mut typed_there = live.turn("c1", "t2", "Ship it.");
        typed_there["user_entry_id"] = json!("e_idem_cc_k1");
        assert_eq!(
            live.w.on_turn(typed_there).await,
            json!({ "accepted": true })
        );
        live.w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
        let starts = live.starts();
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("Claude Code starts again", || live.starts() == starts + 1).await;
        let settings = live.w.config.config_dir.join("settings.json");
        assert!(
            !read(&settings).contains(crate::cli::skip::ACCEPTED_KEY),
            "{}",
            read(&settings)
        );
    }

    // Prevents: a restart on its sign-in of a Claude Code that ended, whose
    // daemon no longer lists the session at all (the person ran `claude
    // rm`, or the daemon lost it), resuming it with no flag: no daemon
    // keeps its options, and Claude Code would run without the worker's
    // settings and its permission flag. One its daemon lists ended resumes
    // as it was (PR #2313 review).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_restart_of_a_session_its_daemon_no_longer_lists_starts_with_every_flag() {
        for (ended_listed, flagged) in [(true, false), (false, true)] {
            let live = Live::new();
            live.w
                .stream_on
                .store(true, std::sync::atomic::Ordering::SeqCst);
            // The turn turns Skip permission prompts on: its start records
            // the flag.
            let mut t1 = pinned_turn(&live, "t1", "Fix the login page.");
            t1["skip_permissions"] = json!({ "on": true, "source": "project" });
            live.refused_on(t1, "Fix the login page.").await;
            assert_eq!(
                live.w
                    .with("c1", |s| s.launch.as_ref().and_then(|l| l.skip_permissions)),
                Some(Some(true))
            );
            let uuid = live
                .w
                .with("c1", |s| s.claude_session_id.clone())
                .flatten()
                .unwrap();
            let transcript = live
                .root
                .join("accounts/personal/projects")
                .join(crate::cli::worker::slug_for(
                    &live.root.join("work").to_string_lossy(),
                ))
                .join(format!("{uuid}.jsonl"));
            std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
            std::fs::write(&transcript, "{}\n").unwrap();
            // Claude Code ended by itself as the turn ended; its daemon
            // lists it ended, or not at all.
            live.w.set_pane("c1", None);
            live.set("stopped", "");
            if ended_listed {
                live.set("ended_listed", "");
            }
            live.w.end_turn("c1", "completed", json!({}), false).await;
            eventually("Claude Code starts again", || live.starts() == 2).await;
            let starts = read(&live.root.join("out/starts"));
            let last = starts.lines().last().unwrap();
            if flagged {
                assert!(
                    last.starts_with(&format!("--bg --resume {uuid} --settings ")),
                    "{last}"
                );
                assert!(last.ends_with(" --dangerously-skip-permissions"), "{last}");
            } else {
                assert_eq!(last, format!("--bg --resume {uuid}"));
            }
        }
    }

    fn pinned_turn(live: &Live, turn_id: &str, text: &str) -> Value {
        let mut turn = live.turn("c1", turn_id, text);
        turn["account"] = json!({ "id": "personal", "source": "project" });
        turn
    }

    // Prevents: a conversation pinned to an account that became global
    // after its turn's end checked it restarted in the folder
    // harness.config_dir names (where the global account's conversations
    // run), whose sign-in no one checked: the launch resolves and checks
    // the account's folder anew, and that one fails the turn instead.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pinned_account_made_global_is_not_restarted_in_the_folder_harness_config_dir_names()
    {
        let listing = listing_of(Some("work"), &["personal", "work"]);
        let during = During::default();
        let live = Live::with_own(listing.clone(), during.clone(), true);
        live.w
            .stream_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        live.refused_on(
            pinned_turn(&live, "t1", "Fix the login page."),
            "Fix the login page.",
        )
        .await;
        // Personal made global once the turn's end asked.
        *during.lock().unwrap() = Some(Box::new(move || {
            *listing.lock().unwrap() = Some((Some("personal"), vec!["personal", "work"]));
        }));
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the turn fails", || !live.reports().is_empty()).await;
        assert_eq!(live.reports(), [("t1".to_string(), "failed".to_string())]);
        let failed = live.report("t1");
        assert_eq!(failed["reason"], own_folder_refused(&live.root.join("own")));
        assert_eq!(failed["failure"]["retryable"], true);
        assert_eq!(live.starts(), 1, "nothing restarted");
        assert_eq!(live.typed(), pasted("Fix the login page."));
    }

    // Prevents: a pinned turn that runs again after a sign-in error,
    // replaced by a new message while its account's folder is asked of
    // tmux (under the launch's lock, within its wait), recording that
    // account's failure on the conversation: the new turn would end on it
    // (an account it does not run on). Only the turn that asked ends on it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_retry_replaced_while_its_account_folder_is_asked_leaves_the_new_turn_alone() {
        let listing = listing_of(Some("work"), &["personal", "work"]);
        let during = During::default();
        let live = Live::with(listing.clone(), during.clone());
        live.w
            .stream_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        live.refused_on(
            pinned_turn(&live, "t1", "Fix the login page."),
            "Fix the login page.",
        )
        .await;
        // Once the turn's end asked: tmux fails from then on, and the
        // retry's question about its folder is held until the new turn runs.
        let (open, gate) = tokio::sync::watch::channel(false);
        let tmux = live.tmux.clone();
        *during.lock().unwrap() = Some(Box::new(move || {
            *listing.lock().unwrap() = None;
            let mut gate = gate.clone();
            tmux.pause_next(async move {
                let _ = gate.wait_for(|open| *open).await;
            });
        }));
        let asked = live.asked_tmux();
        live.w.end_turn("c1", "completed", json!({}), false).await;
        eventually("the retry asks for its folder", || {
            live.asked_tmux() == asked + 2
        })
        .await;
        assert_eq!(
            live.w.on_turn(live.turn("c1", "t2", "Ship it.")).await,
            json!({ "accepted": true })
        );
        eventually("the new message is typed", || {
            live.typed().ends_with(&pasted("Ship it."))
        })
        .await;
        // The retry's question answers (its account has no folder now), or
        // was given up at its wait's end.
        let _ = open.send(true);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        live.w.end_turn("c1", "completed", json!({}), false).await;
        assert_eq!(
            live.reports(),
            [
                ("t1".to_string(), "failed".to_string()),
                ("t2".to_string(), "completed".to_string())
            ]
        );
        assert_eq!(live.report("t2").get("failure"), None);
    }

    // Prevents: a conversation pinned to an account tmux no longer lists
    // told to sign that account in, when there is none: it fails as a turn
    // on any account that is gone does, saying to choose another.
    #[tokio::test]
    async fn a_sign_in_error_on_an_account_tmux_no_longer_lists_says_to_choose_another() {
        let root = tempfile::tempdir().unwrap();
        let (w, _) = sign_in_worker(root.path(), listing_of(Some("work"), &["work"]));
        running(
            &w,
            ("gone", "session"),
            Some(root.path().join("accounts/gone")),
        );
        record_calls(&w);
        w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
        w.end_turn("c1", "completed", json!({}), false).await;
        let report = calls(&w)
            .into_iter()
            .find(|(f, _)| f == "harness::turn::report")
            .map(|(_, p)| p)
            .expect("the turn ended");
        assert_eq!(report["status"], "failed");
        assert_eq!(
            report["reason"],
            AccountError::UnknownAccount("gone".into()).message()
        );
        assert_eq!(
            report["failure"],
            json!({ "code": UNKNOWN_ACCOUNT_CODE, "retryable": false, "details": { "account": "gone" } })
        );
        assert!(crate::cli::worker::tests_support::notices(&w).is_empty());
        assert!(!sends_into_a_session(&everything_written(&w)));
        assert!(w.with("c1", |s| s.turn.is_none()).unwrap());
    }

    // Prevents: a conversation that runs in the folder harness.config_dir
    // names restarted there because tmux says the slot (`~/.claude`) is
    // signed in: the restart reads that folder's refused sign-in again. It
    // fails saying which sign-in it runs on; a pinned account that is not
    // the global one still runs again on its own folder.
    #[tokio::test]
    async fn a_sign_in_error_in_the_folder_harness_config_dir_names_is_not_run_again_on_the_slots()
    {
        let root = tempfile::tempdir().unwrap();
        let own = root.path().join("srv-claude");
        let custom = |global: &'static str| {
            sign_in_worker_with(
                root.path(),
                listing_of(Some(global), &["personal", "work"]),
                Some(own.clone()),
                During::default(),
            )
        };
        // The global account's conversation, and one pinned to the account
        // that is global now: both run in the worker's own folder.
        for account in [("work", "global"), ("personal", "project")] {
            let (w, _) = custom(account.0);
            running(&w, account, None);
            assert_eq!(
                w.sign_in_end("c1", false).await,
                SignInEnd::Fail(own_folder_refused(&own)),
                "{account:?}"
            );
            record_calls(&w);
            w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
            w.end_turn("c1", "completed", json!({}), false).await;
            let report = calls(&w)
                .into_iter()
                .find(|(f, _)| f == "harness::turn::report")
                .map(|(_, p)| p)
                .expect("the turn ended");
            assert_eq!(report["status"], "failed");
            assert_eq!(report["reason"], own_folder_refused(&own));
            assert_eq!(report["failure"]["retryable"], true);
            assert!(crate::cli::worker::tests_support::notices(&w).is_empty());
            assert!(!sends_into_a_session(&everything_written(&w)));
        }
        let (w, _) = custom("work");
        running(
            &w,
            ("personal", "project"),
            Some(root.path().join("accounts/personal")),
        );
        assert_eq!(
            w.sign_in_end("c1", false).await,
            SignInEnd::RunAgain {
                label: "Personal".into(),
                moved: false,
                home: Some(root.path().join("accounts/personal")),
            }
        );
    }

    // Prevents: a limit the proxy saw while tmux was asked about the
    // sign-in (it replaced Claude Code's error) cleared, and the turn run
    // again for the sign-in: the turn ends on the limit.
    #[tokio::test]
    async fn a_limit_seen_while_tmux_is_asked_ends_the_turn_on_it() {
        let root = tempfile::tempdir().unwrap();
        let during = During::default();
        let (w, _) = sign_in_worker_with(
            root.path(),
            listing_of(Some("work"), &["personal", "work"]),
            None,
            during.clone(),
        );
        running(&w, ("work", "global"), None);
        record_calls(&w);
        w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
        let me = Arc::downgrade(&w);
        *during.lock().unwrap() = Some(Box::new(move || {
            // As the proxy records it (`AccountSigner::fail`).
            let limit = Failure::Limit {
                account: Some("work".into()),
                folder: None,
                window: Some("five_hour"),
                resets_at_ms: None,
            };
            me.upgrade().unwrap().with("c1", |s| {
                if s.failure.as_ref().is_none_or(|old| old.yields_to(&limit)) {
                    s.failure = Some(limit);
                }
            });
        }));
        w.end_turn("c1", "completed", json!({}), false).await;
        let report = calls(&w)
            .into_iter()
            .find(|(f, _)| f == "harness::turn::report")
            .map(|(_, p)| p)
            .expect("the turn ended on the limit");
        assert_eq!(report["status"], "failed");
        assert_eq!(report["failure"]["code"], USAGE_LIMIT_CODE);
        assert_eq!(report["failure"]["details"]["account"], "work");
        assert!(w.with("c1", |s| s.turn.is_none()).unwrap());
        assert!(crate::cli::worker::tests_support::notices(&w).is_empty());
    }

    // Prevents: what the end of a refused turn found written on a turn that
    // replaced it while tmux was asked (its prompt state reset, its failure
    // set or cleared): checked and written under one look at the session.
    #[tokio::test]
    async fn a_turn_that_replaced_the_refused_one_meanwhile_is_left_as_it_is() {
        for signed_in in [vec!["personal", "work"], vec!["personal"]] {
            let root = tempfile::tempdir().unwrap();
            let during = During::default();
            let (w, _) = sign_in_worker_with(
                root.path(),
                Arc::new(std::sync::Mutex::new(Some((Some("work"), signed_in)))),
                None,
                during.clone(),
            );
            running(&w, ("work", "global"), None);
            record_calls(&w);
            w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
            let me = Arc::downgrade(&w);
            *during.lock().unwrap() = Some(Box::new(move || {
                me.upgrade().unwrap().with("c1", |s| {
                    let mut turn = crate::cli::sess::Turn::new("t2", crate::cli::util::now_ms());
                    turn.prompt_seen = true;
                    s.turn = Some(turn);
                    s.failure = None;
                });
            }));
            w.end_turn("c1", "completed", json!({}), false).await;
            let (turn, failure) = w
                .with("c1", |s| (s.turn.clone().unwrap(), s.failure.clone()))
                .unwrap();
            assert_eq!(turn.id, "t2");
            assert!(turn.prompt_seen && !turn.recovering && !turn.sign_in_retried);
            assert_eq!(turn.sign_in_label, None);
            assert_eq!(failure, None);
            assert!(crate::cli::worker::tests_support::turn_reports(&w).is_empty());
            assert!(crate::cli::worker::tests_support::notices(&w).is_empty());
        }
    }

    // Prevents: a turn the last run left behind, which failed on its sign-in,
    // that runs again by itself: handed over then, its message was typed
    // beside that run, or never.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_left_behind_that_failed_on_its_sign_in_ends() {
        use crate::cli::worker::tests_support::{reply, turn_reports};
        // Its end comes from the start, or before that from its transcript.
        for by_the_start in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path().canonicalize().unwrap();
            std::fs::create_dir_all(root.join("work")).unwrap();
            fake_claude(&root);
            let during = During::default();
            let (w, _) = sign_in_worker_with(
                &root,
                Arc::new(std::sync::Mutex::new(Some((
                    Some("work"),
                    vec!["personal", "work"],
                )))),
                None,
                during.clone(),
            );
            running(&w, ("work", "global"), None);
            // Claude Code left with its error; the harness still runs t1.
            w.with("c1", |s| {
                s.turn = None;
                s.bg = None;
                s.cwd = root.join("work").to_string_lossy().into_owned();
            });
            record_calls(&w);
            reply(
                &w,
                "harness::status",
                |_| json!({ "status": "running", "turn_id": "t1" }),
            );
            w.resume_turns().await;
            w.with("c1", |s| {
                s.failure = Some(Failure::Api {
                    message: NOT_LOGGED_IN.into(),
                    code: SIGN_IN_CODE,
                })
            });
            // The harness hands it over while tmux is asked where to sign in.
            let answer = Arc::new(std::sync::Mutex::new(None));
            let (me, said) = (Arc::downgrade(&w), answer.clone());
            let runtime = tokio::runtime::Handle::current();
            *during.lock().unwrap() = Some(Box::new(move || {
                let w = me.upgrade().unwrap();
                let turn = json!({ "session_id": "c1", "turn_id": "t1", "message": "again", "user_entry_id": "e1", "account": { "id": "work", "source": "global" } });
                // On a thread of its own, and waited for: a task spawned here
                // would only run after tmux's answer is used.
                let handed_over = std::thread::spawn(move || runtime.block_on(w.on_turn(turn)));
                *said.lock().unwrap() = handed_over.join().ok();
            }));
            w.mark_resumed();
            if !by_the_start {
                w.end_turn("c1", "failed", json!({ "reason": "x" }), false)
                    .await;
            }
            eventually("the turn's end is reported", || {
                !turn_reports(&w).is_empty()
            })
            .await;
            crate::cli::util::sleep_ms(400).await;
            // Refused: the harness knows the message did not arrive.
            assert_eq!(
                answer.lock().unwrap().take(),
                Some(json!({ "accepted": false }))
            );
            assert_eq!(turn_reports(&w), [("t1".into(), "failed".into())]);
            assert!(everything_written(&w).contains(&refused_signed_in("Work")));
            assert_eq!(w.with("c1", |s| s.turn.is_some()), Some(false));
            assert!(!root.join("out/starts").exists(), "nothing starts");
            w.stop();
        }
    }

    /// A worker on `root` whose tmux lists `personal` (global) and `team`,
    /// each with its folder under `root/accounts`, and serves a token for
    /// any account: or, `down`, answers nothing.
    fn limit_worker(root: &Path, down: bool) -> Arc<Worker> {
        limit_worker_with(root, down, Arc::new(std::sync::Mutex::new("personal")))
    }

    /// [`limit_worker`] with the global account `global` names.
    fn limit_worker_with(
        root: &Path,
        down: bool,
        global: Arc<std::sync::Mutex<&'static str>>,
    ) -> Arc<Worker> {
        let accounts = root.join("accounts");
        let engine = FakeEngine::new(move |function_id, payload| {
            if down {
                return Err(tmux_error("failed"));
            }
            match function_id {
                crate::accounts::ACCOUNTS_LIST_FN => {
                    let rows: Vec<Value> = ["personal", "team"]
                        .iter()
                        .map(|id| json!({ "id": id, "dir": accounts.join(id), "signed_in": true }))
                        .collect();
                    Ok(json!({ "global": *global.lock().unwrap(), "accounts": rows }))
                }
                crate::accounts::CREDENTIAL_FN => Ok(json!({
                    "account": payload["account"], "access_token": "t", "expires_at_ms": in_one_hour()
                })),
                other => panic!("unexpected call {other}"),
            }
        });
        let config = crate::cli::worker::tests_support::worker(root)
            .config
            .clone();
        Worker::with_accounts(
            iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
            config,
            Arc::new(TmuxAccounts::new(engine)),
        )
    }

    /// Conversation `c1` (Claude session `u1`), its turn `t1` on `account`,
    /// Claude Code running in `folder` (none: the worker's own).
    fn conversation(w: &Worker, account: (&str, &str), folder: Option<PathBuf>) {
        let mut s = crate::cli::sess::Sess::new("c1", "/home/dev/app");
        s.claude_session_id = Some("u1".into());
        s.account = Some(SessAccount {
            id: account.0.into(),
            source: account.1.into(),
        });
        s.config_dir = folder;
        s.turn = Some(crate::cli::sess::Turn::new("t1", 1));
        w.world().sessions.insert("c1".into(), s);
    }

    fn request() -> Headers {
        Headers::from([("x-claude-code-session-id".to_string(), "u1".to_string())])
    }

    /// A 429 the subscription backend rejected: the weekly limit.
    fn limit_answer() -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in [
            (crate::limits::UNIFIED_STATUS, "rejected"),
            (crate::limits::UNIFIED_CLAIM, "seven_day"),
        ] {
            headers.insert(name, HeaderValue::from_static(value));
        }
        headers
    }

    /// What the turn's end reported: its reason, the failure's details, and
    /// the row's.
    async fn ended(w: &Arc<Worker>) -> (String, Value, Value) {
        record_calls(w);
        w.end_turn("c1", "completed", json!({}), false).await;
        let calls = calls(w);
        let find = |function: &str| {
            calls
                .iter()
                .find(|(f, _)| f == function)
                .map(|(_, p)| p.clone())
                .unwrap_or_else(|| panic!("no {function} in {calls:?}"))
        };
        let report = find("harness::turn::report");
        let row = find("session::append");
        assert_eq!(report["status"], "failed");
        (
            report["reason"].as_str().unwrap().to_string(),
            report["failure"]["details"].clone(),
            row["custom"]["data"]["details"].clone(),
        )
    }

    #[tokio::test]
    async fn the_gateway_names_a_time_but_no_account_even_on_a_second_read() {
        let root = tempfile::tempdir().unwrap();
        let w = limit_worker(root.path(), false);
        conversation(
            &w,
            ("personal", "global"),
            Some(root.path().join("accounts/team")),
        );
        let mut entry = api_error(
            "API Error: Request rejected (429) · Busy (retry after 1h2m41s)",
        );
        entry["error"] = json!("rate_limit");
        entry["timestamp"] = json!("2026-01-01T00:00:00.123Z");
        let expected = json!({ "usage_limit": true, "resets_at_ms": 1_767_229_361_123u64 });
        entry["message"]["id"] = json!("streamed");
        w.with("c1", |s| s.streamed.insert("streamed".into()));
        for child in [false, true] {
            if child {
                w.handle_child_entry("c1", &entry).await;
            } else {
                w.on_assistant("c1", &entry).await;
            }
            let failure = w.with("c1", |s| s.failure.clone()).flatten().unwrap();
            assert_eq!(
                failure.report(),
                json!({ "code": "llm.usage_limit", "retryable": false, "details": expected })
            );
            let proxy = Failure::Limit {
                account: None,
                folder: None,
                window: Some("week"),
                resets_at_ms: None,
            };
            assert!(failure.yields_to(&proxy));
            assert!(!proxy.yields_to(&failure));
        }
        let (reason, details, row) = ended(&w).await;
        assert_eq!(
            reason,
            "The gateway has no room for this request right now."
        );
        assert_eq!(details, expected);
        assert_eq!(row, expected);
    }

    #[test]
    fn only_a_long_final_pause_on_a_rate_limit_counts() {
        let mut entry = json!({"error": "rate_limit", "timestamp": "1970-01-01T00:00:00.000Z"});
        for (tail, ms) in [
            ("retry after 3761", 3_761_000),
            ("(retry after 3761s)", 3_761_000),
            ("[retry after 2m0s]", 120_000),
            ("retry after 1h0m0s", 3_600_000),
            ("retry after 2m1.5s", 121_500),
            ("retry after 2m300ms", 120_300),
            ("Busy (retry after 2m0s)\n", 120_000),
        ] {
            assert_eq!(
                Failure::from_api(&entry, tail.into()),
                Failure::GatewayLimit { resets_at_ms: ms }
            );
        }
        for tail in [
            "41s",
            "1.5s",
            "300ms",
            "119.999s",
            "2m) later",
            "2m later",
            "2m0",
            "2m2m",
            "2m)",
            "2m💬",
            "769h",
            "18446744073709551615h",
            "9999999999999999999999",
        ] {
            let failure = Failure::from_api(&entry, format!("Busy, retry after {tail}"));
            assert_eq!(failure.code(), RATE_LIMITED_CODE, "{tail}");
        }
        entry["error"] = json!("server_error");
        assert_eq!(
            Failure::from_api(&entry, "retry after 2m".into()).code(),
            PROVIDER_DOWN_CODE
        );
    }

    // Prevents: the turn of a conversation switched to the global account,
    // still running in another account's folder (its move waits for a turn
    // that may restart it), blaming the global account for the folder's
    // limit, and the Chat offering to leave the one account that was fine.
    #[tokio::test]
    async fn a_limit_names_the_account_of_the_folder_claude_code_sent_it_from() {
        let root = tempfile::tempdir().unwrap();
        let w = limit_worker(root.path(), false);
        let team = root.path().join("accounts/team");
        conversation(&w, ("personal", "global"), Some(team.clone()));
        let signer = AccountSigner::new(w.clone(), w.accounts.clone());
        // Not pinned: sent as Claude Code signed it, in team's folder.
        assert_eq!(signer.sign(&request()).await, Signing::AsSent);
        signer.answered(&request(), 429, &limit_answer());
        // Named at the turn's end, from the folder the session ran in.
        assert!(matches!(
            w.with("c1", |s| s.failure.clone()).flatten(),
            Some(Failure::Limit { account: None, folder: Some(ref dir), .. }) if *dir == team
        ));
        let (reason, details, row) = ended(&w).await;
        assert_eq!(
            reason,
            "The Claude Code account team reached its usage limit."
        );
        assert_eq!(details["account"], "team");
        assert_eq!(details["window"], "week");
        assert_eq!(row["account"], "team");

        // In the worker's own folder (the slot): the account global now.
        conversation(&w, ("personal", "global"), None);
        signer.answered(&request(), 429, &limit_answer());
        let (reason, details, _) = ended(&w).await;
        assert_eq!(
            reason,
            "The Claude Code account personal reached its usage limit."
        );
        assert_eq!(details["account"], "personal");
    }

    // Prevents: the old global account blamed for a limit in the slot right
    // after a switch, from the id the accounts keep a while.
    #[tokio::test]
    async fn a_global_switch_between_two_limits_names_the_new_global_account() {
        let root = tempfile::tempdir().unwrap();
        let global = Arc::new(std::sync::Mutex::new("personal"));
        let w = limit_worker_with(root.path(), false, global.clone());
        conversation(&w, ("personal", "global"), None);
        let signer = AccountSigner::new(w.clone(), w.accounts.clone());
        signer.answered(&request(), 429, &limit_answer());
        let (reason, ..) = ended(&w).await;
        assert_eq!(
            reason,
            "The Claude Code account personal reached its usage limit."
        );
        // The global id is kept a while for other callers.
        assert_eq!(w.accounts.global().await.unwrap(), "personal");
        // A switch: the slot holds team's sign-in now, and Claude Code,
        // still there, hits team's limit.
        *global.lock().unwrap() = "team";
        conversation(&w, ("personal", "global"), None);
        signer.answered(&request(), 429, &limit_answer());
        let (reason, details, row) = ended(&w).await;
        assert_eq!(
            reason,
            "The Claude Code account team reached its usage limit."
        );
        assert_eq!(details["account"], "team");
        assert_eq!(row["account"], "team");
    }

    // Prevents: a request the proxy signed with the pinned account's token
    // named after whichever account the folder holds.
    #[tokio::test]
    async fn a_limit_on_a_request_the_proxy_signed_names_the_pinned_account() {
        let root = tempfile::tempdir().unwrap();
        let w = limit_worker(root.path(), false);
        // Pinned to team, Claude Code still in the slot (personal's sign-in).
        conversation(&w, ("team", "project"), None);
        let signer = AccountSigner::new(w.clone(), w.accounts.clone());
        assert_eq!(signer.sign(&request()).await, Signing::Bearer("t".into()));
        signer.answered(&request(), 429, &limit_answer());
        // Named as it is refused: no folder to ask about.
        assert!(matches!(
            w.with("c1", |s| s.failure.clone()).flatten(),
            Some(Failure::Limit { account: Some(ref account), folder: None, .. }) if account == "team"
        ));
        let (reason, details, row) = ended(&w).await;
        assert_eq!(
            reason,
            "The Claude Code account team reached its usage limit."
        );
        assert_eq!(details["account"], "team");
        assert_eq!(row["account"], "team");
    }

    // Prevents: a wrong name when nothing says which account the folder
    // holds (a folder of its own, tmux away): the limit names none.
    #[tokio::test]
    async fn a_limit_from_a_folder_no_account_is_known_to_hold_names_none() {
        for (down, folder) in [(false, "elsewhere"), (true, "accounts/team")] {
            let root = tempfile::tempdir().unwrap();
            let w = limit_worker(root.path(), down);
            conversation(&w, ("personal", "global"), Some(root.path().join(folder)));
            let signer = AccountSigner::new(w.clone(), w.accounts.clone());
            signer.answered(&request(), 429, &limit_answer());
            let (reason, details, row) = ended(&w).await;
            assert_eq!(reason, "The Claude Code account reached its usage limit.");
            assert_eq!(details, json!({ "usage_limit": true, "window": "week" }));
            assert!(row.get("account").is_none(), "{row}");
        }
    }
}
