//! Regression coverage for shared snapshots and cancellation-safe persistence.
use super::*;
use std::time::Duration;

fn directory() -> PathBuf {
    std::env::temp_dir().join(format!("state-memory-{}", uuid::Uuid::new_v4()))
}

// Explicit flush tests own the lifecycle; no immediate background tick races them.
pub(super) fn manual_store(dir: &Path) -> KvStore {
    KvStore {
        store: Arc::new(RwLock::new(HashMap::new())),
        order: Arc::default(),
        kept_order: Arc::default(),
        order_retry: Arc::default(),
        names: Arc::default(),
        taken: Arc::default(),
        file_store_dir: Some(dir.to_path_buf()),
        owed: Arc::default(),
        save_loop_stop: Arc::new(std::sync::Mutex::new(None)),
        flush_lock: Arc::new(tokio::sync::Mutex::new(())),
        stop_by: StopBy::default(),
        backoff: Arc::default(),
        default_interval: 60_000,
    }
}

fn read_legacy(dir: &Path, index: &str) -> IndexMap<String, Value> {
    let bytes = std::fs::read(dir.join(index_file_name(index))).unwrap();
    serde_json::from_str(disk_format::decode_legacy(&bytes).unwrap()).unwrap()
}

#[tokio::test]
async fn shared_snapshot_survives_replacement_and_delete() {
    let store = in_memory_store();
    let initial = serde_json::json!({"payload":"x".repeat(65536)});
    store.set("s".into(), "a".into(), initial.clone()).await;
    store.set("s".into(), "b".into(), Value::Bool(true)).await;
    let snapshot = store.store.read().await["s"].clone();
    {
        let live = store.store.read().await;
        assert!(Arc::ptr_eq(&snapshot["a"], &live["s"]["a"]));
    }
    let result = store.set("s".into(), "a".into(), Value::Null).await;
    assert_eq!(result.old_value, Some(initial.clone()));
    assert_eq!(result.new_value, Value::Null);
    store.delete("s".into(), "a".into()).await;
    assert_eq!(snapshot["a"].as_ref(), &initial);
    assert_eq!(store.list("s").await, vec![Arc::new(Value::Bool(true))]);
    let dir = directory();
    persist_index_to_disk(&dir, "snapshot", &snapshot).unwrap();
    assert_eq!(read_legacy(&dir, "snapshot")["a"], initial);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn archive_is_byte_compatible_with_legacy_and_load_validates() {
    let dir = directory();
    let fixtures = [
        IndexMap::<String, Value>::new(),
        IndexMap::from([
            (
                "first".into(),
                serde_json::json!({"s":"中文\n\\\"", "n":18446744073709551615u64}),
            ),
            (
                "second".into(),
                serde_json::json!([null,true,-7,1.25,{"payload":"x".repeat(8192)}]),
            ),
        ]),
    ];
    for (i, data) in fixtures.into_iter().enumerate() {
        // encode_legacy is pinned to rkyv's 32-bit layout by disk_format's
        // fixtures, so this is the archive the builtin kv writes.
        let mut legacy = Vec::new();
        disk_format::encode_legacy(
            &mut legacy,
            serde_json::to_string(&data).unwrap().as_bytes(),
        )
        .unwrap();
        let shared: Scope = data
            .iter()
            .map(|(k, v)| (k.clone(), Arc::new(v.clone())))
            .collect();
        let index = format!("scope:{i}/中文");
        persist_index_to_disk(&dir, &index, &shared).unwrap();
        assert_eq!(
            std::fs::read(dir.join(index_file_name(&index))).unwrap(),
            legacy.as_slice()
        );
        assert_eq!(read_legacy(&dir, &index), data);
        assert_eq!(load_store_from_dir(&dir).0[&index], shared);
        std::fs::write(dir.join(index_file_name(&format!("legacy-{i}"))), legacy).unwrap();
        assert_eq!(load_store_from_dir(&dir).0[&format!("legacy-{i}")], shared);
    }
    std::fs::write(dir.join("broken.bin"), b"broken").unwrap();
    assert!(!load_store_from_dir(&dir).0.contains_key("broken"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn moved_array_preserves_json_contract() {
    for items in [
        vec![],
        vec![Value::Null, serde_json::json!({"a":[1,true,"text"]})],
    ] {
        let old = serde_json::to_value(&items).unwrap();
        let moved = Value::Array(items);
        assert_eq!(old, moved);
        assert_eq!(
            serde_json::to_vec(&old).unwrap(),
            serde_json::to_vec(&moved).unwrap()
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_flush_keeps_writer_exclusion_until_disk_work_finishes() {
    let dir = directory();
    let store = Arc::new(manual_store(&dir));
    store
        .set(
            "s".into(),
            "key".into(),
            serde_json::json!({"generation":0}),
        )
        .await;
    // Hold data access so the blocking flush is deterministically in flight.
    let mut blocked = store.store.write().await;
    let first = {
        let store = store.clone();
        tokio::spawn(async move { store.flush().await })
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        while !store.owed.lock().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    assert!(
        store.flush_lock.try_lock().is_err(),
        "aborted caller must not release writer exclusion"
    );
    let mut second = {
        let store = store.clone();
        tokio::spawn(async move { store.flush().await })
    };
    assert!(
        tokio::time::timeout(Duration::from_millis(30), &mut second)
            .await
            .is_err()
    );
    blocked
        .get_mut("s")
        .unwrap()
        .insert("key".into(), Arc::new(serde_json::json!({"generation":1})));
    store.owed.lock().insert("s".into());
    // A hot-reconfigured loop shares the same exclusion, not just explicit flush.
    store.reconfigure(&serde_json::json!({"save_interval_ms":100}));
    drop(blocked);
    tokio::time::timeout(Duration::from_secs(5), second)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    store.flush().await.unwrap();
    assert_eq!(
        read_legacy(&dir, "s")["key"],
        serde_json::json!({"generation":1})
    );
    if let Some(stop) = store.save_loop_stop.lock().unwrap().take() {
        let _ = stop.send(true);
    }
    let _guard = store.flush_lock.lock().await;
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_writes_reconfigure_and_final_flush_keep_latest_values() {
    let dir = directory();
    let store = Arc::new(manual_store(&dir));
    let mut tasks = tokio::task::JoinSet::new();
    for key in 0..4 {
        let store = store.clone();
        tasks.spawn(async move {
            for generation in 0..30 {
                store
                    .set(
                        "s".into(),
                        key.to_string(),
                        serde_json::json!({"generation":generation}),
                    )
                    .await;
                if generation % 7 == 0 {
                    store.flush().await.unwrap();
                }
            }
        });
    }
    store.reconfigure(&serde_json::json!({"save_interval_ms":100}));
    while let Some(task) = tasks.join_next().await {
        task.unwrap();
    }
    store.flush().await.unwrap();
    let values = read_legacy(&dir, "s");
    assert_eq!(values.len(), 4);
    assert!(values.values().all(|v| v["generation"] == 29));
    if let Some(stop) = store.save_loop_stop.lock().unwrap().take() {
        let _ = stop.send(true);
    }
    let _guard = store.flush_lock.lock().await;
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_scope_does_not_prevent_other_snapshots_and_can_retry() {
    let dir = directory();
    let store = manual_store(&dir);
    std::fs::create_dir_all(dir.join(index_file_name("blocked"))).unwrap();
    store
        .set("blocked".into(), "k".into(), Value::Bool(true))
        .await;
    store
        .set("healthy".into(), "k".into(), Value::Bool(false))
        .await;
    assert!(store.flush().await.is_err());
    assert_eq!(read_legacy(&dir, "healthy")["k"], Value::Bool(false));
    assert!(store.owed.lock().contains("blocked"));
    std::fs::remove_dir(dir.join(index_file_name("blocked"))).unwrap();
    store.flush().await.unwrap();
    assert_eq!(read_legacy(&dir, "blocked")["k"], Value::Bool(true));
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn list_has_same_wire_json_and_keeps_old_values_after_mutation() {
    let store = in_memory_store();
    let old = serde_json::json!({"p":"x".repeat(65536)});
    store.set("s".into(), "k".into(), old.clone()).await;
    let snapshot = store.list("s").await;
    assert!(Arc::ptr_eq(
        &snapshot[0],
        &store.store.read().await["s"]["k"]
    ));
    store.set("s".into(), "k".into(), Value::Null).await;
    let expected = Value::Array(vec![old]);
    assert_eq!(serde_json::to_value(&snapshot).unwrap(), expected);
    assert_eq!(
        serde_json::to_vec(&snapshot).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
    assert_eq!(
        serde_json::to_value(store.list("missing").await).unwrap(),
        serde_json::json!([])
    );
}

#[tokio::test]
async fn list_crosses_unchanged_sdk_into_async_handler_as_legacy_array() {
    use iii_sdk::iii::IntoAsyncHandler;
    let store = Arc::new(in_memory_store());
    store
        .set("s".into(), "k".into(), serde_json::json!({"id":1}))
        .await;
    let handler = (move |_: Value| {
        let store = store.clone();
        async move { Ok::<_, iii_sdk::Error>(Some(store.list("s").await)) }
    })
    .into_handler();
    assert_eq!(
        handler(Value::Null, None).await.unwrap(),
        serde_json::json!([{"id":1}])
    );
}

#[tokio::test]
async fn last_response_drop_releases_replaced_and_deleted_values() {
    let store = in_memory_store();
    store
        .set(
            "s".into(),
            "a".into(),
            serde_json::json!({"generation":0,"payload":"a".repeat(65536)}),
        )
        .await;
    store
        .set(
            "s".into(),
            "b".into(),
            serde_json::json!({"generation":0,"payload":"b".repeat(65536)}),
        )
        .await;
    let first = store.list("s").await;
    let weak: Vec<_> = first.iter().map(Arc::downgrade).collect();
    let second = store.list("s").await;
    // Mutation results own old JSON; their own lifetime is tested separately.
    let old_set = store.set("s".into(), "a".into(), Value::Null).await;
    let old_delete = store.delete("s".into(), "b".into()).await;
    assert!(weak.iter().all(|w| w.strong_count() == 2));
    assert_eq!(first[0]["generation"], 0);
    assert_eq!(second[1]["generation"], 0);
    drop(first);
    assert!(weak.iter().all(|w| w.strong_count() == 1));
    drop(second);
    assert!(
        weak.iter().all(|w| w.upgrade().is_none()),
        "no cache or hidden Arc should retain old records"
    );
    assert_eq!(old_set.result.old_value.unwrap()["generation"], 0);
    assert_eq!(old_delete.old_value.unwrap()["generation"], 0);
}

#[tokio::test]
async fn dropping_store_keeps_inflight_response_valid_until_last_owner() {
    let store = in_memory_store();
    store
        .set("s".into(), "a".into(), serde_json::json!({"id":1}))
        .await;
    let response = store.list("s").await;
    let weak = Arc::downgrade(&response[0]);
    drop(store);
    assert_eq!(weak.strong_count(), 1);
    assert_eq!(
        serde_json::to_value(&response).unwrap(),
        serde_json::json!([{"id":1}])
    );
    drop(response);
    assert!(weak.upgrade().is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_reader_drops_its_snapshot_without_pinning_old_records() {
    let store = Arc::new(in_memory_store());
    store
        .set(
            "s".into(),
            "a".into(),
            serde_json::json!({"payload":"x".repeat(65536)}),
        )
        .await;
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let reader = {
        let store = store.clone();
        tokio::spawn(async move {
            let snapshot = store.list("s").await;
            ready_tx.send(Arc::downgrade(&snapshot[0])).unwrap();
            std::future::pending::<()>().await;
            std::hint::black_box(&snapshot);
        })
    };
    let weak = ready_rx.await.unwrap();
    store.delete("s".into(), "a".into()).await;
    assert_eq!(weak.strong_count(), 1);
    reader.abort();
    assert!(reader.await.unwrap_err().is_cancelled());
    assert!(weak.upgrade().is_none());
    assert!(store.list("s").await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn full_list_conversion_and_writers_keep_each_record_coherent() {
    let store = Arc::new(in_memory_store());
    for id in 0..64 {
        store
            .set(
                "s".into(),
                format!("k{id:03}"),
                serde_json::json!({"id":id,"generation":0,"payload":"0".repeat(4096)}),
            )
            .await;
    }
    let old = store.list("s").await;
    let weak: Vec<_> = old.iter().map(Arc::downgrade).collect();
    let gate = Arc::new(tokio::sync::Barrier::new(5));
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..4 {
        let store = store.clone();
        let gate = gate.clone();
        tasks.spawn(async move {
            gate.wait().await;
            for _ in 0..20 {
                let snapshot = store.list("s").await;
                let array = serde_json::to_value(&snapshot).unwrap();
                assert_eq!(array.as_array().unwrap().len(), 64);
                for (id, value) in array.as_array().unwrap().iter().enumerate() {
                    assert_eq!(value["id"], id);
                    let generation = value["generation"].as_u64().unwrap() as u8;
                    assert!(
                        value["payload"]
                            .as_str()
                            .unwrap()
                            .bytes()
                            .all(|b| b == b'0' + generation)
                    );
                }
                tokio::task::yield_now().await;
            }
        });
    }
    gate.wait().await;
    for generation in 1..=3 {
        for id in 0..64 {
            store
                .set(
                    "s".into(),
                    format!("k{id:03}"),
                    serde_json::json!({"id":id,"generation":generation,
                "payload":((b'0'+generation as u8) as char).to_string().repeat(4096)}),
                )
                .await;
            tokio::task::yield_now().await;
        }
    }
    while let Some(result) = tasks.join_next().await {
        result.unwrap();
    }
    assert!(old.iter().all(|v| v["generation"] == 0));
    assert!(weak.iter().all(|w| w.strong_count() == 1));
    drop(old);
    assert!(weak.iter().all(|w| w.upgrade().is_none()));
    assert!(store.list("s").await.iter().all(|v| v["generation"] == 3));
}

#[tokio::test]
async fn full_array_conversion_preserves_nulls_numbers_unicode_and_order() {
    let store = in_memory_store();
    let expected = vec![
        Value::Null,
        serde_json::json!([true, -1, 18446744073709551615u64, 1.25]),
        serde_json::json!({"unicode":"中文","escape":"\n\\\"","nested":{"array":[]}}),
    ];
    for (i, value) in expected.iter().enumerate() {
        store.set("s".into(), i.to_string(), value.clone()).await;
    }
    let owned = store.list("s").await;
    let shared = store.list("s").await;
    let legacy = serde_json::to_value(&owned).unwrap();
    let moved = Value::Array(owned.into_iter().map(Arc::unwrap_or_clone).collect());
    let converted = serde_json::to_value(&shared).unwrap();
    assert_eq!(legacy, Value::Array(expected));
    assert_eq!(legacy, moved);
    assert_eq!(legacy, converted);
    assert_eq!(
        serde_json::to_vec(&legacy).unwrap(),
        serde_json::to_vec(&shared).unwrap()
    );
}

#[tokio::test]
async fn update_reuses_old_tree_unless_a_snapshot_still_owns_it() {
    let store = in_memory_store();
    let original = serde_json::json!({"payload":"x".repeat(65536),"count":0});
    store.set("s".into(), "key".into(), original.clone()).await;
    let pointer = {
        let map = store.store.read().await;
        map["s"]["key"]["payload"].as_str().unwrap().as_ptr() as usize
    };
    let result = store
        .update(
            "s".into(),
            "key".into(),
            vec![iii_helpers::stream::UpdateOp::increment("count", 1)],
        )
        .await;
    assert!(result.errors.is_empty());
    assert_eq!(
        result.old_value.as_ref().unwrap()["payload"]
            .as_str()
            .unwrap()
            .as_ptr() as usize,
        pointer
    );
    assert_eq!(result.old_value, Some(original));
    assert_eq!(result.new_value["count"], 1);
    let snapshot = store.list("s").await;
    let weak = Arc::downgrade(&snapshot[0]);
    let result = store
        .update(
            "s".into(),
            "key".into(),
            vec![iii_helpers::stream::UpdateOp::increment("count", 1)],
        )
        .await;
    assert!(result.errors.is_empty());
    assert_eq!(snapshot[0]["count"], 1);
    assert_eq!(result.old_value.as_ref().unwrap()["count"], 1);
    assert_eq!(result.new_value["count"], 2);
    assert_eq!(weak.strong_count(), 1);
    drop(snapshot);
    assert!(weak.upgrade().is_none());
}

#[tokio::test]
async fn materialized_get_and_list_remain_independent_and_in_order() {
    let store = in_memory_store();
    for (key, id) in [("z", 0), ("a", 1), ("m", 2)] {
        store
            .set(
                "s".into(),
                key.into(),
                serde_json::json!({"id":id,"generation":0}),
            )
            .await;
    }
    let first_read = store.get("s", "z").await.unwrap();
    let mut first = first_read.as_ref().clone();
    let reads = store.list("s").await;
    let mut values: Vec<Value> = reads.iter().map(|v| v.as_ref().clone()).collect();
    assert_eq!(
        values
            .iter()
            .map(|v| v["id"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    first["generation"] = Value::from(99);
    values[0]["generation"] = Value::from(88);
    assert_eq!(store.get("s", "z").await.unwrap()["generation"], 0);
    store.delete("s".into(), "z".into()).await;
    assert_eq!(first["generation"], 99);
    assert_eq!(values[0]["generation"], 88);
}

#[test]
fn clean_flush_does_not_require_a_blocking_thread() {
    // A busy blocking pool makes the old unconditional spawn_blocking time out.
    // The optimized empty path must finish on the executor without disk access.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    runtime.block_on(async {
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let busy = tokio::task::spawn_blocking(move || {
            started_tx.send(()).unwrap();
            let _ = release_rx.recv();
        });
        started_rx.await.unwrap();
        let dir = directory();
        let store = manual_store(&dir);
        let result = tokio::time::timeout(Duration::from_millis(250), store.flush()).await;
        release_tx.send(()).unwrap();
        busy.await.unwrap();
        result
            .expect("empty flush scheduled blocking work")
            .unwrap();
        assert!(!dir.exists(), "empty flush must not touch disk");
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn get_and_list_with_writers_keep_selected_versions_coherent() {
    let store = Arc::new(in_memory_store());
    for id in 0..32 {
        store
            .set(
                "s".into(),
                format!("k{id:03}"),
                serde_json::json!({"id":id,"generation":0,"payload":"0".repeat(2048)}),
            )
            .await;
    }
    let gate = Arc::new(tokio::sync::Barrier::new(5));
    let mut tasks = tokio::task::JoinSet::new();
    for reader in 0..4 {
        let store = store.clone();
        let gate = gate.clone();
        tasks.spawn(async move {
            gate.wait().await;
            for _ in 0..20 {
                let values = store.list("s").await;
                assert_eq!(values.len(), 32);
                for (id, value) in values.iter().enumerate() {
                    assert_eq!(value["id"], id);
                    let generation = value["generation"].as_u64().unwrap() as u8;
                    assert!(
                        value["payload"]
                            .as_str()
                            .unwrap()
                            .bytes()
                            .all(|b| b == b'0' + generation)
                    );
                }
                let value = store.get("s", &format!("k{reader:03}")).await.unwrap();
                let generation = value["generation"].as_u64().unwrap() as u8;
                assert!(
                    value["payload"]
                        .as_str()
                        .unwrap()
                        .bytes()
                        .all(|b| b == b'0' + generation)
                );
                tokio::task::yield_now().await;
            }
        });
    }
    gate.wait().await;
    for generation in 1..=3 {
        for id in 0..32 {
            store
                .set(
                    "s".into(),
                    format!("k{id:03}"),
                    serde_json::json!({"id":id,"generation":generation,
                "payload":((b'0'+generation as u8) as char).to_string().repeat(2048)}),
                )
                .await;
            tokio::task::yield_now().await;
        }
    }
    while let Some(result) = tasks.join_next().await {
        result.unwrap();
    }
}

// What was owed because a scope went must not remove the file of one that is
// there again.
#[tokio::test]
async fn a_scope_that_is_there_again_before_its_save_is_kept() {
    let dir = directory();
    let store = manual_store(&dir);
    store
        .set("s".into(), "a".into(), serde_json::json!(1))
        .await;
    store.flush().await.unwrap();

    store.delete("s".into(), "a".into()).await;
    store
        .set("s".into(), "b".into(), serde_json::json!(2))
        .await;

    store.flush().await.unwrap();
    assert_eq!(store.list("s").await, vec![Arc::new(serde_json::json!(2))]);
    assert_eq!(read_legacy(&dir, "s")["b"], serde_json::json!(2));
    assert_eq!(
        load_store_from_dir(&dir).0["s"]["b"],
        Arc::new(serde_json::json!(2))
    );
    std::fs::remove_dir_all(dir).unwrap();
}

// The store decides, when it is saved, that a scope with nothing in it has no
// file.
#[tokio::test]
async fn a_save_removes_files_for_empty_and_absent_scopes() {
    let dir = directory();
    let store = manual_store(&dir);
    for scope in ["empty", "absent"] {
        store
            .set(scope.into(), "key".into(), serde_json::json!(scope))
            .await;
    }
    store.flush().await.unwrap();

    {
        let mut guard = store.store.write().await;
        let scope = guard.get_mut("empty").unwrap();
        assert!(scope.shift_remove("key").is_some());
        assert!(scope.is_empty());
        guard.remove("absent");
    }
    {
        let mut dirty = store.owed.lock();
        dirty.insert("empty".into());
        dirty.insert("absent".into());
    }

    store.flush().await.unwrap();
    assert!(!dir.join(index_file_name("empty")).exists());
    assert!(!dir.join(index_file_name("absent")).exists());
    assert!(!load_store_from_dir(&dir).0.contains_key("empty"));
    assert!(!load_store_from_dir(&dir).0.contains_key("absent"));
    assert!(store.list("empty").await.is_empty());
    assert!(store.list("absent").await.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn get_and_list_share_the_same_immutable_record_without_deep_copies() {
    let store = in_memory_store();
    store
        .set(
            "s".into(),
            "k".into(),
            serde_json::json!({"payload":"x".repeat(1024*1024)}),
        )
        .await;
    let get = store.get("s", "k").await.unwrap();
    let list = store.list("s").await;
    {
        let map = store.store.read().await;
        assert!(Arc::ptr_eq(&get, &map["s"]["k"]));
        assert!(Arc::ptr_eq(&get, &list[0]));
        assert_eq!(
            get["payload"].as_str().unwrap().as_ptr(),
            map["s"]["k"]["payload"].as_str().unwrap().as_ptr()
        );
    }
    let weak = Arc::downgrade(&get);
    store.set("s".into(), "k".into(), Value::Null).await;
    assert_eq!(get["payload"].as_str().unwrap().len(), 1024 * 1024);
    assert_eq!(weak.strong_count(), 2);
    drop(list);
    assert_eq!(weak.strong_count(), 1);
    drop(get);
    assert!(weak.upgrade().is_none());
    assert!(store.get("s", "missing").await.is_none());
}

#[tokio::test]
async fn get_crosses_unchanged_sdk_as_original_json_for_every_value_kind() {
    use iii_sdk::iii::IntoAsyncHandler;
    let store = Arc::new(in_memory_store());
    let handler = {
        let store = store.clone();
        (move |key: String| {
            let store = store.clone();
            async move { Ok::<_, iii_sdk::Error>(store.get("s", &key).await) }
        })
        .into_handler()
    };
    let expected = vec![
        Value::Null,
        Value::Bool(true),
        Value::from(18446744073709551615u64),
        serde_json::json!(-4),
        serde_json::json!(1.25),
        serde_json::json!("中文\n\\\""),
        serde_json::json!([1, null, false]),
        serde_json::json!({"a":{"nested":[true]}}),
    ];
    for (i, value) in expected.into_iter().enumerate() {
        store.set("s".into(), i.to_string(), value.clone()).await;
        assert_eq!(
            handler(Value::String(i.to_string()), None).await.unwrap(),
            value
        );
    }
    assert_eq!(
        handler(Value::String("missing".into()), None)
            .await
            .unwrap(),
        Value::Null
    );
    let list = store.list("s").await;
    assert_eq!(
        serde_json::to_value(&list)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        8
    );
    assert_eq!(
        schemars::schema_for!(StateValue).schema,
        schemars::schema_for!(Value).schema
    );
    assert_eq!(
        serde_json::to_value(schemars::schema_for!(Option<StateValue>)).unwrap(),
        serde_json::to_value(schemars::schema_for!(Option<Value>)).unwrap()
    );
    assert_eq!(
        serde_json::to_value(schemars::schema_for!(Vec<StateValue>)).unwrap(),
        serde_json::to_value(schemars::schema_for!(Vec<Value>)).unwrap()
    );
}

#[tokio::test]
async fn shared_removal_preserves_held_snapshot_without_cloning() {
    let store = in_memory_store();
    let value = serde_json::json!({"payload":"x".repeat(1024 * 1024)});
    store.set("s".into(), "k".into(), value.clone()).await;

    let held = store.get("s", "k").await.unwrap();
    let removed = store
        .remove_shared("s".into(), "k".into())
        .await
        .result
        .expect("existing key must be removed");

    assert!(Arc::ptr_eq(&held, &removed));
    assert_eq!(held.as_ref(), &value);
    assert!(store.get("s", "k").await.is_none());
    assert!(
        store
            .remove_shared("s".into(), "missing".into())
            .await
            .is_none()
    );
}

#[tokio::test]
async fn delete_can_return_its_shared_pre_delete_value_with_unchanged_event_fields() {
    let store = in_memory_store();
    let expected = serde_json::json!({"payload":"x".repeat(65536)});
    store.set("s".into(), "k".into(), expected.clone()).await;
    let before = store.get("s", "k").await;
    drop(store.delete("s".into(), "k".into()).await);
    assert_eq!(serde_json::to_value(&before).unwrap(), expected);
    let event = crate::structs::StateEventData {
        message_type: "state".into(),
        event_type: crate::structs::StateEventType::Deleted,
        scope: "s".into(),
        key: "k".into(),
        old_value: before.as_deref().cloned(),
        new_value: Value::Null,
        writer: None,
        order: None,
    };
    assert_eq!(serde_json::to_value(event).unwrap()["old_value"], expected);
}

/// The state page deletes a scope by deleting its keys; the scope must then
/// leave `list_groups` right away, not only after a restart reloads disk.
#[tokio::test]
async fn deleting_the_last_key_drops_the_scope_from_list_groups() {
    let store = in_memory_store();
    store
        .set("gone".into(), "a".into(), serde_json::json!(1))
        .await;
    store
        .set("gone".into(), "b".into(), serde_json::json!(2))
        .await;
    store
        .set("kept".into(), "x".into(), serde_json::json!(3))
        .await;

    drop(store.delete("gone".into(), "a".into()).await);
    let mut groups = store.list_groups().await;
    groups.sort();
    assert_eq!(groups, vec!["gone".to_string(), "kept".to_string()]);

    drop(store.delete("gone".into(), "b".into()).await);
    assert_eq!(store.list_groups().await, vec!["kept".to_string()]);
    assert!(store.list_keys("gone").await.is_empty());

    // Writing again recreates it.
    store
        .set("gone".into(), "c".into(), serde_json::json!(4))
        .await;
    let mut groups = store.list_groups().await;
    groups.sort();
    assert_eq!(groups, vec!["gone".to_string(), "kept".to_string()]);
}

// A directory where the scope file belongs makes the final rename fail.
fn block_scope_file(dir: &Path, index: &str) -> PathBuf {
    let blocker = dir.join(index_file_name(index));
    std::fs::create_dir_all(blocker.join("blocker")).unwrap();
    blocker
}

#[test]
fn failed_persist_removes_the_temporary_file() {
    let dir = directory();
    block_scope_file(&dir, "s");
    let scope: Scope = IndexMap::from([("k".to_string(), Arc::new(Value::Bool(true)))]);
    let error = persist_index_to_disk(&dir, "s", &scope).unwrap_err();
    assert!(format!("{error:#}").contains("scope JSON"));
    assert!(!dir.join(format!("{}.tmp", index_file_name("s"))).exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn failing_scope_backs_off_until_the_shutdown_flush() {
    let dir = directory();
    let blocker = block_scope_file(&dir, "s");
    let store = manual_store(&dir);
    store.set("s".into(), "k".into(), Value::Bool(true)).await;
    let writer = store.writer().unwrap();
    let tick = || writer.flush_dirty(false);
    assert!(tick().await.is_err());
    assert_eq!(lock_backoff(&store.backoff)["s"].failures, 1);
    // The next tick is inside the backoff window: nothing is written or counted.
    assert!(tick().await.is_ok());
    assert_eq!(lock_backoff(&store.backoff)["s"].failures, 1);
    assert!(store.owed.lock().contains("s"));
    // The shutdown flush ignores the backoff.
    assert!(store.flush().await.is_err());
    assert_eq!(lock_backoff(&store.backoff)["s"].failures, 2);
    std::fs::remove_dir_all(blocker).unwrap();
    store.flush().await.unwrap();
    assert!(lock_backoff(&store.backoff).is_empty());
    assert!(store.owed.lock().is_empty());
    assert_eq!(*load_store_from_dir(&dir).0["s"]["k"], Value::Bool(true));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn retry_delay_doubles_up_to_the_cap() {
    assert_eq!(retry_delay(1), RETRY_BASE_DELAY);
    assert_eq!(retry_delay(2), RETRY_BASE_DELAY * 2);
    assert_eq!(retry_delay(u32::MAX), RETRY_MAX_DELAY);
}

/// Every path the store synced, in order, whatever thread did it. A test reads
/// its own directory's.
static SYNCED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
/// Paths whose sync fails, as on a disk that reports an I/O error.
static FAIL_SYNC: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
/// Directories on a slow disk: how long each sync in them takes.
static SLOW_SYNC: std::sync::Mutex<Vec<(PathBuf, Duration)>> = std::sync::Mutex::new(Vec::new());
/// The slow syncs that began.
static ASLEEP: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
/// Directories of it whose files are quick: only their own sync is slow.
static NOT_SLOW: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

thread_local! {
    /// The system gives this thread no other: how many it still does.
    static THREADS: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
}

pub(super) fn on_thread() -> std::io::Result<()> {
    let left = THREADS.get();
    if left == 0 {
        return Err(std::io::Error::other("test: no more threads"));
    }
    THREADS.set(left - 1);
    Ok(())
}

pub(super) fn on_sync(path: &Path) -> std::io::Result<()> {
    let slow = SLOW_SYNC
        .lock()
        .unwrap()
        .iter()
        .find_map(|(dir, takes)| path.starts_with(dir).then_some(*takes));
    let quick = |dir: &PathBuf| path != dir && path.starts_with(dir);
    if let Some(takes) = slow
        && !NOT_SLOW.lock().unwrap().iter().any(quick)
    {
        ASLEEP.lock().unwrap().push(path.to_path_buf());
        std::thread::sleep(takes);
    }
    if FAIL_SYNC.lock().unwrap().iter().any(|fail| fail == path) {
        return Err(std::io::Error::other("test sync failure"));
    }
    SYNCED.lock().unwrap().push(path.to_path_buf());
    Ok(())
}

/// What was synced in `dir` since the last call: file names, and `""` for the
/// directory itself. The files of a save are synced side by side: they come by
/// name.
fn take_synced(dir: &Path) -> Vec<String> {
    let mut taken = take_synced_as_it_was(dir);
    for files in taken.split_mut(String::is_empty) {
        files.sort();
    }
    taken
}

fn take_synced_as_it_was(dir: &Path) -> Vec<String> {
    let mut taken = Vec::new();
    SYNCED
        .lock()
        .unwrap()
        .retain(|path| match path.strip_prefix(dir) {
            Ok(name) => {
                taken.push(name.to_string_lossy().into_owned());
                false
            }
            Err(_) => true,
        });
    taken
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn every_save_syncs_its_files_and_then_their_directory() {
    let dir = directory();
    let store = manual_store(&dir);
    let write = |scope: &str, n: i32| store.set(scope.into(), "k".into(), serde_json::json!(n));

    write("jobs", 1).await;
    store.flush().await.unwrap();
    // And the last place given, with the scopes (see `crate::order`).
    assert_eq!(take_synced(&dir), ["jobs.bin.tmp", "last-order.tmp", ""]);
    // Nothing changed since.
    store.flush().await.unwrap();
    assert!(take_synced(&dir).is_empty());

    // Its file is on the disk already, and nothing says that its name is.
    store.flush_durable("jobs").await.unwrap();
    assert_eq!(take_synced(&dir), [""]);

    // It writes its own scope and leaves the others to the save loop.
    write("jobs", 2).await;
    write("other", 2).await;
    store.flush_durable("jobs").await.unwrap();
    assert_eq!(take_synced(&dir), ["jobs.bin.tmp", "last-order.tmp", ""]);
    assert_eq!(load_order(&dir), store.order.last());
    assert_eq!(read_legacy(&dir, "jobs")["k"], serde_json::json!(2));
    assert!(store.owed.lock().contains("other"));

    // A deleted scope has no file to sync: its removal is a name too.
    store.delete("jobs".into(), "k".into()).await;
    store.flush_durable("jobs").await.unwrap();
    assert_eq!(take_synced(&dir), ["last-order.tmp", ""]);
    assert!(!dir.join(index_file_name("jobs")).exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_sync_keeps_the_old_file_and_fails_the_durable_flush() {
    let dir = directory();
    let store = manual_store(&dir);
    store.set("s".into(), "k".into(), Value::Bool(false)).await;
    store.flush_durable("s").await.unwrap();

    let temp = dir.join("s.bin.tmp");
    FAIL_SYNC.lock().unwrap().push(temp.clone());
    store.set("s".into(), "k".into(), Value::Bool(true)).await;
    assert!(store.flush_durable("s").await.is_err());
    assert_eq!(
        read_legacy(&dir, "s")["k"],
        Value::Bool(false),
        "synced before the rename: the last good file is still there"
    );
    assert!(!temp.exists());
    assert!(store.owed.lock().contains("s"), "retried later");
    assert!(store.flush().await.is_err(), "a plain save says so too");

    FAIL_SYNC.lock().unwrap().retain(|fail| *fail != temp);
    store.flush_durable("s").await.unwrap();
    assert_eq!(read_legacy(&dir, "s")["k"], Value::Bool(true));
    std::fs::remove_dir_all(dir).unwrap();
}

/// The scopes are saved then: only the place is left to try again.
#[tokio::test(flavor = "multi_thread")]
async fn a_save_says_that_the_last_place_was_not_kept_and_tries_again() {
    let dir = directory();
    let store = manual_store(&dir);
    let temp = dir.join(format!("{ORDER_FILE}.tmp"));
    FAIL_SYNC.lock().unwrap().push(temp.clone());
    store.set("s".into(), "k".into(), Value::Bool(true)).await;
    assert!(store.flush().await.is_err());
    assert_eq!(read_legacy(&dir, "s")["k"], Value::Bool(true));
    assert!(store.owed.lock().is_empty());
    assert_eq!(load_order(&dir), 0);
    // Whoever asks for a scope to be durable is told of that scope.
    store.flush_durable("s").await.unwrap();
    FAIL_SYNC.lock().unwrap().retain(|fail| *fail != temp);
    store.flush().await.unwrap();
    assert_eq!(load_order(&dir), store.order.last());
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_flush_fails_when_its_directory_cannot_be_synced() {
    let dir = directory();
    let store = manual_store(&dir);
    FAIL_SYNC.lock().unwrap().push(dir.clone());
    store.set("s".into(), "k".into(), Value::Bool(false)).await;
    assert!(store.flush().await.is_err(), "a plain save says so too");
    // The next one, as the worker stops, still owes the names.
    assert!(store.owed.lock().is_empty());
    assert!(store.flush().await.is_err());
    store.set("s".into(), "k".into(), Value::Bool(true)).await;
    assert!(store.flush_durable("s").await.is_err());
    // The file is written and nothing is dirty. A retry must fail all the same.
    assert!(store.owed.lock().is_empty());
    assert!(store.flush_durable("s").await.is_err());
    FAIL_SYNC.lock().unwrap().retain(|fail| *fail != dir);
    store.flush_durable("s").await.unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

/// What a save owes besides its scopes waits like they do, and holds none back.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_last_place_and_the_directory_back_off_too() {
    let dir = directory();
    let store = manual_store(&dir);
    let writer = store.writer().unwrap();
    let tick = || writer.flush_dirty(false);
    let failures = |retry: &Retry| retry.lock().map_or(0, |retry| retry.failures);
    let kept = || {
        (
            failures(&store.order_retry),
            failures(&store.names.retry),
            load_order(&dir) == store.order.last(),
        )
    };
    let failing = [dir.join(format!("{ORDER_FILE}.tmp")), dir.clone()];
    FAIL_SYNC.lock().unwrap().extend(failing.clone());
    store.set("s".into(), "k".into(), Value::Bool(false)).await;
    assert!(tick().await.is_err());
    assert_eq!(kept(), (1, 1, false));
    // The ticks after it are inside the backoff: idle ones, and ones with a scope to save.
    assert!(tick().await.is_ok());
    store.set("s".into(), "k".into(), Value::Bool(true)).await;
    assert!(tick().await.is_ok());
    assert_eq!(read_legacy(&dir, "s")["k"], Value::Bool(true));
    assert_eq!(kept(), (1, 1, false));
    // A durable write waits for no backoff, and neither does the stop.
    assert!(store.flush_durable("s").await.is_err());
    assert_eq!(kept(), (2, 2, false));
    assert!(store.flush().await.is_err());
    assert_eq!(kept(), (3, 3, false));
    // Once due, a tick tries again, though nothing was written since.
    FAIL_SYNC
        .lock()
        .unwrap()
        .retain(|fail| !failing.contains(fail));
    assert!(tick().await.is_ok());
    assert_eq!(kept(), (3, 3, false));
    for retry in [&store.order_retry, &store.names.retry] {
        retry.lock().as_mut().unwrap().next_attempt = std::time::Instant::now();
    }
    tick().await.unwrap();
    assert_eq!(kept(), (0, 0, true));
    assert!(!store.names.are_owed());
    std::fs::remove_dir_all(dir).unwrap();
}

async fn fill(store: &KvStore, scopes: usize) {
    for n in 0..scopes {
        store
            .set(format!("s{n:04}"), "k".into(), serde_json::json!(n))
            .await;
    }
}

/// A save of many scopes goes batch by batch. A durable flush asked for
/// meanwhile goes next, not after all of them.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_durable_flush_does_not_wait_for_a_whole_save() {
    let dir = directory();
    let store = Arc::new(manual_store(&dir));
    let scopes = BATCH_SCOPES * 3;
    fill(&store, scopes).await;
    // Hold data access: the save is in flight on its first scope.
    let blocked = store.store.write().await;
    let save = {
        let store = store.clone();
        tokio::spawn(async move { store.flush().await })
    };
    while store.owed.lock().len() == scopes {
        tokio::task::yield_now().await;
    }
    // The save goes over the dirty map in its order: the last one is far off.
    let urgent = store.owed.lock().iter().last().unwrap().clone();
    let mut durable = Box::pin(store.flush_durable(&urgent));
    // Polled once: it is now next in line for the lock.
    assert!(
        tokio::time::timeout(Duration::from_millis(5), &mut durable)
            .await
            .is_err()
    );
    drop(blocked);
    durable.await.unwrap();
    save.await.unwrap().unwrap();

    let synced = take_synced_as_it_was(&dir);
    let files: Vec<_> = synced.iter().filter(|name| !name.is_empty()).collect();
    // The scopes and the last place given.
    assert_eq!(files.len(), scopes + 1);
    assert_eq!(
        *files[BATCH_SCOPES + 1],
        format!("{urgent}.bin.tmp"),
        "right after the batch in flight and the last place"
    );
    // The directory for each of the two.
    assert_eq!(synced.len(), files.len() + 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_batch_ends_past_its_bytes() {
    let dir = directory();
    let store = manual_store(&dir);
    let large = Arc::new(Value::String("a".repeat(BATCH_BYTES / 2)));
    for scope in ["a", "b", "c"] {
        let values = IndexMap::from([("k".to_string(), Arc::clone(&large))]);
        store.store.blocking_write().insert(scope.into(), values);
        store.owed.lock().insert(scope.into());
    }
    let mut left = ["a", "b", "c"].map(String::from).into_iter();
    let writer = store.writer().unwrap();
    let written = writer.flush_batch(&mut left, true);
    assert_eq!((written.failed, written.unsynced), (0, 0));
    assert_eq!(left.len(), 1);
    assert_eq!(store.owed.lock().len(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn one_failed_sync_among_many_keeps_only_its_old_file() {
    let dir = directory();
    let store = manual_store(&dir);
    fill(&store, 20).await;
    let temp = dir.join("s0007.bin.tmp");
    FAIL_SYNC.lock().unwrap().push(temp.clone());
    assert!(store.flush().await.is_err());
    FAIL_SYNC.lock().unwrap().retain(|fail| *fail != temp);
    assert_eq!(load_store_from_dir(&dir).0.len(), 19);
    assert!(!temp.exists());
    assert!(store.owed.lock().iter().eq(["s0007"]), "retried later");
    std::fs::remove_dir_all(dir).unwrap();
}

/// 20 ms a sync is a fast hard disk: one after the other, 200 scopes take 4 s.
#[tokio::test(flavor = "multi_thread")]
async fn the_files_of_a_save_are_synced_side_by_side() {
    let dir = directory();
    let store = manual_store(&dir);
    SLOW_SYNC
        .lock()
        .unwrap()
        .push((dir.clone(), Duration::from_millis(20)));
    fill(&store, 200).await;
    let started = std::time::Instant::now();
    store.flush().await.unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(
        take_synced(&dir).len(),
        200 + 1 + usize::from(cfg!(unix)),
        "and the last place given, and the directory where one can be synced"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// A disk that does not answer: what is in flight and all that waits behind it
/// is written before the stop's time is up, and nothing is called durable.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_writes_everything_though_the_disk_does_not_answer() {
    let dir = directory();
    let store = Arc::new(manual_store(&dir));
    SLOW_SYNC
        .lock()
        .unwrap()
        .push((dir.clone(), Duration::from_secs(600)));
    let scopes = BATCH_SCOPES * 3;
    fill(&store, scopes).await;
    let save = {
        let store = store.clone();
        tokio::spawn(async move { store.flush().await })
    };
    while store.flush_lock.try_lock().is_ok() {
        tokio::task::yield_now().await;
    }
    let started = std::time::Instant::now();
    store
        .stop_by
        .set(started + Duration::from_millis(300))
        .unwrap();
    store.flush_to_stop().await.unwrap();
    save.await.unwrap().unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    let saved = load_store_from_dir(&dir).0;
    assert_eq!(saved.len(), scopes);
    assert_eq!(*saved["s0100"]["k"], serde_json::json!(100));
    assert!(
        store.flush_durable("s0100").await.is_err(),
        "written, and still not known to be on the disk"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// The stop is asked for while the last place given, or the directory, is on
/// its way to a disk that does not answer: neither holds it.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_does_not_wait_for_the_last_place_nor_the_directory() {
    let slow = [format!("{ORDER_FILE}.tmp"), String::new()];
    // Windows waits for no directory.
    for slow in &slow[..1 + usize::from(cfg!(unix))] {
        let dir = directory();
        let store = Arc::new(manual_store(&dir));
        store.set("s".into(), "k".into(), Value::Bool(true)).await;
        let path = if slow.is_empty() {
            // Only the directory: its files are quick.
            NOT_SLOW.lock().unwrap().push(dir.clone());
            dir.clone()
        } else {
            dir.join(slow)
        };
        SLOW_SYNC
            .lock()
            .unwrap()
            .push((path.clone(), Duration::from_secs(600)));
        let save = {
            let store = store.clone();
            tokio::spawn(async move { store.flush().await })
        };
        while !ASLEEP.lock().unwrap().contains(&path) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        store
            .set("late".into(), "k".into(), Value::Bool(true))
            .await;
        let started = std::time::Instant::now();
        store
            .stop_by
            .set(started + Duration::from_millis(300))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), store.flush_to_stop())
            .await
            .expect("the stop does not wait for the disk")
            .unwrap();
        save.await.unwrap().unwrap();
        assert_eq!(load_store_from_dir(&dir).0.len(), 2);
        assert_eq!(load_order(&dir), store.order.last());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// With a single thread every file is still synced. With none a save fails and
/// the last good files stay; a stop writes them all the same.
#[test]
fn a_system_without_threads_loses_no_good_file() {
    for (threads, stops) in [(1, false), (0, false), (0, true)] {
        let dir = directory();
        let store = manual_store(&dir);
        let write = |value: i32| {
            for scope in ["a", "b", "c"] {
                let values = IndexMap::from([("k".to_string(), Arc::new(value.into()))]);
                store.store.blocking_write().insert(scope.into(), values);
                store.owed.lock().insert(scope.into());
            }
            store.order.of_change(clock());
        };
        let save = || {
            let mut left = ["a", "b", "c"].map(String::from).into_iter();
            store.writer().unwrap().flush_batch(&mut left, true)
        };
        write(1);
        save();
        let kept = load_order(&dir);
        take_synced(&dir);

        write(2);
        if stops {
            let soon = std::time::Instant::now() + Duration::from_secs(5);
            store.stop_by.set(soon).unwrap();
        }
        THREADS.set(threads);
        let written = save();
        THREADS.set(usize::MAX);
        let there = load_store_from_dir(&dir).0;
        let on_disk = |value: i32| there.values().all(|scope| *scope["k"] == value);
        let owed = store.owed.lock().len();
        let synced = take_synced(&dir).len();
        if threads == 1 {
            assert_eq!((written, owed, synced), (Flushed::default(), 0, 4));
            assert!(on_disk(2) && load_order(&dir) == store.order.last());
        } else if stops {
            assert_eq!((written.failed, written.unsynced, owed), (0, 3, 3));
            assert!(on_disk(2) && load_order(&dir) == store.order.last());
            assert!(store.writer().unwrap().is_order_ahead(), "still owed");
        } else {
            assert_eq!((written.failed, written.order_failed, owed), (3, true, 3));
            assert!(on_disk(1) && load_order(&dir) == kept);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// A durable flush syncs the directory with the lock let go: until that is
/// over, another save must not take its own names for synced.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn names_are_owed_until_a_sync_of_them_is_over() {
    let dir = directory();
    let store = Arc::new(manual_store(&dir));
    NOT_SLOW.lock().unwrap().push(dir.clone());
    SLOW_SYNC
        .lock()
        .unwrap()
        .push((dir.clone(), Duration::from_millis(500)));
    store.set("s".into(), "k".into(), Value::Bool(true)).await;
    let durable = {
        let store = store.clone();
        tokio::spawn(async move { store.flush_durable("s").await })
    };
    while !ASLEEP.lock().unwrap().contains(&dir) {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert!(store.names.are_owed());
    store.flush().await.unwrap();
    assert_eq!(
        take_synced(&dir)
            .iter()
            .filter(|name| name.is_empty())
            .count(),
        2,
        "the save has a sync of its own"
    );
    durable.await.unwrap().unwrap();
    assert!(!store.names.are_owed());
    std::fs::remove_dir_all(dir).unwrap();
}

/// What saving costs on a real disk; `STATE_BENCH_DIR` must not be a tmpfs.
/// `cargo test --release --lib bench_save -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, not a check"]
async fn bench_save() {
    async fn dirty(store: &KvStore, scopes: usize, round: usize) {
        for scope in 0..scopes {
            for key in 0..10 {
                let value = serde_json::json!({"round": round, "note": "x".repeat(200)});
                store
                    .set(format!("s{scope}"), format!("k{key}"), value)
                    .await;
            }
        }
    }
    fn report(what: &str, mut samples: Vec<Duration>) {
        samples.sort_unstable();
        let millis = |index: usize| samples[index].as_secs_f64() * 1000.0;
        let (median, max) = (millis(samples.len() / 2), millis(samples.len() - 1));
        println!("{what}: median {median:.2} ms, max {max:.2} ms");
    }
    let root = std::env::var("STATE_BENCH_DIR").expect("STATE_BENCH_DIR");
    let dir = Path::new(&root).join(uuid::Uuid::new_v4().to_string());
    let store = Arc::new(manual_store(&dir));

    let (mut save, mut alone, mut among, mut during) = (vec![], vec![], vec![], vec![]);
    for round in 0..15 {
        dirty(&store, 150, round).await;
        let started = std::time::Instant::now();
        store.flush().await.unwrap();
        save.push(started.elapsed());

        dirty(&store, 1, round).await;
        let started = std::time::Instant::now();
        store.flush_durable("s0").await.unwrap();
        alone.push(started.elapsed());

        dirty(&store, 150, round).await;
        let started = std::time::Instant::now();
        store.flush_durable("s0").await.unwrap();
        among.push(started.elapsed());

        dirty(&store, 150, round).await;
        let saving = {
            let store = store.clone();
            tokio::spawn(async move { store.flush().await })
        };
        tokio::time::sleep(Duration::from_millis(2)).await;
        let started = std::time::Instant::now();
        store.flush_durable("s149").await.unwrap();
        during.push(started.elapsed());
        saving.await.unwrap().unwrap();
    }
    report("save of 150 scopes", save);
    report("durable flush, nothing else dirty", alone);
    report("durable flush, 150 scopes dirty", among);
    report("durable flush, during a save of 150", during);
    for scopes in [500, 3_000] {
        let (mut save, mut during) = (vec![], vec![]);
        for round in 0..5 {
            dirty(&store, scopes, round).await;
            let started = std::time::Instant::now();
            store.flush().await.unwrap();
            save.push(started.elapsed());

            dirty(&store, scopes, round).await;
            let saving = {
                let store = store.clone();
                tokio::spawn(async move { store.flush().await })
            };
            tokio::time::sleep(Duration::from_millis(2)).await;
            let started = std::time::Instant::now();
            store.flush_durable("s149").await.unwrap();
            during.push(started.elapsed());
            saving.await.unwrap().unwrap();
        }
        report(&format!("save of {scopes} scopes"), save);
        report(&format!("durable flush, during a save of {scopes}"), during);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

// Needs about 4 GiB of RAM: run with `cargo test --release -- --ignored`.
#[test]
#[ignore = "allocates a scope larger than 1 GiB"]
fn scope_over_one_gib_persists_and_loads() {
    let dir = directory();
    let value_len = disk_format::LEGACY_MAX_JSON_BYTES;
    let scope: Scope = IndexMap::from([(
        "k".to_string(),
        Arc::new(Value::String("a".repeat(value_len))),
    )]);
    persist_index_to_disk(&dir, "big", &scope).unwrap();
    drop(scope);
    let file = std::fs::read(dir.join(index_file_name("big"))).unwrap();
    assert_eq!(file[..8], disk_format::MAGIC);
    drop(file);
    let loaded = load_store_from_dir(&dir).0;
    assert_eq!(loaded["big"]["k"].as_str().map(str::len), Some(value_len));
    std::fs::remove_dir_all(dir).unwrap();
}

/// The names that had no file of their own before, each with a value of its own.
#[tokio::test]
async fn every_scope_comes_back_whatever_its_name() {
    let dir = directory();
    let names = [
        String::new(),
        ".".to_owned(),
        "..".to_owned(),
        "last-order".to_owned(),
        "a/b\\c:d*e?".to_owned(),
        "Session".to_owned(),
        "session".to_owned(),
        "SESSION".to_owned(),
        "é".repeat(60),
        "É".repeat(60),
        "x".repeat(247),
        "x".repeat(248),
        "x".repeat(5000),
        "7".to_owned(),
        "7.scope".to_owned(),
    ];
    for round in 0..3 {
        let store = KvStore::new(Some(serde_json::json!({ "file_path": dir })));
        for (at, name) in names.iter().enumerate() {
            let held = store.get(name, "k").await;
            let was = (round > 0).then(|| Arc::new(serde_json::json!([round - 1, at])));
            assert_eq!(held, was, "round {round}: {name:?}");
            let value = serde_json::json!([round, at]);
            store.set(name.clone(), "k".to_owned(), value).await;
        }
        store.flush().await.unwrap();
    }
    // On a disk to which `a` and `A` are the same, no two of them are one file.
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let count = files.len();
    files.sort();
    files.dedup();
    assert_eq!((files.len(), count), (names.len() + 1, names.len() + 1));

    // And they go, one by one, without taking another one with them.
    let store = KvStore::new(Some(serde_json::json!({ "file_path": dir })));
    for name in &names {
        store.delete(name.clone(), "k".to_owned()).await;
        store.flush().await.unwrap();
        assert!(!load_store_from_dir(&dir).0.contains_key(name));
    }
    assert!(load_store_from_dir(&dir).0.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

/// A file that an older worker wrote for the scope with an empty name, which it never read.
#[test]
fn the_file_of_the_empty_name_is_read_again() {
    let dir = directory();
    std::fs::create_dir_all(&dir).unwrap();
    let scope = Scope::from([("k".to_owned(), Arc::new(Value::Bool(true)))]);
    persist_index_to_disk(&dir, "", &scope).unwrap();
    assert!(dir.join(".bin").is_file());
    assert_eq!(load_store_from_dir(&dir).0[""], scope);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A power cut can undo the removal of one file of a scope after the scope got another one.
#[test]
fn of_two_files_of_one_scope_the_newer_one_counts() {
    let dir = directory();
    std::fs::create_dir_all(&dir).unwrap();
    let scope = |value: bool| Scope::from([("k".to_owned(), Arc::new(Value::Bool(value)))]);
    for newer in [File::Named, File::Numbered(3)] {
        let older = match newer {
            File::Named => File::Numbered(3),
            File::Numbered(_) => File::Named,
        };
        for (file, value) in [(older, false), (newer, true)] {
            let pending = write_temp_file(&dir, "s", file, &scope(value)).unwrap();
            pending.temp.publish().unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        let (store, taken) = load_store_from_dir(&dir);
        assert_eq!(store["s"], scope(true));
        assert_eq!(taken.of("s"), Some(newer));
        // The older one does not come back when the newer one goes.
        std::fs::remove_file(dir.join(file_name("s", newer))).unwrap();
        assert!(load_store_from_dir(&dir).0.is_empty());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// What `proofs/Disk.lean` proves, on the real disk: whenever a worker is gone, each scope comes back
/// as it was at some moment, and one that was not owed comes back as it is.
#[test]
fn whenever_it_stops_each_scope_is_whole_and_what_is_missing_was_owed() {
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = move |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    let runtime = tokio::runtime::Builder::new_multi_thread().build().unwrap();
    let names = ["a", "A", "b", "", "é"];
    for _ in 0..60 {
        let dir = directory();
        let store = Arc::new(manual_store(&dir));
        // Every content that each scope had, the first one first.
        let mut past: HashMap<&str, Vec<Option<Scope>>> =
            names.iter().map(|name| (*name, vec![None])).collect();
        for step in 0..random(60) {
            let name = names[random(names.len() as u64) as usize];
            let key = format!("k{}", random(2));
            runtime.block_on(async {
                match random(4) {
                    0 => drop(store.delete(name.to_owned(), key).await),
                    1 => {
                        // A save beside the next changes.
                        let store = Arc::clone(&store);
                        drop(tokio::spawn(async move { store.flush().await }));
                    }
                    _ => {
                        let value = Value::from(step);
                        store.set(name.to_owned(), key, value).await;
                    }
                }
            });
            let now = runtime.block_on(async { store.store.read().await.get(name).cloned() });
            past.get_mut(name).unwrap().push(now);
        }
        // The worker is gone here: only the disk is left, with a save perhaps halfway.
        let guard = runtime.block_on(Arc::clone(&store.flush_lock).lock_owned());
        let owed = store.owed.lock().clone();
        let back = load_store_from_dir(&dir).0;
        for name in names {
            let held = back.get(name).cloned();
            assert!(past[name].contains(&held), "{name:?} came back as {held:?}");
            if !owed.contains(name) {
                assert_eq!(&held, past[name].last().unwrap(), "{name:?} was not owed");
            }
        }
        drop(guard);
        runtime.block_on(store.flush()).unwrap();
        let back = load_store_from_dir(&dir).0;
        for name in names {
            assert_eq!(&back.get(name).cloned(), past[name].last().unwrap());
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
