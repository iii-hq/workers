//! A sub-agent that waits for its usage limit says so to the conversation that
//! started it, once: its failure is held back ([`super::holds_report`]), and that one
//! would wait for hours without knowing for what. It is news like any other and no
//! report: that one still comes, and what is parked on it stays so.

use std::time::Duration;

use serde_json::{Value, json};

use super::check::{self, CheckRequest};
use super::decide::{self, LOOK_AGAIN_MS};
use super::{Wait, WaitState, account, run, store};
use crate::child_report::{self, ChildTurn};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnStatus;

/// Between the tries to send it. After the last it is lost: the report still comes.
const PAUSES_S: [u64; 2] = [1, 4];

struct News {
    child: String,
    parent: String,
    entry_id: String,
    text: String,
    origin: Value,
}

enum Hears {
    Now(News),
    /// Its running turn would hold the news back, maybe for longer than the limit does.
    Later,
    Not,
}

/// Tell the parents of those of `waits` that are to hear it. Answers when to look
/// again, if one could not be told yet.
pub(super) async fn parents(deps: &Deps, waits: &[Wait]) -> Option<i64> {
    let mut again = None;
    for wait in waits {
        let now = AgentMessage::now_ms();
        let Some(parent) = decide::to_tell(wait, now) else {
            continue;
        };
        let settled = tell(deps, wait, parent).await.unwrap_or_else(|error| {
            let session_id = &wait.shown.session_id;
            tracing::warn!(session_id, parent, %error, "could not see whether to say that a sub-agent waits for its usage limit; looking again in a minute");
            false
        });
        if !settled {
            again = Some(now + LOOK_AGAIN_MS);
        }
    }
    again
}

/// False while the parent can't be told yet.
async fn tell(deps: &Deps, wait: &Wait, parent: &str) -> Result<bool, HarnessError> {
    let news = match hears(deps, wait, parent).await? {
        Hears::Now(news) => Some(news),
        Hears::Not => None,
        Hears::Later => return Ok(false),
    };
    // Noted before it is sent: a harness that goes down in between says it to nobody
    // rather than twice.
    let mut noted = false;
    store::update(deps, &wait.shown.session_id, |stored| {
        let mut next = stored.cloned();
        noted = false;
        if let Some(next) = next.as_mut()
            && next.shown.turn_id == wait.shown.turn_id
            && decide::to_tell(next, AgentMessage::now_ms()) == Some(parent)
        {
            decide::heard(next, news.is_some());
            noted = true;
        }
        Ok(next)
    })
    .await?;
    // Detached: a delivery takes the parent's lock, which a step can hold for long.
    if let Some(news) = news.filter(|_| noted) {
        tokio::spawn(send(deps.clone(), news));
    }
    Ok(true)
}

/// Whether `parent` hears of the wait: only one that is owed a report on the chat, that
/// nobody has stopped or put away, and that would not run into a usage limit itself.
async fn hears(deps: &Deps, wait: &Wait, parent: &str) -> Result<Hears, HarnessError> {
    let shown = &wait.shown;
    let child = shown.session_id.as_str();
    let Some(until) = shown.due_at_ms else {
        return Ok(Hears::Not);
    };
    let Some(report) = child_report::owed(deps, parent, child).await? else {
        return Ok(Hears::Not);
    };
    let Some(metadata) = deps.session().await.metadata_of(parent).await? else {
        return Ok(Hears::Not);
    };
    let deleting = crate::functions::delete_session_tree::guard_owner(deps, parent).await?;
    if deleting.is_some()
        || crate::functions::send::is_read_only(&metadata)
        || run::archived(deps, parent, metadata).await?
    {
        return Ok(Hears::Not);
    }
    let Some(last) = child_report::read_child(deps, parent, None).await? else {
        return Ok(Hears::Not);
    };
    let (stopped, busy) = match &last {
        // A turn of iii's own loop takes news in at its next step.
        ChildTurn::Iii(turn) => (turn.status == TurnStatus::Cancelled || turn.abort, false),
        ChildTurn::Foreign(turn) => (
            turn.status == TurnStatus::Cancelled || turn.stopping,
            turn.status == TurnStatus::Running,
        ),
    };
    if stopped || at_a_limit(deps, wait, parent, &last).await? {
        return Ok(Hears::Not);
    }
    if busy {
        return Ok(Hears::Later);
    }
    let text = child_report::waits_text(
        &report,
        child,
        shown.model.as_deref(),
        until,
        shown.step.is_none(),
        AgentMessage::now_ms(),
    );
    Ok(Hears::Now(News {
        child: child.to_string(),
        parent: parent.to_string(),
        // Not a fire of the report (`e_fire_…`), which would end what is parked on it.
        entry_id: format!("e_notify_limit_{}", shown.turn_id),
        text,
        origin: json!({ "notification": true, "binding": report.id }),
    }))
}

