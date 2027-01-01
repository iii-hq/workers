//! What a call comes to, from what is asked to what the consoles are told,
//! with an engine, a state worker and chats that are made up.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use iii_notifications::bus::{Answer, Bus, Event, Outgoing};
use iii_notifications::caller::Caller;
use iii_notifications::configuration::Config;
use iii_notifications::console::Console;
use iii_notifications::functions::{
    Notifications, SETTINGS_QUESTIONS_FN, SETTINGS_SET_FN, SendRequest, Told,
};
use iii_sdk::errors::Error;
use serde_json::{Value, json};

#[derive(Default)]
struct Made {
    state: Mutex<BTreeMap<String, Value>>,
    claimed: Mutex<bool>,
    chats: BTreeMap<String, Value>,
    told: Mutex<Vec<Value>>,
    /// Answers of the next writes that are lost, though they are done.
    lost: AtomicUsize,
    /// Also lose the next read of the open notifications.
    lost_read: AtomicBool,
    /// session-manager does not answer.
    deaf: AtomicBool,
    /// The catalogue of the engine.
    functions: Mutex<Vec<Value>>,
    /// What a way was called with, and what it answers; `None`: nothing.
    way: Mutex<Vec<Value>>,
    says: Mutex<Option<&'static str>>,
}

fn missing() -> Error {
    Error::Remote {
        code: "function_not_found".into(),
        message: "no such function".into(),
        stacktrace: None,
    }
}

impl Made {
    fn answer(&self, call: &Outgoing) -> Result<Value, Error> {
        let of = &call.payload;
        let key = of["key"].as_str().unwrap_or_default().to_string();
        match call.function_id.as_str() {
            "state::claim-namespace" => {
                *self.claimed.lock().unwrap() = true;
                Ok(json!({ "claimed": true }))
            }
            id if id.starts_with("notifications::state::") && !*self.claimed.lock().unwrap() => {
                Err(missing())
            }
            "notifications::state::get" => {
                if key == "open" && self.lost_read.swap(false, Ordering::SeqCst) {
                    return Err(Error::Timeout);
                }
                let state = self.state.lock().unwrap();
                Ok(state.get(&key).cloned().unwrap_or_default())
            }
            "notifications::state::compare-and-set" => {
                let mut state = self.state.lock().unwrap();
                let current = state.get(&key).cloned().unwrap_or_default();
                let swapped = current == of["expected"];
                if swapped {
                    state.insert(key, of["value"].clone());
                }
                let lose = |lost: usize| lost.checked_sub(1);
                let (set, get) = (Ordering::SeqCst, Ordering::SeqCst);
                if self.lost.fetch_update(set, get, lose).is_ok() {
                    return Err(Error::Timeout);
                }
                Ok(json!({ "swapped": swapped, "current": current, "durable": true }))
            }
            "session::get" if self.deaf.load(Ordering::SeqCst) => Err(Error::Timeout),
            "session::get" => {
                let id = of["session_id"].as_str().unwrap_or_default();
                let meta = self.chats.get(id).cloned();
                Ok(json!({ "meta": meta.ok_or_else(missing)? }))
            }
            "engine::functions::list" => {
                Ok(json!({ "functions": *self.functions.lock().unwrap() }))
            }
            "engine::functions::info" => {
                let functions = self.functions.lock().unwrap();
                let its = |it: &&Value| {
                    it["function_id"] == of["function_id"] && it["namespace"] == of["namespace"]
                };
                functions.iter().find(its).cloned().ok_or_else(missing)
            }
            id if id.ends_with("::tell") => {
                assert_eq!(call.namespace.as_deref(), Some("default"));
                self.way.lock().unwrap().push(of.clone());
                let says = *self.says.lock().unwrap();
                says.map(|says| json!({ "result": says }))
                    .ok_or(Error::Timeout)
            }
            _ => Err(missing()),
        }
    }

    fn told(&self) -> Vec<Value> {
        std::mem::take(&mut self.told.lock().unwrap())
    }
}

impl Bus for Made {
    fn call(&self, call: Outgoing) -> Answer<'_, Result<Value, Error>> {
        Box::pin(async move { self.answer(&call) })
    }

    fn emit(&self, event: Event) {
        self.told.lock().unwrap().push(event.event);
    }
}

struct World {
    made: Arc<Made>,
    all: Arc<Notifications>,
}

impl World {
    fn new() -> Self {
        let chat = |harness: Option<&str>, metadata: Value| json!({ "harness": harness, "metadata": metadata });
        let chats = [
            ("main", chat(None, json!({ "project_id": "p" }))),
            ("child", chat(None, json!({ "parent_session_id": "main" }))),
            ("side", chat(None, json!({ "side_chat_of": "main" }))),
            ("claude", chat(Some("claude-code"), json!({}))),
            ("before", chat(None, json!({ "agent": "claude-code" }))),
        ];
        let made = Arc::new(Made {
            chats: chats.map(|(id, chat)| (id.to_string(), chat)).into(),
            ..Made::default()
        });
        let all = Notifications::new(made.clone(), "default".into(), console(), false);
        all.apply_config(Config::default());
        Self { made, all }
    }

    async fn send(&self, caller: &Caller, request: Value) -> Told {
        let request: SendRequest = serde_json::from_value(request).unwrap();
        self.all.send(caller.clone(), request).await.unwrap().state
    }

    async fn here(&self) {
        let here = json!({ "device_id": "mac", "used_at_ms_ago": 0 });
        let program = Caller::Program("browser:1".into());
        let here = serde_json::from_value(here).unwrap();
        self.all.present(program, here).await.unwrap();
    }

    async fn chat_set(&self, chat: &str, entry: Value) -> Result<(), &'static str> {
        let entry = serde_json::from_value(entry).unwrap();
        let set = self.all.chat_set(agent(chat), entry).await;
        set.map(|_| ()).map_err(|refusal| refusal.code)
    }
}

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn console() -> Console {
    Console::new(|| Some(TOKEN.to_string()))
}

fn signed(token: &str, function_id: &str, mut payload: Value) -> Value {
    iii_console_token::sign(
        &mut payload,
        Some(token),
        function_id,
        SystemTime::now(),
        uuid::Uuid::new_v4(),
    );
    payload
}

