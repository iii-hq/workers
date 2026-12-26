//! The write controls of 0.3.0 (conditional creates, moves, batch deletes,
//! relay uploads) against each backend, through the RPC handlers:
//!
//! - local: always (a temporary directory);
//! - S3: `STORAGE_E2E_S3_ENDPOINT` (an S3-compatible endpoint such as the
//!   e2e MinIO, `http://127.0.0.1:9000`, path-style, `minioadmin` keys
//!   unless `STORAGE_E2E_S3_ACCESS_KEY_ID` / `..._SECRET_ACCESS_KEY` say
//!   otherwise);
//! - GCS: `STORAGE_E2E_GCS_ENDPOINT` (fake-gcs-server, e.g.
//!   `http://127.0.0.1:4443`, anonymous).
//!
//! Each run uses a fresh bucket; nothing outside it is touched.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Arc;
use storage::backend::Backend;
use storage::handlers::{
    AppState, copy_object, delete_objects, get_object, head_object, move_object, multipart,
    presign_url, put_object, upload,
};

const BUCKET: &str = "w";

fn from<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("request")
}

fn state(backend: Arc<dyn Backend>) -> AppState {
    AppState::new(HashMap::from([(BUCKET.to_string(), backend)]))
}

async fn put(state: &AppState, key: &str, body: &[u8], if_none_match: bool) -> Result<(), String> {
    let mut req = json!({"bucket": BUCKET, "key": key, "body_base64": B64.encode(body), "content_type": "text/plain"});
    if if_none_match {
        req["if_none_match"] = json!("*");
    }
    put_object::handle_put(state, from(req)).await.map(|_| ())
}

async fn body(state: &AppState, key: &str) -> Result<Vec<u8>, String> {
    let got = get_object::handle_get(state, from(json!({"bucket": BUCKET, "key": key}))).await?;
    Ok(B64.decode(got.body_base64).unwrap())
}

fn code(error: &str) -> String {
    serde_json::from_str::<Value>(error)
        .ok()
        .and_then(|v| v["code"].as_str().map(str::to_string))
        .unwrap_or_else(|| error.to_string())
}

