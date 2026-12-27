//! What an older redactor let into the store.
//!
//! Capture redacts before the first insert, so a shape the redactor learns
//! today protects only what is captured from today on. The rows that are
//! already there go through its built-in rules after each start and once a
//! day: nothing marks the store as done, since an older sentinel may be
//! writing to it, and the next version may know one shape more. A pattern of
//! the operator's holds from the moment it is written, and not for the past:
//! nobody can take back what one that takes too much took from every row.
//!
//! It is cheap because retention keeps it so: a handful of bundles and at
//! most a thousand messages a group, read in small pages, and a row is
//! written only when something in it goes. A second pass finds nothing.
//!
//! An older redactor also took only the beginning of some values, and left the
//! rest after its mark (`[redacted:key_value] dXNlcjpw…`). What that rest is
//! can only be told by its look, so it is taken once, from the rows that were
//! there before the first version that takes values whole opened the store:
//! what that one captured never had a rest, and a second time the word after
//! it would go.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::normalize::Normalizer;
use crate::redact::Redactor;
use crate::store::{Db, NamedRow, Statement, StepResult, Store, schema};
use crate::{ConfigCell, Counters, ErrorSourceV1, SentinelError, fingerprint, ids};

/// With the name of a table: the last of its rows that lost such a rest.
const THROUGH_KEY: &str = "whole_values_through:";
/// With the id of a group: the one that takes its failures since they read the
/// same.
pub(crate) const SAME_AS_KEY: &str = "same_as:";
/// How long the jobs of the queue wait for the groups. Past it they go on: a
/// problem that opens twice is said, a failure nobody counted is not.
const JOBS_WAIT: Duration = Duration::from_secs(10 * 60);
/// How often a row is read again that somebody else wrote in between.
const TRIES: usize = 5;
/// The most text one transaction carries, over which it ends with a row.
const BYTES: usize = 1024 * 1024;
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const RETRY: Duration = Duration::from_secs(1);
const LONGEST_RETRY: Duration = Duration::from_secs(5 * 60);

/// Where words of a failure are kept, or words about one.
#[derive(Clone, Copy)]
struct Table {
    name: &'static str,
    /// What tells its rows apart, in the order they are read. It begins with
    /// the id this worker made with the row, so it says when that was.
    key: &'static str,
    columns: &'static [&'static str],
    /// What is read beside them.
    beside: &'static [&'static str],
    /// How many rows one answer brings. Evidence can be a megabyte each.
    page: usize,
}

impl Table {
    fn select(&self) -> String {
        let columns = [self.columns, self.beside].concat().join(", ");
        format!(
            "SELECT {} AS row_key, {columns} FROM {}",
            self.key, self.name
        )
    }
}

