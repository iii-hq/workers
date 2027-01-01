//! `subagent_turns`: when the last turn of each subagent started and ended.
//!
//! A view, not a report: each record is read once, all of them within
//! [`BUDGET`], and an agent without an answer is left out, so one record that
//! can't be read never holds up the rest of the pane. The times of an agent
//! that rests are remembered until its session changes.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::clients::session::SessionSummary;
use crate::deps::Deps;
use crate::error::HarnessError;

/// Subagents whose last turn is told (the most recently active).
pub(super) const AGENTS: usize = 200;
/// Subagents read at once.
const CONCURRENCY: usize = 8;
/// The most one call waits for all of them.
const BUDGET: Duration = Duration::from_secs(3);
/// Resting subagents whose times stay in memory, over all conversations.
const KEPT: usize = 4_096;

/// The last turn of a subagent at any depth: how long it works, or worked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubagentTurn {
    pub session_id: String,
    pub started_at_ms: i64,
    /// Absent while the turn runs, or while another continues it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<i64>,
}

/// A subagent as its session was listed.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Agent {
    session_id: String,
    updated_at: i64,
    working: bool,
}

/// The [`AGENTS`] most recently active of `sessions`.
pub(super) fn recent<'a>(sessions: impl Iterator<Item = &'a SessionSummary>) -> Vec<Agent> {
    let mut agents: Vec<Agent> = sessions
        .map(|session| Agent {
            session_id: session.session_id.clone(),
            updated_at: session.updated_at,
            working: session.status.as_deref() == Some("working"),
        })
        .collect();
    agents.sort_by_key(|agent| std::cmp::Reverse(agent.updated_at));
    agents.truncate(AGENTS);
    agents
}

/// The last turns of subagents that rest, [`KEPT`] at most: the first one kept
/// makes room. A new turn, and any other change of the session, moves its
/// `updated_at`: the times kept for the one before no longer count.
#[derive(Clone, Default)]
pub(super) struct RestingTurns {
    inner: Arc<Mutex<Resting>>,
}

#[derive(Default)]
struct Resting {
    /// By session: its `updated_at`, and its last turn if it ever ran one.
    map: HashMap<String, (i64, Option<SubagentTurn>)>,
    order: VecDeque<String>,
}

impl RestingTurns {
    fn lock(&self) -> MutexGuard<'_, Resting> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// `None` when it has to be read.
    fn get(&self, agent: &Agent) -> Option<Option<SubagentTurn>> {
        if agent.working {
            return None;
        }
        self.lock()
            .map
            .get(&agent.session_id)
            .filter(|(updated_at, _)| *updated_at == agent.updated_at)
            .map(|(_, turn)| turn.clone())
    }

    fn keep(&self, agent: &Agent, turn: Option<&SubagentTurn>) {
        // A turn without an end may still get one.
        if agent.working || turn.is_some_and(|turn| turn.ended_at_ms.is_none()) {
            return;
        }
        let mut resting = self.lock();
        let entry = (agent.updated_at, turn.cloned());
        if resting
            .map
            .insert(agent.session_id.clone(), entry)
            .is_none()
        {
            resting.order.push_back(agent.session_id.clone());
        }
        while resting.order.len() > KEPT {
            if let Some(oldest) = resting.order.pop_front() {
                resting.map.remove(&oldest);
            }
        }
    }

    /// Drop a deleted session's.
    pub(super) fn forget(&self, session_id: &str) {
        let mut resting = self.lock();
        if resting.map.remove(session_id).is_some() {
            resting.order.retain(|id| id != session_id);
        }
    }
}

/// The last turn of each of `agents`, whichever harness ran it.
pub(super) async fn read(
    deps: &Deps,
    resting: &RestingTurns,
    agents: Vec<Agent>,
) -> Vec<SubagentTurn> {
    read_with(resting, agents, |session_id| async move {
        let turn = crate::child_report::read_child_once(deps, &session_id).await?;
        Ok::<_, HarnessError>(turn.map(|turn| {
            let (started_at_ms, ended_at_ms) = turn.times();
            SubagentTurn {
                session_id,
                started_at_ms,
                ended_at_ms,
            }
        }))
    })
    .await
}

