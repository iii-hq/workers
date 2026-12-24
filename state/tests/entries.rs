//! `StateAdapter::entries` and `scopes` behave the same on every adapter: each
//! case runs on `kv`, and on `redis` when a server is reachable (connect-or-skip,
//! see `common::redis`).

mod common;

use std::collections::HashSet;
use std::sync::Arc;

use iii_helpers::stream::UpdateOp;
use iii_state::adapters::{CompareAndSetOutcome, KvStoreAdapter, StateAdapter};
use iii_state::entries::{EntriesPage, MAX_PAGE_BYTES, MAX_VALUE_BYTES};
use iii_state::update_ops::Ops;
use serde_json::{Value, json};
use uuid::Uuid;

async fn adapters() -> Vec<(&'static str, Arc<dyn StateAdapter>)> {
    let mut adapters: Vec<(&'static str, Arc<dyn StateAdapter>)> = vec![(
        "kv",
        Arc::new(KvStoreAdapter::new(Some(
            json!({"store_method": "in_memory"}),
        ))),
    )];
    if let Some(redis) = common::redis::connect().await {
        adapters.push(("redis", redis));
    }
    adapters
}

fn unique(prefix: &str) -> String {
    format!("{prefix}-{}", Uuid::new_v4())
}

fn page(after: Option<String>, limit: usize) -> EntriesPage {
    EntriesPage {
        after,
        prefix: None,
        keys: None,
        limit,
        reverse: false,
    }
}

async fn clear(adapter: &Arc<dyn StateAdapter>, scope: &str) {
    for key in adapter.list_keys(scope).await.unwrap() {
        adapter.delete(scope, &key).await.unwrap();
    }
}

#[tokio::test]
async fn pages_hold_every_lasting_key_once_while_others_come_and_go() {
    for (name, adapter) in adapters().await {
        let scope = unique("paging");
        // Written out of order: the order is the keys', not the writes'.
        for n in (0..50).rev() {
            adapter
                .set(&scope, &format!("k{n:02}"), json!({ "n": n }).into())
                .await
                .unwrap();
        }

        let mut seen: Vec<(String, Value)> = Vec::new();
        let mut cursor = None;
        let mut turn = 0;
        loop {
            let read = adapter.entries(&scope, &page(cursor, 7)).await.unwrap();
            assert!(read.entries.len() <= 7, "{name}");
            seen.extend(
                read.entries
                    .iter()
                    .map(|entry| (entry.key.clone(), entry.value.as_ref().clone())),
            );
            let Some(next) = read.next_cursor else { break };
            // Between two pages: a key before the cursor, one after it, an
            // overwrite, and the very key the cursor names is deleted.
            adapter
                .set(&scope, &format!("a{turn}"), json!("behind").into())
                .await
                .unwrap();
            adapter
                .set(&scope, &format!("z{turn}"), json!("ahead").into())
                .await
                .unwrap();
            adapter
                .set(&scope, "k00", json!("again").into())
                .await
                .unwrap();
            adapter.delete(&scope, &next).await.unwrap();
            cursor = Some(next);
            turn += 1;
            assert!(turn < 40, "{name}: paging does not end");
        }

        let keys: Vec<&str> = seen.iter().map(|(key, _)| key.as_str()).collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(keys, sorted, "{name}: one order across pages");
        assert_eq!(
            keys.iter().collect::<HashSet<_>>().len(),
            keys.len(),
            "{name}: no key twice"
        );
        for n in 0..50 {
            let at = seen.iter().find(|(key, _)| *key == format!("k{n:02}"));
            assert_eq!(
                at.map(|(_, value)| value),
                Some(&json!({ "n": n })),
                "{name}: k{n:02} with its own value"
            );
        }
        assert!(keys.contains(&"z0"), "{name}: a key ahead is read");
        assert!(!keys.contains(&"a0"), "{name}: a key behind is not");
        clear(&adapter, &scope).await;
    }
}

