//! Redis adapter integration: the `WATCH`/`MULTI` compare-and-set path that
//! unit tests cannot reach without a server.
//!
//! Connect-or-skip like the engine e2e suite (see `common::redis`).

mod common;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::redis::{connect, redis_url};
use iii_helpers::stream::UpdateOp;
use iii_state::adapters::{CompareAndSetOutcome, ORDER_KEY, RedisAdapter, StateAdapter};
use iii_state::entries::EntriesPage;
use serde_json::{Value, json};
use serial_test::serial;
use uuid::Uuid;

/// The rule of `tests/stored_values.rs`; the update script has its own copy.
#[tokio::test]
#[serial]
async fn redis_stores_what_it_can_read_back() {
    let Some(adapter) = connect().await else {
        return;
    };
    let scope = format!("e2e-redis-stored-{}", Uuid::new_v4());
    let nested = |depth: usize| (0..depth).fold(json!(1), |inner, _| json!([inner]));
    // The path puts 32 levels around the value, and the append one more.
    let update = |depth: usize| {
        let ops = vec![UpdateOp::append_at_path(["a"; 32], nested(depth - 33))];
        adapter.update(&scope, "k", ops)
    };
    update(122).await.expect("at the limit");
    let kept = adapter.get(&scope, "k").await.unwrap();
    assert!(kept.is_some());

    let key = json!([{ "!": 1, "$serde_json::private::RawValue": 1 }]);
    let set_key = vec![UpdateOp::set("b", key.clone())];
    for (error, text) in [
        (
            update(123).await.err(),
            "value is nested 123 levels deep; state stores at most 122",
        ),
        (
            adapter.update(&scope, "k", set_key).await.err(),
            "the key `$serde_json::private::RawValue` is reserved",
        ),
    ] {
        let error = error.expect("refused").to_string();
        assert_eq!(error, format!("Redis atomic update script failed: {text}"));
    }
    for (error, said) in [
        (
            adapter.set(&scope, "k", nested(123)).await.err(),
            "nested 123 levels",
        ),
        (
            adapter.create(&scope, "new", key.clone()).await.err(),
            "is reserved",
        ),
        (
            adapter
                .compare_and_set(&scope, "new", None, Some(key))
                .await
                .err(),
            "is reserved",
        ),
    ] {
        let error = error.expect("refused").to_string();
        assert!(error.contains(said), "{error}");
    }
    assert_eq!(adapter.list_keys(&scope).await.unwrap(), ["k"]);
    assert_eq!(adapter.get(&scope, "k").await.unwrap(), kept);
    adapter.delete(&scope, "k").await.expect("cleanup");
}

// Serial: the dropped-connection test kills every client connection.
#[tokio::test]
#[serial]
async fn redis_creates_a_key_once_and_a_null_is_one() {
    let Some(adapter) = connect().await else {
        return;
    };
    let scope = format!("e2e-redis-create-{}", Uuid::new_v4());
    let create = |value| adapter.create(&scope, "k", value);

    assert!(matches!(
        create(Value::Null).await.expect("create"),
        CompareAndSetOutcome::Swapped {
            old_value: None,
            order: Some(_)
        }
    ));
    assert_eq!(
        create(json!(1)).await.expect("a key that holds null"),
        CompareAndSetOutcome::NotSwapped {
            current: Value::Null
        }
    );
    adapter.set(&scope, "k", json!({"n": 2})).await.unwrap();
    assert_eq!(
        create(json!(3)).await.expect("a key that is there"),
        CompareAndSetOutcome::NotSwapped {
            current: json!({"n": 2})
        }
    );
    adapter.delete(&scope, "k").await.expect("cleanup");
}

