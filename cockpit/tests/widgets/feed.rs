//! `widget::feed`, and who brings it its events.

use std::sync::Arc;
use std::time::Duration;

use crate::support::mini::{Mini, observed};
use crate::support::{Bench, TALK, bench, ids, source, writing};
use cockpit::widgets::boot::{self, Widgets};
use cockpit::widgets::broker::{At, DATA};
use cockpit::widgets::error::codes;
use cockpit::widgets::feed;
use cockpit::widgets::pushed::Push;
use cockpit::widgets::worker::Writing;
use iii_sdk::{IIIClient, InitOptions, register_worker};
use iii_widget_compiler::child::Compiler;
use serde_json::{Value, json};

/// What only tells, by the table that iii's workers share.
const TELLS: &str = "kanban::on-change";
const HARNESS: &str = "harness::outside::feed";
/// The app's observer, and the worker's for it.
const THEIRS: &str = "app-1";
const OURS: &str = "widget-feed-app-1";
const ON_EVENT: &str = "cockpit::widgets::on-event";

fn observing(ids_: &[&str]) -> Writing {
    Writing {
        source: source(&[]),
        calls: None,
        observes: ids(ids_),
        ..writing(&[])
    }
}

struct Drawn {
    mini: Mini,
    bench: Bench,
    widget_id: String,
    pass: String,
    _iii: Arc<IIIClient>,
}

/// A widget that observes [`TELLS`], drawn in an app that observes for it.
async fn drawn(more: Value) -> Drawn {
    let drawn = observed_by_the_app(TELLS, more, |_| {}).await;
    assert_eq!(drawn.answered().await, Value::Null);
    drawn
}

/// `meanwhile`: between the widget's writing and its drawing.
async fn observed_by_the_app(id: &str, more: Value, meanwhile: impl FnOnce(&Bench)) -> Drawn {
    observed_at(At::Chat, id, more, |bench, _| meanwhile(bench)).await
}

/// `meanwhile`: with the widget's id.
async fn observed_at(at: At, id: &str, more: Value, meanwhile: impl FnOnce(&Bench, &str)) -> Drawn {
    let bench = bench();
    // What is pushed to it is in no list.
    let listed: &[&str] = if id == DATA { &[] } else { &[id] };
    let written = bench.worker.write(observing(listed)).await;
    let widget_id = written
        .unwrap_or_else(|refusal| panic!("{refusal}"))
        .widget
        .id;
    meanwhile(&bench, &widget_id);
    let opened = bench.worker.open(widget_id.clone(), at).await;
    let pass = opened.unwrap_or_else(|refusal| panic!("{refusal}")).pass;
    let mini = Mini::start().await;
    let iii = Arc::new(register_worker(&mini.url, InitOptions::default()));
    let (feeds, _) = feed::register(&iii, &bench.worker);
    tokio::spawn(feeds.hear_of_pushes());
    let is_feed = |frame: &Value| frame["type"] == "registerfunction" && frame["id"] == feed::FEED;
    mini.wait("widget::feed", is_feed).await;
    let mut args = json!({ "pass": pass, "fn": id });
    args.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    mini.say(
        json!({ "type": "observeradded", "function_id": feed::FEED, "namespace": "default",
        "revision": 2, "observer": { "id": THEIRS, "args": args, "filters": {},
            "target": "app::on-feed", "capture": ["output"] } }),
    );
    Drawn {
        mini,
        bench,
        widget_id,
        pass,
        _iii: iii,
    }
}

impl Drawn {
    /// The code the app's observer was refused with last, null for none.
    async fn answered(&self) -> Value {
        let is_ack = |frame: &Value| frame["type"] == "observerack" && frame["id"] == THEIRS;
        let ack = self.mini.wait("an answer to the app", is_ack).await;
        ack["error"]["code"].clone()
    }