const fn table(name: &'static str, columns: &'static [&'static str]) -> Table {
    Table {
        name,
        key: "id",
        columns,
        beside: &[],
        page: 25,
    }
}

/// Until a group is through, its next failure opens another.
const GROUPS: [Table; 1] = [Table {
    beside: &[
        "source",
        "namespace",
        "service_name",
        "function_id",
        "exception_type",
    ],
    ..table(
        "sentinel_groups",
        &["title", "summary", "triage", "message_sample"],
    )
}];
const THE_REST: [Table; 6] = [
    Table {
        page: 5,
        ..table("sentinel_occurrences", &["message", "evidence"])
    },
    table("sentinel_investigations", &["error"]),
    Table {
        key: "investigation_id || ':' || group_id",
        page: 5,
        ..table("sentinel_investigation_members", &["evidence"])
    },
    table("sentinel_diagnoses", &["diagnosis", "raw_result"]),
    table("sentinel_notes", &["text"]),
    Table {
        key: "investigation_id",
        page: 5,
        ..table("sentinel_joint_requests", &["payload"])
    },
];

/// The columns that hold a failure's own words, read the way capture reads
/// them. The others hold documents of this worker's.
const WORDS: [&str; 5] = ["title", "summary", "message_sample", "message", "text"];

/// Keep what is stored without secrets for as long as the worker runs. The
/// groups go first, and only then may a job of the queue look for the group of
/// its failure; everything else goes while they run.
pub async fn keep<D: Db>(store: Arc<Store<D>>, config: ConfigCell, counters: Arc<Counters>) {
    {
        let groups = until_it_ends(&store, &config, &counters, &GROUPS);
        tokio::pin!(groups);
        if tokio::time::timeout(JOBS_WAIT, &mut groups).await.is_err() {
            tracing::warn!(
                "the groups already stored are not through yet; new failures go on, \
                 and one of a group that still waits opens another"
            );
            counters.let_jobs_go();
            groups.await;
        }
    }
    counters.let_jobs_go();
    let mut told = 0;
    loop {
        counters.set_pass(|pass| pass.rows_read = 0);
        // The groups again: another sentinel on this store may have written one.
        until_it_ends(&store, &config, &counters, &GROUPS).await;
        until_it_ends(&store, &config, &counters, &THE_REST).await;
        counters.set_pass(|pass| pass.finished_ms = Some(ids::now_ms()));
        let rows = counters.pass().rows_rewritten - told;
        if rows > 0 {
            tracing::info!(rows, "redacted what an older version had stored");
        }
        told += rows;
        tokio::time::sleep(EVERY).await;
    }
}

/// Go through `tables` until the end is reached, each time from where the last
/// one stopped, and say in the status why it did. The database worker restarts,
/// a disk fills up, a call takes too long: none of them may cost a day, and on
/// a busy machine the last of them comes back before a large store is read.
async fn until_it_ends<D: Db>(
    store: &Store<D>,
    config: &ConfigCell,
    counters: &Counters,
    tables: &[Table],
) {
    let mut wait = RETRY;
    let mut place = Place::default();
    loop {
        let numbers = &config.read().await.fingerprint.identity_numbers.clone();
        let normalizer = Normalizer::new(numbers);
        let error = match go(store, &normalizer, counters, tables, &mut place).await {
            Ok(()) => return counters.set_pass(|pass| pass.error = None),
            Err(error) => Redactor::default().redact(&error.to_string()).0,
        };
        tracing::warn!(%error, ?wait, "could not go through the store; it is tried again");
        counters.set_pass(|pass| pass.error = Some(error));
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(LONGEST_RETRY);
    }
}

/// One pass over everything stored. What it did is in `counters`.
pub async fn rescan<D: Db>(
    store: &Store<D>,
    normalizer: &Normalizer,
    counters: &Counters,
) -> Result<(), SentinelError> {
    for tables in [&GROUPS[..], &THE_REST] {
        go(store, normalizer, counters, tables, &mut Place::default()).await?;
    }
    Ok(())
}

/// How far a pass has come: every row up to here was read and written.
#[derive(Default)]
struct Place {
    table: usize,
    after: String,
}

async fn go<D: Db>(
    store: &Store<D>,
    normalizer: &Normalizer,
    counters: &Counters,
    tables: &[Table],
    place: &mut Place,
) -> Result<(), SentinelError> {
    let pass = Pass {
        store,
        normalizer,
        counters,
        since_ms: meta(store, schema::WHOLE_VALUES_SINCE_KEY)
            .await?
            .and_then(|since| since.parse().ok())
            .unwrap_or(0),
        sqlite: store.db().is_sqlite().await?,
        now: Redactor::default(),
        before: Redactor::for_stored(),
    };
    while let Some(table) = tables.get(place.table) {
        pass.over(table, &mut place.after).await?;
        *place = Place {
            table: place.table + 1,
            ..Place::default()
        };
    }
    Ok(())
}

/// The group that takes the failures of this one, when both read the same. That
/// one can have left them to a third since.
pub(crate) async fn same_as<D: Db>(
    store: &Store<D>,
    group_id: &str,
) -> Result<Option<String>, SentinelError> {
    let mut seen = std::collections::BTreeSet::from([group_id.to_string()]);
    let mut takes = None;
    loop {
        let at = takes.as_deref().unwrap_or(group_id);
        match meta(store, &format!("{SAME_AS_KEY}{at}")).await? {
            Some(next) if seen.insert(next.clone()) => takes = Some(next),
            _ => return Ok(takes),
        }
    }
}

async fn meta<D: Db>(store: &Store<D>, key: &str) -> Result<Option<String>, SentinelError> {
    let rows = store
        .db()
        .query(
            "SELECT value FROM sentinel_meta WHERE key = ?",
            vec![json!(key)],
        )
        .await?;
    Ok(rows
        .first()
        .and_then(|row| Some(column(row, "value")?.to_string())))
}

struct Pass<'a, D: Db> {
    store: &'a Store<D>,
    normalizer: &'a Normalizer,
    counters: &'a Counters,
    since_ms: i64,
    sqlite: bool,
    now: Redactor,
    before: Redactor,
}

