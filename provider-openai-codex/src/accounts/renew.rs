//! A sign-in renewed by the CLI it belongs to (D310): `codex app-server`, told
//! to look at its account with a new token, writes its own `auth.json`.
//! Nothing here reads a refresh token.

use std::time::Duration;

use iii_harness_accounts::{Accounts, Place};
use serde_json::{Value, json};
use tokio::time::timeout;

use super::file::{self, AuthFile};
use super::{Codex, Runs, runs_on};

/// How long before its end a token is renewed. While it still runs, the turn
/// that found it so goes on with it.
pub const EARLY: i64 = 24 * 60 * 60;
/// How often at most, for one account.
const EVERY_MS: u64 = 60 * 60 * 1000;
/// How long the CLI has for it, and then to go by itself.
pub const WITHIN: Duration = Duration::from_secs(30);
const GRACE: Duration = Duration::from_secs(5);

/// Whether the CLI wasn't asked within the last hour.
async fn is_due(codex: &Codex, account: &str) -> bool {
    let asked = codex.notes.asked_to_renew(account).await;
    let now = crate::now_ms() as u64;
    asked.is_none_or(|asked| now.abs_diff(asked) >= EVERY_MS)
}

/// [`renew`], with nobody waiting for it.
pub fn in_the_background(accounts: Accounts<Codex>, place: Place, token: Option<String>) {
    tokio::spawn(async move {
        if is_due(accounts.harness(), &place.account).await {
            renew(&accounts, &place, token).await;
        }
    });
}

/// Have the CLI put another token in place of `token`, unless it is there by
/// now. What came of it is in the account's file.
pub async fn renew(accounts: &Accounts<Codex>, place: &Place, token: Option<String>) {
    let (account, renewing) = (&place.account, (accounts.clone(), place.clone()));
    let act = async move {
        let (accounts, place) = renewing;
        Ok(ask_the_cli(accounts.harness(), &place, token).await)
    };
    match accounts
        .with_account(account, "renewing its sign-in", act)
        .await
    {
        Ok(came) => tracing::info!(account, came, "a Codex sign-in to renew"),
        Err(refusal) => {
            tracing::info!(account, came = refusal.message, "a Codex sign-in to renew");
        }
    }
}

/// While nothing else touches the account. What it says is for the log.
async fn ask_the_cli(codex: &Codex, place: &Place, token: Option<String>) -> &'static str {
    let Some(home) = &place.folder else {
        return "it has no folder";
    };
    if now(home).await != token {
        return "it is another one by now";
    }
    if !is_due(codex, &place.account).await {
        return "Codex was asked to renew it less than an hour ago";
    }
    // Two that renew it at the same time would have it refused.
    let (folder, named) = (home.clone(), codex.named);
    let runs = tokio::task::spawn_blocking(move || runs_on(&folder, named, true)).await;
    match runs.unwrap_or(Runs::Unknown) {
        Runs::Nothing => {}
        Runs::Something => return "Codex runs on it, and renews it by itself",
        Runs::Unknown => return "a Codex runs, and nobody can tell whether on it",
    }
    let Some(command) = codex.cli(place, &["app-server"]) else {
        return "Codex isn't installed";
    };
    codex.notes.asking_to_renew(&place.account).await;
    let Some(mut cli) = command.pipe() else {
        return "Codex didn't start";
    };
    let me =
        json!({ "name": crate::PROVIDER_ID, "title": "iii", "version": env!("CARGO_PKG_VERSION") });
    let asks = [
        json!({ "id": 1, "method": "initialize", "params": { "clientInfo": me } }),
        json!({ "method": "initialized" }),
        json!({ "id": 2, "method": "account/read", "params": { "refreshToken": true } }),
    ];
    let answered = timeout(codex.renew_within, async {
        for ask in asks {
            if cli.say(&ask.to_string()).await.is_err() {
                return false;
            }
        }
        while let Ok(Some(line)) = cli.hear().await {
            let line: Value = serde_json::from_str(&line).unwrap_or_default();
            if line["id"] == 2 {
                return true;
            }
        }
        false
    })
    .await;
    cli.stop(GRACE).await;
    match (now(home).await != token, answered) {
        (true, _) => "Codex renewed it",
        (_, Ok(true)) => "Codex could not renew it",
        (_, Ok(false)) => "Codex stopped before it renewed it",
        (_, Err(_)) => "Codex took too long to renew it",
    }
}

/// The token in the account's file.
async fn now(home: &std::path::Path) -> Option<String> {
    match file::read(home).await {
        AuthFile::ChatGpt(chatgpt) => chatgpt.token(),
        _ => None,
    }
}