async fn read_with<F, Fut>(
    resting: &RestingTurns,
    agents: Vec<Agent>,
    read_one: F,
) -> Vec<SubagentTurn>
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Result<Option<SubagentTurn>, HarnessError>>,
{
    let mut turns = Vec::with_capacity(agents.len());
    let mut unknown = Vec::new();
    for agent in agents {
        match resting.get(&agent) {
            Some(turn) => turns.extend(turn),
            None => unknown.push(agent),
        }
    }
    let deadline = tokio::time::Instant::now() + BUDGET;
    let mut reads = std::pin::pin!(
        stream::iter(unknown)
            .map(|agent| {
                let answer = read_one(agent.session_id.clone());
                async move { (agent, answer.await) }
            })
            .buffer_unordered(CONCURRENCY)
    );
    while let Ok(Some((agent, answer))) = tokio::time::timeout_at(deadline, reads.next()).await {
        match answer {
            Ok(turn) => {
                resting.keep(&agent, turn.as_ref());
                turns.extend(turn);
            }
            Err(error) => {
                tracing::debug!(session_id = %agent.session_id, %error, "could not read a subagent's last turn");
            }
        }
    }
    turns
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(id: &str, updated_at: i64, working: bool) -> Agent {
        Agent {
            session_id: id.into(),
            updated_at,
            working,
        }
    }

    fn turn(id: &str, ended_at_ms: Option<i64>) -> SubagentTurn {
        SubagentTurn {
            session_id: id.into(),
            started_at_ms: 40,
            ended_at_ms,
        }
    }

    fn ids(mut turns: Vec<SubagentTurn>) -> Vec<String> {
        turns.sort_by(|a, b| a.session_id.cmp(&b.session_id));
        turns.into_iter().map(|turn| turn.session_id).collect()
    }

    /// Reads `agents`, all of whose turns have ended, and says which were read.
    async fn asked(resting: &RestingTurns, agents: Vec<Agent>) -> Vec<String> {
        let asked = Mutex::new(Vec::new());
        read_with(resting, agents, |id| {
            asked.lock().unwrap().push(id.clone());
            async move { Ok(Some(turn(&id, Some(77)))) }
        })
        .await;
        let mut asked = asked.into_inner().unwrap();
        asked.sort();
        asked
    }

    #[test]
    fn the_most_recently_active_are_told() {
        let session = |n: usize| SessionSummary {
            session_id: format!("s_{n}"),
            updated_at: n as i64,
            status: Some(if n == 9 { "working" } else { "done" }.into()),
            ..SessionSummary::default()
        };
        let few: Vec<_> = [2, 9, 5].into_iter().map(session).collect();
        assert_eq!(
            recent(few.iter()),
            [
                agent("s_9", 9, true),
                agent("s_5", 5, false),
                agent("s_2", 2, false)
            ]
        );
        let many: Vec<_> = (0..AGENTS + 3).map(session).collect();
        let told = recent(many.iter());
        assert_eq!(told.len(), AGENTS);
        assert!(told.iter().all(|agent| agent.updated_at >= 3));
    }

    #[tokio::test]
    async fn an_unreadable_record_leaves_only_its_agent_out() {
        let resting = RestingTurns::default();
        let agents = || vec![agent("bad", 1, false), agent("good", 1, false)];
        let turns = read_with(&resting, agents(), |id| async move {
            if id == "bad" {
                return Err(HarnessError::State("turn record parse".into()));
            }
            Ok(Some(turn(&id, Some(77))))
        })
        .await;
        assert_eq!(ids(turns), ["good"]);
        // It may be readable next time.
        assert_eq!(asked(&resting, agents()).await, ["bad"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_read_that_hangs_costs_the_budget_once() {
        let started = tokio::time::Instant::now();
        // As many as are read at once, less one: the others go on.
        let mut agents: Vec<_> = (1..CONCURRENCY)
            .map(|n| agent(&format!("hangs_{n}"), 9, false))
            .collect();
        agents.extend((0..20).map(|n| agent(&format!("ok_{n:02}"), 1, false)));
        let turns = read_with(&RestingTurns::default(), agents, |id| async move {
            if id.starts_with("hangs") {
                std::future::pending::<()>().await;
            }
            Ok(Some(turn(&id, Some(77))))
        })
        .await;
        assert_eq!(turns.len(), 20);
        let waited = started.elapsed();
        assert!(waited >= BUDGET && waited < BUDGET * 2, "{waited:?}");
    }

    #[tokio::test]
    async fn a_resting_agent_is_read_once_for_each_change() {
        let resting = RestingTurns::default();
        let agents = || vec![agent("done", 1, false), agent("busy", 1, true)];
        assert_eq!(asked(&resting, agents()).await, ["busy", "done"]);
        // One at work is read each time, one that rests is remembered.
        assert_eq!(asked(&resting, agents()).await, ["busy"]);
        let again = read_with(&resting, vec![agent("done", 1, false)], |_| async {
            Ok(None)
        })
        .await;
        assert_eq!(again, [turn("done", Some(77))]);

        // Renamed, or called again: its session says so.
        assert_eq!(
            asked(&resting, vec![agent("done", 2, false)]).await,
            ["done"]
        );
        assert!(
            asked(&resting, vec![agent("done", 2, false)])
                .await
                .is_empty()
        );
        resting.forget("done");
        assert_eq!(
            asked(&resting, vec![agent("done", 2, false)]).await,
            ["done"]
        );
    }

    #[test]
    fn only_what_cannot_change_is_kept_and_not_without_limit() {
        let resting = RestingTurns::default();
        // The session says done before the record does.
        let ending = agent("ending", 1, false);
        resting.keep(&ending, Some(&turn("ending", None)));
        assert_eq!(resting.get(&ending), None);
        // One that never ran a turn is known not to have.
        let idle = agent("idle", 1, false);
        resting.keep(&idle, None);
        assert_eq!(resting.get(&idle), Some(None));

        for n in 0..KEPT {
            let id = format!("s_{n}");
            resting.keep(&agent(&id, 1, false), Some(&turn(&id, Some(77))));
        }
        assert_eq!(resting.get(&idle), None, "the oldest made room");
        let kept = resting.lock();
        assert_eq!((kept.map.len(), kept.order.len()), (KEPT, KEPT));
    }
}