/// What takes the secrets out of one row. The first step says whether it did:
/// it changes nothing in a row that no longer holds what was read of it.
struct Rewrite {
    key: String,
    steps: Vec<Statement>,
}

impl Rewrite {
    fn bytes(&self) -> usize {
        let params = self.steps.iter().flat_map(|step| &step.params);
        params.filter_map(Value::as_str).map(str::len).sum()
    }
}

impl<D: Db> Pass<'_, D> {
    /// One table, from the row behind `after` on.
    async fn over(&self, table: &Table, after: &mut String) -> Result<(), SentinelError> {
        let page = format!(
            "{} WHERE {key} > ? ORDER BY {key} LIMIT {}",
            table.select(),
            table.page,
            key = table.key
        );
        let mut through = self.through(table).await?;
        loop {
            let rows = self.store.db().query(&page, vec![json!(after)]).await?;
            let mut last = "";
            let mut batch = Vec::new();
            for row in &rows {
                last = column(row, "row_key").unwrap_or_default();
                batch.extend(self.rewrite(table, last, row, &mut through));
                if batch.iter().map(Rewrite::bytes).sum::<usize>() > BYTES {
                    self.write(table, std::mem::take(&mut batch)).await?;
                }
            }
            self.write(table, batch).await?;
            if !last.is_empty() {
                *after = last.to_string();
            }
            self.counters
                .set_pass(|pass| pass.rows_read += rows.len() as u64);
            if rows.len() < table.page {
                return Ok(());
            }
        }
    }

    /// The last row of `table` that lost what an older version left behind.
    async fn through(&self, table: &Table) -> Result<String, SentinelError> {
        let through = meta(self.store, &format!("{THROUGH_KEY}{}", table.name)).await?;
        Ok(through.unwrap_or_default())
    }

    /// Several rows in one transaction, all of it or nothing: a group that lost
    /// its secret and not its old identity could never be told from another
    /// afterwards.
    async fn write(&self, table: &Table, batch: Vec<Rewrite>) -> Result<(), SentinelError> {
        if batch.is_empty() {
            return Ok(());
        }
        let steps = batch.iter().flat_map(|one| one.steps.clone()).collect();
        let done = self.erasing(steps).await?;
        let mut at = 0;
        for one in batch {
            let went = done.get(at).is_some_and(|step| step.affected_rows > 0);
            at += one.steps.len();
            if went || self.again(table, &one.key).await? {
                self.counters.set_pass(|pass| pass.rows_rewritten += 1);
            }
        }
        Ok(())
    }

    /// A row that somebody else wrote since it was read, the pass of another
    /// sentinel on this store maybe. What it holds now is read again, and so is
    /// how far that pass has come. Answers whether it lost something here.
    async fn again(&self, table: &Table, key: &str) -> Result<bool, SentinelError> {
        let select = format!("{} WHERE {} = ?", table.select(), table.key);
        for _ in 0..TRIES {
            let mut through = self.through(table).await?;
            let rows = self.store.db().query(&select, vec![json!(key)]).await?;
            let rewrite = rows
                .first()
                .and_then(|row| self.rewrite(table, key, row, &mut through));
            let Some(rewrite) = rewrite else {
                return Ok(false);
            };
            let done = self.erasing(rewrite.steps).await?;
            if done.first().is_some_and(|step| step.affected_rows > 0) {
                return Ok(true);
            }
        }
        Err(SentinelError::dependency(format!(
            "{} {key} is written all the time",
            table.name
        )))
    }

    /// What one row loses, or `None` when it holds nothing to lose.
    ///
    /// `through` is the last row that lost what an older version left behind,
    /// and this one once it is written. A row of that time is only written when
    /// the store says the same: one that could not be keeps those after it
    /// waiting, or they would be the last ones and nobody came back for it.
    fn rewrite(
        &self,
        table: &Table,
        key: &str,
        row: &NamedRow,
        through: &mut String,
    ) -> Option<Rewrite> {
        let old = key > through.as_str() && written_ms(key).is_some_and(|at| at < self.since_ms);
        let redactor = if old { &self.before } else { &self.now };
        // A column, what it holds, and what it holds without its secrets.
        let changed: Vec<(&str, &str, String)> = table
            .columns
            .iter()
            .filter_map(|name| {
                let was = column(row, name)?;
                Some((*name, was, redacted(redactor, name, was)?))
            })
            .collect();
        let (first, _, first_is) = changed.first()?;
        let of = |between: &str| {
            let parts: Vec<_> = changed.iter().map(|c| format!("{} = ?", c.0)).collect();
            parts.join(between)
        };
        let (name, key_of) = (table.name, table.key);
        let note = json!(format!("{THROUGH_KEY}{name}"));
        let mut update = format!(
            "UPDATE {name} SET {} WHERE {key_of} = ? AND {}",
            of(", "),
            of(" AND ")
        );
        let mut params: Vec<Value> = changed.iter().map(|(_, _, is)| json!(is)).collect();
        params.push(json!(key));
        params.extend(changed.iter().map(|(_, was, _)| json!(was)));
        if old {
            update
                .push_str(" AND COALESCE((SELECT value FROM sentinel_meta WHERE key = ?), '') = ?");
            params.extend([note.clone(), json!(through)]);
            *through = key.to_string();
        }
        let mut steps = vec![Statement::new(update, params)];
        if let Some((_, was, is)) = changed.iter().find(|c| c.0 == "message_sample") {
            steps.extend(keep_identity(self.normalizer, key, row, was, is));
        }
        if old {
            steps.push(Statement::new(
                format!(
                    "INSERT INTO sentinel_meta (key, value) SELECT ?, ? \
                     WHERE EXISTS (SELECT 1 FROM {name} WHERE {key_of} = ? AND {first} = ?) \
                     ON CONFLICT (key) DO UPDATE SET value = excluded.value \
                     WHERE sentinel_meta.value < excluded.value"
                ),
                vec![note, json!(key), json!(key), json!(first_is)],
            ));
        }
        Some(Rewrite {
            key: key.to_string(),
            steps,
        })
    }

    /// A transaction that overwrites the text it replaces. SQLite only gives
    /// its place in the file back, where the text would stay until another
    /// takes it.
    async fn erasing(&self, mut steps: Vec<Statement>) -> Result<Vec<StepResult>, SentinelError> {
        if self.sqlite {
            steps.insert(0, Statement::new("PRAGMA secure_delete = ON", vec![]));
        }
        let mut done = self.store.db().transaction(&steps).await?;
        if self.sqlite && !done.is_empty() {
            done.remove(0);
        }
        Ok(done)
    }
}

