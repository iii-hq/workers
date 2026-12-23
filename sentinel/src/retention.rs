//! What the store keeps, and what it lets go.
//!
//! The counters on a group never shrink — an incident's size is part of what
//! it means — but the frozen bundles behind it do. What is kept is chosen to
//! answer the question somebody will ask months later: the first occurrence,
//! the most recent ones, and **one per distinct worker version**, because
//! comparing the failure before and after a release is the whole point of
//! having kept anything at all. What an agent reads stays too, whatever its
//! place among them.

use serde_json::{Value, json};

use crate::store::{Db, Store};
use crate::{SentinelError, WorkerConfig, ids};

const DAY_MS: i64 = 86_400_000;
/// Moves kept per group. Not a setting: nobody tunes this, and a group with
/// more than this many state changes has a different problem.
const TRANSITIONS_PER_GROUP: i64 = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PruneOutcome {
    pub buckets_removed: u64,
    pub groups_archived: u64,
    pub evidence_pruned: u64,
}

/// The daily pass: old buckets, long-quiet groups, and the evidence of groups
/// that have accumulated more than they are allowed to keep. [`Tidy`] does the
/// last of the three while errors come in; this is for what it did not see.
pub async fn prune<D: Db>(
    store: &Store<D>,
    config: &WorkerConfig,
) -> Result<PruneOutcome, SentinelError> {
    prune_at(store, config, ids::now_ms()).await
}

/// [`prune`] as of `now`: every age it compares is relative to this, so a
/// caller with a fixed clock gets the same answer on any calendar day.
pub async fn prune_at<D: Db>(
    store: &Store<D>,
    config: &WorkerConfig,
    now: i64,
) -> Result<PruneOutcome, SentinelError> {
    let buckets_removed = store
        .db()
        .execute(
            "DELETE FROM sentinel_buckets WHERE hour_ms < ?",
            vec![json!(now - config.retention.buckets_days as i64 * DAY_MS)],
        )
        .await?;

    // An archived group keeps its row and its counts; what goes is the
    // evidence, which is what takes the space.
    let archive_before = now - config.retention.resolved_ttl_days as i64 * DAY_MS;
    let groups_archived = store
        .db()
        .execute(
            // `diagnosed` and `regressed` stay: somebody has an answer to act
            // on, or a fix that did not hold.
            "UPDATE sentinel_groups SET archived = 1, \
             updated_ms = CASE WHEN updated_ms < ? THEN ? ELSE updated_ms + 1 END \
             WHERE archived = 0 AND status IN ('resolved', 'ignored', 'new') AND last_seen_ms < ?",
            vec![json!(now), json!(now), json!(archive_before)],
        )
        .await?;

    // Also of those archived before: one an agent was reading then is due once
    // it is done.
    let evidence_pruned = store
        .db()
        .execute(
            "UPDATE sentinel_occurrences SET evidence = NULL, evidence_bytes = 0 \
             WHERE evidence IS NOT NULL AND group_id IN \
             (SELECT id FROM sentinel_groups WHERE archived = 1) AND group_id NOT IN \
             (SELECT group_id FROM sentinel_investigation_members WHERE active = 1)",
            vec![],
        )
        .await?;
    let mut outcome = PruneOutcome {
        buckets_removed,
        groups_archived,
        evidence_pruned,
    };

    for group_id in groups_over_budget(store, config).await? {
        outcome.evidence_pruned += prune_group(store, config, &group_id).await?;
    }

    // A group that flaps between resolved and regressed writes a row per
    // flap. They are tiny, but "tiny times forever" is still forever: keep
    // the recent ones and the group's own beginning.
    store
        .db()
        .execute(
            "DELETE FROM sentinel_transitions WHERE id NOT IN ( \
               SELECT id FROM sentinel_transitions t2 \
               WHERE t2.group_id = sentinel_transitions.group_id \
               ORDER BY t2.at_ms DESC LIMIT ? \
             ) AND from_status IS NOT NULL",
            vec![json!(TRANSITIONS_PER_GROUP)],
        )
        .await?;
    Ok(outcome)
}

