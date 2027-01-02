//! Whether an account has room again although every chat on it waits: its usage is read
//! now and then, away from the loop and from the locks a Stop needs.

use std::collections::HashMap;
use std::time::Duration;

use super::{Wait, decide, store};
use crate::accounts_facade::{REFRESH_MS, refresh_usage, tmux_holds};
use crate::child_report::{ChildTurn, read_child};
use crate::deps::Deps;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnStatus;

const MINUTE: i64 = 60_000;

#[derive(Default)]
pub(super) struct Readings {
    // By who runs the chats and their account: two agents can both call one "default".
    next: HashMap<(String, String), i64>,
    // Only model or group windows were available for this failed turn.
    scoped: HashMap<String, String>,
}

/// Reserve the next reading before asking, even if the worker never answers.
pub(super) fn schedule(deps: &Deps, waits: &[Wait], now: i64) -> Option<i64> {
    let mut readings = deps
        .limit_waits
        .readings
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let mut scoped = std::mem::take(&mut readings.scoped);
    let mut accounts = HashMap::<(&str, &str), Vec<&Wait>>::new();
    for wait in waits {
        let Some(id) = decide::reading_for(wait, now) else {
            continue;
        };
        let shown = &wait.shown;
        if let Some((session, turn)) = scoped.remove_entry(&shown.session_id)
            && turn == shown.turn_id
        {
            readings.scoped.insert(session, turn);
            continue;
        }
        let agent = shown.harness.as_deref().or(shown.provider.as_deref());
        let key = (agent.unwrap_or_default(), id);
        accounts.entry(key).or_default().push(wait);
    }
    let times = &mut readings.next;
    times.retain(|(agent, id), _| accounts.contains_key(&(agent.as_str(), id.as_str())));
    let mut next = None;
    let mut due = Vec::new();
    for ((agent, id), chats) in accounts {
        let first = chats.iter().map(|wait| wait.met_at_ms()).min()?;
        let at = times
            .entry((agent.into(), id.into()))
            .or_insert(first.saturating_add(2 * MINUTE));
        if *at <= now {
            let minutes = if now.saturating_sub(first) < 60 * MINUTE {
                5
            } else {
                15
            };
            *at = now + minutes * MINUTE;
            due.extend(
                chats
                    .into_iter()
                    .filter(|wait| wait.met_at_ms() <= now - 2 * MINUTE)
                    .cloned(),
            );
        }
        next = Some(next.map_or(*at, |other: i64| other.min(*at)));
    }
    if !due.is_empty() {
        let deps = deps.clone();
        tokio::spawn(async move { read(&deps, due).await });
    }
    next
}

// The wait keeps the id alone. Two families can both call an account "default".
async fn family(deps: &Deps, wait: &Wait) -> Option<String> {
    let shown = &wait.shown;
    let last = read_child(deps, &shown.session_id, None).await.ok()??;
    if last.turn_id() != shown.turn_id {
        return None;
    }
    let account = match last {
        ChildTurn::Iii(turn) if turn.status == TurnStatus::Failed => turn.account?,
        ChildTurn::Foreign(turn) if turn.status == TurnStatus::Failed => turn.account?,
        _ => return None,
    };
    if account.source == crate::accounts::AccountSource::Fallback
        || Some(&account.id) != shown.account.as_ref()
    {
        return None;
    }
    let family = account.family();
    crate::accounts_facade::is_family(family).then(|| family.to_owned())
}

pub(super) async fn read(deps: &Deps, due: Vec<Wait>) {
    let mut groups: HashMap<_, Vec<Wait>> = HashMap::new();
    for wait in due {
        let Some(family) = family(deps, &wait).await else {
            tracing::debug!(session_id = %wait.shown.session_id, "could not match a waiting chat to an account with usage");
            continue;
        };
        let id = if tmux_holds(&family) {
            None
        } else {
            wait.shown.account.clone()
        };
        groups.entry((family, id)).or_default().push(wait);
    }
    let reads = groups
        .into_iter()
        .map(|((family, id), waits)| async move { read_group(deps, &family, id, waits).await });
    futures_util::future::join_all(reads).await;
}

async fn read_group(deps: &Deps, family: &str, id: Option<String>, waits: Vec<Wait>) {
    let reading = refresh_usage(deps, family, id);
    let sessions = || {
        waits
            .iter()
            .map(|wait| wait.shown.session_id.as_str())
            .collect::<Vec<_>>()
    };
    let answer = match tokio::time::timeout(Duration::from_millis(REFRESH_MS), reading).await {
        Err(_) => {
            tracing::warn!(family, session_ids = ?sessions(), "usage reading timed out");
            return;
        }
        Ok(Err(error)) => {
            tracing::warn!(family, session_ids = ?sessions(), code = error.code(), "usage reading failed");
            return;
        }
        Ok(Ok(None)) => {
            tracing::debug!(family, session_ids = ?sessions(), "no worker can read usage for these chats");
            return;
        }
        Ok(Ok(Some(answer))) => answer,
    };
    let rows = answer
        .harnesses
        .iter()
        .filter(|row| row.id == family)
        .flat_map(|row| &row.accounts);
    let mut failed = Vec::new();
    for wait in &waits {
        let session_id = wait.shown.session_id.as_str();
        let mut matched = rows
            .clone()
            .filter(|row| Some(&row.id) == wait.shown.account.as_ref());
        let usage = matched.next().and_then(|row| row.usage.as_ref());
        let Some(usage) = usage.filter(|_| matched.next().is_none()) else {
            tracing::debug!(
                family,
                session_id,
                "no usage for the waiting chat's account"
            );
            continue;
        };
        if usage.error.is_some() {
            failed.push(session_id);
            continue;
        }
        if !usage.windows.is_empty()
            && usage
                .windows
                .iter()
                .all(|window| window.model.is_some() || window.group.is_some())
        {
            deps.limit_waits
                .readings
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .scoped
                .insert(session_id.into(), wait.shown.turn_id.clone());
            continue;
        }
        let mut after = wait.clone();
        decide::read_usage(&mut after, usage, AgentMessage::now_ms());
        if after == *wait {
            continue;
        }
        let mut changed = false;
        let result = store::update(deps, session_id, |current| {
            changed = current == Some(wait);
            Ok(if changed {
                Some(after.clone())
            } else {
                current.cloned()
            })
        })
        .await;
        match result {
            Err(error) => tracing::warn!(
                session_id,
                family,
                code = error.code(),
                "could not tell a waiting chat about its usage"
            ),
            Ok(_) if changed => tracing::info!(
                session_id,
                family,
                window = wait.shown.window.as_deref(),
                "usage shows room for an early try"
            ),
            Ok(_) => {}
        }
    }
    if !failed.is_empty() {
        tracing::warn!(family, session_ids = ?failed, kind = "account_usage_error", "usage reading failed");
    }
}
