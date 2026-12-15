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
//! global account moves sign-ins under a session in a turn (tmux does not
//! wait for background sessions), and the session moves to its account's
//! folder only at the next turn; a turn that follows what already runs in
//! Claude Code (a prompt typed in the terminal, a card's answer) starts
//! nothing, so a new account waits for the next turn that types; and a
//! `harness.config_dir` of its own may hold any sign-in. When the folder
//! holds the account, the token is that same account's. Never another
//! account's token: when tmux cannot give it, the request is refused,
//! Claude Code shows the error and the turn fails.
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
//! A refusal also marks the folder it came from on the conversation
//! (`limit_seen_in`), until a request of the conversation goes through or it
//! moves to another folder. Claude Code lists a session that shows its
//! limit as `blocked`, which reads as busy, so the move to another account
//! the limit card offers would wait for ever while every message went to
//! the exhausted account again. A session in the marked folder that Claude
//! Code lists `idle` and waiting on nothing (no `waitingFor`), whose screen
//! is at the prompt, with no card of the worker's open and no background
//! shell or monitor of it running, is therefore not busy for a restart
//! ([`Worker::held_by_usage_limit`], `ensure_claude`).
//!
//! What the mark accepts: any request of the conversation that goes through
//! ends it, a sub-agent's too (one that went through while the main thread
//! was refused costs one more refused message before the move); it is not
//! saved, so after a restart of the worker the next refused message marks
//! it again; and the folder is the one the conversation runs in when the
//! answer comes, not when the request left (they differ only for a request
//! still out while a move ends its session).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::future::BoxFuture;
use hyper::header::HeaderMap;
use llm_router::types::events::UsageWindow;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::accounts::{AccountError, AccountSource, same_folder};
use crate::cli::bg;
use crate::cli::config::Config;
use crate::cli::proxy::{Headers, Signer, Signing};
use crate::cli::worker::Worker;

/// `account.source` of a turn on the global account.
pub const GLOBAL_SOURCE: &str = "global";
/// The turn failure codes the Chat reads (chat-projects §4.2, D147).
pub const USAGE_LIMIT_CODE: &str = "llm.usage_limit";
pub const UNKNOWN_ACCOUNT_CODE: &str = "harness.unknown_account";
pub const ACCOUNT_UNAVAILABLE_CODE: &str = "harness.accounts_unavailable";
pub const API_ERROR_CODE: &str = "llm.generation_failed";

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
    /// tmux gave no token for the conversation's account.
    Account {
        account: String,
        unknown: bool,
        message: String,
    },
    /// Claude Code wrote an API error in its transcript.
    Api { message: String },
}

impl Failure {
    /// A failure noticed later replaces this one only when it says more: a
    /// limit or an account the proxy saw beats the error text Claude Code
    /// wrote about it.
    pub fn yields_to(&self, later: &Failure) -> bool {
        matches!(self, Failure::Api { .. }) || !matches!(later, Failure::Api { .. })
    }