#[tokio::test]
#[serial]
async fn redis_cas_swaps_only_on_match() {
    let Some(adapter) = connect().await else {
        return;
    };
    assert!(!adapter.is_volatile(), "the server keeps the data");
    // Redis outlives the test process — a unique scope isolates reruns.
    let scope = format!("e2e-redis-cas-{}", Uuid::new_v4());

    // Set-if-absent claims the key and reports no previous value.
    let claimed = adapter
        .compare_and_set(&scope, "slot", None, Some(json!({"owner": "a", "n": 1})))
        .await
        .expect("set-if-absent");
    assert!(matches!(
        claimed,
        CompareAndSetOutcome::Swapped {
            old_value: None,
            order: Some(_)
        }
    ));

    // A second set-if-absent loses and returns the current value.
    let lost = adapter
        .compare_and_set(&scope, "slot", None, Some(json!({"owner": "b"})))
        .await
        .expect("competing set-if-absent");
    assert_eq!(
        lost,
        CompareAndSetOutcome::NotSwapped {
            current: json!({"owner": "a", "n": 1})
        }
    );

    // Equality is parsed-JSON equality: object key order must not matter.
    let reordered = serde_json::from_str(r#"{"n":1,"owner":"a"}"#).unwrap();
    let swapped = adapter
        .compare_and_set(
            &scope,
            "slot",
            Some(&reordered),
            Some(json!({"owner": "b"})),
        )
        .await
        .expect("reordered-expectation CAS");
    assert!(
        matches!(swapped, CompareAndSetOutcome::Swapped { old_value: Some(v), .. } if v == json!({"owner": "a", "n": 1}))
    );

    // A stored null counts as absent — in both directions.
    adapter
        .set(&scope, "nulled", serde_json::Value::Null)
        .await
        .expect("seed a stored null");
    let over_null = adapter
        .compare_and_set(
            &scope,
            "nulled",
            Some(&serde_json::Value::Null),
            Some(json!("filled")),
        )
        .await
        .expect("CAS with a null expectation");
    assert!(matches!(over_null, CompareAndSetOutcome::Swapped { .. }));

    // A swap to nothing removes the key, and only on a match.
    let filled = json!("filled");
    for (key, expected, outcome) in [
        ("nulled", json!("other"), Err(filled.clone())),
        ("nulled", filled.clone(), Ok(Some(filled.clone()))),
        ("never", serde_json::Value::Null, Ok(None)),
    ] {
        let swapped = adapter
            .compare_and_set(&scope, key, Some(&expected), None)
            .await
            .expect("CAS that removes");
        let swapped = match swapped {
            CompareAndSetOutcome::Swapped { old_value, .. } => Ok(old_value),
            CompareAndSetOutcome::NotSwapped { current } => Err(current),
        };
        assert_eq!(swapped, outcome);
    }
    assert_eq!(adapter.list_keys(&scope).await.unwrap(), ["slot"]);

    // Stored nulls go together, and no other value that looks like one.
    for (key, value) in [
        ("n1", json!(null)),
        ("n2", json!(null)),
        ("t", json!("null")),
    ] {
        adapter.set(&scope, key, value).await.expect("seed");
    }
    assert_eq!(adapter.remove_nulls(&scope).await.unwrap(), 2);
    assert_eq!(adapter.remove_nulls(&scope).await.unwrap(), 0);
    adapter.delete(&scope, "slot").await.expect("cleanup");
    let last = adapter
        .compare_and_set(&scope, "t", Some(&json!("null")), None)
        .await
        .expect("CAS that removes the last key");
    assert!(matches!(last, CompareAndSetOutcome::Swapped { .. }));
    assert!(!adapter.list_groups().await.unwrap().contains(&scope));

    // The redis adapter refuses barriers rather than faking atomicity.
    let cfg = iii_state::barrier::BarrierConfig {
        id: "join".into(),
        expect: iii_state::barrier::Expect::Count(2),
        key_from: None,
        carry: None,
    };
    let refusal = adapter
        .barrier_arrive(&scope, "join", &cfg, &json!({"key": "a"}))
        .await
        .expect_err("redis barriers must refuse, not race");
    assert!(refusal.to_string().contains("kv adapter"), "{refusal}");
}

/// The JSON of the server's Lua permits `0x10`; the worker's does not.
#[tokio::test]
#[serial]
async fn redis_update_refuses_a_stored_value_that_is_not_json() {
    let Some(adapter) = connect().await else {
        return;
    };
    let scope = format!("e2e-redis-hex-{}", Uuid::new_v4());
    let mut admin = redis::Client::open(redis_url())
        .expect("redis url")
        .get_multiplexed_async_connection()
        .await
        .expect("admin connection");
    redis::cmd("HSET")
        .arg(format!("state:{scope}"))
        .arg(&["k", "0x10"])
        .query_async::<()>(&mut admin)
        .await
        .expect("HSET");

    let add = vec![UpdateOp::increment("", 1)];
    let error = adapter.update(&scope, "k", add).await.unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("Failed to deserialize old value: "),
        "{error}"
    );
    adapter.delete(&scope, "k").await.ok();
}

