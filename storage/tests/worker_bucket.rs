//! `provider: worker` buckets end to end inside the process: buckets built
//! from configuration, every `storage::*` object handler, and an in-memory
//! provider worker answering the provider contract. `integration.rs` runs the
//! same provider on a real engine.

#[path = "support/memory_provider.rs"]
#[allow(dead_code)]
mod memory_provider;

use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use iii_sdk::IIIClient;
use memory_provider::MemoryProvider;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use storage::backend::worker::FunctionCaller;
use storage::config::WorkerConfig;
use storage::configuration::StorageRuntime;
use storage::events::dispatcher::EngineDispatcher;
use storage::handlers::{
    AppState, copy_object, delete_object, delete_objects, get_object, head_object, list_buckets,
    list_objects, move_object, presign_url, put_object, test_bucket, thumbnail, upload,
};
use storage::thumbnail::Thumbnails;
use tokio::sync::RwLock;

/// The engine as a provider worker sees it: `<worker>::storage::<op>` calls
/// reach the in-memory provider when `worker` is registered, else the
/// engine's `function_not_found`. Without `copyObject` when `copy` is false.
struct Engine {
    provider: Arc<MemoryProvider>,
    worker: &'static str,
    copy: bool,
}

#[async_trait]
impl FunctionCaller for Engine {
    async fn call(
        &self,
        function_id: &str,
        payload: Value,
        _timeout_ms: u64,
    ) -> Result<Value, iii_sdk::Error> {
        let not_found = || iii_sdk::Error::Remote {
            code: "function_not_found".into(),
            // The engine's own wording (iii 0.27).
            message: format!("Function {function_id} not found in namespace default."),
            stacktrace: None,
        };
        let Some(operation) = function_id
            .strip_prefix(self.worker)
            .and_then(|rest| rest.strip_prefix("::storage::"))
        else {
            return Err(not_found());
        };
        if operation == "copyObject" && !self.copy {
            return Err(not_found());
        }
        Ok(self.provider.serve(operation, payload))
    }
}

async fn state_with(config: Value, engine: Engine) -> AppState {
    runtime_with(config, engine).await.0
}

async fn runtime_with(config: Value, engine: Engine) -> (AppState, Arc<StorageRuntime>) {
    let state = AppState::new(HashMap::new()).with_caller(Arc::new(engine));
    let runtime = StorageRuntime::new(
        Arc::new(EngineDispatcher::new(
            IIIClient::new("ws://127.0.0.1:1"),
            state.latest.clone(),
        )),
        &state,
        Arc::new(RwLock::new(HashSet::new())),
    );
    runtime
        .apply_config(&state, WorkerConfig::from_json_isolating(&config).unwrap())
        .await
        .unwrap();
    (state, runtime)
}

fn req<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