/// Whether the news would start `parent`, whose last turn is `last`, into the limit of
/// `wait`, or be held back until another one is over.
async fn at_a_limit(
    deps: &Deps,
    wait: &Wait,
    parent: &str,
    last: &ChildTurn,
) -> Result<bool, HarnessError> {
    if deps.limit_waits.has(parent) {
        let own = store::get(deps, parent).await?;
        let waits = |own: Wait| own.shown.state == WaitState::Waiting && own.shown.trying.is_none();
        if own.is_some_and(waits) {
            return Ok(true);
        }
    }
    let runs = runs_on(deps, last).await;
    // Also one whose provider named no time, which `known` leaves out.
    let same = check::on_the_same(deps, vec![wait.clone()], runs.clone()).await;
    Ok(!same.is_empty() || check::known(deps, parent, runs).await.is_some())
}

/// What a turn after `last` would run on.
async fn runs_on(deps: &Deps, last: &ChildTurn) -> CheckRequest {
    let next = account::next_account(deps, last).await;
    let (harness, provider, model, ran) = match last {
        ChildTurn::Iii(turn) => (
            None,
            turn.options.provider.clone(),
            Some(turn.options.model.clone()),
            &turn.account,
        ),
        ChildTurn::Foreign(turn) => (
            Some(turn.harness.clone()),
            turn.provider.clone(),
            turn.model.clone(),
            &turn.account,
        ),
    };
    CheckRequest {
        harness,
        provider,
        model,
        // Whoever holds the accounts is away: most likely the same one again.
        account: next
            .unwrap_or_else(|_| ran.clone())
            .map(|account| account.id),
        ..Default::default()
    }
}

async fn send(deps: Deps, news: News) {
    let (child, parent) = (news.child.as_str(), news.parent.as_str());
    let mut pauses = PAUSES_S.iter();
    loop {
        // Worth nothing once the limit is over. Unreadable, it still holds.
        if let Ok(wait) = store::get(&deps, child).await
            && !wait.is_some_and(|wait| still_waits(&wait))
        {
            return;
        }
        let sent = Box::pin(crate::functions::send::inject(
            &deps,
            parent,
            AgentMessage::user_text(news.text.clone()),
            Some(&news.entry_id),
            Some(&news.origin),
            crate::types::turn::Held::default(),
        ))
        .await;
        let Err(error) = sent else {
            tracing::info!(
                child,
                parent,
                "said that a sub-agent waits for its usage limit"
            );
            return;
        };
        let Some(pause) = pauses.next() else {
            tracing::warn!(child, parent, %error, "could not say that a sub-agent waits for its usage limit");
            return;
        };
        tokio::time::sleep(Duration::from_secs(*pause)).await;
    }
}

fn still_waits(wait: &Wait) -> bool {
    let due = wait.shown.due_at_ms;
    wait.shown.state == WaitState::Waiting && due.is_some_and(|due| due > AgentMessage::now_ms())
}

#[cfg(test)]
#[path = "tell_tests.rs"]
mod tests;
