//! `storage::deleteObjects` — delete up to 1,000 keys of one bucket in one
//! call: one DeleteObjects request on S3 and R2, one delete per key (a few
//! at a time) on GCS and local buckets.

use super::{AppState, err_to_str, error_parts, validate_key};
use crate::backend::BackendError;
use crate::error::{StorageError, backend_error_to_storage};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// The most keys one call takes (S3's DeleteObjects limit).
pub const MAX_KEYS: usize = 1000;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteObjectsReq {
    pub bucket: String,
    /// At most 1,000 different keys; a repeated key counts once.
    pub keys: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DeleteObjectsResp {
    /// Keys that hold no object after the call, removed by it or already
    /// absent, in request order.
    pub deleted: Vec<String>,
    /// Keys that could not be deleted, in request order.
    pub errors: Vec<DeleteObjectsError>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DeleteObjectsError {
    pub key: String,
    /// The error code a single `storage::deleteObject` would fail with
    /// (`INVALID_KEY`, `PROVIDER_AUTH_FAILED`, `PROVIDER_ERROR`, …).
    pub code: String,
    pub message: String,
}

pub async fn handle_delete_objects(
    state: &AppState,
    req: DeleteObjectsReq,
) -> Result<DeleteObjectsResp, String> {
    // Each key once, in request order: the limit is on keys to delete.
    let mut seen = HashSet::new();
    let order: Vec<String> = req
        .keys
        .into_iter()
        .filter(|key| seen.insert(key.clone()))
        .collect();
    if order.len() > MAX_KEYS {
        return Err(err_to_str(StorageError::ConfigError {
            message: format!(
                "invalid request: `keys`: at most {MAX_KEYS} different keys per call, got {}",
                order.len()
            ),
        }));
    }
    let backend = state.writable(&req.bucket).await.map_err(err_to_str)?;
    let mut results: HashMap<String, Result<(), StorageError>> = HashMap::new();
    let mut valid = Vec::new();
    for key in &order {
        match validate_key(key) {
            Ok(()) => valid.push(key.clone()),
            Err(error) => {
                results.insert(key.clone(), Err(error));
            }
        }
    }
    // Keys a whole-request failure left unanswered: the call still answers
    // for each key, with what failed.
    let mut unanswered: Option<(String, String)> = None;
    if !valid.is_empty() {
        let outcomes = match backend.delete_many(&valid).await {
            Ok(outcomes) => outcomes,
            Err(error) => {
                let (code, message) = error_parts(backend_error_to_storage(
                    error,
                    backend.provider(),
                    &req.bucket,
                    "",
                ));
                unanswered = Some((
                    code,
                    format!(
                        "{message} (the request for these keys failed as a whole; list the \
                         prefix to see which are gone)"
                    ),
                ));
                Vec::new()
            }
        };
        for outcome in outcomes {
            let result = match outcome.result {
                Ok(_) | Err(BackendError::NotFound) => Ok(()),
                Err(error) => Err(backend_error_to_storage(
                    error,
                    backend.provider(),
                    &req.bucket,
                    &outcome.key,
                )),
            };
            results.insert(outcome.key, result);
        }
    }
    let mut deleted = Vec::new();
    let mut errors = Vec::new();
    for key in order {
        match results.remove(&key) {
            Some(Ok(())) => deleted.push(key),
            Some(Err(error)) => errors.push(entry(key, error)),
            None if let Some((code, message)) = &unanswered => errors.push(DeleteObjectsError {
                key,
                code: code.clone(),
                message: message.clone(),
            }),
            None => errors.push(entry(
                key,
                StorageError::ProviderError {
                    provider: backend.provider().to_string(),
                    inner_code: None,
                    message: "the provider did not report this key".into(),
                },
            )),
        }
    }
    Ok(DeleteObjectsResp { deleted, errors })
}

fn entry(key: String, error: StorageError) -> DeleteObjectsError {
    let (code, message) = error_parts(error);
    DeleteObjectsError { key, code, message }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::backend::mock::{MockBackend, MockCall};
    use serde_json::json;
    use std::sync::Arc;

    fn state() -> (AppState, Arc<MockBackend>) {
        let mock = Arc::new(MockBackend::default());
        let backends = HashMap::from([("files".to_string(), mock.clone() as Arc<dyn Backend>)]);
        (AppState::new(backends), mock)
    }

    fn req(v: serde_json::Value) -> DeleteObjectsReq {
        serde_json::from_value(v).unwrap()
    }

    #[tokio::test]
    async fn deletes_each_key_once_and_reports_bad_keys() {
        let (state, mock) = state();
        let resp = handle_delete_objects(
            &state,
            req(json!({"bucket": "files", "keys": ["a", "dir/../x", "b", "a"]})),
        )
        .await
        .unwrap();
        assert_eq!(resp.deleted, vec!["a", "b"]);
        assert_eq!(resp.errors.len(), 1);
        assert_eq!(resp.errors[0].key, "dir/../x");
        assert_eq!(resp.errors[0].code, "INVALID_KEY");
        let deletes: Vec<String> = mock
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter_map(|call| match call {
                MockCall::Delete(d) => Some(d.key.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(deletes, vec!["a", "b"]);
    }

    #[tokio::test]
    async fn a_failed_key_is_listed_with_its_code() {
        let (state, mock) = state();
        mock.responses.lock().unwrap().delete =
            Some(Err(BackendError::AuthFailed("denied".into())));
        let resp = handle_delete_objects(&state, req(json!({"bucket": "files", "keys": ["a"]})))
            .await
            .unwrap();
        assert!(resp.deleted.is_empty());
        assert_eq!(resp.errors[0].code, "PROVIDER_AUTH_FAILED");
        assert_eq!(resp.errors[0].key, "a");
    }

    #[tokio::test]
    async fn more_than_a_thousand_keys_is_refused() {
        let (state, mock) = state();
        let keys: Vec<String> = (0..1001).map(|i| format!("k{i}")).collect();
        let error = handle_delete_objects(&state, req(json!({"bucket": "files", "keys": keys})))
            .await
            .unwrap_err();
        assert!(
            error.contains("CONFIG_ERROR") && error.contains("1000"),
            "{error}"
        );
        assert!(mock.calls.lock().unwrap().is_empty());
        // Keys given twice count once.
        let keys: Vec<String> = (0..2000).map(|i| format!("k{}", i % 1000)).collect();
        let resp = handle_delete_objects(&state, req(json!({"bucket": "files", "keys": keys})))
            .await
            .unwrap();
        assert_eq!(resp.deleted.len(), 1000);
        let empty = handle_delete_objects(&state, req(json!({"bucket": "files", "keys": []})))
            .await
            .unwrap();
        assert!(empty.deleted.is_empty() && empty.errors.is_empty());
    }

    #[tokio::test]
    async fn a_failed_request_still_answers_for_every_key() {
        let (state, mock) = state();
        mock.responses.lock().unwrap().delete_many =
            Some(BackendError::AuthFailed("denied".into()));
        let resp = handle_delete_objects(
            &state,
            req(json!({"bucket": "files", "keys": ["a", "../bad", "b"]})),
        )
        .await
        .unwrap();
        assert!(resp.deleted.is_empty());
        let codes: Vec<(&str, &str)> = resp
            .errors
            .iter()
            .map(|error| (error.key.as_str(), error.code.as_str()))
            .collect();
        assert_eq!(
            codes,
            vec![
                ("a", "PROVIDER_AUTH_FAILED"),
                ("../bad", "INVALID_KEY"),
                ("b", "PROVIDER_AUTH_FAILED")
            ]
        );
        assert!(resp.errors[0].message.contains("as a whole"));
    }
}
