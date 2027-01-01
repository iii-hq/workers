//! The Dashboard's chat: which conversation it is, who runs it, what it may do,
//! and what the iii app is handed to send. With a State in memory that can
//! fail, and an engine that answers what a test says.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::common::store::{Fault, Store, Wire};
use cockpit::dashboard::bus::{Answer, Bus, Event, Outgoing};
use cockpit::dashboard::chat::lines::May;
use cockpit::dashboard::chat::{
    Chat, Chats, FreshRequest, Gate, GetRequest, SetRequest, SomeLines, Talk, Who,
};
use cockpit::dashboard::now;
use cockpit::dashboard::refusal::Refusal;
use iii_sdk::errors::Error;
use serde_json::{Value, json};
use tokio::time::Instant;

/// The other workers of the engine: what each of their functions answers. One
/// that is not here is not registered.
struct Engine {
    state: Arc<Wire>,
    says: Mutex<BTreeMap<String, Result<Value, Error>>>,
    /// Answer nothing until whoever asked gives up.
    frozen: Mutex<Vec<&'static str>>,
    asked: Mutex<Vec<(String, Value)>>,
}

impl Engine {
    fn to(store: &Arc<Store>) -> Arc<Self> {
        Arc::new(Self {
            state: Wire::to(store),
            says: Mutex::default(),
            frozen: Mutex::default(),
            asked: Mutex::default(),
        })
    }

    fn says(&self, function_id: &str, answer: Value) {
        self.answers(function_id, Ok(answer));
    }

    fn answers(&self, function_id: &str, answer: Result<Value, Error>) {
        let mut says = self.says.lock().unwrap();
        says.insert(function_id.to_string(), answer);
    }

    /// What `function_id` was asked, each time.
    fn asked(&self, function_id: &str) -> Vec<Value> {
        let asked = self.asked.lock().unwrap();
        let own = asked.iter().filter(|(id, _)| id == function_id);
        own.map(|(_, payload)| payload.clone()).collect()
    }

    /// What observers were told since this was last asked.
    fn told(&self) -> Vec<(u64, String)> {
        let told = std::mem::take(&mut *self.state.told.lock().unwrap());
        let own = told
            .iter()
            .filter(|event| event.function_id == "cockpit::dashboard::chat::on-changed");
        own.map(|event| {
            let reason = event.event["reason"].as_str().unwrap();
            (event.event["rev"].as_u64().unwrap(), reason.to_string())
        })
        .collect()
    }
}

fn remote(code: &str, message: &str) -> Error {
    Error::Remote {
        code: code.into(),
        message: message.into(),
        stacktrace: None,
    }
}

fn absent() -> Error {
    remote("function_not_found", "not found")
}

impl Bus for Engine {
    fn call(&self, call: Outgoing) -> Answer<'_, Result<Value, Error>> {
        if call.function_id.contains("state::") {
            return self.state.call(call);
        }
        let asked = (call.function_id.clone(), call.payload.clone());
        self.asked.lock().unwrap().push(asked);
        let mut frozen = self.frozen.lock().unwrap().clone().into_iter();
        if frozen.any(|id| id == call.function_id) {
            return Box::pin(async move {
                tokio::time::sleep(call.timeout).await;
                Err(Error::Timeout)
            });
        }
        let says = self.says.lock().unwrap();
        // The engine's own is asked about each function.
        let id = match call.payload["function_id"].as_str() {
            Some(about) if call.function_id == "engine::functions::info" => about,
            _ => &call.function_id,
        };
        let answer = match says.get(id) {
            Some(Ok(answer)) => Ok(answer.clone()),
            Some(Err(Error::Remote { code, message, .. })) => Err(remote(code, message)),
            Some(Err(_)) => Err(Error::Timeout),
            None if call.function_id == "engine::functions::info" => {
                Err(remote("NOT_FOUND", "Function is not registered."))
            }
            None => Err(absent()),
        };
        Box::pin(async move { answer })
    }

    fn emit(&self, event: Event) {
        self.state.emit(event);
    }
}

/// An engine with a harness that knows of limits, and a model for new chats.
fn world() -> (Arc<Store>, Arc<Engine>, Chats) {
    let store = Arc::new(Store::default());
    let engine = Engine::to(&store);
    engine.says(
        "harness::chat-settings::get",
        json!({ "default_model": { "model": "anthropic::claude-opus-5-6", "thinking_level": "high" } }),
    );
    engine.says(
        "harness::limits::get",
        json!({ "limited": false, "always": [] }),
    );
    engine.says("harness::harnesses::list", harnesses("ready"));
    let chats = Chats::new(engine.clone());
    (store, engine, chats)
}

/// The Chat settings, with the model that new chats start with.
fn starts_with(model: &str) -> Value {
    json!({ "default_model": { "model": model, "thinking_level": "lowest" } })
}

/// The models there are, each `<provider>::<id>`.
fn models(ids: &[&str]) -> Value {
    let rows = ids.iter().map(|id| {
        let (provider, id) = id.split_once("::").unwrap();
        json!({ "id": id, "provider": provider })
    });
    json!({ "models": rows.collect::<Vec<_>>() })
}

