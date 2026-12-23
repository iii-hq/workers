//! Retirement of expired memories. A work-item line that no turn is told any
//! more ([`Memory::expired`]) is tombstoned once it was last stated
//! `retire_expired_after_days` ago, so a busy bank stops growing with
//! finished work it never injects.

use std::sync::Arc;
use std::time::Duration;

use crate::deps::Deps;
use crate::journal::{By, Cause};
use crate::types::{Memory, TRANSIENT_TAG, now_ms};

const DAY_MS: u64 = 86_400_000;
const REASON: &str = "expired work item: last stated past retire_expired_after_days";

/// Whether the sweep may retire `m`: expired, last stated over `cutoff` ms
/// before `now`, and safe to drop. A line tagged [`TRANSIENT_TAG`] stays: a
/// recurring status ("on call this week") said again word for word must
/// reinforce it, and a tombstone would drop the restatement as known. So does
/// one with a change word: it may still hide an older line that states the
/// value it changed (`select`), which would then be told again.
fn retirable(m: &Memory, now: u64, cutoff: u64) -> bool {
    m.expired(now)
        && now.saturating_sub(m.last_stated()) > cutoff
        && !m.tags.iter().any(|t| t == TRANSIENT_TAG)
        && !crate::extract::states_a_change(&m.text)
}

/// Tombstones every live memory of `bank_name` the sweep may retire, as
/// `memory::delete` does; one restated or edited since the read is left for
/// the next sweep. `days` 0 retires nothing. Returns how many it retired.
pub async fn retire_expired(deps: &Deps, bank_name: &str, now: u64, days: u64) -> usize {
    if days == 0 {
        return 0;
    }
    let Ok(bank) = deps.store().await.bank(bank_name).await else {
        return 0;
    };
    let cutoff = days.saturating_mul(DAY_MS);
    let stale: Vec<Memory> = bank
        .list(usize::MAX, 0, false, None)
        .await
        .0
        .into_iter()
        .filter(|m| retirable(m, now, cutoff))
        .collect();
    let mut retired = 0;
    for memory in stale {
        let cause = Cause::by(By::Nightly).why(Some(REASON));
        match crate::functions::items::tombstone(deps, &bank, memory, cause).await {
            Ok(Some(_)) => retired += 1,
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(bank = bank_name, error = %e, "retiring an expired memory failed");
                break;
            }
        }
    }
    retired
}

/// The sweep over every bank: 5 minutes after boot, then hourly. The limit
/// is read on each pass, so a config change applies on the next one.
pub fn retire_all(deps: Arc<Deps>) {
    tokio::spawn(async move {
        let mut wait = Duration::from_secs(300);
        loop {
            tokio::time::sleep(wait).await;
            wait = Duration::from_secs(3_600);
            let days = deps.config().await.retire_expired_after_days;
            for bank in deps.store().await.bank_names().await {
                let retired = retire_expired(&deps, &bank, now_ms(), days).await;
                if retired > 0 {
                    tracing::info!(bank, retired, "retired expired memories");
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WorkerConfig;
    use crate::types::Confidence;

    fn line(id: &str, text: &str, days_ago: u64, now: u64) -> Memory {
        let at = now - days_ago * DAY_MS;
        Memory {
            id: id.into(),
            text: text.into(),
            entities: vec![],
            tags: vec![],
            confidence: Confidence::Extracted,
            corroboration: 0,
            pinned: false,
            source: None,
            created_at: at,
            updated_at: at,
            invalid_at: None,
            superseded_by: None,
            revision: 0,
            stated_at: Some(at),
        }
    }

    #[tokio::test]
    async fn only_an_old_work_item_line_that_hides_nothing_is_retired() {
        let dir = tempfile::tempdir().unwrap();
        let deps = crate::deps::offline_deps(dir.path(), WorkerConfig::default());
        let now = now_ms();
        let bank = deps.store().await.ensure_bank("b", None).await.unwrap().0;
        let change = "KAN-158 moved the nightly backup job to 04:00 now.";
        assert!(crate::extract::states_a_change(change));
        for m in [
            line("old", "KAN-162 went back to In review.", 40, now),
            Memory {
                pinned: true,
                ..line("pinned", "KAN-170 is due 2026-12-20.", 40, now)
            },
            line("recent", "PR #1944 is waiting for review.", 10, now),
            line(
                "fact",
                "The bundle is built with pnpm build:bundle.",
                40,
                now,
            ),
            Memory {
                tags: vec![TRANSIENT_TAG.into()],
                ..line("transient", "The user is on call this week.", 40, now)
            },
            // It may hide "The nightly backup runs at 02:00.": retired, 02:00 is told again.
            line("change", change, 40, now),
            line(
                "change-pt",
                "O KAN-158 mudou o backup noturno para 04:00.",
                40,
                now,
            ),
        ] {
            bank.commit(m).await.unwrap();
        }
        assert_eq!(retire_expired(&deps, "b", now, 0).await, 0, "0 keeps them");
        assert_eq!(retire_expired(&deps, "b", now, 30).await, 1);
        let old = bank.get("old").await.unwrap();
        assert!(
            old.invalid_at.is_some(),
            "tombstoned, still readable: {old:?}"
        );
        for id in [
            "pinned",
            "recent",
            "fact",
            "transient",
            "change",
            "change-pt",
        ] {
            assert!(bank.get(id).await.unwrap().is_live(), "{id} stays");
        }
        // Nothing left to retire: the next sweep writes nothing.
        let log = dir.path().join("b").join("memories.jsonl");
        let before = std::fs::metadata(&log).unwrap().len();
        assert_eq!(retire_expired(&deps, "b", now, 30).await, 0);
        assert_eq!(std::fs::metadata(&log).unwrap().len(), before);
    }

    #[tokio::test]
    async fn a_line_changed_since_the_read_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let deps = crate::deps::offline_deps(dir.path(), WorkerConfig::default());
        let now = now_ms();
        let bank = deps.store().await.ensure_bank("b", None).await.unwrap().0;
        let read = line("old", "KAN-162 went back to In review.", 40, now);
        bank.commit(read.clone()).await.unwrap();
        // Restated after the sweep read it.
        bank.commit(Memory {
            stated_at: Some(now),
            revision: 1,
            ..read.clone()
        })
        .await
        .unwrap();
        let tombstoned =
            crate::functions::items::tombstone(&deps, &bank, read, Cause::by(By::Nightly))
                .await
                .unwrap();
        assert!(tombstoned.is_none());
        assert!(bank.get("old").await.unwrap().is_live());
    }
}
