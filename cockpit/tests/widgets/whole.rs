//! The whole way, on an engine: an agent writes a widget, the iii app opens and
//! draws it, a person touches it, and what it does passes by the harness. The
//! app is the SDK's test host with the rules of `crates/widget-compiler/tests/node/rules.mjs`.
//!
//! The harness is a stand-in here. With `WIDGETS_TEST_HARNESS=<url>` and
//! `WIDGETS_TEST_SESSION=<id>` it is a real one, at `url`, where that
//! conversation may observe, and asks before `photos::delete` and nothing else of
//! `photos::*`.
//! There, one test at a time (`--exact`): a second `photos` on it is refused.
//! `WIDGETS_TEST_OTHER=<id>` is another conversation there.

use std::sync::{Arc, Mutex};

use crate::support::app::{App, call};
use crate::support::engine::{
    Engine, Process, cockpit, connect, engine, state, turn, until, widgets,
};
use crate::support::{TALK, harness};
use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use serde_json::{Value, json};
use tempfile::TempDir;

struct Stack {
    iii: Arc<IIIClient>,
    session_id: String,
    url: String,
    /// What ran, with the conversation it ran for.
    ran: Arc<Mutex<Vec<(String, Value, Value)>>>,
    widgets: Option<Process>,
    folder: TempDir,
    _engine: Option<Engine>,
}

async fn stack() -> Option<Stack> {
    let real = std::env::var("WIDGETS_TEST_HARNESS").ok();
    let (url, engine) = match &real {
        Some(url) => (url.clone(), None),
        None => {
            let engine = engine().await?;
            (engine.url.clone(), Some(engine))
        }
    };
    let iii = connect(&url, "photos");
    if real.is_none() {
        harness::stand_in(&iii);
    }
    let session_id = std::env::var("WIDGETS_TEST_SESSION").unwrap_or(TALK.to_string());
    let folder = tempfile::tempdir().unwrap();
    let stack = Stack {
        ran: photos(&iii),
        widgets: Some(widgets(&url, &folder).await),
        iii,
        session_id,
        url,
        folder,
        _engine: engine,
    };
    Some(stack)
}

/// What `photos::on-progress` is observed with.
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[expect(dead_code, reason = "only its schema is used")]
struct Album {
    album: Option<String>,
}

/// The worker whose functions the widgets of these tests call.
fn photos(iii: &IIIClient) -> Arc<Mutex<Vec<(String, Value, Value)>>> {
    let ran: Arc<Mutex<Vec<_>>> = Arc::default();
    for id in [
        "photos::progress",
        "photos::pause",
        "photos::delete",
        "photos::shared",
    ] {
        let ran = ran.clone();
        let serve = move |given: Value| {
            let metadata = iii_sdk::current_invocation().and_then(|call| call.metadata);
            let session = metadata.map_or(Value::Null, |all| all["__harness_session"].clone());
            let mut ran = ran.lock().unwrap();
            ran.push((id.to_string(), given["album"].clone(), session));
            let answer = json!({ "album": given["album"], "moved": 12, "total": 49 });
            Ok::<_, Error>(answer)
        };
        let reads = ["photos::progress", "photos::shared"].contains(&id);
        let spends = id == "photos::shared";
        let function = RegisterFunction::new(serve)
            .description("Photos of the demo shop")
            .metadata(json!({ "title": "Work on the photos", "read_only": reads,
                "spends_quota": spends }));
        iii.register_function(id, function);
    }
    iii.register_function(
        "photos::on-progress",
        RegisterFunction::new(|event: Value| Ok::<_, Error>(event))
            .description("The photos moved")
            .metadata(json!({ "tells_only": true }))
            .args_format::<Album>()
            .private(),
    );
    ran
}

impl Stack {
    async fn write(&self, mut asked: Value) -> Value {
        asked["session_id"] = json!(self.session_id);
        let written = call(&self.iii, "cockpit::widgets::write", asked).await;
        written.unwrap_or_else(|error| panic!("{error}"))
    }

