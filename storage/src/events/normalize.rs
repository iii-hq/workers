//! Map per-provider event JSON to the unified envelope dispatched to handlers.

use chrono::{DateTime, Utc};
use percent_encoding::percent_decode_str;
use serde::Serialize;
use serde_json::Value;
use thiserror::Error;

fn decode_s3_key(raw: &str) -> String {
    // S3 event notifications use application/x-www-form-urlencoded semantics
    // for the key: spaces become `+`, other special chars are %XX. We must
    // replace `+` first, BEFORE percent_decode_str runs, otherwise a literal
    // `+` in a percent-encoded form (e.g. `%2B`) would be decoded to `+` and
    // we'd incorrectly turn it into a space afterward.
    let plus_decoded = raw.replace('+', " ");
    percent_decode_str(&plus_decoded)
        .decode_utf8_lossy()
        .into_owned()
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, Hash)]
pub enum EventKind {
    Created,
    Deleted,
}

#[derive(Debug, Clone, Serialize)]
pub struct ObjectEventNormalized {
    pub bucket: String,
    pub key: String,
    pub size: u64,
    pub etag: String,
    pub content_type: Option<String>,
    pub created_at: Option<DateTime<Utc>>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub event_kind: EventKind,
    /// A delete that took an old version, or one just written over: the key
    /// may have an object still. Observers are told of it like of any other.
    pub old_version: bool,
    pub raw_event_id: String,
}

/// When the provider says it happened. A message may come late, or twice.
fn happened(at: Option<&Value>) -> Option<DateTime<Utc>> {
    let at = DateTime::parse_from_rfc3339(at?.as_str()?).ok()?;
    Some(at.with_timezone(&Utc))
}

#[derive(Debug, Error)]
pub enum NormalizeError {
    #[error("ignored event type: {0}")]
    Ignored(String),
    #[error("unmapped underlying bucket: {0}")]
    UnmappedBucket(String),
    #[error("malformed event: {0}")]
    Malformed(String),
}

pub fn normalize_s3(
    event: &Value,
    bucket_reverse: &dyn Fn(&str) -> Option<String>,
) -> Result<Vec<ObjectEventNormalized>, NormalizeError> {
    let records = event
        .get("Records")
        .and_then(|v| v.as_array())
        .ok_or_else(|| NormalizeError::Malformed("missing Records".into()))?;
    let mut out = Vec::new();
    for r in records {
        let event_name = r
            .get("eventName")
            .and_then(|v| v.as_str())
            .ok_or_else(|| NormalizeError::Malformed("missing eventName".into()))?;
        let kind = if event_name.starts_with("ObjectCreated:") {
            EventKind::Created
        } else if event_name.starts_with("ObjectRemoved:") {
            EventKind::Deleted
        } else {
            continue;
        };
        let underlying = r
            .pointer("/s3/bucket/name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| NormalizeError::Malformed("missing bucket name".into()))?;
        let bucket = bucket_reverse(underlying)
            .ok_or_else(|| NormalizeError::UnmappedBucket(underlying.to_string()))?;
        let key = r
            .pointer("/s3/object/key")
            .and_then(|v| v.as_str())
            .map(decode_s3_key)
            .unwrap_or_default();
        let size = r
            .pointer("/s3/object/size")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let etag = r
            .pointer("/s3/object/eTag")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let event_time = happened(r.get("eventTime"));
        // A bucket with versions names the one deleted. A delete that names
        // none leaves a marker there, which is another event.
        let old_version = event_name == "ObjectRemoved:Delete"
            && r.pointer("/s3/object/versionId")
                .and_then(|v| v.as_str())
                .is_some_and(|version| !matches!(version, "" | "null"));
        let raw_event_id = r
            .pointer("/responseElements/x-amz-request-id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        out.push(ObjectEventNormalized {
            bucket,
            key,
            size,
            etag,
            content_type: None,
            created_at: event_time.filter(|_| kind == EventKind::Created),
            deleted_at: event_time.filter(|_| kind == EventKind::Deleted),
            event_kind: kind,
            old_version,
            raw_event_id,
        });
    }
    Ok(out)
}

