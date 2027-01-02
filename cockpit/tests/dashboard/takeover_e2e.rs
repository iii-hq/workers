//! Beside an older `home`, on an engine and a State of their own: one of the two
//! has the Dashboard. The older one is a stand-in with its name, its functions
//! and what it kept.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};
use serial_test::serial;

use cockpit::dashboard::takeover::MOVED_FN;

use crate::common::live::{Live, call};
use crate::takeover::{Records, of_home};

const APPLY: &str = "home::apply";
const GET: &str = "home::get";
const ON_CHANGED: &str = "home::on-changed";

pub struct Older {
    iii: Arc<IIIClient>,
}

impl Older {
    /// Connects, and serves once it has its scopes, as 0.2 does.
    pub async fn start(live: &Live) -> Self {
        Self::start_slowly(live, Duration::ZERO).await
    }

    /// Is connected for `wait` before it serves anything.
    async fn start_slowly(live: &Live, wait: Duration) -> Self {
        let iii = live.connect("home").await;
        tokio::time::sleep(wait).await;
        let changes = (0..16).map(|nth| format!("home_changes_{nth:02}"));
        let scopes = ["home_board", "home_chat", "home_context"].map(String::from);
        let scopes: Vec<_> = scopes.into_iter().chain(changes).collect();
        let claim = json!({ "functions_prefix": "home", "scopes": scopes });
        live.until("State keeps scopes for home", async || {
            let claim = claim.clone();
            call(&iii, "state::claim-namespace", claim).await.is_ok()
        })
        .await;
        for id in [APPLY, GET, ON_CHANGED] {
            let says = move |_: Value| Ok::<_, Error>(json!({ "older": id }));
            iii.register_function(id, RegisterFunction::new(says));
        }
        Self { iii }
    }

    pub async fn keeps(&self, records: &Records) {
        for (at, value) in records {
            let (scope, key) = at.split_once('/').unwrap();
            let put = json!({ "scope": scope, "key": key, "value": value, "durable": true });
            let put = call(&self.iii, "home::state::compare-and-set", put).await;
            assert_eq!(put.unwrap()["swapped"], true, "{at}");
        }
    }

    pub async fn leaves(self) {
        self.iii.shutdown_async().await;
    }
}

pub async fn serves(iii: &IIIClient, function_id: &str) -> Option<String> {
    let ask = json!({ "prefix": function_id, "include_internal": true });
    let list = call(iii, "engine::functions::list", ask).await.unwrap();
    let mut functions = list["functions"].as_array().unwrap().iter();
    let one = functions.find(|one| one["function_id"] == function_id)?;
    one["worker_name"].as_str().map(str::to_string)
}

