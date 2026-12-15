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
//! The proxy also reads every answer: a 429 the subscription backend
//! rejected (the account's usage limit, [`crate::limits`]) ends the turn as
//! failed with `llm.usage_limit` and the account, which the Chat shows as its
//! limit card ("continue in another account", "try again").

use std::sync::Arc;

use futures::future::BoxFuture;
use hyper::header::HeaderMap;
use llm_router::types::events::UsageWindow;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::accounts::{AccountError, AccountSource};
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
        account: Option<String>,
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

/// Whether Claude Code's API error says its folder holds no sign-in at all
/// ("Not logged in · Please run /login"). Other sign-in errors ("Invalid
/// API key", a revoked token, any other `authentication_failed`) say the
/// sign-in there is wrong, not gone.
pub fn says_not_logged_in(message: &str) -> bool {
    message.to_lowercase().contains("not logged in")
}

/// What a conversation's failure says when its account became the global
/// one while it ran on that account's folder.
pub fn moved_to_global(account: &str) -> String {
    format!(
        "The Claude Code account {account} became the global account while this conversation ran on its own folder, so its sign-in moved to ~/.claude. Nothing needs signing in: your next message continues the conversation there."
    )
}

impl Worker {
    /// Claude Code's "Not logged in" in the conversation `id`, when its
    /// account became the global one while it ran on that account's folder:
    /// a switch of the global account moved the sign-in to the slot
    /// (`~/.claude`), where the conversation goes at its next message
    /// ([`Worker::account_folder`]). Told by asking tmux anew whether that
    /// account is global and the slot holds its sign-in. The sentence that
    /// says so; `None` for anything else (a sign-in that is really gone, or
    /// another sign-in error, keeps Claude Code's words). Nothing is
    /// retried: the person sends the next message.
    pub async fn signed_in_elsewhere(&self, id: &str, message: &str) -> Option<String> {
        if !says_not_logged_in(message) {
            return None;
        }
        let (account, dir) = self.with(id, |s| {
            (
                s.account.clone().filter(SessAccount::pinned),
                s.config_dir.clone(),
            )
        })?;
        let (account, dir) = (account?, dir?);
        if crate::cli::folder::is_slot(&dir) {
            return None;
        }
        match self.accounts.slot_signed_in(&account.id).await {
            Ok(true) => Some(moved_to_global(&account.id)),
            _ => None,
        }
    }

    /// The failure a turn of the conversation `id` ends on: `failure`, with
    /// [`Worker::signed_in_elsewhere`]'s words when it is Claude Code's "Not
    /// logged in" because a switch of the global account moved the sign-in.
    /// tmux is asked here, once the turn is over (Claude Code ends it right
    /// after the error), for at most [`SIGNED_IN_CHECK`]; past that, or for
    /// any other failure, it stays as it is.
    pub(crate) async fn turn_failure(&self, id: &str, failure: Failure) -> Failure {
        let Failure::Api { message } = &failure else {
            return failure;
        };
        if !says_not_logged_in(message) {
            return failure;
        }
        match tokio::time::timeout(SIGNED_IN_CHECK, self.signed_in_elsewhere(id, message)).await {
            Ok(Some(moved)) => Failure::Api { message: moved },
            _ => failure,
        }
    }
}