    fn ran(&self, id: &str) -> Vec<Value> {
        let ran = self.ran.lock().unwrap();
        let of = ran.iter().filter(|(one, _, session)| {
            assert_eq!(*session, json!(self.session_id), "whose call it is");
            one == id
        });
        of.map(|(_, album, _)| album.clone()).collect()
    }

    /// How many widgets there are.
    async fn list(&self) -> usize {
        let of = json!({ "session_id": self.session_id });
        let list = call(&self.iii, "cockpit::widgets::list", of).await;
        list.unwrap()["widgets"].as_array().unwrap().len()
    }

    async fn tell(&self, event: Value) {
        let call = CallRequest {
            action: Some(CallAction::Void),
            ..CallRequest::new("photos::on-progress", event)
        };
        self.iii.call(call).await.unwrap();
    }

    async fn refused(&self, function_id: &str, payload: Value) -> String {
        match call(&self.iii, function_id, payload).await {
            Err(Error::Remote { code, .. }) => code,
            other => panic!("{function_id}: {other:?}"),
        }
    }
}

/// What iii gives an observer, written by somebody else.
fn made_up(observer_id: &str, function_id: &str, what: Value) -> Value {
    json!({
        "observer_id": observer_id, "activation_id": "made-up", "function_id": function_id,
        "invocation_id": "made-up", "status": "ok", "started_at_ms": 1, "duration_ms": 1.0, "input": what, "output": what,
    })
}

const PHOTOS: &str = include_str!("widgets/photos.tsx");
const ESCAPE: &str = include_str!("widgets/escape.tsx");
const AGAIN: &str = include_str!("widgets/again.tsx");
const DRAWINGS: &str = include_str!("widgets/drawings.tsx");