/// What every backend must do.
async fn common(provider: &str, state: &AppState) {
    let p = provider;
    // W1: putObject.
    put(state, "w1/a.txt", b"first", true).await.unwrap();
    let error = put(state, "w1/a.txt", b"second", true).await.unwrap_err();
    assert_eq!(code(&error), "OBJECT_EXISTS", "{p}: {error}");
    assert!(error.contains("w1/a.txt"), "{p}: {error}");
    assert_eq!(body(state, "w1/a.txt").await.unwrap(), b"first", "{p}");
    put(state, "w1/a.txt", b"replaced", false).await.unwrap();
    assert_eq!(body(state, "w1/a.txt").await.unwrap(), b"replaced", "{p}");

    // W1: copyObject.
    put(state, "w1/src.txt", b"copied", false).await.unwrap();
    let error = copy_object::handle_copy(
        state,
        from(json!({"source_bucket": BUCKET, "source_key": "w1/src.txt", "bucket": BUCKET, "key": "w1/a.txt", "if_none_match": "*"})),
    )
    .await
    .unwrap_err();
    assert_eq!(code(&error), "OBJECT_EXISTS", "{p}: {error}");
    let copied = copy_object::handle_copy(
        state,
        from(json!({"source_bucket": BUCKET, "source_key": "w1/src.txt", "bucket": BUCKET, "key": "w1/copy.txt", "if_none_match": "*"})),
    )
    .await
    .unwrap();
    assert!(
        copied.server_side,
        "{p}: a copy inside one bucket is server-side"
    );
    assert_eq!(body(state, "w1/copy.txt").await.unwrap(), b"copied", "{p}");

    // W3: moveObject.
    put(state, "w3/from.txt", b"moving", false).await.unwrap();
    let error = move_object::handle_move_object(
        state,
        from(json!({"bucket": BUCKET, "source_key": "w3/from.txt", "key": "w1/a.txt", "if_none_match": "*"})),
    )
    .await
    .unwrap_err();
    assert_eq!(code(&error), "OBJECT_EXISTS", "{p}: {error}");
    assert_eq!(body(state, "w3/from.txt").await.unwrap(), b"moving", "{p}");
    let moved = move_object::handle_move_object(
        state,
        from(json!({"bucket": BUCKET, "source_key": "w3/from.txt", "key": "w3/to.txt", "if_none_match": "*"})),
    )
    .await
    .unwrap();
    assert!(moved.server_side && moved.source_deleted, "{p}: {moved:?}");
    // Local and GCS delete atomically. An S3-compatible store does when it
    // honours `If-Match` on DeleteObject (AWS); MinIO ignores it: the source
    // is removed after a HEAD, and the answer says so.
    let check = serde_json::to_value(moved.source_check).unwrap();
    assert!(
        check == "conditional" || (provider == "s3" && check == "head"),
        "{p}: {check}"
    );
    assert_eq!(moved.size, 6, "{p}");
    assert_eq!(body(state, "w3/to.txt").await.unwrap(), b"moving", "{p}");
    let error = body(state, "w3/from.txt").await.unwrap_err();
    assert_eq!(code(&error), "OBJECT_NOT_FOUND", "{p}: {error}");
    let error = move_object::handle_move_object(
        state,
        from(json!({"bucket": BUCKET, "source_key": "w3/missing", "key": "w3/x"})),
    )
    .await
    .unwrap_err();
    assert_eq!(code(&error), "OBJECT_NOT_FOUND", "{p}: {error}");
    assert!(error.contains("w3/missing"), "{p}: {error}");

    // W4: deleteObjects.
    put(state, "w4/1", b"1", false).await.unwrap();
    put(state, "w4/2", b"2", false).await.unwrap();
    let deleted = delete_objects::handle_delete_objects(
        state,
        from(json!({"bucket": BUCKET, "keys": ["w4/1", "w4/missing", "w4/../x", "w4/2"]})),
    )
    .await
    .unwrap();
    assert_eq!(deleted.deleted, vec!["w4/1", "w4/missing", "w4/2"], "{p}");
    assert_eq!(deleted.errors.len(), 1, "{p}");
    assert_eq!(deleted.errors[0].code, "INVALID_KEY", "{p}");
    for key in ["w4/1", "w4/2"] {
        assert_eq!(
            code(&body(state, key).await.unwrap_err()),
            "OBJECT_NOT_FOUND",
            "{p}"
        );
    }

    // W2: a relay upload over several chunks (and, on S3, several parts).
    let size = 2 * upload::CHUNK_BYTES as usize + 1024 * 1024 + 5;
    let data: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
    let digest = B64.encode(Sha256::digest(&data));
    let started = upload::upload_start(
        state,
        from(json!({"bucket": BUCKET, "key": "w2/big.bin", "content_type": "application/octet-stream", "size": size, "if_none_match": "*"})),
    )
    .await
    .unwrap();
    assert_eq!(started.chunk_bytes, upload::CHUNK_BYTES, "{p}");
    let mut offset = 0;
    for chunk in data.chunks(upload::CHUNK_BYTES as usize) {
        let sent = upload::upload_chunk(
            state,
            from(json!({"upload_id": started.upload_id, "offset": offset, "body_base64": B64.encode(chunk)})),
        )
        .await
        .unwrap();
        offset += chunk.len();
        assert_eq!(sent.received, offset as u64, "{p}");
        if offset < size {
            let error = head_object::handle_head(
                state,
                from(json!({"bucket": BUCKET, "key": "w2/big.bin"})),
            )
            .await
            .unwrap_err();
            assert_eq!(
                code(&error),
                "OBJECT_NOT_FOUND",
                "{p}: visible before the finish"
            );
        }
    }
    let done = upload::upload_finish(
        state,
        from(json!({"upload_id": started.upload_id, "sha256": digest})),
    )
    .await
    .unwrap();
    assert_eq!(done.size, size as u64, "{p}");
    let head =
        head_object::handle_head(state, from(json!({"bucket": BUCKET, "key": "w2/big.bin"})))
            .await
            .unwrap();
    assert_eq!(head.size, size as u64, "{p}");
    assert_eq!(head.content_type, "application/octet-stream", "{p}");
    let tail = get_object::handle_get(
        state,
        from(json!({"bucket": BUCKET, "key": "w2/big.bin", "offset": size - 1000, "length": 1000})),
    )
    .await
    .unwrap();
    assert_eq!(
        B64.decode(tail.body_base64).unwrap(),
        data[size - 1000..],
        "{p}"
    );

    // Taken at the start; taken between the start and the finish.
    let error = upload::upload_start(
        state,
        from(json!({"bucket": BUCKET, "key": "w2/big.bin", "size": 1, "if_none_match": "*"})),
    )
    .await
    .unwrap_err();
    assert_eq!(code(&error), "OBJECT_EXISTS", "{p}: {error}");
    let raced = upload::upload_start(
        state,
        from(json!({"bucket": BUCKET, "key": "w2/raced.txt", "size": 3, "if_none_match": "*"})),
    )
    .await
    .unwrap();
    upload::upload_chunk(
        state,
        from(json!({"upload_id": raced.upload_id, "offset": 0, "body_base64": B64.encode(b"new")})),
    )
    .await
    .unwrap();
    put(state, "w2/raced.txt", b"won", false).await.unwrap();
    let error = upload::upload_finish(state, from(json!({"upload_id": raced.upload_id})))
        .await
        .unwrap_err();
    assert_eq!(code(&error), "OBJECT_EXISTS", "{p}: {error}");
    assert_eq!(body(state, "w2/raced.txt").await.unwrap(), b"won", "{p}");

    // A wrong checksum commits nothing; an abort leaves nothing.
    let bad = upload::upload_start(
        state,
        from(json!({"bucket": BUCKET, "key": "w2/bad.txt", "size": 3})),
    )
    .await
    .unwrap();
    upload::upload_chunk(
        state,
        from(json!({"upload_id": bad.upload_id, "offset": 0, "body_base64": B64.encode(b"abc")})),
    )
    .await
    .unwrap();
    let error = upload::upload_finish(
        state,
        from(json!({"upload_id": bad.upload_id, "sha256": B64.encode(Sha256::digest(b"xyz"))})),
    )
    .await
    .unwrap_err();
    assert_eq!(code(&error), "CHECKSUM_MISMATCH", "{p}: {error}");
    assert_eq!(
        code(&body(state, "w2/bad.txt").await.unwrap_err()),
        "OBJECT_NOT_FOUND",
        "{p}"
    );
    let aborted = upload::upload_start(
        state,
        from(json!({"bucket": BUCKET, "key": "w2/aborted.txt", "size": upload::CHUNK_BYTES + 1})),
    )
    .await
    .unwrap();
    upload::upload_chunk(
        state,
        from(json!({"upload_id": aborted.upload_id, "offset": 0, "body_base64": B64.encode(vec![1_u8; upload::CHUNK_BYTES as usize])})),
    )
    .await
    .unwrap();
    assert!(
        upload::upload_abort(state, from(json!({"upload_id": aborted.upload_id})))
            .await
            .unwrap()
            .aborted,
        "{p}"
    );
    assert_eq!(
        code(&body(state, "w2/aborted.txt").await.unwrap_err()),
        "OBJECT_NOT_FOUND",
        "{p}"
    );
}