/// `text` without its secrets, or `None` when it holds none. In a document a
/// value also goes by the name it is kept under.
fn redacted(redactor: &Redactor, name: &str, text: &str) -> Option<String> {
    let mut document = serde_json::from_str::<Value>(text)
        .ok()
        .filter(|value| !WORDS.contains(&name) && (value.is_object() || value.is_array()));
    let (new, hits) = match &mut document {
        Some(document) => {
            let hits = redactor.redact_json(document);
            (document.to_string(), hits)
        }
        None => redactor.redact(text),
    };
    (hits > 0).then_some(new)
}

/// The steps that keep a group in its place. It is known by its redacted
/// message, so one whose message just changed would be opened a second time by
/// its next failure: it goes on under the identity that failure will have, when
/// the old one is really what the store holds (the update says so).
///
/// Another group can have that identity already: it differed only in the
/// secret, or a failure opened it before this one was through. One of the two
/// goes on counting, the other keeps its history, and the store says which it
/// is. It is the one somebody hears of first ([`heard`]), or an open problem
/// would go quiet in one that was silenced for ever.
fn keep_identity(
    normalizer: &Normalizer,
    group_id: &str,
    row: &NamedRow,
    old: &str,
    new: &str,
) -> Vec<Statement> {
    let of = |name: &str| column(row, name).unwrap_or_default();
    let identity = |message: &str| {
        let message = normalizer.normalize(message);
        let (namespace, service) = (of("namespace"), of("service_name"));
        if of("source") == ErrorSourceV1::Log.as_str() {
            fingerprint::log_fingerprint(namespace, service, of("function_id"), &message)
        } else {
            fingerprint::trace_fingerprint(
                namespace,
                service,
                of("function_id"),
                column(row, "exception_type"),
                &message,
            )
        }
    };
    let (was, is) = (identity(old), identity(new));
    if was == is {
        return Vec::new();
    }
    // Three parts, where a failure's has five: none ever has this one.
    let nobodys = fingerprint::fingerprint(ErrorSourceV1::Trace, &["same as", group_id, &is]);
    vec![
        // The group that has the identity steps aside for one heard of before it.
        Statement::new(
            format!(
                "UPDATE sentinel_groups AS held SET fingerprint = ? \
                 WHERE held.fingerprint = ? AND EXISTS \
                 (SELECT 1 FROM sentinel_groups AS mine WHERE mine.id = ? \
                 AND mine.fingerprint = ? AND mine.message_sample = ? AND {} < {})",
                heard("mine"),
                heard("held")
            ),
            vec![
                json!(nobodys),
                json!(is),
                json!(group_id),
                json!(was),
                json!(new),
            ],
        ),
        Statement::new(
            format!(
                "INSERT INTO sentinel_meta (key, value) SELECT '{SAME_AS_KEY}' || id, ? \
                 FROM sentinel_groups WHERE fingerprint = ? ON CONFLICT (key) DO NOTHING"
            ),
            vec![json!(group_id), json!(nobodys)],
        ),
        Statement::new(
            "UPDATE sentinel_groups SET fingerprint = ? \
             WHERE id = ? AND fingerprint = ? AND message_sample = ? \
             AND NOT EXISTS (SELECT 1 FROM sentinel_groups WHERE fingerprint = ?)",
            vec![
                json!(is),
                json!(group_id),
                json!(was),
                json!(new),
                json!(is),
            ],
        ),
        Statement::new(
            "INSERT INTO sentinel_meta (key, value) \
             SELECT ?, id FROM sentinel_groups WHERE fingerprint = ? AND EXISTS \
             (SELECT 1 FROM sentinel_groups WHERE id = ? AND fingerprint = ? AND message_sample = ?) \
             ON CONFLICT (key) DO NOTHING",
            vec![
                json!(format!("{SAME_AS_KEY}{group_id}")),
                json!(is),
                json!(group_id),
                json!(was),
                json!(new),
            ],
        ),
    ]
}

