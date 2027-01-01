//! The worker against an engine and State of its own: see `common/live.rs`.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use common::live::{Live, call, call_as_agent};
use iii_notifications::functions::{SETTINGS_QUESTIONS_FN, SETTINGS_SET_FN};
use iii_sdk::errors::Error;
use iii_sdk::{Capture, IIIClient, ObserverOptions, RegisterFunction, Source};
use serde_json::{Value, json};
use serial_test::serial;

/// A console: it says that it is there, and that it showed what it was asked
/// to show.
struct Console {
    iii: Arc<IIIClient>,
    device: &'static str,
    told: Arc<Mutex<Vec<Value>>>,
}

impl Console {
    async fn open(live: &Live, device: &'static str) -> Self {
        let iii = live.connect(&format!("browser:{device}")).await;
        let console = Self {
            iii,
            device,
            told: Arc::default(),
        };
        live.until("a console is let in", async || {
            console.present(0).await.is_ok()
        })
        .await;
        let (told, confirm) = (console.told.clone(), console.iii.clone());
        let target = format!("test::{device}");
        console.iii.register_function(
            &target,
            RegisterFunction::new_async(move |heard: Value| {
                let (told, confirm) = (told.clone(), confirm.clone());
                async move {
                    let event = heard["output"].clone();
                    told.lock().unwrap().push(event.clone());
                    if event["ring"] == device {
                        let it = &event["notification"];
                        let shown = json!({
                            "device_id": device, "id": it["id"], "revision": it["revision"],
                        });
                        call(&confirm, "notifications::shown", shown).await?;
                    }
                    Ok::<_, Error>(json!({}))
                }
            }),
        );
        let source = Source::function("notifications::on-changed").capture([Capture::Output]);
        let one = ObserverOptions::default().max_in_flight(1);
        let observer = console.iii.observe_with(source, &target, one);
        observer.ready().await.expect("the event is observed");
        // It lives as long as the connection.
        std::mem::forget(observer);
        console
    }

    async fn present(&self, used_ago: u32) -> Result<Value, Error> {
        let here = json!({ "device_id": self.device, "used_at_ms_ago": used_ago });
        call(&self.iii, "notifications::present", here).await
    }

    fn rings(&self) -> usize {
        let told = self.told.lock().unwrap();
        told.iter()
            .filter(|event| event["ring"] == self.device)
            .count()
    }

    fn heard(&self) -> usize {
        self.told.lock().unwrap().len()
    }
}