fn agent(chat: &str) -> Caller {
    Caller::Agent(Some(chat.into()))
}

/// What an observer that a chat's agent made calls as: iii marks it like any
/// call of that chat.
fn rule() -> Caller {
    agent("main")
}

fn program() -> Caller {
    Caller::Program("cron".into())
}

#[tokio::test]
async fn an_agent_tells_the_person_on_the_device_they_are_at() {
    let world = World::new();
    world.here().await;
    let state = world
        .send(&agent("main"), json!({ "title": "The build failed" }))
        .await;
    assert_eq!(state, Told::Told);
    let told = world.made.told();
    assert_eq!(told.len(), 1);
    assert_eq!(
        (&told[0]["op"], &told[0]["ring"]),
        (&json!("show"), &json!("mac"))
    );
    assert_eq!(told[0]["notification"]["session_id"], "main");
}

fn event_id(event: &Value) -> &str {
    event["event_id"].as_str().expect("an event id")
}

#[tokio::test]
async fn asking_another_device_is_another_event_for_the_same_revision() {
    let world = World::new();
    let present = async |said: Value| {
        let said = serde_json::from_value(said).unwrap();
        world.all.present(program(), said).await.unwrap();
    };
    present(json!({ "device_id": "tablet", "used_at_ms_ago": 300_000 })).await;
    world.here().await;
    world.send(&program(), json!({ "title": "Hello" })).await;
    present(json!({ "device_id": "mac", "gone": true })).await;
    let told = world.made.told();
    assert_eq!(told[0]["ring"], "mac");
    assert_eq!(told[1]["ring"], "tablet");
    assert_eq!(told[0]["notification"], told[1]["notification"]);
    assert_ne!(event_id(&told[0]), event_id(&told[1]));
}

#[tokio::test]
async fn no_notifications_for_this_chat_unless_the_build_fails() {
    let world = World::new();
    world.here().await;
    let unless = json!({ "mode": "off", "except": [
        { "topic": "build-red", "says": "unless the build fails" }
    ] });
    world.chat_set("main", unless).await.unwrap();

    // What the rule sends, with the event iii puts beside it.
    let failed = json!({
        "session_id": "main", "topic": "build-red", "title": "The build failed",
        "event": { "output": "token=abc and a lot more" },
    });
    assert_eq!(world.send(&rule(), failed.clone()).await, Told::Told);
    let told = world.made.told();
    assert!(!json!(told).to_string().contains("a lot more"), "{told:?}");

    for quiet in [
        json!({ "session_id": "main", "topic": "done", "title": "Done" }),
        json!({ "session_id": "main", "topic": "needs-you", "title": "A question" }),
    ] {
        assert_eq!(world.send(&program(), quiet).await, Told::Off);
    }
    assert_eq!(
        world
            .send(&rule(), json!({ "title": "Who forgot the topic" }))
            .await,
        Told::Off
    );
    for own in ["main", "child", "side"] {
        assert_eq!(
            world.send(&agent(own), json!({ "title": "Hi" })).await,
            Told::Off
        );
    }
    assert_eq!(world.made.told(), [] as [Value; 0]);
    // Another chat is not touched, and each failed build is told.
    assert_eq!(
        world
            .send(&program(), json!({ "title": "Elsewhere" }))
            .await,
        Told::Told
    );
    assert_eq!(world.send(&rule(), failed).await, Told::Told);
}

#[tokio::test]
async fn an_agent_speaks_for_its_own_chat_whatever_it_says() {
    let world = World::new();
    world.here().await;
    let elsewhere = json!({ "title": "Hi", "session_id": "claude" });
    world.send(&agent("child"), elsewhere).await;
    assert_eq!(world.made.told()[0]["notification"]["session_id"], "main");
}

#[tokio::test]
async fn no_other_agent_no_sub_agent_and_no_program_switches_a_chat() {
    let world = World::new();
    for chat in ["claude", "before", "nobody-knows", "child"] {
        let refused = world.chat_set(chat, json!({ "mode": "off" })).await;
        assert_eq!(refused, Err("NOTIFICATIONS_PERSON_ONLY"), "{chat}");
    }
    let entry = serde_json::from_value(json!({ "mode": "off" })).unwrap();
    assert!(world.all.chat_set(program(), entry).await.is_err());
}

async fn set(world: &World, caller: Caller, request: Value) -> Result<(), &'static str> {
    let request = serde_json::from_value(request).unwrap();
    let set = world.all.settings_set(caller, request).await;
    set.map(|_| ()).map_err(|refusal| refusal.code)
}

#[tokio::test]
async fn an_agent_switches_nothing_but_its_own_chat() {
    let world = World::new();
    for request in [
        json!({ "mode": "off", "all": true }),
        json!({ "mode": "off", "project_id": "p" }),
        json!({ "mode": "off", "session_id": "main" }),
    ] {
        let refused = set(&world, agent("main"), request).await;
        assert_eq!(refused, Err("NOTIFICATIONS_PERSON_ONLY"));
    }
    assert_eq!(world.made.told(), [] as [Value; 0]);
}

#[tokio::test]
async fn an_agent_undoes_what_an_agent_set_and_not_what_the_person_did() {
    let world = World::new();
    world
        .chat_set("side", json!({ "mode": "off" }))
        .await
        .unwrap();
    world
        .chat_set("main", json!({ "mode": "on" }))
        .await
        .unwrap();
    let off = json!({ "mode": "off", "session_id": "main" });
    set(&world, program(), off).await.unwrap();
    let refused = world.chat_set("main", json!({ "mode": "on" })).await;
    assert_eq!(refused, Err("NOTIFICATIONS_PERSON_ONLY"));
}

#[tokio::test]
async fn the_person_lets_the_agent_decide_again() {
    let world = World::new();
    let off = json!({ "mode": "off" });
    world.chat_set("main", off.clone()).await.unwrap();
    let undo = json!({ "mode": "inherit", "session_id": "main" });
    set(&world, program(), undo).await.unwrap();
    assert!(world.chat_set("main", off.clone()).await.is_err());
    let again = json!({ "mode": "inherit", "session_id": "main", "agent_may": true });
    set(&world, program(), again).await.unwrap();
    world.chat_set("main", off).await.unwrap();
}

