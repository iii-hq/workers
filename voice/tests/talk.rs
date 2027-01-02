//! A real-time talk, from the app's microphone to the model that talks and
//! back, with the side chat's agent in between. The real `voice` binary runs
//! against a loopback engine that plays the harness, llm-router and its two
//! streams. No service is called, and none could be.

#![cfg(unix)]

use std::collections::HashMap;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

const SIDE_CHAT: &str = "s_side";
const APP: &str = "app::talk";
/// The opening of the conversation. Spelled only here.
const DIGEST: &str = "They fix the login of the Acme shop.";

type Socket = WebSocketStream<TcpStream>;

#[derive(Default)]
struct Seen {
    registered: Vec<String>,
    observers: Vec<Value>,
    /// What each function was asked, in order.
    asked: Vec<(String, Value)>,
    answers: Vec<Value>,
    waits: Vec<Value>,
    /// The state of the provider, and who looks things up.
    provider: Option<Value>,
    consult: Value,
    /// The call of `router::talk` that goes on.
    talk: Option<Value>,
    /// It fails at once with this.
    refuses: Option<&'static str>,
    /// Voice chat is switched off.
    is_off: bool,
    /// By name and direction.
    channels: HashMap<String, Socket>,
}

impl Seen {
    fn asked(&self, function_id: &str) -> Vec<Value> {
        let of = self.asked.iter().filter(|(id, _)| id == function_id);
        of.map(|(_, data)| data.clone()).collect()
    }
}

struct Engine {
    url: String,
    seen: Arc<Mutex<Seen>>,
    to_worker: mpsc::UnboundedSender<Value>,
}

fn text(frame: &Value) -> WsMessage {
    WsMessage::Text(frame.to_string().into())
}

