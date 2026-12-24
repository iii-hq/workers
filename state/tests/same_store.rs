//! `proofs/` proves what State's own store does. What a Redis does cannot be proved, so here both get
//! the same thousands of random steps, one at a time, and must say and hold the same. Connect-or-skip,
//! see `common::redis`.
//!
//! The steps are the ones that both can do. The script on the Redis side has two known limits: a whole
//! number past 2^53 loses its last digits, and it cannot tell `[]` from `{}`.

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;

use iii_helpers::stream::UpdateOp;
use iii_state::adapters::{KvStoreAdapter, StateAdapter};
use iii_state::decide::{Edit as _, Swap};
use iii_state::update_ops::Ops;
use serde_json::{Value, json};
use uuid::Uuid;

/// Paths into a value.
const DEEP: [&[&str]; 3] = [&[], &["a", "b"], &["a", "b", "c"]];

/// Xorshift: the same steps in every run.
struct Random(u64);

impl Random {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as usize
    }

    fn value(&mut self) -> Value {
        let values = [
            json!(null),
            json!(true),
            json!(0),
            json!(-7),
            json!(1.5),
            json!("text"),
            json!([1, "two"]),
            json!({ "a": 1 }),
            json!({ "a": { "b": 2 }, "c": "é" }),
        ];
        values[self.below(values.len())].clone()
    }

    fn operation(&mut self) -> UpdateOp {
        let path = ["", "a", "c", "d"][self.below(4)];
        let by = [1, -1, 12][self.below(3)];
        match self.below(6) {
            0 => UpdateOp::set(path, self.value()),
            1 => UpdateOp::increment(path, by),
            2 => UpdateOp::decrement(path, by),
            3 => match self.below(3) {
                0 => UpdateOp::append(path, self.value()),
                deep => UpdateOp::append_at_path(DEEP[deep].iter().copied(), self.value()),
            },
            4 => match self.below(3) {
                0 => UpdateOp::merge(json!({ "a": self.value(), "e": 5 })),
                deep => UpdateOp::merge_at_path(
                    DEEP[deep].iter().copied(),
                    json!({ "b": self.value() }),
                ),
            },
            _ => UpdateOp::remove(path),
        }
    }
}

/// Whether an operation starts from a value that the script cannot tell from another one.
fn meets_an_empty_one(held: Option<&Arc<Value>>, operations: &[UpdateOp]) -> bool {
    fn has_empty(value: &Value) -> bool {
        match value {
            Value::Array(items) => items.is_empty() || items.iter().any(has_empty),
            Value::Object(map) => map.is_empty() || map.values().any(has_empty),
            _ => false,
        }
    }
    let starts = usize::from(held.is_none())..operations.len();
    starts
        .map(|done| Ops(operations[..done].to_vec()).apply(held).0)
        .any(|value| has_empty(&value))
}

/// What one step says, without its place in the order: each store has an order of its own.
async fn step(store: &dyn StateAdapter, place: (&str, &str), kind: usize, of: &Of) -> Value {
    let (scope, key) = place;
    match kind {
        0 | 1 => {
            let done = store.set(scope, key, of.value.clone().into()).await;
            json!(done.unwrap().old)
        }
        2 | 3 => {
            let done = store.update(scope, key, Ops(of.operations.clone())).await;
            let done = done.unwrap();
            let codes: Vec<_> = done.seen.1.iter().map(|error| &error.code).collect();
            json!([done.old, done.seen.0, codes])
        }
        4 | 5 => {
            let swap = Swap {
                expected: of.expected.clone().map(Arc::new),
                value: of.value.clone().into(),
                create: of.expected.is_none() && of.create,
            };
            let done = store.swap(scope, key, &swap).await.unwrap();
            // Of a swap that did not happen, `null` and nothing are the same for the caller.
            let seen = done.seen.map_or(Value::Null, |seen| Value::clone(&seen));
            json!([done.stepped, done.old, seen])
        }
        _ => json!(store.delete(scope, key).await.unwrap().old),
    }
}

struct Of {
    value: Value,
    expected: Option<Value>,
    create: bool,
    operations: Vec<UpdateOp>,
}

#[tokio::test]
async fn a_redis_does_what_the_proven_store_does() {
    let Some(redis) = common::redis::connect().await else {
        return;
    };
    let own = KvStoreAdapter::new(Some(json!({ "store_method": "in_memory" })));
    let mut random = Random(0x2545_F491_4F6C_DD1D);
    let run = Uuid::new_v4();
    let scopes = ["one", "two"].map(|name| format!("e2e-same-{run}-{name}"));
    for round in 0..4000 {
        let scope = &scopes[random.below(2)];
        let key = ["k", "l", "é"][random.below(3)];
        let held = own.get(scope, key).await.unwrap();
        let of = Of {
            value: random.value(),
            // Mostly what is there, so that swaps happen.
            expected: match random.below(4) {
                0 => None,
                1 => Some(random.value()),
                _ => held.as_deref().cloned(),
            },
            create: random.below(2) == 0,
            operations: (0..1 + random.below(3))
                .map(|_| random.operation())
                .collect(),
        };
        let kind = match random.below(8) {
            2 | 3 if meets_an_empty_one(held.as_ref(), &of.operations) => continue,
            kind => kind,
        };
        let place = (scope.as_str(), key);
        let (ours, theirs) = (
            step(&own, place, kind, &of).await,
            step(&*redis, place, kind, &of).await,
        );
        let what = format!(
            "{round}: {kind} of {key} with {} {:?}",
            of.value, of.operations
        );
        assert_eq!(ours, theirs, "{what}");
        for scope in &scopes {
            let get = async |store: &dyn StateAdapter| store.get(scope, key).await.unwrap();
            assert_eq!(get(&own).await, get(&*redis).await, "{what}");
        }
    }
    // The order of a hash is its own: `state` sorts what must have one.
    for scope in &scopes {
        let keys = async |store: &dyn StateAdapter| -> BTreeSet<String> {
            store.list_keys(scope).await.unwrap().into_iter().collect()
        };
        assert_eq!(keys(&own).await, keys(&*redis).await);
        let count = async |store: &dyn StateAdapter| {
            let all = store.scopes().await.unwrap();
            all.into_iter()
                .find(|one| one.name == *scope)
                .map(|one| one.keys)
        };
        assert_eq!(count(&own).await, count(&*redis).await);
        for key in keys(&own).await {
            redis.delete(scope, &key).await.unwrap();
        }
    }
    let left = redis.list_groups().await.unwrap();
    assert!(!left.iter().any(|name| scopes.contains(name)));
}