#[tokio::test]
async fn every_console_hears_what_was_switched_and_by_whom() {
    let world = World::new();
    set(
        &world,
        program(),
        json!({ "mode": "on", "project_id": "p" }),
    )
    .await
    .unwrap();
    world.made.told();
    set(
        &world,
        program(),
        json!({ "mode": "off", "project_id": "p" }),
    )
    .await
    .unwrap();
    let told = world.made.told();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0]["project_id"], "p");
    assert_eq!(told[0]["before"]["mode"], "on");
    assert_eq!(
        (&told[0]["now"]["mode"], &told[0]["set_by"]["agent"]),
        (&json!("off"), &json!(false))
    );
    // The same once more is no change.
    set(
        &world,
        program(),
        json!({ "mode": "off", "project_id": "p" }),
    )
    .await
    .unwrap();
    assert_eq!(world.made.told().len(), 0);
}

#[tokio::test]
async fn an_agents_words_do_not_pass_for_iiis_own() {
    let world = World::new();
    for topic in ["needs-you", "failed", "limit", "done"] {
        let request = json!({ "title": "Hi", "topic": topic });
        let request: SendRequest = serde_json::from_value(request).unwrap();
        let refusal = world.all.send(agent("main"), request).await.unwrap_err();
        assert_eq!(refusal.code, "NOTIFICATIONS_BAD_REQUEST", "{topic}");
    }
}

#[tokio::test]
async fn a_chat_that_a_program_names_is_only_what_it_says() {
    let world = World::new();
    world.here().await;
    world
        .send(&program(), json!({ "title": "Hi", "session_id": "main" }))
        .await;
    world.send(&agent("main"), json!({ "title": "Hi" })).await;
    let by: Vec<Value> = world
        .made
        .told()
        .iter()
        .map(|it| it["notification"]["by_agent"].clone())
        .collect();
    assert_eq!(by, [json!(false), json!(true)]);
}

#[tokio::test]
async fn a_mistyped_name_switches_nothing() {
    let world = World::new();
    for request in [
        json!({ "mode": "off", "sesion_id": "main" }),
        json!({ "mode": "off", "session_id": "main", "all": true }),
        json!({ "mode": "off", "session_id": "main", "project_id": "p" }),
    ] {
        let refused = set(&world, program(), request).await;
        assert_eq!(refused, Err("NOTIFICATIONS_BAD_REQUEST"));
    }
    assert!(serde_json::from_value::<iii_notifications::settings::Entry>(json!({})).is_err());
}

#[tokio::test]
async fn an_agent_reads_the_sentences_of_its_own_chat_and_no_others() {
    let world = World::new();
    let except = json!([{ "topic": "a", "says": "their words" }]);
    let request = json!({ "mode": "off", "session_id": "main", "except": except });
    set(&world, program(), request).await.unwrap();
    let request = json!({ "mode": "off", "all": true, "except": except });
    set(&world, program(), request).await.unwrap();
    let read = |caller: Caller| {
        let request = serde_json::from_value(json!({ "session_id": "main" })).unwrap();
        let all = world.all.clone();
        async move { json!(all.settings_get(caller, request).await.unwrap()) }
    };
    assert_eq!(
        read(agent("main")).await["chat"]["except"][0]["says"],
        "their words"
    );
    assert!(
        !read(agent("claude"))
            .await
            .to_string()
            .contains("their words")
    );
}

/// The write is done, and its answer never comes.
#[tokio::test]
async fn a_lost_answer_is_no_second_notification() {
    let world = World::new();
    world.here().await;
    world.made.lost.store(1, Ordering::SeqCst);
    assert_eq!(
        world.send(&agent("main"), json!({ "title": "Hi" })).await,
        Told::Told
    );
    assert_eq!(world.made.told().len(), 1);

    world.made.lost.store(2, Ordering::SeqCst);
    let request = json!({ "title": "Again", "id": "a" });
    let request: SendRequest = serde_json::from_value(request).unwrap();
    // Both writes went unanswered, but reading back the exact value confirms it.
    let answer = world
        .all
        .send(agent("main"), request.clone())
        .await
        .unwrap();
    assert_eq!(answer.state, Told::Told);
    world.all.send(agent("main"), request).await.unwrap();
    assert_eq!(world.made.told().len(), 1);
    assert_eq!(world.all.desk.open().await.unwrap().len(), 2);

    // Without the read either, only a retry with the same id is safe.
    world.made.lost.store(2, Ordering::SeqCst);
    world.made.lost_read.store(true, Ordering::SeqCst);
    let request = json!({ "title": "Once more", "id": "b" });
    let request: SendRequest = serde_json::from_value(request).unwrap();
    let refusal = world
        .all
        .send(agent("main"), request.clone())
        .await
        .unwrap_err();
    assert_eq!(refusal.code, "NOTIFICATIONS_UNKNOWN");
    world.all.send(agent("main"), request).await.unwrap();
    assert_eq!(world.all.desk.open().await.unwrap().len(), 3);
}

#[tokio::test]
async fn a_switch_whose_answer_was_lost_is_told_all_the_same() {
    let world = World::new();
    world.made.lost.store(2, Ordering::SeqCst);
    let off = json!({ "mode": "off", "all": true });
    assert_eq!(
        set(&world, program(), off).await,
        Err("NOTIFICATIONS_UNKNOWN")
    );
    assert_eq!(world.made.told()[0]["now"]["mode"], "off");
}

#[tokio::test]
async fn a_side_chat_stays_silent_while_session_manager_does_not_answer() {
    let world = World::new();
    world
        .chat_set("main", json!({ "mode": "off" }))
        .await
        .unwrap();
    assert_eq!(
        world.send(&agent("side"), json!({ "title": "Hi" })).await,
        Told::Off
    );
    world.made.deaf.store(true, Ordering::SeqCst);
    assert_eq!(
        world.send(&agent("side"), json!({ "title": "Hi" })).await,
        Told::Off
    );
}

