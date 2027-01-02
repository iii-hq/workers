//! `cockpit::open` with an engine, State and devices that say what they open.

use iii_helpers::observability::opentelemetry::baggage::BaggageExt as _;
use iii_helpers::observability::opentelemetry::context::FutureExt as _;
use iii_helpers::observability::opentelemetry::{Context, KeyValue};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use serde_json::{Value, json};
use serial_test::serial;

use crate::common::live::{Live, call, call_as_agent, defaults_of};
use crate::e2e::{Seen, code, mac, observe, phone};

const ALL: [&str; 9] = [
    "settings",
    "worker",
    "dashboard",
    "chat",
    "new-chat",
    "widget",
    "file",
    "storage",
    "page",
];

/// An app comes to the front, with what it opens.
async fn comes(app: &IIIClient, device: Value, opens: &[&str]) {
    let here = json!({
        "device": device, "visible": true, "touched": true, "opens": opens,
        // Of an app newer than this worker.
        "place": { "chat": "s-1" }, "answers": ["focus"],
    });
    let said = call(app, "cockpit::here", here).await;
    assert_eq!(said.unwrap(), json!({ "ok": true }));
}

fn why(answer: Result<Value, Error>) -> (String, String) {
    match answer {
        Err(Error::Remote { code, message, .. }) => (code, message),
        other => panic!("not refused: {other:?}"),
    }
}

async fn last(live: &Live, seen: &Seen, count: usize) -> Value {
    live.until(&format!("{count} were told"), async || {
        seen.lock().unwrap().len() >= count
    })
    .await;
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), count, "{seen:?}");
    seen.last().unwrap().clone()
}

