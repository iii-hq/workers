//! "Switch now" (harness-hub D393–D395): a conversation moved to its
//! account at once, the stop half of `set_default { now }`, and the Chat's
//! conversations named among the sessions a switch of the default account
//! waits for. Claude Code's accounts only: what holds a switch is the Chat
//! harness's to stop (`<namespace>::accounts::switch-now`,
//! `<namespace>::accounts::stop-holders`, provider-claude-code), and tmux
//! moves the sign-ins.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::calls::{self, CallError};
use super::wire::{SwitchNowRequest, SwitchNowResponse, SwitchNowState, SwitchStopped};
use super::{
    Served, call_failed, invalid_input, not_supported, owner_error, owner_unavailable, refused,
    runs, served, tmux, unknown_account,
};
use crate::accounts::Resolved;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::III;

/// A Chat harness's "Switch now" of one conversation.
pub(crate) fn switch_now_fn(namespace: &str) -> String {
    format!("{namespace}::accounts::switch-now")
}

/// A Chat harness's stop of what holds a switch to an account.
pub(crate) fn stop_holders_fn(namespace: &str) -> String {
    format!("{namespace}::accounts::stop-holders")
}

/// A Chat harness's conversations.
pub(crate) fn sessions_list_fn(namespace: &str) -> String {
    format!("{namespace}::sessions::list")
}

/// How long a Chat harness's list of its conversations may take: the
/// answer it goes with (`list`, `set_default`) waits for it. Past it, the
/// rows stay as tmux gave them.
const SESSIONS_MS: u64 = 1_500;

/// `harness::accounts::switch_now` (D393): the Chat harness that runs the
/// conversation stops what holds a move (its answer, its sub-agents, then
/// its agent with its background commands) and starts it again, idle, on
/// the account the conversation is to run on. An error before its agent
/// stops leaves the conversation where it was (one while stopping may have
/// stopped its answer or some sub-agents already). A start on the account
/// that fails after that leaves it on the account, its agent stopped
/// (`failed`): its next message, or "Switch now" again, starts it there.
pub(super) async fn switch_now(
    deps: &Deps,
    request: SwitchNowRequest,
) -> Result<SwitchNowResponse, HarnessError> {
    let what = "move a conversation to its account now";
    let conversation = request.conversation.trim();
    if conversation.is_empty() {
        return Err(invalid_input(
            "`conversation` names the Chat conversation (its session id) to move.",
        ));
    }
    if let Served::Owner(owned) = served(deps, &request.harness, what).await? {
        // Its agents start on the account at each turn: nothing waits (D471).
        return Err(not_supported(&owned.info.name, what));
    }
    let stored = deps
        .session()
        .await
        .stored(conversation)
        .await
        .map_err(|error| {
            owner_unavailable(format!(
                "The conversation could not be read ({error}): try again."
            ))
        })?;
    let Some(stored) = stored else {
        return Err(refused(
            "unknown_target",
            format!("There is no conversation {conversation:?}: it may have been deleted."),
        ));
    };
    let harness = stored
        .harness
        .as_deref()
        .map(str::trim)
        .filter(|harness| !harness.is_empty())
        .unwrap_or(III)
        .to_string();
    // iii's own turns take the account as each starts: nothing to move.
    if harness == III {
        let account =
            match crate::accounts::resolve_foreign(deps, conversation, crate::accounts::PROVIDER)
                .await
            {
                Resolved::Account(account) => Some(account.id),
                _ => None,
            };
        return Ok(SwitchNowResponse {
            state: SwitchNowState::Unchanged,
            account,
            stopped: SwitchStopped::default(),
        });
    }
    if !runs(deps, tmux::CLAUDE_CODE).await.contains(&harness) {
        return Err(refused(
            "not_supported",
            format!(
                "The agent {harness:?} doesn't run on Claude Code's accounts: nothing to move."
            ),
        ));
    }
    let account =
        match crate::accounts::resolve_foreign(deps, conversation, crate::accounts::PROVIDER).await
        {
            Resolved::Account(account) => account,
            Resolved::Unknown(account) => return Err(unknown_account(&account.id)),
            Resolved::None => {
                return Err(owner_error(tmux::LIST_ID, CallError::Absent));
            }
            Resolved::Unavailable(detail) => {
                return Err(owner_unavailable(format!(
                    "The conversation's account could not be decided now ({detail}): try again."
                )));
            }
        };
    let function_id = switch_now_fn(&harness);
    let payload = json!({ "session_id": conversation, "account": account.public() });
    match calls::call(&deps.iii, &function_id, payload, super::SWITCH_MS).await {
        Ok(answer) => super::parse(&function_id, answer),
        Err(CallError::Absent) => Err(refused(
            "not_supported",
            format!("The worker of {harness:?} on this engine has no {function_id}: update it."),
        )),
        // Its `unknown_target` is an account it doesn't know.
        Err(CallError::Refused(object)) if object["code"] == "unknown_target" => {
            Err(unknown_account(&account.id))
        }
        Err(error) => Err(call_failed(
            &format!("The worker of {harness:?}"),
            &function_id,
            error,
        )),
    }
}

