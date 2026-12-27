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
    "harness::observer::deliver",
];
/// Two of the events, and two of the functions themselves.
const FUNCTIONS: [&str; 4] = [
    events::ON_NAVIGATED_FN,
    events::ON_FRAME_EVENT_FN,
    functions::NAVIGATE_ID,
    functions::ACT_ID,
];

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
    Emitter::for_iii(world.worker.clone())
        .emit(EventKind::FrameEvent, id, &frame)
        .await;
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
            .filter(|(who, function)| {
                let wanted = 1 + usize::from(*function == events::ON_FRAME_EVENT_FN);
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
            Source::function(events::ON_FRAME_EVENT_FN).args(json!({ "session_id": tab }))
        };
        let sources = FUNCTIONS
            .map(Source::function)
            .into_iter()
            .chain([one_tab(private), one_tab(open)]);
        for source in sources {
            let observer = somebody.observe(source, target);
            timeout(Duration::from_secs(30), observer.ready())
                .await
                .expect("the observer in time")
                .unwrap_or_else(|error| panic!("{target}: {error}"));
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
            let frames = function == events::ON_FRAME_EVENT_FN;
            for who in SCREENS {
                let heard = times(&told, who, function, private);
                assert!(heard > usize::from(frames), "{who}, {function}: {heard}");
            }
            for who in OTHERS {
                let heard = times(&told, who, function, private);
                if closed {
                    assert_eq!(heard, 0, "{who}, {function}");
                } else {
                    assert!(heard > usize::from(frames), "{who}, {function}: {heard}");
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
