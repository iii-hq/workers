//! The side bar with an engine, State and the worker as processes of their own:
//! who each caller is, what every device hears, and what a stop leaves.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use serde_json::{Value, json};
use serial_test::serial;

use crate::common::live::{Live, call, call_as_agent, defaults_of};
use crate::e2e::{Seen, code, mac, observe, observe_as, phone};
use crate::takeover_e2e::{Older, serves};

const GET: &str = "cockpit::sidebar::get";
const APPLY: &str = "cockpit::sidebar::apply";
const UNDO: &str = "cockpit::sidebar::undo";
const IMPORT: &str = "cockpit::sidebar::import";
const ON_CHANGED: &str = "cockpit::sidebar::on-changed";

fn why(answer: Result<Value, Error>) -> (String, String) {
    match answer {
        Err(Error::Remote { code, message, .. }) => (code, message),
        other => panic!("not refused: {other:?}"),
    }
}

/// The items of an answer, in a line.
fn items(answer: &Value) -> String {
    let items = answer["items"].as_array().unwrap().iter();
    let items = items.map(|entry| entry["item"].as_str().unwrap().replace("worker:", ""));
    items.collect::<Vec<_>>().join(" ")
}

fn rev(answer: &Value) -> u64 {
    answer["rev"].as_u64().unwrap()
}

fn brings(device: Value, items: &[&str]) -> Value {
    let items = items.iter().map(|item| match item.strip_prefix('~') {
        Some(item) => json!({ "item": item, "default": true }),
        None => json!({ "item": item }),
    });
    json!({ "device": device, "items": items.collect::<Vec<_>>() })
}

fn add(item: &str) -> Value {
    json!({ "ops": [{ "op": "add", "item": item }] })
}

async fn bar(iii: &IIIClient) -> Value {
    call(iii, GET, json!({})).await.unwrap()
}

fn revs(seen: &Seen) -> Vec<u64> {
    seen.lock().unwrap().iter().map(rev).collect()
}

/// A worker that serves `ids`, each `<ns>::native-ui` with a page.
async fn worker(live: &Live, name: &str, ids: &[&str]) -> Arc<IIIClient> {
    let iii = live.connect(name).await;
    for id in ids {
        let nothing = |_: Value| Ok::<_, Error>(json!({}));
        let mut function = RegisterFunction::new(nothing);
        if id.ends_with("::native-ui") {
            let app = json!({ "title": name, "icon": "star" });
            function = function.metadata(json!({ "native_ui": { "v": 1, "app": app } }));
        }
        iii.register_function(*id, function);
    }
    iii
}

