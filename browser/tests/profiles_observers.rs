//! Of what happens in a browser profile that is closed to agents, only the
//! handlers of the person's own screens are told; in an open one every observer
//! is. Over a real engine: returns early without an `iii`, as the other engine
//! tests do (`support/required.rs`); without a Chromium it fails.
#![cfg(unix)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use browser::events::{self, Emitter, EventKind, FrameEventPayload};
use browser::functions;
use iii_sdk::{RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

#[path = "support/private_home.rs"]
mod private_home;
#[path = "support/profile_engine.rs"]
mod profile_engine;
#[path = "support/profile_world.rs"]
mod profile_world;
#[path = "support/required.rs"]
mod required;

use profile_engine::World;
use profile_world::serve_site;

/// The console's page, the iii app on Android and on Apple, and the one for the
/// computer.
const SCREENS: [&str; 4] = [
    "iii::browser-ui::seen::r1::console-3f0e8a52-7c1b-4e0e-9a53-0c5b8f3f7a11",
    "iii::browser-ui::on-navigated::android-3::console-android-4f2a9c1e7b30-0a1b2c3d",
    "iii::browser-ui::on-navigated::apple-12::console-apple-4F2A9C1E7B30-0a1b2c3d",
    "iii-desktop::on-event::0a1b2c3d4e5f",
];
/// Somebody's own, and names that only look like a screen's.
const OTHERS: [&str; 5] = [
    "observertest::seen",
    "iii::x",
    "iii::a::console-",
    "x::iii::a::console-12345678",
    AN_AGENTS,
];
/// Where an agent's observers deliver, and what takes none of them.
const AN_AGENTS: &str = "harness::observer::deliver";
const NOT_FOR_AGENTS: [&str; 2] = [events::ON_FRAME_EVENT_FN, events::ON_FIELD_EVENT_FN];
const BY_SESSION: [&str; 3] = [
    events::ON_FRAME_EVENT_FN,
    events::ON_FIELD_EVENT_FN,
    events::ON_ASK_EVENT_FN,
];
const FUNCTIONS: [&str; 5] = [
    events::ON_NAVIGATED_FN,
    events::ON_FRAME_EVENT_FN,
    events::ON_FIELD_EVENT_FN,
    events::ON_ASK_EVENT_FN,
    functions::NAVIGATE_ID,
];

fn may_hear(who: &str, function: &str) -> bool {
    who != AN_AGENTS || !NOT_FOR_AGENTS.contains(&function)
}

/// What each target was told, in the order it came.
type Told = Arc<Mutex<Vec<(&'static str, Value)>>>;

/// How often `who` was told of a call of `function` for the tab.
fn times(told: &[(&'static str, Value)], who: &str, function: &str, tab: &Value) -> usize {
    told.iter()
        .filter(|(target, observed)| {
            *target == who
                && observed["function_id"] == function
                && observed["input"]["session_id"] == *tab
        })
        .count()
}

/// Go somewhere in the tab, scroll there, and show one frame of it.
async fn use_tab(world: &World, tab: &Value, url: &str) {
    for (function, payload) in [
        (
            functions::NAVIGATE_ID,
            json!({ "session_id": tab, "url": url }),
        ),
        (
            functions::ACT_ID,
            json!({ "session_id": tab, "action": "scroll", "delta_y": 1 }),
        ),
    ] {
        let answer = world.ask(false, function, payload).await;
        answer.unwrap_or_else(|error| panic!("{function}: {error}"));
    }
    let id = tab.as_str().expect("an id");
    let frame = FrameEventPayload {
        session_id: id.to_string(),
        frame: String::new(),
        width: 1,
        height: 1,
        frame_seq: 1,
        timestamp: 0,
    };
    let emitter = Emitter::for_iii(world.worker.clone());
    emitter.emit(EventKind::FrameEvent, id, &frame).await;
    let field = json!({"session_id": id, "rev": 1, "field": null, "ack": {}});
    emitter.emit(EventKind::FieldEvent, id, &field).await;
    let questions = json!({"session_id": id, "asks": []});
    emitter.emit(EventKind::AskEvent, id, &questions).await;
}

/// Use both tabs, "Private" first, and return what everybody was told of it.
async fn told_of(
    world: &World,
    told: &Told,
    (private, open): (&Value, &Value),
    url: &str,
) -> Vec<(&'static str, Value)> {
    use_tab(world, private, url).await;
    use_tab(world, open, url).await;
    let everybody = || SCREENS.into_iter().chain(OTHERS);
    // The open one's come last. A frame is for the observer of every tab, and for
    // that of this one.
    let missing = || {
        let told = told.lock().unwrap();
        everybody()
            .flat_map(|who| FUNCTIONS.map(|function| (who, function)))
            .filter(|(who, function)| may_hear(who, function))
            .filter(|(who, function)| {
                let wanted = 1 + usize::from(BY_SESSION.contains(function));
                times(&told, who, function, open) < wanted
            })
            .collect::<Vec<_>>()
    };
    let _ = timeout(Duration::from_secs(30), async {
        while !missing().is_empty() {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    let missing = missing();
    assert!(missing.is_empty(), "not told of the open one: {missing:?}");
    // Nor does anything come a moment later.
    sleep(Duration::from_secs(1)).await;
    std::mem::take(&mut *told.lock().unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_closed_profile_is_told_of_to_the_persons_screens_alone() {
    if !private_home::in_child() {
        return;
    }
    let Some(world) = World::start().await else {
        eprintln!("skipping: `iii` not available");
        return;
    };
    let url = format!("{}/check", serve_site());
    let private = json!({ "name": "Private", "agents": false });
    let made = world.ask(false, "browser::profiles::create", private).await;
    made.expect("make a profile");
    let mut tabs = Vec::new();
    for profile in [json!("Private"), Value::Null] {
        let start = json!({ "url": url, "profile": profile });
        let tab = world.ask(false, "browser::sessions::start", start).await;
        tabs.push(tab.expect("open a tab")["session_id"].clone());
    }
    let (private, open) = (&tabs[0], &tabs[1]);

    let somebody = world.join("somebody");
    let told = Told::default();
    let mut observers = Vec::new();
    for target in SCREENS.into_iter().chain(OTHERS) {
        let heard = told.clone();
        somebody.register_function(
            target,
            RegisterFunction::new(move |observed: Value| {
                heard.lock().unwrap().push((target, observed));
                Ok::<_, iii_sdk::errors::Error>(json!({ "ok": true }))
            }),
        );
        let one_tab = |tab: &Value| {
            BY_SESSION.map(|id| (id, Source::function(id).args(json!({ "session_id": tab }))))
        };
        let sources = FUNCTIONS
            .map(|id| (id, Source::function(id)))
            .into_iter()
            .chain(one_tab(private))
            .chain(one_tab(open));
        for (function, source) in sources {
            let observer = somebody.observe(source, target);
            let ready = timeout(Duration::from_secs(30), observer.ready())
                .await
                .expect("the observer in time");
            if !may_hear(target, function) {
                let refused = ready.expect_err(function).to_string();
                assert!(refused.contains("NOT_FOR_AGENTS"), "{function}: {refused}");
                continue;
            }
            ready.unwrap_or_else(|error| panic!("{target}: {error}"));
            observers.push(observer);
        }
    }

    // What the profile is when it happens counts, for observers that were there.
    for closed in [true, false, true] {
        let set = json!({ "profile": "Private", "agents": !closed });
        let set = world.ask(false, "browser::profiles::set-agents", set).await;
        set.expect("a person says who may use it");
        let told = told_of(&world, &told, (private, open), &url).await;
        for function in FUNCTIONS {
            let keyed = BY_SESSION.contains(&function);
            for who in SCREENS {
                let heard = times(&told, who, function, private);
                assert!(heard > usize::from(keyed), "{who}, {function}: {heard}");
            }
            for who in OTHERS {
                let heard = times(&told, who, function, private);
                if closed || !may_hear(who, function) {
                    assert_eq!(heard, 0, "{who}, {function}");
                } else {
                    assert!(heard > usize::from(keyed), "{who}, {function}: {heard}");
                }
            }
        }
    }

    for observer in observers {
        let _ = observer.dispose().await;
    }
    somebody.shutdown_async().await;
    world.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_all_tab_observer_cannot_hold_a_closed_profiles_question() {
    if !private_home::in_child() {
        return;
    }
    let Some(world) = World::start().await else {
        return;
    };
    let site = serve_site();
    let start = json!({"url": format!("{site}/check")});
    let tab = world
        .ask(false, functions::SESSIONS_START_ID, start)
        .await
        .unwrap();
    let id = tab["session_id"].as_str().unwrap();
    let observer = OTHERS[0];
    world.caller.register_function(
        observer,
        RegisterFunction::new(|_: Value| Ok::<_, iii_sdk::errors::Error>(json!(null))),
    );
    let all = world
        .caller
        .observe(Source::function(events::ON_ASK_EVENT_FN), observer);
    timeout(Duration::from_secs(30), all.ready())
        .await
        .unwrap()
        .unwrap();
    let emitter = Emitter::for_iii(world.worker.clone());
    assert!(emitter.is_observed(EventKind::AskEvent, id));
    let read = json!({"session_id": id});
    world
        .ask(true, functions::ASK_GET_ID, read.clone())
        .await
        .unwrap();
    let script = "setTimeout(() => document.title = confirm('Stay?') ? 'yes' : 'no', 1); 0";
    let run = json!({ "session_id": id, "expression": script });
    world.ask(false, functions::EVALUATE_ID, run).await.unwrap();
    let question = timeout(Duration::from_secs(10), async {
        loop {
            let pending = world
                .ask(true, functions::ASK_GET_ID, read.clone())
                .await
                .unwrap();
            if let Some(ask) = pending["asks"].get(0) {
                break ask["id"].clone();
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the agent sees the question before the change");
    let close = json!({ "profile": "default", "agents": false });
    world
        .ask(false, "browser::profiles::set-agents", close)
        .await
        .unwrap();
    assert!(!emitter.is_observed(EventKind::AskEvent, id));
    let late = json!({"session_id":id,"ask_id":question,"secret_answer":{"ok":true}});
    let refused = world
        .ask(true, functions::ASK_ANSWER_ID, late)
        .await
        .unwrap_err();
    assert!(refused.contains("agents may not use"), "{refused}");
    let title = json!({"session_id":id, "expression":"document.title"});
    let evaluate = world.ask(false, functions::EVALUATE_ID, title);
    let result = timeout(Duration::from_secs(8), evaluate)
        .await
        .expect("nobody eligible watches")
        .unwrap();
    assert_eq!(result["value"], "no");
    all.dispose().await.unwrap();
    world.end().await;
}
