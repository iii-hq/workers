//! A worker that registers itself again, on an engine of its own.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use cockpit::identity;
use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};
use serial_test::serial;

use crate::common::live::{Live, call};

async fn listed(iii: &IIIClient) -> Value {
    let list = call(iii, "engine::workers::list", json!({})).await.unwrap();
    let workers = list["workers"].as_array().unwrap().clone();
    let mut named = workers.into_iter().filter(|one| one["name"] == "cockpit");
    let mut own = named.next().expect("the worker is there");
    own["active_invocations"].take();
    assert!(named.next().is_none(), "once");
    own
}

/// What is under way, and what is observed, goes on as if nothing was said.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn calls_and_observers_go_on_and_the_worker_is_the_same() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    let worker = live.client_as(identity::metadata());
    let heard = Arc::new(AtomicUsize::new(0));
    worker.register_function(
        "cockpit::slow",
        RegisterFunction::new_async(async |_: Value| {
            tokio::time::sleep(Duration::from_secs(2)).await;
            Ok::<_, Error>(json!("done"))
        }),
    );
    let hears = heard.clone();
    worker.register_function(
        "cockpit::hears",
        RegisterFunction::new(move |_: Value| {
            hears.fetch_add(1, Ordering::SeqCst);
            Ok::<_, Error>(json!({}))
        }),
    );
    let shop = live.connect("shop").await;
    let sells = |_: Value| Ok::<_, Error>(json!({}));
    shop.register_function("shop::sell", RegisterFunction::new(sells));
    let _observer = worker.observe(Source::function("shop::sell"), "cockpit::hears");
    let observed = Arc::new(AtomicUsize::new(0));
    let observes = observed.clone();
    shop.register_function(
        "shop::hears",
        RegisterFunction::new(move |_: Value| {
            observes.fetch_add(1, Ordering::SeqCst);
            Ok::<_, Error>(json!({}))
        }),
    );
    let _other = shop.observe(Source::function("cockpit::hears"), "shop::hears");
    live.until("both observe", async || {
        call(&shop, "shop::sell", json!({})).await.unwrap();
        observed.load(Ordering::SeqCst) > 0
    })
    .await;
    let before = listed(&shop).await;

    let slow = tokio::spawn({
        let shop = shop.clone();
        async move { call(&shop, "cockpit::slow", json!({})).await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    identity::again(&worker, identity::metadata())
        .await
        .unwrap();
    assert!(!slow.is_finished());
    assert_eq!(slow.await.unwrap().unwrap(), "done");

    let (of_shop, of_cockpit) = (
        heard.load(Ordering::SeqCst),
        observed.load(Ordering::SeqCst),
    );
    call(&shop, "shop::sell", json!({})).await.unwrap();
    live.until("each observer is called as before", async || {
        heard.load(Ordering::SeqCst) == of_shop + 1
            && observed.load(Ordering::SeqCst) == of_cockpit + 1
    })
    .await;
    assert_eq!(listed(&shop).await, before);
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_worker_of_another_namespace_stays_in_it() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    let shop = live.connect("shop").await;
    let laptop = WorkerMetadata {
        namespace: Some("laptop".to_string()),
        ..identity::metadata()
    };
    let worker = live.client_as(laptop);
    live.until("it is there", async || {
        let list = call(&shop, "engine::workers::list", json!({})).await;
        list.unwrap().to_string().contains("laptop")
    })
    .await;
    let before = listed(&shop).await;
    identity::again(&worker, identity::metadata())
        .await
        .unwrap();
    // A connection that ends is made again in less.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(listed(&shop).await, before);
}