pub fn normalize_gcs(
    event: &Value,
    bucket_reverse: &dyn Fn(&str) -> Option<String>,
) -> Result<ObjectEventNormalized, NormalizeError> {
    let event_type = event
        .pointer("/attributes/eventType")
        .and_then(|v| v.as_str())
        .ok_or_else(|| NormalizeError::Malformed("missing eventType".into()))?;
    let kind = match event_type {
        "OBJECT_FINALIZE" => EventKind::Created,
        "OBJECT_DELETE" | "OBJECT_ARCHIVE" => EventKind::Deleted,
        other => return Err(NormalizeError::Ignored(other.to_string())),
    };
    let underlying = event
        .pointer("/attributes/bucketId")
        .and_then(|v| v.as_str())
        .ok_or_else(|| NormalizeError::Malformed("missing bucketId".into()))?;
    let bucket = bucket_reverse(underlying)
        .ok_or_else(|| NormalizeError::UnmappedBucket(underlying.to_string()))?;
    let key = event
        .pointer("/attributes/objectId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let size = event
        .pointer("/data/size")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let etag = event
        .pointer("/data/etag")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let content_type = event
        .pointer("/data/contentType")
        .and_then(|v| v.as_str())
        .map(String::from);
    let event_time = happened(event.pointer("/attributes/eventTime"));
    // The new one comes with an event of its own, before this or after it.
    let old_version = kind == EventKind::Deleted
        && event
            .pointer("/attributes/overwrittenByGeneration")
            .is_some();
    let raw_event_id = event
        .get("messageId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Ok(ObjectEventNormalized {
        bucket,
        key,
        size,
        etag,
        content_type,
        created_at: event_time.filter(|_| kind == EventKind::Created),
        deleted_at: event_time.filter(|_| kind == EventKind::Deleted),
        event_kind: kind,
        old_version,
        raw_event_id,
    })
}

