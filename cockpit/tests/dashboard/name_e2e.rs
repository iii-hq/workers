//! The worker in a container that somebody gave another name, which is then what
//! the engine calls it.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};
use serial_test::serial;

use crate::common::live::{Live, call, call_as_agent};
use crate::takeover::of_home;
use crate::takeover_e2e::{Older, named, serves};

const APPLY: &str = "home::apply";
const LOOK: &str = "cockpit::dashboard::look";
const GET: &str = "cockpit::dashboard::get";

async fn is_dashboards(iii: &IIIClient, function_id: &str) -> bool {
    serves(iii, function_id).await.as_deref() == Some("dashboard")
}

async fn refuses(iii: &IIIClient, function_id: &str) {
    let refused = call(iii, function_id, json!({})).await;
    let Err(Error::Remote { code, message, .. }) = refused else {
        panic!("{function_id}: {refused:?}");
    };
    assert!(code.ends_with("_STATE_UNAVAILABLE"), "{code}");
    let says = "this one is called `dashboard`: name its container `cockpit`";
    assert!(message.contains(says), "{function_id}: {message}");
}

/// State has nothing for a worker of this name. It says so all the time, and
/// its functions stay, for the next to answer under them.
async fn says_which_name_it_needs(live: &mut Live, phone: &IIIClient) {
    live.start_home_as("dashboard");
    live.until("it has the ids of before too", async || {
        is_dashboards(phone, APPLY).await
    })
    .await;
    let stay = async {
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_secs(12) {
            for id in [APPLY, LOOK] {
                let there = is_dashboards(phone, id).await;
                assert!(there, "{id} {:?}", begun.elapsed());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    tokio::join!(
        stay,
        refuses(phone, LOOK),
        refuses(phone, "home::get"),
        refuses(phone, "cockpit::context::get"),
        refuses(phone, "cockpit::dashboard::chat::get"),
    );
    let told = live.log("home").matches("ERROR").count();
    assert_eq!(told, 1, "once in the log");
    // The widgets that agents write are in a folder, and State has none of them.
    live.until("they are on under any name", async || {
        let on = json!({ "id": "cockpit", "value": { "widgets": "on" } });
        let _ = call(phone, "configuration::set", on).await;
        let list = call_as_agent(phone, "cockpit::widgets::list", json!({})).await;
        list.is_ok_and(|list| list["widgets"] == json!([]))
    })
    .await;

    live.kill_home();
    live.start_home();
    live.home_is_there(phone).await;
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_new_engine_is_told_which_name_it_needs() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    live.start_state("file_based");
    let phone = live.connect("ide-android-1").await;
    says_which_name_it_needs(&mut live, &phone).await;
}

/// What `home` kept is not touched meanwhile, and is moved once the name is right.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn what_an_older_home_kept_waits_for_the_right_name() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    live.start_state("file_based");
    let phone = live.connect("ide-android-1").await;
    let older = Older::start(&live).await;
    let (store, _) = of_home(21).await;
    older.keeps(&store.records()).await;
    older.leaves().await;
    says_which_name_it_needs(&mut live, &phone).await;
    assert_eq!(named(&phone, GET).await, "Today");
}

/// State goes on serving what a worker called `cockpit` claimed.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn where_it_had_its_own_name_before_all_of_it_works() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    live.start_state("file_based");
    live.start_home();
    let phone = live.connect_to_home("ide-android-1").await;
    let view = |name: &str| json!({ "ops": [{ "op": "add_view", "name": name }] });
    call(&phone, "cockpit::dashboard::apply", view("Shop"))
        .await
        .unwrap();
    live.kill_home();

    live.start_home_as("dashboard");
    live.until("it has the ids of before", async || {
        is_dashboards(&phone, APPLY).await && call(&phone, "home::get", json!({})).await.is_ok()
    })
    .await;
    let told = Arc::new(AtomicUsize::new(0));
    let hears = told.clone();
    phone.register_function(
        "phone::hears",
        RegisterFunction::new(move |_: Value| {
            hears.fetch_add(1, Ordering::SeqCst);
            Ok::<_, Error>(json!({}))
        }),
    );
    // An app of before looks at the event of before.
    let _observer = phone.observe(Source::function("home::on-changed"), "phone::hears");
    let changes = AtomicUsize::new(0);
    live.until("a change is told under the id of before", async || {
        let nth = changes.fetch_add(1, Ordering::SeqCst);
        let changed = call(&phone, APPLY, view(&format!("View {nth}"))).await;
        changed.unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        told.load(Ordering::SeqCst) > 0
    })
    .await;
    assert_eq!(named(&phone, "home::get").await, "Shop");
}