#[tokio::test]
async fn reverse_pages_hold_every_key_once_the_greatest_first() {
    for (name, adapter) in adapters().await {
        let scope = unique("reverse");
        for n in 0..23 {
            adapter
                .set(&scope, &format!("k{n:02}"), json!(n).into())
                .await
                .unwrap();
        }
        let mut seen = Vec::new();
        let mut cursor = None;
        loop {
            let read = adapter
                .entries(
                    &scope,
                    &EntriesPage {
                        reverse: true,
                        ..page(cursor, 5)
                    },
                )
                .await
                .unwrap();
            assert_eq!(read.total, 23, "{name}");
            seen.extend(read.entries.iter().map(|entry| entry.key.clone()));
            let Some(next) = read.next_cursor else { break };
            assert_eq!(
                Some(&next),
                seen.last(),
                "{name}: the cursor is the last key given"
            );
            cursor = Some(next);
        }
        let expected: Vec<String> = (0..23).rev().map(|n| format!("k{n:02}")).collect();
        assert_eq!(seen, expected, "{name}");
        clear(&adapter, &scope).await;
    }
}

#[tokio::test]
async fn a_prefix_selects_keys_and_total_counts_them() {
    for (name, adapter) in adapters().await {
        let scope = unique("prefix");
        for key in ["order/2", "order/1", "order/3", "orders", "user/1", "*"] {
            adapter.set(&scope, key, json!(key).into()).await.unwrap();
        }
        let read = |prefix: &str, after: Option<&str>, limit| EntriesPage {
            after: after.map(str::to_owned),
            prefix: Some(prefix.to_owned()),
            keys: None,
            limit,
            reverse: false,
        };
        let first = adapter
            .entries(&scope, &read("order/", None, 2))
            .await
            .unwrap();
        let keys: Vec<&str> = first.entries.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(keys, ["order/1", "order/2"], "{name}");
        assert_eq!(first.total, 3, "{name}");
        assert_eq!(first.next_cursor.as_deref(), Some("order/2"), "{name}");

        let last = adapter
            .entries(&scope, &read("order/", Some("order/2"), 2))
            .await
            .unwrap();
        assert_eq!(last.entries.len(), 1, "{name}");
        assert_eq!(last.next_cursor, None, "{name}: the last page says so");

        // A prefix is text, never a pattern.
        let literal = adapter.entries(&scope, &read("*", None, 10)).await.unwrap();
        assert_eq!(literal.total, 1, "{name}");

        let missing = adapter
            .entries(&unique("nothing"), &page(None, 10))
            .await
            .unwrap();
        assert!(missing.entries.is_empty(), "{name}");
        assert_eq!((missing.next_cursor, missing.total), (None, 0), "{name}");
        clear(&adapter, &scope).await;
    }
}