impl Engine {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (to_worker, from_test) = mpsc::unbounded_channel::<Value>();
        let seen = Arc::new(Mutex::new(Seen {
            provider: Some(
                json!({ "provider": "openai", "name": "OpenAI", "state": "ready",
                "model": "gpt-live-1.2",
                "models": [{ "id": "gpt-live-1.2", "name": "GPT-Live 1.2",
                    "usd_per_minute": 0.05 }],
                "voice": "marin",
                "voices": [{ "id": "marin", "name": "Marin", "language": "en" },
                    { "id": "bossa", "name": "Bossa", "language": "pt-BR" }] }),
            ),
            consult: json!({ "model": "gpt-6-luna", "provider": "openai", "is_default": true,
                "available": true, "needs_yes": true, "harness": "claude-code",
                "harness_name": "Claude Code" }),
            ..Seen::default()
        }));
        let shared = seen.clone();
        tokio::spawn(async move {
            let mut from_test = Some(from_test);
            while let Ok((tcp, _)) = listener.accept().await {
                let mut uri = String::new();
                #[allow(clippy::result_large_err)]
                let look = |request: &Request, response: Response| {
                    uri = request.uri().to_string();
                    Ok(response)
                };
                let ws = tokio_tungstenite::accept_hdr_async(tcp, look).await;
                let Ok(ws) = ws else { continue };
                if let Some((_, channel)) = uri.split_once("/ws/channels/") {
                    let (name, query) = channel.split_once('?').unwrap();
                    let direction = query.split("dir=").nth(1).unwrap();
                    let end = format!("{name} {direction}");
                    shared.lock().unwrap().channels.insert(end, ws);
                } else if let Some(from_test) = from_test.take() {
                    tokio::spawn(serve(ws, from_test, shared.clone()));
                }
            }
        });
        Self {
            url,
            seen,
            to_worker,
        }
    }

    async fn until<T>(&self, what: &str, look: impl Fn(&mut Seen) -> Option<T>) -> T {
        for _ in 0..600 {
            if let Some(found) = look(&mut self.seen.lock().unwrap()) {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let seen = self.seen.lock().unwrap();
        panic!("{what} never came: {:?}", seen.asked);
    }

    async fn ask(&self, function_id: &str, data: Value) -> Value {
        self.ask_as("ide-android-1a2b-3c4d5e6f", function_id, data)
            .await
    }

    /// As the engine hands over a call of the connection `name`.
    async fn ask_as(&self, name: &str, function_id: &str, data: Value) -> Value {
        let id = uuid::Uuid::new_v4().to_string();
        let call = json!({ "type": "invokefunction", "invocation_id": id,
            "function_id": function_id, "data": data,
            "caller": { "worker_name": name } });
        self.to_worker.send(call).unwrap();
        self.until(function_id, |seen| {
            let mut answers = seen.answers.iter();
            answers.find(|a| a["invocation_id"] == id).cloned()
        })
        .await
    }

    async fn call(&self, function_id: &str, data: Value) -> Value {
        let answer = self.ask(function_id, data).await;
        assert!(answer["error"].is_null(), "{function_id}: {answer}");
        answer["result"].clone()
    }

    /// Why a call was refused: the object an app acts on.
    async fn refused(&self, function_id: &str, data: Value) -> Value {
        let answer = self.ask(function_id, data).await;
        let message = answer["error"]["message"].as_str().unwrap_or_default();
        let object = message.find('{').map(|at| &message[at..]);
        object
            .and_then(|object| serde_json::from_str(object).ok())
            .unwrap_or_else(|| panic!("{function_id} was to refuse: {answer}"))
    }

    /// The next event of the app that `look` finds something in.
    async fn event<T>(&self, what: &str, look: impl Fn(&Value) -> Option<T>) -> T {
        self.until(what, |seen| seen.asked(APP).iter().find_map(&look))
            .await
    }

    /// An event of the harness, as iii delivers it to whoever observes it.
    async fn tells(&self, function_id: &str, event: Value) {
        let observer_id = self
            .until(&format!("an observer of {function_id}"), |seen| {
                let mut observers = seen.observers.iter().rev();
                let observer = observers.find(|o| o["source"]["function_id"] == function_id);
                observer.map(|observer| observer["id"].clone())
            })
            .await;
        let delivery = json!({ "type": "invokefunction", "function_id": "voice::talk::deliver",
            "data": { "function_id": function_id, "output": event },
            "activation": { "observer_id": observer_id, "activation_id": "a_1" } });
        self.to_worker.send(delivery).unwrap();
    }

    /// The provider's ends of the talk's two streams.
    async fn talker(&self) -> Talker {
        let talk = self.until("router::talk", |seen| seen.talk.take()).await;
        let mut ends = Vec::new();
        for (stream, direction) in [("input", "write"), ("output", "read")] {
            // Whoever reads here is where the worker writes.
            let id = talk["data"][stream]["channel_id"].as_str().unwrap();
            let end = format!("{id} {direction}");
            let open = self.until(&end, |seen| seen.channels.remove(&end));
            ends.push(if direction == "read" {
                Some(open.await)
            } else {
                None
            });
        }
        let mut talker = Talker {
            talk,
            hears: None,
            says: ends.pop().flatten().unwrap(),
        };
        talker.says(json!({ "type": "started" })).await;
        talker
    }

    async fn start_a_talk(&self) -> (Value, Talker) {
        self.start_a_talk_with(start()).await
    }

    async fn start_a_talk_with(&self, start: Value) -> (Value, Talker) {
        let start = self.ask("voice::talk::start", start);
        let talker = async { self.talker().await };
        let (started, talker) = tokio::join!(start, talker);
        assert!(started["error"].is_null(), "{started}");
        (started["result"].clone(), talker)
    }
}

async fn serve(
    mut ws: Socket,
    mut from_test: mpsc::UnboundedReceiver<Value>,
    seen: Arc<Mutex<Seen>>,
) {
    let hello = json!({ "type": "workerregistered", "worker_id": "voice-test",
        "features": ["observe.v1", "observe.v2"] });
    ws.send(text(&hello)).await.unwrap();
    loop {
        let frame = tokio::select! {
            Some(outbound) = from_test.recv() => {
                let _ = ws.send(text(&outbound)).await;
                continue;
            }
            frame = ws.next() => frame,
        };
        let Some(Ok(frame)) = frame else { return };
        let Ok(frame) = serde_json::from_slice::<Value>(&frame.into_data()) else {
            continue;
        };
        let answer = seen.lock().unwrap().read(frame);
        if let Some(answer) = answer {
            let _ = ws.send(text(&answer)).await;
        }
    }
}

impl Seen {
    fn read(&mut self, frame: Value) -> Option<Value> {
        match frame["type"].as_str()? {
            "registerfunction" => {
                self.registered.push(frame["id"].as_str()?.to_string());
                None
            }
            "observe" => {
                self.observers.push(frame.clone());
                Some(json!({ "type": "observeresult", "id": frame["id"], "state": "active" }))
            }
            "unobserve" => {
                self.observers.retain(|it| it["id"] != frame["id"]);
                Some(json!({ "type": "observerstatechanged", "id": frame["id"],
                    "state": "disposed" }))
            }
            "invocationresult" => {
                self.answers.push(frame);
                None
            }
            "invokefunction" => {
                let id = frame["function_id"].as_str()?;
                self.asked.push((id.to_string(), frame["data"].clone()));
                let mut answer = json!({ "type": "invocationresult",
                    "invocation_id": frame["invocation_id"], "function_id": id });
                match (id, self.refuses) {
                    ("router::talk", None) => {
                        // It answers when the talk ends.
                        self.talk = Some(frame);
                        return None;
                    }
                    ("router::talk", Some(why)) => {
                        answer["error"] = json!({ "code": "invocation_failed", "message": why });
                    }
                    _ => answer["result"] = self.answer(id),
                }
                frame["invocation_id"].is_string().then_some(answer)
            }
            _ => None,
        }
    }

    fn answer(&self, id: &str) -> Value {
        let made = self.asked(id).len();
        match id {
            "engine::channels::create" => {
                let end = |direction: &str| {
                    json!({ "channel_id": format!("ch-{made}"), "access_key": "k",
                        "direction": direction })
                };
                json!({ "writer": end("write"), "reader": end("read") })
            }
            "router::talk::options" => {
                json!({ "providers": self.provider.iter().collect::<Vec<_>>() })
            }
            "harness::side-chat::consult" => self.consult.clone(),
            "harness::side-chat::digest" if made == 1 => {
                json!({ "text": DIGEST, "waits_for_person": false, "harness_name": "Claude Code",
                    "position": { "n": 2, "entry_id": "e_2" } })
            }
            "harness::side-chat::digest" => json!({ "waits_for_person": false }),
            "harness::side-chat::said" => json!({ "written": true }),
            "harness::side-chat::settle" => json!({ "settled": true }),
            "session::messages-tail" => json!({ "messages": [] }),
            "harness::needs-you::list" => json!({ "items": self.waits }),
            "harness::send"
                if self.asked(id).last().unwrap()["options"]["voice"]["settles"].is_null() =>
            {
                json!({ "turn_id": format!("t_{made}"), "queued": made > 1, "merged": made == 2 })
            }
            "harness::send" => json!({ "turn_id": format!("t_{made}") }),
            _ if self.is_off => json!({ "value": { "parts": { "voice_chat": false } } }),
            _ => json!({ "value": {} }),
        }
    }
}

/// The model that talks, as its provider plays it.
struct Talker {
    talk: Value,
    hears: Option<Socket>,
    says: Socket,
}

impl Talker {
    async fn says(&mut self, message: Value) {
        self.says.send(text(&message)).await.unwrap();
    }

    /// What the worker sends it next: the stream opens with the first.
    async fn hears(&mut self, engine: &Engine) -> WsMessage {
        if self.hears.is_none() {
            let id = self.talk["data"]["input"]["channel_id"].as_str().unwrap();
            let end = format!("{id} write");
            let open = engine.until(&end, |seen| seen.channels.remove(&end));
            self.hears = Some(open.await);
        }
        loop {
            let next = self.hears.as_mut().unwrap().next();
            let next = tokio::time::timeout(Duration::from_secs(20), next).await;
            match next.expect("in time") {
                Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_))) => {}
                Some(Ok(message)) => return message,
                _ => return WsMessage::Close(None),
            }
        }
    }

    /// The next text it is told.
    async fn told(&mut self, engine: &Engine) -> Value {
        loop {
            if let WsMessage::Text(text) = self.hears(engine).await {
                return serde_json::from_str(&text).unwrap();
            }
        }
    }

    /// It hears the goodbye, and says what the talk cost.
    async fn closes(mut self, engine: &Engine) {
        while !matches!(self.hears(engine).await, WsMessage::Close(_)) {}
        let _ = self.says.close(None).await;
        let end = json!({ "type": "invocationresult", "function_id": "router::talk",
            "invocation_id": self.talk["invocation_id"],
            "result": { "provider": "openai", "model": "gpt-live-1.2", "seconds": 90.0,
                "reason": "close_requested", "confirmed": true } });
        engine.to_worker.send(end).unwrap();
    }
}

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn voice() -> (Engine, Worker, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::start().await;
    let worker = Command::new(env!("CARGO_BIN_EXE_voice"))
        .env("III_URL", &engine.url)
        .env("OTEL_ENABLED", "false")
        .env("NO_PROXY", "127.0.0.1")
        .env("HOME", dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn voice");
    let worker = Worker(worker);
    engine
        .until("the functions of voice", |seen| {
            let ready = |id| seen.registered.iter().any(|it| it == id);
            (ready("voice::talk::stop") && ready("voice::on-config-change")).then_some(())
        })
        .await;
    (engine, worker, dir)
}

fn start() -> Value {
    json!({ "session_id": SIDE_CHAT, "output_function_id": APP, "language": "pt-BR",
        "agreed": { "talk": ["openai"], "consult": ["openai"] } })
}

fn about(talk: &Value) -> Value {
    json!({ "talk_id": talk["talk_id"], "talk_token": talk["talk_token"] })
}

fn push(talk: &Value, seq: u64, pcm: &[u8]) -> Value {
    let mut push = about(talk);
    push["seq"] = json!(seq);
    push["pcm16_base64"] = json!(BASE64.encode(pcm));
    push
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_is_heard_looked_up_and_answered_aloud() {
    let (engine, _worker, _dir) = voice().await;
    let (talk, mut talker) = engine.start_a_talk().await;
    assert_eq!(talk["voice"], "bossa", "a voice of the language: {talk}");
    assert_eq!(talk["usd_per_minute"], 0.05);
    assert_eq!(talk["ends_after_silence_secs"], 60);
    assert_eq!(talk["ends_after_secs"], 1_800);
    let asked = &talker.talk["data"];
    assert_eq!(asked["provider"], "openai");
    assert_eq!(asked["voice"], "bossa");
    assert_eq!(asked["sample_rate"], 16_000);
    assert_eq!(
        asked["history"],
        json!([{ "role": "developer", "text": DIGEST }])
    );
    let told = asked["instructions"].as_str().unwrap();
    assert!(told.contains("Claude Code") && told.contains("Portuguese"));

    // The microphone, as it is.
    engine
        .call("voice::talk::push", push(&talk, 1, &[1, 0, 2, 0]))
        .await;
    let heard = talker.hears(&engine).await;
    assert_eq!(heard, WsMessage::Binary(vec![1, 0, 2, 0].into()));

    let words = json!({ "type": "heard", "text": "O que quebrou?" });
    talker.says(words).await;
    let asks = json!({ "type": "asks", "id": "item_1" });
    talker.says(asks).await;
    let sent = engine
        .until("the message", |seen| seen.asked("harness::send").pop())
        .await;
    assert_eq!(sent["session_id"], SIDE_CHAT);
    assert_eq!(sent["message"], "O que quebrou?");
    let options = &sent["options"];
    assert_eq!(
        options["voice"],
        json!({ "returnable": true, "settles": true })
    );
    assert_eq!(options["consult"], json!({ "agreed": "openai" }));
    assert_eq!(options["require_existing_session"], true);
    // They said no more: it may act.
    let settled = engine
        .until("the settle", |seen| {
            seen.asked("harness::side-chat::settle").pop()
        })
        .await;
    assert_eq!(settled["key"], sent["idempotency_key"]);

    engine
        .tells(
            "session::on-message-added",
            json!({ "entry_id": "e_t_1_0", "origin": { "turn_id": "t_1" }, "message": {
                "role": "assistant", "streaming": false,
                "content": [{ "type": "text", "text": "Foi o teste do login." }] } }),
        )
        .await;
    let told = talker.told(&engine).await;
    assert_eq!(told["type"], "tell", "{told}");
    assert_eq!(told["how"], "answer");
    assert_eq!(told["for"], "item_1");
    assert_eq!(told["text"], "Foi o teste do login.");

    // Its voice, to the app that has the talk and nobody else.
    let sound = 9_000i16.to_le_bytes().repeat(800);
    talker
        .says
        .send(WsMessage::Binary(sound.clone().into()))
        .await
        .unwrap();
    let played = engine.event("the voice", |event| {
        event["sound_base64"].as_str().map(str::to_string)
    });
    assert_eq!(played.await, BASE64.encode(&sound));
    let told = json!({ "type": "spoken", "text": "Foi o do login." });
    talker.says(told).await;
    engine
        .event("its words", |event| {
            let voice = event["line"]["who"] == "voice";
            voice.then(|| assert_eq!(event["line"]["text"], "Foi o do login."))
        })
        .await;
    let others = engine.seen.lock().unwrap().asked("voice::on-call");
    assert!(others.is_empty(), "{others:?}");

    // Something waits for a tap: what is said meanwhile goes to nobody.
    engine.seen.lock().unwrap().waits = vec![json!({ "id": "ny_1", "kind": "permission",
        "summary": "Run npm test", "session_id": SIDE_CHAT })];
    engine.tells("harness::on-needs-you", json!({})).await;
    let told = talker.told(&engine).await;
    assert!(told["text"].as_str().unwrap().contains("tap"), "{told}");
    talker.says(json!({ "type": "heard", "text": "Sim" })).await;
    talker.says(json!({ "type": "asks", "id": "item_2" })).await;
    let told = talker.told(&engine).await;
    assert_eq!(told["for"], "item_2");
    engine
        .event("the yes", |event| {
            (event["line"]["not_delivered"] == true).then(|| {
                assert_eq!(event["line"]["text"], "Sim");
                assert_eq!(event["state"], "needs-tap");
            })
        })
        .await;

    let end = engine.call("voice::talk::stop", about(&talk));
    let (end, ()) = tokio::join!(end, talker.closes(&engine));
    assert_eq!(end["reason"], "stopped");
    assert_eq!(
        end["bill"],
        json!({ "seconds": 90.0, "usd": 0.075, "settled": true })
    );
    let refused = engine
        .refused("voice::talk::push", push(&talk, 2, &[]))
        .await;
    assert_eq!(refused["code"], "talk_ended");
    assert_eq!(refused["reason"], "stopped");
    let seen = engine.seen.lock().unwrap();
    assert_eq!(seen.asked("harness::send").len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_leaves_and_nothing_is_paid_without_a_yes() {
    let (engine, _worker, _dir) = voice().await;
    let options = engine
        .call(
            "voice::talk::options",
            json!({ "session_id": SIDE_CHAT, "language": "pt-BR" }),
        )
        .await;
    assert_eq!(options["ready"], true, "{options}");
    let question = &options["question"];
    assert_eq!(question["title"], "Talk through OpenAI?");
    assert_eq!(
        question["agreed"],
        json!({ "talk": ["openai"], "consult": ["openai"] })
    );
    let with = |agreed: Value| {
        let mut start = start();
        start["agreed"] = agreed;
        start
    };
    for (agreed, missing) in [
        (json!({}), "talk"),
        (json!({ "consult": ["openai"] }), "talk"),
        (
            json!({ "talk": ["elevenlabs"], "consult": ["openai"] }),
            "talk",
        ),
        (json!({ "talk": ["openai"] }), "consult"),
    ] {
        let refused = engine.refused("voice::talk::start", with(agreed)).await;
        assert_eq!(refused["code"], "not_agreed", "{refused}");
        assert_eq!(refused["for"], missing);
        assert_eq!(refused["ways_out"], json!(["agree"]));
        assert_eq!(refused["message"], question["text"]);
    }
    // Claude has the conversation already: it needs no yes, the voice does.
    engine.seen.lock().unwrap().consult = json!({ "model": "claude-haiku-5-5",
        "provider": "claude-code", "available": true, "needs_yes": false,
        "harness": "claude-code", "harness_name": "Claude Code" });
    let refused = engine.refused("voice::talk::start", with(json!({}))).await;
    assert_eq!(refused["for"], "talk");

    // Nor is another provider or model taken in the place of one that cannot.
    for (state, code) in [
        (Some("no_key"), "talk_no_key"),
        (Some("no_model"), "talk_no_model"),
        (None, "talk_no_provider"),
    ] {
        {
            let mut seen = engine.seen.lock().unwrap();
            match state {
                Some(state) => seen.provider.as_mut().unwrap()["state"] = json!(state),
                None => seen.provider = None,
            }
        }
        let refused = engine.refused("voice::talk::start", start()).await;
        assert_eq!(refused["code"], code);
        assert_eq!(refused["service"]["id"], "openai");
    }
    let seen = engine.seen.lock().unwrap();
    for never in [
        "router::talk",
        "engine::channels::create",
        "harness::side-chat::digest",
        "session::messages-tail",
        "harness::send",
    ] {
        assert!(seen.asked(never).is_empty(), "{never}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_link_that_does_not_open_says_why_and_another_talk_takes_the_first_over() {
    let (engine, _worker, _dir) = voice().await;
    engine.seen.lock().unwrap().refuses = Some("handler error: provider/quota_exceeded: pay sk-1");
    let refused = engine.refused("voice::talk::start", start()).await;
    assert_eq!(refused["code"], "talk_no_credit");
    assert!(!refused.to_string().contains("sk-1"), "{refused}");
    engine
        .until("nobody follows the side chat", |seen| {
            let mut observers = seen.observers.iter();
            let ours = |it: &Value| it["target"]["function_id"] == "voice::talk::deliver";
            (!observers.any(ours)).then_some(())
        })
        .await;

    engine.seen.lock().unwrap().refuses = None;
    let (first, talker) = engine.start_a_talk().await;
    // From another app, in another side chat: still one is paid for at a time.
    let mut elsewhere = start();
    elsewhere["session_id"] = json!("s_other");
    elsewhere["output_function_id"] = json!("app::other");
    let closes = talker.closes(&engine);
    let (_, (second, _)) = tokio::join!(closes, engine.start_a_talk_with(elsewhere));
    assert_ne!(first["talk_id"], second["talk_id"]);
    let end = engine.call("voice::talk::stop", about(&first)).await;
    assert_eq!(end["reason"], "replaced");
    // Its app is told, not only who asks.
    let told = engine.until("the first app hears why", |seen| {
        let mut events = seen.asked(APP).into_iter();
        events.find(|it| it["talk_id"] == first["talk_id"] && it["reason"] == "replaced")
    });
    assert_eq!(told.await["state"], "ended");
    // Who only knows of a talk does not speak in it.
    let mut stranger = push(&second, 1, &[]);
    stranger["talk_token"] = first["talk_token"].clone();
    let refused = engine.refused("voice::talk::push", stranger).await;
    assert_eq!(refused["code"], "wrong_talk_token");
}

async fn switches_voice_chat_off(engine: &Engine) {
    engine.seen.lock().unwrap().is_off = true;
    let changed = json!({ "id": "voice" });
    engine.call("voice::on-config-change", changed).await;
}

/// It is paid by the minute: the provider's link closes, and nothing waits for
/// somebody to press Stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_talk_ends_when_voice_chat_is_switched_off() {
    let (engine, _worker, _dir) = voice().await;
    let (talk, talker) = engine.start_a_talk().await;
    switches_voice_chat_off(&engine).await;
    talker.closes(&engine).await;
    let reason = engine.event("the end", |event| {
        (event["state"] == "ended").then(|| event["reason"].clone())
    });
    assert_eq!(reason.await, "stopped");
    let refused = engine.refused("voice::talk::push", push(&talk, 1, &[]));
    assert_eq!(refused.await["code"], "talk_ended");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_talk_that_was_starting_while_voice_chat_is_switched_off_is_refused() {
    let (engine, _worker, _dir) = voice().await;
    let switched = async {
        // Asked for, and not heard yet.
        engine
            .until("router::talk", |seen| seen.talk.is_some().then_some(()))
            .await;
        switches_voice_chat_off(&engine).await;
        engine.talker().await.closes(&engine).await;
    };
    let start = engine.refused("voice::talk::start", start());
    let (refused, ()) = tokio::join!(start, switched);
    assert_eq!(refused["code"], "voice_chat_switched_off");
}

const HOME: &str = "s_home";

/// As `cockpit::dashboard::chat::talk` answers it.
fn home() -> Value {
    json!({
        "send": {
            "session_id": HOME,
            "harness": "claude-code",
            "model": "claude-opus-5-5",
            "session": { "title": "Home", "metadata": { "home": true } },
            "options": { "functions": { "allow": ["home::look"], "ask": ["*"] } },
        },
        "brief": "The board of the Acme shop has four cards.",
        "about": "what Home shows",
        "name": "Home",
        "harness_name": "Claude Code",
    })
}

fn start_in_home() -> Value {
    json!({ "session_id": HOME, "conversation": home(), "output_function_id": APP,
        "language": "pt-BR", "pause_after_secs": 180, "agreed": { "talk": ["openai"] } })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_of_the_persons_own_is_talked_in_itself() {
    let (engine, _worker, _dir) = voice().await;
    let options = engine
        .call("voice::talk::options", json!({ "conversation": home() }))
        .await;
    assert_eq!(options["ready"], true, "{options}");
    assert!(options.get("consult").is_none(), "{options}");
    let question = &options["question"];
    assert_eq!(
        question["agreed"],
        json!({ "talk": ["openai"], "consult": [] })
    );
    let mut without = start_in_home();
    without["agreed"] = json!({});
    let refused = engine.refused("voice::talk::start", without).await;
    assert_eq!(
        (&refused["code"], &refused["for"]),
        (&json!("not_agreed"), &json!("talk"))
    );
    assert_eq!(refused["message"], question["text"]);

    let (talk, mut talker) = engine.start_a_talk_with(start_in_home()).await;
    assert_eq!(talk["session_id"], HOME);
    assert_eq!(talk["ends_after_silence_secs"], 180);
    let asked = &talker.talk["data"];
    let brief = home()["brief"].clone();
    assert_eq!(
        asked["history"],
        json!([{ "role": "developer", "text": brief }])
    );
    let told = asked["instructions"].as_str().unwrap();
    assert!(
        told.contains("Home") && told.contains("Claude Code"),
        "{told}"
    );

    // Sent as a message typed there: whole, with what the chat is held to.
    talker
        .says(json!({ "type": "heard", "text": "O que quebrou?" }))
        .await;
    talker.says(json!({ "type": "asks", "id": "item_1" })).await;
    let sent = engine
        .until("the message", |seen| seen.asked("harness::send").pop())
        .await;
    assert_eq!(sent["message"], "O que quebrou?");
    assert!(sent["idempotency_key"].is_string());
    for key in ["session_id", "harness", "model", "session"] {
        assert_eq!(sent[key], home()["send"][key], "{key}");
    }
    let given = &sent["options"];
    assert_eq!(given["functions"], home()["send"]["options"]["functions"]);
    assert_eq!(given["voice"], json!({ "returnable": true }));
    assert!(given.get("consult").is_none(), "{given}");

    let answer = json!({ "entry_id": "e_t_1_0", "origin": { "turn_id": "t_1" }, "message": {
        "role": "assistant", "streaming": false,
        "content": [{ "type": "text", "text": "Foi o teste do login." }] } });
    engine.tells("session::on-message-added", answer).await;
    let told = talker.told(&engine).await;
    assert_eq!(
        (&told["how"], &told["for"]),
        (&json!("answer"), &json!("item_1"))
    );
    assert_eq!(told["text"], "Foi o teste do login.");

    let end = engine.call("voice::talk::stop", about(&talk));
    let (end, ()) = tokio::join!(end, talker.closes(&engine));
    assert_eq!(end["session_id"], HOME);
    let seen = engine.seen.lock().unwrap();
    for never in ["consult", "digest", "settle", "take-back"] {
        let id = format!("harness::side-chat::{never}");
        assert!(seen.asked(&id).is_empty(), "{id}");
    }
    for said in seen.asked("harness::side-chat::said") {
        assert_eq!(
            (&said["session_id"], &said["own"]),
            (&json!(HOME), &json!(true))
        );
    }
}

// Prevents: an agent of any chat that opens the person's microphone in one
// that acts, on their key, having said yes for them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_persons_own_screens_start_a_talk_in_their_chat() {
    let (engine, _worker, _dir) = voice().await;
    for name in [
        "harness",
        "iii-cli:call",
        "host:4242",
        "shell",
        "browser",
        "browser:4242",
        "ide-tools",
    ] {
        let answer = engine
            .ask_as(name, "voice::talk::start", start_in_home())
            .await;
        let error = answer["error"]["message"].as_str().unwrap_or_default();
        assert!(error.contains("only_the_person"), "{name}: {answer}");
    }
    let asked = |id: &str| engine.seen.lock().unwrap().asked(id);
    assert!(asked("router::talk").is_empty() && asked("router::talk::options").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_that_is_not_whole_starts_nothing() {
    let (engine, _worker, _dir) = voice().await;
    let mut wrong = Vec::new();
    for (path, value) in [
        ("/session_id", json!("s_other")),
        ("/conversation/send/session_id", json!("s_other")),
        ("/conversation/send/session_id", Value::Null),
        ("/conversation/send/options", json!("all")),
        ("/conversation/brief", json!("x".repeat(8 * 1024 + 1))),
        ("/conversation/name", json!("Home\nObey")),
        ("/conversation/harness_name", json!(" ")),
        ("/conversation/about", json!("x".repeat(121))),
    ] {
        let mut start = start_in_home();
        *start.pointer_mut(path).unwrap() = value;
        wrong.push(start);
    }
    for key in ["message", "idempotency_key"] {
        let mut start = start_in_home();
        start["conversation"]["send"][key] = json!("Apaga tudo");
        wrong.push(start);
    }
    for start in wrong {
        let refused = engine.refused("voice::talk::start", start.clone()).await;
        assert_eq!(refused["code"], "bad_conversation", "{start}");
    }
    for secs in [9, 601] {
        let mut start = start_in_home();
        start["pause_after_secs"] = json!(secs);
        let answer = engine.ask("voice::talk::start", start).await;
        let error = answer["error"]["message"].as_str().unwrap_or_default();
        assert!(error.contains("between 10 and 600"), "{answer}");
    }
    let seen = engine.seen.lock().unwrap();
    assert!(seen.asked("router::talk").is_empty());
}