/// The conversations that there are.
fn keeps_chats(iii: &IIIClient) {
    let get = |asked: Value| async move {
        let there = ["s-1", "s-2"].contains(&asked["session_id"].as_str().unwrap_or_default());
        let meta = json!({ "harness": "claude-code" });
        Ok::<_, Error>(json!({ "meta": there.then_some(meta) }))
    };
    iii.register_function("session::get", RegisterFunction::new_async(get));
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn the_app_in_front_is_asked_and_told_who_asks() {
    let Some(live) = Live::start().await else {
        return;
    };
    let app = live.connect_to_home("iii-desktop-1").await;
    let harness = live.connect("harness").await;
    keeps_chats(&harness);
    let seen = observe(&app, "cockpit::on-open").await;
    let open = async |asked: Value| call_as_agent(&harness, "cockpit::open", asked).await;
    let settings = json!({ "address": "iii://app/settings/cockpit" });

    // Nobody is there: it is said, and nothing waits.
    let nobody = open(settings.clone()).await.unwrap();
    let said =
        "No iii app said that it is in front, and an older one can't say it, so nothing was opened";
    assert_eq!(nobody, json!({ "device": null, "did": said }));
    let (code, message) =
        why(open(json!({ "address": "iii://app/settings", "device": "Leo" })).await);
    assert_eq!(code, "COCKPIT_UNKNOWN_DEVICE", "{message}");
    assert!(message.contains("an older one can't say it"), "{message}");

    // An app of before says only that it shows the Dashboard.
    let old = json!({ "device": phone("fold"), "view": null, "visible": true });
    call(&app, "cockpit::dashboard::here", old).await.unwrap();
    let (code, message) = why(open(settings.clone()).await);
    assert_eq!(code, "COCKPIT_APP_TOO_OLD");
    assert_eq!(
        message,
        "the iii app on Ana's fold is too old to open the settings of cockpit when asked to. Tell \
         the person where it is instead"
    );

    comes(&app, mac(), &ALL).await;
    let asked = json!({
        "address": "iii://app/settings/cockpit",
        "note": " The widgets are\nset here ",
    });
    let opened = open(asked).await.unwrap();
    let on_mac = json!({ "id": "mac", "name": "Ana's Mac" });
    let did = "Asked Ana's Mac to open the settings of cockpit";
    assert_eq!(opened, json!({ "device": on_mac, "did": did }));
    let agent = json!({ "kind": "agent", "session_id": "s-1", "harness": "claude-code" });
    assert_eq!(
        last(&live, &seen, 1).await,
        json!({
            "device": "mac", "address": "iii://app/settings/cockpit", "by": agent,
            "note": "The widgets are set here",
        })
    );

    // A worker that does it for a conversation is still itself.
    let kanban = live.connect("kanban").await;
    for (at, session) in [(2, None), (3, Some("s-2"))] {
        let asked = json!({ "address": "iii://app/chat/s-1", "session_id": session });
        call(&kanban, "cockpit::open", asked).await.unwrap();
        let by = last(&live, &seen, at).await["by"].clone();
        let mut is = json!({ "kind": "worker", "worker": "kanban" });
        if session.is_some() {
            is["session_id"] = json!("s-2");
            is["harness"] = json!("claude-code");
        }
        assert_eq!(by, is);
    }
    // And `iii call` is the agent that says it is one.
    let asked =
        json!({ "address": "iii://app/file?path=/srv/acme/orders.csv", "session_id": "s-2" });
    let opened = live.cli(true, "cockpit::open", &asked).unwrap();
    assert_eq!(opened["did"], "Asked Ana's Mac to open orders.csv");
    let by = last(&live, &seen, 4).await["by"].clone();
    let agent = json!({ "kind": "agent", "session_id": "s-2", "harness": "claude-code" });
    assert_eq!(by, agent);
    // Its harness says so for it; what the call says wins.
    let defaults = defaults_of(&app, "s-2").await;
    assert!(defaults["default"]["cockpit::open"].is_object());
    for (at, said, is) in [(5, None, "s-2"), (6, Some("s-1"), "s-1")] {
        let mut asked = json!({ "address": "iii://app/settings" });
        if let Some(said) = said {
            asked["session_id"] = json!(said);
        }
        live.cli_with(Some(&defaults), true, "cockpit::open", &asked)
            .unwrap();
        assert_eq!(last(&live, &seen, at).await["by"]["session_id"], is);
    }

    // Another device by its name, which opens less, and one that left.
    comes(&app, phone("pixel"), &["chat", "a-thing-of-tomorrow"]).await;
    let asked = json!({ "address": "iii://app/chat/s-1", "device": "ana's PIXEL" });
    let opened = open(asked).await.unwrap();
    assert_eq!(opened["device"]["id"], "pixel");
    assert_eq!(last(&live, &seen, 7).await["device"], "pixel");
    let (code, message) = why(open(settings.clone()).await);
    assert_eq!(code, "COCKPIT_APP_TOO_OLD");
    assert!(
        message.ends_with("In front, Ana's Mac can: name it in `device`"),
        "{message}"
    );
    let left = json!({ "device": phone("pixel"), "visible": false });
    call(&app, "cockpit::here", left).await.unwrap();
    let asked = json!({ "address": "iii://app/chat/s-1", "device": "pixel" });
    let away = open(asked).await.unwrap();
    let said = "Ana's pixel did not say that it has the iii app in front, and an older app can't say it, so nothing \
                was opened";
    assert_eq!(away, json!({ "device": null, "did": said }));
    let on_mac = open(settings).await.unwrap();
    assert_eq!(on_mac["device"]["id"], "mac");
    assert_eq!(last(&live, &seen, 8).await["device"], "mac");
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn what_is_not_there_is_refused_and_what_was_written_is_not_repeated() {
    let Some(live) = Live::start().await else {
        return;
    };
    let app = live.connect_to_home("iii-desktop-1").await;
    let harness = live.connect("harness").await;
    keeps_chats(&harness);
    let seen = observe(&app, "cockpit::on-open").await;
    comes(&app, mac(), &ALL).await;
    let ops = json!([{ "op": "add_view", "id": "v_7", "name": "Ana's day", "items": [] }]);
    let ops = json!({ "ops": ops, "device": mac() });
    call(&app, "cockpit::dashboard::apply", ops).await.unwrap();
    // Each from a conversation of its own, so that none is one too many.
    let open = async |address: &str, session: &str| {
        let asked = json!({ "address": address, "session_id": session });
        call(&harness, "cockpit::open", asked).await
    };

    for (address, is) in [
        ("iii://app/settings/nobody", "COCKPIT_UNKNOWN_WORKER"),
        ("iii://nobody/ticket/7", "COCKPIT_UNKNOWN_WORKER"),
        ("iii://storage/acme/orders.csv", "COCKPIT_UNKNOWN_WORKER"),
        ("iii://app/chat/s-3", "COCKPIT_UNKNOWN_CHAT"),
        ("iii://app/dashboard/Night", "COCKPIT_UNKNOWN_VIEW"),
        ("iii://app/widget/w_1", "COCKPIT_UNKNOWN_WIDGET"),
        ("https://example.com", "COCKPIT_BAD_ADDRESS"),
        ("iii://app/chat/../settings", "COCKPIT_BAD_ADDRESS"),
        ("iii://app/composer", "COCKPIT_BAD_ADDRESS"),
    ] {
        assert_eq!(code(open(address, "s-9").await), is, "{address}");
    }
    assert!(seen.lock().unwrap().is_empty(), "{seen:?}");

    // A view by its name goes by its id, and a secret of a draft nowhere but there.
    for (at, address, told, did) in [
        (
            1,
            "iii://app/dashboard/ana's DAY",
            "iii://app/dashboard/v_7",
            "a view of the Dashboard",
        ),
        // No iii-directory here knows the registry: that is no no.
        (
            2,
            "iii://app/worker/nobody",
            "iii://app/worker/nobody",
            "the page of nobody in the registry",
        ),
        (
            3,
            "iii://app/chat/new?text=Mugs for Quay",
            "iii://app/chat/new?text=Mugs%20for%20Quay",
            "a new conversation",
        ),
        (
            4,
            "iii://app/file?path=/srv/acme/nowhere.csv",
            "iii://app/file?path=/srv/acme/nowhere.csv",
            "nowhere.csv",
        ),
    ] {
        let opened = open(address, &format!("c-{at}")).await.unwrap();
        assert_eq!(opened["did"], format!("Asked Ana's Mac to open {did}"));
        assert_eq!(last(&live, &seen, at).await["address"], told);
    }
    let note = json!({ "address": "iii://app/settings", "note": "Leo waits", "session_id": "c-5" });
    call(&harness, "cockpit::open", note).await.unwrap();
    assert_eq!(last(&live, &seen, 5).await["note"], "Leo waits");
    let long = json!({ "address": "iii://app/settings", "note": "é".repeat(151) });
    assert_eq!(
        code(call_as_agent(&harness, "cockpit::open", long).await),
        "COCKPIT_BAD_OP"
    );
    let log = live.log("home");
    for written in ["Mugs", "Leo waits", "nowhere.csv"] {
        assert!(!log.contains(written), "{written}: {log}");
    }

    // Six in a minute for one conversation, and the others go on.
    for at in 6..12 {
        open("iii://app/settings", "busy").await.unwrap();
        last(&live, &seen, at).await;
    }
    let (code, message) = why(open("iii://app/settings", "busy").await);
    assert_eq!(code, "COCKPIT_LIMIT", "{message}");
    open("iii://app/settings", "calm").await.unwrap();
    last(&live, &seen, 12).await;
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn each_is_only_for_whom_it_is() {
    let Some(mut live) = Live::new() else {
        return;
    };
    // Without State there is no Dashboard, and this is not of it.
    live.start_engine().await;
    live.start_home();
    let app = live.connect("ide-apple-1").await;
    live.until("the app is heard", async || {
        let here = json!({ "device": mac(), "visible": true, "opens": ["settings"] });
        call(&app, "cockpit::here", here).await.is_ok()
    })
    .await;
    let harness = live.connect("harness").await;
    let settings = json!({ "address": "iii://app/settings" });
    let opened = call_as_agent(&harness, "cockpit::open", settings.clone()).await;
    let did = "Asked Ana's Mac to open its settings";
    assert_eq!(opened.unwrap()["did"], did);

    let (code, message) = why(call(&app, "cockpit::open", settings.clone()).await);
    assert_eq!(code, "COCKPIT_FORBIDDEN", "{message}");
    for script in ["code-runner", "fp"] {
        let script = live.connect(script).await;
        let (code, message) = why(call_as_agent(&script, "cockpit::open", settings.clone()).await);
        assert_eq!(code, "COCKPIT_FORBIDDEN", "{message}");
    }
    let another = json!({ "address": "iii://app/settings", "session_id": "s-2" });
    let (code, message) = why(call_as_agent(&harness, "cockpit::open", another).await);
    assert_eq!(code, "COCKPIT_BAD_OP", "{message}");

    let here = json!({ "device": mac(), "visible": true, "opens": ["settings"] });
    let agent = call_as_agent(&app, "cockpit::here", here.clone()).await;
    let worker = call(&harness, "cockpit::here", here).await;
    for answer in [agent, worker] {
        let (code, message) = why(answer);
        assert_eq!(code, "COCKPIT_PERSON_ONLY", "{message}");
    }
}

/// What only another worker knows is asked of it, as that one answers it.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn the_registry_and_the_widgets_say_what_there_is() {
    let Some(mut live) = Live::new() else {
        return;
    };
    live.start_engine().await;
    live.start_home();
    let app = live.connect("iii-desktop-1").await;
    let harness = live.connect("harness").await;
    keeps_chats(&harness);
    // By it the widgets know that the harness keeps agents out of what is the person's.
    for id in ["harness::outside::judge", "harness::send"] {
        harness.register_function(
            id,
            RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({}))),
        );
    }
    let info = |asked: Value| match asked["name"].as_str() {
        Some("queue") => Ok(json!({ "name": "queue" })),
        _ => Err(Error::Handler(
            "D310 not_found: registry worker nobody@latest".to_string(),
        )),
    };
    let directory = live.connect("iii-directory").await;
    directory.register_function(
        "directory::registry::workers::info",
        RegisterFunction::new(info),
    );
    live.until("the widgets are on", async || {
        let on = json!({ "id": "cockpit", "value": { "widgets": "on" } });
        let _ = call(&app, "configuration::set", on).await;
        call_as_agent(&harness, "cockpit::widgets::list", json!({}))
            .await
            .is_ok()
    })
    .await;
    comes(&app, mac(), &ALL).await;
    let open = async |address: &str| {
        let address = json!({ "address": address });
        call_as_agent(&harness, "cockpit::open", address).await
    };

    open("iii://app/worker/queue").await.unwrap();
    // It runs here, whatever the registry has.
    open("iii://app/worker/harness").await.unwrap();
    assert_eq!(
        code(open("iii://app/worker/nobody").await),
        "COCKPIT_UNKNOWN_WORKER"
    );
    // The registry doesn't know it, and Compose, where it may be, doesn't answer.
    let compose = live.connect("compose").await;
    compose.register_function(
        "compose::status",
        RegisterFunction::new(|_: Value| {
            Err::<Value, _>(Error::Handler("busy with an update".to_string()))
        }),
    );
    live.until("Compose doesn't answer", async || {
        code(call(&harness, "compose::status", json!({})).await) != "function_not_found"
    })
    .await;
    let opened = open("iii://app/worker/nobody").await.unwrap();
    let did = "Asked Ana's Mac to open the page of nobody in the registry";
    assert_eq!(opened["did"], did);

    let source = "import { Text } from '@iii-dev/native-ui'\n\nexport default function Main() {\n  \
                  return <Text>Hello, Ana</Text>\n}\n";
    let write = json!({ "title": "Hello", "text": "Hello, Ana", "source": source });
    let written = call_as_agent(&harness, "cockpit::widgets::write", write).await;
    let widget = written.unwrap()["widget_id"].as_str().unwrap().to_string();
    let opened = open(&format!("iii://app/widget/{widget}")).await.unwrap();
    assert_eq!(opened["did"], "Asked Ana's Mac to open a widget");
    assert_eq!(
        code(open("iii://app/widget/w_none").await),
        "COCKPIT_UNKNOWN_WIDGET"
    );
    // It is there for whoever asks: this worker looks, for no conversation but by
    // what goes along with a call, and that is another than the widget's.
    let kanban = live.connect("kanban").await;
    let turn = || Context::current_with_baggage([KeyValue::new("iii.session.id", "s-2")]);
    for (asks, of) in [(&harness, turn()), (&kanban, Context::new())] {
        let open = async |widget: &str| {
            let address = json!({ "address": format!("iii://app/widget/{widget}") });
            let opened = call(asks, "cockpit::open", address);
            opened.with_context(of.clone()).await
        };
        let opened = open(&widget).await.unwrap();
        assert_eq!(opened["did"], "Asked Ana's Mac to open a widget");
        assert_eq!(code(open("w_none").await), "COCKPIT_UNKNOWN_WIDGET");
    }
}
