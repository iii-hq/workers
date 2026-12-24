//! Snapshots on request (a gap, a new instance, a forced call) and, in the
//! recovery part of this module, what a snapshot says about what is missing.

use std::collections::HashMap;
use std::sync::Arc;

use rusqlite::params;

use iii_activity::now_ms;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::ctx::Ctx;
use crate::engine_provider::EngineProvider;
use crate::ingest;
use crate::providers::{self, Discovery};
use crate::store::rows;

/// Takes the provider's `since_ms` for an incremental snapshot.
pub fn since_of(ctx: &Ctx, namespace: &str, provider: &str) -> Option<i64> {
    ctx.store
        .with_conn(|c| rows::provider_get(c, namespace, provider))
        .ok()
        .flatten()
        .and_then(|rec| rec.last_event_at.max(rec.last_snapshot_at))
}

/// Serves the resync asks: one snapshot per provider, providers in parallel.
pub async fn run_resync(ctx: Arc<Ctx>, mut asks: UnboundedReceiver<(String, String)>) {
    while let Some((namespace, provider)) = asks.recv().await {
        ctx.resync_started(&namespace, &provider);
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let since = since_of(&ctx, &namespace, &provider);
            match snapshot_and_reconcile(&ctx, &namespace, &provider, since).await {
                Ok(run) => tracing::debug!(%provider, applied = run.applied, "snapshot merged"),
                Err(error) => {
                    tracing::warn!(%provider, %error, "snapshot failed");
                    let _ = now_ms();
                }
            }
        });
    }
}

/// What a snapshot that does not list an activity means (§4.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    /// The `system` worker says the process is still the one recorded.
    Alive,
    /// It says the process is gone, or is another one.
    Dead,
    /// Nobody could be asked.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Still running, but nobody publishes it: observed, and an orphan item.
    Orphaned,
    Stopped(&'static str),
    Unknown,
}

/// The table of §4.7, in order: a process whose identity is known is judged
/// by the process; a kind whose snapshot lists everything is judged by the
/// snapshot; the rest stays unknown until there is evidence.
pub fn decide_vanished(
    kind_has_process: bool,
    process_known: bool,
    snapshot_complete: bool,
    evidence: Evidence,
) -> Verdict {
    if kind_has_process && process_known {
        match evidence {
            Evidence::Alive => return Verdict::Orphaned,
            Evidence::Dead => return Verdict::Stopped("ended_while_unobserved"),
            Evidence::Unknown => {}
        }
    }
    if snapshot_complete {
        Verdict::Stopped("removed_while_unobserved")
    } else {
        Verdict::Unknown
    }
}

struct Vanished {
    id: String,
    kind: String,
    process: Option<iii_activity::ProcessIdentity>,
    observed_state: String,
    reason: Option<String>,
    management: String,
}

pub(crate) fn set_state(
    ctx: &Ctx,
    id: &str,
    state: &str,
    health: &str,
    reason: &str,
    management: Option<&str>,
    now: i64,
) -> Vec<ingest::Emit> {
    ctx.store
        .with_tx(|conn| {
            let Some(before) = rows::meta(conn, id)? else { return Ok(Vec::new()) };
            let rev = rows::next_rev(conn)?;
            let finished = matches!(state, "stopped" | "completed" | "failed").then_some(now);
            // Before the row says how it ended: what it was said not to have done is over with it.
            let mut emits = match finished {
                Some(_) => ingest::close_asks_of(conn, id, now)?,
                None => Vec::new(),
            };
            conn.execute(
                "UPDATE activities SET observed_state = ?2, health = ?3, reason = ?4,
                        management = COALESCE(?5, management), finished_at = COALESCE(?6, finished_at),
                        cp_rev = ?7, updated_at = ?8 WHERE id = ?1",
                params![id, state, health, reason, management, finished, rev, now],
            )?;
            rows::history(conn, id, now, "state", Some(&before.observed_state), Some(state), Some(reason))?;
            if finished.is_some() {
                crate::leases::release_activity(conn, id, now)?;
            }
            let kind: String = conn.query_row("SELECT COALESCE(kind,'') FROM activities WHERE id = ?1", [id], |r| r.get(0))?;
            let event = crate::types::ActivityEvent {
                activity_id: id.to_owned(),
                cp_rev: rev,
                kind,
                project_id: before.project_id,
                observed_state: state.to_owned(),
                health: health.to_owned(),
            };
            emits.insert(0, ingest::Emit {
                function: if finished.is_some() { ingest::FINISHED } else { ingest::CHANGED },
                payload: serde_json::json!(event),
            });
            Ok(emits)
        })
        .unwrap_or_default()
}