/// The chat after its first message: as the harness has kept it.
fn begun(chat: &Chat) -> Value {
    let metadata = &chat.send.session["metadata"];
    json!({ "meta": { "session_id": chat.session_id, "metadata": metadata } })
}

fn harnesses(claude: &str) -> Value {
    let can = json!({ "instructions": true, "limits": true });
    json!({ "default": "iii", "harnesses": [
        { "id": "iii", "name": "iii", "worker": "harness", "state": "ready", "capabilities": can },
        { "id": "claude-code", "name": "Claude Code", "worker": "provider-claude-code",
          "state": claude, "detail": "Run `claude` and sign in", "capabilities": can },
    ] })
}

async fn get(chats: &Chats) -> Chat {
    chats.get(GetRequest::default()).await.unwrap()
}

fn checked() -> GetRequest {
    GetRequest {
        check: Some(true),
        ..GetRequest::default()
    }
}

async fn check(chats: &Chats) -> Option<(String, String)> {
    let chat = chats.get(checked()).await.unwrap();
    chat.problem.map(|it| (it.code, it.way_out))
}

fn run_by(harness: &str) -> SetRequest {
    SetRequest {
        who: Some(Who {
            harness: harness.into(),
            ..Who::default()
        }),
        ..SetRequest::default()
    }
}

/// iii with a model of Anthropic's that the person chose.
fn chosen(model: &str) -> SetRequest {
    SetRequest {
        who: Some(Who {
            model: Some(model.into()),
            provider: Some("anthropic".into()),
            ..Who::default()
        }),
        ..SetRequest::default()
    }
}

fn may(may: Value) -> SetRequest {
    SetRequest {
        may: Some(serde_json::from_value::<SomeLines>(may).unwrap()),
        ..SetRequest::default()
    }
}

fn code<T: std::fmt::Debug>(answer: Result<T, Refusal>) -> &'static str {
    answer.expect_err("a refusal").code
}

#[tokio::test]
async fn it_is_one_chat_on_every_device() {
    let (store, _, chats) = world();
    let other = Chats::new(Engine::to(&store));
    let (one, two) = tokio::join!(get(&chats), get(&other));
    assert_eq!(one.session_id, two.session_id);
    assert!(one.session_id.starts_with("home-"), "{}", one.session_id);
    assert_eq!((one.rev, one.who.harness.as_str()), (1, "iii"));
    // A worker that starts later finds it.
    let later = Chats::new(Engine::to(&store));
    assert_eq!(get(&later).await.session_id, one.session_id);
    assert_eq!(store.writes(), 1, "reading it writes nothing");
}

#[tokio::test]
async fn another_harness_begins_a_new_chat_and_nothing_else_does() {
    let (_, engine, chats) = world();
    let first = get(&chats).await;
    let same = |chat: &Chat| assert_eq!(chat.session_id, first.session_id);

    let mut request = run_by("iii");
    request.who.as_mut().unwrap().model = Some("claude-haiku-5-5".into());
    same(&chats.set(request).await.unwrap());
    same(&chats.set(may(json!({ "act": "self" }))).await.unwrap());
    let talk = SetRequest {
        talk: Some(Talk {
            pause_after_secs: 600,
            voice: None,
        }),
        ..SetRequest::default()
    };
    same(&chats.set(talk).await.unwrap());
    let told = [(2, "who"), (3, "may"), (4, "talk")];
    let told = told.map(|(rev, reason)| (rev, reason.to_string()));
    assert_eq!(engine.told(), told);

    // The same again is no change.
    chats.set(may(json!({ "act": "self" }))).await.unwrap();
    assert_eq!(engine.told(), []);

    let claude = chats.set(run_by("claude-code")).await.unwrap();
    assert_ne!(claude.session_id, first.session_id);
    assert_eq!(claude.send.session_id, claude.session_id);
    assert_eq!(claude.who.model, None, "the choice is taken whole");
    assert_eq!(claude.may.act, May::Itself, "what it may do stays");
    assert_eq!(claude.talk.pause_after_secs, 600);
    assert_eq!(engine.told(), [(5, "who".to_string())]);
}

#[tokio::test]
async fn two_devices_that_start_fresh_at_once_get_one_new_chat() {
    let (_, engine, chats) = world();
    let first = get(&chats).await.session_id;
    let fresh = || {
        chats.fresh(FreshRequest {
            if_session_id: Some(first.clone()),
        })
    };
    let (one, two) = tokio::join!(fresh(), fresh());
    let (one, two) = (one.unwrap(), two.unwrap());
    assert_ne!(one.session_id, first);
    assert_eq!(one.session_id, two.session_id);
    assert_eq!(engine.told(), [(2, "fresh".to_string())]);
    let again = chats.fresh(FreshRequest::default()).await.unwrap();
    assert_ne!(again.session_id, one.session_id);
}

