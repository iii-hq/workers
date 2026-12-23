//! `memory::journal`: what the memory learnt and what it dropped, by day of
//! the person's calendar, with who did it and why. The days and the texts
//! come from the banks' records, so they reach back before this worker kept
//! a journal; the authors and the reasons come from [`crate::journal`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::MemoryError;
use crate::journal::{By, Kind, Line, by_revision};
use crate::store::Bank;
use crate::types::{Memory, now_ms};
use crate::zone::{Clock, DAY_MS, date_of, parse};

pub const JOURNAL_ID: &str = "memory::journal";
pub const JOURNAL_DESC: &str = "Internal: what memory learnt and dropped since an instant, by day of a timezone's calendar, \
     with the text, who did it (you, a conversation, the nightly tidying) and why. Read only; \
     refused from inside a turn, as it reads every bank.";

/// Days a response spans at most.
const MAX_DAYS: i64 = 400;

/// How far apart the writes of a memory and of the one it replaces may be.
const RENEWED_MS: u64 = 60_000;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct JournalRequest {
    /// One bank; omitted: every bank.
    #[serde(default)]
    pub bank: Option<String>,
    /// From the day this instant (epoch ms) is in.
    pub since: u64,
    /// Whose days: an IANA name (`America/Sao_Paulo`). Omitted or unknown:
    /// UTC, and `clock.timezone` says so.
    #[serde(default)]
    pub zone: Option<String>,
    /// Entries at most, the newest: default 500, max 2000. The days always
    /// count every one.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Entries of these memories alone, at most 500: what a reader that has
    /// the others reads again after a change. The days still count every one,
    /// and `total` is of these.
    #[serde(default)]
    pub ids: Option<Vec<String>>,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct JournalDay {
    /// `YYYY-MM-DD` in the zone.
    pub day: String,
    /// When it begins, epoch ms.
    pub start: i64,
    /// Memories first learnt that day, whatever became of them. One that came
    /// in the place of another is new words for it: that is `dropped`.
    pub learnt: usize,
    /// Memories replaced or forgotten that day and not brought back since.
    pub dropped: usize,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct JournalEntry {
    /// Epoch ms.
    pub at: u64,
    pub kind: Kind,
    pub bank: String,
    /// The memory's id.
    pub id: String,
    pub text: String,
    /// On `replaced`: the id of the memory that took its place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub into: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Absent on a change made before the worker kept its journal, or over
    /// 90 days ago.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<By>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct JournalResponse {
    /// The zone's clock, from the oldest memory to a month ahead: every
    /// instant of a memory reads as a local date with it.
    pub clock: Clock,
    /// In order, today last, the empty ones included.
    pub days: Vec<JournalDay>,
    /// Newest first.
    pub entries: Vec<JournalEntry>,
    /// How many there are, those past `limit` included.
    pub total: usize,
}

pub async fn journal(deps: &Deps, req: JournalRequest) -> Result<JournalResponse, MemoryError> {
    crate::scope::human_only(JOURNAL_ID)?;
    if req.ids.as_ref().is_some_and(|ids| ids.len() > 500) {
        return Err(MemoryError::InvalidInput(
            "`ids` takes 500 memories at most".into(),
        ));
    }
    let store = deps.store().await;
    let banks: Vec<Arc<Bank>> = match &req.bank {
        Some(name) => vec![store.bank(name).await?],
        None => {
            let mut banks = Vec::new();
            for name in store.bank_names().await {
                banks.extend(store.bank(&name).await.ok());
            }
            banks
        }
    };
    let now = now_ms();
    let mut read = Vec::with_capacity(banks.len());
    for bank in &banks {
        let (records, lines) = bank.records_and_journal(0).await?;
        read.push((bank.name.as_str(), records, lines));
    }
    let ms = |at: u64| i64::try_from(at).unwrap_or(i64::MAX);
    let oldest = read
        .iter()
        .flat_map(|(_, records, _)| records)
        .map(|m| m.created_at.min(m.last_stated()))
        .min()
        .unwrap_or(now)
        .min(req.since);
    let (now, tz) = (ms(now), parse(req.zone.as_deref()));
    // A record dated absurdly early must not make the scan of the zone's
    // changes long: twenty years are enough for any memory.
    let from = ms(oldest).clamp(now - 20 * 366 * DAY_MS, now);
    let clock = Clock::over(tz, now, from, now + 31 * DAY_MS);
    let today = clock.day(now);
    let first = clock.day(ms(req.since)).clamp(today - MAX_DAYS + 1, today);
    let start = clock.day_start(first);

    let mut entries: Vec<JournalEntry> = read
        .iter()
        .flat_map(|(bank, records, lines)| changes(bank, records, lines))
        .filter(|entry| ms(entry.at) >= start)
        .collect();
    let mut days: Vec<JournalDay> = (first..=today)
        .map(|day| JournalDay {
            day: date_of(day),
            start: clock.day_start(day),
            learnt: 0,
            dropped: 0,
        })
        .collect();
    for entry in &entries {
        let Ok(day) = usize::try_from(clock.day(ms(entry.at)) - first) else {
            continue;
        };
        let Some(day) = days.get_mut(day) else {
            continue;
        };
        match entry.kind {
            Kind::Learnt => day.learnt += 1,
            Kind::Replaced | Kind::Forgotten => day.dropped += 1,
            _ => {}
        }
    }
    if let Some(ids) = req.ids {
        let ids: HashSet<String> = ids.into_iter().collect();
        entries.retain(|entry| ids.contains(&entry.id));
    }
    entries.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.id.cmp(&b.id)));
    let total = entries.len();
    entries.truncate(req.limit.unwrap_or(500).min(2_000));
    Ok(JournalResponse {
        clock,
        days,
        entries,
        total,
    })
}