pub fn normalize_r2(
    event: &Value,
    bucket_reverse: &dyn Fn(&str) -> Option<String>,
) -> Result<ObjectEventNormalized, NormalizeError> {
    let action = event
        .get("action")
        .and_then(|v| v.as_str())
        .ok_or_else(|| NormalizeError::Malformed("missing action".into()))?;
    let kind = match action {
        "PutObject" | "CompleteMultipartUpload" | "CopyObject" => EventKind::Created,
        "DeleteObject" | "DeleteObjects" => EventKind::Deleted,
        other => return Err(NormalizeError::Ignored(other.to_string())),
    };
    let underlying = event
        .get("bucket")
        .and_then(|v| v.as_str())
        .ok_or_else(|| NormalizeError::Malformed("missing bucket".into()))?;
    let bucket = bucket_reverse(underlying)
        .ok_or_else(|| NormalizeError::UnmappedBucket(underlying.to_string()))?;
    let key = event
        .get("object")
        .and_then(|v| v.get("key"))
        .and_then(|v| v.as_str())
        .map(decode_s3_key)
        .unwrap_or_default();
    let size = event
        .get("object")
        .and_then(|v| v.get("size"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let etag = event
        .get("object")
        .and_then(|v| v.get("eTag"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let event_time = happened(event.get("eventTime"));
    let raw_event_id = event
        .get("messageId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Ok(ObjectEventNormalized {
        bucket,
        key,
        size,
        etag,
        content_type: None,
        created_at: event_time.filter(|_| kind == EventKind::Created),
        deleted_at: event_time.filter(|_| kind == EventKind::Deleted),
        event_kind: kind,
        old_version: false,
        raw_event_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/events/{}.json",
            env!("CARGO_MANIFEST_DIR"),
            name
        );
        let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        serde_json::from_str(&raw).unwrap()
    }

    #[test]
    fn s3_object_created_normalizes() {
        let ev = fixture("s3_object_created");
        let n = normalize_s3(&ev, &|under| {
            (under == "my-app-uploads").then(|| "uploads".to_string())
        })
        .unwrap();
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].bucket, "uploads");
        assert_eq!(n[0].key, "u/1/profile.jpg");
        assert_eq!(n[0].size, 1024);
        assert!(matches!(n[0].event_kind, EventKind::Created));
        assert!(n[0].created_at.is_some());
        assert!(n[0].deleted_at.is_none());
    }

    #[test]
    fn s3_object_removed_normalizes() {
        let ev = fixture("s3_object_removed");
        let n = normalize_s3(&ev, &|under| {
            (under == "my-app-uploads").then(|| "uploads".to_string())
        })
        .unwrap();
        assert_eq!(n.len(), 1);
        assert!(matches!(n[0].event_kind, EventKind::Deleted));
        assert!(n[0].deleted_at.is_some());
    }

    #[test]
    fn gcs_finalize_normalizes() {
        let ev = fixture("gcs_object_finalize");
        let n = normalize_gcs(&ev, &|under| {
            (under == "my-app-documents").then(|| "documents".to_string())
        })
        .unwrap();
        assert_eq!(n.bucket, "documents");
        assert_eq!(n.size, 204800);
        assert!(matches!(n.event_kind, EventKind::Created));
        assert_eq!(n.content_type.as_deref(), Some("application/pdf"));
    }

    #[test]
    fn gcs_delete_normalizes() {
        let ev = fixture("gcs_object_delete");
        let n = normalize_gcs(&ev, &|under| {
            (under == "my-app-documents").then(|| "documents".to_string())
        })
        .unwrap();
        assert!(matches!(n.event_kind, EventKind::Deleted));
    }

    #[test]
    fn r2_put_normalizes() {
        let ev = fixture("r2_put_object");
        let n = normalize_r2(&ev, &|under| {
            (under == "avatars").then(|| "avatars".to_string())
        })
        .unwrap();
        assert!(matches!(n.event_kind, EventKind::Created));
        assert_eq!(n.size, 51200);
    }

    #[test]
    fn r2_delete_normalizes() {
        let ev = fixture("r2_delete_object");
        let n = normalize_r2(&ev, &|under| {
            (under == "avatars").then(|| "avatars".to_string())
        })
        .unwrap();
        assert!(matches!(n.event_kind, EventKind::Deleted));
    }

    #[test]
    fn gcs_and_r2_events_carry_the_time_they_happened() {
        let at = "2023-04-05T06:07:08.123456Z";
        let expected = at.parse::<DateTime<Utc>>().unwrap();
        let bucket = |_: &str| Some("a".to_string());
        let told = |kind: &str| {
            let event = serde_json::json!({ "attributes": {
                "eventType": kind, "eventTime": at, "bucketId": "b", "objectId": "k",
            } });
            normalize_gcs(&event, &bucket).unwrap()
        };
        assert_eq!(told("OBJECT_FINALIZE").created_at, Some(expected));
        assert_eq!(told("OBJECT_DELETE").deleted_at, Some(expected));
        let told = |action: &str| {
            let event = serde_json::json!({
                "action": action, "bucket": "b", "object": { "key": "k" }, "eventTime": at,
            });
            normalize_r2(&event, &bucket).unwrap()
        };
        assert_eq!(told("PutObject").created_at, Some(expected));
        assert_eq!(told("DeleteObject").deleted_at, Some(expected));
    }

    #[test]
    fn unmapped_bucket_returns_error_for_s3() {
        let ev = fixture("s3_object_created");
        match normalize_s3(&ev, &|_| None) {
            Err(NormalizeError::UnmappedBucket(_)) => {}
            other => panic!("expected UnmappedBucket, got {other:?}"),
        }
    }

    #[test]
    fn malformed_s3_event_returns_error() {
        let ev: Value = serde_json::json!({"NotRecords": []});
        let r = normalize_s3(&ev, &|_| None);
        assert!(matches!(r, Err(NormalizeError::Malformed(_))));
    }

    #[test]
    fn s3_percent_encoded_key_is_decoded() {
        let ev: Value = serde_json::json!({
            "Records": [{
                "eventName": "ObjectCreated:Put",
                "eventTime": "2024-01-01T00:00:00Z",
                "s3": {
                    "bucket": { "name": "my-app-uploads" },
                    "object": {
                        "key": "u/1/has%20space.jpg",
                        "size": 10,
                        "eTag": "x"
                    }
                },
                "responseElements": { "x-amz-request-id": "req-1" }
            }]
        });
        let n = normalize_s3(&ev, &|under| {
            (under == "my-app-uploads").then(|| "uploads".to_string())
        })
        .unwrap();
        assert_eq!(n[0].key, "u/1/has space.jpg");
    }

    #[test]
    fn r2_percent_encoded_key_is_decoded() {
        let ev: Value = serde_json::json!({
            "action": "PutObject",
            "bucket": "avatars",
            "object": { "key": "users%2F42%2Favatar.png", "size": 5, "eTag": "y" }
        });
        let n = normalize_r2(&ev, &|under| {
            (under == "avatars").then(|| "avatars".to_string())
        })
        .unwrap();
        assert_eq!(n.key, "users/42/avatar.png");
    }

    #[test]
    fn ignored_gcs_event_type_returns_error() {
        let ev: Value = serde_json::json!({
            "attributes": {
                "eventType": "OBJECT_METADATA_UPDATE",
                "bucketId": "x"
            }
        });
        let r = normalize_gcs(&ev, &|_| Some("x".into()));
        assert!(matches!(r, Err(NormalizeError::Ignored(_))));
    }
}