/// The Chat harnesses on Claude Code's accounts but iii: the namespaces
/// whose functions stop and list their conversations.
async fn chat_harnesses(deps: &Deps) -> Vec<String> {
    let mut found = runs(deps, tmux::CLAUDE_CODE).await;
    found.retain(|harness| harness != III);
    found
}

/// `set_default { now }` (D394), once tmux answered `waiting` (`answer`).
/// Only when everything the switch waits for is the Chat's (no pane in
/// `waiting_for`, each of `waiting_for_sessions` a Chat conversation), the
/// Chat harness that runs each of them stops what holds the switch in
/// those conversations only (`stop-holders { account, conversations }`),
/// and tmux's list is read again, a few times, until the switch went
/// through. Anything else that holds it (a terminal, a pane, a
/// conversation that went to work after the stop, which the person was
/// not shown) stops nothing: the answer is `waiting`, and says what holds
/// it. A newer choice of the default account (another `set_default`, a
/// rule) that replaced this one ends it: `replaced`, nothing more stops.
/// Bounded by `until`.
pub(super) async fn stop_and_ask_again(
    deps: &Deps,
    account: &str,
    mut answer: Value,
    until: Instant,
) -> Result<Value, HarnessError> {
    let left = |until: Instant| until.saturating_duration_since(Instant::now());
    let mut rows = waiting_rows(&answer);
    let named = name_conversations(deps, &mut rows, until).await;
    if !only_the_chats(&answer, &rows) {
        tracing::info!(
            account,
            "set_default now: something the Chat doesn't run holds the switch; nothing stops"
        );
        return Ok(answer);
    }
    let shown: BTreeSet<String> = named.iter().map(|(_, c)| c.clone()).collect();
    let mut by_harness: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (harness, conversation) in named {
        by_harness.entry(harness).or_default().push(conversation);
    }
    for (harness, conversations) in by_harness {
        let function_id = stop_holders_fn(&harness);
        let ms = left(until).as_millis() as u64;
        if ms == 0 {
            return Ok(answer);
        }
        let payload = json!({ "account": account, "conversations": conversations });
        match calls::call(&deps.iii, &function_id, payload, ms).await {
            Ok(stopped) => {
                tracing::info!(harness, account, stopped = %stopped, "set_default now: what held the switch stopped")
            }
            Err(CallError::Absent) => {
                tracing::info!(
                    harness,
                    "set_default now: this Chat harness can't stop what holds a switch (an older worker)"
                )
            }
            Err(error) => {
                tracing::warn!(
                    harness,
                    ?error,
                    "set_default now: what holds the switch could not be stopped"
                )
            }
        }
    }
    for pause in deps.accounts_facade.timings().now_again.clone() {
        if left(until) <= pause {
            break;
        }
        tokio::time::sleep(pause).await;
        let ms = left(until).as_millis() as u64;
        // Read only: tmux asked to switch again would take it for a new
        // choice, over a newer one made meanwhile (PR #2476 review).
        let listed = match calls::call(&deps.iii, tmux::LIST_ID, json!({}), ms).await {
            Ok(listed) => listed,
            Err(error) => {
                tracing::warn!(?error, "set_default now: tmux's list was not read again");
                return Ok(answer);
            }
        };
        let Ok(snapshot) = serde_json::from_value::<tmux::Snapshot>(listed.clone()) else {
            tracing::warn!("set_default now: tmux's list could not be read");
            return Ok(answer);
        };
        answer = match where_the_switch_is(account, &answer, &snapshot, &listed) {
            Ok(Some(waiting)) => waiting,
            Ok(None) => return Ok(switched(account, &answer)),
            Err(replaced) => return Err(replaced),
        };
        // Read again only while what holds it is what was stopped (it may
        // take tmux a moment to see it idle); anything new is not stopped.
        let mut rows = waiting_rows(&answer);
        let named = name_conversations(deps, &mut rows, until).await;
        if !only_the_chats(&answer, &rows) || named.iter().any(|(_, c)| !shown.contains(c)) {
            tracing::info!(
                account,
                "set_default now: something new holds the switch; it is not stopped"
            );
            return Ok(answer);
        }
    }
    Ok(answer)
}