/// What happened to a bank's memories: from the records, when each was learnt
/// and when it left; from the journal, the changes in between and the authors.
fn changes(bank: &str, records: &[Memory], lines: &[Line]) -> Vec<JournalEntry> {
    let written = by_revision(lines);
    let by_id: HashMap<&str, &Memory> = records.iter().map(|m| (m.id.as_str(), m)).collect();
    let entry = |m: &Memory, at: u64, kind: Kind, line: Option<&Line>| JournalEntry {
        at,
        kind,
        bank: bank.to_string(),
        id: m.id.clone(),
        text: m.text.clone(),
        into: None,
        reason: line.and_then(|l| l.reason.clone()),
        by: line.map(|l| l.by),
    };
    // The ones that came to take another's place.
    let renewed: HashSet<&str> = records
        .iter()
        .filter_map(|m| {
            let next = by_id.get(m.superseded_by.as_deref()?)?;
            (next.created_at.abs_diff(m.invalid_at?) < RENEWED_MS).then_some(next.id.as_str())
        })
        .collect();
    let mut out = Vec::new();
    for m in records {
        let mut last = written.get(&(m.id.as_str(), m.revision)).copied();
        if last.is_some_and(|line| line.kind == Kind::Undone) {
            // What was taken back can be that it was told again: it left when
            // it had, and who did that, and why, the line of then says.
            let before = lines.iter().rev().find(|line| {
                line.id == m.id
                    && line.revision < m.revision
                    && matches!(line.kind, Kind::Forgotten | Kind::Replaced | Kind::Moved)
            });
            if before.is_some() || m.invalid_at.is_some_and(|at| at != m.updated_at) {
                last = before;
            }
        }
        // `created_at` never repeats, so it can be a moment ahead of the clock.
        let left = m.invalid_at.map(|at| at.max(m.created_at));
        if let (Some(left), Some(line)) = (left, last) {
            match line.kind {
                // What made it was taken back: as if it had never been.
                Kind::Undone => continue,
                // Told in another bank now, which says when it was learnt.
                Kind::Moved => {
                    out.push(entry(m, left, Kind::Moved, last));
                    continue;
                }
                _ => {}
            }
        }
        // A person's rewording keeps the date: the newest words carry it.
        let successor = m.superseded_by.as_deref().and_then(|id| by_id.get(id));
        if !renewed.contains(m.id.as_str())
            && successor.is_none_or(|next| next.created_at != m.created_at)
        {
            let first = written.get(&(m.id.as_str(), 0)).copied();
            let mut learnt = entry(m, m.created_at, Kind::Learnt, first);
            learnt.by = learnt.by.or(Some(match &m.source {
                None => By::You,
                Some(_) => By::Agent,
            }));
            out.push(learnt);
        }
        if let Some(left) = left {
            let kind = if m.superseded_by.is_some() {
                Kind::Replaced
            } else {
                Kind::Forgotten
            };
            out.push(JournalEntry {
                into: m.superseded_by.clone(),
                ..entry(m, left, kind, last)
            });
        }
    }
    for line in lines {
        if !matches!(line.kind, Kind::Said | Kind::Changed | Kind::Back) {
            continue;
        }
        let undone = written
            .get(&(line.id.as_str(), line.revision + 1))
            .is_some_and(|next| next.kind == Kind::Undone);
        if let Some(m) = by_id.get(line.id.as_str()).filter(|_| !undone) {
            out.push(entry(m, line.at, line.kind, Some(line)));
        }
    }
    // Newest first among changes of one memory in the same millisecond.
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WorkerConfig;
    use crate::functions::correct::{CorrectRequest, correct};
    use crate::functions::items::{self, MoveRequest, RestoreItem, RestoreRequest, SaveRequest};
    use serde_json::json;

    const DAY: u64 = DAY_MS as u64;

    fn deps(dir: &std::path::Path) -> Deps {
        crate::deps::offline_deps(
            dir,
            WorkerConfig {
                embeddings_enabled: false,
                ..WorkerConfig::default()
            },
        )
    }

    async fn save(deps: &Deps, bank: &str, text: &str) -> Memory {
        let req = json!({ "bank": bank, "text": text, "entities": ["shop"] });
        let req: SaveRequest = serde_json::from_value(req).unwrap();
        items::save(deps, req).await.unwrap().memory
    }

    async fn forget(deps: &Deps, bank: &str, id: &str) -> Memory {
        let req = serde_json::from_value(json!({ "bank": bank, "id": id })).unwrap();
        items::delete(deps, req).await.unwrap().memory
    }

    async fn read(deps: &Deps, bank: Option<&str>) -> JournalResponse {
        journal(
            deps,
            JournalRequest {
                bank: bank.map(str::to_string),
                since: now_ms() - 13 * DAY,
                zone: Some("America/Sao_Paulo".into()),
                limit: None,
                ids: None,
            },
        )
        .await
        .unwrap()
    }

    fn today(journal: &JournalResponse) -> (usize, usize) {
        let day = journal.days.last().unwrap();
        (day.learnt, day.dropped)
    }

    fn kinds(journal: &JournalResponse, id: &str) -> Vec<(Kind, Option<By>)> {
        let of = journal.entries.iter().filter(|e| e.id == id);
        let mut kinds: Vec<_> = of.map(|e| (e.kind, e.by)).collect();
        kinds.reverse();
        kinds
    }

    #[tokio::test]
    async fn a_day_counts_what_came_and_what_left() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let kept = save(&deps, "shop", "Releases leave on Fridays.").await;
        let gone = save(&deps, "shop", "The freeze starts at 17:00.").await;
        forget(&deps, "shop", &gone.id).await;
        save(&deps, "site", "The site is built with Astro.").await;

        let all = read(&deps, None).await;
        assert_eq!(all.days.len(), 14);
        assert_eq!(today(&all), (3, 1));
        assert_eq!(all.clock.timezone, "America/Sao_Paulo");
        assert_eq!(
            kinds(&all, &gone.id),
            [
                (Kind::Learnt, Some(By::You)),
                (Kind::Forgotten, Some(By::You))
            ]
        );
        assert_eq!(kinds(&all, &kept.id), [(Kind::Learnt, Some(By::You))]);
        assert_eq!(all.total, all.entries.len());

        assert_eq!(today(&read(&deps, Some("site")).await), (1, 0));
        assert!(
            matches!(
                journal(
                    &deps,
                    JournalRequest {
                        bank: Some("nowhere".into()),
                        since: 0,
                        zone: None,
                        limit: None,
                        ids: None,
                    }
                )
                .await,
                Err(MemoryError::BankNotFound(_))
            ),
            "an unknown bank is an error, not an empty journal"
        );
    }

    #[tokio::test]
    async fn only_the_memories_asked_for_are_listed_and_the_days_count_all() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let kept = save(&deps, "shop", "Releases leave on Fridays.").await;
        let gone = save(&deps, "shop", "The freeze starts at 17:00.").await;
        forget(&deps, "shop", &gone.id).await;
        let ask = |ids: serde_json::Value| {
            let since = now_ms() - DAY;
            serde_json::from_value(json!({ "bank": "shop", "since": since, "ids": ids })).unwrap()
        };
        let one = journal(&deps, ask(json!([gone.id, "nobody"]))).await;
        let one = one.unwrap();
        assert_eq!(today(&one), (2, 1));
        assert_eq!((one.total, one.entries.len()), (2, 2));
        assert_eq!(kinds(&one, &kept.id), []);
        let many = json!(vec!["x"; 501]);
        assert!(matches!(
            journal(&deps, ask(many)).await,
            Err(MemoryError::InvalidInput(_))
        ));
    }

    #[tokio::test]
    async fn words_that_take_anothers_place_are_not_a_new_memory() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let old = save(&deps, "shop", "The freeze starts at 17:00.").await;
        let new = save(&deps, "shop", "The freeze starts at 16:00.").await;
        let req = json!({ "bank": "shop", "id": old.id, "superseded_by": new.id });
        items::supersede(&deps, serde_json::from_value(req).unwrap())
            .await
            .unwrap();
        let all = read(&deps, None).await;
        // The old one was learnt today and replaced today.
        assert_eq!(today(&all), (1, 1));
        assert_eq!(kinds(&all, &new.id), []);
        let replaced = all.entries.iter().find(|e| e.kind == Kind::Replaced);
        assert_eq!(replaced.unwrap().into.as_deref(), Some(new.id.as_str()));
    }

    #[tokio::test]
    async fn an_undo_leaves_no_trace_of_the_change() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let first = save(&deps, "shop", "Releases leave on Fridays.").await;
        let again = save(&deps, "shop", "Releases leave on Fridays.").await;
        assert_eq!(again.corroboration, 1);
        let said = read(&deps, None).await;
        assert_eq!(
            kinds(&said, &first.id),
            [(Kind::Learnt, Some(By::You)), (Kind::Said, Some(By::You))]
        );
        let item = |m: &Memory, to| RestoreItem {
            bank: Some("shop".into()),
            id: m.id.clone(),
            revision: m.revision,
            to,
        };
        let undo = |memories| RestoreRequest { memories };
        let back = items::restore(&deps, undo(vec![item(&again, Some(0))]))
            .await
            .unwrap();
        assert!(back.restored);
        assert_eq!(back.memories[0].corroboration, 0);
        assert_eq!(back.memories[0].last_stated(), first.last_stated());
        let after = read(&deps, None).await;
        assert_eq!(kinds(&after, &first.id), [(Kind::Learnt, Some(By::You))]);

        // Taking back what made a memory: as if it had never been.
        let new = save(&deps, "shop", "Mira is at the fair.").await;
        items::restore(&deps, undo(vec![item(&new, None)]))
            .await
            .unwrap();
        let after = read(&deps, None).await;
        assert_eq!(kinds(&after, &new.id), []);
        assert_eq!(today(&after), (1, 0));
    }

    #[tokio::test]
    async fn taking_a_bring_back_back_keeps_what_happened_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let first = save(&deps, "shop", "Releases leave on Fridays.").await;
        let gone = forget(&deps, "shop", &first.id).await;
        let undo = |m: &Memory, to: u64| {
            serde_json::from_value::<RestoreRequest>(json!({ "memories": [
                { "bank": "shop", "id": m.id, "revision": m.revision, "to": to },
            ] }))
            .unwrap()
        };
        let told = [
            (Kind::Learnt, Some(By::You)),
            (Kind::Forgotten, Some(By::You)),
        ];
        let before = read(&deps, None).await;
        assert_eq!(
            (today(&before), kinds(&before, &first.id)),
            ((1, 1), told.to_vec())
        );
        // Brought back, and that taken back, twice.
        let mut at = gone.revision;
        for _ in 0..2 {
            let back = save(&deps, "shop", "Releases leave on Fridays.").await;
            assert_eq!(today(&read(&deps, None).await), (1, 0));
            let left = items::restore(&deps, undo(&back, at)).await.unwrap();
            assert!(!left.memories[0].is_live());
            at = left.memories[0].revision;
            let after = read(&deps, None).await;
            assert_eq!(
                (today(&after), kinds(&after, &first.id)),
                ((1, 1), told.to_vec())
            );
        }
    }

    #[tokio::test]
    async fn new_words_and_a_new_place_keep_the_day_it_was_learnt() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let old = save(&deps, "shop", "warehouse-api is slow at noon.").await;
        let shop = deps.store().await.bank("shop").await.unwrap();
        let long_ago = Memory {
            created_at: now_ms() - 5 * DAY,
            revision: 1,
            ..old.clone()
        };
        shop.commit(long_ago.clone()).await.unwrap();
        let new = correct(
            &deps,
            CorrectRequest {
                bank: Some("shop".into()),
                id: old.id.clone(),
                text: "warehouse-api is slow around noon.".into(),
                reason: "reworded by the person".into(),
                expected_memory: json!({ "revision": 1 }),
                keep_count: true,
            },
        )
        .await
        .unwrap();
        let new = new.memory.unwrap();
        let after = read(&deps, None).await;
        assert_eq!(
            today(&after),
            (0, 1),
            "replaced today, learnt five days ago"
        );
        assert_eq!(after.days.iter().map(|d| d.learnt).sum::<usize>(), 1);
        let replaced = after.entries.iter().find(|e| e.id == old.id).unwrap();
        assert_eq!(
            (replaced.kind, replaced.into.as_deref(), replaced.by),
            (Kind::Replaced, Some(new.id.as_str()), Some(By::You))
        );

        let moved = items::move_to(
            &deps,
            MoveRequest {
                id: new.id.clone(),
                from: "shop".into(),
                to: "main".into(),
                expected_memory: json!({ "revision": new.revision }),
            },
        )
        .await
        .unwrap();
        assert_eq!(moved.memory.unwrap().created_at, long_ago.created_at);
        let after = read(&deps, None).await;
        assert_eq!(after.days.iter().map(|d| d.learnt).sum::<usize>(), 1);
        assert_eq!(today(&after), (0, 1), "a move drops nothing");
    }

    #[tokio::test]
    async fn records_older_than_the_journal_still_have_their_days() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let kept = save(&deps, "shop", "Releases leave on Fridays.").await;
        let gone = forget(
            &deps,
            "shop",
            &save(&deps, "shop", "Gone long ago.").await.id,
        )
        .await;
        std::fs::remove_file(dir.path().join("shop").join(crate::journal::FILE)).unwrap();
        let journal = read(&deps, None).await;
        assert_eq!(today(&journal), (2, 1));
        assert_eq!(kinds(&journal, &kept.id), [(Kind::Learnt, Some(By::You))]);
        assert_eq!(
            kinds(&journal, &gone.id).last(),
            Some(&(Kind::Forgotten, None)),
            "nobody is named for it"
        );
    }
}