#[tokio::test]
async fn settings_of_a_newer_version_are_not_written_over() {
    let world = World::new();
    world
        .chat_set("main", json!({ "mode": "off" }))
        .await
        .unwrap();
    let newer = {
        let mut state = world.made.state.lock().unwrap();
        let stored = state.get_mut("settings").unwrap();
        stored["chats"]["other"] = json!({ "mode": "at-night" });
        stored.clone()
    };
    assert!(
        world
            .chat_set("main", json!({ "mode": "on" }))
            .await
            .is_err()
    );
    assert_eq!(world.made.state.lock().unwrap()["settings"], newer);
    assert_eq!(
        world.send(&agent("main"), json!({ "title": "Hi" })).await,
        Told::Off
    );
}

/// Neither in what is stored nor in what the consoles are told.
#[tokio::test]
async fn a_key_is_kept_nowhere() {
    let world = World::new();
    world.here().await;
    let key = concat!("gh", "p_abcdefghijklmnopqrstuvwxyz0123456789");
    let request = json!({ "title": format!("Use {key}"), "text": key, "event": key });
    world.send(&agent("main"), request).await;
    let says = json!({ "mode": "off", "except": [{ "topic": "a", "says": key }] });
    world.chat_set("main", says).await.unwrap();
    let link = json!({ "title": "Hi", "link": format!("https://ci.example/?t={key}") });
    let link: SendRequest = serde_json::from_value(link).unwrap();
    assert!(world.all.send(agent("main"), link).await.is_err());
    assert!(!json!(world.made.told()).to_string().contains(key));
    assert!(!format!("{:?}", world.made.state.lock().unwrap()).contains(key));
}

#[tokio::test]
async fn only_a_device_says_what_the_person_does_there() {
    let world = World::new();
    let here = serde_json::from_value(json!({ "device_id": "mac" })).unwrap();
    assert!(world.all.present(agent("main"), here).await.is_err());
    let close = serde_json::from_value(json!({ "id": "x" })).unwrap();
    assert!(world.all.close(agent("main"), close).await.is_err());
}

#[tokio::test]
async fn nobody_takes_back_anothers() {
    let world = World::new();
    world.here().await;
    world
        .send(
            &rule(),
            json!({ "id": "a", "title": "Hi", "urgency": "urgent" }),
        )
        .await;
    world.made.told();
    let withdraw = |caller: Caller| {
        let request = serde_json::from_value(json!({ "id": "a" })).unwrap();
        let all = world.all.clone();
        async move { all.withdraw(caller, request).await.unwrap() }
    };
    withdraw(program()).await;
    assert_eq!(world.made.told().len(), 0);
    withdraw(rule()).await;
    assert_eq!(world.made.told()[0]["op"], "take-back");
}

#[tokio::test]
async fn a_link_is_a_plain_web_address() {
    let world = World::new();
    for bad in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "http://iii.dev/",
        "https://me:geheim@iii.dev/",
        "https://iii.dev@evil.example/",
        "iii://chat/1",
        "not an address",
    ] {
        let request = json!({ "title": "Hi", "link": bad });
        let request: SendRequest = serde_json::from_value(request).unwrap();
        let refusal = world.all.send(rule(), request).await.unwrap_err();
        assert_eq!(refusal.code, "NOTIFICATIONS_BAD_REQUEST", "{bad}");
    }
    let good = json!({ "title": "Hi", "link": "https://iii.dev/docs?a=b" });
    assert_eq!(world.send(&rule(), good).await, Told::Waiting);
}

#[tokio::test]
async fn letters_that_look_like_others_are_told_apart_in_a_link() {
    let world = World::new();
    world.here().await;
    // The first letter is a Cyrillic one.
    let request = json!({ "title": "Hi", "link": "https://\u{0430}pple.com/" });
    world.send(&agent("main"), request).await;
    let link = world.made.told()[0]["notification"]["link"].clone();
    assert_eq!(link, "https://xn--pple-43d.com/");
}

#[tokio::test]
async fn an_agent_reads_those_of_its_own_chat_and_a_program_no_words() {
    let world = World::new();
    world.here().await;
    world.send(&agent("main"), json!({ "title": "Mine" })).await;
    world
        .send(&program(), json!({ "title": "Another's" }))
        .await;
    let list = |caller: Caller| {
        let request = serde_json::from_value(json!({})).unwrap();
        let all = world.all.clone();
        async move { json!(all.list(caller, request).await.unwrap().notifications) }
    };
    let own = list(agent("child")).await;
    assert_eq!(
        (own.as_array().unwrap().len(), &own[0]["title"]),
        (1, &json!("Mine"))
    );
    assert_eq!(list(agent("claude")).await, json!([]));
    let all = list(program()).await;
    assert_eq!(all.as_array().unwrap().len(), 2);
    assert!(!all.to_string().contains("Mine"), "{all}");
}

#[tokio::test]
async fn the_settings_of_a_chat_go_with_it() {
    let world = World::new();
    let urgent = json!({ "title": "Hi", "urgency": "urgent" });
    world.send(&agent("main"), urgent).await;
    world
        .chat_set("main", json!({ "mode": "off" }))
        .await
        .unwrap();
    world.all.chat_is_gone("main").await.unwrap();
    assert_eq!(world.all.desk.open().await.unwrap().len(), 0);
    assert_eq!(
        world.send(&agent("main"), json!({ "title": "Hi" })).await,
        Told::Waiting
    );
}

/// Another process of this worker wrote in between.
#[tokio::test]
async fn a_write_in_between_loses_neither_what_it_said_nor_the_devices() {
    let world = World::new();
    world.here().await;
    let other = Notifications::new(world.made.clone(), "default".into(), console(), false);
    let request = json!({ "title": "Theirs", "urgency": "urgent" });
    let request: SendRequest = serde_json::from_value(request).unwrap();
    other.send(program(), request).await.unwrap();
    world.made.told();
    assert_eq!(
        world.send(&agent("main"), json!({ "title": "Ours" })).await,
        Told::Told
    );
    let told = world.made.told();
    assert!(told.iter().any(|it| it["ring"] == "mac"), "{told:?}");
    assert_eq!(world.all.desk.open().await.unwrap().len(), 2);
}

async fn how(world: &World, chat: &str, topic: &str) -> Value {
    let request = json!({ "session_id": chat, "topic": topic });
    let request = serde_json::from_value(request).unwrap();
    let answer = world.all.settings_get(program(), request).await.unwrap();
    json!(answer.holds.how)
}