#[tokio::test]
async fn what_the_app_sends_is_whole() {
    let (_, _, chats) = world();
    let chat = get(&chats).await;
    let send = json!(chat.send);
    assert_eq!(send["harness"], "iii");
    assert_eq!(send["model"], "claude-opus-5-6");
    assert_eq!(send["provider"], "anthropic");
    assert_eq!(send["session"]["title"], "Dashboard");
    assert_eq!(
        send["session"]["metadata"],
        json!({ "home": { "v": 1, "began": {
                    "provider": "anthropic", "model": "claude-opus-5-6",
                    "options": { "thinking_level": "high",
                        "provider_options": { "anthropic": { "reasoning_effort": "high" } } } } },
                "title_manual": true, "surface": "home",
                "model": "anthropic::claude-opus-5-6", "thinking_level": "high" })
    );
    let options = &send["options"];
    assert_eq!(options["thinking_level"], "high");
    let effort = json!({ "anthropic": { "reasoning_effort": "high" } });
    assert_eq!(options["provider_options"], effort);
    let told = options["system_prompt"].as_str().unwrap();
    assert!(told.contains("You are the chat of the Dashboard"), "{told}");
    // The policy says `ask`, by which it stays with the conversation, and at
    // which revision it was made.
    assert_eq!(options["functions"]["ask"], json!(["*"]));
    assert_eq!(options["functions"]["rev"], chat.rev);
    assert!(json!(chat.who)["options"].is_object(), "the default's own");

    // Another harness: no model of iii's, and its own way to call.
    let claude = chats.set(run_by("claude-code")).await.unwrap();
    let send = json!(claude.send);
    assert_eq!(send["model"], Value::Null);
    assert_eq!(
        send["session"],
        json!({ "title": "Dashboard", "kind": "user",
            "metadata": { "home": { "v": 1 }, "title_manual": true, "surface": "home" } })
    );
    let told = send["options"]["system_prompt"].as_str().unwrap();
    assert!(told.contains("iii call cockpit::dashboard::look"), "{told}");
    assert!(told.contains(&claude.session_id), "{told}");
    // Without an effort the one of the message before would stay.
    assert_eq!(send["options"]["provider_options"], json!({}));
}

/// The model for new chats is for the next one: under way, a chat keeps its own.
#[tokio::test]
async fn a_chat_keeps_the_model_it_began_with() {
    let (_, engine, chats) = world();
    let first = get(&chats).await;
    engine.says("harness::chat-settings::get", starts_with("openai::gpt-6"));
    // No message yet: it begins with what new chats begin with now.
    engine.says("session::get", Value::Null);
    let chat = get(&chats).await;
    assert_eq!(chat.who.model.as_deref(), Some("gpt-6"));

    engine.says("session::get", begun(&first));
    let chat = get(&chats).await;
    assert_eq!((&chat.who, &chat.send), (&first.who, &first.send));
    // Also when nobody has a model for new chats any more.
    let none = json!({ "default_model": null });
    engine.says("harness::chat-settings::get", none);
    assert_eq!(get(&chats).await.problem, None);
    // What the person chooses in it wins.
    let chat = chats.set(chosen("claude-haiku-5-5")).await.unwrap();
    assert_eq!(chat.who.model.as_deref(), Some("claude-haiku-5-5"));
}

/// A model leaves the engine: the chat that began with it would fail until
/// another began, also with a good model for new chats.
#[tokio::test]
async fn a_chat_whose_model_is_gone_goes_on_with_the_one_for_new_chats() {
    const OLD: &str = "anthropic::claude-opus-5-6";
    const NEW: &str = "openai::gpt-6";
    // What their providers list besides.
    const OTHERS: [&str; 2] = ["anthropic::claude-sonnet-5-6", "openai::gpt-6-mini"];
    let (_, engine, chats) = world();
    let first = get(&chats).await;
    engine.says("session::get", begun(&first));
    engine.says("harness::chat-settings::get", starts_with(NEW));

    // Its own is there, or nobody can say that it is not.
    let own = json!(first.send);
    engine.says("harness::harnesses::models", models(&[OLD, NEW]));
    assert_eq!(json!(get(&chats).await.send), own);
    for unsaid in [Ok(models(&[])), Err(Error::Timeout)] {
        engine.answers("harness::harnesses::models", unsaid);
        assert_eq!(json!(get(&chats).await.send), own);
        assert_eq!(check(&chats).await, None);
    }

    // It is gone. Unasked too, as every answer has what is sent.
    let now = models(&[NEW, OTHERS[0], OTHERS[1]]);
    engine.says("harness::harnesses::models", now.clone());
    let chat = get(&chats).await;
    assert_eq!(chat.session_id, first.session_id);
    assert_eq!(chat.who.model.as_deref(), Some("gpt-6"));
    assert_eq!(chat.send.provider.as_deref(), Some("openai"));
    assert_eq!(chat.send.options["reasoning"], "lowest", "and its effort");
    assert_eq!(check(&chats).await, None);

    // Its own is listed again: it goes back.
    engine.says("harness::harnesses::models", models(&[OLD, NEW]));
    assert_eq!(json!(get(&chats).await.send), own);

    // The one for new chats is no better: it stays, and the person is told.
    engine.says("harness::harnesses::models", models(&OTHERS));
    let chat = chats.get(checked()).await.unwrap();
    assert_eq!(json!(chat.send), own);
    let problem = chat.problem.unwrap();
    assert_eq!(problem.code, "model_gone");
    assert!(problem.message.contains("claude-opus-5-6"), "{problem:?}");

    // One that the person chose is never changed for them.
    engine.says("harness::harnesses::models", now);
    chats.set(chosen("claude-haiku-5-5")).await.unwrap();
    let chat = chats.get(checked()).await.unwrap();
    assert_eq!(chat.who.model.as_deref(), Some("claude-haiku-5-5"));
    assert_eq!(chat.problem.unwrap().code, "model_gone");
}

