//! A storage provider worker in memory: the provider contract of
//! `provider: worker` buckets (README, "Worker buckets"), served from a map.
//! The tests call it in-process and register it on a real engine.

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Mutex;

/// The functions of the contract, `copyObject` last (it is optional).
pub const OPERATIONS: [&str; 6] = [
    "putObject",
    "getObject",
    "headObject",
    "deleteObject",
    "listObjects",
    "copyObject",
];

#[derive(Clone)]
struct Object {
    body: Vec<u8>,
    content_type: String,
    metadata: HashMap<String, String>,
    etag: String,
}

#[derive(Default)]
pub struct MemoryProvider {
    objects: Mutex<BTreeMap<(String, String), Object>>,
    /// Every call, as `(operation, payload)`.
    pub calls: Mutex<Vec<(String, Value)>>,
    /// The right to read is lost; the one to look is not.
    pub refuse_reads: Mutex<bool>,
}

const LAST_MODIFIED: &str = "2026-01-01T00:00:00Z";

fn text(payload: &Value, field: &str) -> String {
    payload[field].as_str().unwrap_or_default().to_string()
}

fn failure(code: &str, extra: Value) -> Value {
    let mut error = json!({ "code": code, "message": code.to_lowercase() });
    if let (Some(error), Some(extra)) = (error.as_object_mut(), extra.as_object()) {
        error.extend(extra.clone());
    }
    json!({ "error": error })
}

impl MemoryProvider {
    /// Answer one call of `operation` the way a provider worker would.
    pub fn serve(&self, operation: &str, payload: Value) -> Value {
        self.calls
            .lock()
            .unwrap()
            .push((operation.to_string(), payload.clone()));
        let bucket = text(&payload, "bucket");
        let key = text(&payload, "key");
        let mut objects = self.objects.lock().unwrap();
        match operation {
            "putObject" => {
                let body = B64.decode(text(&payload, "body_base64")).unwrap();
                let etag = format!("\"{:x}\"", body.iter().map(|b| *b as u64).sum::<u64>());
                let size = body.len();
                let metadata =
                    serde_json::from_value(payload["metadata"].clone()).unwrap_or_default();
                objects.insert(
                    (bucket, key),
                    Object {
                        body,
                        content_type: text(&payload, "content_type"),
                        metadata,
                        etag: etag.clone(),
                    },
                );
                json!({ "etag": etag, "size": size })
            }
            "getObject" if *self.refuse_reads.lock().unwrap() => {
                failure("PROVIDER_AUTH_FAILED", json!({}))
            }
            "getObject" => {
                let Some(object) = objects.get(&(bucket, key)) else {
                    return failure("OBJECT_NOT_FOUND", json!({}));
                };
                let size = object.body.len() as u64;
                let offset = payload["offset"].as_u64().unwrap_or(0);
                if offset > size {
                    return failure("INVALID_RANGE", json!({ "size": size }));
                }
                let end = payload["length"]
                    .as_u64()
                    .map_or(size, |length| offset.saturating_add(length).min(size));
                if end - offset > payload["max_bytes"].as_u64().unwrap() {
                    return failure("OBJECT_TOO_LARGE", json!({ "size": end - offset }));
                }
                json!({
                    "body_base64": B64.encode(&object.body[offset as usize..end as usize]),
                    "content_type": object.content_type,
                    "etag": object.etag,
                    "last_modified": LAST_MODIFIED,
                    "size": size,
                    "offset": offset,
                })
            }
            "headObject" => match objects.get(&(bucket, key)) {
                Some(object) => json!({
                    "content_type": object.content_type,
                    "etag": object.etag,
                    "last_modified": LAST_MODIFIED,
                    "size": object.body.len(),
                    "metadata": object.metadata,
                }),
                None => failure("OBJECT_NOT_FOUND", json!({})),
            },
            "deleteObject" => {
                json!({ "deleted": objects.remove(&(bucket, key)).is_some() })
            }
            "listObjects" => {
                let prefix = text(&payload, "prefix");
                let delimiter = payload["delimiter"].as_str();
                // An opaque cursor: `k:<key>` resumes after that key, `p:<prefix>`
                // after every key under a rolled-up prefix (keys sharing a
                // prefix sort together, so they are skipped as one run).
                let (after, past_prefix) = match payload["cursor"].as_str() {
                    Some(cursor) if cursor.starts_with("p:") => (cursor[2..].to_string(), true),
                    Some(cursor) => (
                        cursor.strip_prefix("k:").unwrap_or(cursor).to_string(),
                        false,
                    ),
                    None => (String::new(), false),
                };
                let limit = payload["limit"].as_u64().unwrap() as usize;
                let mut listed = Vec::new();
                let mut prefixes = BTreeSet::new();
                let mut next_cursor = None;
                // The cursor is the last entry handed out.
                let mut last: Option<String> = None;
                for ((_, key), object) in
                    objects
                        .range((bucket.clone(), after.clone())..)
                        .filter(|((b, k), _)| {
                            *b == bucket
                                && *k > after
                                && !(past_prefix && k.starts_with(&after))
                                && k.starts_with(&prefix)
                        })
                {
                    let rest = &key[prefix.len()..];
                    let rolled = delimiter.and_then(|d| {
                        rest.find(d)
                            .map(|i| format!("{prefix}{}", &rest[..i + d.len()]))
                    });
                    if rolled.as_ref().is_some_and(|p| prefixes.contains(p)) {
                        continue;
                    }
                    if listed.len() + prefixes.len() == limit {
                        next_cursor = last;
                        break;
                    }
                    match rolled {
                        Some(rolled) => {
                            last = Some(format!("p:{rolled}"));
                            prefixes.insert(rolled);
                        }
                        None => {
                            last = Some(format!("k:{key}"));
                            listed.push(json!({
                                "key": key,
                                "etag": object.etag,
                                "size": object.body.len(),
                                "last_modified": LAST_MODIFIED,
                                "content_type": object.content_type,
                            }));
                        }
                    }
                }
                json!({
                    "objects": listed,
                    "common_prefixes": prefixes,
                    "next_cursor": next_cursor,
                })
            }
            "copyObject" => {
                let source = (
                    text(&payload, "source_bucket"),
                    text(&payload, "source_key"),
                );
                let Some(mut object) = objects.get(&source).cloned() else {
                    return failure("OBJECT_NOT_FOUND", json!({}));
                };
                if let Some(content_type) = payload["content_type"].as_str() {
                    object.content_type = content_type.to_string();
                }
                if let Ok(metadata) = serde_json::from_value(payload["metadata"].clone()) {
                    object.metadata = metadata;
                }
                let reply = json!({ "etag": object.etag, "size": object.body.len() });
                objects.insert((bucket, key), object);
                reply
            }
            other => panic!("not a provider operation: {other}"),
        }
    }

    /// The operations called, in order.
    pub fn operations(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .map(|(operation, _)| operation.clone())
            .collect()
    }
}