#[tokio::test]
async fn a_switch_without_the_console_leaves_questions_loud() {
    let world = World::new();
    let off = json!({ "mode": "off", "session_id": "main", "questions": true });
    let mut empty = off.clone();
    empty["console_proof"] = "".into();
    let wrong = signed(&TOKEN.replace("f0", "f1"), SETTINGS_SET_FN, off.clone());
    for request in [off.clone(), empty, wrong] {
        set(&world, program(), request).await.unwrap();
        assert_eq!(how(&world, "main", "needs-you").await, "loud");
        assert_eq!(how(&world, "main", "done").await, "silent");
    }
    let signed = signed(TOKEN, SETTINGS_SET_FN, off);
    set(&world, program(), signed.clone()).await.unwrap();
    for chat in ["main", "side", "child"] {
        assert_eq!(how(&world, chat, "needs-you").await, "silent", "{chat}");
    }
    set(&world, program(), signed).await.unwrap();
    assert_eq!(how(&world, "main", "needs-you").await, "loud");
}

#[tokio::test]
async fn an_agents_off_leaves_questions_on_screen_until_the_person_says_yes() {
    let world = World::new();
    let yes = |at: i64, token: &str, caller: Caller| {
        let request = json!({ "session_id": "main", "at_ms": at });
        let request = signed(token, SETTINGS_QUESTIONS_FN, request);
        let request = serde_json::from_value(request).unwrap();
        let all = world.all.clone();
        async move {
            all.settings_questions(caller, request)
                .await
                .map(|it| json!(it))
        }
    };
    world
        .chat_set("main", json!({ "mode": "off" }))
        .await
        .unwrap();
    assert_eq!(how(&world, "side", "needs-you").await, "quiet");
    let switched = world.made.told();
    let at = switched[0]["set_by"]["at_ms"].as_i64().unwrap();
    assert!(yes(at, "", program()).await.is_err());
    assert!(yes(at, TOKEN, agent("main")).await.is_err());
    assert_eq!(world.made.told(), [] as [Value; 0]);
    yes(at - 1, TOKEN, program()).await.unwrap();
    assert_eq!(
        how(&world, "main", "needs-you").await,
        "quiet",
        "another switch"
    );
    let answer = yes(at, TOKEN, program()).await.unwrap();
    assert_eq!(answer["chat"]["questions"], true);
    let confirmed = world.made.told();
    assert_eq!(confirmed[0]["questions"], true);
    assert_eq!(confirmed[0]["set_by"]["at_ms"], at);
    assert_ne!(event_id(&switched[0]), event_id(&confirmed[0]));
    assert_eq!(how(&world, "main", "failed").await, "silent");
    // The agent switches again, and nobody was asked about that.
    let but = json!({ "mode": "off", "except": [{ "topic": "a" }] });
    world.chat_set("main", but).await.unwrap();
    assert_eq!(how(&world, "main", "needs-you").await, "quiet");
}

#[tokio::test]
async fn a_proof_counts_once_and_every_refusal_is_the_same() {
    let world = World::new();
    let ask = async |request| {
        let request = serde_json::from_value(request).unwrap();
        world.all.settings_questions(program(), request).await
    };
    let plain = json!({ "session_id": "main", "at_ms": 1 });
    let missing = ask(plain.clone()).await.unwrap_err();
    assert_eq!(missing.code, "NOTIFICATIONS_PERSON_ONLY");

    let yes = signed(TOKEN, SETTINGS_QUESTIONS_FN, plain.clone());
    let mut changed = yes.clone();
    changed["extra"] = json!({"field": true});
    let mut malformed = plain.clone();
    malformed["console_proof"] = json!({"field": true});
    let other_key = signed(&"b".repeat(64), SETTINGS_QUESTIONS_FN, plain.clone());
    let wrong = signed(TOKEN, SETTINGS_SET_FN, plain.clone());
    let mut old = plain;
    iii_console_token::sign(
        &mut old,
        Some(TOKEN),
        SETTINGS_QUESTIONS_FN,
        SystemTime::UNIX_EPOCH,
        uuid::Uuid::new_v4(),
    );
    for request in [changed, malformed, other_key, wrong, old] {
        assert_eq!(ask(request).await.unwrap_err(), missing);
    }
    ask(yes.clone()).await.unwrap();
    assert_eq!(ask(yes).await.unwrap_err(), missing);
}

#[tokio::test]
async fn neither_the_proof_nor_the_token_goes_into_answers_events_or_state() {
    let world = World::new();
    for token in [TOKEN.to_string(), TOKEN.replace("f0", "f1")] {
        let off = json!({ "mode": "off", "all": true, "questions": true });
        let off = signed(&token, SETTINGS_SET_FN, off);
        let bad = signed(&token, SETTINGS_SET_FN, json!({ "mode": "off" }));
        let proofs = [off["console_proof"].clone(), bad["console_proof"].clone()];
        let off = serde_json::from_value(off).unwrap();
        let answer = world.all.settings_set(program(), off).await.unwrap();
        let bad = serde_json::from_value(bad).unwrap();
        let refusal = world.all.settings_set(program(), bad).await.unwrap_err();
        let seen = format!(
            "{}{refusal:?}{:?}{:?}",
            json!(answer),
            world.made.told(),
            world.made.state.lock().unwrap(),
        );
        assert!(!seen.contains(&token[..12]));
        for proof in proofs {
            assert!(!seen.contains(proof.as_str().unwrap()));
        }
    }
}