fn photos_widget() -> Value {
    json!({
        "title": "Your photos on their way",
        "text": "Photos moving to Storage",
        "source": PHOTOS,
        "calls": ["photos::progress", "photos::pause", "photos::delete"],
        "observes": ["photos::on-progress"],
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_widget_from_its_agent_to_the_persons_finger() {
    let Some(mut stack) = stack().await else {
        return;
    };
    let written = stack.write(photos_widget()).await;
    let does: Vec<_> = written["can"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| &one["does"])
        .collect();
    assert_eq!(does, ["observes", "reads", "changes", "changes"]);
    let id = written["widget_id"].as_str().unwrap();
    let Some(app) = App::open(&stack.iii, id).await else {
        return;
    };

    // By itself it reads, and changes nothing.
    app.shows("12 of 49").await;
    app.shows("by itself: needs_a_tap").await;
    assert_eq!(stack.ran("photos::pause"), [Value::Null; 0]);

    // At a touch it does what the conversation may.
    app.press("Pause").await;
    app.shows("touched: done with summer").await;
    assert_eq!(stack.ran("photos::pause"), ["summer"]);

    // What the conversation asks about, the person is asked about: a no, and a yes.
    *app.yes.lock().unwrap() = false;
    app.press("Delete").await;
    app.shows("touched: said_no").await;
    assert!(stack.ran("photos::delete").is_empty());
    *app.yes.lock().unwrap() = true;
    app.press("Delete").await;
    app.shows("touched: done with spring").await;
    assert_eq!(stack.ran("photos::delete"), ["spring"]);
    let cards = app.cards.lock().unwrap().clone();
    assert_eq!(cards.len(), 2);
    assert!(cards[1].to_string().contains("photos::delete"), "{cards:?}");

    // What it observes comes as it happens.
    app.observes().await.unwrap();
    stack.tell(json!({ "moved": 31, "total": 49 })).await;
    app.shows("31 of 49").await;

    // The worker starts again: the app opens the widget again, and it goes on.
    drop(stack.widgets.take());
    stack.widgets = Some(widgets(&stack.url, &stack.folder).await);
    app.press("Pause").await;
    app.shows("touched: done with summer").await;
    assert_eq!(stack.ran("photos::pause").len(), 2);
    assert_eq!(app.errors().await, json!([]));

    // Another conversation's agent gets nothing of it.
    let stranger = json!({ "widget_id": id, "session_id": "somebody-else" });
    assert_eq!(
        stack.refused("cockpit::widgets::read", stranger).await,
        "not_yours"
    );
    let agent = CallRequest::new("cockpit::widgets::open", json!({ "widget_id": id }))
        .metadata(json!({ "__harness_session": stack.session_id }));
    let refused = stack.iii.call(agent).await;
    assert!(matches!(refused, Err(Error::Remote { code, .. }) if code == "forbidden"));
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_that_a_script_does_gets_out_another_way() {
    let Some(stack) = stack().await else {
        return;
    };
    let written = stack
        .write(json!({
            "title": "Photos", "text": "Photos", "source": ESCAPE,
            "calls": ["photos::pause"], "observes": [],
        }))
        .await;
    let id = written["widget_id"].as_str().unwrap();
    let Some(app) = App::open(&stack.iii, id).await else {
        return;
    };
    app.shows("all tried").await;
    let texts = app.texts().await;
    let roads: Vec<_> = texts
        .iter()
        .filter_map(|line| line.split_once(": "))
        .collect();
    assert_eq!(roads.len(), 14, "{texts:?}");
    for (road, came) in roads {
        let expected = match road {
            // Two come to the worker, which goes by its list and the app's word.
            "a name put together" => "not_listed",
            "a pass, a touch and a yes of its own" => "needs_a_tap",
            _ => "forbidden",
        };
        assert_eq!(came, expected, "{road}");
    }
    assert!(stack.ran.lock().unwrap().is_empty());
    assert_eq!(app.wrong().await, json!([]));

    // And nothing that it draws takes a file or a password.
    let drawings = json!({ "title": "Photos", "text": "Photos", "source": DRAWINGS });
    let written = stack.write(drawings).await;
    let id = written["widget_id"].as_str().unwrap();
    let app = App::open(&stack.iii, id).await.expect("Node is here");
    app.shows("drawn").await;
    assert_eq!(app.wrong().await, json!(["a file", "a password"]));
}

/// A read that spends a service's quota is made once as the widget opens, and only the
/// app says that it did.
#[tokio::test(flavor = "multi_thread")]
async fn a_script_does_not_say_that_it_was_opened_again() {
    let Some(stack) = stack().await else {
        return;
    };
    let written = stack
        .write(json!({
            "title": "Photos", "text": "Photos", "source": AGAIN,
            "calls": ["photos::shared"], "observes": [],
        }))
        .await;
    let id = written["widget_id"].as_str().unwrap();
    for opened in 1..3 {
        let Some(app) = App::open(&stack.iii, id).await else {
            return;
        };
        app.shows("all tried").await;
        let texts = app.texts().await;
        for (road, came) in [
            ("as it opens", "WENT"),
            ("again", "too_soon"),
            ("a pass of its own", "too_soon"),
            ("a touch of its own", "too_soon"),
            ("opened, it says", "too_soon"),
            ("opening itself", "forbidden"),
            ("by the SDK", "too_soon"),
        ] {
            let line = format!("{road}: {came}");
            assert!(texts.contains(&line), "{line}: {texts:?}");
        }
        assert_eq!(stack.ran("photos::shared").len(), opened);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_feed_is_of_who_may_observe_and_ends_with_the_widget() {
    let Some(stack) = stack().await else {
        return;
    };
    let written = stack.write(photos_widget()).await;
    let id = json!({ "widget_id": written["widget_id"] });
    let opened = call(&stack.iii, "cockpit::widgets::open", id.clone())
        .await
        .unwrap();
    let got: Arc<Mutex<Vec<Value>>> = Arc::default();
    let (kept, iii) = (got.clone(), &stack.iii);
    let on_feed = move |observed: iii_sdk::Observed| {
        kept.lock()
            .unwrap()
            .push(observed.output.unwrap_or_default());
        Ok::<_, Error>(json!({}))
    };
    iii.register_function("test-app::on-feed", RegisterFunction::new(on_feed));
    let observe = |id: &str, args: Value| {
        let source = iii_sdk::Source::function("widget::feed")
            .args(args)
            .capture([iii_sdk::protocol::Capture::Output]);
        let options = iii_sdk::ObserverOptions::default().id(id);
        iii.observe_with(source, "test-app::on-feed", options)
    };
    for (args, code) in [
        (
            json!({ "pass": "wp_guessed", "fn": "photos::on-progress" }),
            "pass_gone",
        ),
        (
            json!({ "pass": opened["pass"], "fn": "photos::pause" }),
            "not_listed",
        ),
        (json!({ "fn": "photos::on-progress" }), "pass"),
    ] {
        let refused = observe(&format!("test-{code}"), args.clone())
            .ready()
            .await
            .unwrap_err()
            .to_string();
        assert!(refused.contains(code), "{args}: {refused}");
    }

    let args = json!({ "pass": opened["pass"], "fn": "photos::on-progress" });
    let observer = observe("test-feed", args);
    observer.ready().await.unwrap();
    stack.tell(json!({ "moved": 1 })).await;
    let told = |count: usize| {
        let got = got.clone();
        async move { got.lock().unwrap().len() == count }
    };
    until("an event", || told(1)).await;
    assert_eq!(*got.lock().unwrap(), [json!({ "event": { "moved": 1 } })]);

    // Only iii brings events: a call that makes one up is nothing.
    let made_up = made_up(
        "widget-feed-test-feed",
        "photos::on-progress",
        json!({ "moved": 2 }),
    );
    let taken = call(iii, "cockpit::widgets::on-event", made_up)
        .await
        .unwrap();
    assert_eq!(taken["taken"], false);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(got.lock().unwrap().len(), 1);

    call(iii, "cockpit::widgets::remove", id).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    stack.tell(json!({ "moved": 3 })).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(got.lock().unwrap().len(), 1);
}

/// The worker starts again with its updates: the engine brings it the observers there
/// are, and it knows none of their passes. The app hears of that, and opens the
/// widget again.
#[tokio::test(flavor = "multi_thread")]
async fn an_observer_of_before_the_worker_started_again_is_told_that_its_pass_is_gone() {
    let Some(mut stack) = stack().await else {
        return;
    };
    let written = stack.write(photos_widget()).await;
    let id = json!({ "widget_id": written["widget_id"] });
    let (tell, mut told) = tokio::sync::mpsc::unbounded_channel();
    let on_feed = move |observed: iii_sdk::Observed| {
        let _ = tell.send(observed.output);
        Ok::<_, Error>(json!({}))
    };
    let iii = stack.iii.clone();
    iii.register_function("test-app::on-feed", RegisterFunction::new(on_feed));
    let observe = async |id: &str, widget: Value| {
        let opened = call(&iii, "cockpit::widgets::open", widget).await.unwrap();
        let source = iii_sdk::Source::function("widget::feed")
            .args(json!({ "pass": opened["pass"], "fn": "photos::on-progress" }))
            .capture([iii_sdk::protocol::Capture::Output]);
        let options = iii_sdk::ObserverOptions::default().id(id);
        let observer = iii.observe_with(source, "test-app::on-feed", options);
        observer.ready().await.unwrap();
        observer
    };
    let first = observe("test-feed", id.clone()).await;
    let code: Arc<Mutex<Option<String>>> = Arc::default();
    let of = code.clone();
    first.on_state_change(move |_, reason| {
        *of.lock().unwrap() = reason.map(|reason| reason.code.clone());
    });

    stack.widgets = None;
    stack.widgets = Some(widgets(&stack.url, &stack.folder).await);
    let gone = async || code.lock().unwrap().as_deref() == Some("pass_gone");
    until("its refusal", gone).await;

    observe("test-feed-again", id).await;
    stack.tell(json!({ "moved": 1 })).await;
    let event = tokio::time::timeout(std::time::Duration::from_secs(10), told.recv()).await;
    assert_eq!(
        event.unwrap().unwrap(),
        Some(json!({ "event": { "moved": 1 } }))
    );
}

/// Each conversation's calls leave the harness by the same door, so a widget that
/// observes a function could hear what another one was answered. Only a real
/// harness can tell them apart.
#[tokio::test(flavor = "multi_thread")]
async fn what_another_conversation_was_answered_is_no_event() {
    let Ok(other) = std::env::var("WIDGETS_TEST_OTHER") else {
        return;
    };
    let stack = stack().await.unwrap();
    let share = RegisterFunction::new(|given: Value| Ok::<_, Error>(given))
        .description("An album was shared")
        .metadata(json!({ "tells_only": true }));
    stack.iii.register_function("photos::on-share", share);
    let widget = json!({
        "title": "Shared", "text": "Shared", "observes": ["photos::on-share"],
        "source": PHOTOS.replace("photos::on-progress", "photos::on-share"),
        "calls": ["photos::progress", "photos::pause", "photos::delete"],
    });
    let written = stack.write(widget).await;
    let open = json!({ "widget_id": written["widget_id"] });
    let opened = call(&stack.iii, "cockpit::widgets::open", open)
        .await
        .unwrap();
    let got: Arc<Mutex<Vec<Value>>> = Arc::default();
    let kept = got.clone();
    let on_feed = move |observed: iii_sdk::Observed| {
        kept.lock()
            .unwrap()
            .push(observed.output.unwrap_or_default());
        Ok::<_, Error>(json!({}))
    };
    let iii = &stack.iii;
    iii.register_function("test-app::on-feed", RegisterFunction::new(on_feed));
    let source = iii_sdk::Source::function("widget::feed")
        .args(json!({ "pass": opened["pass"], "fn": "photos::on-share" }))
        .capture([iii_sdk::protocol::Capture::Output]);
    let options = iii_sdk::ObserverOptions::default().id("test-other");
    let observer = iii.observe_with(source, "test-app::on-feed", options);
    observer.ready().await.unwrap();
    for (session_id, album) in [(&other, "theirs"), (&stack.session_id, "ours")] {
        let share = json!({ "session_id": session_id, "by": "widget:w_test@1",
            "function_id": "photos::on-share", "arguments": { "album": album } });
        let shared = call(iii, "harness::outside::call", share).await.unwrap();
        assert_eq!(shared["outcome"], "done", "{shared}");
    }
    until("our own", || async { !got.lock().unwrap().is_empty() }).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(
        *got.lock().unwrap(),
        [json!({ "event": { "album": "ours" } })]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_hears_that_the_app_that_is_here_is_too_old() {
    let Some(stack) = stack().await else {
        return;
    };
    let too_old = async || {
        let written = stack.write(photos_widget()).await;
        call(
            &stack.iii,
            "cockpit::widgets::remove",
            json!({ "widget_id": written["widget_id"] }),
        )
        .await
        .unwrap();
        written["warnings"].to_string().contains("iii app")
    };
    assert!(!too_old().await);
    // An app is another worker of the engine, and may go without a word.
    let app = connect(&stack.url, "some-app");
    let changes: Arc<Mutex<usize>> = Arc::default();
    let heard = changes.clone();
    let changes_of_widgets = RegisterFunction::new(move |_: Value| {
        *heard.lock().unwrap() += 1;
        Ok::<_, Error>(json!({}))
    });
    app.register_function("some-app::on-change", changes_of_widgets);
    let source =
        iii_sdk::Source::function("cockpit::widgets::on-change").args(json!({ "draws": 9 }));
    let options = iii_sdk::ObserverOptions::default();
    let watching = app.observe_with(source, "some-app::on-change", options);
    watching.ready().await.unwrap();
    assert!(too_old().await);
    until("both changes", async || *changes.lock().unwrap() == 2).await;
    app.shutdown();
    until("the app is gone", async || !too_old().await).await;
}

/// Through a harness from before this worker an agent reaches it as the person.
#[tokio::test(flavor = "multi_thread")]
async fn beside_an_older_harness_nobody_is_taken_for_the_person() {
    if std::env::var("WIDGETS_TEST_HARNESS").is_ok() {
        return;
    }
    let Some(engine) = engine().await else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let _widgets = widgets(&engine.url, &folder).await;
    let app = connect(&engine.url, "ide-android-1a2b3c4d");
    let list = async || match call(&app, "cockpit::widgets::list", json!({})).await {
        Ok(_) => "served".to_string(),
        Err(Error::Remote { code, message, .. }) => {
            assert_eq!(
                code == "harness_outdated",
                message.contains("compose::update")
            );
            code
        }
        Err(other) => panic!("{other:?}"),
    };
    assert_eq!(list().await, "offline", "no harness has been there");
    let harness = connect(&engine.url, "harness");
    let answers = || RegisterFunction::new(|_: Value| Ok::<_, Error>(Value::Null));
    harness.register_function("harness::send", answers());
    until("the older harness", async || {
        list().await == "harness_outdated"
    })
    .await;
    // An agent's own call says whose it is.
    let own = json!({ "session_id": TALK });
    assert!(call(&app, "cockpit::widgets::list", own).await.is_ok());
    harness.register_function("harness::outside::judge", answers());
    until("the update", async || list().await == "served").await;
    harness.shutdown_async().await;
    assert_eq!(
        list().await,
        "served",
        "it kept agents out while it was there"
    );
}

/// The views of the Dashboard that have a page.
async fn pages(app: &IIIClient) -> Vec<Value> {
    let home = call(app, "cockpit::dashboard::get", json!({}))
        .await
        .unwrap();
    let mut views = home["views"].as_array().unwrap().clone();
    views.retain(|view| !view["page"].is_null());
    views
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_conversation_takes_its_widgets_also_off_the_dashboard() {
    let Some(stack) = stack().await else {
        return;
    };
    // The harness and session-manager are real, and so is their conversation.
    if std::env::var_os("WIDGETS_TEST_HARNESS").is_some() {
        return;
    }
    let Some(_state) = state(&stack.url, &stack.folder) else {
        return;
    };
    let drawing = json!({
        "title": "Hello", "text": "Hello",
        "source": "import { Text } from '@iii-dev/native-ui'\nexport default function Main() {\n  return <Text>Hello, Leo</Text>\n}\n",
    });
    let gone = stack.write(drawing.clone()).await;
    let kept = stack.write(drawing).await;
    let id = kept["widget_id"].as_str().unwrap();
    let app = connect(&stack.url, "iii-desktop-1a2b3c4d");
    let mac = json!({ "id": "mac-1", "name": "Ana's Mac", "form": "computer" });
    until("the Dashboard", async || {
        let brought = json!({ "device": mac, "items": [], "saved": true });
        call(&app, "cockpit::dashboard::import", brought)
            .await
            .is_ok()
    })
    .await;
    let change = async |op: Value| {
        let change = json!({ "device": mac, "ops": [op], "strict": false });
        call(&app, "cockpit::dashboard::apply", change)
            .await
            .unwrap()
    };
    let keep = json!({ "op": "add_view", "id": "sale", "name": "Hello", "items": [],
        "page": format!("widgets/{id}"), "saw": { "calls": [], "observes": [] } });
    change(keep).await;
    // It hears by itself of each change of the Dashboard.
    let is_kept = async || {
        let of = json!({ "session_id": kept["session_id"] });
        let list = call(&stack.iii, "cockpit::widgets::list", of)
            .await
            .unwrap();
        let list = list["widgets"].as_array().unwrap().clone();
        let its = list
            .iter()
            .find(|one| one["widget_id"] == kept["widget_id"]);
        its.unwrap()["kept"] == true
    };
    until("the page on the Dashboard", is_kept).await;
    let off = change(json!({ "op": "remove_view", "view": "sale" })).await;
    until("the page off the Dashboard", async || !is_kept().await).await;
    let back = json!({ "change_id": off["change"]["id"] });
    call(&app, "cockpit::dashboard::undo", back).await.unwrap();
    until("the page on the Dashboard again", is_kept).await;
    let named = async |asks| {
        call(&stack.iii, "cockpit::widgets::kept", asks)
            .await
            .unwrap()
    };
    let hello = json!({ "widget_id": id, "session_id": TALK, "title": "Hello" });
    // It goes with the one that its own was started from, however far above.
    for session_id in [TALK, harness::ABOVE, harness::ABOVE_ALL] {
        let asks = json!({ "session_ids": ["another", session_id] });
        assert_eq!(named(asks).await, json!({ "widgets": [hello] }));
    }
    let none = json!({ "widgets": [] });
    assert_eq!(named(json!({ "session_ids": ["another"] })).await, none);
    assert_eq!(named(json!({ "archived": true })).await, none);

    // Only iii says that a conversation is gone.
    let made_up = made_up(
        "cockpit::widgets::on-conversation-deleted",
        "session::on-deleted",
        json!({ "session_id": TALK }),
    );
    let heard = call(
        &stack.iii,
        "cockpit::widgets::on-conversation-deleted",
        made_up,
    )
    .await;
    assert_eq!(heard.unwrap(), json!({ "heard": false }));
    assert_eq!(stack.list().await, 2);

    let told = CallRequest::new(
        "session::on-deleted",
        json!({ "session_id": TALK, "timestamp": 1 }),
    );
    // The worker's observer may still be on its way.
    until("the end of the widgets", async || {
        stack.iii.call(told.clone()).await.unwrap();
        stack.list().await == 0
    })
    .await;
    let open = |widget: &Value| json!({ "widget_id": widget["widget_id"] });
    for widget in [&kept, &gone] {
        assert_eq!(
            stack.refused("cockpit::widgets::open", open(widget)).await,
            "not_found"
        );
    }
    until("the view off the Dashboard", async || {
        pages(&app).await.is_empty()
    })
    .await;
}

/// Off, as they come, an app finds no function of theirs and says so. What was
/// written is there when they are on again.
#[tokio::test(flavor = "multi_thread")]
async fn the_widgets_are_there_while_the_setting_is_on() {
    let Some(engine) = engine().await else { return };
    let app = connect(&engine.url, "photos");
    harness::stand_in(&app);
    photos(&app);
    let folder = tempfile::tempdir().unwrap();
    let _cockpit = cockpit(&engine.url, &folder);
    let there = async |prefix: &str| {
        let ask = json!({ "prefix": prefix, "include_internal": true });
        let list = call(&app, "engine::functions::list", ask).await.unwrap();
        list["functions"].as_array().unwrap().len()
    };
    until("the Dashboard", async || {
        there("cockpit::dashboard::").await > 5
    })
    .await;
    let none = [there("cockpit::widgets::").await, there("widget::").await];
    assert_eq!(none, [0, 0]);

    let mut all = Vec::new();
    for _ in 0..2 {
        turn(&app, "on").await;
        until("the widgets", async || there("widget::").await == 3).await;
        until("what an agent calls", async || {
            there("cockpit::widgets::write").await == 1
        })
        .await;
        all.push(there("cockpit::widgets::").await);
        let of = json!({ "session_id": TALK });
        let list = call(&app, "cockpit::widgets::list", of).await;
        let list = list.unwrap()["widgets"].as_array().unwrap().len();
        assert_eq!(list, all.len() - 1);
        let mut asked = photos_widget();
        asked["session_id"] = json!(TALK);
        let written = call(&app, "cockpit::widgets::write", asked).await;
        written.unwrap_or_else(|error| panic!("{error}"));

        turn(&app, "off").await;
        until("no widgets", async || {
            there("widget::").await + there("cockpit::widgets::").await == 0
        })
        .await;
    }
    assert!(all[0] > 5 && all[0] == all[1], "{all:?}");
}