/// Nobody could ask it then, whatever the other providers list.
#[tokio::test]
async fn a_model_whose_own_provider_lists_nothing_is_not_said_to_be_gone() {
    let (_, engine, chats) = world();
    let first = get(&chats).await;
    engine.says("session::get", begun(&first));
    engine.says("harness::chat-settings::get", starts_with("openai::gpt-6"));
    engine.says("harness::harnesses::models", models(&["openai::gpt-6"]));
    let chat = chats.get(checked()).await.unwrap();
    assert_eq!((json!(chat.send), chat.problem), (json!(first.send), None));

    chats.set(chosen("claude-haiku-5-5")).await.unwrap();
    assert_eq!(check(&chats).await, None);
}

/// The bar of the Dashboard waits for the answer: what can be asked together
/// is.
#[tokio::test(start_paused = true)]
async fn nobody_waits_long_for_a_worker_that_does_not_answer() {
    const MODELS: &str = "harness::harnesses::models";
    const HARNESS: [&str; 4] = [
        MODELS,
        "harness::harnesses::list",
        "harness::chat-settings::get",
        "harness::limits::get",
    ];
    let (_, engine, chats) = world();
    let first = get(&chats).await;
    engine.says("session::get", begun(&first));
    engine.says("harness::chat-settings::get", starts_with("openai::gpt-6"));
    let waited = async |request: GetRequest| {
        let asked = Instant::now();
        chats.get(request).await.unwrap();
        asked.elapsed()
    };
    let freeze = |ids: &[&'static str]| *engine.frozen.lock().unwrap() = ids.to_vec();
    let most = Duration::from_secs(4);

    freeze(&[MODELS]);
    assert_eq!(waited(GetRequest::default()).await, Duration::from_secs(1));
    assert!(waited(checked()).await < most);
    freeze(&[MODELS, "session::get"]);
    assert!(waited(checked()).await < most);
    freeze(&HARNESS);
    assert!(waited(checked()).await < most);

    // Also where the person let one run that nothing holds, with a model.
    freeze(&[]);
    let mut list = harnesses("ready");
    list["harnesses"][1]["capabilities"]["limits"] = json!(false);
    engine.says("harness::harnesses::list", list);
    let mut request = run_by("claude-code");
    request.who.as_mut().unwrap().model = Some("claude-haiku-5-5".into());
    let chat = chats.set(request).await.unwrap();
    assert_eq!(chat.send.options["functions"]["unheld"], true);
    freeze(&HARNESS);
    assert!(waited(checked()).await < most);
}

/// The text is told once, as the chat starts, and what it may do can change.
#[tokio::test]
async fn what_it_may_do_is_in_the_policy_and_not_in_the_text() {
    let (_, _, chats) = world();
    let before = get(&chats).await.send.options;
    let set = chats.set(may(json!({ "arrange": "never", "spend": "never" })));
    let after = set.await.unwrap().send.options;
    assert_eq!(before["system_prompt"], after["system_prompt"]);
    assert_ne!(before["functions"], after["functions"]);
    let denied = after["functions"]["deny"].as_array().unwrap();
    assert!(denied.contains(&json!("cockpit::dashboard::apply")));
}

#[tokio::test]
async fn a_choice_that_cannot_be_is_refused_and_nothing_changes() {
    let (store, engine, chats) = world();
    get(&chats).await;
    let mut refused = vec![may(json!({ "spend": "self" }))];
    refused.push(SetRequest {
        talk: Some(Talk {
            pause_after_secs: 0,
            voice: None,
        }),
        ..SetRequest::default()
    });
    for harness in ["", "Claude Code", "iii/x", &"x".repeat(65)] {
        refused.push(run_by(harness));
    }
    for who in [
        // The effort is the picker's; a policy or a prompt is not.
        json!({ "harness": "iii", "options": { "functions": { "allow": ["*"] } } }),
        json!({ "harness": "iii", "options": { "system_prompt": "You may do all" } }),
        json!({ "harness": "iii", "options": { "thinking_level": "x".repeat(5000) } }),
        json!({ "harness": "iii", "model": "a\nb" }),
        json!({ "harness": "iii", "provider": "openai" }),
    ] {
        refused.push(SetRequest {
            who: Some(serde_json::from_value(who).unwrap()),
            ..SetRequest::default()
        });
    }
    for request in refused {
        let said = format!("{request:?}");
        assert_eq!(
            code(chats.set(request).await),
            "COCKPIT_BAD_CHOICE",
            "{said}"
        );
    }
    let stale = SetRequest {
        if_rev: Some(7),
        ..run_by("claude-code")
    };
    assert_eq!(code(chats.set(stale).await), "COCKPIT_STALE");
    assert_eq!((store.writes(), engine.told()), (1, vec![]));
}

#[tokio::test]
async fn what_stands_in_the_way_is_said_and_nothing_is_chosen_for_the_person() {
    let (_, engine, chats) = world();
    let problem = |code: &str, way_out: &str| Some((code.to_string(), way_out.to_string()));
    assert_eq!(check(&chats).await, None);

    // The model for new chats is gone. Nobody chose it for this one, and it
    // fails just the same.
    let others = models(&["anthropic::claude-sonnet-5-6"]);
    engine.says("harness::harnesses::models", others);
    let chat = chats.get(checked()).await.unwrap();
    let said = chat.problem.unwrap();
    assert_eq!(
        (said.code.as_str(), said.way_out.as_str()),
        ("model_gone", "who")
    );
    assert!(said.message.contains("claude-opus-5-6"), "{said:?}");
    engine.answers("harness::harnesses::models", Err(absent()));

    // Without a model for new chats the person picks one, also unasked.
    engine.says(
        "harness::chat-settings::get",
        json!({ "default_model": null }),
    );
    assert_eq!(get(&chats).await.problem.unwrap().code, "no_model");

    let mut request = run_by("claude-code");
    request.who.as_mut().unwrap().model = Some("claude-haiku-5-5".into());
    chats.set(request).await.unwrap();
    // Its models are not told, which says nothing against this one.
    assert_eq!(check(&chats).await, None);
    let has = |id: &str| engine.says("harness::harnesses::models", models(&[id]));
    has("claude-code::claude-haiku-5-5");
    assert_eq!(check(&chats).await, None);
    has("claude-code::claude-opus-5-6");
    assert_eq!(check(&chats).await, problem("model_gone", "who"));
    assert_eq!(
        engine.asked("harness::harnesses::models").last().unwrap(),
        &json!({ "harness": "claude-code" })
    );

    for (state, is) in [
        ("sign_in", problem("sign_in", "sign_in")),
        ("install", problem("install", "install")),
        ("soon", problem("harness_gone", "who")),
    ] {
        engine.says("harness::harnesses::list", harnesses(state));
        assert_eq!(check(&chats).await, is);
    }
    let chat = chats.get(checked()).await.unwrap();
    let said = chat.problem.unwrap().message;
    assert!(said.contains("Run `claude` and sign in"), "{said}");
    assert_eq!(chat.who.model.as_deref(), Some("claude-haiku-5-5"));

    chats.set(run_by("acp-gemini")).await.unwrap();
    assert_eq!(check(&chats).await, problem("harness_gone", "who"));
    let chat = chats.get(checked()).await.unwrap();
    let said = chat.problem.unwrap().message;
    assert!(
        said.starts_with("Gemini is not on this engine now."),
        "{said}"
    );
    // Too slow to say is not gone.
    engine.answers("harness::harnesses::list", Err(Error::Timeout));
    assert_eq!(check(&chats).await, None);
    engine.answers("harness::harnesses::list", Err(absent()));
    assert_eq!(check(&chats).await, problem("harness_gone", "who"));
}

/// The list, with a Claude Code of which nobody says yet whether it `holds`.
fn claude(state: &str, holds: bool) -> Value {
    let mut list = harnesses(state);
    list["harnesses"][1]["capabilities"]["limits"] = json!(holds);
    list
}

fn word(chat: &Chat) -> Option<bool> {
    chat.send.options["functions"]
        .get("unheld")
        .map(|word| word.as_bool().unwrap())
}

/// What a harness may do without asking anybody is the person's yes, given on a
/// screen that said so, and never what this worker reads today.
#[tokio::test]
async fn a_harness_that_stops_holding_the_lines_waits_for_the_person_to_choose_it_again() {
    let (_, engine, chats) = world();
    let first = chats.set(run_by("claude-code")).await.unwrap();
    assert_eq!(word(&first), None);
    engine.told();

    // An older worker was put back.
    engine.says("harness::harnesses::list", claude("ready", false));
    let chat = chats.get(checked()).await.unwrap();
    assert_eq!(word(&chat), None);
    let problem = chat.problem.unwrap();
    assert_eq!((&*problem.code, &*problem.way_out), ("not_held", "who"));
    assert!(problem.message.starts_with("Nothing holds Claude Code"));
    assert!(problem.message.contains("Update its worker, or choose it"));
    let mut why = claude("ready", false);
    why["harnesses"][1]["limits_detail"] = json!("Your rule lets it.");
    engine.says("harness::harnesses::list", why);
    let problem = chats.get(checked()).await.unwrap().problem.unwrap();
    assert_eq!(problem.code, "not_held");
    let message = problem.message;
    assert!(message.contains("Your rule lets it. Change that, or choose it"));
    // Another line, or a call, is no yes to that.
    let line = chats.set(may(json!({ "act": "never" }))).await.unwrap();
    assert_eq!(word(&line), None);

    let yes = chats.set(run_by("claude-code")).await.unwrap();
    assert_eq!(word(&yes), Some(true));
    assert_eq!(yes.session_id, first.session_id);
    assert_eq!(check(&chats).await, None);
    let line = chats.set(may(json!({ "act": "ask" }))).await.unwrap();
    assert_eq!(word(&line), Some(true));
    let again = chats.fresh(FreshRequest::default()).await.unwrap();
    assert_eq!(word(&again), Some(true));
    let rev = first.rev;
    let told = [(1, "may"), (2, "who"), (3, "may"), (4, "fresh")];
    assert_eq!(engine.told(), told.map(|(n, why)| (rev + n, why.into())));

    // It holds them again: the next time that it does not is seen too.
    engine.says("harness::harnesses::list", claude("ready", true));
    assert_eq!(word(&get(&chats).await), Some(true), "nobody looked");
    let held = chats.get(checked()).await.unwrap();
    assert_eq!((word(&held), held.rev), (None, rev + 5));
    assert_eq!(engine.told(), [(rev + 5, "who".to_string())]);
    engine.says("harness::harnesses::list", claude("ready", false));
    assert_eq!(check(&chats).await.unwrap().0, "not_held");

    // Whoever talks to one that asks nobody is told so.
    engine.says("voice::talk::start", takes("conversation"));
    engine.says("harness::side-chat::said", takes("own"));
    let refused = chats.call(String::new()).await.unwrap_err();
    assert_eq!(refused.data.unwrap()["problem"]["code"], "not_held");
    chats.set(run_by("claude-code")).await.unwrap();
    let call = chats.call(String::new()).await.unwrap();
    assert!(call.conversation.acts_alone);
    assert_eq!(call.conversation.send.options["functions"]["unheld"], true);

    // Of iii there is nothing to know.
    let own = chats.set(run_by("iii")).await.unwrap();
    assert_eq!((word(&own), check(&chats).await), (None, None));
}

/// One whose worker is away, or starts, neither holds the lines nor does not.
#[tokio::test]
async fn while_nobody_can_say_what_holds_a_harness_nothing_is_kept_or_taken_back() {
    let mut without = harnesses("ready");
    without["harnesses"].as_array_mut().unwrap().pop();
    let away = [
        (Ok(without), Some("harness_gone")),
        (Ok(claude("soon", false)), Some("harness_gone")),
        (Ok(claude("soon", true)), Some("harness_gone")),
        (Err(Error::Timeout), None),
        (Err(absent()), Some("harness_gone")),
    ];
    for (list, problem) in away {
        for known in [false, true] {
            let (_, engine, chats) = world();
            engine.says("harness::harnesses::list", claude("ready", !known));
            let before = chats.set(run_by("claude-code")).await.unwrap();
            let had = known.then_some(true);
            assert_eq!(word(&before), had);
            engine.told();
            let list = match &list {
                Ok(list) => Ok(list.clone()),
                Err(Error::Timeout) => Err(Error::Timeout),
                Err(_) => Err(absent()),
            };
            engine.answers("harness::harnesses::list", list);
            let chat = chats.get(checked()).await.unwrap();
            assert_eq!(word(&chat), had);
            assert_eq!(chat.problem.map(|problem| problem.code).as_deref(), problem);
            let chat = chats.set(run_by("claude-code")).await.unwrap();
            assert_eq!((word(&chat), chat.rev), (had, before.rev));
            assert_eq!(engine.told(), []);
            // Chosen while nobody can say, it has no word.
            chats.set(run_by("iii")).await.unwrap();
            let chat = chats.set(run_by("claude-code")).await.unwrap();
            assert_eq!(word(&chat), None);
        }
    }
}

#[tokio::test]
async fn the_app_is_handed_the_call_that_keeps_by_itself_true() {
    let (_, engine, chats) = world();
    assert_eq!(get(&chats).await.gate, None, "no approval-gate here");
    engine.says("approval::get-settings", json!({}));
    assert_eq!(get(&chats).await.gate, Some(Gate::Old { old: true }));
    engine.says("approval::let-through", json!({}));
    let chat = get(&chats).await;
    let Some(Gate::Call {
        function_id,
        payload,
    }) = chat.gate
    else {
        panic!("{:?}", chat.gate);
    };
    assert_eq!(function_id, "approval::let-through");
    assert_eq!(
        payload,
        json!({ "session_id": chat.session_id, "limits": true })
    );

    // What another harness runs never meets the gate.
    let claude = chats.set(run_by("claude-code")).await.unwrap();
    assert_eq!(claude.gate, None);
}

/// A function, as the engine tells of one that takes `field`.
fn takes(field: &str) -> Value {
    json!({ "request_schema": { "properties": { "session_id": {}, field: {} } } })
}

#[tokio::test]
async fn a_call_is_handed_the_chat_whole_and_as_it_was_chosen() {
    let (_, engine, chats) = world();
    engine.says("voice::talk::start", takes("conversation"));
    engine.says("harness::side-chat::said", takes("own"));
    chats.set(run_by("claude-code")).await.unwrap();
    let talk = SetRequest {
        talk: Some(Talk {
            pause_after_secs: 180,
            voice: Some("verse".into()),
        }),
        ..SetRequest::default()
    };
    let chat = chats.set(talk).await.unwrap();
    let call = chats
        .call("The Dashboard, revision 3.".into())
        .await
        .unwrap();
    assert_eq!(
        json!(call),
        json!({
            "session_id": chat.session_id,
            "conversation": {
                "send": chat.send,
                "brief": "The Dashboard, revision 3.",
                "about": "what the Dashboard shows and the titles of the chats that work or wait for you",
                "name": "the Dashboard",
                "harness_name": "Claude Code",
                "acts_alone": false,
            },
            "pause_after_secs": 180,
            "voice": "verse",
        })
    );
    // As much as the person lets it do is what anybody near the microphone can.
    let acts = SetRequest {
        may: Some(SomeLines {
            act: Some(May::Itself),
            ..SomeLines::default()
        }),
        ..SetRequest::default()
    };
    chats.set(acts).await.unwrap();
    let call = chats
        .call("The Dashboard, revision 3.".into())
        .await
        .unwrap();
    assert!(call.conversation.acts_alone);
}

/// Before the person is asked for a yes that costs money.
#[tokio::test]
async fn a_call_that_would_come_to_nothing_is_refused_with_what_to_do() {
    let (_, engine, chats) = world();
    let refused = async || chats.call("Dashboard".into()).await.expect_err("a refusal");
    let told = |refusal: &Refusal| {
        (
            refusal.code,
            refusal.data.clone().unwrap()["worker"].clone(),
        )
    };
    engine.says("harness::side-chat::said", takes("own"));
    assert_eq!(
        told(&refused().await),
        ("COCKPIT_TALK_MISSING", json!("voice"))
    );
    // One from before there were calls is there, and says so.
    engine.says("voice::transcribe", json!({}));
    assert_eq!(told(&refused().await), ("COCKPIT_TALK_OLD", json!("voice")));
    engine.says("voice::talk::start", takes("language"));
    let old = refused().await;
    assert_eq!(told(&old), ("COCKPIT_TALK_OLD", json!("voice")));
    assert!(
        old.message.contains("Update the voice worker"),
        "{}",
        old.message
    );
    engine.says("voice::talk::start", takes("conversation"));
    engine.says("harness::side-chat::said", takes("session_id"));
    assert_eq!(
        told(&refused().await),
        ("COCKPIT_TALK_OLD", json!("harness"))
    );
    engine.answers("harness::side-chat::said", Err(remote("NOT_FOUND", "")));
    engine.says("harness::send", json!({}));
    assert_eq!(
        told(&refused().await),
        ("COCKPIT_TALK_OLD", json!("harness"))
    );
    engine.answers("harness::send", Err(remote("NOT_FOUND", "")));
    let missing = ("COCKPIT_TALK_MISSING", json!("harness"));
    assert_eq!(told(&refused().await), missing);
    engine.says("harness::side-chat::said", takes("own"));

    // The chat itself could not answer.
    chats.set(run_by("claude-code")).await.unwrap();
    engine.says("harness::harnesses::list", harnesses("sign_in"));
    let refusal = refused().await;
    assert_eq!(refusal.code, "COCKPIT_HARNESS_UNAVAILABLE");
    assert_eq!(refusal.data.unwrap()["problem"]["way_out"], "sign_in");

    // The same with a model that nobody chose.
    chats.set(run_by("iii")).await.unwrap();
    let others = models(&["anthropic::claude-sonnet-5-6"]);
    engine.says("harness::harnesses::models", others);
    let refusal = refused().await;
    assert_eq!(refusal.data.unwrap()["problem"]["code"], "model_gone");

    // An engine that doesn't say in time stops nobody.
    engine.answers("harness::harnesses::models", Err(Error::Timeout));
    engine.answers("voice::talk::start", Err(Error::Timeout));
    chats.call("Dashboard".into()).await.unwrap();
}

#[tokio::test]
async fn what_is_always_allowed_is_counted_and_can_be_forgotten() {
    let (store, engine, chats) = world();
    let kept = json!({ "limited": true, "always": ["web::fetch", "session::messages"] });
    engine.says("harness::limits::get", kept);
    let chat = get(&chats).await;
    assert_eq!(chat.always, 2);
    let forget = || SetRequest {
        forget_always: Some(true),
        ..SetRequest::default()
    };
    // Refused, so nothing of it is done.
    engine.says("harness::limits::forget", json!({ "forgotten": 2 }));
    let stale = SetRequest {
        if_rev: Some(7),
        ..forget()
    };
    assert_eq!(code(chats.set(stale).await), "COCKPIT_STALE");
    store.goes_away();
    let away = chats.set(forget()).await;
    assert_eq!(code(away), "COCKPIT_STATE_UNAVAILABLE");
    store.comes_back(false);
    assert_eq!(engine.asked("harness::limits::forget"), [] as [Value; 0]);
    // The harness did not do it: nobody is told that it is done.
    engine.answers("harness::limits::forget", Err(Error::Timeout));
    assert_eq!(
        code(chats.set(forget()).await),
        "COCKPIT_HARNESS_UNAVAILABLE"
    );
    assert_eq!(engine.told(), []);
    engine.says("harness::limits::forget", json!({ "forgotten": 2 }));
    engine.says(
        "harness::limits::get",
        json!({ "limited": true, "always": [] }),
    );
    let after = chats.set(forget()).await.unwrap();
    assert_eq!((after.always, &after.session_id), (0, &chat.session_id));
    assert_eq!(engine.told(), [(2, "always".to_string())]);
    let own = json!({ "session_id": chat.session_id });
    assert_eq!(engine.asked("harness::limits::forget"), [own.clone(), own]);
}

#[tokio::test]
async fn a_deleted_chat_is_followed_by_another_only_when_it_is_gone() {
    let (_, engine, chats) = world();
    let first = get(&chats).await.session_id;
    engine.says("session::get", Value::Null);
    chats.deleted("s-1").await.unwrap();
    assert_eq!(get(&chats).await.session_id, first, "another chat's");
    // Whoever says so, it is there.
    engine.says("session::get", json!({ "meta": { "session_id": first } }));
    chats.deleted(&first).await.unwrap();
    // Nobody can tell.
    for answer in [Err(absent()), Err(Error::Timeout)] {
        engine.answers("session::get", answer);
        chats.deleted(&first).await.unwrap();
    }
    assert_eq!(get(&chats).await.session_id, first);
    engine.says("session::get", Value::Null);
    chats.deleted(&first).await.unwrap();
    let next = get(&chats).await.session_id;
    assert_ne!(next, first);
    assert_eq!(engine.told(), [(2, "fresh".to_string())]);
    // Told twice, it is done once.
    chats.deleted(&first).await.unwrap();
    assert_eq!(get(&chats).await.session_id, next);
}

#[tokio::test]
async fn without_state_it_is_read_from_memory_and_not_changed() {
    let (store, engine, chats) = world();
    store.goes_away();
    assert_eq!(
        code(chats.get(GetRequest::default()).await),
        "COCKPIT_STATE_UNAVAILABLE",
        "nothing is made up"
    );
    store.comes_back(false);
    let first = get(&chats).await;
    store.goes_away();
    assert_eq!(get(&chats).await.session_id, first.session_id);
    for request in [run_by("claude-code"), may(json!({ "act": "never" }))] {
        assert_eq!(code(chats.set(request).await), "COCKPIT_STATE_UNAVAILABLE");
    }
    let fresh = chats.fresh(FreshRequest::default()).await;
    assert_eq!(code(fresh), "COCKPIT_STATE_UNAVAILABLE");
    assert_eq!(engine.told(), []);

    // An answer that is lost on the way: it is done once, and told.
    store.comes_back(false);
    store.fails([Fault::Unheard]);
    let next = chats.fresh(FreshRequest::default()).await.unwrap();
    assert_eq!(next.rev, 2);
    assert_eq!(engine.told(), [(2, "fresh".to_string())]);
    assert_eq!(get(&chats).await.session_id, next.session_id);
}

#[tokio::test]
async fn a_record_that_cannot_be_read_starts_again_and_a_newer_one_is_left_alone() {
    let (store, _, chats) = world();
    let at = "cockpit_chat/chat";
    // As it comes, it acts on nothing without asking.
    store.put(
        at,
        json!({ "v": 1, "rev": 8, "session_id": 5, "may": "all" }),
    );
    let chat = get(&chats).await;
    assert_eq!((chat.rev, chat.may.act), (9, May::Ask));

    let mut newer = store.records()[at].clone();
    newer["later"] = json!({ "kept": true });
    store.put(at, newer.clone());
    chats.set(may(json!({ "act": "never" }))).await.unwrap();
    assert_eq!(store.records()[at]["later"], json!({ "kept": true }));

    newer["v"] = json!(2);
    store.put(at, newer.clone());
    let refused = chats.set(may(json!({ "act": "self" }))).await;
    assert_eq!(code(refused), "COCKPIT_STATE_UNAVAILABLE");
    assert_eq!(store.records()[at], newer);
}

/// `cockpit::dashboard::look`'s end.
#[tokio::test]
async fn now_is_told_when_both_answer_and_asks_for_no_more_than_it_shows() {
    let (_, engine, _) = world();
    let text = async || now::text(engine.as_ref(), &["home-1"], 60_000).await;
    assert_eq!(text().await, "");
    engine.says(
        "harness::needs-you::list",
        json!({ "items": [], "revision": 1 }),
    );
    assert_eq!(text().await, "", "half of it would say that nobody waits");
    let working = json!({ "sessions": [
        { "session_id": "s-1", "title": "Refunds", "harness": "claude-code", "updated_at": 1 },
        { "session_id": "home-1", "title": "Dashboard", "updated_at": 1 },
    ] });
    engine.says("session::list", working);
    let said = text().await;
    assert!(
        said.contains("\"Refunds\" (claude-code, id s-1) is working"),
        "{said}"
    );
    assert!(!said.contains("home-1"), "{said}");
    let asked = engine.asked("session::list");
    assert_eq!(asked[0]["roots"], true);
    assert_eq!(asked[0]["side_chats"], false);
}