/// Prune one group down to what it may keep.
pub async fn prune_group<D: Db>(
    store: &Store<D>,
    config: &WorkerConfig,
    group_id: &str,
) -> Result<u64, SentinelError> {
    let ignored = store
        .group_by_id(group_id)
        .await?
        .map(|group| group.state.status == crate::GroupStatusV1::Ignored)
        .unwrap_or(false);
    // An ignored group is one somebody asked not to hear about: it keeps the
    // latest bundle and nothing else.
    let keep_recent = if ignored {
        1
    } else {
        config.retention.evidence_per_group as i64
    };

    let in_use = store.evidence_in_use(group_id).await?;
    let but_in_use = match in_use.len() {
        0 => String::new(),
        some => format!(" AND id NOT IN ({})", vec!["?"; some].join(", ")),
    };
    let with_in_use = |params: Vec<Value>| -> Vec<Value> {
        let ids = in_use.iter().map(|id| json!(id));
        params.into_iter().chain(ids).collect()
    };

    // Counted among those that have some: on a full day the last ones have
    // none, and would push out what there is.
    let dropped = store
        .db()
        .execute(
            &format!(
                "UPDATE sentinel_occurrences SET evidence = NULL, evidence_bytes = 0 \
                 WHERE group_id = ? AND evidence IS NOT NULL AND id NOT IN ( \
                   SELECT id FROM sentinel_occurrences \
                   WHERE group_id = ? AND evidence IS NOT NULL ORDER BY at_ms ASC LIMIT 1 \
                 ) AND id NOT IN ( \
                   SELECT id FROM sentinel_occurrences \
                   WHERE group_id = ? AND evidence IS NOT NULL ORDER BY at_ms DESC LIMIT ? \
                 ) AND id NOT IN ( \
                   SELECT MIN(id) FROM sentinel_occurrences \
                   WHERE group_id = ? AND evidence IS NOT NULL AND worker_version IS NOT NULL \
                   GROUP BY worker_version \
                 ){but_in_use}"
            ),
            with_in_use(vec![
                json!(group_id),
                json!(group_id),
                json!(group_id),
                json!(keep_recent),
                json!(group_id),
            ]),
        )
        .await?;

    // Beyond the row cap the oldest rows go entirely, except the first: the
    // group's own beginning is worth more than any later sample.
    store
        .db()
        .execute(
            &format!(
                "DELETE FROM sentinel_occurrences WHERE group_id = ? AND id NOT IN ( \
               SELECT id FROM sentinel_occurrences WHERE group_id = ? \
               ORDER BY at_ms ASC LIMIT 1 \
             ) AND id NOT IN ( \
               SELECT id FROM sentinel_occurrences WHERE group_id = ? \
               ORDER BY at_ms DESC LIMIT ? \
             ){but_in_use}"
            ),
            with_in_use(vec![
                json!(group_id),
                json!(group_id),
                json!(group_id),
                json!(config.retention.occurrences_per_group as i64),
            ]),
        )
        .await?;
    Ok(dropped)
}

/// Occurrences of one group, or bytes of their evidence, written between one
/// prune of it and the next.
const PRUNE_EVERY: u32 = 20;
const PRUNE_BYTES: u64 = 4 * 1024 * 1024;
/// Groups counted at once. Past it the counts start over, which costs a group
/// one prune that comes later.
const COUNTED_GROUPS: usize = 4_096;
/// A day that is full is looked at again this often: prunes give room back.
const FULL_FOR_MS: i64 = 60_000;

/// Keeps the store within its limits while errors come in, on the ingest's own
/// path: the daily pass is up to a day away, and a worker that fails a hundred
/// times a second writes gigabytes until then.
#[derive(Debug, Default)]
pub struct Tidy {
    state: std::sync::Mutex<TidyState>,
}