/// What a Redis restart (node drain, upgrade, OOM kill) does to the worker:
/// the server closes every client socket. Each command after that must
/// reconnect and answer, not fail once with "broken pipe".
#[tokio::test]
#[serial]
async fn redis_commands_survive_a_dropped_connection() {
    let Some(adapter) = connect().await else {
        return;
    };
    let scope = format!("e2e-redis-drop-{}", Uuid::new_v4());
    let admin = redis::Client::open(redis_url()).expect("redis url");
    let drop_connections = async || {
        let mut conn = admin
            .get_multiplexed_async_connection()
            .await
            .expect("admin connection");
        redis::cmd("CLIENT")
            .arg(&["KILL", "TYPE", "normal"])
            .query_async::<()>(&mut conn)
            .await
            .expect("CLIENT KILL");
        // Let the adapter's connection see the close, as it would while idle.
        tokio::time::sleep(Duration::from_millis(100)).await;
    };

    adapter.set(&scope, "k", json!("v1")).await.expect("seed");

    drop_connections().await;
    let got = adapter.get(&scope, "k").await.expect("get after drop");
    assert_eq!(got.as_deref(), Some(&json!("v1")));

    drop_connections().await;
    let set = adapter
        .set(&scope, "k", json!({"n": 1}))
        .await
        .expect("set after drop");
    assert_eq!(set.old_value, Some(json!("v1")));

    drop_connections().await;
    let updated = adapter
        .update(&scope, "k", vec![UpdateOp::set("m", json!(2))])
        .await
        .expect("update after drop");
    assert_eq!(updated.new_value, json!({"n": 1, "m": 2}));

    // Not repeatable, so never sent twice: it still works after a drop (the
    // PING before it takes the dead socket). A lost reply is not covered here.
    drop_connections().await;
    let counted = adapter
        .update(&scope, "c", vec![UpdateOp::increment("n", 1)])
        .await
        .expect("increment after drop");
    assert_eq!(counted.new_value, json!({"n": 1}));
    adapter.delete(&scope, "c").await.expect("cleanup");

    drop_connections().await;
    let swapped = adapter
        .compare_and_set(
            &scope,
            "k",
            Some(&json!({"n": 1, "m": 2})),
            Some(json!("v3")),
        )
        .await
        .expect("compare-and-set after drop");
    assert!(matches!(swapped, CompareAndSetOutcome::Swapped { .. }));

    drop_connections().await;
    assert_eq!(
        adapter.list(&scope).await.expect("list after drop").len(),
        1
    );

    drop_connections().await;
    let keys = adapter
        .list_keys(&scope)
        .await
        .expect("list_keys after drop");
    assert_eq!(keys, vec!["k".to_string()]);

    drop_connections().await;
    let groups = adapter.list_groups().await.expect("list_groups after drop");
    assert!(groups.contains(&scope));

    drop_connections().await;
    let page = EntriesPage {
        limit: 10,
        ..EntriesPage::default()
    };
    let page = adapter
        .entries(&scope, &page)
        .await
        .expect("entries after drop");
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].key, "k");

    drop_connections().await;
    let scopes = adapter.scopes().await.expect("scopes after drop");
    assert!(scopes.iter().any(|s| s.name == scope && s.keys == 1));

    drop_connections().await;
    adapter
        .delete(&scope, "k")
        .await
        .expect("delete after drop");
    assert_eq!(adapter.get(&scope, "k").await.expect("get"), None);
}