/// How long the end of a turn that failed on "Not logged in" waits for tmux
/// to tell whether the sign-in moved to the global slot (one call).
pub(crate) const SIGNED_IN_CHECK: std::time::Duration = std::time::Duration::from_secs(3);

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
            tracing::info!(session = %id, account = ?account.as_ref().map(|a| &a.id), "the Claude Code account reached its usage limit");
            self.fail(
                &id,
                Failure::Limit {
                    account: account.as_ref().map(|a| a.id.clone()),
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

#[cfg(test)]
mod tests {
    use super::*;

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
            window: None,
            resets_at_ms: None,
        };
        assert!(api.yields_to(&limit));
        assert!(!limit.yields_to(&api));
        assert!(limit.yields_to(&limit.clone()));
    }

    const NOT_LOGGED_IN: &str = "Not logged in · Please run /login";

    /// Other sign-in errors Claude Code shows: the sign-in on the folder is
    /// wrong, not gone, so they never read as a sign-in that moved.
    const OTHER_SIGN_IN_ERRORS: [&str; 4] = [
        "Invalid API key · Please run /login",
        "OAuth token revoked · Please run /login",
        "API Error: 401 {\"type\":\"error\",\"error\":{\"type\":\"authentication_error\",\"message\":\"Invalid bearer token\"}}",
        "Agent terminated early due to an API error (error type authentication_failed)",
    ];

    #[test]
    fn only_not_logged_in_says_the_sign_in_is_gone() {
        assert!(says_not_logged_in(NOT_LOGGED_IN));
        assert!(says_not_logged_in(
            "Agent terminated early due to an API error: Not logged in · Please run /login (error type authentication_failed)"
        ));
        for text in OTHER_SIGN_IN_ERRORS {
            assert!(!says_not_logged_in(text), "{text}");
        }
        assert!(!says_not_logged_in("API Error: 500 Internal server error"));
        assert!(!says_not_logged_in("Claude AI usage limit reached"));
    }

    /// A worker whose tmux names `global` the global account (Work and
    /// Personal, in `dir/accounts`), the global one signed in on the slot
    /// while `slot_signed_in`. tmux is asked each time: its calls are
    /// counted in the engine returned.
    fn worker_on(
        dir: &std::path::Path,
        global: &'static str,
        slot_signed_in: bool,
    ) -> (Arc<Worker>, crate::accounts::testing::FakeEngine) {
        use crate::accounts::testing::FakeEngine;
        use crate::accounts::{ACCOUNTS_LIST_FN, CREDENTIAL_FN, TmuxAccounts};
        let root = dir.join("accounts");
        let engine = FakeEngine::new(move |function_id, payload| match function_id {
            ACCOUNTS_LIST_FN => {
                let accounts: Vec<Value> = ["work", "personal"]
                    .iter()
                    .map(|id| {
                        let signed_in = *id != global || slot_signed_in;
                        json!({ "id": id, "dir": root.join(id), "signed_in": signed_in })
                    })
                    .collect();
                Ok(json!({ "global": global, "accounts": accounts }))
            }
            // A token cached from before says nothing of the slot now.
            CREDENTIAL_FN => Ok(json!({
                "account": payload["account"], "access_token": "at-fake",
                "expires_at_ms": 4_102_444_800_000u64
            })),
            other => panic!("unexpected call {other}"),
        });
        let config = crate::cli::worker::tests_support::worker(dir)
            .config
            .clone();
        let worker = Worker::with_accounts(
            iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
            config,
            Arc::new(TmuxAccounts::new(engine.clone())),
        );
        (worker, engine)
    }

    /// The conversation `c1`, pinned to Personal by its project, in a turn
    /// on Personal's folder (`on_folder`) or on the slot.
    fn pinned_to_personal(w: &Worker, dir: &std::path::Path, on_folder: bool) {
        let mut s = crate::cli::sess::Sess::new("c1", "/home/dev/acme-web");
        s.account = Some(SessAccount {
            id: "personal".into(),
            source: "project".into(),
        });
        s.config_dir = on_folder.then(|| dir.join("accounts/personal"));
        s.turn = Some(crate::cli::sess::Turn::new(
            "t1",
            crate::cli::util::now_ms(),
        ));
        w.world().sessions.insert("c1".into(), s);
    }

    fn api_error(text: &str) -> Value {
        json!({ "type": "assistant", "isApiErrorMessage": true,
            "message": { "role": "assistant", "content": [{ "type": "text", "text": text }] } })
    }

    fn failure(w: &Worker) -> String {
        w.with("c1", |s| s.failure.clone())
            .flatten()
            .unwrap()
            .reason()
    }

    /// The error read, then the turn's end right after it, as Claude Code
    /// writes them (`system/turn_duration` follows the error at once): the
    /// turn's report.
    async fn fails_with(w: &Arc<Worker>, text: &str) -> Value {
        crate::cli::worker::tests_support::record_calls(w);
        w.on_assistant("c1", &api_error(text)).await;
        w.end_turn("c1", "completed", json!({}), false).await;
        crate::cli::worker::tests_support::calls(w)
            .into_iter()
            .find(|(function, _)| function == "harness::turn::report")
            .map(|(_, payload)| payload)
            .expect("the turn ended")
    }

    /// The incident of 2026-12-15: Personal became global while a
    /// conversation pinned to it ran on its folder. Its "Not logged in"
    /// says the sign-in moved and that the next message continues; the
    /// failure stays an API error (no retry, no other code). tmux is asked
    /// where the turn ends on it, not while the entry is read, and the turn
    /// that ends right after the error ends with those words.
    #[tokio::test]
    async fn not_logged_in_after_the_account_became_global_says_where_it_went() {
        let dir = tempfile::tempdir().unwrap();
        let (w, engine) = worker_on(dir.path(), "personal", true);
        pinned_to_personal(&w, dir.path(), true);
        w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
        assert_eq!(failure(&w), NOT_LOGGED_IN, "noted as Claude Code said it");
        assert_eq!(
            engine.count(crate::accounts::ACCOUNTS_LIST_FN),
            0,
            "tmux not asked on the reading path"
        );

        let (w, engine) = worker_on(dir.path(), "personal", true);
        pinned_to_personal(&w, dir.path(), true);
        let report = fails_with(&w, NOT_LOGGED_IN).await;
        assert_eq!(report["status"], "failed");
        let reason = report["reason"].as_str().unwrap();
        assert_eq!(reason, moved_to_global("personal"));
        assert!(!reason.contains("/login"), "{reason}");
        assert_eq!(report["failure"]["code"], API_ERROR_CODE);
        assert_eq!(report["failure"]["retryable"], true);
        let row = crate::cli::worker::tests_support::calls(&w)
            .into_iter()
            .find(|(function, p)| {
                function == "session::append" && p["custom"]["custom_type"] == "error"
            })
            .map(|(_, p)| p)
            .unwrap();
        assert_eq!(row["custom"]["data"]["detail"], moved_to_global("personal"));
        assert_eq!(engine.count(crate::accounts::ACCOUNTS_LIST_FN), 1);
        assert_eq!(
            engine.count(crate::accounts::CREDENTIAL_FN),
            0,
            "no cached token"
        );
    }

    /// A failure that wins over the "Not logged in" before the turn ends (a
    /// limit the proxy saw) is what the turn ends on, and tmux is not asked.
    #[tokio::test]
    async fn a_failure_that_won_meanwhile_is_the_turns_and_tmux_is_not_asked() {
        let dir = tempfile::tempdir().unwrap();
        let (w, engine) = worker_on(dir.path(), "personal", true);
        pinned_to_personal(&w, dir.path(), true);
        crate::cli::worker::tests_support::record_calls(&w);
        w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
        let limit = Failure::Limit {
            account: Some("personal".into()),
            window: None,
            resets_at_ms: None,
        };
        w.with("c1", |s| s.failure = Some(limit.clone()));
        w.end_turn("c1", "completed", json!({}), false).await;
        let report = crate::cli::worker::tests_support::calls(&w)
            .into_iter()
            .find(|(function, _)| function == "harness::turn::report")
            .map(|(_, payload)| payload)
            .unwrap();
        assert_eq!(report["failure"]["code"], USAGE_LIMIT_CODE);
        assert_eq!(engine.count(crate::accounts::ACCOUNTS_LIST_FN), 0);
    }

    /// A stopped turn is cancelled whatever failed in it: tmux is not asked.
    #[tokio::test]
    async fn a_stopped_turn_does_not_ask_tmux() {
        let dir = tempfile::tempdir().unwrap();
        let (w, engine) = worker_on(dir.path(), "personal", true);
        pinned_to_personal(&w, dir.path(), true);
        crate::cli::worker::tests_support::record_calls(&w);
        w.on_assistant("c1", &api_error(NOT_LOGGED_IN)).await;
        w.end_turn("c1", "cancelled", json!({}), false).await;
        assert_eq!(
            crate::cli::worker::tests_support::turn_reports(&w),
            [("t1".to_string(), "cancelled".to_string())]
        );
        assert_eq!(engine.count(crate::accounts::ACCOUNTS_LIST_FN), 0);
    }

    /// Any other case keeps Claude Code's own words: the account is not the
    /// global one, the conversation already runs on the slot, the slot is
    /// not signed in (tmux says so now, whatever token was cached), or the
    /// error is another one (another sign-in error among them).
    #[tokio::test]
    async fn other_sign_in_errors_keep_claude_codes_words() {
        let dir = tempfile::tempdir().unwrap();
        let mut cases = vec![
            ("work", true, true, NOT_LOGGED_IN),
            ("personal", false, true, NOT_LOGGED_IN),
            ("personal", true, false, NOT_LOGGED_IN),
            (
                "personal",
                true,
                true,
                "API Error: 500 Internal server error",
            ),
        ];
        cases.extend(OTHER_SIGN_IN_ERRORS.map(|text| ("personal", true, true, text)));
        for (global, on_folder, slot_signed_in, text) in cases {
            let (w, _) = worker_on(dir.path(), global, slot_signed_in);
            pinned_to_personal(&w, dir.path(), on_folder);
            let why = format!(
                "global {global}, on its folder {on_folder}, slot signed in {slot_signed_in}: {text}"
            );
            assert_eq!(w.signed_in_elsewhere("c1", text).await, None, "{why}");
            let report = fails_with(&w, text).await;
            assert_eq!(report["reason"], text, "{why}");
        }
    }
}
