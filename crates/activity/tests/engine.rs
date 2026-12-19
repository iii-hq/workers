//! The provider contract against a live engine: discovery by metadata, observe
//! before snapshot, events with seq, and the "only the control plane" check.
//!
//! Connect-or-skip like the other workers' e2e tests: set `III_ENGINE_WS_URL`
//! to an engine (default `ws://127.0.0.1:49134`); `III_E2E_REQUIRE=1` makes a
//! missing engine a failure.

#![cfg(feature = "testing")]

use iii_activity::testing::{EMITTED_AT_ATTRIBUTE, FakeProvider};
use iii_activity::{
    Authority, CommandRequest, CommandStatus, EventOp, ProviderEvent, ProviderManifest,
    SnapshotResponse,
};
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    CallRequest, Capture, Error, IIIClient, InitOptions, RegisterFunction, Source, register_worker,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn url() -> String {
    std::env::var("III_ENGINE_WS_URL").unwrap_or_else(|_| "ws://127.0.0.1:49134".into())
}

async fn connect(name: &str) -> Option<IIIClient> {
    let iii = register_worker(
        &url(),
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.into(),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    );
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let probe = CallRequest {
            function_id: "engine::workers::list".into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(800),
        };
        if iii.call(probe).await.is_ok() {
            return Some(iii);
        }
    }
    if std::env::var("III_E2E_REQUIRE").is_ok() {
        panic!("no iii engine at {}", url());
    }
    eprintln!("[skip] no iii engine at {}", url());
    None
}

fn command(external_id: &str) -> Value {
    serde_json::to_value(CommandRequest {
        command_id: "cmd_1".into(),
        activity_id: "a".into(),
        external_id: external_id.into(),
        kind: "fake.item".into(),
        action: "stop".into(),
        args: json!({}),
        keep_external_ids: vec![],
        lease_id: None,
        authority: Authority::local_user(),
    })
    .unwrap()
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(5000),
    })
    .await
}