#[tokio::test]
async fn named_keys_are_read_without_the_others() {
    for (name, adapter) in adapters().await {
        let scope = unique("named");
        for key in ["a", "b", "c", ""] {
            adapter.set(&scope, key, json!(key).into()).await.unwrap();
        }
        adapter
            .set(&scope, "null", Value::Null.into())
            .await
            .unwrap();
        let named = |keys: &[&str], after: Option<&str>| EntriesPage {
            after: after.map(str::to_owned),
            prefix: None,
            keys: Some(keys.iter().map(|key| key.to_string()).collect()),
            limit: keys.len().max(1),
            reverse: false,
        };
        let read = |page: EntriesPage| {
            let (adapter, scope) = (adapter.clone(), scope.clone());
            async move {
                let page = adapter.entries(&scope, &page).await.unwrap();
                let keys: Vec<_> = page
                    .entries
                    .iter()
                    .map(|entry| (entry.key.clone(), (*entry.value).clone()))
                    .collect();
                (keys, page.next_cursor, page.total)
            }
        };
        // One that is not there is left out, also one another starts with; a
        // stored null is there; one named twice comes once.
        let (found, next, total) = read(named(&["c", "a", "nul", "null", "", "a"], None)).await;
        let own = |key: &str| (key.to_owned(), json!(key));
        let null = ("null".to_owned(), Value::Null);
        assert_eq!(found, [own(""), own("a"), own("c"), null], "{name}");
        assert_eq!(next, None, "{name}");
        assert_eq!(total, 5, "{name}: the scope's keys, not the ones named");

        assert_eq!(read(named(&["gone"], None)).await, (vec![], None, 5));
        assert_eq!(read(named(&[], None)).await, (vec![], None, 5));

        // Cut by bytes like any page, and the rest is asked for the same way.
        for key in ["big1", "big2"] {
            let value = json!("x".repeat(MAX_PAGE_BYTES - 1000));
            adapter.set(&scope, key, value.into()).await.unwrap();
        }
        let wanted = ["a", "big1", "big2", "c"];
        let (found, next, _) = read(named(&wanted, None)).await;
        assert_eq!(found.len(), 2, "{name}");
        assert_eq!(next.as_deref(), Some("big1"), "{name}");
        let (found, next, _) = read(named(&wanted, next.as_deref())).await;
        assert_eq!(found[0].0, "big2", "{name}");
        assert_eq!((found.len(), next), (2, None), "{name}");
        clear(&adapter, &scope).await;
    }
}

/// Every write has a later place than the one before, a read is between the
/// writes before it and those after, and a deletion tells what it removed.
#[tokio::test]
async fn changes_have_their_place_on_every_adapter() {
    for (name, adapter) in adapters().await {
        let scope = unique("places");
        let mut last = 0;
        let mut later = |order: Option<u64>, what: &str| {
            let order = order.unwrap_or_else(|| panic!("{name}: no order for {what}"));
            assert!(order > last, "{name}: {what} {order} after {last}");
            last = order;
        };
        for n in 0..200 {
            let set = adapter.set(&scope, "k", json!(n).into()).await.unwrap();
            later(set.order, "set");
            let page = adapter.entries(&scope, &page(None, 1)).await.unwrap();
            assert!(page.order >= set.order, "{name}: {page:?} {set:?}");
            let add = vec![UpdateOp::increment("", 1)];
            let updated = adapter.update(&scope, "k", Ops(add)).await.unwrap();
            assert_eq!(*updated.seen.0, json!(n + 1), "{name}");
            assert!(updated.order > page.order, "{name}: {updated:?} {page:?}");
            later(updated.order, "update");
            let swapped = adapter
                .compare_and_set(&scope, "k", Some(&json!(n + 1)), Some(json!("swapped")))
                .await
                .unwrap();
            let CompareAndSetOutcome::Swapped { order, .. } = swapped else {
                panic!("{name}: {swapped:?}");
            };
            later(order, "compare-and-set");
            let gone = adapter.delete(&scope, "k").await.unwrap();
            assert_eq!(gone.old.as_deref(), Some(&json!("swapped")), "{name}");
            later(gone.order, "delete");
            assert_eq!(adapter.delete(&scope, "k").await.unwrap().old, None);
        }
    }
}

#[tokio::test]
async fn the_nulls_of_a_wide_scope_go_and_nothing_else() {
    for (name, adapter) in adapters().await {
        let scope = unique("nulls");
        // More than a step, and values as long as `null` among them.
        for n in 0..1203 {
            let value = [json!(null), json!(true), json!("no"), json!({ "n": null })];
            let value = value[n % 4].clone();
            adapter
                .set(&scope, &format!("k{n:04}"), value.into())
                .await
                .unwrap();
        }
        assert_eq!(adapter.remove_nulls(&scope).await.unwrap(), 301, "{name}");
        assert_eq!(adapter.remove_nulls(&scope).await.unwrap(), 0, "{name}");
        assert_eq!(adapter.list_keys(&scope).await.unwrap().len(), 902);
        clear(&adapter, &scope).await;
    }
}