/// Where the switch to `account` is, as tmux's list (`listed`) says:
/// still waiting (`Some`, in the shape of tmux's `global` answer, with
/// `first`'s counts), gone through (`None`), or replaced by a newer choice
/// (the refusal `replaced`: the default account now, and the one a switch
/// waits to make it, if any).
fn where_the_switch_is(
    account: &str,
    first: &Value,
    snapshot: &tmux::Snapshot,
    listed: &Value,
) -> Result<Option<Value>, HarnessError> {
    let pending = snapshot.pending_account();
    if pending == Some(account) {
        let pending = &listed["pending_global"];
        return Ok(Some(json!({
            "state": "waiting",
            "global": snapshot.global,
            "following": first["following"],
            "restarted": first["restarted"],
            "after_turn": first["after_turn"],
            "waiting_for": pending["waiting_for"],
            "waiting_for_sessions": pending["waiting_for_sessions"],
            "sessions_error": pending["sessions_error"],
        })));
    }
    if pending.is_none() && snapshot.global == account {
        return Ok(None);
    }
    let name = |id: &str| {
        snapshot
            .account(id)
            .map(|found| found.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| id.to_string())
    };
    let message = match pending {
        Some(newer) => format!(
            "A newer choice replaced this one before it went through: the switch waits to make {} the default account now. Nothing more was stopped.",
            name(newer)
        ),
        None => format!(
            "A newer choice replaced this one before it went through: {} is the default account now. Nothing more was stopped.",
            name(&snapshot.global)
        ),
    };
    tracing::info!(
        account,
        default = %snapshot.global,
        pending = pending.unwrap_or("-"),
        "set_default now: a newer choice replaced this switch"
    );
    Err(HarnessError::rejected(
        "replaced",
        message,
        json!({ "default": snapshot.global, "pending": pending }),
    ))
}

/// tmux's `global` answer for the switch to `account` that went through
/// while it was read again, with `first`'s counts.
fn switched(account: &str, first: &Value) -> Value {
    json!({
        "state": "switched",
        "global": account,
        "following": first["following"],
        "restarted": [],
        "after_turn": [],
        "waiting_for": [],
        "waiting_for_sessions": [],
    })
}