#[derive(Debug, Default)]
struct TidyState {
    since_prune: std::collections::HashMap<String, (u32, u64)>,
    day: i64,
    /// Bytes of evidence the day added, or `None` before the store was asked.
    today: Option<u64>,
    full_until_ms: i64,
}

impl Tidy {
    /// Whether the day still has room for an occurrence's evidence.
    pub async fn has_room<D: Db>(
        &self,
        store: &Store<D>,
        config: &WorkerConfig,
        now_ms: i64,
    ) -> Result<bool, SentinelError> {
        let limit = u64::from(config.retention.evidence_mb_per_day) * 1024 * 1024;
        if limit == 0 {
            return Ok(true);
        }
        let day = now_ms.div_euclid(DAY_MS);
        {
            let mut state = self.state();
            if state.day != day {
                state.day = day;
                state.today = None;
                state.full_until_ms = 0;
            }
            if state.today.is_some_and(|today| today < limit) {
                return Ok(true);
            }
            if now_ms < state.full_until_ms {
                return Ok(false);
            }
        }
        // What was written is not what is there: most of it was pruned.
        let kept = evidence_since(store, day * DAY_MS).await?;
        let mut state = self.state();
        state.today = Some(kept);
        state.full_until_ms = now_ms + FULL_FOR_MS;
        Ok(kept < limit)
    }

    /// One more occurrence is in the store: prune its group when it is due.
    pub async fn wrote<D: Db>(
        &self,
        store: &Store<D>,
        config: &WorkerConfig,
        group_id: &str,
        evidence_bytes: usize,
    ) -> Result<(), SentinelError> {
        let due = {
            let mut state = self.state();
            if let Some(today) = &mut state.today {
                *today += evidence_bytes as u64;
            }
            if state.since_prune.len() >= COUNTED_GROUPS
                && !state.since_prune.contains_key(group_id)
            {
                state.since_prune.clear();
            }
            let (written, bytes) = state.since_prune.entry(group_id.to_string()).or_default();
            *written += 1;
            *bytes += evidence_bytes as u64;
            let due = *written >= PRUNE_EVERY || *bytes >= PRUNE_BYTES;
            if due {
                state.since_prune.remove(group_id);
            }
            due
        };
        if due {
            prune_group(store, config, group_id).await?;
        }
        Ok(())
    }

    /// Evidence that was there takes this many bytes more.
    pub fn grew(&self, bytes: usize) {
        if let Some(today) = &mut self.state().today {
            *today += bytes as u64;
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, TidyState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

async fn evidence_since<D: Db>(store: &Store<D>, from_ms: i64) -> Result<u64, SentinelError> {
    let rows = store
        .db()
        .query(
            // A Postgres SUM of integers is a NUMERIC, which arrives as text
            // with or without decimals: as a BIGINT it is a whole number.
            "SELECT CAST(COALESCE(SUM(evidence_bytes), 0) AS BIGINT) AS kept \
             FROM sentinel_occurrences WHERE at_ms >= ?",
            vec![json!(from_ms)],
        )
        .await?;
    Ok(rows
        .first()
        .and_then(|row| crate::store::number(row, "kept"))
        .unwrap_or_default()
        .max(0) as u64)
}

/// Groups holding more bundles than their budget allows.
async fn groups_over_budget<D: Db>(
    store: &Store<D>,
    config: &WorkerConfig,
) -> Result<Vec<String>, SentinelError> {
    let rows = store
        .db()
        .query(
            "SELECT group_id, COUNT(*) AS kept FROM sentinel_occurrences \
             WHERE evidence IS NOT NULL AND group_id IS NOT NULL \
             GROUP BY group_id HAVING COUNT(*) > ?",
            // The first occurrence and one per version sit on top of the
            // recent ones, so this is a floor rather than the exact budget.
            vec![json!(config.retention.evidence_per_group as i64 + 1)],
        )
        .await?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            row.get("group_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect())
}