/// The chat `s-1`, as session-manager has it.
fn a_chat(iii: &IIIClient) {
    iii.register_function(
        "session::get",
        RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({ "meta": { "session_id": "s-1", "metadata": {} } }))
        }),
    );
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn one_of_two_consoles_rings_and_closing_it_there_closes_it_here() {
    let Some(live) = Live::start().await else {
        return;
    };
    let (mac, tablet) = (
        Console::open(&live, "mac").await,
        Console::open(&live, "tablet").await,
    );
    tablet.present(300_000).await.unwrap();
    mac.present(0).await.unwrap();
    a_chat(&mac.iii);

    let urgent = json!({ "title": "The build failed", "urgency": "urgent" });
    let sent = call_as_agent(&mac.iii, "notifications::send", urgent)
        .await
        .unwrap();
    assert_eq!(sent["state"], "told");
    live.until("both show it", async || {
        mac.heard() == 1 && tablet.heard() == 1
    })
    .await;
    assert_eq!((mac.rings(), tablet.rings()), (1, 0));

    let open = tablet.present(300_000).await.unwrap();
    let id = open["notifications"][0]["id"].clone();
    assert_eq!(open["notifications"][0]["by_agent"], true);
    call(&tablet.iii, "notifications::close", json!({ "id": id }))
        .await
        .unwrap();
    live.until("it goes from the other", async || mac.heard() == 2)
        .await;
    assert_eq!(mac.told.lock().unwrap()[1]["op"], "take-back");
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_worker_that_was_killed_neither_rings_again_nor_forgets() {
    let Some(mut live) = Live::start().await else {
        return;
    };
    let mac = Console::open(&live, "mac").await;
    let urgent = json!({ "id": "a", "title": "The disk is almost full", "urgency": "urgent" });
    call(&mac.iii, "notifications::send", urgent.clone())
        .await
        .unwrap();
    live.until("it rang", async || mac.rings() == 1).await;
    // That it was shown is on disk too.
    tokio::time::sleep(Duration::from_millis(300)).await;
    live.kill_worker();
    live.start_worker();
    live.until("it is there again", async || mac.present(0).await.is_ok())
        .await;
    let open = mac.present(0).await.unwrap();
    assert_eq!(open["notifications"][0]["title"], "The disk is almost full");
    call(&mac.iii, "notifications::send", urgent).await.unwrap();
    tokio::time::sleep(Duration::from_secs(11)).await;
    assert_eq!(mac.rings(), 1);
    // It hears the worker still: another one rings.
    let other = json!({ "title": "The backup failed" });
    call(&mac.iii, "notifications::send", other).await.unwrap();
    live.until("another one rings", async || mac.rings() == 2)
        .await;
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn who_carries_an_agents_mark_speaks_for_no_device() {
    let Some(live) = Live::start().await else {
        return;
    };
    let mac = Console::open(&live, "mac").await;
    a_chat(&mac.iii);
    for (function, payload) in [
        (
            "notifications::present",
            json!({ "device_id": "mac", "gone": true }),
        ),
        ("notifications::close", json!({ "id": "x" })),
        (
            "notifications::settings::set",
            json!({ "mode": "off", "all": true }),
        ),
        (
            "notifications::settings::questions",
            json!({ "session_id": "s-1", "at_ms": 1 }),
        ),
    ] {
        let refused = call_as_agent(&mac.iii, function, payload).await;
        let Err(Error::Remote { code, .. }) = refused else {
            panic!("{function}: {refused:?}");
        };
        assert_eq!(code, "NOTIFICATIONS_PERSON_ONLY", "{function}");
    }
    let off = json!({ "mode": "off", "except": [{ "topic": "build-red" }] });
    call_as_agent(&mac.iii, "notifications::chat::set", off)
        .await
        .unwrap();
    for (topic, state) in [("build-red", "told"), ("other", "off")] {
        let send = json!({ "title": "Hi", "topic": topic });
        let sent = call_as_agent(&mac.iii, "notifications::send", send)
            .await
            .unwrap();
        assert_eq!(sent["state"], state, "{topic}");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn the_same_chat_follows_the_notifications_setting_both_ways() {
    let Some(live) = Live::start().await else {
        return;
    };
    let mac = Console::open(&live, "mac").await;
    a_chat(&mac.iii);
    let off = json!({ "mode": "off" });
    call_as_agent(&mac.iii, "notifications::chat::set", off)
        .await
        .unwrap();

    let questions = async |how: &str| {
        let get = json!({ "session_id": "s-1", "topic": "needs-you" });
        let answer = call(&mac.iii, "notifications::settings::get", get).await;
        let answer = answer.unwrap_or_default();
        answer["questions"] == how && answer["holds"]["how"] == how
    };
    live.until("quiet by default", async || questions("quiet").await)
        .await;
    for (on, how) in [(true, "loud"), (false, "quiet")] {
        let set = json!({ "id": "test-notifications", "value": { "questions_stay_loud": on } });
        call(&mac.iii, "configuration::set", set).await.unwrap();
        live.until(how, async || questions(how).await).await;
    }
}

/// The timer, without a call that would wake it.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_device_that_is_gone_is_passed_over_by_itself() {
    let Some(live) = Live::start().await else {
        return;
    };
    let tablet = Console::open(&live, "tablet").await;
    tablet.present(300_000).await.unwrap();
    // It says that it is there and hears nothing.
    let here = json!({ "device_id": "gone", "used_at_ms_ago": 0 });
    call(&tablet.iii, "notifications::present", here)
        .await
        .unwrap();
    let send = json!({ "title": "The build failed" });
    call(&tablet.iii, "notifications::send", send)
        .await
        .unwrap();
    live.until("it is told", async || tablet.heard() == 1).await;
    assert_eq!(tablet.rings(), 0);
    live.until("the next one rings", async || tablet.rings() == 1)
        .await;
}

/// Every trace the engine kept, with its spans, as text.
async fn traces(iii: &IIIClient) -> String {
    fn ids(value: &Value, into: &mut Vec<String>) {
        match value {
            Value::Object(object) => {
                into.extend(
                    object
                        .get("trace_id")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                );
                object.values().for_each(|value| ids(value, into));
            }
            Value::Array(values) => values.iter().for_each(|value| ids(value, into)),
            _ => {}
        }
    }
    let list = call(iii, "engine::traces::list", json!({}))
        .await
        .expect("the engine's traces");
    let (mut text, mut found) = (list.to_string(), Vec::new());
    ids(&list, &mut found);
    found.sort();
    found.dedup();
    for id in found {
        let spans = call(iii, "engine::traces::spans", json!({ "trace_id": id })).await;
        text.push_str(&spans.expect("the spans of a trace").to_string());
    }
    text
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_key_in_the_words_is_in_no_state_no_log_and_no_trace() {
    let Some(live) = Live::start().await else {
        return;
    };
    let mac = Console::open(&live, "mac").await;
    a_chat(&mac.iii);
    let key = concat!("gh", "p_abcdefghijklmnopqrstuvwxyz0123456789");
    let send = json!({ "title": format!("Deployed with {key}"), "text": key, "event": key });
    call_as_agent(&mac.iii, "notifications::send", send)
        .await
        .unwrap();
    live.until("it is told", async || mac.heard() == 1).await;
    // An empty text would prove nothing.
    live.until("its trace is kept", async || {
        traces(&mac.iii).await.contains("notifications::send")
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1_500)).await;

    assert!(!json!(*mac.told.lock().unwrap()).to_string().contains(key));
    assert!(!traces(&mac.iii).await.contains(key), "it is in a trace");
    let written = live.everything_written();
    let holds = |bytes: &[u8], words: &str| {
        bytes
            .windows(words.len())
            .any(|window| window == words.as_bytes())
    };
    assert!(
        written
            .iter()
            .any(|(_, bytes)| holds(bytes, "Deployed with (hidden)"))
    );
    for (path, bytes) in &written {
        assert!(!holds(bytes, key), "it is in {}", path.display());
    }
}

/// The proof crosses the engine. The token stays in its file.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn the_consoles_token_is_in_no_state_no_log_and_no_trace() {
    let Some(live) = Live::start().await else {
        return;
    };
    let mac = Console::open(&live, "mac").await;
    a_chat(&mac.iii);
    let is_file = |path: &std::path::Path| path.ends_with("notifications/console.token");
    let written = live.everything_written();
    let token = written.into_iter().find(|(path, _)| is_file(path));
    let token = String::from_utf8(token.expect("the worker made one").1).unwrap();
    assert_eq!(token.len(), 64);
    let guess = "0123456789abcdef".repeat(4);
    let mut answers = String::new();
    for (key, how) in [(&guess, "loud"), (&token, "silent")] {
        let signed = |id: &str, mut payload: Value| {
            iii_console_token::sign(
                &mut payload,
                Some(key.as_str()),
                id,
                SystemTime::now(),
                uuid::Uuid::new_v4(),
            );
            payload
        };
        let off = json!({ "session_id": "s-1", "mode": "off", "questions": true });
        let off = signed(SETTINGS_SET_FN, off);
        let answer = call(&mac.iii, SETTINGS_SET_FN, off).await.unwrap();
        assert_eq!(answer["chat"]["set_by"]["console"], how == "silent");
        answers += &answer.to_string();
        let get = json!({ "session_id": "s-1", "topic": "needs-you" });
        let answer = call(&mac.iii, "notifications::settings::get", get).await;
        let answer = answer.unwrap();
        assert_eq!(answer["holds"]["how"], how, "{answer}");
        answers += &answer.to_string();
        let yes = json!({ "session_id": "", "at_ms": 1 });
        let yes = signed(SETTINGS_QUESTIONS_FN, yes);
        let refused = call(&mac.iii, SETTINGS_QUESTIONS_FN, yes).await;
        answers += &format!("{:?}", refused.unwrap_err());
    }
    live.until("its trace is kept", async || {
        traces(&mac.iii)
            .await
            .contains("notifications::settings::questions")
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let traces = traces(&mac.iii).await;
    let written = live.everything_written();
    let parts: std::collections::HashSet<_> = token
        .as_bytes()
        .windows(16)
        .chain(guess.as_bytes().windows(16))
        .collect();
    let holds_part = |bytes: &[u8]| bytes.windows(16).any(|part| parts.contains(part));
    assert!(!holds_part(answers.as_bytes()), "it is in an answer");
    assert!(!holds_part(traces.as_bytes()), "it is in a trace");
    for (path, bytes) in written.iter().filter(|(path, _)| !is_file(path)) {
        assert!(!holds_part(bytes), "it is in {}", path.display());
    }
}

/// A way of another worker, as the engine's catalogue has it.
async fn a_way(live: &Live, worker: &str) -> (Arc<IIIClient>, Arc<Mutex<Vec<Value>>>) {
    let iii = live.connect(worker).await;
    let told = Arc::new(Mutex::new(Vec::new()));
    let hears = told.clone();
    iii.register_function(
        "my-phone::tell",
        RegisterFunction::new(move |call: Value| {
            hears.lock().unwrap().push(call);
            Ok::<_, Error>(json!({ "result": "sent" }))
        })
        .metadata(json!({ "notification_way": { "name": "My phone" }, "internal": true }))
        .observable(false),
    );
    (iii, told)
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_way_is_found_says_hello_and_belongs_to_one_worker() {
    let Some(live) = Live::start().await else {
        return;
    };
    let mac = Console::open(&live, "mac").await;
    a_chat(&mac.iii);
    let (phone, told) = a_way(&live, "phone").await;
    let list = async || {
        let list = call(&mac.iii, "notifications::ways::list", json!({})).await;
        list.unwrap_or_default()
    };
    live.until("it is offered", async || {
        list().await["offered"][0]["worker"] == "phone"
    })
    .await;
    let on = json!({ "on": true, "function_id": "my-phone::tell" });
    let refused = call_as_agent(&mac.iii, "notifications::ways::set", on.clone()).await;
    assert!(
        matches!(refused, Err(Error::Remote { code, .. }) if code == "NOTIFICATIONS_PERSON_ONLY")
    );
    let answer = call(&mac.iii, "notifications::ways::set", on)
        .await
        .unwrap();
    assert_eq!(answer["sent"], "sent", "{answer}");
    let tested = call(&mac.iii, "notifications::ways::test", json!({})).await;
    assert_eq!(tested.unwrap()["sent"], "sent");
    let kinds: Vec<Value> = told
        .lock()
        .unwrap()
        .iter()
        .map(|it| it["kind"].clone())
        .collect();
    assert_eq!(kinds, ["hello", "test"]);

    // Its worker is gone, and another one answers under the same function.
    phone.shutdown();
    drop(phone);
    live.until("it is gone", async || list().await["offered"] == json!([]))
        .await;
    let (_other, told) = a_way(&live, "somebody").await;
    live.until("another one offers it", async || {
        list().await["offered"][0]["worker"] == "somebody"
    })
    .await;
    let tested = call(&mac.iii, "notifications::ways::test", json!({})).await;
    assert_eq!(tested.unwrap()["sent"], "refused");
    assert!(list().await.get("on").is_none(), "it is off");
    assert_eq!(*told.lock().unwrap(), Vec::<Value>::new());
}