/// Whether all that `answer`'s switch waits for is the Chat's
/// conversations (`rows`, named): no pane, and no session it doesn't run.
fn only_the_chats(answer: &Value, rows: &[Value]) -> bool {
    let panes = answer["waiting_for"]
        .as_array()
        .is_some_and(|panes| !panes.is_empty());
    !panes && !rows.is_empty() && rows.iter().all(|row| row.get("conversation").is_some())
}

fn waiting_rows(answer: &Value) -> Vec<Value> {
    answer["waiting_for_sessions"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// D395: the Chat's conversations among the sessions a switch waits for
/// (tmux's `waiting_for_sessions`), named with what the "Switch now"
/// confirmation lists: `conversation` (its session id), `answering`,
/// `sub_agents`, `commands`. A session is the conversation's when its
/// background id or Claude Code session id is the one its Chat harness
/// lists. Rows of anything else (a terminal, a `claude --bg` by hand) stay
/// as tmux gave them, and so do all of a harness's when it doesn't answer
/// within [`SESSIONS_MS`], or by `until` (the bound of the answer it goes
/// with): with no time left, none is named. Answers the harness and
/// conversation of each row named.
pub(super) async fn name_conversations(
    deps: &Deps,
    rows: &mut [Value],
    until: Instant,
) -> Vec<(String, String)> {
    let left = || until.saturating_duration_since(Instant::now());
    if rows.is_empty() || left().is_zero() {
        return Vec::new();
    }
    let Ok(harnesses) = tokio::time::timeout(left(), chat_harnesses(deps)).await else {
        tracing::debug!("the Chat harnesses were not found in time to name a switch's sessions");
        return Vec::new();
    };
    let ms = (left().as_millis() as u64).min(SESSIONS_MS);
    if ms == 0 {
        return Vec::new();
    }
    let lists = futures_util::future::join_all(harnesses.iter().map(|harness| async move {
        let function_id = sessions_list_fn(harness);
        match calls::call(&deps.iii, &function_id, json!({}), ms).await {
            Ok(answer) => answer["sessions"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|listed| (harness.clone(), listed.clone()))
                .collect(),
            Err(error) => {
                tracing::debug!(
                    harness,
                    ?error,
                    "a Chat harness did not list its conversations"
                );
                Vec::new()
            }
        }
    }))
    .await;
    let listed: Vec<(String, Value)> = lists.into_iter().flatten().collect();
    let mut found_in = Vec::new();
    for row in rows.iter_mut() {
        let named = |field: &str| row[field].as_str().filter(|value| !value.is_empty());
        let (id, session) = (named("id"), named("session_id"));
        let Some((harness, found)) = listed.iter().find(|(_, listed)| {
            id.is_some_and(|id| listed["background_id"].as_str() == Some(id))
                || session.is_some_and(|s| listed["claude_session_id"].as_str() == Some(s))
        }) else {
            continue;
        };
        let Some(conversation) = found["session_id"].as_str() else {
            continue;
        };
        found_in.push((harness.clone(), conversation.to_string()));
        row["conversation"] = json!(conversation);
        row["answering"] = json!(found["turn_id"].is_string());
        for field in ["sub_agents", "commands"] {
            if let Some(count) = found[field].as_u64() {
                row[field] = json!(count);
            }
        }
    }
    found_in
}

/// [`name_conversations`] for a switch's `pending` (tmux's
/// `pending_global`), as `harness::accounts::list` shows it.
pub(super) async fn name_pending(deps: &Deps, pending: &mut Option<Value>) {
    let Some(rows) = pending
        .as_mut()
        .and_then(|pending| pending.get_mut("waiting_for_sessions"))
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    let until = Instant::now() + Duration::from_millis(SESSIONS_MS);
    name_conversations(deps, rows, until).await;
}

/// The bound of the whole of a `set_default { now }`: within the client's.
pub(super) fn now_until(deps: &Deps, started: Instant) -> Instant {
    started + deps.accounts_facade.timings().now_within
}
