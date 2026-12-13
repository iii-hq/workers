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
        self.worker
            .world()
            .sessions
            .values()
            .find(|s| s.parent.is_none() && s.claude_session_id.as_deref() == Some(claude.as_str()))
            .map(|s| (s.session_id.clone(), s.account.clone()))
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
}