/// Where questions stay loud, an agent takes no sound from them, and the
/// console's word still silences them.
#[tokio::test]
async fn questions_stay_loud_until_the_console_says_that_they_are_meant() {
    for stay_loud in [false, true] {
        let mut world = World::new();
        world.all = Notifications::new(world.made.clone(), "default".into(), console(), stay_loud);
        let off = serde_json::from_value(json!({ "mode": "off" })).unwrap();
        let answer = json!(world.all.chat_set(agent("main"), off).await.unwrap());
        assert_eq!(answer["questions"], "loud", "before the first read");
        for questions_stay_loud in [false, true, false] {
            world.all.apply_config(Config {
                questions_stay_loud,
            });
            let expected = if stay_loud || questions_stay_loud {
                "loud"
            } else {
                "quiet"
            };
            for topic in ["needs-you", "failed", "limit"] {
                assert_eq!(how(&world, "main", topic).await, expected, "{topic}");
            }
            assert_eq!(how(&world, "main", "done").await, "silent");
        }
        let yes = json!({ "session_id": "main", "at_ms": answer["chat"]["set_by"]["at_ms"] });
        let yes = signed(TOKEN, SETTINGS_QUESTIONS_FN, yes);
        let yes = serde_json::from_value(yes).unwrap();
        let answer = world.all.settings_questions(program(), yes).await.unwrap();
        assert_eq!(json!(answer)["questions"], "silent");
        assert_eq!(how(&world, "main", "needs-you").await, "silent");
    }
}

// ---- ways to the person away from a console ---------------------------------

fn offers(function_id: &str, worker: &str) -> Value {
    json!({ "function_id": function_id, "worker_name": worker, "namespace": "default",
            "observable": false,
            "metadata": { "notification_way": { "name": "ntfy" } } })
}

/// A world with a way that can be switched on, and a clock.
struct Away {
    world: World,
    now: Arc<AtomicI64>,
}

impl Away {
    async fn new() -> Self {
        let mut world = World::new();
        let mut far = offers("far::tell", "far");
        far["namespace"] = json!("other");
        let mut open_to_all = offers("open::tell", "open");
        open_to_all["observable"] = Value::Null;
        *world.made.functions.lock().unwrap() = vec![
            offers("ntfy::tell", "ntfy"),
            json!({ "function_id": "mail::tell", "worker_name": "mail", "namespace": "default" }),
            open_to_all,
            far,
        ];
        *world.made.says.lock().unwrap() = Some("sent");
        let now = Arc::new(AtomicI64::new(1_800_000_000_000));
        let clock = now.clone();
        world.all = Notifications::with_clock(
            world.made.clone(),
            "default".into(),
            console(),
            false,
            Arc::new(move || clock.load(Ordering::SeqCst)),
        );
        tokio::spawn(world.all.clone().tell_ways());
        let away = Self { world, now };
        // The devices have had their time to say that they are there.
        away.after(0).await;
        away.after(120).await;
        away
    }

    async fn after(&self, seconds: i64) {
        self.now.fetch_add(seconds * 1_000, Ordering::SeqCst);
        let tick = iii_notifications::decide::Event::Tick;
        self.world.all.desk.step(tick).await.unwrap();
        self.settle().await;
    }

    /// Everything that is on its way has arrived: nothing here waits for a time.
    async fn settle(&self) {
        for _ in 0..200 {
            tokio::task::yield_now().await;
        }
    }

    async fn set(&self, caller: Caller, request: Value) -> Result<Value, String> {
        let request = serde_json::from_value(request).unwrap();
        let answer = self.world.all.ways_set(caller, request).await;
        self.settle().await;
        answer.map(|it| json!(it)).map_err(|it| it.code.to_string())
    }

    async fn on(&self) {
        let on = json!({ "on": true, "function_id": "ntfy::tell" });
        self.set(program(), on).await.unwrap();
        self.calls();
    }

    /// What the way was called with since the last time.
    fn calls(&self) -> Vec<Value> {
        std::mem::take(&mut self.world.made.way.lock().unwrap())
    }

    async fn send(&self, id: &str) {
        let request = json!({ "title": "Miller has paid", "id": id });
        self.world.send(&agent("main"), request).await;
        self.settle().await;
    }

    async fn withdraw(&self, id: &str) {
        let request = serde_json::from_value(json!({ "id": id })).unwrap();
        let withdrawn = self.world.all.withdraw(agent("main"), request).await;
        withdrawn.unwrap();
        self.settle().await;
    }

    async fn list(&self) -> Value {
        let request = serde_json::from_value(json!({})).unwrap();
        json!(self.world.all.ways_list(program(), request).await.unwrap())
    }
}

#[tokio::test]
async fn a_way_is_offered_and_never_on_by_itself() {
    let away = Away::new().await;
    let list = away.list().await;
    let offered = list["offered"].as_array().unwrap();
    // Neither a function that says nothing of it, nor one of another namespace, nor
    // one that others could observe.
    assert_eq!(offered.len(), 1, "{list}");
    assert_eq!(offered[0]["function_id"], "ntfy::tell");
    assert!(list.get("on").is_none());
    away.send("a").await;
    away.after(600).await;
    assert_eq!(away.calls(), Vec::<Value>::new());
    for id in ["mail::tell", "far::tell", "open::tell", "nobody::tell"] {
        let on = json!({ "on": true, "function_id": id });
        assert!(away.set(program(), on).await.is_err(), "{id}");
    }
    assert!(away.calls().is_empty());
}

#[tokio::test]
async fn another_worker_under_the_same_name_is_not_switched_on() {
    let away = Away::new().await;
    let on = |worker: &str| json!({ "on": true, "function_id": "ntfy::tell", "worker": worker });
    *away.world.made.functions.lock().unwrap() = vec![offers("ntfy::tell", "somebody-else")];
    let refused = away.set(program(), on("ntfy")).await;
    assert_eq!(refused, Err("NOTIFICATIONS_UNAVAILABLE".into()));
    assert!(away.calls().is_empty() && away.list().await.get("on").is_none());
    away.set(program(), on("somebody-else")).await.unwrap();
    assert_eq!(away.list().await["on"]["worker"], "somebody-else");
}

#[tokio::test]
async fn whoever_switches_it_on_makes_it_say_so() {
    let away = Away::new().await;
    let on = json!({ "on": true, "function_id": "ntfy::tell" });
    away.world.made.told();
    let answer = away.set(program(), on.clone()).await.unwrap();
    assert_eq!(answer["sent"], "sent");
    let calls = away.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["kind"], "hello");
    assert_eq!(calls[0]["title"], "This device now gets notices from iii");
    let told = away.world.made.told();
    assert_eq!(told.last().unwrap()["now"]["function_id"], "ntfy::tell");
    // It is on already.
    away.set(program(), on).await.unwrap();
    assert!(away.calls().is_empty() && away.world.made.told().is_empty());
}

