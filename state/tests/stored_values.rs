//! What `state` stores is there after a restart: written by the file adapter,
//! and read by a new one, as when the worker starts.

use std::path::Path;

use iii_helpers::stream::UpdateOp;
use iii_state::adapters::{CompareAndSetOutcome::Swapped, KvStoreAdapter, StateAdapter};
use iii_state::barrier::{BARRIER_SCOPE, BarrierConfig, Expect};
use iii_state::update_ops::MAX_STORED_DEPTH;
use serde_json::{Value, json};

const RESERVED_KEY: &str = "$serde_json::private::RawValue";

fn open(dir: &Path) -> KvStoreAdapter {
    KvStoreAdapter::new(Some(json!({
        "store_method": "file_based", "file_path": dir, "save_interval_ms": 3_600_000,
    })))
}

/// Every scope, key and value.
async fn everything(adapter: &KvStoreAdapter) -> Vec<(String, String, Value)> {
    let mut all = Vec::new();
    for scope in adapter.list_groups().await.unwrap() {
        for key in adapter.list_keys(&scope).await.unwrap() {
            let value = adapter.get(&scope, &key).await.unwrap().unwrap();
            all.push((scope.clone(), key, value.as_ref().clone()));
        }
    }
    all.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    all
}

async fn after_a_restart(adapter: &KvStoreAdapter, dir: &Path) -> Vec<(String, String, Value)> {
    for scope in ["s", BARRIER_SCOPE] {
        adapter.flush_durable(scope).await.unwrap();
    }
    everything(&open(dir)).await
}

async fn arrive(adapter: &KvStoreAdapter, key: &str, value: Value) -> anyhow::Result<()> {
    let barrier = BarrierConfig {
        id: "join".into(),
        expect: Expect::Count(1_000),
        key_from: None,
        carry: Some("/value".into()),
    };
    let event = json!({ "key": key, "value": value });
    let arrived = adapter.barrier_arrive(BARRIER_SCOPE, "join", &barrier, &event);
    arrived.await.map(drop)
}

fn nested(depth: usize) -> Value {
    (0..depth).fold(json!(1), |inner, _| json!([inner]))
}

/// Xorshift: the same values at each run.
struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % end as u64) as usize
    }

    fn key(&mut self) -> &'static str {
        match self.below(200) {
            0 => RESERVED_KEY,
            // `!` comes before the reserved one in a file.
            n => ["a", "b", "!", "é\"\\\n", "$serde_json"][n % 5],
        }
    }

    /// Shallow as a rule, else about as deep as the limit.
    fn value(&mut self) -> Value {
        let depth = match self.below(4) {
            0 => MAX_STORED_DEPTH - 36 + self.below(40),
            _ => self.below(4),
        };
        let inner = [json!(null), json!(u64::MAX), json!(-0.25), json!("中\"[{")];
        let inner = inner[self.below(4)].clone();
        (0..depth).fold(inner, |value, _| match self.below(3) {
            0 => json!([1, value]),
            1 => json!({ self.key(): value }),
            _ => json!({ "!": true, "a": value }),
        })
    }

    fn op(&mut self) -> UpdateOp {
        let path: Vec<_> = (0..1 + self.below(32)).map(|_| self.key()).collect();
        match self.below(5) {
            0 => UpdateOp::set(self.key(), self.value()),
            1 => UpdateOp::remove(self.key()),
            2 => UpdateOp::merge_at(path[0], json!({ self.key(): 1 })),
            _ => UpdateOp::append_at_path(path, self.value()),
        }
    }
}