/// The provider's own precondition, without the worker's early check: a
/// relay upload (and, with `copies`, a copy and a move) onto a key that is
/// taken by the time it commits. fake-gcs-server ignores generation
/// preconditions on copies and resumable uploads, so GCS skips those.
async fn atomic(provider: &str, state: &AppState, backend: &dyn Backend, copies: bool) {
    let p = provider;
    put(state, "atomic/src", b"src", false).await.unwrap();
    put(state, "atomic/taken", b"taken", false).await.unwrap();
    if copies {
        copy_and_move_refused(p, state, backend).await;
    }
    relay_refused(p, state).await;
}

async fn copy_and_move_refused(p: &str, state: &AppState, backend: &dyn Backend) {
    use storage::backend::{BackendError, CopyReq, MoveReq};
    let copied = backend
        .copy_from(
            backend,
            &CopyReq {
                source_key: "atomic/src".into(),
                key: "atomic/taken".into(),
                if_none_match: true,
                ..Default::default()
            },
        )
        .await;
    assert!(
        matches!(copied, Err(BackendError::AlreadyExists)),
        "{p}: {copied:?}"
    );
    let moved = backend
        .move_object(&MoveReq {
            source_key: "atomic/src".into(),
            key: "atomic/taken".into(),
            if_none_match: true,
        })
        .await;
    assert!(
        matches!(moved, Err(BackendError::AlreadyExists)),
        "{p}: {moved:?}"
    );
    assert_eq!(body(state, "atomic/taken").await.unwrap(), b"taken", "{p}");
    assert_eq!(body(state, "atomic/src").await.unwrap(), b"src", "{p}");
}