    pub fn code(&self) -> &'static str {
        match self {
            Failure::Limit { .. } => USAGE_LIMIT_CODE,
            Failure::Account { unknown: true, .. } => UNKNOWN_ACCOUNT_CODE,
            Failure::Account { .. } => ACCOUNT_UNAVAILABLE_CODE,
            Failure::Api { .. } => API_ERROR_CODE,
        }
    }

    /// What the turn's end says, for `harness::turn::report`.
    pub fn reason(&self) -> String {
        match self {
            Failure::Limit { account, .. } => match account {
                Some(account) => {
                    format!("The Claude Code account {account} reached its usage limit.")
                }
                None => "The Claude Code account reached its usage limit.".to_string(),
            },
            Failure::Account { message, .. } => message.clone(),
            Failure::Api { message } => message.clone(),
        }
    }

    /// Whether a later send may succeed as it is.
    pub fn retryable(&self) -> bool {
        matches!(
            self,
            Failure::Api { .. } | Failure::Account { unknown: false, .. }
        )
    }

    /// What the code alone does not say: the limit's window, reset and
    /// account, or the account that is gone.
    fn details(&self) -> Option<Value> {
        match self {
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
            Failure::Api { message } => data["detail"] = json!(message),
            Failure::Limit { .. } => {}
        }
        json!({ "custom_type": "error", "data": data })
    }
}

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
            self.worker
                .with(&id, |s| s.limit_seen_in = Some(folder.clone()));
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
                s.limit_seen_in = None;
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
        let slot = crate::cli::folder::is_slot(dir)
            || (self.config.config_dir_env.is_none() && same_folder(dir, &self.config.config_dir));
        self.accounts
            .account_in((!slot).then_some(dir))
            .await
            .inspect_err(|error| {
                tracing::debug!(folder = %dir.display(), %error, "the account of a Claude Code folder could not be named")
            })
            .ok()
            .flatten()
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

    /// Whether the background session `bg` of the conversation `id`, in
    /// the folder of `config`, only shows its account's usage limit, which
    /// Claude Code lists as a `blocked` job that waits on nobody: a restart
    /// may stop it (a move to the account the person picked, say). Only
    /// when the proxy saw a request of the conversation from that folder
    /// refused for that limit (and none go through since); no card of the
    /// worker's (a hook's question or permission, a terminal dialog) is
    /// open, and no dialog is on the screen without one yet; no background
    /// shell or monitor of it runs (the stop would end it); the screen of
    /// its attached terminal, if any, is at the prompt; and Claude Code
    /// lists it `idle` (not working, nor busy in a turn) and waiting on
    /// nothing (no `waitingFor`: a dialog open, a permission).
    pub async fn held_by_usage_limit(&self, id: &str, config: &Config, bg: &str) -> bool {
        let limited = self.with(id, |s| {
            s.limit_seen_in
                .as_deref()
                .is_some_and(|dir| same_folder(dir, &config.config_dir))
                && s.asks.is_empty()
                && s.term_card.is_none()
                && s.dialog_since.is_none()
                && s.hooks_in_flight == 0
                && !s.background.busy()
        });
        if limited != Some(true) {
            return false;
        }
        // What the attached terminal shows: drawn already, so read at once.
        if self
            .pane(id)
            .filter(|p| p.id == bg && p.alive())
            .is_some_and(|p| !crate::cli::pane::idle_screen(&p.screen()))
        {
            return false;
        }
        // Listed again only for a marked session: its status and what it
        // waits for, which the busy check does not keep.
        match bg::find(config, bg).await {
            Ok(Some(row))
                if row.status.as_deref() == Some("idle")
                    && row.waiting_for.as_deref().is_none_or(str::is_empty) =>
            {
                tracing::info!(session = %id, bg, "Claude Code only shows the account's usage limit: the session does not hold a restart");
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::TmuxAccounts;
    use crate::accounts::testing::{FakeEngine, in_one_hour, tmux_error};
    use crate::cli::worker::tests_support::{calls, record_calls};
    use hyper::header::HeaderValue;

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
        };
        assert_eq!(
            api.report(),
            json!({ "code": "llm.generation_failed", "retryable": true })
        );
    }

    #[test]
    fn what_the_proxy_saw_beats_what_claude_code_wrote() {
        let api = Failure::Api {
            message: "API Error".into(),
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
        assert_eq!(
            w.with("c1", |s| s.limit_seen_in.clone()).flatten(),
            Some(team.clone())
        );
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
        // The folder is marked all the same: the session there shows a limit.
        assert_eq!(
            w.with("c1", |s| s.limit_seen_in.clone()).flatten(),
            Some(w.config.config_dir.clone())
        );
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

    // Prevents: a session held for ever by a limit that no longer stands.
    #[tokio::test]
    async fn a_request_that_goes_through_ends_the_limit_mark() {
        let root = tempfile::tempdir().unwrap();
        let w = limit_worker(root.path(), false);
        conversation(&w, ("personal", "global"), None);
        let signer = AccountSigner::new(w.clone(), w.accounts.clone());
        signer.answered(&request(), 429, &limit_answer());
        // A new turn starts afresh, but the folder's limit still stands.
        w.with("c1", |s| s.failure = None);
        assert!(w.with("c1", |s| s.limit_seen_in.is_some()).unwrap());
        // A busy 429, or an error, changes nothing.
        signer.answered(&request(), 429, &HeaderMap::new());
        signer.answered(&request(), 500, &HeaderMap::new());
        assert!(w.with("c1", |s| s.limit_seen_in.is_some()).unwrap());
        signer.answered(&request(), 200, &HeaderMap::new());
        assert!(w.with("c1", |s| s.limit_seen_in.is_none()).unwrap());
        assert!(w.with("c1", |s| s.failure.is_none()).unwrap());
    }
}