/// The last place given is kept on the server: two workers on one Redis give
/// places after it, also when the server's clock is behind it (set back, or a
/// failover to a replica whose clock is). Here it is an hour ahead.
#[tokio::test]
#[serial]
async fn places_grow_on_every_worker_whatever_the_servers_clock_does() {
    let (Some(one), Some(two)) = (connect().await, connect().await) else {
        return;
    };
    let mut admin = redis::Client::open(redis_url())
        .expect("redis url")
        .get_multiplexed_async_connection()
        .await
        .expect("admin connection");
    let scope = format!("e2e-redis-order-{}", Uuid::new_v4());
    let first = one.set(&scope, "k", json!(1)).await.unwrap().order.unwrap();
    let ahead = first + 3_600_000_000;
    redis::cmd("SET")
        .arg(ORDER_KEY)
        .arg(ahead)
        .query_async::<()>(&mut admin)
        .await
        .expect("set the last place");

    let page = EntriesPage {
        after: None,
        prefix: None,
        keys: None,
        limit: 10,
        reverse: false,
    };
    assert_eq!(two.entries(&scope, &page).await.unwrap().order, Some(ahead));
    let set = two.set(&scope, "k", json!(2)).await.unwrap();
    let add = vec![UpdateOp::increment("", 1)];
    let updated = one.update(&scope, "k", add).await.unwrap();
    let swapped = two
        .compare_and_set(&scope, "k", Some(&json!(3)), Some(json!(4)))
        .await
        .unwrap();
    let gone = one.delete(&scope, "k").await.unwrap();
    let CompareAndSetOutcome::Swapped { order: swap, .. } = swapped else {
        panic!("the swap was refused: {swapped:?}");
    };
    assert_eq!(
        [set.order, updated.order, swap, gone.order],
        [ahead + 1, ahead + 2, ahead + 3, ahead + 4].map(Some)
    );
    assert_eq!(
        one.entries(&scope, &page).await.unwrap().order,
        Some(ahead + 4)
    );
}

/// `url` for another user of the same server and database, whoever it names.
fn as_user(url: &str, user: &str, password: &str) -> String {
    let (scheme, rest) = url.split_once("://").expect("a redis url");
    let server = rest.find(['/', '?']).unwrap_or(rest.len());
    let host = rest[..server].rfind('@').map_or(0, |at| at + 1);
    format!("{scheme}://{user}:{password}@{}", &rest[host..])
}

#[test]
fn a_url_for_another_user_keeps_the_server_and_the_database() {
    for (url, expected) in [
        ("redis://127.0.0.1:6379", "redis://u:pw@127.0.0.1:6379"),
        ("redis://:old@h:1/2", "redis://u:pw@h:1/2"),
        (
            "rediss://me:old@h/2?protocol=resp3",
            "rediss://u:pw@h/2?protocol=resp3",
        ),
    ] {
        assert_eq!(as_user(url, "u", "pw"), expected);
    }
}

/// A user limited to the scopes' keys writes them, and its changes have no
/// place: it may not keep the last one.
#[tokio::test]
#[serial]
async fn a_redis_user_without_the_order_key_still_writes() {
    if connect().await.is_none() {
        return;
    }
    let mut admin = redis::Client::open(redis_url())
        .expect("redis url")
        .get_multiplexed_async_connection()
        .await
        .expect("admin connection");
    let user = format!("scopes-only-{}", Uuid::new_v4());
    let made = redis::cmd("ACL")
        .arg("SETUSER")
        .arg(&user)
        .arg(&["on", ">pw", "~state:*", "+@all"])
        .query_async::<()>(&mut admin)
        .await;
    if let Err(error) = made {
        eprintln!("[skip] no user limited to some keys: {error}");
        return;
    }
    let url = as_user(&redis_url(), &user, "pw");
    let adapter = RedisAdapter::new(url).await.expect("connect as that user");
    let scope = format!("e2e-redis-scopes-only-{}", Uuid::new_v4());

    let set = adapter.set(&scope, "k", json!(1)).await.unwrap();
    assert_eq!((&set.new_value, set.order), (&json!(1), None));
    assert_eq!(
        adapter.get(&scope, "k").await.unwrap().as_deref(),
        Some(&json!(1))
    );
    let page = EntriesPage {
        after: None,
        prefix: None,
        keys: None,
        limit: 10,
        reverse: false,
    };
    assert_eq!(adapter.entries(&scope, &page).await.unwrap().order, None);
    adapter.delete(&scope, "k").await.unwrap();

    redis::cmd("ACL")
        .arg("DELUSER")
        .arg(&user)
        .query_async::<()>(&mut admin)
        .await
        .expect("cleanup");
}