async fn relay_refused(p: &str, state: &AppState) {
    let size = upload::CHUNK_BYTES as usize + 10;
    let raced = upload::upload_start(
        state,
        from(json!({"bucket": BUCKET, "key": "atomic/relay", "size": size, "if_none_match": "*"})),
    )
    .await
    .unwrap();
    let data = vec![3_u8; size];
    let (first, rest) = data.split_at(upload::CHUNK_BYTES as usize);
    upload::upload_chunk(
        state,
        from(json!({"upload_id": raced.upload_id, "offset": 0, "body_base64": B64.encode(first)})),
    )
    .await
    .unwrap();
    put(state, "atomic/relay", b"won", false).await.unwrap();
    upload::upload_chunk(
        state,
        from(json!({"upload_id": raced.upload_id, "offset": first.len(), "body_base64": B64.encode(rest)})),
    )
    .await
    .unwrap();
    let error = upload::upload_finish(state, from(json!({"upload_id": raced.upload_id})))
        .await
        .unwrap_err();
    assert_eq!(code(&error), "OBJECT_EXISTS", "{p}: {error}");
    assert_eq!(body(state, "atomic/relay").await.unwrap(), b"won", "{p}");
}

/// S3 only: create-only presigned PUTs and multipart completion.
async fn s3_extras(state: &AppState) {
    // A relay part is at most 64 MiB: an object past 10,000 of them is
    // refused at the start, before anything is opened on the provider.
    let error = upload::upload_start(
        state,
        from(json!({"bucket": BUCKET, "key": "w2/huge.bin", "size": 10_000_u64 * 64 * 1024 * 1024 + 1})),
    )
    .await
    .unwrap_err();
    assert_eq!(code(&error), "OBJECT_TOO_LARGE", "{error}");
    assert_eq!(state.uploads.open_count(), 0);

    let signed = presign_url::handle_presign_url(
        state,
        from(json!({"bucket": BUCKET, "key": "w1/signed.txt", "method": "PUT", "content_type": "text/plain", "if_none_match": "*"})),
    )
    .await
    .unwrap();
    assert_eq!(
        signed.headers.get("If-None-Match").map(String::as_str),
        Some("*")
    );
    assert_eq!(
        signed.headers.get("Content-Type").map(String::as_str),
        Some("text/plain")
    );
    let client = reqwest::Client::new();
    let send = |body: &'static str| {
        let mut request = client.put(&signed.url).body(body);
        for (name, value) in &signed.headers {
            request = request.header(name, value);
        }
        request.send()
    };
    assert!(send("first").await.unwrap().status().is_success());
    assert_eq!(send("second").await.unwrap().status().as_u16(), 412);
    assert_eq!(body(state, "w1/signed.txt").await.unwrap(), b"first");
    // Without the header the signature does not match: the client must
    // send what the answer lists.
    let bare = client
        .put(&signed.url)
        .header("Content-Type", "text/plain")
        .body("third")
        .send()
        .await
        .unwrap();
    assert!(!bare.status().is_success());

    // completeMultipartUpload onto a taken key.
    let part = vec![9_u8; 1024];
    let checksum = B64.encode(Sha256::digest(&part));
    let complete = |if_none_match: bool| {
        let part = part.clone();
        let checksum = checksum.clone();
        let client = client.clone();
        async move {
            let created = multipart::create(
                state,
                from(json!({"bucket": BUCKET, "key": "w1/a.txt", "content_type": "text/plain", "metadata": {}})),
            )
            .await
            .unwrap();
            let signed = multipart::presign(
                state,
                from(json!({"bucket": BUCKET, "key": "w1/a.txt", "upload_id": created.upload_id, "part_number": 1, "size": part.len(), "checksum_sha256": checksum, "expires_in_seconds": 60})),
            )
            .await
            .unwrap();
            let mut request = client.put(&signed.url).body(part.clone());
            for (name, value) in &signed.headers {
                request = request.header(name, value);
            }
            let sent = request.send().await.unwrap();
            assert!(sent.status().is_success(), "{}", sent.status());
            let etag = sent.headers()["etag"].to_str().unwrap().to_string();
            let mut req = json!({"bucket": BUCKET, "key": "w1/a.txt", "upload_id": created.upload_id,
                "parts": [{"part_number": 1, "size": part.len(), "etag": etag, "checksum_sha256": checksum}]});
            if if_none_match {
                req["if_none_match"] = json!("*");
            }
            let result = multipart::complete(state, from(req)).await;
            let _ = multipart::abort(
                state,
                from(json!({"bucket": BUCKET, "key": "w1/a.txt", "upload_id": created.upload_id})),
            )
            .await;
            result
        }
    };
    let error = complete(true).await.unwrap_err();
    assert_eq!(code(&error), "OBJECT_EXISTS", "{error}");
    let error = complete(false).await.unwrap_err();
    assert!(
        error.contains("PreconditionFailed"),
        "unchanged without the field: {error}"
    );
}

