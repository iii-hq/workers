//! End-to-end test (docs/sops/binary-worker.md §9 pattern A): spawn the `iii` engine
//! and the `storage` worker as subprocesses, drive the worker through
//! `iii-sdk` as a client, then tear both down. **Self-skips** when neither
//! `III_ENGINE_BIN` nor an `iii` binary on `PATH` is available.
//!
//! What we exercise: a `storage::putObject` round-trip against the native
//! local backend (no cloud credentials or sidecar needed), a `getObject` to
//! confirm the bytes round-trip, an observer of
//! `storage::on-object-created` for the bucket receiving the next write, the
//! credential functions refusing observers, and removing the bucket rejecting
//! its observer. Then a `provider: worker` bucket: unavailable until its
//! provider worker registers, then served by it.

#[path = "support/memory_provider.rs"]
#[allow(dead_code)]
mod memory_provider;

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use iii_sdk::{CallRequest, InitOptions, ObserverState, RegisterFunction, Source, register_worker};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

struct Harness {
    iii: Child,
    worker: Child,
    url: String,
    _directory: tempfile::TempDir,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = self.worker.kill();
        let _ = self.worker.wait();
        let _ = self.iii.kill();
        let _ = self.iii.wait();
    }
}

async fn boot() -> Option<Harness> {
    let iii_bin = std::env::var_os("III_ENGINE_BIN")
        .map(PathBuf::from)
        .or_else(|| which::which("iii").ok())?;
    let port = TcpListener::bind("127.0.0.1:0")
        .ok()?
        .local_addr()
        .ok()?
        .port();
    let directory = tempfile::tempdir().ok()?;
    let engine_config_path = directory.path().join("engine.yaml");
    std::fs::write(
        &engine_config_path,
        format!("workers:\n  - name: iii-worker-manager\n    config:\n      port: {port}\n"),
    )
    .ok()?;
    let url = format!("ws://127.0.0.1:{port}");

    let mut iii = Command::new(&iii_bin)
        .arg("--no-update-check")
        .arg("--config")
        .arg(&engine_config_path)
        .current_dir(directory.path())
        // Engine and worker write `iii ps` markers under $HOME/.iii/run.
        .env("HOME", directory.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    sleep(Duration::from_millis(800)).await;

    let worker_bin = env!("CARGO_BIN_EXE_storage");
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let config_path = format!("{manifest_dir}/config.yaml");

    // If the worker fails to spawn, kill the engine before returning so we
    // don't leak the iii subprocess into the next test (or out of the
    // process entirely). Without this, a transient spawn failure could
    // leave a stray engine bound to the test port.
    let worker = match Command::new(worker_bin)
        .args(["--url", &url, "--config", &config_path])
        .env("HOME", directory.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(w) => w,
        Err(_) => {
            let _ = iii.kill();
            let _ = iii.wait();
            return None;
        }
    };

    Some(Harness {
        iii,
        worker,
        url,
        _directory: directory,
    })
}

/// Poll `storage::putObject` until the worker has registered, or give up.
/// Returns the last response value (or panics with the last error). The worker
/// initializes its local data directory before registering functions, so
/// there can still be a short readiness window.
async fn put_when_ready(
    client: &iii_sdk::IIIClient,
    payload: serde_json::Value,
) -> serde_json::Value {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let mut last_err: Option<String> = None;
    while std::time::Instant::now() < deadline {
        match timeout(
            Duration::from_secs(5),
            client.call(CallRequest {
                function_id: "storage::putObject".into(),
                payload: payload.clone(),
                action: None,
                timeout_ms: Some(4_000),
            }),
        )
        .await
        {
            Ok(Ok(v)) => return v,
            Ok(Err(e)) => {
                let msg = format!("{e:?}");
                if !msg.contains("function_not_found") && !msg.contains("not found") {
                    panic!("putObject failed: {msg}");
                }
                last_err = Some(msg);
            }
            Err(_) => last_err = Some("call timed out".into()),
        }
        sleep(Duration::from_millis(500)).await;
    }
    panic!(
        "worker never registered storage::putObject within 30s; last error: {}",
        last_err.unwrap_or_else(|| "<none>".into())
    );
}

#[tokio::test]
async fn put_then_get_round_trips_via_native_local_storage() {
    let Some(harness) = boot().await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };

    let client = register_worker(&harness.url, InitOptions::default());
    sleep(Duration::from_millis(500)).await;

    let body = b"hello from integration.rs";
    let body_b64 = B64.encode(body);

    let put = put_when_ready(
        &client,
        json!({
            "bucket": "scratch",
            "key": "integration/hello.txt",
            "body": body_b64,
            "content_type": "text/plain"
        }),
    )
    .await;

    assert!(put.is_object(), "putObject should return an object");

    let get: serde_json::Value = timeout(
        Duration::from_secs(10),
        client.call(CallRequest {
            function_id: "storage::getObject".into(),
            payload: json!({
                "bucket": "scratch",
                "key": "integration/hello.txt"
            }),
            action: None,
            timeout_ms: Some(8_000),
        }),
    )
    .await
    .expect("getObject timed out")
    .expect("getObject failed");

    let got_b64 = get["body_base64"]
        .as_str()
        .expect("getObject response should have base64 `body_base64`");
    let got = B64.decode(got_b64).expect("response body is valid base64");
    assert_eq!(got, body, "round-tripped body must match");

    // Every answer names the object as iii://storage/<bucket>/<key>.
    let uri = "iii://storage/scratch/integration/hello.txt";
    assert_eq!(put["uri"], uri);
    assert_eq!(get["uri"], uri);
    let listed: serde_json::Value = timeout(
        Duration::from_secs(10),
        client.call(CallRequest {
            function_id: "storage::listObjects".into(),
            payload: json!({"bucket": "scratch", "prefix": "integration/hello"}),
            action: None,
            timeout_ms: Some(8_000),
        }),
    )
    .await
    .expect("listObjects timed out")
    .expect("listObjects failed");
    assert_eq!(listed["objects"][0]["key"], "integration/hello.txt");
    assert_eq!(listed["objects"][0]["uri"], uri);

    // storage::copyObject: two local buckets copy server-side.
    let copy: serde_json::Value = timeout(
        Duration::from_secs(10),
        client.call(CallRequest {
            function_id: "storage::copyObject".into(),
            payload: json!({
                "source_bucket": "scratch",
                "source_key": "integration/hello.txt",
                "bucket": "scratch",
                "key": "integration/copy/hello.txt",
                "cache_control": "public, max-age=31536000, immutable"
            }),
            action: None,
            timeout_ms: Some(8_000),
        }),
    )
    .await
    .expect("copyObject timed out")
    .expect("copyObject failed");
    assert_eq!(copy["size"], body.len() as u64);
    assert_eq!(copy["server_side"], true);
    let copied: serde_json::Value = timeout(
        Duration::from_secs(10),
        client.call(CallRequest {
            function_id: "storage::getObject".into(),
            payload: json!({ "bucket": "scratch", "key": "integration/copy/hello.txt" }),
            action: None,
            timeout_ms: Some(8_000),
        }),
    )
    .await
    .expect("getObject of the copy timed out")
    .expect("getObject of the copy failed");
    assert_eq!(copied["content_type"], "text/plain");
    assert_eq!(
        B64.decode(copied["body_base64"].as_str().unwrap()).unwrap(),
        body,
        "the copy has the source's bytes"
    );

    // The local backend calls storage::on-object-created once per write; an
    // observer of the bucket receives the event, and its null result acks it.
    let (tx, mut created) = tokio::sync::mpsc::unbounded_channel::<Value>();
    client.register_function(
        "integration::on-object-created",
        RegisterFunction::new_async(move |event: Value| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(event);
                Ok::<Value, iii_sdk::Error>(Value::Null)
            }
        }),
    );
    let observer = client.observe(
        Source::function("storage::on-object-created").args(json!({ "bucket": "scratch" })),
        "integration::on-object-created",
    );
    timeout(Duration::from_secs(10), observer.ready())
        .await
        .expect("observer becomes active")
        .expect("storage admits an observer of a local bucket");
    put_when_ready(
        &client,
        json!({
            "bucket": "scratch",
            "key": "integration/observed.txt",
            "body": B64.encode(b"observed"),
            "content_type": "text/plain"
        }),
    )
    .await;
    let event = timeout(Duration::from_secs(10), created.recv())
        .await
        .expect("object event delivered")
        .expect("channel open");
    assert_eq!(event["bucket"], "scratch");
    assert_eq!(event["key"], "integration/observed.txt");
    assert_eq!(event["size"], 8);

    // A bucket without a notifications source is refused.
    let refused = client.observe(
        Source::function("storage::on-object-created").args(json!({ "bucket": "missing" })),
        "integration::on-object-created",
    );
    let error = timeout(Duration::from_secs(10), refused.ready())
        .await
        .expect("the observe is answered")
        .unwrap_err();
    assert!(error.to_string().contains("CONFIG_ERROR"), "{error}");

    // Their input may carry credentials: nobody may observe them.
    for function in ["storage::saveBucket", "storage::testBucket"] {
        let refused = client.observe(function, "integration::on-object-created");
        let error = timeout(Duration::from_secs(10), refused.ready())
            .await
            .expect("the observe is answered")
            .unwrap_err();
        assert!(
            error.to_string().contains("NOT_OBSERVABLE"),
            "{function}: {error}"
        );
    }

    // Removing the bucket from the configuration rejects its observer.
    let deleted = timeout(
        Duration::from_secs(10),
        client.call(CallRequest {
            function_id: "storage::deleteBucket".into(),
            payload: json!({ "name": "scratch" }),
            action: None,
            timeout_ms: Some(8_000),
        }),
    )
    .await
    .expect("deleteBucket timed out")
    .expect("deleteBucket failed");
    assert_eq!(deleted["deleted"], true, "{deleted}");
    timeout(Duration::from_secs(10), async {
        while !matches!(
            observer.state(),
            ObserverState::Error | ObserverState::Disposed
        ) {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the observer of the removed bucket is rejected");
    let reason = observer.reason().expect("a rejection carries its reason");
    assert_eq!(reason.code, "CONFIG_ERROR", "{reason:?}");

    client.shutdown_async().await;
}

/// One call of a storage function with a short deadline.
async fn call(
    client: &iii_sdk::IIIClient,
    function_id: &str,
    payload: Value,
) -> Result<Value, String> {
    timeout(
        Duration::from_secs(10),
        client.call(CallRequest {
            function_id: function_id.into(),
            payload,
            action: None,
            timeout_ms: Some(8_000),
        }),
    )
    .await
    .map_err(|_| format!("{function_id} timed out"))?
    .map_err(|error| error.to_string())
}

#[tokio::test]
async fn a_worker_bucket_is_served_by_its_provider_worker() {
    use memory_provider::{MemoryProvider, OPERATIONS};
    use std::sync::Arc;

    let Some(harness) = boot().await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let client = register_worker(&harness.url, InitOptions::default());
    sleep(Duration::from_millis(500)).await;
    put_when_ready(
        &client,
        json!({ "bucket": "scratch", "key": "ready", "body_base64": B64.encode(b"r") }),
    )
    .await;

    let saved = call(
        &client,
        "storage::saveBucket",
        json!({ "name": "drive", "bucket": { "provider": "worker", "worker": "stub-drive", "bucket": "Files" } }),
    )
    .await
    .expect("saveBucket");
    assert_eq!(saved["saved"], true, "{saved}");

    // No worker serves stub-drive::storage::* yet: once the saved bucket is
    // live, its calls are BUCKET_UNAVAILABLE.
    let put = json!({
        "bucket": "drive", "key": "docs/hello.txt",
        "body_base64": B64.encode(b"hello, drive"), "content_type": "text/plain"
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let unavailable = loop {
        let error = call(&client, "storage::putObject", put.clone())
            .await
            .expect_err("no provider is registered yet");
        if !error.contains("UNKNOWN_BUCKET") || std::time::Instant::now() > deadline {
            break error;
        }
        sleep(Duration::from_millis(100)).await;
    };
    assert!(
        unavailable.contains("BUCKET_UNAVAILABLE")
            && unavailable.contains("stub-drive::storage::putObject"),
        "{unavailable}"
    );

    let provider = Arc::new(MemoryProvider::default());
    for operation in OPERATIONS {
        let provider = provider.clone();
        client.register_function(
            format!("stub-drive::storage::{operation}"),
            RegisterFunction::new_async(move |payload: Value| {
                let provider = provider.clone();
                async move { Ok::<Value, iii_sdk::Error>(provider.serve(operation, payload)) }
            }),
        );
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let written = loop {
        match call(&client, "storage::putObject", put.clone()).await {
            Ok(written) => break written,
            Err(error)
                if error.contains("BUCKET_UNAVAILABLE") && std::time::Instant::now() < deadline =>
            {
                sleep(Duration::from_millis(100)).await
            }
            Err(error) => panic!("putObject through the provider: {error}"),
        }
    };
    assert_eq!(written["size"], 12);

    let got = call(
        &client,
        "storage::getObject",
        json!({ "bucket": "drive", "key": "docs/hello.txt" }),
    )
    .await
    .expect("getObject");
    assert_eq!(
        B64.decode(got["body_base64"].as_str().unwrap()).unwrap(),
        b"hello, drive"
    );
    let head = call(
        &client,
        "storage::headObject",
        json!({ "bucket": "drive", "key": "docs/hello.txt" }),
    )
    .await
    .expect("headObject");
    assert_eq!(head["content_type"], "text/plain");
    let listed = call(
        &client,
        "storage::listObjects",
        json!({ "bucket": "drive", "delimiter": "/" }),
    )
    .await
    .expect("listObjects");
    assert_eq!(listed["common_prefixes"], json!(["docs/"]), "{listed}");
    let copied = call(
        &client,
        "storage::copyObject",
        json!({ "source_bucket": "drive", "source_key": "docs/hello.txt",
                "bucket": "drive", "key": "docs/copy.txt" }),
    )
    .await
    .expect("copyObject");
    assert_eq!(copied["server_side"], true, "{copied}");
    // Across providers the bytes go through storage: worker → local.
    let across = call(
        &client,
        "storage::copyObject",
        json!({ "source_bucket": "drive", "source_key": "docs/copy.txt",
                "bucket": "scratch", "key": "from-drive.txt" }),
    )
    .await
    .expect("copyObject to local");
    assert_eq!(across["server_side"], false, "{across}");
    let local = call(
        &client,
        "storage::getObject",
        json!({ "bucket": "scratch", "key": "from-drive.txt" }),
    )
    .await
    .expect("getObject of the local copy");
    assert_eq!(
        B64.decode(local["body_base64"].as_str().unwrap()).unwrap(),
        b"hello, drive"
    );
    let deleted = call(
        &client,
        "storage::deleteObject",
        json!({ "bucket": "drive", "key": "docs/hello.txt" }),
    )
    .await
    .expect("deleteObject");
    assert_eq!(deleted["deleted"], true);
    let gone = call(
        &client,
        "storage::getObject",
        json!({ "bucket": "drive", "key": "docs/hello.txt" }),
    )
    .await
    .expect_err("deleted");
    assert!(gone.contains("OBJECT_NOT_FOUND"), "{gone}");
    // A worker bucket has no object events: an observer is refused, and
    // the refusal says why.
    client.register_function(
        "integration::worker-bucket-event",
        RegisterFunction::new_async(|_: Value| async { Ok::<Value, iii_sdk::Error>(Value::Null) }),
    );
    let refused = client.observe(
        Source::function("storage::on-object-created").args(json!({ "bucket": "drive" })),
        "integration::worker-bucket-event",
    );
    let error = timeout(Duration::from_secs(10), refused.ready())
        .await
        .expect("the observe is answered")
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("CONFIG_ERROR") && error.contains("a worker bucket has no object events"),
        "{error}"
    );
    // The provider saw the underlying bucket name in every call.
    assert!(
        provider
            .calls
            .lock()
            .unwrap()
            .iter()
            .all(|(_, payload)| payload["bucket"] == "Files"),
    );

    client.shutdown_async().await;
}

#[tokio::test]
#[ignore = "explicit isolated S3 fixture required"]
async fn multipart_controls_contract() {
    use sha2::{Digest, Sha256};
    use std::{collections::HashMap, sync::Arc};
    use storage::backend::{
        Backend,
        s3::{S3Backend, S3BackendOpts, S3StaticCreds},
    };
    use storage::handlers::{AppState, head_object, multipart};
    let endpoint = std::env::var("S3_TEST_ENDPOINT").unwrap();
    let bucket = std::env::var("S3_TEST_BUCKET").unwrap();
    let region = std::env::var("S3_TEST_REGION").unwrap();
    let backend = S3Backend::from_opts(
        S3BackendOpts {
            region: &region,
            credentials: Some(S3StaticCreds {
                access_key_id: std::env::var("AWS_ACCESS_KEY_ID").unwrap(),
                secret_access_key: std::env::var("AWS_SECRET_ACCESS_KEY").unwrap(),
                session_token: std::env::var("AWS_SESSION_TOKEN").ok(),
            }),
            endpoint_url: Some(endpoint),
            force_path_style: true,
            provider_tag: "s3",
            fast_fail: true,
        },
        bucket,
    )
    .await
    .unwrap();
    let mut backends: HashMap<String, Arc<dyn Backend>> = HashMap::new();
    backends.insert("test".into(), Arc::new(backend));
    let state = AppState::new(backends);
    let key = format!("qa/control/{}", hex::encode(rand::random::<[u8; 16]>()));
    let create = multipart::create(
        &state,
        multipart::CreateReq {
            bucket: "test".into(),
            key: key.clone(),
            content_type: "video/mp4".into(),
            metadata: HashMap::from([("token".into(), "example".into())]),
        },
    )
    .await
    .unwrap();
    let id = create.upload_id;
    let data = b"multipart-control";
    let checksum = B64.encode(Sha256::digest(data));
    let signed = multipart::presign(
        &state,
        multipart::PresignReq {
            bucket: "test".into(),
            key: key.clone(),
            upload_id: id.clone(),
            part_number: 1,
            size: data.len() as u64,
            checksum_sha256: checksum.clone(),
            expires_in_seconds: 60,
        },
    )
    .await
    .unwrap();
    let mut request = reqwest::Client::new().put(&signed.url).body(data.to_vec());
    for (name, value) in &signed.headers {
        request = request.header(name, value);
    }
    let response = request
        .send()
        .await
        .unwrap_or_else(|_| panic!("signed upload request failed"));
    assert!(
        response.status().is_success(),
        "signed upload failed with {}",
        response.status()
    );
    let identity = || multipart::Identity {
        bucket: "test".into(),
        key: key.clone(),
        upload_id: id.clone(),
    };
    let listed = multipart::list(&state, identity()).await.unwrap();
    assert_eq!(listed.parts.len(), 1);
    if let Some(observed) = &listed.parts[0].checksum_sha256 {
        assert_eq!(observed, &checksum);
    }
    let manifest = vec![multipart::Part {
        part_number: 1,
        size: data.len() as u64,
        etag: response
            .headers()
            .get("etag")
            .unwrap()
            .to_str()
            .unwrap()
            .into(),
        checksum_sha256: checksum.clone(),
    }];
    assert_eq!(listed.parts[0].part_number, manifest[0].part_number);
    assert_eq!(listed.parts[0].size, manifest[0].size);
    assert_eq!(listed.parts[0].etag, manifest[0].etag);
    let mut wrong = manifest.clone();
    wrong[0].etag = "\"wrong\"".into();
    let error = multipart::complete(
        &state,
        multipart::CompleteReq {
            bucket: "test".into(),
            key: key.clone(),
            upload_id: id.clone(),
            parts: wrong,
            if_none_match: None,
        },
    )
    .await
    .unwrap_err();
    assert!(
        error.contains("InvalidPart"),
        "unexpected completion error: {error}"
    );
    let completed = multipart::complete(
        &state,
        multipart::CompleteReq {
            bucket: "test".into(),
            key: key.clone(),
            upload_id: id.clone(),
            parts: manifest,
            if_none_match: None,
        },
    )
    .await;
    let head = head_object::handle_head(
        &state,
        head_object::HeadReq {
            bucket: "test".into(),
            key: key.clone(),
            version_id: None,
            checksum_mode: true,
        },
    )
    .await
    .unwrap();
    eprintln!(
        "completion ok: {}; HEAD checksum present: {}; HEAD checksum type: {:?}",
        completed.is_ok(),
        head.checksum_sha256.is_some(),
        head.checksum_type
    );
    state
        .backend("test")
        .await
        .unwrap()
        .delete(storage::backend::DeleteReq {
            key: key.clone(),
            version_id: None,
        })
        .await
        .unwrap();
    let aborted_key = format!("{}/aborted", key);
    let aborted = multipart::create(
        &state,
        multipart::CreateReq {
            bucket: "test".into(),
            key: aborted_key.clone(),
            content_type: "video/mp4".into(),
            metadata: HashMap::new(),
        },
    )
    .await
    .unwrap();
    let abort_identity = || multipart::Identity {
        bucket: "test".into(),
        key: aborted_key.clone(),
        upload_id: aborted.upload_id.clone(),
    };
    assert!(
        multipart::abort(&state, abort_identity())
            .await
            .unwrap()
            .aborted
    );
    assert!(
        multipart::abort(&state, abort_identity())
            .await
            .unwrap()
            .aborted
    );
    let error = multipart::list(&state, abort_identity()).await.unwrap_err();
    assert!(
        error.contains("NoSuchUpload"),
        "unexpected list error: {error}"
    );
    let error = multipart::complete(
        &state,
        multipart::CompleteReq {
            bucket: "test".into(),
            key: aborted_key,
            upload_id: aborted.upload_id,
            parts: vec![multipart::Part {
                part_number: 1,
                size: data.len() as u64,
                etag: "\"opaque\"".into(),
                checksum_sha256: checksum.clone(),
            }],
            if_none_match: None,
        },
    )
    .await
    .unwrap_err();
    assert!(
        error.contains("NoSuchUpload"),
        "unexpected completion error: {error}"
    );
    let completed = completed.unwrap();
    assert_eq!(completed.checksum_type.as_deref(), Some("COMPOSITE"));
    assert_eq!(head.metadata.unwrap().get("token").unwrap(), "example");
    assert!(head.checksum_sha256.is_some());
    assert_eq!(head.checksum_sha256, completed.checksum_sha256);
    assert_eq!(head.checksum_type.as_deref(), Some("COMPOSITE"));
}