/// A server may let this worker write and not read its clock: nothing fails
/// for that, and nothing claims an order it does not have.
#[tokio::test]
#[serial]
async fn a_redis_user_without_the_clock_still_writes() {
    if connect().await.is_none() {
        return;
    }
    let mut admin = redis::Client::open(redis_url())
        .expect("redis url")
        .get_multiplexed_async_connection()
        .await
        .expect("admin connection");
    let user = format!("noclock-{}", Uuid::new_v4());
    let made = redis::cmd("ACL")
        .arg("SETUSER")
        .arg(&user)
        .arg(&["on", ">pw", "~*", "+@all", "-time"])
        .query_async::<()>(&mut admin)
        .await;
    if let Err(error) = made {
        // A server older than 6 has no users to limit.
        eprintln!("[skip] no user that may not run TIME: {error}");
        return;
    }
    let url = as_user(&redis_url(), &user, "pw");
    let adapter = RedisAdapter::new(url).await.expect("connect as that user");
    let scope = format!("e2e-redis-noclock-{}", Uuid::new_v4());

    let set = adapter.set(&scope, "k", json!(1)).await.unwrap();
    assert_eq!((&set.new_value, set.order), (&json!(1), None));
    let add = vec![UpdateOp::increment("", 1)];
    let updated = adapter.update(&scope, "k", add).await.unwrap();
    assert_eq!((&updated.new_value, updated.order), (&json!(2), None));
    let swapped = adapter
        .compare_and_set(&scope, "k", Some(&json!(2)), Some(json!(3)))
        .await
        .unwrap();
    assert_eq!(
        swapped,
        CompareAndSetOutcome::Swapped {
            old_value: Some(json!(2)),
            order: None
        }
    );
    let page = EntriesPage {
        after: None,
        prefix: None,
        keys: None,
        limit: 10,
        reverse: false,
    };
    let read = adapter.entries(&scope, &page).await.unwrap();
    assert_eq!((read.total, read.order), (1, None));
    let gone = adapter.delete(&scope, "k").await.unwrap();
    assert_eq!((gone.as_deref(), gone.order), (Some(&json!(3)), None));

    redis::cmd("ACL")
        .arg("DELUSER")
        .arg(&user)
        .query_async::<()>(&mut admin)
        .await
        .expect("cleanup");
}

/// The server of `url` behind a proxy that counts the bytes of its replies.
fn counted(url: &str) -> (String, Arc<AtomicUsize>) {
    let server = url.split_once("://").expect("a redis url").1;
    let server = server.split(['/', '?']).next().unwrap_or(server);
    let server = server.rsplit('@').next().unwrap_or(server).to_string();
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let proxy = url.replacen(&server, &listener.local_addr().unwrap().to_string(), 1);
    let sent = Arc::new(AtomicUsize::new(0));
    let count = sent.clone();
    std::thread::spawn(move || {
        for client in listener.incoming() {
            let mut client = client.expect("a client");
            let mut to_server = TcpStream::connect(&server).expect("the redis server");
            let mut from_client = client.try_clone().unwrap();
            let mut from_server = to_server.try_clone().unwrap();
            std::thread::spawn(move || std::io::copy(&mut from_client, &mut to_server));
            let count = count.clone();
            std::thread::spawn(move || {
                let mut buf = [0; 16 * 1024];
                while let Ok(n @ 1..) = from_server.read(&mut buf) {
                    count.fetch_add(n, Ordering::SeqCst);
                    if client.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            });
        }
    });
    (proxy, sent)
}

#[tokio::test]
#[serial]
async fn redis_a_page_reads_no_value_that_it_does_not_send() {
    let Some(adapter) = connect().await else {
        return;
    };
    let scope = format!("e2e-redis-page-{}", Uuid::new_v4());
    adapter.set(&scope, "a", json!("small")).await.unwrap();
    let large = "x".repeat(2_000_000);
    adapter.set(&scope, "b", json!(large)).await.unwrap();

    let (url, sent) = counted(&redis_url());
    let proxied = RedisAdapter::new(url).await.expect("connect");
    let page = EntriesPage {
        after: None,
        prefix: None,
        keys: None,
        limit: 10,
        reverse: false,
    };
    let before = sent.load(Ordering::SeqCst);
    let read = proxied.entries(&scope, &page).await.unwrap();
    let bytes = sent.load(Ordering::SeqCst) - before;

    assert_eq!((read.entries.len(), read.total), (1, 2));
    assert!(
        bytes < 10_000,
        "{bytes} bytes for a page of one small value"
    );
    adapter.delete(&scope, "a").await.ok();
    adapter.delete(&scope, "b").await.ok();
}