#[tokio::test]
async fn a_page_is_cut_by_bytes_and_never_inside_a_value() {
    for (name, adapter) in adapters().await {
        let scope = unique("bytes");
        let text = |bytes: usize| json!("x".repeat(bytes));
        adapter
            .set(&scope, "a", text(700_000).into())
            .await
            .unwrap();
        adapter
            .set(&scope, "b", text(700_000).into())
            .await
            .unwrap();
        adapter
            .set(&scope, "c", text(MAX_PAGE_BYTES * 2).into())
            .await
            .unwrap();
        adapter
            .set(&scope, "d", text(MAX_VALUE_BYTES + 1).into())
            .await
            .unwrap();
        adapter.set(&scope, "e", Value::Null.into()).await.unwrap();

        let mut pages = Vec::new();
        let mut cursor = None;
        loop {
            let read = adapter.entries(&scope, &page(cursor, 100)).await.unwrap();
            assert_eq!(read.total, 5, "{name}");
            pages.push(read.entries);
            match read.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        let keys: Vec<Vec<&str>> = pages
            .iter()
            .map(|page| page.iter().map(|e| e.key.as_str()).collect())
            .collect();
        assert_eq!(
            keys,
            [vec!["a"], vec!["b"], vec!["c"], vec!["d", "e"]],
            "{name}"
        );
        assert_eq!(
            pages[2][0].value.as_str().map(str::len),
            Some(MAX_PAGE_BYTES * 2),
            "{name}: a value over the page's size comes whole"
        );

        let huge = &pages[3][0];
        assert_eq!(*huge.value, Value::Null, "{name}");
        assert_eq!(
            huge.omitted_bytes,
            Some(MAX_VALUE_BYTES as u64 + 3),
            "{name}: its size, quotes included"
        );
        let null = serde_json::to_value(&pages[3][1]).unwrap();
        assert_eq!(
            null,
            json!({"key": "e", "value": null}),
            "{name}: a stored null is not marked"
        );
        clear(&adapter, &scope).await;
    }
}

#[tokio::test]
async fn scopes_count_their_keys_and_empty_ones_are_gone() {
    for (name, adapter) in adapters().await {
        let (two, gone) = (unique("two"), unique("gone"));
        adapter.set(&two, "a", json!(1).into()).await.unwrap();
        adapter.set(&two, "b", json!(null).into()).await.unwrap();
        adapter.set(&two, "b", json!(2).into()).await.unwrap();
        adapter.set(&gone, "a", json!(1).into()).await.unwrap();
        adapter.delete(&gone, "a").await.unwrap();

        let scopes = adapter.scopes().await.unwrap();
        let keys = |scope: &str| {
            scopes
                .iter()
                .filter(|s| s.name == scope)
                .map(|s| s.keys)
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(&two), [2], "{name}");
        assert!(keys(&gone).is_empty(), "{name}");
        clear(&adapter, &two).await;
    }
}

/// A `state:` key that is not a hash was not written by this worker. It is no
/// scope, and the scopes beside it are still counted.
#[tokio::test]
async fn a_foreign_redis_key_does_not_hide_the_scopes() {
    let Some(adapter) = common::redis::connect().await else {
        return;
    };
    let (scope, foreign) = (unique("mine"), unique("foreign"));
    let client = redis::Client::open(common::redis::redis_url()).unwrap();
    let mut conn = client.get_multiplexed_async_connection().await.unwrap();
    redis::cmd("SET")
        .arg(format!("state:{foreign}"))
        .arg("text")
        .query_async::<()>(&mut conn)
        .await
        .unwrap();
    adapter.set(&scope, "k", json!(1).into()).await.unwrap();

    let scopes = adapter.scopes().await;
    redis::cmd("DEL")
        .arg(format!("state:{foreign}"))
        .query_async::<()>(&mut conn)
        .await
        .unwrap();
    let scopes = scopes.unwrap();
    assert!(scopes.iter().any(|s| s.name == scope && s.keys == 1));
    assert!(!scopes.iter().any(|s| s.name == foreign));
    clear(&adapter, &scope).await;
}
