//! The worker against an engine and State of its own: see `common/live.rs`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::common::live::{Live, call, call_as_agent, defaults_of};
use cockpit::dashboard::bus::{Bus, EngineBus, Event};
use cockpit::dashboard::model::Board;
use iii_sdk::errors::Error;
use iii_sdk::runtime::IIIConnectionState;
use iii_sdk::{Capture, IIIClient, ObserverOptions, RegisterFunction, Source};
use serde_json::{Value, json};
use serial_test::serial;

pub type Seen = Arc<Mutex<Vec<Value>>>;

pub fn code(answer: Result<Value, Error>) -> String {
    match answer {
        Err(Error::Remote { code, .. }) => code,
        other => panic!("not refused: {other:?}"),
    }
}

/// What a refusal says, and its data.
fn refused(answer: Result<Value, Error>) -> (String, Option<Value>) {
    let Err(Error::Remote {
        code,
        message,
        stacktrace,
    }) = answer
    else {
        panic!("not refused: {answer:?}");
    };
    assert_eq!(code, "COCKPIT_NOTHING_TO_UNDO");
    let data = stacktrace.map(|data| serde_json::from_str(&data).expect("data"));
    (message, data)
}

/// What an observer of `event` is told.
pub async fn observe(iii: &IIIClient, event: &str) -> Seen {
    observe_as(iii, "test", event).await
}

/// Two that observe the same have each a function of its own, under `who`.
pub async fn observe_as(iii: &IIIClient, who: &str, event: &str) -> Seen {
    let seen = Seen::default();
    let into = seen.clone();
    let target = format!("{who}::{}", event.replace("::", "-"));
    iii.register_function(
        &target,
        RegisterFunction::new(move |told: Value| {
            into.lock().unwrap().push(told["output"].clone());
            Ok::<_, Error>(json!({}))
        }),
    );
    let source = Source::function(event).capture([Capture::Output]);
    // One at a time, or the engine gives it several at once, in no order.
    let one = ObserverOptions::default().max_in_flight(1);
    let observer = iii.observe_with(source, &target, one);
    observer.ready().await.expect("the event is observed");
    // It lives as long as the connection.
    std::mem::forget(observer);
    seen
}

fn revs(seen: &Seen) -> Vec<u64> {
    let seen = seen.lock().unwrap();
    seen.iter()
        .map(|event| event["rev"].as_u64().unwrap())
        .collect()
}

fn board(answer: Value) -> Board {
    serde_json::from_value(answer).unwrap()
}

async fn get(iii: &IIIClient) -> Board {
    board(
        call(iii, "cockpit::dashboard::get", json!({}))
            .await
            .unwrap(),
    )
}

pub fn mac() -> Value {
    json!({ "id": "mac", "name": "Ana's Mac", "form": "computer" })
}

fn today(items: &[&str]) -> Value {
    let items: Vec<_> = items
        .iter()
        .map(|kind| json!({ "id": kind, "kind": kind, "size": "M" }))
        .collect();
    json!({ "device": mac(), "items": items, "saved": true })
}

fn add(kind: &str, id: &str) -> Value {
    json!({ "ops": [{ "op": "add", "view": "Today", "kind": kind }], "change_id": id })
}