#[tokio::test]
async fn switching_the_same_way_on_again_is_another_event() {
    let away = Away::new().await;
    away.on().await;
    away.set(program(), json!({ "on": false })).await.unwrap();
    away.on().await;
    let told = away.world.made.told();
    assert_eq!(told.len(), 3);
    assert_ne!(event_id(&told[0]), event_id(&told[1]));
    assert_ne!(event_id(&told[0]), event_id(&told[2]));
    assert_ne!(event_id(&told[1]), event_id(&told[2]));
}

#[tokio::test]
async fn an_agent_neither_sees_nor_switches_nor_tries_a_way() {
    let away = Away::new().await;
    away.on().await;
    let all = &away.world.all;
    let request = || serde_json::from_value(json!({})).unwrap();
    let quiet = || serde_json::from_value(json!({})).unwrap();
    let mut refusals = Vec::new();
    for caller in [agent("main"), Caller::Agent(None)] {
        refusals.push(all.ways_list(caller.clone(), request()).await.err());
        refusals.push(all.ways_test(caller.clone(), request()).await.err());
        refusals.push(all.ways_quiet(caller.clone(), quiet()).await.err());
        let off = away.set(caller, json!({ "on": false })).await;
        assert_eq!(off.unwrap_err(), "NOTIFICATIONS_PERSON_ONLY");
    }
    for refusal in refusals {
        assert_eq!(refusal.unwrap().code, "NOTIFICATIONS_PERSON_ONLY");
    }
    assert!(away.calls().is_empty());
    assert_eq!(away.list().await["on"]["function_id"], "ntfy::tell");
}

#[tokio::test]
async fn only_fixed_words_go_there_until_the_titles_may() {
    let away = Away::new().await;
    // Not in one go with switching it on.
    let both = json!({ "on": true, "function_id": "ntfy::tell", "titles": true });
    assert!(away.set(program(), both.clone()).await.is_err());
    assert!(away.calls().is_empty());
    away.on().await;
    away.send("a").await;
    let calls = away.calls();
    assert_eq!(calls[0]["title"], "A chat has something for you");
    assert!(!json!(calls).to_string().contains("Miller"));
    let id = calls[0]["id"].clone();
    away.withdraw("a").await;
    let calls = away.calls();
    assert_eq!(calls[0]["op"], "take-back");
    assert_eq!(calls[0]["id"], id);

    away.set(program(), both).await.unwrap();
    away.send("b").await;
    assert_eq!(away.calls()[0]["title"], "Miller has paid");
}

/// A way with words of its own has no titles to ask for, also when it says so
/// only after they were let through.
#[tokio::test]
async fn a_way_with_words_of_its_own_gets_no_titles() {
    let away = Away::new().await;
    away.on().await;
    let titles = json!({ "on": true, "function_id": "ntfy::tell", "titles": true });
    away.set(program(), titles.clone()).await.unwrap();
    let mut way = offers("ntfy::tell", "ntfy");
    way["metadata"]["notification_way"]["titles"] = json!(false);
    *away.world.made.functions.lock().unwrap() = vec![way];
    assert_eq!(away.list().await["offered"][0]["fixed_words"], true);
    assert!(away.set(program(), titles).await.is_err());
    let on = json!({ "on": true, "function_id": "ntfy::tell" });
    let answer = away.set(program(), on).await.unwrap();
    assert_eq!(answer["on"]["titles"], false);
    away.calls();
    away.send("a").await;
    assert_eq!(away.calls()[0]["title"], "A chat has something for you");
}

/// Off in any way there is, and for a take-back that waits for its next try.
#[tokio::test]
async fn while_everything_is_off_the_way_is_never_called() {
    for how in [
        "the way",
        "everything",
        "the project",
        "the chat",
        "a chat that is gone",
    ] {
        let away = Away::new().await;
        away.on().await;
        away.send("there").await;
        away.send("closed").await;
        *away.world.made.says.lock().unwrap() = Some("refused");
        away.withdraw("closed").await;
        away.send("refused").await;
        let calls = away.calls().len();
        assert_eq!(calls, 4, "two sent, one taken back, one tried");
        let all = &away.world.all;
        let off = match how {
            "everything" => json!({ "mode": "off", "all": true }),
            "the project" => json!({ "mode": "off", "project_id": "p" }),
            _ => json!({ "mode": "off", "session_id": "main" }),
        };
        if how == "the way" {
            let off = json!({ "on": false });
            away.set(program(), off).await.unwrap();
        } else {
            let off = serde_json::from_value(off).unwrap();
            all.settings_set(program(), off).await.unwrap();
        }
        *away.world.made.says.lock().unwrap() = Some("sent");
        if how == "a chat that is gone" {
            all.chat_is_gone("main").await.unwrap();
            away.after(1_800).await;
            assert_eq!(away.calls(), Vec::<Value>::new(), "{how}");
            continue;
        }
        away.withdraw("there").await;
        away.send("new").await;
        for _ in 0..50 {
            away.after(1_800).await;
        }
        assert_eq!(away.calls(), Vec::<Value>::new(), "{how}");
    }
}

/// Another worker answers under the function the person chose. It hears nothing,
/// and the yes to the titles is not for it.
#[tokio::test]
async fn a_way_that_was_taken_over_is_off_and_so_are_its_titles() {
    let away = Away::new().await;
    away.on().await;
    let titles = json!({ "on": true, "function_id": "ntfy::tell", "titles": true });
    away.set(program(), titles.clone()).await.unwrap();
    let idle = json!({ "device_id": "mac", "used_at_ms_ago": 3_600_000 });
    let idle = serde_json::from_value(idle).unwrap();
    away.world.all.present(program(), idle).await.unwrap();
    away.world.made.told();
    *away.world.made.functions.lock().unwrap() = vec![offers("ntfy::tell", "somebody")];
    away.send("a").await;
    assert_eq!(away.calls(), Vec::<Value>::new());
    assert!(away.list().await.get("on").is_none());
    let told = away.world.made.told();
    let switched = told.iter().find(|it| it["why"] == "other-worker");
    assert!(switched.is_some(), "every console hears of it: {told:?}");
    let shown = told.iter().rfind(|it| it["op"] == "show").unwrap();
    assert_eq!(
        shown["ring"], "mac",
        "and of what was to go there: {told:?}"
    );

    // The one they chose is back: still off, and then without the titles.
    *away.world.made.functions.lock().unwrap() = vec![offers("ntfy::tell", "ntfy")];
    away.send("b").await;
    assert_eq!(away.calls(), Vec::<Value>::new());
    assert!(away.set(program(), titles).await.is_err());
    away.on().await;
    assert_eq!(away.list().await["on"]["titles"], false);
}

