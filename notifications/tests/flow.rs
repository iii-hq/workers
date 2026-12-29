//! What a call comes to, from what is asked to what the consoles are told,
//! with an engine, a state worker and chats that are made up.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use iii_notifications::bus::{Answer, Bus, Event, Outgoing};
use iii_notifications::caller::Caller;
use iii_notifications::functions::{Notifications, SendRequest, Told};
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
    /// session-manager does not answer.
    deaf: AtomicBool,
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
        let all = Notifications::new(made.clone());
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
    let refusal = world
        .all
        .send(agent("main"), request.clone())
        .await
        .unwrap_err();
    assert_eq!(refusal.code, "NOTIFICATIONS_UNKNOWN");
    world.all.send(agent("main"), request).await.unwrap();
    assert_eq!(world.all.desk.open().await.unwrap().len(), 2);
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
    let other = Notifications::new(world.made.clone());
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