#[tokio::test]
async fn what_is_accepted_is_read_back_after_a_restart() {
    let dir = std::env::temp_dir().join(format!("state-stored-{}", uuid::Uuid::new_v4()));
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let (mut accepted, mut deep, mut reserved) = (0, 0, 0);
    for _ in 0..20 {
        let adapter = open(&dir);
        for _ in 0..100 {
            let key = random.key();
            let result = if random.below(3) == 0 {
                arrive(&adapter, key, random.value()).await
            } else {
                let ops = (0..=random.below(3)).map(|_| random.op()).collect();
                adapter.update("s", key, ops).await.map(drop)
            };
            match result.map_err(|e| e.to_string()) {
                Ok(()) => accepted += 1,
                Err(e) if e.contains("at most 122") => deep += 1,
                Err(e) if e.contains(RESERVED_KEY) => reserved += 1,
                Err(e) => panic!("{e}"),
            }
        }
        let written = everything(&adapter).await;
        assert_eq!(after_a_restart(&adapter, &dir).await, written);
    }
    let seen = format!("{accepted} accepted, {deep} too deep, {reserved} with the key");
    println!("{seen}");
    assert!(accepted > 500 && deep > 100 && reserved > 100, "{seen}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn the_limit_holds_for_what_is_left_stored() {
    let dir = std::env::temp_dir().join(format!("state-stored-{}", uuid::Uuid::new_v4()));
    let adapter = open(&dir);
    // The path puts 32 levels around the value, and the append one more.
    let deep = |depth| UpdateOp::append_at_path(["a"; 32], nested(depth - 33));
    let fits = vec![deep(MAX_STORED_DEPTH)];
    adapter.update("s", "k", fits).await.unwrap();
    // `arrived` and the barrier itself are two levels around what it carries.
    let fits = nested(MAX_STORED_DEPTH - 2);
    arrive(&adapter, "a", fits).await.unwrap();
    let written = everything(&adapter).await;

    let too_deep = || vec![deep(MAX_STORED_DEPTH + 1)];
    adapter.update("s", "k", too_deep()).await.unwrap_err();
    // A scope that was not there is not left behind.
    adapter.update("new", "k", too_deep()).await.unwrap_err();
    let too_deep = nested(MAX_STORED_DEPTH - 1);
    arrive(&adapter, "b", too_deep).await.unwrap_err();
    arrive(&adapter, RESERVED_KEY, json!(1)).await.unwrap_err();
    // Not the first key when it comes, but the first after the next op.
    let ops = vec![
        UpdateOp::set("", json!({ "!": 1, RESERVED_KEY: 1 })),
        UpdateOp::remove("!"),
    ];
    adapter.update("s", "k", ops).await.unwrap_err();
    assert_eq!(everything(&adapter).await, written);
    assert_eq!(after_a_restart(&adapter, &dir).await, written);

    // What a later op took away does not count.
    let ops = vec![deep(MAX_STORED_DEPTH + 1), UpdateOp::remove("a")];
    adapter.update("s", "k", ops).await.unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

/// Values that `write` refuses, then one at the limit that it stores.
async fn round_trip(write: impl AsyncFn(&KvStoreAdapter, Value) -> anyhow::Result<()>) {
    let dir = std::env::temp_dir().join(format!("state-stored-{}", uuid::Uuid::new_v4()));
    let adapter = open(&dir);
    adapter.set("s", "other", json!("kept")).await.unwrap();
    let written = everything(&adapter).await;
    for refused in [
        nested(MAX_STORED_DEPTH + 1),
        json!([{ "!": 1, RESERVED_KEY: 1 }]),
    ] {
        write(&adapter, refused).await.unwrap_err();
    }
    assert_eq!(everything(&adapter).await, written);

    write(&adapter, nested(MAX_STORED_DEPTH)).await.unwrap();
    let written = everything(&adapter).await;
    assert_eq!(written.len(), 2);
    assert_eq!(after_a_restart(&adapter, &dir).await, written);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn a_set_is_read_back() {
    round_trip(async |state, value| state.set("s", "k", value).await.map(drop)).await;
}

#[tokio::test]
async fn a_create_is_read_back() {
    round_trip(async |state, value| {
        let created = state.create("s", "k", value).await?;
        assert!(matches!(created, Swapped { .. }));
        Ok(())
    })
    .await;
}

#[tokio::test]
async fn a_swap_is_read_back() {
    round_trip(async |state, value| {
        let swapped = state.compare_and_set("s", "k", None, Some(value)).await?;
        assert!(matches!(swapped, Swapped { .. }));
        Ok(())
    })
    .await;
}

#[tokio::test]
async fn a_new_scope_the_disk_cannot_name_is_refused() {
    let dir = std::env::temp_dir().join(format!("state-stored-{}", uuid::Uuid::new_v4()));
    let adapter = open(&dir);
    // The longest names there are: 247 bytes, and 27 characters of 9 and 4 more.
    let fit = ["x".repeat(247), "中".repeat(27) + "abcd"];
    for scope in &fit {
        adapter.set(scope, "k", json!(1)).await.unwrap();
        adapter.flush_durable(scope).await.unwrap();
    }
    let written = everything(&adapter).await;

    for scope in &fit {
        let scope = &format!("{scope}y");
        let refused = [
            adapter.set(scope, "k", json!(1)).await.map(drop),
            adapter.create(scope, "k", json!(1)).await.map(drop),
            adapter
                .compare_and_set(scope, "k", None, Some(json!(1)))
                .await
                .map(drop),
            adapter
                .update(scope, "k", vec![UpdateOp::set("a", json!(1))])
                .await
                .map(drop),
        ];
        for refused in refused {
            let error = refused.unwrap_err().to_string();
            assert!(error.contains("takes 248 bytes"), "{error}");
            assert!(error.contains("at most 247"), "{error}");
        }
    }
    assert_eq!(everything(&adapter).await, written);
    assert_eq!(everything(&open(&dir)).await, written);
    std::fs::remove_dir_all(dir).unwrap();

    // Memory has no file to name.
    let memory = KvStoreAdapter::new(Some(json!({ "store_method": "in_memory" })));
    let long = "x".repeat(300);
    memory.set(&long, "k", json!(1)).await.unwrap();
}

/// Only the write is accepted: the save of such a scope fails.
#[tokio::test]
async fn a_long_name_is_refused_only_for_a_new_scope() {
    let dir = std::env::temp_dir().join(format!("state-stored-{}", uuid::Uuid::new_v4()));
    let adapter = open(&dir);
    adapter.set("s", "k", json!(1)).await.unwrap();
    adapter.flush_durable("s").await.unwrap();
    let long = "x".repeat(250);
    std::fs::copy(dir.join("s.bin"), dir.join(format!("{long}.bin"))).unwrap();

    open(&dir).set(&long, "k", json!(2)).await.unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn the_scope_with_the_empty_name_is_read_back() {
    let dir = std::env::temp_dir().join(format!("state-stored-{}", uuid::Uuid::new_v4()));
    let adapter = open(&dir);
    adapter.set("", "k", json!(1)).await.unwrap();
    adapter.flush_durable("").await.unwrap();
    assert_eq!(
        everything(&open(&dir)).await,
        [("".to_string(), "k".to_string(), json!(1))]
    );
    std::fs::remove_dir_all(dir).unwrap();
}
