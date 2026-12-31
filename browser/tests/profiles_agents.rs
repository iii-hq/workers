//! A browser profile that is closed to agents, over a real engine: the same
//! calls made as a person and as an agent, and what the observers of each are
//! told. Returns early without an `iii` engine, as the other engine tests do
//! (`support/required.rs`); without a Chromium it fails.
#![cfg(unix)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use browser::{events, functions};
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

use profile_engine::{World, ask};
use profile_world::serve_site;

/// Where an agent's observers deliver.
const AN_AGENTS: &str = "harness::observer::deliver";
/// A handler of the console's page.
const A_PAGES: &str = "iii::browser-ui::seen::r1::console-0a1b2c3d";

/// The same calls a person and an agent make, over a real engine.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_profile_closed_to_agents_refuses_them() {
    if !private_home::in_child() {
        return;
    }
    let Some(world) = World::start().await else {
        eprintln!("skipping: `iii` not available");
        return;
    };
    let site = serve_site();
    let caller = &world.caller;
    let ask = |agent, function_id, payload| world.ask(agent, function_id, payload);

    // What an agent's observer would be delivered, and the console's page.
    let seen: Arc<Mutex<Vec<(&str, Value)>>> = Arc::default();
    for target in [AN_AGENTS, A_PAGES] {
        let seen = seen.clone();
        caller.register_function(
            target,
            RegisterFunction::new(move |event: Value| {
                seen.lock().unwrap().push((target, event));
                Ok::<_, iii_sdk::errors::Error>(json!({ "ok": true }))
            }),
        );
    }
    let mut observers = Vec::new();
    for source in [
        events::ON_NAVIGATED_FN,
        events::ON_SESSION_UPDATED_FN,
        events::ON_RECORDING_CHANGED_FN,
        functions::SESSIONS_LIST_ID,
        functions::recording::RECORDING_LIST_ID,
    ] {
        for target in [AN_AGENTS, A_PAGES] {
            let observer = caller.observe(Source::function(source), target);
            timeout(Duration::from_secs(30), observer.ready())
                .await
                .expect("the observer in time")
                .expect("the observer is accepted");
            observers.push(observer);
        }
    }

    let made = ask(
        false,
        "browser::profiles::create",
        json!({ "name": "Private", "agents": false }),
    )
    .await
    .expect("a person makes a profile");
    let private = &made["profile"]["id"];
    let url = format!("{site}/check");
    let tab = ask(
        false,
        "browser::sessions::start",
        json!({ "url": url, "profile": private }),
    )
    .await
    .expect("a person opens a tab in it");
    assert_eq!(tab["profile"]["name"], "Private", "{tab}");
    let id = &tab["session_id"];

    let listed = ask(false, "browser::sessions::list", json!({}))
        .await
        .unwrap();
    assert_eq!(listed["sessions"][0]["profile"]["name"], "Private");
    let listed = ask(true, "browser::sessions::list", json!({}))
        .await
        .unwrap();
    assert_eq!(listed["sessions"], json!([]));
    let profiles = ask(true, "browser::profiles::list", json!({}))
        .await
        .unwrap();
    assert!(!profiles.to_string().contains("Private"), "{profiles}");
    for (function, payload) in [
        ("browser::sessions::start", json!({ "profile": "Private" })),
        ("browser::sessions::start", json!({ "profile": private })),
        ("browser::sessions::stop", json!({ "session_id": id })),
        ("browser::navigate", json!({ "session_id": id, "url": url })),
        ("browser::snapshot", json!({ "session_id": id })),
        (
            "browser::evaluate",
            json!({ "session_id": id, "expression": "1" }),
        ),
        ("browser::history::list", json!({ "session_id": id })),
        ("browser::console::read", json!({ "session_id": id })),
        ("browser::cookies::list", json!({ "session_id": id })),
        ("browser::recording::stop", json!({ "session_id": id })),
        ("browser::profiles::create", json!({ "name": "Mine" })),
        (
            "browser::profiles::rename",
            json!({ "profile": "Private", "name": "Mine" }),
        ),
        (
            "browser::profiles::set-agents",
            json!({ "profile": "Private", "agents": true }),
        ),
        (
            "browser::profiles::remove",
            json!({ "profile": "Private", "confirm": true }),
        ),
        (
            "browser::clear-browser-data",
            json!({ "profile": "Private" }),
        ),
    ] {
        let answer = ask(true, function, payload).await;
        assert!(answer.is_err(), "{function} answered an agent: {answer:?}");
    }
    for (function, payload) in profile_engine::viewer_calls(id) {
        let refused = ask(true, function, payload).await.expect_err(function);
        assert!(
            refused.contains("agents may not use"),
            "{function}: {refused}"
        );
    }
    let read = json!({ "session_id": id, "expression": "document.title" });
    let read = ask(false, "browser::evaluate", read).await.unwrap();
    assert_eq!(read["value"], "nobody", "the tab is as it was");

    // The page's own errors are real, even though the agent sees neither
    // the rows, the detail nor the update that counts them.
    ask(
        false,
        "browser::evaluate",
        json!({
            "session_id": id, "expression": "console.error('private-page-error'); 1"
        }),
    )
    .await
    .unwrap();
    let row = timeout(Duration::from_secs(10), async {
        loop {
            let read = ask(false, "browser::wrong::read", json!({ "session_id": id }))
                .await
                .unwrap();
            if let Some(row) = read["entries"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row.to_string().contains("private-page-error"))
            {
                break row["id"].clone();
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the person's screen sees the error");
    let detail = json!({ "session_id": id, "id": row, "by": "person" });
    assert!(
        ask(true, "browser::wrong::detail", detail.clone())
            .await
            .is_err()
    );
    assert!(
        ask(true, "browser::wrong::read", detail.clone())
            .await
            .is_err()
    );
    assert!(ask(false, "browser::wrong::detail", detail).await.is_ok());
    timeout(Duration::from_secs(10), async {
        loop {
            if seen.lock().unwrap().iter().any(|(target, event)| {
                *target == A_PAGES
                    && event["input"]["session_id"] == *id
                    && event["input"]["wrong"].as_u64().is_some_and(|n| n > 0)
            }) {
                break;
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the screen heard the error count");

    // A recording outlives its tab and goes by an id of its own.
    let ffmpeg = required::required(which::which("ffmpeg").ok(), "`ffmpeg` on PATH");
    let mut filmed_tab = None;
    if ffmpeg.is_some() {
        let start = json!({ "url": url, "profile": private });
        let tab = ask(false, "browser::sessions::start", start).await.unwrap();
        let tab = &tab["session_id"];
        let film = json!({ "session_id": tab, "format": "webm", "by": "person" });
        let filmed = ask(false, "browser::recording::start", film)
            .await
            .expect("a person records the tab");
        assert_eq!(filmed["started_by"]["kind"], "person");
        let filmed = &filmed["recording_id"];
        // A direct call without `by` is described as a step. A screen can
        // read it, and the same recording is invisible to an agent.
        ask(
            false,
            "browser::evaluate",
            json!({ "session_id": tab, "expression": "1" }),
        )
        .await
        .unwrap();
        sleep(Duration::from_millis(300)).await;
        for its_tab_is_there in [true, false] {
            if !its_tab_is_there {
                let stop = json!({ "session_id": tab });
                ask(false, "browser::sessions::stop", stop).await.unwrap();
            }
            let got = ask(
                false,
                "browser::recording::get",
                json!({ "recording_id": filmed }),
            )
            .await
            .unwrap();
            assert_eq!(got["recording"]["started_by"]["kind"], "person");
            assert_eq!(got["moments"][0]["kind"], "script", "{got}");
            for function in [
                "browser::recording::get",
                "browser::recording::read",
                "browser::recording::keep",
                "browser::recording::delete",
            ] {
                let answer = ask(
                    true,
                    function,
                    json!({ "recording_id": filmed, "by": "person" }),
                )
                .await;
                let refused = format!("{:?}", answer.expect_err(function));
                assert!(refused.contains("no recording"), "{function}: {refused}");
            }
            for of_one_tab in [json!({}), json!({ "session_id": tab })] {
                let listed = ask(true, "browser::recording::list", of_one_tab.clone())
                    .await
                    .unwrap();
                assert_eq!(listed, json!({ "recordings": [], "total_bytes": 0 }));
                let listed = ask(false, "browser::recording::list", of_one_tab)
                    .await
                    .unwrap();
                assert_eq!(&listed["recordings"][0]["recording_id"], filmed);
            }
            let stop = json!({ "session_id": tab });
            let stopped = ask(true, "browser::recording::stop", stop).await;
            assert_ne!(stopped.unwrap_or_default()["ok"], true);
        }
        let stopped = ask(
            false,
            "browser::recording::stop",
            json!({ "session_id": tab }),
        )
        .await
        .expect("its end is still told to the person");
        assert_eq!(&stopped["recording"]["recording_id"], filmed, "{stopped}");
        assert_eq!(stopped["recording"]["started_by"]["kind"], "person");
        let deleted = json!({ "recording_id": filmed });
        ask(false, "browser::recording::delete", deleted)
            .await
            .expect("a person deletes it");
        filmed_tab = tab.as_str().map(|tab| format!("\"{tab}\""));
    }

    // An agent names no profile and gets the default one.
    let own = ask(true, "browser::sessions::start", json!({ "url": url }))
        .await
        .expect("an agent opens a tab");
    assert_eq!(own["profile"], Value::Null, "{own}");
    timeout(Duration::from_secs(10), async {
        let agents = |seen: &(&str, Value)| {
            seen.0 == AN_AGENTS
                && seen
                    .1
                    .to_string()
                    .contains(own["session_id"].as_str().unwrap())
        };
        while !seen.lock().unwrap().iter().any(agents) {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("an agent is told of its own tab");
    let private_tab = format!("\"{}\"", id.as_str().unwrap());
    let told = |who: &str, tab: &str| {
        let seen = seen.lock().unwrap();
        seen.iter()
            .any(|(target, event)| *target == who && event.to_string().contains(tab))
    };
    for tab in [Some(private_tab), filmed_tab].iter().flatten() {
        assert!(told(A_PAGES, tab), "the person's page hears of {tab}");
        assert!(!told(AN_AGENTS, tab), "an agent's observer hears of {tab}");
    }

    // What an agent may use it may also clear, and nothing else goes with it.
    let cleared = ask(true, "browser::clear-browser-data", json!({}))
        .await
        .expect("an agent clears the default profile");
    assert_eq!(cleared["closed_pages"], 1, "its own tab: {cleared}");
    ask(
        false,
        "browser::profiles::set-agents",
        closed_to_agents("default"),
    )
    .await
    .expect("a person closes the default profile");
    let refused = ask(true, "browser::clear-browser-data", json!({})).await;
    assert!(refused.is_err(), "{refused:?}");

    // Without confirm nothing happens yet, and the tabs are named.
    let remove = |confirm| json!({ "profile": "Private", "confirm": confirm });
    let asked = ask(false, "browser::profiles::remove", remove(false))
        .await
        .unwrap();
    assert_eq!(
        (&asked["removed"], &asked["tabs"][0]["session_id"]),
        (&json!(false), id)
    );
    let removed = ask(false, "browser::profiles::remove", remove(true))
        .await
        .unwrap();
    assert_eq!(removed["removed"], true);
    let profiles = ask(false, "browser::profiles::list", json!({}))
        .await
        .unwrap();
    assert_eq!(profiles["profiles"].as_array().unwrap().len(), 1);

    for observer in observers {
        let _ = observer.dispose().await;
    }
    world.end().await;
}

fn closed_to_agents(profile: &str) -> Value {
    json!({ "profile": profile, "agents": false })
}

/// A judge that would click. Which button is not asked: the page has one.
fn click(request: &Value) -> Value {
    let evaluation = &request["evaluations"][0];
    let probabilities: serde_json::Map<String, Value> =
        evaluation["questions"]["operation"]["criteria"]
            .as_object()
            .expect("choices")
            .keys()
            .map(|key| (key.clone(), json!(if key == "CLICK" { 1.0 } else { 0.0 })))
            .collect();
    let answers = json!({
        "operation": {
            "type": "choice", "choice": "CLICK", "probabilities": probabilities, "confidence": 0.9
        },
        "complete": { "type": "noul", "noul": 0.05 },
    });
    let id = evaluation["id"].as_str().expect("an id");
    json!({
        "status": "ok",
        "model": "scripted",
        "results": { id: { "answers": answers } },
        "stats": { "attempts": 1, "requests": 1, "questions": 2, "input_tokens": 0,
                   "output_tokens": 0, "elapsed_ms": 1, "usage_complete": false },
    })
}

/// A person closes the profile while the judge of an agent's run thinks: what it
/// chose is not done any more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_under_way_does_no_more_in_a_profile_closed_to_agents() {
    if !private_home::in_child() {
        return;
    }
    let Some(world) = World::start().await else {
        eprintln!("skipping: `iii` not available");
        return;
    };
    let somebody = world.join("somebody");
    let judge = somebody.clone();
    somebody.register_function(
        "judge::evaluate",
        RegisterFunction::new_async(move |request: Value| {
            let judge = judge.clone();
            async move {
                ask(
                    &judge,
                    false,
                    "browser::profiles::set-agents",
                    closed_to_agents("Work"),
                )
                .await
                .expect("a person closes the profile");
                Ok::<_, iii_sdk::errors::Error>(click(&request))
            }
        }),
    );
    world
        .ask(
            false,
            "browser::profiles::create",
            json!({ "name": "Work" }),
        )
        .await
        .expect("make a profile");
    let start = json!({ "url": format!("{}/check", serve_site()), "profile": "Work" });
    let tab = world
        .ask(false, "browser::sessions::start", start)
        .await
        .expect("open a tab");
    let evaluate = |expression: &str| {
        let payload = json!({ "session_id": tab["session_id"], "expression": expression });
        world.ask(false, "browser::evaluate", payload)
    };
    evaluate(
        "document.body.innerHTML = '<button onclick=\"document.title=1\">Go</button>'; \
         document.title = 'untouched'",
    )
    .await
    .expect("put a button on the page");

    let run = json!({ "session_id": tab["session_id"], "goal": "Press the button" });
    let answer = world.ask(true, "browser::run", run).await;
    let refused = answer.expect_err("the run went on");
    assert!(refused.contains("agents may not use"), "{refused}");
    let title = evaluate("document.title").await.expect("read the title");
    assert_eq!(title["value"], "untouched", "the button was pressed");
    somebody.shutdown_async().await;
    world.end().await;
}

/// The agent is due a message and its turn ends while the profile closes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_at_rest_hears_nothing_of_a_profile_closed_while_it_waited() {
    if !private_home::in_child() {
        return;
    }
    let Some(world) = World::start().await else {
        eprintln!("skipping: `iii` not available");
        return;
    };
    let checking = Arc::new(tokio::sync::Notify::new());
    let finish = Arc::new(tokio::sync::Notify::new());
    let (began, done) = (checking.clone(), finish.clone());
    world.caller.register_function(
        "harness::status",
        RegisterFunction::new_async(move |_: Value| {
            let (began, done) = (began.clone(), done.clone());
            async move {
                began.notify_one();
                done.notified().await;
                Ok::<_, iii_sdk::errors::Error>(json!({ "status": "completed" }))
            }
        }),
    );
    world.caller.register_function(
        "session::get",
        RegisterFunction::new(|_: Value| {
            Ok::<_, iii_sdk::errors::Error>(json!({ "meta": { "metadata": {} } }))
        }),
    );
    let (send, mut sent) = tokio::sync::mpsc::unbounded_channel();
    world.caller.register_function(
        "harness::send",
        RegisterFunction::new(move |message: Value| {
            let _ = send.send(message);
            Ok::<_, iii_sdk::errors::Error>(json!({ "accepted": true }))
        }),
    );
    let tab = world
        .ask(true, "browser::sessions::start", json!({}))
        .await
        .unwrap();
    let id = &tab["session_id"];
    let screen = json!({ "session_id": id, "by": "person", "viewer_id": "phone" });
    world
        .ask(false, "browser::sessions::take", screen.clone())
        .await
        .unwrap();
    let act = json!({ "session_id": id, "expression": "1" });
    let refused = world.ask(true, "browser::evaluate", act).await.unwrap();
    assert_eq!(refused["held"], true);
    world
        .ask(false, "browser::sessions::give_back", screen)
        .await
        .unwrap();
    timeout(Duration::from_secs(15), checking.notified())
        .await
        .expect("the worker checked whether the conversation rests");
    world
        .ask(
            false,
            "browser::profiles::set-agents",
            closed_to_agents("default"),
        )
        .await
        .unwrap();
    finish.notify_one();
    assert!(timeout(Duration::from_secs(4), sent.recv()).await.is_err());
    world.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_screens_hear_steps_after_a_profile_closes_to_agents() {
    if !private_home::in_child() {
        return;
    }
    let Some(world) = World::start().await else {
        eprintln!("skipping: `iii` not available");
        return;
    };
    let mut observers = Vec::new();
    let (send, mut heard) = tokio::sync::mpsc::unbounded_channel();
    for target in [AN_AGENTS, A_PAGES] {
        let send = send.clone();
        world.caller.register_function(
            target,
            RegisterFunction::new(move |event: Value| {
                let _ = send.send((target, event["output"]["step"].clone()));
                Ok::<_, iii_sdk::errors::Error>(json!(null))
            }),
        );
        let source = Source::function(events::ON_STEP_FN).capture([iii_sdk::Capture::Output]);
        let observer = world.caller.observe(source, target);
        timeout(Duration::from_secs(30), observer.ready())
            .await
            .unwrap()
            .unwrap();
        observers.push(observer);
    }

    let url = format!("{}/check", serve_site());
    let tab = world
        .ask(true, functions::SESSIONS_START_ID, json!({ "url": url }))
        .await
        .unwrap();
    let read = json!({ "session_id": tab["session_id"] });
    let before = world
        .ask(true, functions::STEPS_READ_ID, read.clone())
        .await
        .unwrap();
    let first = &before["steps"][0];
    assert_eq!(first["kind"], "navigate");
    timeout(Duration::from_secs(10), async {
        let mut waiting = vec![AN_AGENTS, A_PAGES];
        while !waiting.is_empty() {
            let (target, step) = heard.recv().await.unwrap();
            if step == *first {
                waiting.retain(|&other| other != target);
            }
        }
    })
    .await
    .expect("both observers heard the opening step");

    world
        .ask(
            false,
            "browser::profiles::set-agents",
            closed_to_agents("default"),
        )
        .await
        .unwrap();
    assert!(
        world
            .ask(true, functions::STEPS_READ_ID, read.clone())
            .await
            .is_err()
    );
    assert_eq!(
        world
            .ask(false, functions::STEPS_READ_ID, read.clone())
            .await
            .unwrap(),
        before
    );
    let rows = world
        .ask(true, functions::SESSIONS_LIST_ID, json!({}))
        .await
        .unwrap();
    assert_eq!(rows["sessions"], json!([]));

    // A direct caller can use the profile. Without by, the worker describes the act.
    let script = json!({ "session_id": tab["session_id"], "expression": "1" });
    world.ask(false, "browser::evaluate", script).await.unwrap();
    let after = world
        .ask(false, functions::STEPS_READ_ID, read)
        .await
        .unwrap();
    let last = &after["steps"][0];
    assert_eq!(last["kind"], "script");
    timeout(Duration::from_secs(10), async {
        loop {
            let (target, step) = heard.recv().await.unwrap();
            if step["id"] == last["id"] {
                assert_eq!(target, A_PAGES);
                if step == *last {
                    break;
                }
            }
        }
    })
    .await
    .expect("the screen heard the completed step");
    let leaked = async {
        while let Some((target, step)) = heard.recv().await {
            if target == AN_AGENTS && step["id"] == last["id"] {
                return;
            }
        }
    };
    assert!(timeout(Duration::from_millis(500), leaked).await.is_err());
    for observer in observers {
        let _ = observer.dispose().await;
    }
    world.end().await;
}