/// The harness, with the conversations `s-1` and `s-2`.
async fn harness(live: &Live) -> Arc<IIIClient> {
    let iii = live.connect("harness").await;
    let get = |asked: Value| async move {
        let there = ["s-1", "s-2"].contains(&asked["session_id"].as_str().unwrap_or_default());
        let meta = json!({ "harness": "claude-code" });
        Ok::<_, Error>(json!({ "meta": there.then_some(meta) }))
    };
    iii.register_function("session::get", RegisterFunction::new_async(get));
    iii
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn the_apps_and_the_agents_share_one_side_bar() {
    let Some(live) = Live::start().await else {
        return;
    };
    let desktop = live.connect_to_home("iii-desktop-1").await;
    let android = live.connect_to_home("ide-android-1").await;
    let harness = harness(&live).await;
    let _kanban = worker(&live, "kanban", &["kanban::native-ui"]).await;
    let _shop = worker(
        &live,
        "acme-shop",
        &["orders::native-ui", "stock::native-ui"],
    )
    .await;
    let _queue = worker(&live, "queue", &["queue::list"]).await;
    let on_mac = observe_as(&desktop, "mac", ON_CHANGED).await;
    let on_phone = observe_as(&android, "phone", ON_CHANGED).await;
    live.until("the workers' functions are listed", async || {
        let unknown = call_as_agent(&harness, APPLY, add("orders")).await;
        why(unknown).0 == "COCKPIT_NO_SIDEBAR"
    })
    .await;

    // No device came yet.
    assert_eq!(bar(&harness).await, json!({ "rev": 0, "items": null }));
    let (code_, message) = why(call_as_agent(&harness, UNDO, json!({})).await);
    assert_eq!(code_, "COCKPIT_NO_SIDEBAR", "{message}");

    let first = ["dashboard", "chat", "worker:cron", "storage"];
    let first = call(&desktop, IMPORT, brings(mac(), &first)).await.unwrap();
    assert_eq!(items(&first), "dashboard chat cron storage");
    let second = ["~chat", "~workers", "tmux", "storage"];
    let second = brings(phone("fold"), &second);
    let second = call(&android, IMPORT, second).await.unwrap();
    assert_eq!(items(&second), "dashboard chat cron storage tmux");
    assert_eq!(rev(&second), rev(&first) + 1);

    // An agent, by the mark that its harness puts.
    let ops = json!([
        { "op": "add", "item": "Kanban", "before": "storage" },
        { "op": "move", "item": "tmux", "before": "home" },
    ]);
    let asked = json!({ "ops": ops, "note": "For the release" });
    let done = call_as_agent(&harness, APPLY, asked).await.unwrap();
    assert_eq!(items(&done), "tmux dashboard chat cron kanban storage");
    let agent = json!({ "kind": "agent", "session_id": "s-1", "harness": "claude-code" });
    assert_eq!(done["change"]["by"], agent);
    assert_eq!(
        done["change"]["did"],
        "Changed the side bar: added kanban; moved tmux"
    );
    assert_eq!(
        done["items"][4],
        json!({ "item": "worker:kanban", "by": agent })
    );
    let now = bar(&android).await;
    assert_eq!((&now["rev"], &now["items"]), (&done["rev"], &done["items"]));

    // And by what `iii call` says, which its shell fills in.
    let defaults = defaults_of(&desktop, "s-2").await;
    for id in [APPLY, UNDO] {
        assert!(defaults["default"][id].is_object(), "{id}: {defaults}");
    }
    let off = json!({ "ops": [{ "op": "remove", "item": "cron" }] });
    let off = live.cli_with(Some(&defaults), true, APPLY, &off).unwrap();
    assert_eq!(off["change"]["by"]["session_id"], "s-2");
    let orders = json!({ "ops": [{ "op": "add", "item": "orders" }], "session_id": "s-2" });
    let orders = live.cli(true, APPLY, &orders).unwrap();
    assert_eq!(items(&orders), "tmux dashboard chat kanban storage orders");

    for (said, is, words) in [
        (
            "acme-shop",
            "COCKPIT_BAD_OP",
            "worker:orders and worker:stock",
        ),
        ("queue", "COCKPIT_NO_PAGE", "no page"),
        ("kanbam", "COCKPIT_UNKNOWN_WORKER", "\"kanban\""),
        ("ide", "COCKPIT_UNKNOWN_WORKER", "ide"),
        ("kanban", "COCKPIT_ALREADY_THERE", "a move"),
    ] {
        let (code, message) = why(call_as_agent(&harness, APPLY, add(said)).await);
        assert_eq!(code, is, "{said}: {message}");
        assert!(message.contains(words), "{message}");
    }
    for stays in ["chat", "home"] {
        let off = json!({ "ops": [{ "op": "remove", "item": stays }] });
        let refused = call_as_agent(&harness, APPLY, off).await;
        assert_eq!(code(refused), "COCKPIT_STAYS");
    }

    // The person, by the device that their app said: each undoes its own.
    let off = json!({ "ops": [{ "op": "remove", "item": "dashboard" }], "change_id": "mac-1" });
    let off = call(&desktop, APPLY, off).await.unwrap();
    assert_eq!(off["change"]["by"]["device"]["name"], "Ana's Mac");
    assert_eq!(off["change"]["id"], "mac-1");
    let queue = call(&android, APPLY, add("worker:queue")).await.unwrap();
    assert_eq!(queue["change"]["by"]["device"]["id"], "fold");
    let back = call(&desktop, UNDO, json!({})).await.unwrap();
    assert_eq!(back["change"]["undo_of"], "mac-1");
    assert_eq!(
        items(&back),
        "tmux dashboard chat kanban storage orders queue"
    );
    let back = call_as_agent(&harness, UNDO, json!({})).await.unwrap();
    assert_eq!(back["change"]["undo_of"], done["change"]["id"]);
    assert_eq!(items(&back), "dashboard chat storage tmux orders queue");
    // What somebody took off is passed over, and the tools that are new come.
    let started = json!({ "from": "get-started", "ops": [
        { "op": "add", "item": "worker:cron" }, { "op": "add", "item": "worker:stock" },
    ] });
    let started = call(&desktop, APPLY, started).await.unwrap();
    assert_eq!(
        items(&started),
        "dashboard chat storage tmux orders queue stock"
    );
    assert_eq!(started["skipped"][0]["item"], "worker:cron");
    assert_eq!(started["skipped"][0]["code"], "COCKPIT_TAKEN_OFF");
    assert_eq!(started["skipped"][0]["by"]["session_id"], "s-2");

    // Every device heard each of them once, in their order, with the whole list.
    let all: Vec<u64> = (rev(&first)..=rev(&started)).collect();
    for seen in [&on_mac, &on_phone] {
        live.until("every change was told", async || {
            revs(seen).len() >= all.len()
        })
        .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(revs(seen), all);
        let seen = seen.lock().unwrap();
        let last = seen.last().unwrap();
        assert_eq!(last["items"], started["items"]);
        assert_eq!(last["change"], started["change"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn nobody_else_arranges_it_or_speaks_for_a_device() {
    let Some(live) = Live::start().await else {
        return;
    };
    let app = live.connect_to_home("iii-desktop-1").await;
    let harness = harness(&live).await;
    let worker = live.connect("kanban").await;
    let begins = brings(mac(), &["chat", "dashboard"]);
    for refused in [
        call_as_agent(&harness, IMPORT, begins.clone()).await,
        call_as_agent(&app, IMPORT, begins.clone()).await,
        call(&worker, IMPORT, begins.clone()).await,
    ] {
        let (code, message) = why(refused);
        assert_eq!(code, "COCKPIT_PERSON_ONLY", "{message}");
        assert!(message.contains("cockpit::sidebar::apply"), "{message}");
    }
    let by_cli = live.cli(true, IMPORT, &begins).unwrap_err();
    assert_eq!(by_cli["code"], "COCKPIT_PERSON_ONLY", "{by_cli}");
    call(&app, IMPORT, begins).await.unwrap();

    let scripts = [live.connect("code-runner").await, live.connect("fp").await];
    for (id, asked) in [(APPLY, add("tmux")), (UNDO, json!({}))] {
        let (code, message) = why(call(&worker, id, asked.clone()).await);
        assert_eq!(code, "COCKPIT_FORBIDDEN", "{message}");
        for script in &scripts {
            let (code, message) = why(call_as_agent(script, id, asked.clone()).await);
            assert_eq!(code, "COCKPIT_FORBIDDEN", "{message}");
        }
        // Nobody makes the worker say that it changed, and a mark wins over a word.
        let mut another = asked.clone();
        another["session_id"] = json!("s-2");
        let (code, message) = why(call_as_agent(&harness, id, another).await);
        assert_eq!(code, "COCKPIT_BAD_OP", "{message}");
    }
    call(&app, ON_CHANGED, json!({})).await.unwrap_err();
    let now = bar(&worker).await;
    assert_eq!(items(&now), "chat dashboard");

    let bad = json!({ "ops": [{ "op": "add", "item": "tmux" }, { "op": "move", "item": "chat" }] });
    let (code, message) = why(call(&app, APPLY, bad).await);
    assert_eq!(code, "COCKPIT_BAD_OP");
    assert!(
        message.starts_with("ops[1]: a move says `before`"),
        "{message}"
    );
    assert_eq!(bar(&app).await, now);
    let stale = json!({ "ops": [{ "op": "add", "item": "tmux" }], "if_rev": rev(&now) - 1 });
    assert_eq!(why(call(&app, APPLY, stale).await).0, "COCKPIT_STALE");
}

/// A widget is an agent's page that acts as the person touches it: it can't have
/// them arrange the bar.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_widget_that_wants_the_side_bar_is_not_written() {
    let Some(live) = Live::start().await else {
        return;
    };
    let app = live.connect_to_home("iii-desktop-1").await;
    let harness = harness(&live).await;
    // By it the widgets know that the harness keeps agents out of what is the person's.
    for id in ["harness::outside::judge", "harness::send"] {
        let nothing = |_: Value| Ok::<_, Error>(json!({}));
        harness.register_function(id, RegisterFunction::new(nothing));
    }
    live.until("the widgets are on", async || {
        let on = json!({ "id": "cockpit", "value": { "widgets": "on" } });
        let _ = call(&app, "configuration::set", on).await;
        let listed = call_as_agent(&harness, "cockpit::widgets::list", json!({}));
        listed.await.is_ok()
    })
    .await;
    let source = "import { Text } from '@iii-dev/native-ui'\n\nexport default function Main() {\n  \
                  return <Text>Hello, Ana</Text>\n}\n";
    let widget = |list: &str, ids: Value| {
        let mut widget = json!({ "title": "Hello", "text": "Hello, Ana", "source": source });
        widget[list] = ids;
        widget
    };
    const WRITE: &str = "cockpit::widgets::write";
    for (list, ids) in [
        ("calls", vec![GET, APPLY, UNDO, IMPORT]),
        ("observes", vec![ON_CHANGED, APPLY]),
    ] {
        for id in ids {
            let refused = call_as_agent(&harness, WRITE, widget(list, json!([id]))).await;
            let (_, message) = why(refused);
            let words = format!("`{list}` has '{id}': no widget reaches cockpit::*");
            assert!(message.contains(&words), "{message}");
        }
    }
    // It is for that alone that it was refused.
    let written = call_as_agent(&harness, WRITE, widget("calls", json!([]))).await;
    assert!(written.unwrap()["widget_id"].is_string());
}

/// State keeps for `cockpit` the scopes that the release before asked for, and is
/// not started again when the worker is updated.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn after_an_update_from_the_release_before_it_is_kept_as_well() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    live.start_state("file_based");
    let older = live.connect("cockpit").await;
    let changes = (0..16).map(|nth| format!("cockpit_changes_{nth:02}"));
    let scopes = ["cockpit_board", "cockpit_chat", "cockpit_context"].map(String::from);
    let scopes = scopes.into_iter().chain(changes);
    let claim = json!({ "functions_prefix": "cockpit", "scopes": scopes.collect::<Vec<_>>() });
    live.until("State keeps the scopes of before", async || {
        let claim = claim.clone();
        call(&older, "state::claim-namespace", claim).await.is_ok()
    })
    .await;
    let put = json!({ "scope": "cockpit_sidebar", "key": "list", "value": 1, "durable": true });
    let put = call(&older, "cockpit::state::compare-and-set", put).await;
    put.expect_err("the scope is new");
    older.shutdown_async().await;

    live.start_home();
    let app = live.connect_to_home("iii-desktop-1").await;
    let first = brings(mac(), &["chat", "worker:cron"]);
    let first = call(&app, IMPORT, first).await.unwrap();
    call(&app, APPLY, add("tmux")).await.unwrap();
    let views = json!({ "ops": [{ "op": "add_view", "name": "Night" }], "device": mac() });
    call(&app, "cockpit::dashboard::apply", views)
        .await
        .unwrap();
    live.kill_home();
    live.start_home();
    live.home_is_there(&app).await;
    let now = bar(&app).await;
    assert_eq!(items(&now), "chat cron tmux");
    assert_eq!(rev(&now), rev(&first) + 1);
}

/// An older `home` has the Dashboard until it leaves. It never had a side bar.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn beside_an_older_home_the_side_bar_is_there() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    live.start_state("file_based");
    let app = live.connect("ide-android-1").await;
    let _older = Older::start(&live).await;
    live.start_home();
    live.until("the side bar can be read", async || {
        call(&app, GET, json!({})).await.is_ok()
    })
    .await;
    let first = brings(phone("fold"), &["chat", "worker:cron"]);
    call(&app, IMPORT, first).await.unwrap();
    let done = call(&app, APPLY, add("tmux")).await.unwrap();
    assert_eq!(items(&done), "chat cron tmux");
    assert_eq!(serves(&app, "cockpit::dashboard::get").await, None);
    let older = call(&app, "home::get", json!({})).await.unwrap();
    assert_eq!(older, json!({ "older": "home::get" }));
}

/// Ana opens the app on two devices at once, the first time.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn two_devices_that_come_at_once_make_one_side_bar() {
    let Some(live) = Live::start().await else {
        return;
    };
    let desktop = live.connect_to_home("iii-desktop-1").await;
    let android = live.connect_to_home("ide-android-1").await;
    let seen = observe(&android, ON_CHANGED).await;
    let (one, other) = tokio::join!(
        call(
            &desktop,
            IMPORT,
            brings(mac(), &["chat", "worker:kanban", "ide"])
        ),
        call(
            &android,
            IMPORT,
            brings(phone("fold"), &["worker:cron", "ide"])
        ),
    );
    let (one, other) = (one.unwrap(), other.unwrap());
    assert_eq!(rev(&one).abs_diff(rev(&other)), 1);
    let now = bar(&desktop).await;
    let all = items(&now);
    assert!(
        ["chat kanban ide cron", "chat cron ide kanban"].contains(&all.as_str()),
        "{all}"
    );
    // Brought again, by an app that did not hear the answer: nothing changes.
    let again = brings(mac(), &["chat", "worker:kanban", "ide"]);
    let again = call(&desktop, IMPORT, again).await.unwrap();
    assert_eq!(
        (&again["rev"], &again["items"]),
        (&now["rev"], &now["items"])
    );
    live.until("both were told", async || revs(&seen).len() >= 2)
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(revs(&seen), [rev(&now) - 1, rev(&now)]);
}

/// The worker is killed again and again while an app sends its changes, and sends
/// again what it has no answer to: each is done once and none is lost. What is
/// told is told in order, with the list as it was, up to the last one.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn killed_in_the_middle_of_a_change_it_did_it_once_or_not_at_all() {
    const CHANGES: usize = 30;
    let Some(mut live) = Live::start().await else {
        return;
    };
    let app = live.connect_to_home("iii-desktop-1").await;
    let seen = observe(&app, ON_CHANGED).await;
    let begin = call(&app, IMPORT, brings(mac(), &["chat"])).await.unwrap();
    let killed = Arc::new(AtomicU64::new(0));
    let sending = tokio::spawn({
        let (app, killed) = (app.clone(), killed.clone());
        async move {
            let mut answers = Vec::new();
            for n in 0..CHANGES {
                // However fast this machine is, not all are done before it dies.
                while killed.load(Ordering::SeqCst) < n as u64 / 10 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                let op = json!({ "op": "add", "item": format!("worker:w{n}") });
                let asked = json!({ "ops": [op], "change_id": format!("c{n}") });
                loop {
                    let sent = call(&app, APPLY, asked.clone());
                    let sent = tokio::time::timeout(Duration::from_secs(2), sent).await;
                    match sent {
                        Ok(Ok(done)) => break answers.push(done),
                        Ok(Err(Error::Remote { code, message, .. }))
                            if code.starts_with("COCKPIT_")
                                && code != "COCKPIT_STATE_UNAVAILABLE" =>
                        {
                            panic!("{code}: {message}")
                        }
                        _ => tokio::time::sleep(Duration::from_millis(50)).await,
                    }
                }
            }
            answers
        }
    });
    let mut kills = 0;
    while !sending.is_finished() {
        tokio::time::sleep(Duration::from_millis(137 + 41 * (kills % 5))).await;
        live.kill_home();
        live.start_home();
        live.home_is_there(&app).await;
        kills += 1;
        killed.store(kills, Ordering::SeqCst);
    }
    let answers = sending.await.unwrap();
    assert!(kills >= 2, "{kills}");
    let now = bar(&app).await;
    let all: Vec<_> = (0..CHANGES).map(|n| format!("w{n}")).collect();
    assert_eq!(items(&now), format!("chat {}", all.join(" ")));
    assert_eq!(rev(&now), rev(&begin) + CHANGES as u64, "each once");
    for (n, done) in answers.iter().enumerate() {
        assert_eq!(done["change"]["id"], format!("c{n}"));
    }
    live.until("the last one was told", async || {
        revs(&seen).last() == Some(&rev(&now))
    })
    .await;
    // The last before a stop may come twice. And one that the engine took from the
    // worker just before it was killed may not get to who observes: what comes
    // next has the whole list.
    let mut told = revs(&seen);
    assert!(told.is_sorted(), "{told:?}");
    told.dedup();
    assert_eq!(told[0], rev(&begin));
    let missed = CHANGES + 1 - told.len();
    assert!(missed as u64 <= kills, "{missed} of {kills}: {told:?}");
    for event in seen.lock().unwrap().iter() {
        let done = usize::try_from(rev(event) - rev(&begin)).unwrap();
        let was = ["chat"]
            .into_iter()
            .chain(all[..done].iter().map(String::as_str));
        assert_eq!(items(event), was.collect::<Vec<_>>().join(" "));
        if done > 0 {
            assert_eq!(event["change"]["id"], format!("c{}", done - 1));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn it_outlives_the_worker_the_engine_and_state() {
    let Some(mut live) = Live::start().await else {
        return;
    };
    let app = live.connect_to_home("iii-desktop-1").await;
    let seen = observe(&app, ON_CHANGED).await;
    let begins = brings(mac(), &["chat", "dashboard", "worker:cron"]);
    call(&app, IMPORT, begins).await.unwrap();
    let off = json!({ "ops": [{ "op": "remove", "item": "cron" }] });
    let off = call(&app, APPLY, off).await.unwrap();
    let kept = bar(&app).await;

    // Without State it is still read, and not changed.
    live.kill_state();
    live.until("a change is refused", async || {
        let refused = call(&app, APPLY, add("tmux")).await;
        why(refused).0 == "COCKPIT_STATE_UNAVAILABLE"
    })
    .await;
    assert_eq!(bar(&app).await, kept);
    live.start_state("file_based");

    live.kill_home();
    live.start_home();
    live.until("the worker has it", async || {
        call(&app, GET, json!({}))
            .await
            .is_ok_and(|now| now == kept)
    })
    .await;
    live.kill_engine();
    live.start_engine().await;
    live.until("the engine has it", async || {
        call(&app, GET, json!({}))
            .await
            .is_ok_and(|now| now == kept)
    })
    .await;
    // A start tells nothing that was told, and what was done can be taken back.
    let back = json!({ "change_id": off["change"]["id"] });
    live.until("a change is done", async || {
        call(&app, UNDO, back.clone()).await.is_ok()
    })
    .await;
    assert_eq!(items(&bar(&app).await), "chat dashboard cron");
    live.until("it was told", async || {
        revs(&seen).last() == Some(&(rev(&off) + 1))
    })
    .await;
    let mut told = revs(&seen);
    told.dedup();
    assert_eq!(told, [rev(&off) - 1, rev(&off), rev(&off) + 1]);

    // A State that lost everything is given it again.
    live.kill_state();
    std::thread::sleep(Duration::from_millis(200));
    live.start_state("in_memory");
    live.until("State has it", async || {
        live.log("home").contains("the side bar") || call(&app, APPLY, add("tmux")).await.is_ok()
    })
    .await;
    live.until("the change is there", async || {
        items(&bar(&app).await).starts_with("chat dashboard cron")
    })
    .await;
    live.kill_home();
    live.start_home();
    live.until("the worker reads it back", async || {
        call(&app, GET, json!({}))
            .await
            .is_ok_and(|now| now["items"].is_array())
    })
    .await;
    assert!(items(&bar(&app).await).starts_with("chat dashboard cron"));
}
