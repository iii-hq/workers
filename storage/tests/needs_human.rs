//! Which functions say that a person must allow each call an agent makes
//! (`metadata.needs_human`), read from the registrations the engine receives.

#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;

use std::collections::BTreeMap;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

const NEEDS_HUMAN: &[&str] = &[
    "storage::deleteBucket",
    "storage::deleteObject",
    "storage::deleteObjects",
    "storage::saveBucket",
];

const NEEDS_NO_HUMAN: &[&str] = &["storage::listBuckets", "storage::multipartCapabilities"];

const NOT_MARKED: &[&str] = &[
    "storage::abortMultipartUpload",
    "storage::completeMultipartUpload",
    "storage::copyObject",
    "storage::createMultipartUpload",
    "storage::getBucket",
    "storage::getObject",
    "storage::headObject",
    "storage::latestObjects",
    "storage::listMultipartParts",
    "storage::listObjects",
    "storage::moveObject",
    "storage::on-config-change",
    "storage::on-latest-changed",
    "storage::on-object-created",
    "storage::on-object-deleted",
    "storage::on-secret-change",
    "storage::presignPost",
    "storage::presignUploadPart",
    "storage::presignUrl",
    "storage::putObject",
    "storage::testBucket",
    "storage::thumbnail",
    "storage::ui-content",
    "storage::uploadAbort",
    "storage::uploadChunk",
    "storage::uploadFinish",
    "storage::uploadStart",
];

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn every_function_carries_exactly_its_mark() {
    let registered: Arc<Mutex<BTreeMap<String, Value>>> = Arc::default();
    let log = registered.clone();
    let engine = fake_engine::start(move |message| match message["type"].as_str() {
        Some("registerfunction") => {
            log.lock().unwrap().insert(
                message["id"].as_str().unwrap().to_string(),
                message["metadata"]["needs_human"].clone(),
            );
            Vec::new()
        }
        // `value`: no settings are stored.
        Some("invokefunction") if message["invocation_id"].is_string() => {
            vec![json!({ "type": "invocationresult",
                "invocation_id": message["invocation_id"],
                "function_id": message["function_id"], "result": { "value": null } })]
        }
        _ => Vec::new(),
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let _worker = Worker(
        Command::new(env!("CARGO_BIN_EXE_storage"))
            .args(["--url", &engine.url])
            .current_dir(dir.path())
            // The SDK writes a marker for `iii ps` under $HOME.
            .env("HOME", dir.path())
            .env_remove("III_COMPOSE_DIR")
            .env_remove("III_CONFIG_NAME")
            .env_remove("III_NAMESPACE")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );

    let expected: BTreeMap<String, Value> = [
        (NEEDS_HUMAN, json!(true)),
        (NEEDS_NO_HUMAN, json!(false)),
        (NOT_MARKED, Value::Null),
    ]
    .into_iter()
    .flat_map(|(ids, mark)| ids.iter().map(move |id| (id.to_string(), mark.clone())))
    .collect();
    // Done when all are there and no other came for a while.
    let _ = tokio::time::timeout(Duration::from_secs(20), async {
        let mut before = 0;
        loop {
            let now = registered.lock().unwrap().len();
            if now >= expected.len() && now == before {
                break;
            }
            before = now;
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    })
    .await;
    assert_eq!(*registered.lock().unwrap(), expected);
}