#[tokio::test]
async fn write_controls_on_local() {
    struct Ack;
    #[async_trait::async_trait]
    impl storage::events::dispatcher::EventDispatcher for Ack {
        async fn dispatch_created(
            &self,
            _: storage::events::normalize::ObjectEventNormalized,
        ) -> bool {
            true
        }
        async fn dispatch_deleted(
            &self,
            _: storage::events::normalize::ObjectEventNormalized,
        ) -> bool {
            true
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let config = storage::config::LocalProviderConfig {
        data_dir: temp.path().to_string_lossy().to_string(),
        http: None,
    };
    let prepared = storage::backend::local::prepare(Some(&config), Arc::new(Ack))
        .await
        .unwrap();
    let backend =
        storage::backend::local::build(&prepared.context, BUCKET.into(), BUCKET.into()).unwrap();
    let state = state(backend.clone());
    common("local", &state).await;
    atomic("local", &state, backend.as_ref(), true).await;
    let mut leftovers = Vec::new();
    let mut stack = vec![temp.path().to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            if entry.path().is_dir() {
                stack.push(entry.path());
            } else if entry.path().to_string_lossy().ends_with(".upload") {
                leftovers.push(entry.path());
            }
        }
    }
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[tokio::test]
async fn write_controls_on_s3() {
    let Ok(endpoint) = std::env::var("STORAGE_E2E_S3_ENDPOINT") else {
        eprintln!("e2e:writes — skip s3: STORAGE_E2E_S3_ENDPOINT not set");
        return;
    };
    let key = |name: &str| std::env::var(name).unwrap_or_else(|_| "minioadmin".into());
    let bucket = format!(
        "w-e2e-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
    );
    let backend = storage::backend::s3::S3Backend::from_opts(
        storage::backend::s3::S3BackendOpts {
            region: "us-east-1",
            credentials: Some(storage::backend::s3::S3StaticCreds {
                access_key_id: key("STORAGE_E2E_S3_ACCESS_KEY_ID"),
                secret_access_key: key("STORAGE_E2E_S3_SECRET_ACCESS_KEY"),
                session_token: None,
            }),
            endpoint_url: Some(endpoint),
            force_path_style: true,
            provider_tag: "s3",
            fast_fail: false,
        },
        bucket,
    )
    .await
    .unwrap();
    backend.ensure_bucket().await.unwrap();
    let backend: Arc<dyn Backend> = Arc::new(backend);
    let state = state(backend.clone());
    common("s3", &state).await;
    atomic("s3", &state, backend.as_ref(), true).await;
    s3_extras(&state).await;
    racing_copies(&state).await;
    // What the provider holds under the worker's prefix, not the listing
    // (which never shows it).
    let probes = backend
        .list(storage::backend::ListReq {
            prefix: ".iii-storage/".into(),
            delimiter: None,
            cursor: None,
            limit: 100,
        })
        .await
        .unwrap();
    assert!(
        probes.objects.is_empty(),
        "the If-Match probe cleans up: {:?}",
        probes.objects.iter().map(|o| &o.key).collect::<Vec<_>>()
    );
}

/// On a versioned bucket a move leaves the replaced source recoverable and
/// the If-Match probe leaves no version or delete marker behind.
#[tokio::test]
async fn s3_versioned_bucket_moves() {
    use aws_sdk_s3::types::{BucketVersioningStatus, VersioningConfiguration};
    let Ok(endpoint) = std::env::var("STORAGE_E2E_S3_ENDPOINT") else {
        eprintln!("e2e:writes — skip s3 versioned: STORAGE_E2E_S3_ENDPOINT not set");
        return;
    };
    let key = |name: &str| std::env::var(name).unwrap_or_else(|_| "minioadmin".into());
    let backend = storage::backend::s3::S3Backend::from_opts(
        storage::backend::s3::S3BackendOpts {
            region: "us-east-1",
            credentials: Some(storage::backend::s3::S3StaticCreds {
                access_key_id: key("STORAGE_E2E_S3_ACCESS_KEY_ID"),
                secret_access_key: key("STORAGE_E2E_S3_SECRET_ACCESS_KEY"),
                session_token: None,
            }),
            endpoint_url: Some(endpoint),
            force_path_style: true,
            provider_tag: "s3",
            fast_fail: false,
        },
        format!(
            "w-e2e-versions-{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ),
    )
    .await
    .unwrap();
    backend.ensure_bucket().await.unwrap();
    let (client, bucket) = backend.sdk();
    let (client, bucket) = (client.clone(), bucket.to_string());
    client
        .put_bucket_versioning()
        .bucket(&bucket)
        .versioning_configuration(
            VersioningConfiguration::builder()
                .status(BucketVersioningStatus::Enabled)
                .build(),
        )
        .send()
        .await
        .expect("versioning on the e2e MinIO");
    let state = state(Arc::new(backend));
    put(&state, "v/from.txt", b"one", false).await.unwrap();
    let moved = move_object::handle_move_object(
        &state,
        from(json!({"bucket": BUCKET, "source_key": "v/from.txt", "key": "v/to.txt"})),
    )
    .await
    .unwrap();
    assert!(moved.source_deleted);
    assert_eq!(body(&state, "v/to.txt").await.unwrap(), b"one");
    let versions = client
        .list_object_versions()
        .bucket(&bucket)
        .send()
        .await
        .unwrap();
    let under = |prefix: &str| {
        versions
            .versions()
            .iter()
            .filter_map(|v| v.key())
            .chain(versions.delete_markers().iter().filter_map(|m| m.key()))
            .filter(|key| key.starts_with(prefix))
            .count()
    };
    assert_eq!(
        under(".iii-storage/"),
        0,
        "the probe left versions: {versions:?}"
    );
    // A plain delete: the source is a delete marker over its version.
    assert_eq!(under("v/from.txt"), 2, "{versions:?}");
}

/// Conditional copies and moves racing for one key: exactly one wins, the
/// others answer OBJECT_EXISTS, and the winner's bytes are never replaced
/// (the e2e MinIO ignores `If-None-Match` on CopyObject; the multipart
/// copy's completion is where the condition holds).
async fn racing_copies(state: &AppState) {
    for round in 0..4 {
        let target = format!("race/{round}/target");
        let sources: Vec<String> = (0..6).map(|i| format!("race/{round}/src-{i}")).collect();
        for (i, source) in sources.iter().enumerate() {
            put(state, source, format!("source {i}").as_bytes(), false)
                .await
                .unwrap();
        }
        let moves = round % 2 == 1;
        let target = target.as_str();
        let attempts = sources.iter().map(|source| async move {
            let request = json!({
                "bucket": BUCKET, "source_bucket": BUCKET,
                "source_key": source, "key": target, "if_none_match": "*",
            });
            if moves {
                let mut request = request;
                request.as_object_mut().unwrap().remove("source_bucket");
                move_object::handle_move_object(state, from(request))
                    .await
                    .map(|_| ())
            } else {
                copy_object::handle_copy(state, from(request))
                    .await
                    .map(|_| ())
            }
        });
        let results = futures_util::future::join_all(attempts).await;
        let winners: Vec<usize> = (0..results.len()).filter(|i| results[*i].is_ok()).collect();
        assert_eq!(winners.len(), 1, "round {round}: {results:?}");
        for result in results.iter().filter(|r| r.is_err()) {
            assert_eq!(
                code(result.as_ref().unwrap_err()),
                "OBJECT_EXISTS",
                "round {round}"
            );
        }
        let winner = winners[0];
        assert_eq!(
            body(state, target).await.unwrap(),
            format!("source {winner}").as_bytes(),
            "round {round}: the winner's bytes"
        );
        for (i, source) in sources.iter().enumerate() {
            let kept = body(state, source).await;
            if moves && i == winner {
                assert_eq!(
                    code(&kept.unwrap_err()),
                    "OBJECT_NOT_FOUND",
                    "round {round}"
                );
            } else {
                assert!(
                    kept.is_ok(),
                    "round {round}: a refused move keeps its source"
                );
            }
        }
    }
}

/// A create-only copy in several parts (5 MiB here, 1 GiB in production)
/// keeps the bytes in order and the source's headers.
#[tokio::test]
async fn s3_multipart_copy_in_parts() {
    let Ok(endpoint) = std::env::var("STORAGE_E2E_S3_ENDPOINT") else {
        eprintln!("e2e:writes — skip s3 multipart copy: STORAGE_E2E_S3_ENDPOINT not set");
        return;
    };
    let key = |name: &str| std::env::var(name).unwrap_or_else(|_| "minioadmin".into());
    let backend = storage::backend::s3::S3Backend::from_opts(
        storage::backend::s3::S3BackendOpts {
            region: "us-east-1",
            credentials: Some(storage::backend::s3::S3StaticCreds {
                access_key_id: key("STORAGE_E2E_S3_ACCESS_KEY_ID"),
                secret_access_key: key("STORAGE_E2E_S3_SECRET_ACCESS_KEY"),
                session_token: None,
            }),
            endpoint_url: Some(endpoint),
            force_path_style: true,
            provider_tag: "s3",
            fast_fail: false,
        },
        format!(
            "w-e2e-parts-{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ),
    )
    .await
    .unwrap()
    .with_copy_part_size(5 * 1024 * 1024);
    backend.ensure_bucket().await.unwrap();
    let state = state(Arc::new(backend));
    let size = 12 * 1024 * 1024 + 7;
    let data: Vec<u8> = (0..size).map(|i| (i % 253) as u8).collect();
    let started = upload::upload_start(
        &state,
        from(json!({"bucket": BUCKET, "key": "parts/src.bin", "content_type": "application/x-test", "size": size})),
    )
    .await
    .unwrap();
    let mut offset = 0;
    for chunk in data.chunks(upload::CHUNK_BYTES as usize) {
        upload::upload_chunk(
            &state,
            from(json!({"upload_id": started.upload_id, "offset": offset, "body_base64": B64.encode(chunk)})),
        )
        .await
        .unwrap();
        offset += chunk.len();
    }
    upload::upload_finish(&state, from(json!({"upload_id": started.upload_id})))
        .await
        .unwrap();
    for (function, request) in [
        (
            "copy",
            json!({"source_bucket": BUCKET, "source_key": "parts/src.bin", "bucket": BUCKET, "key": "parts/copy.bin", "if_none_match": "*"}),
        ),
        (
            "move",
            json!({"bucket": BUCKET, "source_key": "parts/copy.bin", "key": "parts/moved.bin", "if_none_match": "*"}),
        ),
    ] {
        if function == "copy" {
            copy_object::handle_copy(&state, from(request))
                .await
                .unwrap();
        } else {
            let moved = move_object::handle_move_object(&state, from(request))
                .await
                .unwrap();
            assert!(moved.source_deleted);
        }
    }
    let head = head_object::handle_head(
        &state,
        from(json!({"bucket": BUCKET, "key": "parts/moved.bin"})),
    )
    .await
    .unwrap();
    assert_eq!(head.size, size as u64);
    assert_eq!(head.content_type, "application/x-test");
    assert!(head.etag.ends_with("-3\""), "three parts: {}", head.etag);
    for at in [0, 5 * 1024 * 1024 - 3, 10 * 1024 * 1024 - 3, size - 100] {
        let got = get_object::handle_get(
            &state,
            from(json!({"bucket": BUCKET, "key": "parts/moved.bin", "offset": at, "length": 100})),
        )
        .await
        .unwrap();
        assert_eq!(
            B64.decode(got.body_base64).unwrap(),
            data[at..(at + 100).min(size)],
            "at {at}"
        );
    }
}

#[tokio::test]
async fn write_controls_on_gcs() {
    let Ok(endpoint) = std::env::var("STORAGE_E2E_GCS_ENDPOINT") else {
        eprintln!("e2e:writes — skip gcs: STORAGE_E2E_GCS_ENDPOINT not set");
        return;
    };
    let bucket = format!(
        "w-e2e-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
    );
    let created = reqwest::Client::new()
        .post(format!("{endpoint}/storage/v1/b?project=e2e"))
        .json(&json!({"name": bucket}))
        .send()
        .await
        .unwrap();
    assert!(created.status().is_success(), "{}", created.status());
    let backend = storage::backend::gcs::GcsBackend::anonymous(&endpoint, bucket);
    common("gcs", &state(Arc::new(backend))).await;
}
