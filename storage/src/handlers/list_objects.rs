//! `storage::listObjects` — paginated object/prefix listing.

use super::{AppState, err_to_str};
use crate::backend::{ListReq as BackendListReq, is_reserved_key};
use crate::error::{StorageError, backend_error_to_storage};
use crate::uri::object_uri;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const DEFAULT_LIMIT: u32 = 250;
const MAX_LIMIT: u32 = 1_000;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListObjectsReq {
    pub bucket: String,
    #[serde(default)]
    pub prefix: String,
    /// Directory separator. Use `/` for the bucket/folder explorer; omit it
    /// for a flat recursive listing.
    pub delimiter: Option<String>,
    pub cursor: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: u32,
}

fn default_limit() -> u32 {
    DEFAULT_LIMIT
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ObjectSummary {
    pub key: String,
    pub etag: String,
    pub size: u64,
    pub last_modified: DateTime<Utc>,
    pub content_type: Option<String>,
    /// `iii://storage/<bucket>/<key>`: show the person this, not a presigned
    /// URL. Absent for a key no reference can name (an empty, `.` or `..`
    /// segment, or a control character).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListObjectsResp {
    pub objects: Vec<ObjectSummary>,
    pub common_prefixes: Vec<String>,
    pub next_cursor: Option<String>,
}

pub async fn handle_list_objects(
    state: &AppState,
    req: ListObjectsReq,
) -> Result<ListObjectsResp, String> {
    if req.limit == 0 || req.limit > MAX_LIMIT {
        return Err(err_to_str(StorageError::ConfigError {
            message: format!("limit must be between 1 and {MAX_LIMIT}"),
        }));
    }
    if req.delimiter.as_deref().is_some_and(str::is_empty) {
        return Err(err_to_str(StorageError::ConfigError {
            message: "delimiter must not be empty".into(),
        }));
    }
    let backend = state.backend(&req.bucket).await.map_err(err_to_str)?;
    let response = backend
        .list(BackendListReq {
            prefix: req.prefix,
            delimiter: req.delimiter,
            cursor: req.cursor,
            limit: req.limit,
        })
        .await
        .map_err(|error| {
            err_to_str(backend_error_to_storage(
                error,
                backend.provider(),
                &req.bucket,
                "",
            ))
        })?;
    Ok(ListObjectsResp {
        // The worker's own keys (the S3 delete probe) are never listed.
        objects: response
            .objects
            .into_iter()
            .filter(|object| !is_reserved_key(&object.key))
            .map(|object| ObjectSummary {
                uri: object_uri(&req.bucket, &object.key),
                key: object.key,
                etag: object.etag,
                size: object.size,
                last_modified: object.last_modified,
                content_type: object.content_type,
            })
            .collect(),
        common_prefixes: response
            .common_prefixes
            .into_iter()
            .filter(|prefix| !is_reserved_key(prefix))
            .collect(),
        next_cursor: response.next_cursor,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::mock::MockBackend;
    use crate::backend::{Backend, ListResp, ObjectSummary as BackendObject};
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::Arc;

    #[tokio::test]
    async fn list_objects_has_uri() {
        let mock = Arc::new(MockBackend::default());
        let object = |key: &str| BackendObject {
            key: key.into(),
            etag: "\"e\"".into(),
            size: 5_900,
            last_modified: Utc::now(),
            content_type: Some("application/pdf".into()),
        };
        mock.responses.lock().unwrap().list = Some(Ok(ListResp {
            objects: vec![
                object("q4/summary.pdf"),
                object("q4/raw data.csv"),
                object("."),
                object(".."),
                object("a/../b"),
                object("a./b"),
            ],
            common_prefixes: vec!["q4/logs/".into()],
            next_cursor: None,
        }));
        let mut map = HashMap::new();
        map.insert("acme-reports".to_string(), mock as Arc<dyn Backend>);
        let state = AppState::new(map);
        let request: ListObjectsReq =
            serde_json::from_value(json!({"bucket": "acme-reports", "prefix": "q4/"})).unwrap();
        let listed =
            serde_json::to_value(handle_list_objects(&state, request).await.unwrap()).unwrap();
        assert_eq!(
            listed["objects"][0]["uri"],
            "iii://storage/acme-reports/q4/summary.pdf"
        );
        assert_eq!(
            listed["objects"][1]["uri"],
            "iii://storage/acme-reports/q4/raw%20data.csv"
        );
        assert_eq!(listed["objects"][1]["key"], "q4/raw data.csv");
        // Keys no reference can name are listed without one.
        for (index, key) in [(2, "."), (3, ".."), (4, "a/../b")] {
            assert_eq!(listed["objects"][index]["key"], key);
            assert!(
                listed["objects"][index].get("uri").is_none(),
                "{}",
                listed["objects"][index]
            );
        }
        assert_eq!(
            listed["objects"][5]["uri"],
            "iii://storage/acme-reports/a./b"
        );
        // Prefixes are folders, not objects: they stay plain strings.
        assert_eq!(listed["common_prefixes"], json!(["q4/logs/"]));
    }

    #[tokio::test]
    async fn the_worker_s_own_keys_are_never_listed() {
        let mock = Arc::new(MockBackend::default());
        let object = |key: &str| BackendObject {
            key: key.into(),
            etag: "\"e\"".into(),
            size: 1,
            last_modified: Utc::now(),
            content_type: None,
        };
        mock.responses.lock().unwrap().list = Some(Ok(ListResp {
            objects: vec![
                object(".iii-storage/probe/delete-if-match-1"),
                object("a.txt"),
            ],
            common_prefixes: vec![".iii-storage/".into(), "docs/".into()],
            next_cursor: None,
        }));
        let state = AppState::new(HashMap::from([("b".to_string(), mock as Arc<dyn Backend>)]));
        let listed = handle_list_objects(
            &state,
            serde_json::from_value(json!({"bucket": "b", "delimiter": "/"})).unwrap(),
        )
        .await
        .unwrap();
        let keys: Vec<&str> = listed.objects.iter().map(|o| o.key.as_str()).collect();
        assert_eq!(keys, vec!["a.txt"]);
        assert_eq!(listed.common_prefixes, vec!["docs/"]);
    }
}