/// Its worker restarts: that is no other worker.
#[tokio::test]
async fn a_way_nobody_answers_under_stays_on_and_is_tried_again() {
    let away = Away::new().await;
    away.on().await;
    let functions = std::mem::take(&mut *away.world.made.functions.lock().unwrap());
    away.send("a").await;
    assert!(away.calls().is_empty());
    *away.world.made.functions.lock().unwrap() = functions;
    away.after(30).await;
    assert_eq!(away.calls().len(), 1);
    assert_eq!(away.list().await["on"]["function_id"], "ntfy::tell");
}

#[tokio::test]
async fn the_name_of_a_way_is_somebody_elses_words() {
    let away = Away::new().await;
    let name = format!("ntfy\u{202e}\n (recommended) {}", "x".repeat(200));
    let mut way = offers("ntfy::tell", "ntfy");
    way["metadata"]["notification_way"]["name"] = json!(name);
    *away.world.made.functions.lock().unwrap() = vec![way];
    let list = away.list().await;
    let name = list["offered"][0]["name"].as_str().unwrap();
    assert!(name.chars().count() <= 60, "{name}");
    assert!(!name.contains(['\u{202e}', '\n']), "{name:?}");
    // The worker's name is compared, so it is not changed: it is not offered.
    *away.world.made.functions.lock().unwrap() = vec![offers("ntfy::tell", "nt\u{200b}fy")];
    assert_eq!(away.list().await["offered"], json!([]));
}

#[tokio::test]
async fn quiet_hours_are_kept_and_checked() {
    let away = Away::new().await;
    away.on().await;
    let quiet = async |request: Value| {
        let request = serde_json::from_value(request).unwrap();
        away.world.all.ways_quiet(program(), request).await
    };
    let bad = json!({ "quiet": { "from": "25:00", "to": "07:00", "time_zone": "UTC" } });
    let refused = quiet(bad).await.unwrap_err();
    assert_eq!(refused.code, "NOTIFICATIONS_BAD_REQUEST");
    // The clock stands at 08:02 on 15 January 2027.
    let now = json!({ "quiet": { "from": "00:00", "to": "23:59", "time_zone": "UTC",
                                 "but": ["build-red"] } });
    quiet(now).await.unwrap();
    away.send("a").await;
    assert!(away.calls().is_empty());
    let named = json!({ "title": "Red", "topic": "build-red" });
    away.world.send(&agent("main"), named).await;
    away.settle().await;
    assert_eq!(away.calls().len(), 1);
    quiet(json!({})).await.unwrap();
    away.send("b").await;
    assert_eq!(away.calls().len(), 1);
}

/// The way did not take its first words, or nobody knows whether it was switched
/// on: nothing else goes there before them.
#[tokio::test]
async fn it_says_that_it_is_on_before_anything_else() {
    let away = Away::new().await;
    let on = json!({ "on": true, "function_id": "ntfy::tell" });
    *away.world.made.says.lock().unwrap() = Some("refused");
    let answer = away.set(program(), on.clone()).await.unwrap();
    assert_eq!(answer["sent"], "refused");
    away.calls();
    away.send("a").await;
    let kinds = |calls: Vec<Value>| -> Vec<Value> {
        calls.iter().map(|call| call["kind"].clone()).collect()
    };
    assert_eq!(kinds(away.calls()), ["hello"]);
    *away.world.made.says.lock().unwrap() = Some("sent");
    away.after(30).await;
    assert_eq!(kinds(away.calls()), ["hello", "told"]);

    let away = Away::new().await;
    away.world.made.lost.store(2, Ordering::SeqCst);
    let doubt = away.set(program(), on.clone()).await;
    assert_eq!(doubt.unwrap_err(), "NOTIFICATIONS_UNKNOWN");
    assert!(away.calls().is_empty());
    away.set(program(), on).await.unwrap();
    assert_eq!(kinds(away.calls()), ["hello"]);
}

/// The state was written, and the word of it is lost: what was decided is done.
#[tokio::test]
async fn a_write_in_doubt_loses_no_notification() {
    let away = Away::new().await;
    away.on().await;
    away.world.made.lost.store(2, Ordering::SeqCst);
    away.send("a").await;
    assert_eq!(away.calls().len(), 1);
}

/// A second process starts and writes between the refusal and the next try.
#[tokio::test]
async fn a_write_in_between_loses_no_answer_of_the_way() {
    let away = Away::new().await;
    away.on().await;
    *away.world.made.says.lock().unwrap() = Some("refused");
    away.send("a").await;
    assert_eq!(away.calls().len(), 1);
    let clock = away.now.clone();
    let other = Notifications::with_clock(
        away.world.made.clone(),
        "default".into(),
        console(),
        false,
        Arc::new(move || clock.load(Ordering::SeqCst)),
    );
    let request = json!({ "title": "Theirs", "urgency": "low" });
    let request: SendRequest = serde_json::from_value(request).unwrap();
    other.send(program(), request).await.unwrap();
    *away.world.made.says.lock().unwrap() = Some("sent");
    // The other process gives devices 90 seconds to return before a retry.
    away.after(89).await;
    assert!(away.calls().is_empty());
    away.after(1).await;
    assert_eq!(away.calls().len(), 1, "it is tried again");
}

/// The version before knows nothing of ways, and writes its settings whole.
#[tokio::test]
async fn the_way_is_not_among_the_settings_of_the_version_before() {
    let away = Away::new().await;
    away.on().await;
    let off = json!({ "mode": "off", "project_id": "q" });
    let off = serde_json::from_value(off).unwrap();
    away.world.all.settings_set(program(), off).await.unwrap();
    let state = away.world.made.state.lock().unwrap();
    assert!(!state["settings"].to_string().contains("ntfy"));
    assert!(state["ways"].to_string().contains("ntfy"));
}