fn code(error: &str) -> String {
    serde_json::from_str::<Value>(error).unwrap()["code"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn objects_round_trip_through_a_worker_bucket() {
    let provider = Arc::new(MemoryProvider::default());
    let state = state_with(
        json!({ "buckets": {
            "drive": { "provider": "worker", "worker": "drive", "bucket": "My Files" },
            "archive": { "provider": "worker", "worker": "drive" }
        } }),
        Engine {
            provider: provider.clone(),
            worker: "drive",
            copy: true,
        },
    )
    .await;

    let body = b"hello from a worker bucket";
    let put = put_object::handle(
        &state,
        req(json!({
            "bucket": "drive", "key": "notes/hello.txt",
            "body_base64": B64.encode(body), "content_type": "text/plain",
            "metadata": { "owner": "tests" }
        })),
    )
    .await
    .unwrap();
    assert_eq!(put.size, body.len() as u64);
    // The provider sees the underlying bucket, not the worker-facing name.
    let (_, sent) = provider.calls.lock().unwrap()[0].clone();
    assert_eq!(sent["bucket"], "My Files");
    assert_eq!(sent["content_type"], "text/plain");
    // Optional fields left unset are omitted, never sent as null.
    assert!(
        !sent.as_object().unwrap().contains_key("cache_control"),
        "{sent}"
    );

    let got = get_object::handle(
        &state,
        req(json!({ "bucket": "drive", "key": "notes/hello.txt" })),
    )
    .await
    .unwrap();
    assert_eq!(B64.decode(got.body_base64).unwrap(), body);
    assert_eq!(got.content_type, "text/plain");
    assert_eq!(got.etag, put.etag);

    let ranged = get_object::handle(
        &state,
        req(json!({ "bucket": "drive", "key": "notes/hello.txt", "offset": 6, "length": 4 })),
    )
    .await
    .unwrap();
    assert_eq!(B64.decode(ranged.body_base64).unwrap(), b"from");
    assert_eq!((ranged.offset, ranged.length, ranged.size), (6, 4, 26));
    let past_the_end = get_object::handle(
        &state,
        req(json!({ "bucket": "drive", "key": "notes/hello.txt", "offset": 99 })),
    )
    .await
    .unwrap_err();
    assert_eq!(code(&past_the_end), "INVALID_RANGE");

    let head = head_object::handle(
        &state,
        req(json!({ "bucket": "drive", "key": "notes/hello.txt" })),
    )
    .await
    .unwrap();
    assert_eq!(head.size, body.len() as u64);
    assert_eq!(head.metadata.unwrap()["owner"], "tests");

    put_object::handle(
        &state,
        req(json!({ "bucket": "drive", "key": "top.txt", "body_base64": B64.encode(b"t") })),
    )
    .await
    .unwrap();
    let listed = list_objects::handle(&state, req(json!({ "bucket": "drive", "delimiter": "/" })))
        .await
        .unwrap();
    assert_eq!(listed.common_prefixes, vec!["notes/".to_string()]);
    assert_eq!(
        listed
            .objects
            .iter()
            .map(|o| o.key.as_str())
            .collect::<Vec<_>>(),
        vec!["top.txt"]
    );
    let page = list_objects::handle(&state, req(json!({ "bucket": "drive", "limit": 1 })))
        .await
        .unwrap();
    assert_eq!(page.objects.len(), 1);
    // The provider's cursor reaches the caller exactly as it was given.
    assert_eq!(page.next_cursor.as_deref(), Some("k:notes/hello.txt"));

    // Two buckets of one worker copy inside it.
    let copied = copy_object::handle(
        &state,
        req(json!({
            "source_bucket": "drive", "source_key": "notes/hello.txt",
            "bucket": "archive", "key": "2026/hello.txt"
        })),
    )
    .await
    .unwrap();
    assert!(copied.server_side);
    assert_eq!(copied.size, body.len() as u64);
    let (_, copy_call) = provider
        .calls
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|(op, _)| op == "copyObject")
        .cloned()
        .unwrap();
    assert_eq!(copy_call["source_bucket"], "My Files");
    assert_eq!(copy_call["bucket"], "archive");
    let archived = get_object::handle(
        &state,
        req(json!({ "bucket": "archive", "key": "2026/hello.txt" })),
    )
    .await
    .unwrap();
    assert_eq!(B64.decode(archived.body_base64).unwrap(), body);

    let deleted = delete_object::handle(
        &state,
        req(json!({ "bucket": "drive", "key": "notes/hello.txt" })),
    )
    .await
    .unwrap();
    assert!(deleted.deleted);
    let again = delete_object::handle(
        &state,
        req(json!({ "bucket": "drive", "key": "notes/hello.txt" })),
    )
    .await
    .unwrap();
    assert!(!again.deleted);
    let gone = get_object::handle(
        &state,
        req(json!({ "bucket": "drive", "key": "notes/hello.txt" })),
    )
    .await
    .unwrap_err();
    assert_eq!(code(&gone), "OBJECT_NOT_FOUND");

    let presign = presign_url::handle(
        &state,
        req(json!({ "bucket": "drive", "key": "top.txt", "method": "GET", "expires_in_seconds": 60 })),
    )
    .await
    .unwrap_err();
    assert_eq!(code(&presign), "PRESIGN_UNSUPPORTED");

    let buckets = list_buckets::handle(&state, Default::default())
        .await
        .unwrap();
    let drive = buckets.buckets.iter().find(|b| b.name == "drive").unwrap();
    assert_eq!(drive.provider, "worker");
    assert_eq!(drive.worker.as_deref(), Some("drive"));
    assert_eq!(drive.bucket, "My Files");
    assert!(!drive.direct_downloads);
}

#[tokio::test]
async fn a_worker_without_copy_object_is_copied_through_storage() {
    let provider = Arc::new(MemoryProvider::default());
    let state = state_with(
        json!({ "buckets": {
            "a": { "provider": "worker", "worker": "drive" },
            "b": { "provider": "worker", "worker": "drive" }
        } }),
        Engine {
            provider: provider.clone(),
            worker: "drive",
            copy: false,
        },
    )
    .await;
    put_object::handle(
        &state,
        req(
            json!({ "bucket": "a", "key": "k", "body_base64": B64.encode(b"bytes"),
                    "content_type": "application/octet-stream" }),
        ),
    )
    .await
    .unwrap();
    let copied = copy_object::handle(
        &state,
        req(json!({ "source_bucket": "a", "source_key": "k", "bucket": "b", "key": "k2" })),
    )
    .await
    .unwrap();
    assert!(!copied.server_side);
    assert_eq!(
        provider.operations(),
        ["putObject", "getObject", "headObject", "putObject"]
    );
}

async fn drive_with(entry: Value, objects: &[&str]) -> (AppState, Arc<MemoryProvider>) {
    let provider = Arc::new(MemoryProvider::default());
    for key in objects {
        provider.serve(
            "putObject",
            json!({ "bucket": "drive", "key": key, "body_base64": B64.encode(key),
                    "content_type": "text/plain", "metadata": { "from": key } }),
        );
    }
    provider.calls.lock().unwrap().clear();
    let state = state_with(
        json!({ "buckets": { "drive": entry } }),
        Engine {
            provider: provider.clone(),
            worker: "drive",
            copy: true,
        },
    )
    .await;
    (state, provider)
}

#[tokio::test]
async fn a_move_and_a_batch_delete_go_through_the_provider_contract() {
    let (state, provider) = drive_with(
        json!({ "provider": "worker", "worker": "drive" }),
        &["a", "b", "c"],
    )
    .await;
    let moved = move_object::handle(
        &state,
        req(json!({ "bucket": "drive", "source_key": "a", "key": "moved/a" })),
    )
    .await
    .unwrap();
    assert!(moved.source_deleted && !moved.server_side);
    assert_eq!(
        provider.operations(),
        [
            "getObject",
            "headObject",
            "putObject",
            "headObject",
            "deleteObject"
        ]
    );
    let head = head_object::handle(&state, req(json!({ "bucket": "drive", "key": "moved/a" })))
        .await
        .unwrap();
    assert_eq!(head.metadata.unwrap()["from"], "a");

    let deleted = delete_objects::handle(
        &state,
        req(json!({ "bucket": "drive", "keys": ["b", "c", "moved/a"] })),
    )
    .await
    .unwrap();
    assert_eq!(deleted.deleted, ["b", "c", "moved/a"]);
    assert!(deleted.errors.is_empty());
    let left = list_objects::handle(&state, req(json!({ "bucket": "drive" })))
        .await
        .unwrap();
    assert!(left.objects.is_empty());
}

/// The contract has no conditional write: a provider that ignored the
/// condition would replace the object, so storage never forwards one.
#[tokio::test]
async fn create_only_writes_are_refused_before_the_provider_writes() {
    let (state, provider) = drive_with(
        json!({ "provider": "worker", "worker": "drive" }),
        &["a", "taken"],
    )
    .await;
    let put = |key: &str| {
        put_object::handle(
            &state,
            req(
                json!({ "bucket": "drive", "key": key, "body_base64": B64.encode(b"x"),
                        "if_none_match": "*" }),
            ),
        )
    };
    let copy = |key: &str| {
        copy_object::handle(
            &state,
            req(
                json!({ "source_bucket": "drive", "source_key": "a", "bucket": "drive",
                        "key": key, "if_none_match": "*" }),
            ),
        )
    };
    let rename = |key: &str| {
        move_object::handle(
            &state,
            req(json!({ "bucket": "drive", "source_key": "a", "key": key,
                        "if_none_match": "*" })),
        )
    };
    for error in [
        put("free").await.unwrap_err(),
        put("taken").await.unwrap_err(),
        copy("free").await.unwrap_err(),
        rename("free").await.unwrap_err(),
    ] {
        let error: Value = serde_json::from_str(&error).unwrap();
        assert_eq!(
            (error["code"].as_str(), error["inner_code"].as_str()),
            (Some("PROVIDER_ERROR"), Some("IF_NONE_MATCH_UNSUPPORTED")),
            "{error}"
        );
    }
    // A taken key is looked up first, as on every backend.
    assert_eq!(code(&copy("taken").await.unwrap_err()), "OBJECT_EXISTS");
    assert_eq!(code(&rename("taken").await.unwrap_err()), "OBJECT_EXISTS");
    let writes = ["putObject", "copyObject", "deleteObject"];
    assert!(
        provider
            .operations()
            .iter()
            .all(|operation| !writes.contains(&operation.as_str())),
        "{:?}",
        provider.operations()
    );
}

#[tokio::test]
async fn a_read_only_worker_bucket_refuses_writes_and_serves_reads() {
    let (state, provider) = drive_with(
        json!({ "provider": "worker", "worker": "drive", "read_only": true }),
        &["a"],
    )
    .await;
    let errors = [
        put_object::handle(
            &state,
            req(json!({ "bucket": "drive", "key": "k", "body_base64": B64.encode(b"x") })),
        )
        .await
        .unwrap_err(),
        copy_object::handle(
            &state,
            req(json!({ "source_bucket": "drive", "source_key": "a",
                        "bucket": "drive", "key": "k" })),
        )
        .await
        .unwrap_err(),
        move_object::handle(
            &state,
            req(json!({ "bucket": "drive", "source_key": "a", "key": "k" })),
        )
        .await
        .unwrap_err(),
        delete_object::handle(&state, req(json!({ "bucket": "drive", "key": "a" })))
            .await
            .unwrap_err(),
        delete_objects::handle(&state, req(json!({ "bucket": "drive", "keys": ["a"] })))
            .await
            .unwrap_err(),
        upload::start(
            &state,
            req(json!({ "bucket": "drive", "key": "k", "size": 1 })),
        )
        .await
        .unwrap_err(),
    ];
    for error in errors {
        assert_eq!(code(&error), "BUCKET_READ_ONLY", "{error}");
    }
    assert!(provider.operations().is_empty());

    let got = get_object::handle(&state, req(json!({ "bucket": "drive", "key": "a" })))
        .await
        .unwrap();
    assert_eq!(B64.decode(got.body_base64).unwrap(), b"a");
    let buckets = list_buckets::handle(&state, Default::default())
        .await
        .unwrap();
    assert!(buckets.buckets[0].read_only);
}

#[tokio::test]
async fn a_relay_upload_to_a_worker_bucket_is_unsupported() {
    let (state, provider) =
        drive_with(json!({ "provider": "worker", "worker": "drive" }), &[]).await;
    let error = upload::start(
        &state,
        req(json!({ "bucket": "drive", "key": "k", "size": 1 })),
    )
    .await
    .unwrap_err();
    assert_eq!(code(&error), "PRESIGN_UNSUPPORTED");
    assert!(provider.operations().is_empty());
}

/// The reference provider's pagination, for provider authors: storage passes
/// `cursor` through, and a rolled-up prefix is never repeated across pages.
#[tokio::test]
async fn pages_never_repeat_a_rolled_up_prefix() {
    let state = state_with(
        json!({ "buckets": { "drive": { "provider": "worker", "worker": "drive" } } }),
        Engine {
            provider: Arc::new(MemoryProvider::default()),
            worker: "drive",
            copy: true,
        },
    )
    .await;
    // `a/\u{10FFFF}x` sorts after any cursor that marks the end of `a/` by
    // appending a character: the cursor has to skip the whole prefix. A key
    // that starts like the reference provider's own cursor (`k:`) must not be
    // read as one.
    for key in ["a/1", "a/2", "a/\u{10FFFF}x", "b", "k:c", "k:k:d"] {
        put_object::handle(
            &state,
            req(json!({ "bucket": "drive", "key": key, "body_base64": B64.encode(b"x") })),
        )
        .await
        .unwrap();
    }
    let mut cursor: Option<String> = None;
    let mut seen = Vec::new();
    loop {
        let page = list_objects::handle(
            &state,
            req(json!({ "bucket": "drive", "delimiter": "/", "limit": 1, "cursor": cursor })),
        )
        .await
        .unwrap();
        seen.extend(page.common_prefixes);
        seen.extend(page.objects.into_iter().map(|o| o.key));
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(seen, ["a/", "b", "k:c", "k:k:d"]);
}

#[tokio::test]
async fn a_range_to_the_end_of_u64_reads_to_the_end_of_the_object() {
    let state = state_with(
        json!({ "buckets": { "drive": { "provider": "worker", "worker": "drive" } } }),
        Engine {
            provider: Arc::new(MemoryProvider::default()),
            worker: "drive",
            copy: true,
        },
    )
    .await;
    put_object::handle(
        &state,
        req(json!({ "bucket": "drive", "key": "k", "body_base64": B64.encode(b"ab") })),
    )
    .await
    .unwrap();
    let got = get_object::handle(
        &state,
        req(json!({ "bucket": "drive", "key": "k", "offset": 1, "length": u64::MAX })),
    )
    .await
    .unwrap();
    assert_eq!(B64.decode(got.body_base64).unwrap(), b"b");
    assert_eq!((got.offset, got.length, got.size), (1, 1, 2));
}

#[tokio::test]
async fn a_bucket_whose_worker_is_not_running_is_unavailable() {
    let (state, runtime) = runtime_with(
        json!({ "buckets": {
            "drive": { "provider": "worker", "worker": "drive" },
            "served": { "provider": "worker", "worker": "someone-else" }
        } }),
        Engine {
            provider: Arc::new(MemoryProvider::default()),
            worker: "someone-else",
            copy: true,
        },
    )
    .await;
    let error = put_object::handle(
        &state,
        req(json!({ "bucket": "drive", "key": "k", "body_base64": B64.encode(b"x") })),
    )
    .await
    .unwrap_err();
    let error: Value = serde_json::from_str(&error).unwrap();
    assert_eq!(error["code"], "BUCKET_UNAVAILABLE");
    assert_eq!(error["bucket"], "drive");
    assert_eq!(error["stage"], "endpoint");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("drive::storage::putObject"),
        "{error}"
    );

    // A copy out of it names the bucket that is down, not the destination.
    let error = copy_object::handle(
        &state,
        req(json!({ "source_bucket": "drive", "source_key": "k", "bucket": "served", "key": "k" })),
    )
    .await
    .unwrap_err();
    let error: Value = serde_json::from_str(&error).unwrap();
    assert_eq!(
        (error["code"].as_str(), error["bucket"].as_str()),
        (Some("BUCKET_UNAVAILABLE"), Some("drive")),
        "{error}"
    );

    // storage::testBucket says so too.
    let tested = test_bucket::handle(
        &state,
        &runtime,
        req(json!({ "bucket": { "provider": "worker", "worker": "drive", "bucket": "drive" } })),
    )
    .await
    .unwrap();
    assert!(!tested.ok);
    assert_eq!(tested.provider, "worker");
    assert_eq!(
        serde_json::to_value(tested.stage).unwrap(),
        json!("endpoint")
    );
    // The bucket listing does not: availability is checked per call.
    let buckets = list_buckets::handle(&state, Default::default())
        .await
        .unwrap();
    assert!(buckets.buckets.iter().all(|b| b.error.is_none()));
}

/// The provider contract does not say whether an object is encrypted with a
/// key of its own, so the bytes are asked for before a kept thumbnail.
#[tokio::test]
async fn a_kept_thumbnail_is_not_for_who_can_no_longer_read_the_object() {
    let provider = Arc::new(MemoryProvider::default());
    let engine = Engine {
        provider: provider.clone(),
        worker: "drive",
        copy: true,
    };
    let folder = tempfile::tempdir().unwrap();
    let state = state_with(
        json!({ "buckets": { "drive": { "provider": "worker", "worker": "drive" } } }),
        engine,
    )
    .await
    .with_thumbnails(Thumbnails::new(folder.path().join("thumbnails")));
    let mut picture = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(400, 200)
        .write_to(&mut picture, image::ImageFormat::Png)
        .unwrap();
    put_object::handle(
        &state,
        req(json!({
            "bucket": "drive", "key": "a.png", "content_type": "image/png",
            "body_base64": B64.encode(picture.into_inner()),
        })),
    )
    .await
    .unwrap();
    let ask = || thumbnail::handle(&state, req(json!({ "bucket": "drive", "key": "a.png" })));
    let first = ask().await.unwrap();
    assert_eq!((first.width, first.height), (400, 200));
    provider.calls.lock().unwrap().clear();
    assert_eq!(ask().await.unwrap(), first);
    let calls = std::mem::take(&mut *provider.calls.lock().unwrap());
    let asked: Vec<_> = calls
        .iter()
        .map(|(operation, call)| (operation.as_str(), &call["length"]))
        .collect();
    assert_eq!(
        asked,
        [("headObject", &json!(null)), ("getObject", &json!(1))]
    );
    *provider.refuse_reads.lock().unwrap() = true;
    assert_eq!(code(&ask().await.unwrap_err()), "PROVIDER_AUTH_FAILED");
}

#[test]
fn a_worker_bucket_entry_is_validated() {
    for (entry, field) in [
        (json!({ "provider": "worker" }), "missing field `worker`"),
        (
            json!({ "provider": "worker", "worker": "a::b" }),
            "`worker` must be a worker name",
        ),
        (
            json!({ "provider": "worker", "worker": "drive", "timeout_ms": 10 }),
            "`timeout_ms` must be between 1000 and 600000",
        ),
    ] {
        let error = storage::config::parse_bucket("drive", &entry).unwrap_err();
        assert!(error.contains(field), "{entry} → {error}");
    }
    storage::config::parse_bucket(
        "drive",
        &json!({ "provider": "worker", "worker": "google-drive", "timeout_ms": 120000 }),
    )
    .unwrap();
    // The published schema says the same as the validation.
    let schema = WorkerConfig::json_schema();
    let worker = schema["definitions"]["BucketConfig"]["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .find(|variant| variant["properties"]["provider"]["enum"] == json!(["worker"]))
        .unwrap();
    assert_eq!(
        worker["properties"]["worker"]["pattern"],
        json!("^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$")
    );
    let timeout = &worker["properties"]["timeout_ms"];
    assert_eq!(
        (timeout["minimum"].as_f64(), timeout["maximum"].as_f64()),
        (Some(1000.0), Some(600000.0)),
        "{timeout}"
    );
}