#[tokio::test]
async fn a_provider_is_discovered_observed_snapshotted_and_guarded() {
    let suffix = &uuid_suffix();
    let provider = format!("fakeprov{suffix}");
    let (Some(host), Some(cp), Some(other)) = (
        connect(&format!("host-{suffix}")).await,
        connect(&format!("cp-{suffix}")).await,
        connect(&format!("other-{suffix}")).await,
    ) else {
        return;
    };

    // The stand-in control plane registers the reference function.
    cp.register_function(
        "control-plane::status",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "ok": true }))),
    );
    let fake = FakeProvider::start(&host, &provider, 5);

    // Discovery: the manifest is in the metadata of the snapshot function.
    let mut manifest = None;
    for _ in 0..40 {
        let list = call(
            &cp,
            "engine::functions::list",
            json!({ "include_internal": true }),
        )
        .await
        .unwrap();
        manifest = list["functions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| ProviderManifest::from_metadata(&f["metadata"]))
            .find(|m| m.provider == provider);
        if manifest.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let manifest = manifest.expect("manifest discovered through engine::functions::list");
    assert_eq!(manifest.contract, 1);
    assert_eq!(
        manifest.command.as_deref(),
        Some(&*format!("{provider}::activities::command"))
    );
    assert_eq!(manifest.kinds[0].kind, "fake.item");

    // Observe first, then snapshot.
    let received: Arc<Mutex<Vec<ProviderEvent>>> = Arc::default();
    let sink = received.clone();
    cp.register_function(
        "control-plane::ingest",
        // An observer with `capture: [input]` is called with
        // `{ "input": <the event>, ... }`.
        RegisterFunction::new(move |observed: Value| {
            let event: ProviderEvent = serde_json::from_value(observed["input"].clone())
                .map_err(|e| Error::Handler(e.to_string()))?;
            sink.lock().unwrap().push(event);
            Ok::<_, Error>(json!({}))
        }),
    );
    let handle = cp.observe(
        Source::function(&manifest.events).capture([Capture::Input]),
        "control-plane::ingest",
    );
    tokio::time::timeout(Duration::from_secs(10), handle.ready())
        .await
        .expect("observer ready in time")
        .expect("observer accepted");
    let snapshot: SnapshotResponse = serde_json::from_value(
        call(&cp, &manifest.snapshot, json!({ "limit": 3 }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(snapshot.activities.len(), 3);
    assert!(snapshot.cursor.is_some());
    assert_eq!(snapshot.instance_id, fake.runtime().instance_id());
    assert_eq!(snapshot.as_of_seq, 0);

    // An update arrives as an event with seq 1 and revision == seq.
    let stamped = fake.update("item-00002").await.unwrap();
    let mut got = None;
    for _ in 0..40 {
        got = received.lock().unwrap().first().cloned();
        if got.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let event = got.expect("the event reached the observer");
    assert_eq!((event.seq, event.op), (1, EventOp::Upsert));
    assert_eq!(event.instance_id, snapshot.instance_id);
    let record = event.activity.unwrap();
    assert_eq!(record.revision, 1);
    assert_eq!(record.attributes[EMITTED_AT_ATTRIBUTE], json!(stamped));

    // Only the worker that registers control-plane::status may command.
    let denied = call(
        &other,
        &manifest.command.clone().unwrap(),
        command("item-00001"),
    )
    .await;
    assert!(
        matches!(&denied, Err(Error::Remote { code, .. }) if code == "FORBIDDEN"),
        "{denied:?}"
    );
    let allowed = call(
        &cp,
        &manifest.command.clone().unwrap(),
        command("item-00001"),
    )
    .await
    .expect("the control plane may command");
    assert_eq!(allowed["status"], json!(CommandStatus::Completed));

    // Every provider function is tagged internal: hidden from the default
    // catalog, listed with `include_internal`.
    let default_list = call(&other, "engine::functions::list", json!({}))
        .await
        .unwrap();
    let all = call(
        &other,
        "engine::functions::list",
        json!({ "include_internal": true }),
    )
    .await
    .unwrap();
    let ours = |list: &Value| -> Vec<Value> {
        list["functions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| {
                f["function_id"]
                    .as_str()
                    .is_some_and(|id| id.contains("::activities::"))
            })
            .cloned()
            .collect()
    };
    assert!(ours(&default_list).is_empty(), "hidden by default");
    let tagged = ours(&all);
    assert!(
        tagged.len() >= 4,
        "snapshot, on-changed, command, start: {tagged:?}"
    );
    for function in &tagged {
        assert_eq!(function["metadata"]["internal"], true, "{function}");
    }

    // start: only the control plane; idempotent by order_id; the item is born.
    assert_eq!(
        manifest.kinds[0].start_input,
        Some(iii_activity::testing::start_input_schema())
    );
    let start_fn = manifest.start.clone().expect("start declared");
    let order = json!({
        "kind": "fake.item", "project": { "id": "prj_1", "folders": [] },
        "input": { "title": "From cloud" }, "order_id": "ord_1",
        "by": { "origin": "cloud", "actor": { "type": "user" } }
    });
    let denied = call(&other, &start_fn, order.clone()).await;
    assert!(
        matches!(&denied, Err(Error::Remote { code, .. }) if code == "FORBIDDEN"),
        "{denied:?}"
    );
    let first = call(&cp, &start_fn, order.clone()).await.unwrap();
    let again = call(&cp, &start_fn, order).await.unwrap();
    assert_eq!(first, again, "a repeated order starts nothing new");
    assert_eq!(fake.external_ids().len(), 6);

    for client in [&host, &cp, &other] {
        client.shutdown_async().await;
    }
}

fn uuid_suffix() -> String {
    format!("{:x}", std::process::id() ^ (iii_activity::now_ms() as u32))
}