    async fn refused(&self) -> Value {
        for _ in 0..100 {
            let code = self.answered().await;
            if !code.is_null() {
                return code;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Value::Null
    }

    fn happens(&self, event: Value) {
        let told = observed(OURS, HARNESS, json!({}), json!({ "event": event }));
        self.mini.deliver(ON_EVENT, OURS, told);
    }

    /// The app's observer isn't there any more.
    fn ends(&self) {
        self.mini.say(
            json!({ "type": "observerremoved", "function_id": feed::FEED, "namespace": "default",
            "revision": 3, "id": THEIRS }),
        );
    }

    async fn passed_on(&self) -> Vec<Value> {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let fed = self
            .mini
            .all(|frame| frame["type"] == "invokefunction" && frame["function_id"] == feed::FEED);
        fed.iter().map(|fed| fed["data"]["event"].clone()).collect()
    }
}

/// Every call that the harness makes for any conversation leaves on one
/// connection: only the harness knows whose each was, so it observes the source.
#[tokio::test(flavor = "multi_thread")]
async fn the_harness_observes_the_source_for_the_widgets_conversation() {
    let filters = json!({ "input.board": { "$eq": "local" } });
    let drawn = drawn(json!({ "args": { "ticket_id": "KAN-1" }, "filters": filters })).await;
    let of_ours = drawn.mini.all(|frame| frame["type"] == "observe");
    assert_eq!(of_ours.len(), 1, "{of_ours:?}");
    assert_eq!(of_ours[0]["source"]["function_id"], HARNESS);
    let by = format!("widget:{}@1", drawn.widget_id);
    let asked = json!({ "session_id": TALK, "by": by, "function_id": TELLS,
        "args": { "ticket_id": "KAN-1" }, "filters": filters });
    assert_eq!(of_ours[0]["source"]["args"], asked);

    drawn.happens(json!({ "ticket": "KAN-1" }));
    assert_eq!(drawn.passed_on().await, [json!({ "ticket": "KAN-1" })]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_of_the_harness_later_on_ends_it() {
    let drawn = drawn(json!({})).await;
    drawn.mini.say(
        json!({ "type": "observerstatechanged", "id": OURS, "state": "error", "fires": 3,
        "reason": { "code": "not_allowed", "message": "the rules say no by now" } }),
    );
    assert_eq!(drawn.refused().await, "not_allowed");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_archived_conversation_hears_nothing_more() {
    let drawn = drawn(json!({})).await;
    drawn.happens(json!("before"));
    assert_eq!(drawn.passed_on().await, [json!("before")]);
    drawn.bench.fake.talk(false, true);
    tokio::time::sleep(Duration::from_secs(3)).await;
    drawn.happens(json!("after"));
    assert_eq!(drawn.refused().await, "archived");
    assert_eq!(drawn.passed_on().await, [json!("before")]);
}

/// Session-manager says it as it happens, and not one event more goes out.
#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_archived_a_moment_ago_hears_nothing_more() {
    const ARCHIVED: &str = "widgets-conversation-archived";
    let drawn = drawn(json!({})).await;
    drawn.happens(json!("before"));
    assert_eq!(drawn.passed_on().await, [json!("before")]);
    // Another one was: this one goes on.
    let told = || observed(ARCHIVED, "session::on-meta-updated", json!({}), Value::Null);
    drawn.mini.deliver(ON_EVENT, ARCHIVED, told());
    drawn.happens(json!("meanwhile"));
    assert_eq!(
        drawn.passed_on().await,
        [json!("before"), json!("meanwhile")]
    );
    drawn.bench.fake.talk(false, true);
    drawn.mini.deliver(ON_EVENT, ARCHIVED, told());
    for n in 0..20 {
        drawn.happens(json!(n));
    }
    assert_eq!(drawn.refused().await, "archived");
    assert_eq!(drawn.passed_on().await.len(), 2);
}

/// A page on the Dashboard that the person saw observe `seen`, drawn there.
async fn on_the_dashboard(seen: &'static [&'static str], archived: bool) -> Drawn {
    let keep = |bench: &Bench, id: &str| {
        bench.fake.keep("sale", id, &[], seen);
        bench.fake.talk(false, archived);
    };
    observed_at(At::Dashboard, TELLS, json!({}), keep).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_on_the_dashboard_goes_on_hearing_until_it_is_taken_off() {
    let drawn = on_the_dashboard(&[TELLS], true).await;
    assert_eq!(
        drawn.answered().await,
        Value::Null,
        "archived, and it hears"
    );
    drawn.happens(json!({ "ticket": 1 }));
    assert_eq!(drawn.passed_on().await, [json!({ "ticket": 1 })]);

    drawn.bench.fake.take_off("sale");
    drawn.bench.worker.learn().await.unwrap();
    drawn.happens(json!({ "ticket": 2 }));
    assert_eq!(drawn.refused().await, "not_kept");
    assert_eq!(drawn.passed_on().await.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_person_has_not_seen_is_not_observed_there() {
    let drawn = on_the_dashboard(&[], false).await;
    assert_eq!(drawn.answered().await, "not_seen");
}

/// It was hearing when its conversation was archived, and goes on.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_on_the_dashboard_hears_on_as_its_conversation_is_archived() {
    let drawn = on_the_dashboard(&[TELLS], false).await;
    assert_eq!(drawn.answered().await, Value::Null);
    drawn.happens(json!("before"));
    assert_eq!(drawn.passed_on().await, [json!("before")]);
    drawn.bench.fake.talk(false, true);
    tokio::time::sleep(Duration::from_secs(3)).await;
    drawn.happens(json!("after"));
    assert_eq!(drawn.passed_on().await, [json!("before"), json!("after")]);
}

/// Pushes `line` to `widget_id`.
async fn push(bench: &Bench, widget_id: &str, line: &str) {
    let id = widget_id.to_string();
    let slot = bench.worker.shelf(move |shelf| shelf.slot(&id)).await;
    let push: Push = serde_json::from_value(json!({ "line": line, "data": [line] })).unwrap();
    bench.worker.push(&slot.unwrap(), push).await.unwrap();
}

/// It is this worker's own: the harness isn't asked, which has no such function and
/// knows nothing of a conversation of another harness.
#[tokio::test(flavor = "multi_thread")]
async fn a_widget_hears_what_is_pushed_to_it_and_to_no_other() {
    let away = |bench: &Bench| bench.fake.say(|said| said.harness_away = true);
    let drawn = observed_by_the_app(DATA, json!({}), away).await;
    assert_eq!(drawn.answered().await, Value::Null);
    let other = drawn.bench.worker.write(writing(&[])).await;
    let other = other
        .unwrap_or_else(|refusal| panic!("{refusal}"))
        .widget
        .id;
    push(&drawn.bench, &other, "another's").await;
    push(&drawn.bench, &drawn.widget_id, "mine").await;
    let heard = drawn.passed_on().await;
    assert_eq!(heard.len(), 1, "{heard:?}");
    assert_eq!(
        (&heard[0]["data"], &heard[0]["line"]),
        (&json!(["mine"]), &json!("mine"))
    );
    assert!(heard[0]["at_ms"].is_i64());
    let observed = drawn.mini.all(|frame| frame["type"] == "observe");
    assert_eq!(observed, [Value::Null; 0]);

    drawn.bench.fake.talk(false, true);
    tokio::time::sleep(Duration::from_secs(3)).await;
    push(&drawn.bench, &drawn.widget_id, "archived").await;
    assert_eq!(drawn.refused().await, "archived");
    assert_eq!(drawn.passed_on().await.len(), 1);
}

/// Prevents: a widget that says it is running after its work was done, because the
/// last that was pushed came while nobody could say of its conversation.
#[tokio::test(flavor = "multi_thread")]
async fn what_was_pushed_last_waits_until_its_conversation_is_known() {
    let drawn = observed_by_the_app(DATA, json!({}), |_| {}).await;
    assert_eq!(drawn.answered().await, Value::Null);
    tokio::time::sleep(Duration::from_secs(3)).await;
    drawn.bench.fake.say(|said| said.talks = None);
    push(&drawn.bench, &drawn.widget_id, "one").await;
    // Each of them is told by itself.
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    push(&drawn.bench, &drawn.widget_id, "last").await;
    assert_eq!(drawn.passed_on().await, [Value::Null; 0]);
    drawn.bench.fake.talk(false, false);
    tokio::time::sleep(Duration::from_secs(3)).await;
    let heard = drawn.passed_on().await;
    assert_eq!((heard.len(), &heard[0]["line"]), (1, &json!("last")));
}

/// Prevents: what was pushed last, kept for somebody who isn't there any more, and
/// a question for each that waits in line behind it.
#[tokio::test(flavor = "multi_thread")]
async fn what_waits_for_its_conversation_goes_with_its_observer() {
    let drawn = observed_by_the_app(DATA, json!({}), |_| {}).await;
    assert_eq!(drawn.answered().await, Value::Null);
    tokio::time::sleep(Duration::from_secs(3)).await;
    drawn.bench.fake.say(|said| said.talks = None);
    for line in ["one", "two", "last"] {
        push(&drawn.bench, &drawn.widget_id, line).await;
        tokio::time::sleep(Duration::from_millis(1_200)).await;
    }
    drawn.ends();
    drawn.bench.fake.talk(false, false);
    let asked = drawn.bench.fake.say(|said| said.asked);
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(drawn.passed_on().await, [Value::Null; 0]);
    assert_eq!(drawn.bench.fake.say(|said| said.asked), asked);
}

/// Prevents: a line of events that is read to its end for nobody.
#[tokio::test(flavor = "multi_thread")]
async fn an_observer_that_ended_gets_nothing_of_what_still_waits() {
    let drawn = drawn(json!({})).await;
    (0..40).for_each(|n| drawn.happens(json!(n)));
    assert!(!drawn.passed_on().await.is_empty());
    drawn.ends();
    let heard = drawn.passed_on().await.len();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(drawn.passed_on().await.len(), heard);
    assert!(heard < 40, "it ended before the last of them");
}

/// On the Dashboard nobody has to have seen it: it is nothing that the page does.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_on_the_dashboard_hears_what_is_pushed_until_it_is_taken_off() {
    let keep = |bench: &Bench, id: &str| {
        bench.fake.keep("sale", id, &[], &[]);
        bench.fake.talk(false, true);
    };
    let drawn = observed_at(At::Dashboard, DATA, json!({}), keep).await;
    assert_eq!(drawn.answered().await, Value::Null);
    push(&drawn.bench, &drawn.widget_id, "one").await;
    assert_eq!(drawn.passed_on().await.len(), 1);
    drawn.bench.fake.take_off("sale");
    drawn.bench.worker.learn().await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    push(&drawn.bench, &drawn.widget_id, "two").await;
    assert_eq!(drawn.refused().await, "not_kept");
    assert_eq!(drawn.passed_on().await.len(), 1);
}

/// Nobody touches it, and no event comes for longer than a pass that isn't used is
/// known: by the morning it isn't, and the page hears what happens then.
#[tokio::test]
async fn a_quiet_night_ends_no_observer_of_the_dashboard() {
    let drawn = on_the_dashboard(&[TELLS], false).await;
    assert_eq!(drawn.answered().await, Value::Null);
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(12 * 60 * 60)).await;
    tokio::time::resume();
    // The passes that are too old go as the next widget is opened.
    let worker = &drawn.bench.worker;
    let other = worker.write(writing(&[])).await;
    let other = other.unwrap_or_else(|refusal| panic!("{refusal}"));
    let opened = worker.open(other.widget.id, At::Chat).await;
    opened.unwrap_or_else(|refusal| panic!("{refusal}"));
    let night = worker.behind(&drawn.pass).await.unwrap();
    assert_eq!(night.unwrap_err().code, "pass_gone");

    drawn.happens(json!("deployed"));
    assert_eq!(drawn.passed_on().await, [json!("deployed")]);
    assert_eq!(drawn.answered().await, Value::Null);
}

/// A new version has another pass, which the app gets as it opens it.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_version_refuses_nobody_on_the_dashboard() {
    let drawn = on_the_dashboard(&[TELLS], false).await;
    assert_eq!(drawn.answered().await, Value::Null);
    let again = Writing {
        widget_id: Some(drawn.widget_id.clone()),
        version: Some(1),
        ..observing(&[TELLS])
    };
    let written = drawn.bench.worker.write(again).await;
    written.unwrap_or_else(|refusal| panic!("{refusal}"));
    drawn.happens(json!("one"));
    assert_eq!(drawn.passed_on().await, [json!("one")]);
    assert_eq!(drawn.answered().await, Value::Null);
}

/// Written when it was still so.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_so_no_longer_is_not_observed() {
    let says_nothing = |bench: &Bench| bench.fake.say(|said| said.functions.clear());
    let drawn = observed_by_the_app("orders::on-new", json!({}), says_nothing).await;
    assert_eq!(drawn.answered().await, "not_allowed");
    let archived = |bench: &Bench| bench.fake.talk(false, true);
    let drawn = observed_by_the_app(TELLS, json!({}), archived).await;
    assert_eq!(drawn.answered().await, "archived");
    assert!(
        drawn
            .mini
            .all(|frame| frame["type"] == "observe")
            .is_empty()
    );
}

/// Nobody touches anything for an observer.
#[tokio::test(flavor = "multi_thread")]
async fn what_makes_more_of_an_event_function_is_not_observed() {
    for (args, code) in [
        (json!({ "album": "Lisbon" }), Value::Null),
        (
            json!({ "options": { "NO-CACHE": true } }),
            json!("not_allowed"),
        ),
    ] {
        let more = json!({ "args": args });
        let drawn = observed_by_the_app("orders::on-each", more, |_| {}).await;
        assert_eq!(drawn.answered().await, code);
    }
}

/// Without a touch and unasked, a route, a trigger on a table and a place in a
/// queue's group would be made as the widget is drawn.
#[tokio::test]
async fn what_does_something_as_it_is_observed_is_in_no_widget() {
    let bench = bench();
    for id in [
        "http::on-request",
        "database::on-row-changed",
        "queue::on-message",
        "cron::on-tick",
        "github::pr::on-event",
        "storage::on-object-created",
        "shell::exec",
        "shell::on-job-finished",
        "state::set",
        "photos::on-new",
        // Its worker says that it only reads, which is another thing.
        "orders::by-day",
    ] {
        let refused = bench.worker.write(observing(&[id])).await.err();
        let refused = refused.unwrap_or_else(|| panic!("{id} was written"));
        assert_eq!(refused.code, codes::BAD_REQUEST, "{id}");
        assert!(refused.message.contains(id), "{refused}");
    }
    // One whose own worker says that it only tells.
    let written = bench.worker.write(observing(&["orders::on-new"])).await;
    written.unwrap_or_else(|refusal| panic!("{refusal}"));
}

/// The whole worker on an engine of its own, over the folder of `bench`.
async fn booted(bench: &Bench) -> (Mini, Arc<IIIClient>, Widgets) {
    booted_on(Mini::start().await, bench)
}

fn booted_on(mini: Mini, bench: &Bench) -> (Mini, Arc<IIIClient>, Widgets) {
    let iii = Arc::new(register_worker(&mini.url, InitOptions::default()));
    let compiler = Compiler::new(env!("CARGO_BIN_EXE_cockpit").into());
    let widgets = boot::start(&iii, bench.folder().join("widgets"), compiler);
    let widgets = widgets.unwrap_or_else(|refusal| panic!("{refusal}"));
    (mini, iii, widgets)
}

/// What puts an end to a widget is heard of from the start, before anybody looks at one.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_listens_for_archived_and_deleted_conversations() {
    let bench = bench();
    let (mini, _iii, _widgets) = booted(&bench).await;
    for id in [
        "widgets-conversation-archived",
        "cockpit::widgets::on-conversation-deleted",
    ] {
        let observes = |frame: &Value| frame["type"] == "observe" && frame["id"] == id;
        mini.wait(id, observes).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_is_archived_with_the_one_it_was_started_from() {
    let put_away = json!({ "archived_at": 1, "parent_session_id": "above" });
    let talk = json!({ "meta": { "status": "idle", "metadata": put_away } });
    let (_mini, _iii, widgets) = booted_on(Mini::with_talk(talk).await, &bench());
    let worker = widgets.worker.clone();
    let talk = worker.others().talk(TALK).await.unwrap().unwrap();
    // The nearest one that is in the archive.
    assert_eq!(talk.archived.as_deref(), Some(TALK));
    assert_eq!(talk.above[0], "above");
}

/// What was deleted while the worker was off, it hears of from nobody. `null` is
/// what session-manager says of a conversation it doesn't have, and nothing else is.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_forgets_the_widgets_of_a_deleted_conversation() {
    for (talk, stays) in [
        (json!({}), true),
        (json!("busy"), true),
        (Value::Null, false),
    ] {
        let bench = bench();
        let written = bench.worker.write(writing(&[])).await;
        let id = written
            .unwrap_or_else(|refusal| panic!("{refusal}"))
            .widget
            .id;
        let (mini, _iii, widgets) = booted_on(Mini::with_talk(talk.clone()).await, &bench);
        let worker = widgets.worker.clone();
        let asked = |frame: &Value| frame["function_id"] == "session::get";
        mini.wait("the question", asked).await;
        let there = async || {
            let id = id.clone();
            worker.shelf(move |shelf| shelf.get(&id)).await.is_ok()
        };
        for _ in 0..if stays { 10 } else { 100 } {
            if !there().await {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(there().await, stays, "{talk}");
    }
}

/// It is an app that draws widgets, by its own word, or a worker. An agent would
/// learn the ids of the widgets of every conversation, and by saying `draws` keep
/// the others from hearing that nobody sees what they write.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_is_told_of_no_widget_and_is_no_app() {
    const CHANGES: &str = "cockpit::widgets::on-change";
    let bench = bench();
    let (mini, _iii, widgets) = booted(&bench).await;
    let worker = widgets.worker.clone();
    let is_it = |frame: &Value| frame["type"] == "registerfunction" && frame["id"] == CHANGES;
    mini.wait(CHANGES, is_it).await;
    for (revision, target, code) in [
        (2, "harness::observer::deliver", json!("not_allowed")),
        (3, "harness::outside::on-event", json!("not_allowed")),
        (4, "iii-app-7::on-widgets", Value::Null),
    ] {
        mini.say(
            json!({ "type": "observeradded", "function_id": CHANGES, "namespace": "default",
            "revision": revision, "observer": { "id": target, "args": { "draws": 99 }, "filters": {},
                "target": target, "capture": ["output"] } }),
        );
        let is_ack = |frame: &Value| frame["type"] == "observerack" && frame["id"] == target;
        let ack = mini.wait("an answer", is_ack).await;
        assert_eq!(ack["error"]["code"], code, "{target}");
        assert_eq!(worker.is_seen(10), code.is_null(), "{target}");
    }
}

/// Anybody may observe a function of their own with this one as the target.
#[tokio::test(flavor = "multi_thread")]
async fn only_session_manager_says_that_a_conversation_is_gone() {
    const HEARS: &str = "cockpit::widgets::on-conversation-deleted";
    let bench = bench();
    let written = bench.worker.write(writing(&[])).await;
    let id = written
        .unwrap_or_else(|refusal| panic!("{refusal}"))
        .widget
        .id;
    let (mini, _iii, widgets) = booted(&bench).await;
    let worker = widgets.worker.clone();
    let is_hears = |frame: &Value| frame["type"] == "registerfunction" && frame["id"] == HEARS;
    mini.wait(HEARS, is_hears).await;
    let there = || async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let id = id.clone();
        worker.shelf(move |shelf| shelf.get(&id)).await.is_ok()
    };
    let gone = json!({ "session_id": TALK });
    let from = |observer: &str, function_id: &str| {
        observed(observer, function_id, gone.clone(), Value::Null)
    };
    // Its own function, observed with this one as the target.
    mini.deliver(HEARS, "mine", from("mine", "orders::on-new"));
    // The same, with what iii would say of the right one.
    mini.deliver(HEARS, "mine", from(HEARS, "session::on-deleted"));
    mini.deliver(HEARS, HEARS, from(HEARS, "orders::on-new"));
    assert!(there().await);
    mini.deliver(HEARS, HEARS, from(HEARS, "session::on-deleted"));
    assert!(!there().await);
}