/// The agent changes a thing, a device the same thing after it, and the agent
/// takes its own back.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn an_agents_undo_leaves_what_a_device_changed_after_it() {
    let Some(live) = Live::start().await else {
        return;
    };
    let phone = live.connect_to_home("ide-android-1").await;
    let views = json!([
        { "op": "add_view", "id": "today", "name": "Today", "items": [
            { "kind": "chat" }, { "kind": "tmux", "size": "M" }, { "kind": "engine" },
            { "kind": "queue/live", "id": "live", "params": { "queue": "mail.out" } },
        ] },
        { "op": "add_view", "id": "night", "name": "Night", "opens": { "from": "22:00", "to": "06:00" } },
    ]);
    let ana = async |ops: Value| {
        let ops = json!({ "ops": ops, "device": mac(), "strict": false });
        let done = call(&phone, "cockpit::dashboard::apply", ops)
            .await
            .unwrap();
        assert_eq!(done["skipped"], json!([]));
    };
    let agent = async |ops: Value| {
        let ops = json!({ "ops": ops, "strict": false });
        call_as_agent(&phone, "cockpit::dashboard::apply", ops)
            .await
            .unwrap();
    };
    ana(views).await;
    for (op, mine, hers, what) in [
        (
            json!({ "op": "resize", "view": "today", "id": "tmux" }),
            json!({ "size": "L" }),
            json!({ "size": "S" }),
            "the size of tmux since, so it stays",
        ),
        (
            json!({ "op": "params", "view": "today", "id": "live" }),
            json!({ "params": { "queue": "webhooks.out" } }),
            json!({ "params": { "queue": "inventory.sync" } }),
            "the settings of Live (Queue) since, so they stay",
        ),
        (
            json!({ "op": "set_view", "view": "night" }),
            json!({ "name": "Late" }),
            json!({ "name": "Evening" }),
            "renamed",
        ),
        (
            json!({ "op": "set_view", "view": "night" }),
            json!({ "opens": { "from": "20:00", "to": "06:00" } }),
            json!({ "opens": { "from": "23:00", "to": "07:00" } }),
            "the hours of \"Evening\" since, so they stay",
        ),
        (
            json!({ "op": "move", "view": "today", "id": "engine" }),
            json!({ "at": 0 }),
            json!({ "at": 9 }),
            "moved Engine",
        ),
        (
            json!({ "op": "add_view" }),
            json!({ "id": "shop", "name": "Shop", "items": [{ "kind": "chat" }] }),
            json!({ "op": "add", "view": "shop", "kind": "tmux" }),
            "put tmux in \"Shop\" since, so \"Shop\" stays",
        ),
    ] {
        let with = |keys: Value| {
            let mut op = op.clone();
            let keys = keys.as_object().unwrap().clone();
            op.as_object_mut().unwrap().extend(keys);
            json!([op])
        };
        agent(with(mine)).await;
        ana(with(hers)).await;
        let left = get(&phone).await;
        let undone = call_as_agent(&phone, "cockpit::dashboard::undo", json!({})).await;
        let (message, data) = refused(undone);
        assert!(message.starts_with("Ana's Mac "), "{message}");
        assert!(message.contains(what), "{message}");
        assert_eq!((message.lines().count(), data), (1, None));
        assert_eq!(get(&phone).await, left);
    }

    // The way out of a dead end goes beside the sentence. A model gets only the
    // message, so there it is a line of its own.
    let resize =
        |size: &str| json!([{ "op": "resize", "view": "today", "id": "tmux", "size": size }]);
    let add = json!({ "op": "add", "view": "today", "id": "files", "kind": "folders" });
    let ops = json!({ "ops": [add], "note": "Folders at hand" });
    let added = call_as_agent(&phone, "cockpit::dashboard::apply", ops)
        .await
        .unwrap();
    agent(resize("L")).await;
    ana(resize("M")).await;
    let earlier =
        json!({ "earlier": { "change_id": added["change"]["id"], "note": "Folders at hand" } });
    let said = "Ana's Mac changed the size of tmux in \"Today\" since, so it stays. Your change before that, Recent folders added to \"Today\", can still be taken back.";
    let (message, data) =
        refused(call_as_agent(&phone, "cockpit::dashboard::undo", json!({})).await);
    let (sentence, last) = message.split_once('\n').unwrap();
    assert_eq!(sentence, said);
    assert_eq!(serde_json::from_str::<Value>(last).unwrap(), earlier);
    assert_eq!(data, Some(earlier));
    // A person's app shows the message as it is.
    let ask = json!({ "device": { "id": "tab", "name": "Ana's tablet", "form": "tablet" } });
    let (message, data) = refused(call(&phone, "cockpit::dashboard::undo", ask).await);
    assert_eq!(message.lines().count(), 1, "{message}");
    assert!(data.unwrap()["last"]["change_id"].is_string());
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_person_and_an_agent_arrange_home_and_every_device_hears() {
    let Some(live) = Live::start().await else {
        return;
    };
    let phone = live.connect_to_home("ide-android-1").await;
    let changes = observe(&phone, "cockpit::dashboard::on-changed").await;
    let shown = observe(&phone, "cockpit::dashboard::on-show").await;
    assert_eq!(get(&phone).await.views, []);

    let brought = call(
        &phone,
        "cockpit::dashboard::import",
        today(&["chat", "tmux"]),
    )
    .await;
    let brought = brought.unwrap();
    let view = brought["view"].as_str().unwrap().to_string();
    assert_eq!(brought["board"]["views"][0]["name"], "Today");
    assert_eq!(brought["board"]["takes"], json!(["page"]));
    assert_eq!(
        brought["board"]["views"][0]["made_by"]["device"]["name"],
        "Ana's Mac"
    );

    // Nobody shows the Dashboard yet.
    let nobody = call(
        &phone,
        "cockpit::dashboard::show",
        json!({ "view": "Today" }),
    )
    .await;
    let nowhere = json!({ "device": null, "did": "No device shows the Dashboard now" });
    assert_eq!(nobody.unwrap(), nowhere);
    let temp = json!({ "ops": [{ "op": "add_view", "name": "Sync", "temp": true }] });
    let refused = call_as_agent(&phone, "cockpit::dashboard::apply", temp.clone()).await;
    assert_eq!(code(refused), "COCKPIT_BAD_OP");

    let here = json!({ "device": mac(), "view": view, "visible": true });
    let here = call(&phone, "cockpit::dashboard::here", here)
        .await
        .unwrap();
    assert_eq!(here, json!({ "ok": true }));
    let look = call_as_agent(&phone, "cockpit::dashboard::look", json!({}))
        .await
        .unwrap();
    assert_eq!(look["view"], *view);
    assert_eq!(look["devices"][0]["name"], "Ana's Mac");
    assert_eq!(look["did"], "Looked at Today, 2 widgets");
    let text = look["text"].as_str().unwrap();
    for said in [
        "Ana's Mac (computer, id mac) shows \"Today\"",
        "1. chat | Chat (chat) | M",
    ] {
        assert!(text.contains(said), "{text}");
    }

    // An agent changes it.
    let ops = json!({
        "ops": [
            { "op": "add", "view": "today", "kind": "engine", "before": "tmux" },
            { "op": "resize", "view": "today", "id": "chat", "size": "L" },
        ],
        "note": "The engine beside the terminals",
    });
    let done = call_as_agent(&phone, "cockpit::dashboard::apply", ops)
        .await
        .unwrap();
    let rev = brought["rev"].as_u64().unwrap();
    assert_eq!(
        (&done["prev_rev"], &done["rev"]),
        (&json!(rev), &json!(rev + 1))
    );
    assert_eq!(
        done["change"]["ops"],
        json!([
            { "op": "add", "view": view, "id": "engine", "kind": "engine", "size": "M", "at": 1 },
            { "op": "resize", "view": view, "id": "chat", "size": "L" },
        ])
    );
    live.until("the change is told", async || {
        revs(&changes) == [rev, rev + 1]
    })
    .await;
    let arranged = done["change"]["id"].clone();
    let told = changes.lock().unwrap()[1].clone();
    assert_eq!(told["by"], json!({ "kind": "agent", "session_id": "s-1" }));
    assert_eq!(told["note"], "The engine beside the terminals");
    assert_eq!(told["did"], "Changed Today, 3 widgets");
    assert_eq!(done["change"]["did"], told["did"]);
    assert_eq!(told["ops"], done["change"]["ops"]);
    assert_eq!(told["views"], done["views"]);
    assert_eq!(told["order"], json!([view]));

    // Its view for an answer is the device's that looks at the Dashboard.
    let done = call_as_agent(&phone, "cockpit::dashboard::apply", temp)
        .await
        .unwrap();
    assert_eq!(done["views"][0]["temp"]["device"], "mac");
    let point = json!({ "view": "Today", "widgets": ["engine"], "for_ms": 3000 });
    let pointed = call_as_agent(&phone, "cockpit::dashboard::show", point)
        .await
        .unwrap();
    assert_eq!(pointed["device"]["id"], "mac");
    assert_eq!(pointed["did"], "Pointed at Engine");
    for (what, did) in [
        (json!({ "view": "Today" }), "Opened Today"),
        (
            json!({ "widgets": ["chat", "engine", "tmux"] }),
            "Pointed at Chat and 2 more",
        ),
        (json!({ "clear": true }), "Stopped pointing"),
    ] {
        let done = call_as_agent(&phone, "cockpit::dashboard::show", what)
            .await
            .unwrap();
        assert_eq!(done["did"], did);
    }
    live.until("it is told", async || !shown.lock().unwrap().is_empty())
        .await;
    assert_eq!(
        shown.lock().unwrap()[0],
        json!({
            "device": "mac", "view": view, "widgets": ["engine"], "for_ms": 3000,
            "clear": false, "by": { "kind": "agent", "session_id": "s-1" },
        })
    );
    let wrong = json!({ "widgets": ["storage"] });
    assert_eq!(
        code(call(&phone, "cockpit::dashboard::show", wrong).await),
        "COCKPIT_UNKNOWN_WIDGET"
    );
    assert_eq!(
        code(call(&phone, "cockpit::dashboard::show", json!({})).await),
        "COCKPIT_BAD_OP"
    );

    // The agent takes back its last. The person's device made neither, so it
    // says which it takes back.
    let undone = call_as_agent(&phone, "cockpit::dashboard::undo", json!({})).await;
    assert_eq!(undone.unwrap()["order"], json!([view]));
    let mut undo = json!({ "device": mac() });
    let refused = call(&phone, "cockpit::dashboard::undo", undo.clone()).await;
    assert_eq!(code(refused), "COCKPIT_NOTHING_TO_UNDO");
    undo["change_id"] = arranged.clone();
    call(&phone, "cockpit::dashboard::undo", undo)
        .await
        .unwrap();
    let now = get(&phone).await;
    let kinds: Vec<_> = now.views[0].items.iter().map(|item| &item.kind).collect();
    assert_eq!(kinds, ["chat", "tmux"]);
    assert_eq!(now.views[0].items[0].size, "M");
    live.until("all is told", async || {
        revs(&changes) == (rev..rev + 5).collect::<Vec<_>>()
    })
    .await;
    let told = changes.lock().unwrap()[4].clone();
    assert_eq!(told["undo"], true);
    assert_eq!(told["undo_of"], arranged);
    assert_eq!(told["did"], "Undid “Changed Today, 3 widgets”");
    assert_eq!(told["by"]["device"]["name"], "Ana's Mac");
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_device_is_known_by_its_name() {
    let Some(live) = Live::start().await else {
        return;
    };
    let iii = live.connect_to_home("ide-android-1").await;
    let shown = observe(&iii, "cockpit::dashboard::on-show").await;
    call(&iii, "cockpit::dashboard::import", today(&["chat"]))
        .await
        .unwrap();
    let phone = json!({ "id": "phone-1", "name": "Ana's phone", "form": "phone" });
    let here = |device: Value, visible: bool| json!({ "device": device, "visible": visible });
    call(&iii, "cockpit::dashboard::here", here(mac(), true))
        .await
        .unwrap();
    call(&iii, "cockpit::dashboard::here", here(phone.clone(), true))
        .await
        .unwrap();

    let show = |device: &str| json!({ "view": "Today", "device": device });
    for (named, id) in [("ana's mac", "mac"), ("phone-1", "phone-1")] {
        let shown = call_as_agent(&iii, "cockpit::dashboard::show", show(named))
            .await
            .unwrap();
        assert_eq!(shown["device"]["id"], id);
    }
    // Without a name: who came to the Dashboard last.
    let last = json!({ "clear": true });
    let last = call_as_agent(&iii, "cockpit::dashboard::show", last)
        .await
        .unwrap();
    assert_eq!(last["device"]["name"], "Ana's phone");
    live.until("each is told", async || shown.lock().unwrap().len() == 3)
        .await;
    let nobodys = call_as_agent(&iii, "cockpit::dashboard::show", show("Leo's Mac")).await;
    assert_eq!(code(nobodys), "COCKPIT_BAD_OP");

    let temp = |device: &str| json!({ "ops": [{ "op": "add_view", "name": "Sync", "temp": { "device": device } }] });
    let done = call_as_agent(&iii, "cockpit::dashboard::apply", temp("Ana's Mac")).await;
    assert_eq!(done.unwrap()["views"][0]["temp"]["device"], "mac");
    let nobodys = call_as_agent(&iii, "cockpit::dashboard::apply", temp("Leo's Mac")).await;
    assert_eq!(code(nobodys), "COCKPIT_BAD_OP");

    // A call sent again after the name in it left is the same call.
    let mut again = temp("Ana's phone");
    again["change_id"] = json!("sync-phone");
    let first = call_as_agent(&iii, "cockpit::dashboard::apply", again.clone())
        .await
        .unwrap();
    let renamed = json!({ "id": "phone-1", "name": "Ana's new phone", "form": "phone" });
    call(&iii, "cockpit::dashboard::here", here(renamed, true))
        .await
        .unwrap();
    let nobodys = call_as_agent(&iii, "cockpit::dashboard::apply", temp("Ana's phone")).await;
    assert_eq!(code(nobodys), "COCKPIT_BAD_OP");
    let same = call_as_agent(&iii, "cockpit::dashboard::apply", again.clone()).await;
    assert_eq!(same.unwrap(), first);
    again["ops"] = json!([{ "op": "add_view", "name": "Another" }]);
    let other = call_as_agent(&iii, "cockpit::dashboard::apply", again).await;
    assert_eq!(code(other), "COCKPIT_BAD_OP");

    // Without a name it has its form's.
    for (form, name) in [
        ("phone", "Phone"),
        ("tablet", "Tablet"),
        ("computer", "Computer"),
    ] {
        let mut layout = today(&["folders", form]);
        layout["device"] = json!({ "id": form, "name": " ", "form": form });
        let brought = call(&iii, "cockpit::dashboard::import", layout)
            .await
            .unwrap();
        let views = brought["board"]["views"].as_array().unwrap();
        assert_eq!(views.last().unwrap()["name"], name);
        assert_eq!(views.last().unwrap()["made_by"]["device"]["name"], name);
    }

    // One that went away shows nothing.
    call(&iii, "cockpit::dashboard::here", here(phone, false))
        .await
        .unwrap();
    let away = call_as_agent(&iii, "cockpit::dashboard::show", show("phone-1")).await;
    assert_eq!(code(away), "COCKPIT_BAD_OP", "nothing is kept of it");
    call(&iii, "cockpit::dashboard::here", here(mac(), false))
        .await
        .unwrap();
    let away = call_as_agent(&iii, "cockpit::dashboard::show", show("mac")).await;
    assert_eq!(away.unwrap()["device"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn agents_speak_for_no_device() {
    let Some(live) = Live::start().await else {
        return;
    };
    let iii = live.connect_to_home("ide-android-1").await;
    let refused = call_as_agent(&iii, "cockpit::dashboard::import", today(&["chat"])).await;
    assert_eq!(code(refused), "COCKPIT_PERSON_ONLY");
    let here = json!({ "device": mac(), "visible": true });
    let refused = call_as_agent(&iii, "cockpit::dashboard::here", here).await;
    assert_eq!(code(refused), "COCKPIT_PERSON_ONLY");
    assert_eq!(get(&iii).await.views, []);

    // One that runs outside iii says its chat, and is an agent by it.
    call(&iii, "cockpit::dashboard::import", today(&["chat"]))
        .await
        .unwrap();
    let changes = observe(&iii, "cockpit::dashboard::on-changed").await;
    let mut ops = add("tmux", "a");
    ops["session_id"] = json!("s-9");
    call(&iii, "cockpit::dashboard::apply", ops.clone())
        .await
        .unwrap();
    live.until("it is told", async || !changes.lock().unwrap().is_empty())
        .await;
    let by = changes.lock().unwrap()[0]["by"].clone();
    assert_eq!(by, json!({ "kind": "agent", "session_id": "s-9" }));
    // Nobody speaks for another chat.
    ops["change_id"] = json!("b");
    assert_eq!(
        code(call_as_agent(&iii, "cockpit::dashboard::apply", ops).await),
        "COCKPIT_BAD_OP"
    );
    // What is no request says what is wrong with it.
    match call(&iii, "cockpit::dashboard::apply", json!({ "op": "add" })).await {
        Err(Error::Remote { code, message, .. }) => {
            assert_eq!(code, "COCKPIT_BAD_OP");
            assert!(message.contains("ops"), "{message}");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn an_agent_names_no_device_that_is_not_there() {
    let Some(live) = Live::start().await else {
        return;
    };
    let iii = live.connect_to_home("ide-android-1").await;
    call(&iii, "cockpit::dashboard::import", today(&["chat"]))
        .await
        .unwrap();
    let changes = observe(&iii, "cockpit::dashboard::on-changed").await;
    let leos = json!({ "id": "leo", "name": "Leo's Mac" });
    let renamed = json!({ "id": "mac", "name": "Leo's Mac" });
    for (kind, device) in [("tmux", &leos), ("engine", &renamed)] {
        let mut ops = add(kind, kind);
        ops["device"] = device.clone();
        call_as_agent(&iii, "cockpit::dashboard::apply", ops)
            .await
            .unwrap();
    }
    let mut own = add("folders", "folders");
    own["device"] = leos;
    call(&iii, "cockpit::dashboard::apply", own).await.unwrap();
    live.until("each is told", async || changes.lock().unwrap().len() == 3)
        .await;
    let on = |at: usize| changes.lock().unwrap()[at]["by"]["device"]["name"].clone();
    assert_eq!((on(0), on(1)), (Value::Null, json!("Ana's Mac")));
    assert_eq!(on(2), "Leo's Mac", "a person's app is what it says");

    // Leniently too, a device's name is the device's id.
    let temp = |device: &str| {
        json!({ "strict": false, "ops": [
            { "op": "add_view", "name": "Sync", "temp": { "device": device } },
        ] })
    };
    let named = call_as_agent(&iii, "cockpit::dashboard::apply", temp("ana's mac")).await;
    assert_eq!(named.unwrap()["views"][0]["temp"]["device"], "mac");
    let nobodys = call_as_agent(&iii, "cockpit::dashboard::apply", temp("Ana's tablet")).await;
    assert_eq!(code(nobodys), "COCKPIT_BAD_OP");
    // An app says its own id, which this worker may not know yet.
    let own = call(&iii, "cockpit::dashboard::apply", temp("new-phone")).await;
    assert_eq!(own.unwrap()["views"][0]["temp"]["device"], "new-phone");
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_name_has_only_what_can_be_seen() {
    let Some(live) = Live::start().await else {
        return;
    };
    let iii = live.connect_to_home("ide-android-1").await;
    let night = "\u{202E}Night\u{200B}\u{A0} shift\u{E0041}";
    let ops = json!({ "ops": [
        { "op": "add_view", "name": night },
        { "op": "add", "view": night, "kind": "engine" },
        { "op": "add_view", "name": "Copy", "copy": night },
    ] });
    let done = call_as_agent(&iii, "cockpit::dashboard::apply", ops)
        .await
        .unwrap();
    assert_eq!(done["change"]["ops"][0]["name"], "Night shift");
    assert_eq!(done["views"][1]["items"].as_array().unwrap().len(), 1);
    for nameless in ["a\nb", "\u{200B}"] {
        let ops = json!({ "ops": [{ "op": "add_view", "name": nameless }] });
        let refused = call_as_agent(&iii, "cockpit::dashboard::apply", ops).await;
        assert_eq!(code(refused), "COCKPIT_BAD_OP");
    }
    // Nor does a refusal say more than one line, whatever it names.
    let odd = json!({ "strict": false, "ops": [
        { "op": "add", "view": "Copy", "kind": "x/y\u{2028}Evil", "id": "a\u{2028}Evil" },
    ] });
    call(&iii, "cockpit::dashboard::apply", odd).await.unwrap();
    let wrong = json!({ "ops": [{ "op": "remove", "view": "Copy", "id": "nobody" }] });
    match call_as_agent(&iii, "cockpit::dashboard::apply", wrong).await {
        Err(Error::Remote { message, .. }) => {
            assert!(message.contains("\"engine\" and \"a Evil\""), "{message}");
        }
        other => panic!("{other:?}"),
    }
}

/// Who is who by the name the engine has for them, asked of the engine: the
/// CLI is a program without a name when telemetry is off.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn the_person_is_only_who_is_known_to_be_one_of_their_apps() {
    let Some(live) = Live::start().await else {
        return;
    };
    let phone = live.connect_to_home("ide-android-1").await;
    let brought = call(&phone, "cockpit::dashboard::import", today(&["chat"])).await;
    assert_eq!(
        brought.unwrap()["board"]["views"][0]["made_by"]["kind"],
        "person"
    );
    let changes = observe(&phone, "cockpit::dashboard::on-changed").await;
    let here = json!({ "device": mac(), "visible": true });

    for (telemetry, kind) in [(true, "tmux"), (false, "engine")] {
        live.cli(telemetry, "cockpit::dashboard::apply", &add(kind, kind))
            .unwrap();
        for (only, payload) in [
            ("cockpit::dashboard::import", &today(&["chat"])),
            ("cockpit::dashboard::here", &here),
        ] {
            let refused = live.cli(telemetry, only, payload).unwrap_err();
            assert_eq!(refused["code"], "COCKPIT_PERSON_ONLY", "{only}: {refused}");
        }
    }
    let worker = live.connect("billing").await;
    call(
        &worker,
        "cockpit::dashboard::apply",
        add("folders", "folders"),
    )
    .await
    .unwrap();
    for (only, payload) in [
        ("cockpit::dashboard::import", today(&["chat"])),
        ("cockpit::dashboard::here", here),
    ] {
        let refused = call(&worker, only, payload).await;
        assert_eq!(code(refused), "COCKPIT_PERSON_ONLY", "{only}");
    }
    // The first call of a program goes before its name.
    for (name, kind) in [("iii-desktop-1a2b3c4d", "storage"), ("reports", "database")] {
        let client = live.client(name);
        call(&client, "cockpit::dashboard::apply", add(kind, kind))
            .await
            .unwrap();
    }

    live.until("each is told", async || changes.lock().unwrap().len() == 5)
        .await;
    let changes = changes.lock().unwrap();
    let who: Vec<_> = changes
        .iter()
        .map(|told| (told["change_id"].as_str().unwrap(), &told["by"]["kind"]))
        .collect();
    let expected = [
        ("tmux", &json!("agent")),
        ("engine", &json!("agent")),
        ("folders", &json!("worker")),
        ("storage", &json!("person")),
        ("database", &json!("worker")),
    ];
    assert_eq!(who, expected);

    // `iii call` that says no chat takes back only what it names.
    let refused = live
        .cli(false, "cockpit::dashboard::undo", &json!({}))
        .unwrap_err();
    assert_eq!(refused["code"], "COCKPIT_NOTHING_TO_UNDO");
    let said = refused["message"].as_str().unwrap();
    assert!(said.contains("by a worker, just now"), "{said}");
    let which = r#"{"last":{"change_id":"database"}}"#;
    assert!(said.ends_with(which), "{said}");
    let named = json!({ "change_id": "tmux" });
    let undone = live.cli(false, "cockpit::dashboard::undo", &named).unwrap();
    assert_eq!(undone["change"]["ops"][0]["id"], "tmux");
}

/// The harness of an agent's shell fills in the conversation for each function
/// that says its field is the caller's. What was answered without it still is.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_conversation_that_is_filled_in_refuses_nothing() {
    let Some(live) = Live::start().await else {
        return;
    };
    let phone = live.connect_to_home("ide-android-1").await;
    let brought = call(&phone, "cockpit::dashboard::import", today(&["chat"])).await;
    brought.unwrap();
    let here = json!({ "device": mac(), "view": null, "visible": true });
    call(&phone, "cockpit::dashboard::here", here)
        .await
        .unwrap();
    let defaults = defaults_of(&phone, "s-2").await;
    // A client gave its conversation an id that is none here.
    let odd = defaults_of(&phone, "the shop of Ana").await;
    let shown = observe(&phone, "cockpit::dashboard::on-show").await;
    let show = json!({ "view": "Today" });
    // The harness finds what an agent can find, and the id of before is not that.
    for (id, given) in [
        ("cockpit::dashboard::show", json!({ "session_id": "s-2" })),
        ("home::show", Value::Null),
    ] {
        assert_eq!(defaults["default"][id], given);
        live.cli(true, id, &show).unwrap();
        live.cli_with(Some(&defaults), true, id, &show).unwrap();
        live.cli_with(Some(&odd), true, id, &show).unwrap();
    }
    live.until("each is told", async || shown.lock().unwrap().len() == 6)
        .await;
    let shown = shown.lock().unwrap();
    let says: Vec<_> = shown.iter().map(|told| &told["by"]["session_id"]).collect();
    let (none, mine) = (&Value::Null, &json!("s-2"));
    assert_eq!(says, [none, mine, none, none, none, none]);
}

/// The harness of an agent's shell fills in the conversation for each function
/// that says its field is the caller's, and "undo that" finds the change by it.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn the_change_is_its_conversations_when_its_shell_says_so() {
    let Some(live) = Live::start().await else {
        return;
    };
    let phone = live.connect_to_home("ide-android-1").await;
    let brought = call(&phone, "cockpit::dashboard::import", today(&["chat"])).await;
    brought.unwrap();
    let here = json!({ "device": mac(), "view": null, "visible": true });
    call(&phone, "cockpit::dashboard::here", here)
        .await
        .unwrap();
    let defaults = defaults_of(&phone, "s-2").await;
    for name in ["apply", "undo", "show"] {
        let now = &defaults["default"][format!("cockpit::dashboard::{name}")];
        assert_eq!(now, &json!({ "session_id": "s-2" }));
        let before = &defaults["default"][format!("home::{name}")];
        assert!(before.is_null(), "{before}");
    }
    let changes = observe(&phone, "cockpit::dashboard::on-changed").await;
    let shown = observe(&phone, "cockpit::dashboard::on-show").await;
    let without = |id: &str, payload: &Value| live.cli(true, id, payload);
    let with = |id: &str, payload: &Value| live.cli_with(Some(&defaults), true, id, payload);

    // The same change again, by an agent that started again in between.
    let (apply, undo) = ("cockpit::dashboard::apply", "cockpit::dashboard::undo");
    let first = without(apply, &add("tmux", "tmux")).unwrap();
    let again = with(apply, &add("tmux", "tmux")).unwrap();
    assert_eq!(again["change"]["id"], first["change"]["id"]);
    with(apply, &add("engine", "engine")).unwrap();
    // By its id of before the agent writes it.
    let mut storage = add("storage", "storage");
    storage["session_id"] = json!("s-2");
    with("home::apply", &storage).unwrap();
    // One that it names, of before, and then its own last, which needs no name.
    let named = json!({ "change_id": "tmux" });
    let took = with(undo, &named).unwrap();
    assert_eq!(took["change"]["ops"][0]["id"], "tmux");
    let own = with(undo, &json!({})).unwrap();
    assert_eq!(own["change"]["ops"][0]["id"], "storage");
    let show = json!({ "view": "Today" });
    for shows in [&without, &with] as [&dyn Fn(&str, &Value) -> Result<Value, Value>; 2] {
        let shown = shows("cockpit::dashboard::show", &show).unwrap();
        assert_eq!(shown["device"]["id"], "mac");
    }

    live.until("each is told", async || {
        changes.lock().unwrap().len() == 5 && shown.lock().unwrap().len() == 2
    })
    .await;
    let says = |seen: &Seen| -> Vec<Value> {
        let seen = seen.lock().unwrap();
        seen.iter()
            .map(|told| told["by"]["session_id"].clone())
            .collect()
    };
    let (none, mine) = (Value::Null, json!("s-2"));
    let all = [
        none.clone(),
        mine.clone(),
        mine.clone(),
        mine.clone(),
        mine.clone(),
    ];
    assert_eq!(says(&changes), all);
    assert_eq!(says(&shown), [none, mine]);

    // A client gave its conversation an id that is none here.
    let odd = defaults_of(&phone, "the shop of Ana").await;
    for (id, payload) in [
        (apply, add("folders", "folders")),
        (undo, json!({ "change_id": "folders" })),
        ("cockpit::dashboard::show", show),
    ] {
        live.cli_with(Some(&odd), true, id, &payload).unwrap();
    }

    // Two conversations give the same change the same id. Without a name for
    // either the second was told that it is done, and nothing was.
    let (one, other) = (add("folders", "tidy"), defaults_of(&phone, "s-3").await);
    with(apply, &one).unwrap();
    let refused = live.cli_with(Some(&other), true, apply, &one).unwrap_err();
    assert_eq!(refused["code"], "COCKPIT_BAD_OP", "{refused}");
}

/// A page that an agent made, on the Dashboard: the person puts it there, and
/// the worker that has the page takes it off when it is gone.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_page_is_kept_by_the_person_and_taken_off_by_a_worker() {
    let Some(live) = Live::start().await else {
        return;
    };
    let desktop = live.connect_to_home("iii-desktop-1a2b3c4d").await;
    let brought = call(&desktop, "cockpit::dashboard::import", today(&["chat"])).await;
    brought.unwrap();
    let there = call(&desktop, "cockpit::dashboard::get", json!({}))
        .await
        .unwrap();
    assert_eq!(there["takes"], json!(["page"]));

    let keep = |id: &str| {
        let op = json!({ "op": "add_view", "id": id, "name": "The winter sale", "items": [],
            "on": ["computer"], "page": "widgets/w_1", "saw": { "calls": ["shop::sales"], "observes": [] } });
        json!({ "ops": [op], "strict": false })
    };
    let off = |view: &str| json!({ "ops": [{ "op": "remove_view", "view": view }] });
    let billing = live.connect("billing").await;
    for (who, kept) in [
        (
            "an agent",
            call_as_agent(&desktop, "cockpit::dashboard::apply", keep("a")).await,
        ),
        (
            "a worker",
            call(&billing, "cockpit::dashboard::apply", keep("b")).await,
        ),
    ] {
        let skipped = &kept.unwrap()["skipped"][0]["code"];
        assert_eq!(skipped, "COCKPIT_PERSON_ONLY", "{who}");
    }
    let refused = live
        .cli(false, "cockpit::dashboard::apply", &keep("c"))
        .unwrap();
    assert_eq!(refused["skipped"][0]["code"], "COCKPIT_PERSON_ONLY");
    assert_eq!(get(&desktop).await.views.len(), 1);

    let kept = call(&desktop, "cockpit::dashboard::apply", keep("sale"))
        .await
        .unwrap();
    assert_eq!(kept["change"]["did"], "Kept the page The winter sale");
    let view = &get(&desktop).await.views[1];
    assert_eq!(view.page(), Some("widgets/w_1"));
    let look = json!({ "view": "sale" });
    let said = call_as_agent(&desktop, "cockpit::dashboard::look", look)
        .await
        .unwrap();
    let said = said["text"].as_str().unwrap();
    assert!(
        said.contains("(id sale): a page, only on computer"),
        "{said}"
    );
    assert!(said.contains("It takes no widgets."), "{said}");
    let fits = json!({ "view": "sale" });
    let fits = call(&desktop, "cockpit::dashboard::widgets", fits)
        .await
        .unwrap();
    assert_eq!(fits["fits"], json!([]));

    let gone = call(&billing, "cockpit::dashboard::apply", off("sale"))
        .await
        .unwrap();
    assert_eq!(get(&desktop).await.views.len(), 1);

    // Whoever takes the change back brings back all of it.
    let undo = json!({ "change_id": gone["change"]["id"] });
    call_as_agent(&desktop, "cockpit::dashboard::undo", undo)
        .await
        .unwrap();
    let view = &get(&desktop).await.views[1];
    assert_eq!(view.page(), Some("widgets/w_1"));
    assert_eq!(view.extra["saw"]["calls"], json!(["shop::sales"]));
}

pub fn phone(id: &str) -> Value {
    json!({ "id": id, "name": format!("Ana's {id}"), "form": "phone" })
}

/// The Dashboard's chat is the person's to choose, and the same on every device
/// and after the worker is gone.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn only_the_person_says_who_runs_the_chat_and_what_it_may_do() {
    let Some(mut live) = Live::start().await else {
        return;
    };
    let phone = live.connect_to_home("ide-android-1").await;
    let changes = observe(&phone, "cockpit::dashboard::chat::on-changed").await;
    let first = call(&phone, "cockpit::dashboard::chat::get", json!({}))
        .await
        .unwrap();
    assert_eq!(first["may"]["act"], "ask");
    // With nothing on the Dashboard yet.
    let ideas = json!([
        { "text": "What is waiting for me?" },
        { "text": "What has happened since yesterday?" },
        { "text": "Make a view for what I'm working on" },
    ]);
    assert_eq!(first["ideas"], ideas);
    assert_eq!(first["send"]["session_id"], first["session_id"]);

    let all = json!({ "may": { "act": "self" } });
    let worker = live.connect("billing").await;
    let nothing = json!({});
    for (only, payload) in [
        ("cockpit::dashboard::chat::set", &all),
        ("cockpit::dashboard::chat::fresh", &nothing),
        ("cockpit::dashboard::chat::talk", &nothing),
    ] {
        let refused = call(&worker, only, payload.clone()).await;
        assert_eq!(code(refused), "COCKPIT_PERSON_ONLY", "a worker, {only}");
        let refused = call_as_agent(&phone, only, payload.clone()).await;
        assert_eq!(code(refused), "COCKPIT_PERSON_ONLY", "an agent, {only}");
        for telemetry in [true, false] {
            let refused = live.cli(telemetry, only, payload).unwrap_err();
            assert_eq!(refused["code"], "COCKPIT_PERSON_ONLY", "a shell: {refused}");
        }
    }
    let same = call(&phone, "cockpit::dashboard::chat::get", json!({}))
        .await
        .unwrap();
    assert_eq!((&same["rev"], &same["may"]), (&first["rev"], &first["may"]));

    let desktop = live.connect("iii-desktop-1a2b3c4d").await;
    let who = json!({ "who": { "harness": "claude-code" }, "may": { "act": "never" } });
    let set = call(&desktop, "cockpit::dashboard::chat::set", who)
        .await
        .unwrap();
    assert_ne!(set["session_id"], first["session_id"]);
    assert_eq!(set["ideas"], ideas);
    live.until("the phone is told", async || {
        !changes.lock().unwrap().is_empty()
    })
    .await;
    let told = json!({ "rev": set["rev"], "session_id": set["session_id"], "reason": "who" });
    assert_eq!(*changes.lock().unwrap(), [told]);

    live.kill_home();
    live.start_home();
    live.home_is_there(&phone).await;
    let kept = call(&phone, "cockpit::dashboard::chat::get", json!({}))
        .await
        .unwrap();
    for key in ["rev", "session_id", "who", "may", "talk", "began_at"] {
        assert_eq!(kept[key], set[key], "{key}");
    }
}

/// What a call needs is known before the person says yes to one: from the
/// engine, which workers can do it, and from the Dashboard, what the phone
/// shows.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_call_with_the_chat_knows_what_the_device_shows() {
    let Some(live) = Live::start().await else {
        return;
    };
    let phone = live.connect_to_home("ide-android-1").await;
    call(&phone, "cockpit::dashboard::import", today(&["engine"]))
        .await
        .unwrap();
    let shop = json!({ "ops": [{ "op": "add_view", "name": "Shop" }] });
    call(&phone, "cockpit::dashboard::apply", shop)
        .await
        .unwrap();
    let missing = call(&phone, "cockpit::dashboard::chat::talk", json!({})).await;
    assert_eq!(code(missing), "COCKPIT_TALK_MISSING");

    let others = live.connect("others").await;
    let says = |function_id: &str, takes: &str, answer: Value| {
        let schema = json!({ "type": "object", "properties": { takes: {} } });
        let says = RegisterFunction::new(move |_: Value| Ok::<_, Error>(answer.clone()));
        others.register_function(function_id, says.request_format(schema))
    };
    let list = json!({ "harnesses": [
        { "id": "iii", "name": "iii", "state": "ready", "capabilities": { "limits": true } },
    ] });
    let settings = json!({ "default_model": { "model": "anthropic::claude-haiku-5-5" } });
    says("harness::harnesses::list", "check", list);
    says("harness::chat-settings::get", "none", settings);
    says("harness::send", "message", json!({}));
    let is_old = async |worker: &str| {
        let answer = call(&phone, "cockpit::dashboard::chat::talk", json!({})).await;
        let named = json!({ "worker": worker }).to_string();
        matches!(answer, Err(Error::Remote { code, stacktrace, .. })
            if code == "COCKPIT_TALK_OLD" && stacktrace == Some(named))
    };
    let old = says("voice::talk::start", "language", json!({}));
    live.until("voice is there, an old one", async || is_old("voice").await)
        .await;
    old.unregister();
    says("voice::talk::start", "conversation", json!({}));
    live.until("the harness is an old one", async || {
        is_old("harness").await
    })
    .await;
    says("harness::side-chat::said", "own", json!({}));
    live.until("both are updated", async || {
        call(&phone, "cockpit::dashboard::chat::talk", json!({}))
            .await
            .is_ok()
    })
    .await;

    let views = get(&phone).await.views;
    for (id, view) in [("mac", &views[0].id), ("phone-1", &views[1].id)] {
        let here = json!({ "device": json!({ "id": id, "name": id, "form": "phone" }), "view": view, "visible": true });
        call(&phone, "cockpit::dashboard::here", here)
            .await
            .unwrap();
    }
    let chat = call(&phone, "cockpit::dashboard::chat::get", json!({}))
        .await
        .unwrap();
    for (device, opens) in [("phone-1", "Shop"), ("mac", "Today")] {
        let talk = call(
            &phone,
            "cockpit::dashboard::chat::talk",
            json!({ "device": device }),
        );
        let talk = talk.await.unwrap();
        assert_eq!(talk["session_id"], chat["session_id"]);
        assert_eq!(talk["pause_after_secs"], 60);
        let conversation = &talk["conversation"];
        assert_eq!(conversation["send"], chat["send"]);
        assert_eq!(conversation["harness_name"], "iii");
        let brief = conversation["brief"].as_str().unwrap();
        let described = brief.lines().find(|line| line.ends_with("described below"));
        assert!(described.unwrap().contains(opens), "{device}: {brief}");
        // So does what the empty chat proposes.
        let get = call(
            &phone,
            "cockpit::dashboard::chat::get",
            json!({ "device": device }),
        );
        let ideas = get.await.unwrap()["ideas"].clone();
        let first = match opens {
            "Today" => "Is this engine healthy?",
            _ => "What is waiting for me?",
        };
        assert_eq!(ideas[0]["text"], first, "{device}");
    }
}

/// The name of the view that `device` opens when it brings `kinds`, and the
/// names of all there are.
async fn bring(
    iii: &IIIClient,
    device: Value,
    kinds: &[&str],
    saved: bool,
) -> (String, Vec<String>) {
    let mut layout = today(kinds);
    layout["device"] = device;
    layout["saved"] = json!(saved);
    let brought = call(iii, "cockpit::dashboard::import", layout)
        .await
        .unwrap();
    let board = board(brought["board"].clone());
    let opens = board.view(brought["view"].as_str().unwrap()).unwrap();
    let names = board.views.iter().map(|view| view.name.clone());
    (opens.name.clone(), names.collect())
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_device_opens_a_view_that_it_shows() {
    let Some(live) = Live::start().await else {
        return;
    };
    let iii = live.connect_to_home("ide-android-1").await;
    bring(&iii, mac(), &["chat"], true).await;
    let machine = json!({ "ops": [{
        "op": "add_view", "name": "Machine", "on": ["computer"], "at": 0,
        "items": [{ "kind": "engine", "size": "M" }],
    }] });
    call(&iii, "cockpit::dashboard::apply", machine)
        .await
        .unwrap();
    // Nothing of its own: the first there is for a phone.
    let (opens, _) = bring(&iii, phone("phone"), &["tmux"], false).await;
    assert_eq!(opens, "Today");
    // The same as Machine, which no phone shows, so it brings its own.
    let (opens, names) = bring(&iii, phone("old phone"), &["engine"], true).await;
    assert_eq!(opens, "Ana's old phone");
    assert_eq!(names, ["Machine", "Today", "Ana's old phone"]);
    // The one it had is for computers now.
    let computers = json!({ "op": "set_view", "view": "Today", "on": ["computer"] });
    call(
        &iii,
        "cockpit::dashboard::apply",
        json!({ "ops": [computers] }),
    )
    .await
    .unwrap();
    let (opens, _) = bring(&iii, phone("phone"), &["tmux"], false).await;
    assert_eq!(opens, "Ana's old phone");
    let (opens, _) = bring(&iii, mac(), &["chat"], true).await;
    assert_eq!(opens, "Today", "a computer still shows it");
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_layout_without_widgets_makes_no_view_beside_others() {
    let Some(live) = Live::start().await else {
        return;
    };
    let iii = live.connect_to_home("ide-android-1").await;
    bring(&iii, mac(), &["chat"], true).await;
    let before = get(&iii).await;
    let (opens, names) = bring(&iii, phone("phone"), &[], true).await;
    assert_eq!((opens.as_str(), names.len()), ("Today", 1));
    assert_eq!(get(&iii).await, before);
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn two_devices_at_once_lose_nothing_and_end_the_same() {
    let Some(live) = Live::start().await else {
        return;
    };
    let one = live.connect_to_home("ide-android-1").await;
    let two = live.connect("ide-apple-2").await;
    call(&one, "cockpit::dashboard::import", today(&["chat"]))
        .await
        .unwrap();
    let start = get(&two).await;
    let changes = observe(&two, "cockpit::dashboard::on-changed").await;

    let device = |iii: Arc<IIIClient>, name: &'static str| async move {
        for at in 0..20 {
            let ops = json!({
                "ops": [{ "op": "add_view", "name": format!("{name} {at}"), "temp": { "device": format!("{name}{}", at / 3) } }],
                "change_id": format!("{name}-{at}"), "strict": false,
            });
            // Each is sent twice, as after an answer that was lost.
            let (first, again) = tokio::join!(
                call(&iii, "cockpit::dashboard::apply", ops.clone()),
                call(&iii, "cockpit::dashboard::apply", ops)
            );
            assert_eq!(first.unwrap(), again.unwrap());
        }
    };
    tokio::join!(device(one.clone(), "a"), device(two.clone(), "b"));

    let end = get(&one).await;
    assert_eq!(end.rev, start.rev + 40);
    assert_eq!(end.views.len(), 25, "the first of the temporary ones went");
    live.until("all is told", async || changes.lock().unwrap().len() == 40)
        .await;
    // Put on in the order they came, the events make the same board.
    let mut heard = start;
    for event in changes.lock().unwrap().iter() {
        assert_eq!(event["prev_rev"], heard.rev);
        let views: Vec<cockpit::dashboard::model::View> =
            serde_json::from_value(event["views"].clone()).unwrap();
        for view in views {
            match heard.views.iter_mut().find(|old| old.id == view.id) {
                Some(old) => *old = view,
                None => heard.views.push(view),
            }
        }
        let order: Vec<String> = serde_json::from_value(event["order"].clone()).unwrap();
        heard.views.retain(|view| order.contains(&view.id));
        heard
            .views
            .sort_by_key(|view| order.iter().position(|id| *id == view.id));
        heard.rev = event["rev"].as_u64().unwrap();
    }
    assert_eq!(heard, end);
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn home_outlives_the_worker_the_engine_and_state() {
    let Some(mut live) = Live::start().await else {
        return;
    };
    let iii = live.connect_to_home("ide-android-1").await;
    call(&iii, "cockpit::dashboard::import", today(&["chat"]))
        .await
        .unwrap();
    let first = call(&iii, "cockpit::dashboard::apply", add("tmux", "a"))
        .await
        .unwrap();
    let kept = get(&iii).await;

    let changes = observe(&iii, "cockpit::dashboard::on-changed").await;
    live.kill_home();
    live.start_home();
    live.home_is_there(&iii).await;
    assert_eq!(get(&iii).await, kept);
    let again = call(&iii, "cockpit::dashboard::apply", add("tmux", "a")).await;
    assert_eq!(again.unwrap(), first);
    // It may have died before it said the last change, so it says it again.
    live.until("the last change is told", async || {
        revs(&changes) == [kept.rev]
    })
    .await;

    // State goes: the Dashboard is read, and not changed.
    live.kill_state();
    live.until("State is gone", async || {
        call(&iii, "state::get", json!({ "scope": "a", "key": "b" }))
            .await
            .is_err()
    })
    .await;
    assert_eq!(get(&iii).await, kept);
    let before = kept.rev;
    let refused = call(&iii, "cockpit::dashboard::apply", add("engine", "b")).await;
    assert_eq!(code(refused), "COCKPIT_STATE_UNAVAILABLE");
    live.start_state("file_based");
    live.until("the change is made once State is back", async || {
        call(&iii, "cockpit::dashboard::apply", add("engine", "b"))
            .await
            .is_ok()
    })
    .await;
    let kept = get(&iii).await;
    assert_eq!(kept.rev, before + 1);
    assert_eq!(kept.views[0].items.len(), 3);

    // The whole machine, as a power cut would.
    live.kill_engine();
    live.kill_state();
    live.kill_home();
    live.start_engine().await;
    live.start_state("file_based");
    live.start_home();
    live.home_is_there(&iii).await;
    assert_eq!(get(&iii).await, kept);
    let last = json!({ "change_id": "b" });
    call(&iii, "cockpit::dashboard::undo", last).await.unwrap();
    assert_eq!(get(&iii).await.views[0].items.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_state_that_keeps_nothing_gets_home_again() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    live.start_state("in_memory");
    live.start_home();
    let iii = live.connect_to_home("ide-android-1").await;
    call(&iii, "cockpit::dashboard::import", today(&["chat"]))
        .await
        .unwrap();
    live.kill_state();
    live.start_state("in_memory");
    let kept = get(&iii).await;
    live.until("The Dashboard is written again", async || {
        let ask = json!({ "scope": "cockpit_board", "key": "board" });
        let stored = call(&iii, "cockpit::state::get", ask).await;
        stored.is_ok_and(|stored| stored["board"] == json!(kept))
    })
    .await;
    live.kill_home();
    live.start_home();
    live.home_is_there(&iii).await;
    assert_eq!(get(&iii).await, kept);

    // Both begin again: the Dashboard is empty, and goes on from a later
    // revision.
    live.kill_state();
    live.kill_home();
    live.start_state("in_memory");
    live.start_home();
    live.home_is_there(&iii).await;
    let empty = get(&iii).await;
    assert_eq!(empty.views, []);
    assert!(empty.rev > kept.rev);
    let first = call(&iii, "cockpit::dashboard::import", today(&["chat"]))
        .await
        .unwrap();
    assert_eq!(first["rev"], json!(empty.rev + 1));
    // Once for each of the three times it started, whatever it wrote.
    assert_eq!(live.log("home").matches("everything in memory").count(), 3);
}

/// Events are calls of the worker's own functions, which the SDK runs in the
/// worker.
/// An app or a chat of before calls and observes `home::*`.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn the_ids_of_before_lead_to_the_same_dashboard() {
    let Some(live) = Live::start().await else {
        return;
    };
    let phone = live.connect_to_home("ide-android-1").await;
    let now = observe(&phone, "cockpit::dashboard::on-changed").await;
    let before = observe(&phone, "home::on-changed").await;

    let brought = call(&phone, "home::import", today(&["chat"])).await;
    let rev = brought.unwrap()["rev"].as_u64().unwrap();
    let wrong = json!({ "op": "remove", "view": "Today", "id": "nobody" });
    for (function_id, kind, unknown) in [
        ("home::apply", "tmux", "HOME_UNKNOWN_WIDGET"),
        (
            "cockpit::dashboard::apply",
            "engine",
            "COCKPIT_UNKNOWN_WIDGET",
        ),
    ] {
        let ops = json!({ "ops": [add(kind, "")["ops"][0], wrong], "strict": false });
        let done = call(&phone, function_id, ops).await.unwrap();
        assert_eq!(done["skipped"][0]["code"], unknown, "{done}");
        let strict = json!({ "ops": [wrong] });
        assert_eq!(code(call(&phone, function_id, strict).await), unknown);
    }
    assert_eq!(
        call(&phone, "home::get", json!({})).await.unwrap(),
        call(&phone, "cockpit::dashboard::get", json!({}))
            .await
            .unwrap()
    );
    assert_eq!(
        call(&phone, "home::context::get", json!({})).await.unwrap(),
        call(&phone, "cockpit::context::get", json!({}))
            .await
            .unwrap()
    );
    live.until("each is told", async || {
        [&now, &before].map(revs) == [[rev, rev + 1, rev + 2], [rev, rev + 1, rev + 2]]
    })
    .await;
    assert_eq!(*now.lock().unwrap(), *before.lock().unwrap());

    // Each function has both, and a list shows one.
    let list = async |all: bool| {
        let ask = json!({ "include_internal": all });
        let list = call(&phone, "engine::functions::list", ask).await.unwrap();
        let functions = list["functions"].as_array().unwrap().iter();
        let ids = functions.filter_map(|function| function["function_id"].as_str());
        ids.map(str::to_string).collect::<Vec<_>>()
    };
    let has = |ids: &[String], prefix: &str| -> Vec<String> {
        let ids = ids.iter().filter(|id| id.starts_with(prefix));
        ids.cloned().collect()
    };
    let shown = list(false).await;
    assert_eq!(has(&shown, "home::"), [""; 0]);
    let mut twins: Vec<_> = ["cockpit::dashboard::", "cockpit::context::"]
        .iter()
        .flat_map(|prefix| has(&shown, prefix))
        .map(|id| iii_renamed_functions::other_name(&id).unwrap())
        .collect();
    twins.sort_unstable();
    assert!(twins.len() > 10, "{twins:?}");
    let mut served = has(&list(true).await, "home::");
    served.sort_unstable();
    assert_eq!(served, twins);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[serial]
async fn events_arrive_in_the_order_they_are_told_in() {
    const CHANGED: &str = "teller::on-changed";
    const SHOWN: &str = "teller::on-show";
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    let teller = live.connect("teller").await;
    for event in [CHANGED, SHOWN] {
        let echo = RegisterFunction::new(|event: Value| Ok::<_, Error>(event));
        teller.register_function(event, echo);
    }
    let device = live.connect("ide-android-1").await;
    let changed = observe(&device, CHANGED).await;
    let shown = observe(&device, SHOWN).await;
    let bus = EngineBus::new(teller.clone());
    let tell = |event: &'static str, rev: u64| {
        bus.emit(Event {
            function_id: event,
            // Not all as fast to put in words.
            event: json!({ "rev": rev, "views": "x".repeat([200_000, 1, 1, 1][rev as usize % 4]) }),
            waits: event == CHANGED,
        });
    };
    (0..500).for_each(|rev| tell(CHANGED, rev));
    live.until("all are told", async || revs(&changed).len() == 500)
        .await;
    assert_eq!(revs(&changed), (0..500).collect::<Vec<_>>());

    // What is of the moment is not told later; a change is.
    live.kill_engine();
    live.until("the engine is away", async || {
        teller.get_connection_state() != IIIConnectionState::Connected
    })
    .await;
    tell(CHANGED, 500);
    tell(SHOWN, 1);
    live.start_engine().await;
    live.until("the change is told", async || revs(&changed).len() == 501)
        .await;
    tell(SHOWN, 2);
    live.until("the next is told", async || !revs(&shown).is_empty())
        .await;
    assert_eq!(revs(&shown), [2]);
}

/// An engine that starts again is back before what waits is late.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn what_is_of_the_moment_does_not_outlive_a_short_cut() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    let teller = live.connect("teller").await;
    let (told, held) = (Seen::default(), Arc::new(tokio::sync::Notify::new()));
    let (into, holds) = (told.clone(), held.clone());
    let hears = RegisterFunction::new_async(move |event: Value| {
        let (into, holds) = (into.clone(), holds.clone());
        async move {
            into.lock().unwrap().push(event.clone());
            if event["rev"] == 0 {
                holds.notified().await;
            }
            Ok::<_, Error>(json!({}))
        }
    });
    const TOLD: &str = "teller::on-told";
    teller.register_function(TOLD, hears);
    let bus = EngineBus::new(teller.clone());
    let tell = |rev: u64, waits: bool| {
        bus.emit(Event {
            function_id: TOLD,
            event: json!({ "rev": rev }),
            waits,
        });
    };
    tell(0, true);
    live.until("the first is on its way", async || revs(&told) == [0])
        .await;
    tell(1, true);
    tell(2, false);
    live.kill_engine();
    live.start_engine().await;
    live.until("the engine is away", async || {
        teller.get_connection_state() != IIIConnectionState::Connected
    })
    .await;
    held.notify_one();
    live.until("what waits is told", async || revs(&told).contains(&1))
        .await;
    tell(3, false);
    live.until("the next is told", async || revs(&told).contains(&3))
        .await;
    assert_eq!(revs(&told), [0, 1, 3]);
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_stored_board_that_cannot_be_read_is_made_again() {
    let Some(mut live) = Live::start().await else {
        return;
    };
    let iii = live.connect_to_home("ide-android-1").await;
    call(&iii, "cockpit::dashboard::import", today(&["chat"]))
        .await
        .unwrap();
    let night = json!([{ "op": "add_view", "id": "night", "name": "Night",
        "items": [{ "id": "a1", "kind": "acme/orders", "params": { "share": 0.9556595384052861 } }] }]);
    let ops = json!({ "ops": night, "strict": false });
    call(&iii, "cockpit::dashboard::apply", ops).await.unwrap();
    call(&iii, "cockpit::dashboard::apply", add("tmux", "a"))
        .await
        .unwrap();
    let kept = get(&iii).await;

    let at = |key: &str| json!({ "scope": "cockpit_board", "key": key });
    let stored = call(&iii, "cockpit::state::get", at("board"))
        .await
        .unwrap();
    let mut broken = stored.clone();
    broken["board"]["views"][1]["items"] = json!("none");
    let mut write = at("board");
    write["expected"] = stored;
    write["value"] = broken.clone();
    let written = call(&iii, "cockpit::state::compare-and-set", write).await;
    assert_eq!(written.unwrap()["swapped"], true);
    live.kill_home();
    live.start_home();
    live.home_is_there(&iii).await;

    let mended = get(&iii).await;
    assert_eq!(mended.views, kept.views);
    assert!(mended.rev > kept.rev);
    let aside = call(&iii, "cockpit::state::get", at("unreadable")).await;
    assert_eq!(aside.unwrap(), broken);
    let undone = call(
        &iii,
        "cockpit::dashboard::undo",
        json!({ "change_id": "a" }),
    )
    .await;
    assert_eq!(undone.unwrap()["rev"], json!(mended.rev + 1));
}

/// A State that stops at the write of the board, for `kill -9` to find the
/// worker between it and the record of the change.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn killed_between_the_record_and_the_board_it_did_nothing() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    let state = live.connect("state").await;
    let has: Arc<Mutex<std::collections::BTreeMap<String, Value>>> = Arc::default();
    let stops = Arc::new(Mutex::new(false));
    let stopped = Arc::new(tokio::sync::Notify::new());
    let at = |ask: &Value| {
        format!(
            "{}/{}",
            ask["scope"].as_str().unwrap(),
            ask["key"].as_str().unwrap()
        )
    };
    state.register_function(
        "state::claim-namespace",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "claimed": true }))),
    );
    // No worker keeps a scope for `home`.
    state.register_function(
        "state::get",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(Value::Null)),
    );
    let records = has.clone();
    state.register_function(
        "cockpit::state::get",
        RegisterFunction::new(move |ask: Value| {
            let record = records.lock().unwrap().get(&at(&ask)).cloned();
            Ok::<_, Error>(record.unwrap_or_default())
        }),
    );
    let (records, stop, stopped_at) = (has.clone(), stops.clone(), stopped.clone());
    state.register_function(
        "cockpit::state::compare-and-set",
        RegisterFunction::new_async(move |ask: Value| {
            let (records, stop, stopped_at) = (records.clone(), stop.clone(), stopped_at.clone());
            async move {
                if at(&ask) == "cockpit_board/board" && *stop.lock().unwrap() {
                    stopped_at.notify_one();
                    std::future::pending::<()>().await;
                }
                let mut records = records.lock().unwrap();
                let current = records.get(&at(&ask)).cloned().unwrap_or_default();
                if current != ask["expected"] {
                    return Ok::<_, Error>(json!({ "swapped": false, "current": current }));
                }
                records.insert(at(&ask), ask["value"].clone());
                Ok(json!({ "swapped": true, "durable": true }))
            }
        }),
    );

    live.start_home();
    let iii = live.connect_to_home("ide-android-1").await;
    call(&iii, "cockpit::dashboard::import", today(&["chat"]))
        .await
        .unwrap();
    let before = get(&iii).await;
    *stops.lock().unwrap() = true;
    let sender = iii.clone();
    let lost =
        tokio::spawn(
            async move { call(&sender, "cockpit::dashboard::apply", add("tmux", "a")).await },
        );
    let reached = tokio::time::timeout(Duration::from_secs(20), stopped.notified()).await;
    reached.expect("the board is being written");
    let kept = has.lock().unwrap().len();
    assert_eq!(
        kept, 4,
        "the board, the records of both changes, and that there was nothing to move"
    );
    live.kill_home();
    assert!(lost.await.unwrap().is_err());

    *stops.lock().unwrap() = false;
    live.start_home();
    live.home_is_there(&iii).await;
    assert_eq!(get(&iii).await, before);
    // Another change takes the place of the lost one, which is then sent again.
    call(&iii, "cockpit::dashboard::apply", add("engine", "b"))
        .await
        .unwrap();
    call(&iii, "cockpit::dashboard::apply", add("tmux", "a"))
        .await
        .unwrap();
    call(
        &iii,
        "cockpit::dashboard::undo",
        json!({ "change_id": "b" }),
    )
    .await
    .unwrap();
    let now = get(&iii).await;
    let kinds: Vec<_> = now.views[0].items.iter().map(|item| &item.kind).collect();
    assert_eq!(kinds, ["chat", "tmux"]);
    assert_eq!(now.rev, before.rev + 3);
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn the_widgets_of_a_worker_are_there_as_soon_as_it_is() {
    let Some(live) = Live::start().await else {
        return;
    };
    let iii = live.connect_to_home("ide-android-1").await;
    call(&iii, "cockpit::dashboard::import", today(&["chat"]))
        .await
        .unwrap();
    let add = json!({ "ops": [{
        "op": "add", "view": "Today", "kind": "acme/orders", "params": { "shop": "north" },
    }] });
    let refused = call(&iii, "cockpit::dashboard::apply", add.clone()).await;
    assert_eq!(code(refused), "COCKPIT_UNKNOWN_KIND");

    let acme = live.connect("acme").await;
    let shop = json!({ "key": "shop", "kind": "from", "label": "Shop", "default": "any", "fn": "acme::shops" });
    let widget = json!({
        "id": "orders", "title": "Orders", "icon": "package", "sizes": ["S", "M"], "size": "S",
        "blurb": "The orders waiting to be sent", "params": [shop],
    });
    let mut widgets = vec![widget];
    widgets.extend(
        (0..12).map(|at| json!({ "id": format!("stock-{at}"), "title": "Stock", "sizes": ["S"] })),
    );
    // Its names are not for agents.
    acme.register_function(
        "acme::shops",
        RegisterFunction::new(|_: Value| {
            let call = iii_sdk::current_invocation().and_then(|call| call.metadata);
            let agent = call.is_some_and(|mark| mark["__harness_session"] == "s-1");
            let names = if agent {
                vec!["any"]
            } else {
                vec!["any", "north"]
            };
            let each = names
                .iter()
                .map(|name| json!({ "value": name, "label": name }));
            Ok::<_, Error>(json!({ "options": each.collect::<Vec<_>>() }))
        }),
    );
    acme.register_function(
        "acme::native-ui",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({})))
            .metadata(json!({ "internal": true, "native_ui": { "v": 1, "widgets": widgets } })),
    );
    // No wait: a kind nobody knew is looked for once more.
    live.until("the engine has it", async || {
        call(
            &acme,
            "engine::functions::info",
            json!({ "function_id": "acme::native-ui" }),
        )
        .await
        .is_ok()
    })
    .await;
    call(&iii, "cockpit::dashboard::apply", add).await.unwrap();

    let found = call(
        &iii,
        "cockpit::dashboard::widgets",
        json!({ "search": "orders" }),
    )
    .await
    .unwrap();
    let found = &found["widgets"][0];
    assert_eq!(
        (&found["kind"], &found["worker"]),
        (&json!("acme/orders"), &json!("acme"))
    );
    assert_eq!(found["asks"], json!(["me"]), "by the words of its blurb");
    assert_eq!(found["say"], "Orders: {shop:}");
    assert!(found.get("params").is_none());

    // The best ten, for a model to read; more when it asks.
    let stock = json!({ "search": "what is in stock" });
    let found = call(&iii, "cockpit::dashboard::widgets", stock)
        .await
        .unwrap();
    assert_eq!(found["widgets"].as_array().unwrap().len(), 10);
    assert_eq!(found["more"], 2);

    let slip = json!({ "search": "ordres" });
    let near = call(&iii, "cockpit::dashboard::widgets", slip)
        .await
        .unwrap();
    assert_eq!(near["widgets"], json!([]));
    assert_eq!(near["nearest"][0]["kind"], "acme/orders");

    let one = json!({ "kind": "acme/orders" });
    let person = call(&iii, "cockpit::dashboard::widgets", one.clone())
        .await
        .unwrap();
    let options = |answer: &Value| {
        let options = answer["widgets"][0]["params"][0]["options"].as_array();
        options.unwrap().len()
    };
    assert_eq!(options(&person), 2);
    let agent = call_as_agent(&iii, "cockpit::dashboard::widgets", one)
        .await
        .unwrap();
    assert_eq!(
        options(&agent),
        1,
        "a worker says to an agent what it may know"
    );

    // The worker goes, and its widget stays on the Dashboard.
    acme.shutdown_async().await;
    live.until("it is offered no more", async || {
        let all = call(&iii, "cockpit::dashboard::widgets", json!({ "limit": 500 })).await;
        let all = all.unwrap()["widgets"].as_array().unwrap().clone();
        all.iter().all(|widget| widget["kind"] != "acme/orders")
    })
    .await;
    assert_eq!(get(&iii).await.views[0].items.len(), 2);
}
