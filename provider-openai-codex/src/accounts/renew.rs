//! A sign-in renewed by the CLI it belongs to (D310): `codex app-server`, told
//! to look at its account with a new token, writes its own `auth.json`.
//! Nothing here reads a refresh token.
//!
//! OpenAI takes a refresh token once: a CLI that is ended between asking for
//! another and writing it down loses the sign-in. With a token that ran out it
//! asks as it starts, before it is told anything. So from its start on it is
//! told to go by the end of its input, on which it finishes what it began and
//! leaves, and gets a signal only when it still hasn't. Never once this worker
//! stops: it is left to finish then, and whoever comes next waits for it as
//! for any Codex on the account.

use std::time::{Duration, Instant};

use iii_harness_accounts::wire::Refusal;
use iii_harness_accounts::{Accounts, Place};
use serde_json::{Value, json};
use tokio::time::timeout;

use super::file::{self, AuthFile};
use super::{Codex, Runs, locked, runs_on};

/// How long before its end a token is renewed. While it still runs, the turn
/// that found it so goes on with it.
pub const EARLY: i64 = 24 * 60 * 60;
/// How often at most, for one account.
const EVERY_MS: u64 = 60 * 60 * 1000;
/// How soon after a turn that found a token near its end another one tries: it
/// looks at every process first, and a Codex may run on the account all day.
pub const AGAIN: Duration = Duration::from_secs(5 * 60);
/// How long the CLI has before its input ends.
pub const WITHIN: Duration = Duration::from_secs(2 * 60);
/// How long it then has to go: after its answer, when nothing of it is under
/// way any more, and without one.
const GRACE: Duration = Duration::from_secs(5);
const LAST: Duration = Duration::from_secs(30);
/// And once this worker is told to stop, which has 30 s for all of it and waits
/// 20 s for this (`STOP_WITHIN` in `main.rs`, [`Clocks::act`]), at whatever
/// step it is. Then it is left to finish by itself.
///
/// [`Clocks::act`]: iii_harness_accounts::Clocks::act
pub const LAST_ON_STOP: Duration = Duration::from_secs(18);
/// More than all of it takes.
const LIMIT: Duration = Duration::from_secs(4 * 60);

/// Whether the CLI wasn't asked within the last hour.
async fn is_due(codex: &Codex, account: &str) -> bool {
    let asked = codex.notes.asked_to_renew(account).await;
    let now = crate::now_ms() as u64;
    asked.is_none_or(|asked| now.abs_diff(asked) >= EVERY_MS)
}

/// [`renew`], with nobody waiting for it.
pub fn in_the_background(accounts: Accounts<Codex>, place: Place, token: Option<String>) {
    {
        let mut tried = locked(&accounts.harness().tried);
        let last = tried.get(&place.account);
        if last.is_some_and(|last| last.elapsed() < AGAIN) {
            return;
        }
        tried.insert(place.account.clone(), Instant::now());
    }
    tokio::spawn(async move {
        if is_due(accounts.harness(), &place.account).await {
            let _ = renew(&accounts, &place, token).await;
        }
    });
}

/// Have the CLI put another token in place of `token`, unless it is there by
/// now. What came of it is in the account's file. An error when that isn't over
/// yet, and goes on, or something else has the account.
pub async fn renew(
    accounts: &Accounts<Codex>,
    place: &Place,
    token: Option<String>,
) -> Result<(), Refusal> {
    let act = {
        let (accounts, place) = (accounts.clone(), place.clone());
        async move {
            let came = ask_the_cli(&accounts, &place, token).await;
            tracing::info!(account = place.account, came, "a Codex sign-in to renew");
            Ok(())
        }
    };
    let account = &place.account;
    let renewed = accounts
        .with_account(account, "renewing its sign-in", LIMIT, act)
        .await;
    if let Err(refusal) = &renewed {
        tracing::info!(account, came = refusal.message, "a Codex sign-in to renew");
    }
    renewed
}

/// While nothing else touches the account. What it says is for the log.
pub(super) async fn ask_the_cli(
    accounts: &Accounts<Codex>,
    place: &Place,
    token: Option<String>,
) -> &'static str {
    let codex = accounts.harness();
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
    // What it would begin then may outlast the worker, killed or not.
    if timeout(Duration::ZERO, accounts.closed()).await.is_ok() {
        return "this worker stops";
    }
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
    let conversation = async {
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
    };
    let (grace, came) = tokio::select! {
        answered = timeout(codex.renew_within, conversation) => match answered {
            Ok(true) => (GRACE, "Codex could not renew it"),
            Ok(false) => (LAST, "Codex stopped before it renewed it"),
            Err(_) => (LAST, "Codex took too long to renew it"),
        },
        () = accounts.closed() => (LAST, "this worker stopped before Codex renewed it"),
    };
    let stops = async {
        accounts.closed().await;
        tokio::time::sleep(codex.on_stop).await;
    };
    tokio::select! {
        () = cli.stop(grace) => {}
        // Killed, it would lose the sign-in.
        () = stops => {}
    }
    match now(home).await != token {
        true => "Codex renewed it",
        false => came,
    }
}

/// The token in the account's file.
async fn now(home: &std::path::Path) -> Option<String> {
    match file::read(home).await {
        AuthFile::ChatGpt(chatgpt) => chatgpt.token(),
        _ => None,
    }
}