/// Ask the `system` worker about processes; `None` when it does not answer.
async fn processes_alive(ctx: &Ctx, rows: &[&Vanished]) -> Option<HashMap<String, bool>> {
    let targets: Vec<serde_json::Value> = rows
        .iter()
        .filter_map(|r| {
            r.process.as_ref().map(
                |p| serde_json::json!({ "key": r.id, "pid": p.pid, "start_time": p.start_time }),
            )
        })
        .collect();
    if targets.is_empty() {
        return Some(HashMap::new());
    }
    let answer = ctx
        .iii
        .call(iii_sdk::CallRequest {
            function_id: "system::processes::usage".into(),
            payload: serde_json::json!({ "targets": targets }),
            action: None,
            timeout_ms: Some(10_000),
        })
        .await
        .ok()?;
    Some(
        answer["samples"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|s| {
                Some((
                    s["key"].as_str()?.to_owned(),
                    s["alive"].as_bool()? && s["same_process"].as_bool().unwrap_or(false),
                ))
            })
            .collect(),
    )
}

/// Step 7 of the start and the end of every snapshot: what the provider no
/// longer lists.
pub async fn handle_vanished(
    ctx: &Arc<Ctx>,
    namespace: &str,
    provider: &str,
    run: &providers::SnapshotRun,
) {
    let Ok(Some(rec)) = ctx
        .store
        .with_conn(|c| rows::provider_get(c, namespace, provider))
    else {
        return;
    };
    let kinds: Vec<serde_json::Value> = rec
        .manifest
        .as_ref()
        .and_then(|m| m["kinds"].as_array().cloned())
        .unwrap_or_default();
    let kind_flag = |kind: &str, flag: &str| {
        kinds
            .iter()
            .find(|k| k["kind"] == kind)
            .and_then(|k| k[flag].as_bool())
            .unwrap_or(false)
    };
    // Not terminal, not listed, and not newer than the snapshot itself.
    let candidates: Vec<Vanished> = ctx
        .store
        .with_conn(|conn| {
            let mut statement = conn.prepare(
                "SELECT id, COALESCE(kind,''), external_id, process, observed_state, reason, COALESCE(management,'managed'),
                        COALESCE(instance_id,''), COALESCE(revision,0)
                 FROM activities WHERE namespace = ?1 AND provider = ?2
                   AND observed_state NOT IN ('stopped','completed','failed')",
            )?;
            let rows = statement
                .query_map([namespace, provider], |r| {
                    let process: Option<String> = r.get(3)?;
                    Ok((
                        Vanished {
                            id: r.get(0)?,
                            kind: r.get(1)?,
                            process: process.and_then(|t| serde_json::from_str(&t).ok()),
                            observed_state: r.get(4)?,
                            reason: r.get(5)?,
                            management: r.get(6)?,
                        },
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(7)?,
                        r.get::<_, i64>(8)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .unwrap_or_default()
        .into_iter()
        .filter(|(row, external, instance, revision)| {
            let after_snapshot = *instance == run.instance_id && *revision > run.as_of_seq;
            let already_lost = row.reason.as_deref() == Some("provider_lost") && row.management == "observed";
            !run.seen.contains(external) && !after_snapshot && !already_lost
        })
        .map(|(row, ..)| row)
        .collect();
    if candidates.is_empty() {
        return;
    }
    let asking: Vec<&Vanished> = candidates
        .iter()
        .filter(|c| kind_flag(&c.kind, "process") && c.process.is_some())
        .collect();
    let alive = processes_alive(ctx, &asking).await;
    let now = now_ms();
    let mut emits = Vec::new();
    for row in &candidates {
        let evidence = match (
            &alive,
            row.process.is_some() && kind_flag(&row.kind, "process"),
        ) {
            (Some(map), true) => match map.get(&row.id) {
                Some(true) => Evidence::Alive,
                _ => Evidence::Dead,
            },
            _ => Evidence::Unknown,
        };
        let verdict = decide_vanished(
            kind_flag(&row.kind, "process"),
            row.process.is_some(),
            kind_flag(&row.kind, "snapshot_complete"),
            evidence,
        );
        match verdict {
            Verdict::Orphaned => {
                emits.extend(set_state(
                    ctx,
                    &row.id,
                    "running",
                    "unknown",
                    "provider_lost",
                    Some("observed"),
                    now,
                ));
                let _ = crate::attention::orphan(ctx, &row.id, "The worker that ran this no longer reports it, and its process is still running.").await;
            }
            Verdict::Stopped(reason) => {
                emits.extend(set_state(
                    ctx, &row.id, "stopped", "unknown", reason, None, now,
                ));
            }
            Verdict::Unknown
                if row.observed_state != "unknown"
                    || row.reason.as_deref() != Some("not_in_snapshot") =>
            {
                emits.extend(set_state(
                    ctx,
                    &row.id,
                    "unknown",
                    "unknown",
                    "not_in_snapshot",
                    None,
                    now,
                ));
            }
            Verdict::Unknown => {}
        }
    }
    ctx.send(emits).await;
}

/// A snapshot of one provider and what it says about what is missing.
pub async fn snapshot_and_reconcile(
    ctx: &Arc<Ctx>,
    namespace: &str,
    provider: &str,
    since_ms: Option<i64>,
) -> Result<providers::SnapshotRun, String> {
    let run = providers::snapshot(ctx, namespace, provider, since_ms).await?;
    if run.complete {
        handle_vanished(ctx, namespace, provider, &run).await;
        // Every open item is in a complete snapshot (`since_ms` only adds activities that
        // ended): one it does not list was cleared and the clear was lost.
        if let Ok(closed) = ctx.store.with_tx(|conn| {
            ingest::close_unlisted_attention(
                conn,
                namespace,
                provider,
                &run.seen_attention,
                run.started_rev,
                now_ms(),
            )
        }) {
            ctx.send(closed.emits).await;
        }
    }
    Ok(run)
}

/// Step 8: owner, root and relations of every live activity, now that all the
/// snapshots are merged.
pub async fn recompute_derived(ctx: &Arc<Ctx>) {
    let now = now_ms();
    let emits = ctx
        .store
        .with_tx(|conn| {
            let mut out = ingest::Applied::default();
            let mut statement = conn.prepare(
                "SELECT id FROM activities WHERE observed_state NOT IN ('stopped','completed','failed')
                   AND parent_id IS NOT NULL",
            )?;
            let ids = statement.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            for id in ids {
                ingest::rederive(conn, &id, now, &mut out)?;
            }
            Ok(out.emits)
        })
        .unwrap_or_default();
    ctx.send(emits).await;
}

/// §4.7: the active, managed activities whose parent or agent owner ended, that nobody outside
/// their own tree uses.
fn orphans(conn: &rusqlite::Connection, grace_ms: i64, now: i64) -> rusqlite::Result<Vec<String>> {
    let mut statement = conn.prepare(
        "SELECT a.id, p.observed_state, COALESCE(p.finished_at, p.updated_at, 0)
         FROM activities a JOIN activities p ON p.id = a.parent_id
         WHERE a.observed_state NOT IN ('stopped','completed','failed') AND a.management = 'managed'
           AND p.observed_state IN ('stopped','failed','completed')
           AND a.owner_type != 'user'
           -- The schedule of a chat is what wakes it, however its last turn ended.
           AND a.kind != 'schedule'",
    )?;
    let candidates = statement
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut orphans = Vec::new();
    for (id, parent_state, ended_at) in candidates {
        if parent_state == "completed" && now - ended_at < grace_ms {
            continue;
        }
        let tree: std::collections::HashSet<String> = crate::queries::descendants(conn, &id)?
            .into_iter()
            .collect();
        let mut used = false;
        for member in &tree {
            used |= !crate::commands::users_outside(conn, member, &tree)?.is_empty();
        }
        if !used {
            orphans.push(id);
        }
    }
    Ok(orphans)
}

/// An orphan is never stopped here: an item asks the person (Stop opens the
/// preview, Keep makes it theirs).
pub async fn scan_orphans(ctx: &Arc<Ctx>) {
    let grace = i64::from(crate::config::current(&ctx.policy).orphans.grace_s) * 1000;
    let found = ctx
        .store
        .with_conn(|conn| orphans(conn, grace, now_ms()))
        .unwrap_or_default();
    for id in found {
        let _ = crate::attention::orphan(
            ctx,
            &id,
            "What started this ended, and nothing outside it uses it.",
        )
        .await;
    }
    crate::attention::close_ended_orphans(ctx).await;
    crate::attention::fixes(ctx).await;
}

/// One tick of the housekeeping that needs no provider: approvals that
/// expired, orphans, leases of providers that never came back, and, once an
/// hour, the retention pass.
pub async fn maintenance(ctx: &Arc<Ctx>, hourly: bool) {
    crate::attention::expire_approvals(ctx).await;
    scan_orphans(ctx).await;
    let now = now_ms();
    // What ended activities still ask: nobody can answer it any more (D-23).
    let closed = ctx
        .store
        .with_tx(|c| ingest::close_asks_of_ended(c, now))
        .unwrap_or_default();
    ctx.send(closed).await;
    let grace = i64::from(
        crate::config::current(&ctx.policy)
            .leases
            .disconnected_grace_s,
    ) * 1000;
    let _ = ctx
        .store
        .with_conn(|c| crate::leases::release_disconnected(c, now, grace));
    crate::admission::promote(ctx).await;
    for (namespace, provider) in crate::policies::evaluate(ctx).await {
        ctx.request_resync(&namespace, &provider);
    }
    crate::messages::maintain(ctx).await;
    crate::channels::off::look(ctx).await;
    crate::channels::destination::tell(ctx).await;
    if hourly {
        ctx.channels.told.look();
        let policy = crate::config::current(&ctx.policy).retention;
        match ctx
            .store
            .with_conn(|c| crate::retention::pass(c, now, &policy))
        {
            Ok(removed) => tracing::debug!(?removed, "retention pass"),
            Err(error) => tracing::warn!(%error, "retention pass failed"),
        }
    }
}

pub async fn maintenance_loop(ctx: Arc<Ctx>) {
    let mut tick: u64 = 0;
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        tick += 1;
        maintenance(&ctx, tick.is_multiple_of(60)).await;
    }
}

/// Phases 3 to 9 of the start (§4.6): discover and observe, snapshots in
/// parallel, merge, the internal provider.
pub async fn startup(ctx: &Arc<Ctx>, discovery: &Arc<Discovery>, internal: &Arc<EngineProvider>) {
    let found = discovery.run_once(ctx, false).await;
    let snapshots = found.iter().map(|provider| {
        let ctx = ctx.clone();
        let (namespace, name) = (provider.namespace.clone(), provider.provider.clone());
        async move {
            let since = since_of(&ctx, &namespace, &name);
            if let Err(error) = snapshot_and_reconcile(&ctx, &namespace, &name, since).await {
                tracing::warn!(provider = %name, %error, "startup snapshot failed");
            }
        }
    });
    futures_join_all(snapshots).await;
    internal.refresh(ctx).await;
    recompute_derived(ctx).await;
    maintenance(ctx, true).await;
}

async fn futures_join_all<F: std::future::Future<Output = ()> + Send + 'static>(
    futures: impl Iterator<Item = F>,
) {
    let handles: Vec<_> = futures.map(tokio::spawn).collect();
    for handle in handles {
        let _ = handle.await;
    }
}

/// The only periodic read of state (§4.6): a snapshot of every connected
/// provider every `reconcile.safety_interval_s`.
pub async fn safety_loop(ctx: Arc<Ctx>, discovery: Arc<Discovery>, internal: Arc<EngineProvider>) {
    let _ = &discovery;
    loop {
        let seconds = crate::config::current(&ctx.policy)
            .reconcile
            .safety_interval_s
            .max(1);
        tokio::time::sleep(std::time::Duration::from_secs(u64::from(seconds))).await;
        let started = std::time::Instant::now();
        let connected: Vec<_> = ctx
            .store
            .with_conn(rows::providers_all)
            .unwrap_or_default()
            .into_iter()
            .filter(|p| {
                p.status == "connected"
                    && !providers::INTERNAL_PROVIDERS.contains(&p.provider.as_str())
            })
            .collect();
        for provider in connected {
            let since = since_of(&ctx, &provider.namespace, &provider.provider);
            if let Err(error) =
                snapshot_and_reconcile(&ctx, &provider.namespace, &provider.provider, since).await
            {
                tracing::warn!(provider = %provider.provider, %error, "safety snapshot failed");
            }
        }
        internal.refresh(&ctx).await;
        ctx.record_reconcile(now_ms(), started.elapsed().as_millis() as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D-77: a chat whose turn ended still has its schedule, which is what wakes it.
    #[test]
    fn a_job_left_behind_is_an_orphan_and_a_chats_schedule_is_not() {
        let store = crate::store::Store::open_in_memory().unwrap();
        let found = store
            .with_conn(|c| {
                c.execute_batch(
                    "INSERT INTO activities (id, kind, external_id, parent_id, management, owner_type, observed_state) VALUES
                       ('chat', 'agent.session', 's1', NULL, 'managed', 'user', 'completed'),
                       ('job', 'shell.job', 'j1', 'chat', 'managed', 'agent', 'running'),
                       ('poll', 'schedule', 'o1', 'chat', 'managed', 'agent', 'waiting');",
                )?;
                orphans(c, 1_000, 10_000)
            })
            .unwrap();
        assert_eq!(found, vec!["job"]);
    }

    #[test]
    fn a_vanished_process_is_judged_by_the_process_first() {
        assert_eq!(
            decide_vanished(true, true, true, Evidence::Alive),
            Verdict::Orphaned
        );
        assert_eq!(
            decide_vanished(true, true, true, Evidence::Dead),
            Verdict::Stopped("ended_while_unobserved")
        );
        assert_eq!(
            decide_vanished(true, true, false, Evidence::Dead),
            Verdict::Stopped("ended_while_unobserved")
        );
    }

    #[test]
    fn without_evidence_the_snapshot_decides_and_otherwise_it_stays_unknown() {
        assert_eq!(
            decide_vanished(true, true, true, Evidence::Unknown),
            Verdict::Stopped("removed_while_unobserved")
        );
        assert_eq!(
            decide_vanished(true, false, true, Evidence::Alive),
            Verdict::Stopped("removed_while_unobserved")
        );
        assert_eq!(
            decide_vanished(false, false, true, Evidence::Unknown),
            Verdict::Stopped("removed_while_unobserved")
        );
        assert_eq!(
            decide_vanished(false, false, false, Evidence::Unknown),
            Verdict::Unknown
        );
        assert_eq!(
            decide_vanished(true, true, false, Evidence::Unknown),
            Verdict::Unknown
        );
    }
}
