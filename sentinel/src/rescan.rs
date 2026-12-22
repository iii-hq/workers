//! What an older redactor let into the store.
//!
//! Capture redacts before the first insert, so a shape the redactor learns
//! today protects only what is captured from today on. The rows that are
//! already there go through it once, in the background, after a start with
//! newer rules ([`redact::RULES_VERSION`](crate::redact::RULES_VERSION)).
//!
//! It is cheap because retention keeps it so: a handful of bundles and at
//! most a thousand messages a group, read in small pages, and a row is
//! written only when something in it goes. A pass that is cut short starts
//! over at the next boot, and finds less to do.

use serde_json::{Value, json};

use crate::normalize::Normalizer;
use crate::redact::{RULES_VERSION, Redactor};
use crate::store::{Db, NamedRow, Store};
use crate::{ErrorSourceV1, SentinelError, fingerprint};

const RULES_KEY: &str = "redaction_rules";
const PAGE: usize = 25;

/// Every column that holds words of a failure, or words about one.
const TABLES: [(&str, &str, &[&str]); 7] = [
    (
        "sentinel_groups",
        "id",
        &["title", "summary", "triage", "message_sample"],
    ),
    ("sentinel_occurrences", "id", &["message", "evidence"]),
    ("sentinel_investigations", "id", &["error"]),
    (
        "sentinel_investigation_members",
        "investigation_id || ':' || group_id",
        &["evidence"],
    ),
    ("sentinel_diagnoses", "id", &["diagnosis", "raw_result"]),
    ("sentinel_joint_requests", "request_id", &["payload"]),
    ("sentinel_notes", "id", &["text"]),
];

/// The columns that hold a failure's own words, read the way capture reads
/// them. The others hold documents of this worker's.
const WORDS: [&str; 5] = ["title", "summary", "message_sample", "message", "text"];

/// Redact what is stored, unless rules this new have been through it already.
/// Answers how many rows lost something.
pub async fn rescan<D: Db>(
    store: &Store<D>,
    redactor: &Redactor,
    normalizer: &Normalizer,
) -> Result<u64, SentinelError> {
    let done = store
        .db()
        .query(
            "SELECT value FROM sentinel_meta WHERE key = ?",
            vec![json!(RULES_KEY)],
        )
        .await?
        .first()
        .and_then(|row| column(row, "value")?.parse::<u32>().ok())
        .unwrap_or(0);
    if done >= RULES_VERSION {
        return Ok(0);
    }
    let mut rewritten = 0;
    for (table, key, columns) in TABLES {
        rewritten += rescan_table(store, redactor, normalizer, table, key, columns).await?;
    }
    store
        .db()
        .execute(
            "INSERT INTO sentinel_meta (key, value) VALUES (?, ?) \
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            vec![json!(RULES_KEY), json!(RULES_VERSION.to_string())],
        )
        .await?;
    Ok(rewritten)
}

async fn rescan_table<D: Db>(
    store: &Store<D>,
    redactor: &Redactor,
    normalizer: &Normalizer,
    table: &str,
    key: &str,
    columns: &[&str],
) -> Result<u64, SentinelError> {
    let page = format!(
        "SELECT {key} AS row_key, {} FROM {table} WHERE {key} > ? ORDER BY {key} LIMIT {PAGE}",
        columns.join(", ")
    );
    let mut rewritten = 0;
    let mut after = String::new();
    loop {
        let rows = store.db().query(&page, vec![json!(after)]).await?;
        for row in &rows {
            after = column(row, "row_key").unwrap_or_default().to_string();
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
            // The old text in the condition: a row somebody rewrote since it
            // was read went through the new rules on the way in.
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
            rewritten += store.db().execute(&update, params).await?;
            if let Some((_, old, new)) = changed.iter().find(|c| c.0 == "message_sample") {
                keep_identity(store, normalizer, &after, old, new).await?;
            }
        }
        if rows.len() < PAGE {
            return Ok(rewritten);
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

/// A group is known by its redacted message, so one whose message just
/// changed would be opened a second time by its next failure. It keeps its
/// place under the identity that failure will have, when the old one is
/// really what the store holds.
async fn keep_identity<D: Db>(
    store: &Store<D>,
    normalizer: &Normalizer,
    group_id: &str,
    old: &str,
    new: &str,
) -> Result<(), SentinelError> {
    let rows = store
        .db()
        .query(
            "SELECT fingerprint, source, namespace, service_name, function_id, exception_type \
             FROM sentinel_groups WHERE id = ?",
            vec![json!(group_id)],
        )
        .await?;
    let Some(row) = rows.first() else {
        return Ok(());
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
    if was != of("fingerprint") {
        return Ok(());
    }
    // Two groups that differed only in the secret read the same now: the
    // first keeps the identity, the other keeps its history.
    store
        .db()
        .execute(
            "UPDATE sentinel_groups SET fingerprint = ? WHERE id = ? \
             AND NOT EXISTS (SELECT 1 FROM sentinel_groups WHERE fingerprint = ?)",
            vec![json!(is), json!(group_id), json!(is)],
        )
        .await?;
    Ok(())
}

fn column<'a>(row: &'a NamedRow, name: &str) -> Option<&'a str> {
    row.get(name).and_then(Value::as_str)
}
