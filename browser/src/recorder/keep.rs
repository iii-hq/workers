//! Put a recording in Storage. The bytes go through the storage worker in
//! chunks read from the disk one at a time (`storage::uploadStart`,
//! `uploadChunk`, `uploadFinish`), not to an address it signs: that way
//! works with every provider, also the ones without a signed POST and the
//! ones this machine cannot reach, and nothing shows at the key until the
//! whole video is there.

use std::io::Read;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures::future::BoxFuture;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::library::{KeptCopy, Library, RecordingInfo};
use crate::session::now_ms;

/// The folder of a bucket recordings go to when the caller names none.
const FOLDER: &str = "recordings";
/// Half of what the storage worker takes at once: a bus message of 5 MB.
const CHUNK_BYTES: u64 = 4 * 1024 * 1024;
const CALL_TIMEOUT_MS: u64 = 60_000;

/// The storage worker, or what stands for it in the tests.
pub trait Storage: Send + Sync {
    fn call<'a>(&'a self, function: &'a str, input: Value) -> BoxFuture<'a, Result<Value, Error>>;
}

impl Storage for IIIClient {
    fn call<'a>(&'a self, function: &'a str, input: Value) -> BoxFuture<'a, Result<Value, Error>> {
        Box::pin(async move {
            IIIClient::call(
                self,
                CallRequest {
                    function_id: function.to_string(),
                    payload: input,
                    action: None,
                    timeout_ms: Some(CALL_TIMEOUT_MS),
                },
            )
            .await
        })
    }
}

/// Copy recording `id` into `bucket` (the only one that takes writes when
/// None) under `folder`, and remember where it went. The recording stays in
/// the worker.
pub async fn keep(
    storage: &dyn Storage,
    library: &Library,
    id: &str,
    bucket: Option<&str>,
    folder: Option<&str>,
) -> Result<RecordingInfo, String> {
    let (info, mut file) = library.open_video(id)?;
    let key = key_of(&info, folder)?;
    let bucket = match bucket.map(str::trim).filter(|bucket| !bucket.is_empty()) {
        Some(bucket) => bucket.to_string(),
        None => the_bucket(&ask(storage, id, "storage::listBuckets", json!({})).await?)?,
    };
    let started = ask(
        storage,
        id,
        "storage::uploadStart",
        json!({
            "bucket": bucket,
            "key": key,
            "content_type": info.format.mime(),
            "size": info.size_bytes,
        }),
    )
    .await?;
    let upload = started["upload_id"]
        .as_str()
        .ok_or("the storage worker opened no upload")?
        .to_string();
    let most = started["chunk_bytes"].as_u64().unwrap_or(CHUNK_BYTES);
    let sent = send(
        storage,
        id,
        &upload,
        &mut file,
        info.size_bytes,
        most.clamp(1, CHUNK_BYTES),
    )
    .await;
    let finished = match sent {
        Ok(finished) => finished,
        Err(error) => {
            let abort = json!({ "upload_id": upload });
            let _ = storage.call("storage::uploadAbort", abort).await;
            return Err(error);
        }
    };
    let kept = KeptCopy {
        bucket,
        key,
        uri: finished["uri"].as_str().map(str::to_string),
        kept_ms: now_ms(),
    };
    library.kept(id, kept).await
}

/// Send the whole file and commit it.
async fn send(
    storage: &dyn Storage,
    id: &str,
    upload: &str,
    file: &mut std::fs::File,
    size: u64,
    chunk_bytes: u64,
) -> Result<Value, String> {
    let mut hash = Sha256::new();
    let mut offset = 0;
    while offset < size {
        let mut chunk = Vec::new();
        file.by_ref()
            .take(chunk_bytes.min(size - offset))
            .read_to_end(&mut chunk)
            .map_err(|e| format!("cannot read the recording: {e}"))?;
        if chunk.is_empty() {
            return Err("the recording got shorter while it was being sent".to_string());
        }
        hash.update(&chunk);
        let input = json!({
            "upload_id": upload,
            "offset": offset,
            "body_base64": STANDARD.encode(&chunk),
        });
        ask(storage, id, "storage::uploadChunk", input).await?;
        offset += chunk.len() as u64;
    }
    let input = json!({
        "upload_id": upload,
        "sha256": STANDARD.encode(hash.finalize()),
    });
    ask(storage, id, "storage::uploadFinish", input).await
}

async fn ask(
    storage: &dyn Storage,
    id: &str,
    function: &str,
    input: Value,
) -> Result<Value, String> {
    storage.call(function, input).await.map_err(|error| {
        if !is_missing(&error) {
            return format!("Storage refused the recording: {error}");
        }
        let absent = function == "storage::listBuckets" || function == "storage::uploadStart";
        if absent {
            format!(
                "there is no storage worker on this engine that can take it: add the `storage` \
                 worker (0.3.0 or later) with a bucket, then keep the recording again. {id} is \
                 still in the browser worker"
            )
        } else {
            format!("the storage worker left while it was taking the recording; {id} is still in the browser worker")
        }
    })
}

fn is_missing(error: &Error) -> bool {
    matches!(error, Error::Remote { code, .. } if code.eq_ignore_ascii_case("function_not_found"))
}

/// The bucket of a caller who named none: the only one that takes writes.
fn the_bucket(listed: &Value) -> Result<String, String> {
    let names: Vec<&str> = listed["buckets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|bucket| bucket["read_only"] != true && bucket.get("error").is_none())
        .filter_map(|bucket| bucket["name"].as_str())
        .collect();
    match names[..] {
        [name] => Ok(name.to_string()),
        [] => Err("Storage has no bucket that takes files; add one to the storage worker".into()),
        _ => Err(format!(
            "Storage has several buckets ({}); say which one in `bucket`",
            names.join(", ")
        )),
    }
}

/// `<folder>/<file name>`.
fn key_of(info: &RecordingInfo, folder: Option<&str>) -> Result<String, String> {
    let folder = folder.unwrap_or(FOLDER).trim().trim_matches('/');
    let name = format!("{}.{}", info.recording_id, info.format.as_str());
    if folder.is_empty() {
        return Ok(name);
    }
    if folder
        .split('/')
        .any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(format!("'{folder}' is not a folder of a bucket"));
    }
    Ok(format!("{folder}/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caller_who_names_no_bucket_gets_the_only_one() {
        let bucket = |name: &str| json!({ "name": name, "read_only": false });
        let listed = |buckets: Vec<Value>| json!({ "buckets": buckets, "count": buckets.len() });
        assert_eq!(
            the_bucket(&listed(vec![bucket("studio")])),
            Ok("studio".into())
        );
        let usable = listed(vec![
            json!({ "name": "archive", "read_only": true }),
            json!({ "name": "broken", "read_only": false, "error": "no credentials" }),
            bucket("studio"),
        ]);
        assert_eq!(the_bucket(&usable), Ok("studio".into()));
        let several = the_bucket(&listed(vec![bucket("studio"), bucket("client")])).unwrap_err();
        assert!(several.contains("studio, client"), "{several}");
        assert!(
            the_bucket(&listed(Vec::new()))
                .unwrap_err()
                .contains("no bucket")
        );
    }
}