/// How soon somebody hears of the next failure of a group, the least first: one
/// that is open; one that is solved, which that failure opens again; one that
/// waits, for a version or for more failures; and one that is silenced for
/// ever. Of two alike, one that is not archived, and then the older.
fn heard(group: &str) -> String {
    format!(
        "(CASE WHEN {group}.status NOT IN ('resolved', 'ignored') THEN 0 \
         WHEN {group}.status = 'ignored' AND {group}.ignore_rule LIKE '%forever%' THEN 3 \
         WHEN {group}.status = 'ignored' AND {group}.ignore_rule IS NOT NULL THEN 2 \
         WHEN {group}.status = 'resolved' AND {group}.resolve_until_version_change = 1 THEN 2 \
         ELSE 1 END, {group}.archived, {group}.id)"
    )
}

/// When a row was written: every id of this worker's begins with it.
fn written_ms(id: &str) -> Option<i64> {
    i64::from_str_radix(id.split_once('_')?.1.get(..12)?, 16).ok()
}

fn column<'a>(row: &'a NamedRow, name: &str) -> Option<&'a str> {
    row.get(name).and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_says_when_its_row_was_written() {
        let before = crate::ids::now_ms();
        let at = written_ms(&crate::ids::group_id()).expect("a time");
        assert!((before..=crate::ids::now_ms()).contains(&at), "{at}");
        assert_eq!(written_ms("request-1"), None);
        assert_eq!(written_ms("inv_short"), None);
    }
}