pub async fn named(iii: &IIIClient, function_id: &str) -> Value {
    let board = call(iii, function_id, json!({})).await.unwrap();
    board["views"][0]["name"].clone()
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn the_dashboard_is_one_workers_at_a_time_and_none_of_it_is_lost() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    live.start_state("file_based");
    let phone = live.connect("ide-android-1").await;
    let older = Older::start(&live).await;
    let (store, _) = of_home(215).await;
    older.keeps(&store.records()).await;

    // While the older one runs, there is nothing of this one.
    live.start_home();
    live.until("the cockpit is there", async || {
        let hears = "cockpit::dashboard::on-engine-change";
        serves(&phone, hears).await.as_deref() == Some("cockpit")
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    for id in ["cockpit::dashboard::get", "cockpit::context::get"] {
        assert_eq!(serves(&phone, id).await, None);
    }
    let answer = call(&phone, GET, json!({})).await.unwrap();
    assert_eq!(answer, json!({ "older": GET }));

    // It may be starting again: nobody takes its place at once.
    older.leaves().await;
    let left = Instant::now();
    tokio::time::sleep(Duration::from_secs(4)).await;
    let older = Older::start(&live).await;
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert_eq!(serves(&phone, APPLY).await.as_deref(), Some("home"));
    assert!(left.elapsed() > Duration::from_secs(10));

    older.leaves().await;
    let left = Instant::now();
    live.until("a call by the id of before is answered", async || {
        call(&phone, GET, json!({})).await.is_ok()
    })
    .await;
    assert!(left.elapsed() > Duration::from_secs(9), "{left:?}");
    for id in [GET, "cockpit::dashboard::get"] {
        assert_eq!(named(&phone, id).await, "Today");
    }
    let undo = json!({ "change_id": "last", "device": { "id": "mac", "name": "Ana's Mac" } });
    call(&phone, "home::undo", undo).await.unwrap();
    assert_eq!(named(&phone, "cockpit::dashboard::get").await, "Today 214");

    // An older one that is there first, once this one has moved.
    live.kill_home();
    live.until("its functions are gone", async || {
        serves(&phone, APPLY).await.is_none()
    })
    .await;
    let older = Older::start(&live).await;
    let old = json!({ "scope": "home_board", "key": "board" });
    let old = call(&older.iii, "home::state::get", old).await.unwrap();
    assert_eq!(
        (&old["v"], &old["moved_to"]),
        (&json!(2), &json!("cockpit"))
    );
    live.start_home();
    live.home_is_there(&phone).await;
    assert_eq!(named(&phone, "cockpit::dashboard::get").await, "Today 214");
    assert_eq!(serves(&phone, APPLY).await.as_deref(), Some("home"));

    // Its ids are this one's as soon as it is gone.
    older.leaves().await;
    let left = Instant::now();
    live.until("the ids of before are taken", async || {
        serves(&phone, APPLY).await.as_deref() == Some("cockpit")
    })
    .await;
    assert!(left.elapsed() < Duration::from_secs(5), "{left:?}");
    assert_eq!(named(&phone, GET).await, "Today 214");
}

/// What an older one kept, with the cockpit there and the older one gone.
async fn left_by_an_older_home(live: &mut Live) -> Arc<IIIClient> {
    live.start_engine().await;
    live.start_state("file_based");
    let phone = live.connect("ide-android-1").await;
    let older = Older::start(live).await;
    let (store, _) = of_home(21).await;
    older.keeps(&store.records()).await;
    live.start_home();
    live.until("the cockpit is there", async || {
        let hears = "cockpit::dashboard::on-engine-change";
        serves(&phone, hears).await.as_deref() == Some("cockpit")
    })
    .await;
    // It has seen who has the Dashboard.
    tokio::time::sleep(Duration::from_secs(1)).await;
    older.leaves().await;
    phone
}

#[test]
fn home_of_0_3_has_the_function_that_is_looked_for() {
    let home = include_str!("../../../home/src/main.rs");
    assert!(home.contains(&format!("const MOVED_FN: &str = \"{MOVED_FN}\";")));
}

/// The engine has one worker of a name, and this one is `home` of 0.3.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_home_that_says_it_moved_is_not_waited_for() {
    let Some(mut live) = Live::new() else { return };
    let phone = left_by_an_older_home(&mut live).await;
    let left = Instant::now();
    let home = live.connect("home").await;
    let moved = |_: Value| Ok::<_, Error>(json!({ "to": "cockpit" }));
    home.register_function(MOVED_FN, RegisterFunction::new(moved).private());
    live.until("a call by the id of before is answered", async || {
        call(&phone, GET, json!({})).await.is_ok()
    })
    .await;
    assert!(left.elapsed() < Duration::from_secs(3), "{left:?}");
    for id in [GET, "cockpit::dashboard::get"] {
        assert_eq!(named(&phone, id).await, "Today");
    }
    let undo = json!({ "change_id": "last", "device": { "id": "mac", "name": "Ana's Mac" } });
    call(&phone, "home::undo", undo).await.unwrap();
    assert_eq!(named(&phone, GET).await, "Today 20");
}

/// 0.2 is connected for a while before it has a function, as 0.3 is, and the
/// engine may still say the version of the one before. Only a `home` can say
/// that none comes back.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn an_older_home_that_starts_slowly_is_waited_for() {
    let Some(mut live) = Live::new() else { return };
    let phone = left_by_an_older_home(&mut live).await;
    let shop = live.connect("shop").await;
    let moved = |_: Value| Ok::<_, Error>(json!({}));
    shop.register_function(MOVED_FN, RegisterFunction::new(moved));
    let slow = Duration::from_secs(6);
    let (_older, seen) = tokio::join!(Older::start_slowly(&live, slow), async {
        let left = Instant::now();
        let mut seen = Vec::new();
        while left.elapsed() < Duration::from_secs(5) {
            seen.push(serves(&phone, APPLY).await);
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        seen
    });
    assert!(seen.iter().all(Option::is_none), "{seen:?}");
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert_eq!(serves(&phone, APPLY).await.as_deref(), Some("home"));
    assert_eq!(serves(&phone, "cockpit::dashboard::get").await, None);
}

/// The iii app looks for what an engine has when a worker comes, goes or is
/// registered, and not when a function does.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn an_app_that_looked_during_the_wait_is_told_to_look_again() {
    let Some(mut live) = Live::new() else { return };
    let phone = left_by_an_older_home(&mut live).await;
    let found = Arc::new(Mutex::new(None));
    let (look, finds) = (phone.clone(), found.clone());
    let looks = move |_: Value| {
        let (look, finds) = (look.clone(), finds.clone());
        async move {
            let there = serves(&look, "home::chat::get").await.is_some();
            *finds.lock().unwrap() = Some(there);
            Ok::<_, Error>(json!({}))
        }
    };
    phone.register_function("phone::looks", RegisterFunction::new_async(looks));
    let changed = Source::function("engine::on-workers-changed");
    let _observer = phone.observe(changed, "phone::looks");
    // A worker that goes is what made it look too early.
    live.connect("billing").await.shutdown_async().await;
    live.until("it looked, and found nothing", async || {
        *found.lock().unwrap() == Some(false)
    })
    .await;
    live.until("it looked again, and found the chat", async || {
        *found.lock().unwrap() == Some(true)
    })
    .await;
}

/// An engine that starts again takes whoever is first.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn whoever_comes_back_first_the_dashboard_is_there() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    live.start_state("file_based");
    live.start_home();
    let phone = live.connect_to_home("ide-android-1").await;
    let ops = json!({ "ops": [{ "op": "add_view", "name": "Shop" }] });
    call(&phone, "cockpit::dashboard::apply", ops)
        .await
        .unwrap();
    let _older = Older::start(&live).await;
    assert_eq!(serves(&phone, APPLY).await.as_deref(), Some("cockpit"));

    for restart in 1..=4 {
        live.kill_engine();
        live.start_engine().await;
        live.until("both are back", async || {
            let workers = call(&phone, "engine::workers::list", json!({})).await;
            let Ok(workers) = workers else { return false };
            let workers = workers["workers"].as_array().unwrap();
            ["home", "cockpit", "state"]
                .iter()
                .all(|name| workers.iter().any(|one| one["name"] == *name))
        })
        .await;
        live.home_is_there(&phone).await;
        let name = named(&phone, "cockpit::dashboard::get").await;
        assert_eq!(name, "Shop", "restart {restart}");
        let apply = serves(&phone, APPLY).await;
        println!("restart {restart}: {APPLY} is of {apply:?}");
    }
}
