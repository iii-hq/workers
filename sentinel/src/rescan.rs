//! What an older redactor let into the store.
//!
//! Capture redacts before the first insert, so a shape the redactor learns
//! today protects only what is captured from today on. The rows that are
//! already there go through it in the background, after each start and once a
//! day: nothing marks the store as done, since an older sentinel may be
//! writing to it, and the next version may know one shape more.
//!
//! It is cheap because retention keeps it so: a handful of bundles and at
//! most a thousand messages a group, read in small pages, and a row is
//! written only when something in it goes. A second pass finds nothing.
//!
//! An older redactor also took only the beginning of some values, and left the
//! rest after its mark (`[redacted:key_value] dXNlcjpw…`). What that rest is
//! can only be told by its look, so it is taken once, from the rows that were
//! there before this version first opened the store: what it captured itself
//! never had a rest, and a second time the word after it would go.

use serde_json::{Value, json};

use crate::normalize::Normalizer;
use crate::redact::Redactor;
use crate::store::{Db, NamedRow, Statement, Store};
use crate::{ErrorSourceV1, SentinelError, fingerprint};

/// When a version that takes values whole first opened this store.
const SINCE_KEY: &str = "whole_values_since_ms";
/// With the name of a table: the last of its rows that lost such a rest.
const THROUGH_KEY: &str = "whole_values_through:";
const PAGE: usize = 25;

/// Where words of a failure are kept, or words about one.
#[derive(Clone, Copy)]
struct Table {
    name: &'static str,
    /// What tells its rows apart, in the order they are read. It begins with
    /// the id this worker made with the row, so it says when that was.
    key: &'static str,
    columns: &'static [&'static str],
}

const fn table(name: &'static str, columns: &'static [&'static str]) -> Table {
    Table {
        name,
        key: "id",
        columns,
    }
}

/// The groups first: until one is through, its next failure opens another.
const TABLES: [Table; 6] = [
    table(
        "sentinel_groups",
        &["title", "summary", "triage", "message_sample"],
    ),
    table("sentinel_occurrences", &["message", "evidence"]),
    table("sentinel_investigations", &["error"]),
    Table {
        name: "sentinel_investigation_members",
        key: "investigation_id || ':' || group_id",
        columns: &["evidence"],
    },
    table("sentinel_diagnoses", &["diagnosis", "raw_result"]),
    Table {
        name: "sentinel_joint_requests",
        key: "investigation_id",
        columns: &["payload"],
    },
];

/// The columns that hold a failure's own words, read the way capture reads
/// them. The others hold documents of this worker's.
const WORDS: [&str; 4] = ["title", "summary", "message_sample", "message"];

/// Redact what is stored, with the operator's own `patterns` too when they
/// are valid. Answers how many rows lost something.
pub async fn rescan<D: Db>(
    store: &Store<D>,
    patterns: &[String],
    normalizer: &Normalizer,
) -> Result<u64, SentinelError> {
    let pass = Pass {
        store,
        normalizer,
        since_ms: since_ms(store).await?,
        now: Redactor::new(patterns).unwrap_or_default(),
        before: Redactor::for_stored(patterns)
            .or_else(|_| Redactor::for_stored(&[]))
            .map_err(SentinelError::dependency)?,
    };
    let mut rewritten = 0;
    for table in TABLES {
        rewritten += pass.over(table).await?;
    }
    Ok(rewritten)
}

/// The first start writes the time down, and the later ones read it.
async fn since_ms<D: Db>(store: &Store<D>) -> Result<i64, SentinelError> {
    store
        .db()
        .execute(
            "INSERT INTO sentinel_meta (key, value) VALUES (?, ?) ON CONFLICT (key) DO NOTHING",
            vec![json!(SINCE_KEY), json!(crate::ids::now_ms().to_string())],
        )
        .await?;
    let since = meta(store, SINCE_KEY).await?;
    Ok(since.and_then(|since| since.parse().ok()).unwrap_or(0))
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
    since_ms: i64,
    now: Redactor,
    before: Redactor,
}

impl<D: Db> Pass<'_, D> {
    async fn over(&self, table: Table) -> Result<u64, SentinelError> {
        let Table {
            name: table,
            key,
            columns,
        } = table;
        let db = self.store.db();
        let page = format!(
            "SELECT {key} AS row_key, {} FROM {table} \
             WHERE {key} > ? ORDER BY {key} LIMIT {PAGE}",
            columns.join(", ")
        );
        let through_key = format!("{THROUGH_KEY}{table}");
        let through = meta(self.store, &through_key).await?.unwrap_or_default();
        let mut rewritten = 0;
        let mut after = String::new();
        loop {
            let rows = db.query(&page, vec![json!(after)]).await?;
            for row in &rows {
                after = column(row, "row_key").unwrap_or_default().to_string();
                let old =
                    after > through && written_ms(&after).is_some_and(|at| at < self.since_ms);
                let redactor = if old { &self.before } else { &self.now };
                let changed: Vec<(&str, &str, String)> = columns
                    .iter()
                    .filter_map(|name| {
                        let old = column(row, name)?;
                        Some((*name, old, redacted(redactor, name, old)?))
                    })
                    .collect();
                if changed.is_empty() {
                    continue;
                }
                // The old text in the condition: a row somebody rewrote since
                // it was read went through the new rules on the way in.
                let of = |sign: &str, between: &str| {
                    let parts: Vec<_> = changed
                        .iter()
                        .map(|c| format!("{} {sign} ?", c.0))
                        .collect();
                    parts.join(between)
                };
                let params = changed
                    .iter()
                    .map(|(_, _, new)| json!(new))
                    .chain([json!(after)])
                    .chain(changed.iter().map(|(_, old, _)| json!(old)))
                    .collect();
                let update = format!(
                    "UPDATE {table} SET {} WHERE {key} = ? AND {}",
                    of("=", ", "),
                    of("=", " AND ")
                );
                // Both or neither: a group that lost its secret and not its
                // old identity could never be told from another afterwards.
                let mut steps = vec![Statement::new(update, params)];
                if let Some((_, old, new)) = changed.iter().find(|c| c.0 == "message_sample") {
                    steps.extend(
                        keep_identity(self.store, self.normalizer, &after, old, new).await?,
                    );
                }
                if old {
                    steps.push(Statement::new(
                        "INSERT INTO sentinel_meta (key, value) VALUES (?, ?) \
                         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                        vec![json!(through_key), json!(after)],
                    ));
                }
                rewritten += db
                    .transaction(&steps)
                    .await?
                    .first()
                    .map_or(0, |step| step.affected_rows);
            }
            if rows.len() < PAGE {
                return Ok(rewritten);
            }
        }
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

/// The step that keeps a group in its place. It is known by its redacted
/// message, so one whose message just changed would be opened a second time by
/// its next failure: it goes on under the identity that failure will have, when
/// the old one is really what the store holds.
///
/// Two groups that differed only in the secret read the same now: the first
/// takes the identity, the other keeps its history.
async fn keep_identity<D: Db>(
    store: &Store<D>,
    normalizer: &Normalizer,
    group_id: &str,
    old: &str,
    new: &str,
) -> Result<Option<Statement>, SentinelError> {
    let rows = store
        .db()
        .query(
            "SELECT fingerprint, source, namespace, service_name, function_id, exception_type \
             FROM sentinel_groups WHERE id = ?",
            vec![json!(group_id)],
        )
        .await?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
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
    if was != of("fingerprint") || was == is {
        return Ok(None);
    }
    Ok(Some(Statement::new(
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
    )))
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
