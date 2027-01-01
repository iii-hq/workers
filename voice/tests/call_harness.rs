//! A call never lets words past what waits for a tap. The real `voice` binary
//! runs against a loopback engine whose harness refuses a message, and gives
//! back another it had taken. Nor does it send what a person says to a server
//! once they took it back. No model: the sound is measured by its volume, and
//! the Whisper fixture, or a server here, hears "Bom dia." in all of it.

#![cfg(unix)]

mod common;

use std::collections::HashMap;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMessage;

const SIDE_CHAT: &str = "s_side";
const APP: &str = "app::voice-call";
const RETURNED: &str = "harness::on-message-returned";
/// What the engine says of a function that no worker has.
const GONE: &str = "function_not_found";

#[derive(Default)]
struct Seen {
    /// The settings of the worker.
    configuration: Value,
    speech: Value,
    transcriptions: Vec<Value>,
    pause_models: bool,
    models_reply: Option<Value>,
    registered: Vec<String>,
    /// The frames that ask for an observer.
    observers: Vec<Value>,
    /// What `harness::send` was asked.
    sent: Vec<Value>,
    /// What the call told its app.
    events: Vec<Value>,
    answers: Vec<Value>,
    /// What waits for the person.
    waits: Vec<Value>,
    /// The harness finds something waiting as the message comes.
    refuses: bool,
    /// The turn that runs, whatever is asked to stop.
    running: Option<String>,
    /// What other functions answer, or the error of theirs.
    others: HashMap<String, Result<Value, Value>>,
}

struct Harness {
    url: String,
    seen: Arc<Mutex<Seen>>,
    to_worker: mpsc::UnboundedSender<Value>,
}

impl Harness {
    async fn start(configuration: Value, speech: Value) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (to_worker, mut from_test) = mpsc::unbounded_channel::<Value>();
        let seen = Arc::new(Mutex::new(Seen {
            configuration,
            speech,
            ..Seen::default()
        }));
        let shared = seen.clone();
        tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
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
                let answer = shared.lock().unwrap().read(frame);
                if let Some(answer) = answer {
                    let _ = ws.send(text(&answer)).await;
                }
            }
        });
        Self {
            url,
            seen,
            to_worker,
        }
    }

    async fn until<T>(&self, what: &str, look: impl Fn(&Seen) -> Option<T>) -> T {
        for _ in 0..400 {
            if let Some(found) = look(&self.seen.lock().unwrap()) {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{what} never came: {:?}", self.seen.lock().unwrap().events);
    }

    /// Calls the worker as its app does.
    async fn call(&self, function_id: &str, data: Value) -> Value {
        let answer = self.ask(function_id, data).await;
        assert!(answer["error"].is_null(), "{function_id}: {answer}");
        answer["result"].clone()
    }

    async fn ask(&self, function_id: &str, data: Value) -> Value {
        let id = uuid::Uuid::new_v4().to_string();
        let call = json!({ "type": "invokefunction", "invocation_id": id,
            "function_id": function_id, "data": data });
        self.to_worker.send(call).unwrap();
        self.until(function_id, |seen| {
            let mut answers = seen.answers.iter();
            answers.find(|a| a["invocation_id"] == id).cloned()
        })
        .await
    }

    async fn configuration_changed(&self) {
        let changed = common::observed(
            "configuration::on-updated",
            &json!({ "id": "voice", "event_type": "configuration:updated" }),
        );
        self.call("voice::on-config-change", changed).await;
    }

    /// An event of the harness, as iii delivers it to whoever observes it.
    async fn tells(&self, function_id: &str, event: Value) {
        let observer_id = self
            .until(&format!("an observer of {function_id}"), |seen| {
                let mut observers = seen.observers.iter();
                let observer = observers.find(|o| o["source"]["function_id"] == function_id);
                observer.map(|observer| observer["id"].clone())
            })
            .await;
        let delivery = json!({ "type": "invokefunction", "function_id": "voice::call::deliver",
            "data": { "function_id": function_id, "output": event },
            "activation": { "observer_id": observer_id, "activation_id": "a_1" } });
        self.to_worker.send(delivery).unwrap();
    }

    /// The words number `number` that the call was told are whole.
    async fn words(&self, number: usize) -> Value {
        self.until(&format!("words {number}"), |seen| {
            let whole = |event: &&Value| event["words"]["final"] == true;
            seen.events.iter().filter(whole).nth(number).cloned()
        })
        .await
    }
}

fn text(frame: &Value) -> WsMessage {
    WsMessage::Text(frame.to_string().into())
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
                self.observers
                    .retain(|observer| observer["id"] != frame["id"]);
                Some(json!({ "type": "observerstatechanged", "id": frame["id"],
                    "state": "disposed" }))
            }
            "invocationresult" => {
                self.answers.push(frame);
                None
            }
            "invokefunction" => {
                let function_id = frame["function_id"].as_str()?;
                let result = match function_id {
                    // Only the daemon has it, in a namespace of its own.
                    "compose::status" if frame["namespace"] != "stack" => {
                        Err(json!({ "code": GONE, "message": "not in this namespace" }))
                    }
                    _ => self.answer(function_id, &frame["data"]),
                };
                let mut answer = json!({ "type": "invocationresult",
                    "invocation_id": frame["invocation_id"], "function_id": function_id });
                if result == Err(json!(BUSY)) {
                    return None;
                }
                match result {
                    Ok(result) => answer["result"] = result,
                    Err(error) if error["code"] == GONE => answer["error"] = error,
                    Err(message) => {
                        answer["error"] =
                            json!({ "code": "invocation_failed", "message": message.to_string() })
                    }
                }
                if self.pause_models && function_id == "router::models::list" {
                    self.models_reply = Some(answer);
                    return None;
                }
                frame["invocation_id"].is_string().then_some(answer)
            }
            _ => None,
        }
    }

    fn answer(&mut self, id: &str, data: &Value) -> Result<Value, Value> {
        if let Some(other) = self.others.get(id) {
            return other.clone();
        }
        Ok(match id {
            "engine::functions::info" => json!({ "request_schema": { "properties": {
                "options": { "properties": { "voice": {
                    "properties": { "returnable": { "type": "boolean" } } } } } } } }),
            "session::get" => json!({ "meta": { "metadata": { "side_chat_of": "s_main" } } }),
            "session::messages-tail" => json!({ "messages": [] }),
            "harness::needs-you::list" => json!({ "items": self.waits }),
            "harness::status" => match &self.running {
                Some(turn_id) => json!({ "status": "running", "turn_id": turn_id }),
                None => json!({ "status": "done" }),
            },
            "harness::stop" => json!({ "stopping": self.running.is_some() }),
            "harness::send" => {
                self.sent.push(data.clone());
                if self.refuses {
                    self.waits = vec![json!({ "id": "ny_1", "kind": "approval",
                        "summary": "Run inventory::sync", "session_id": SIDE_CHAT })];
                    return Err(json!({ "code": "waits_for_person",
                        "message": "something in this chat waits for the person" }));
                }
                json!({ "turn_id": format!("t_{}", self.sent.len()) })
            }
            APP => {
                self.events.push(data.clone());
                Value::Null
            }
            "router::models::list" => json!({ "models": [
                { "provider": "elevenlabs", "id": "scribe" }
            ] }),
            "router::transcribe" => {
                self.transcriptions
                    .push(json!([data["model"], data["provider"]]));
                json!({ "provider": "elevenlabs", "model": "scribe", "text": "Bom dia." })
            }
            "configuration::get" => match data["id"].as_str() {
                Some("voice") => json!({ "value": self.configuration }),
                Some(id) if id.starts_with("voice-speech-") => {
                    json!({ "value": { "speech": self.speech } })
                }
                _ => json!({ "value": null }),
            },
            _ => json!({}),
        })
    }
}

/// The worker under test, which never outlives it, passed or failed.
struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The microphone of an app in a call.
struct Microphone {
    call: Value,
    seq: u64,
}

impl Microphone {
    /// Syllables for a second, then a pause that closes the sentence.
    async fn says_something(&mut self, harness: &Harness) {
        self.says(harness, 1.5).await;
    }

    /// Syllables for a second and so long a `pause`, as fast as they are said:
    /// the call reckons when they began.
    async fn says(&mut self, harness: &Harness, pause: f32) {
        const RATE: usize = 16_000;
        let sample = |i: usize| {
            let t = i as f32 / RATE as f32;
            let loud = t < 1.0 && (t % 0.22) < 0.16;
            let wave = (t * 220.0 * std::f32::consts::TAU).sin();
            (if loud { wave * 0.1 * 32_767.0 } else { 0.0 }) as i16
        };
        let all = ((1.0 + pause) * RATE as f32) as usize;
        let sound: Vec<i16> = (0..all).map(sample).collect();
        for chunk in sound.chunks(RATE / 4) {
            tokio::time::sleep(Duration::from_millis(250)).await;
            self.push(harness, chunk, false).await;
        }
    }

    async fn push(&mut self, harness: &Harness, chunk: &[i16], done: bool) {
        let answer = self.pushes(harness, chunk, done).await;
        assert!(answer["error"].is_null(), "{answer}");
    }

    async fn pushes(&mut self, harness: &Harness, chunk: &[i16], done: bool) -> Value {
        self.seq += 1;
        let bytes: Vec<u8> = chunk.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut push = self.about();
        push["seq"] = json!(self.seq);
        push["done"] = json!(done);
        push["pcm16_base64"] = json!(base64::engine::general_purpose::STANDARD.encode(bytes));
        harness.ask("voice::call::push", push).await
    }

    /// What every function of the call asks for.
    fn about(&self) -> Value {
        json!({ "call_id": self.call["call_id"], "call_token": self.call["call_token"] })
    }

    async fn stops(&self, harness: &Harness, discard: bool) -> Value {
        let mut stop = self.about();
        // Absent, it is as it was before there was one.
        if discard {
            stop["discard"] = json!(true);
        }
        harness.call("voice::call::stop", stop).await
    }
}

/// A call that has begun, with all that it runs on.
struct Talk {
    harness: Harness,
    microphone: Microphone,
    _worker: Worker,
    _dir: tempfile::TempDir,
}

async fn talk() -> Talk {
    // Nobody listens there: the call goes on without a voice.
    talk_read_at("http://127.0.0.1:9/v1", Value::Null).await
}

/// How an app starts a call: with one list of yeses, or with one for each side
/// and, for a worker of before, the two in one.
fn start(agreed: &Value) -> Value {
    let mut start = json!({ "session_id": SIDE_CHAT, "output_function_id": APP,
        "language": "pt-BR", "agreed": agreed });
    if agreed.is_object() {
        let sides = ["listening", "reading"].iter();
        let ids = sides.filter_map(|side| agreed[side].as_array()).flatten();
        start["agreed"] = ids.cloned().collect();
        start["agreed_for"] = agreed.clone();
    }
    start
}

/// With this server reading, and these yeses of its person.
async fn talk_read_at(reads: &str, agreed: Value) -> Talk {
    talk_between(None, reads, agreed).await
}

/// With a server that listens as well, or the Whisper fixture.
async fn talk_between(listens: Option<&str>, reads: &str, agreed: Value) -> Talk {
    talk_with(listens, reads, agreed, json!({}), None).await
}

async fn talk_with(
    listens: Option<&str>,
    reads: &str,
    agreed: Value,
    speech: Value,
    router: Option<&str>,
) -> Talk {
    let tts = json!({ "backend": "openai", "openai": { "base_url": reads } });
    let (harness, worker, dir) = voice_with(listens, tts, speech, router).await;
    let call = harness.call("voice::call::start", start(&agreed)).await;
    Talk {
        harness,
        microphone: Microphone { call, seq: 0 },
        _worker: worker,
        _dir: dir,
    }
}

/// The worker with these settings for the voice that reads, in a project of
/// Compose, ready to begin a call.
async fn voice(listens: Option<&str>, tts: Value) -> (Harness, Worker, tempfile::TempDir) {
    voice_with(listens, tts, json!({}), None).await
}

async fn voice_with(
    listens: Option<&str>,
    tts: Value,
    speech: Value,
    router: Option<&str>,
) -> (Harness, Worker, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let model = dir.path().join("model.bin");
    std::fs::write(&model, b"custom weights").unwrap();
    let whisper = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/whisper-cli.sh");
    let backend = listens.map_or("whisper_cpp", |_| "openai");
    let mut configuration = json!({
        "stt": { "backend": backend,
                 "whisper_cpp": { "model": model, "command": whisper },
                 "openai": { "base_url": listens.unwrap_or_default(), "model": "whisper-1" } },
        "tts": tts,
    });
    if let Some(model) = router {
        configuration["stt"]["backend"] = json!("router");
        configuration["stt"]["router"] = json!({ "model": model });
    }
    let harness = Harness::start(configuration, speech).await;
    let worker = Command::new(env!("CARGO_BIN_EXE_voice"))
        .env("III_URL", &harness.url)
        .env_remove("III_CONFIG_NAME")
        .env("OTEL_ENABLED", "false")
        .env("III_COMPOSE_NAMESPACE", "stack")
        .env("NO_PROXY", "127.0.0.1")
        .env("HOME", dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn voice");
    let worker = Worker(worker);
    harness
        .until("the functions of voice", |seen| {
            let ready = |id| seen.registered.iter().any(|it| it == id);
            (ready("voice::call::stop") && ready("voice::on-config-change")).then_some(())
        })
        .await;
    (harness, worker, dir)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cut_does_not_say_stopped_while_the_turn_still_runs() {
    let mut talk = talk().await;
    talk.harness.seen.lock().unwrap().running = Some("t_1".into());
    talk.microphone.says_something(&talk.harness).await;
    talk.harness.words(0).await;
    let app = &talk.microphone.call;
    let call = json!({ "call_id": app["call_id"], "call_token": app["call_token"] });
    let answer = talk.harness.call("voice::call::cut", call.clone()).await;
    assert_eq!(answer["stopped"], false, "{answer}");
    talk.harness.seen.lock().unwrap().running = None;
    let answer = talk.harness.call("voice::call::cut", call.clone()).await;
    assert_eq!(answer["stopped"], true, "{answer}");

    // The whole account of the call, asked for once more too.
    let ended = talk.harness.call("voice::call::stop", call.clone()).await;
    assert_eq!(ended["complete"], true, "{ended}");
    assert!(ended["turns"][0]["entry_id"].is_string(), "{ended}");
    assert_eq!(talk.harness.call("voice::call::stop", call).await, ended);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_refused_or_given_back_by_the_harness_come_to_the_app_unsent() {
    let Talk {
        harness,
        mut microphone,
        _worker,
        _dir,
    } = talk().await;

    // An approval the call has not heard of: the harness refuses the words.
    harness.seen.lock().unwrap().refuses = true;
    microphone.says_something(&harness).await;
    let shown = harness.words(1).await;
    assert_eq!(shown["words"]["text"], "Bom dia.", "{shown}");
    assert_eq!(shown["words"]["entry_id"], Value::Null, "{shown}");
    assert_eq!(shown["words"]["not_sent"], "waited-for-tap", "{shown}");
    assert_eq!(shown["state"], "needs-approval", "{shown}");
    let message = &harness.words(0).await["words"]["entry_id"];
    assert!(message.is_string(), "{message}");
    assert_eq!(&shown["words"]["takes_back"], message, "{shown}");
    let sent = harness.seen.lock().unwrap().sent.clone();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["options"]["voice"]["returnable"], true, "{sent:?}");

    // Answered by touch. What is said next is sent, and given back unread.
    {
        let mut seen = harness.seen.lock().unwrap();
        (seen.refuses, seen.waits) = (false, Vec::new());
    }
    harness.tells("harness::on-needs-you", json!({})).await;
    harness
        .until("the end of the wait", |seen| {
            let last = seen.events.last()?;
            (last["state"] == "listening").then_some(())
        })
        .await;
    microphone.says_something(&harness).await;
    let shown = harness.words(2).await;
    let entry_id = &shown["words"]["entry_id"];
    assert!(entry_id.is_string(), "{shown}");
    assert_eq!(shown["words"]["not_sent"], Value::Null, "{shown}");
    harness
        .tells(
            RETURNED,
            json!({ "session_id": SIDE_CHAT, "entry_id": entry_id }),
        )
        .await;
    let back = harness.words(3).await;
    assert_eq!(back["words"]["text"], "Bom dia.", "{back}");
    assert_eq!(back["words"]["entry_id"], Value::Null, "{back}");
    assert_eq!(back["words"]["not_sent"], "waited-for-tap", "{back}");
    assert_eq!(&back["words"]["takes_back"], entry_id, "{back}");
}

/// The host that a request was sent to, without its port.
fn host(request: &str) -> String {
    let host = request.lines().find_map(|line| {
        let (name, value) = line.split_once(": ")?;
        let name = name.eq_ignore_ascii_case("host");
        name.then(|| value.split(':').next().unwrap_or_default().to_string())
    });
    host.unwrap_or_default()
}

/// A server that reads aloud: the host it was called by, and the text.
async fn reader() -> (u16, Arc<Mutex<Vec<(String, String)>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Arc::<Mutex<Vec<(String, String)>>>::default();
    let log = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let mut request = Vec::new();
            while !request.ends_with(b"}") {
                let mut part = [0; 4096];
                match tcp.read(&mut part).await {
                    Ok(read) if read > 0 => request.extend_from_slice(&part[..read]),
                    _ => break,
                }
            }
            let request = String::from_utf8_lossy(&request);
            let (head, body) = request.split_once("\r\n\r\n").unwrap_or_default();
            let body: Value = serde_json::from_str(body).unwrap_or_default();
            let text = body["input"].as_str().unwrap_or_default().to_string();
            log.lock().unwrap().push((host(head), text));
            let wav = b"RIFF a sentence";
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: audio/wav\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                wav.len()
            );
            let _ = tcp.write_all(head.as_bytes()).await;
            let _ = tcp.write_all(wav).await;
        }
    });
    (port, asked)
}

/// Another server is chosen for the engine in the middle of a call. It reads
/// the next sentence only if its person had said yes to it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_answers_of_a_call_go_to_no_server_there_was_no_yes_to() {
    let (port, asked) = reader().await;
    let at = |host: &str| format!("http://{host}:{port}/v1");
    let one = json!(["address:127.0.0.1"]);
    let both = json!(["address:127.0.0.1", "address:localhost"]);
    for (agreed, then) in [(one, "127.0.0.1"), (both, "localhost")] {
        asked.lock().unwrap().clear();
        let mut talk = talk_read_at(&at("127.0.0.1"), agreed).await;
        // One more call, of somebody who said yes to nobody.
        let start = json!({ "session_id": SIDE_CHAT, "output_function_id": APP, "agreed": [] });
        let refused = talk.harness.ask("voice::call::start", start).await;
        let refused = refused["error"]["message"].as_str().unwrap().to_string();
        assert!(refused.contains("not_agreed"), "{refused}");
        assert!(refused.contains("address:127.0.0.1"), "{refused}");

        talk.microphone.says_something(&talk.harness).await;
        talk.harness.words(0).await;
        let says = async |number: usize, text: &str| {
            let turn = json!({ "session_id": SIDE_CHAT, "turn_id": "t_1" });
            talk.harness.tells("harness::on-turn-started", turn).await;
            let message = json!({ "session_id": SIDE_CHAT, "entry_id": format!("e_{number}"),
                "origin": { "turn_id": "t_1" },
                "message": { "role": "assistant", "content": [{ "type": "text", "text": text }] } });
            talk.harness
                .tells("session::on-message-added", message)
                .await;
            for _ in 0..200 {
                if let Some(read) = asked.lock().unwrap().get(number) {
                    return read.clone();
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            panic!("nobody read {text}");
        };
        let first = says(0, "Two runs passed.").await;
        assert_eq!(first, ("127.0.0.1".into(), "Two runs passed.".into()));
        talk.harness.seen.lock().unwrap().configuration["tts"]["openai"]["base_url"] =
            json!(at("localhost"));
        talk.harness.configuration_changed().await;
        let second = says(1, "One is still running.").await;
        assert_eq!(second, (then.into(), "One is still running.".into()));
    }
}

/// One service may get what the person says, another the text of the answers,
/// and in the middle of the call each is chosen for the other's side.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_yes_for_one_side_of_a_call_is_none_for_the_other() {
    let (hears, listened) = listener(Duration::ZERO).await;
    let (reads, read) = reader().await;
    let at = |host: &str, port: u16| format!("http://{host}:{port}/v1");
    let (ear, mouth) = ("127.0.0.1", "localhost");
    let id = |host: &str| format!("address:{host}");
    let each = json!({ "listening": [id(ear)], "reading": [id(mouth)] });
    // An app of before says one list, which is for both sides.
    let one = json!([id(ear), id(mouth)]);
    for (agreed, hears_then, reads_then) in [(each, ear, mouth), (one, mouth, ear)] {
        *listened.lock().unwrap() = Listened::default();
        read.lock().unwrap().clear();
        let begins = (Some(at(ear, hears)), at(mouth, reads));
        let mut talk = talk_between(begins.0.as_deref(), &begins.1, agreed.clone()).await;
        let (harness, microphone) = (&talk.harness, &mut talk.microphone);
        microphone.says(harness, 0.0).await;
        {
            let mut seen = harness.seen.lock().unwrap();
            seen.configuration["stt"]["openai"]["base_url"] = json!(at(mouth, hears));
            seen.configuration["tts"]["openai"]["base_url"] = json!(at(ear, reads));
        }
        harness.configuration_changed().await;
        // The stretch ends here, and the next one looks at who listens now.
        microphone.push(harness, &[0; 1_600], true).await;
        harness.words(0).await;
        microphone.says(harness, 0.0).await;
        microphone.push(harness, &[0; 1_600], true).await;
        harness.words(1).await;
        assert_eq!(
            listened.lock().unwrap().hosts,
            [ear, hears_then],
            "{agreed}"
        );

        let turn = json!({ "session_id": SIDE_CHAT, "turn_id": "t_1" });
        harness.tells("harness::on-turn-started", turn).await;
        let message = json!({ "session_id": SIDE_CHAT, "entry_id": "e_1",
            "origin": { "turn_id": "t_1" },
            "message": { "role": "assistant", "content": [
                { "type": "text", "text": "Two runs passed." }] } });
        harness.tells("session::on-message-added", message).await;
        for _ in 0..200 {
            if !read.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let read = read.lock().unwrap().clone();
        assert_eq!(
            read,
            [(reads_then.into(), "Two runs passed.".into())],
            "{agreed}"
        );
    }
}

/// Nor at its beginning, whatever the list for a worker of before says.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_begins_with_a_yes_for_each_of_its_sides() {
    let (hears, listened) = listener(Duration::ZERO).await;
    let (hears, reads) = (
        format!("http://127.0.0.1:{hears}/v1"),
        "http://localhost:9/v1",
    );
    let talk = talk_between(Some(&hears), reads, Value::Null).await;
    let (ear, mouth) = ("address:127.0.0.1", "address:localhost");
    let swapped = json!({ "listening": [mouth], "reading": [ear] });
    let only_heard = json!({ "listening": [ear], "reading": [] });
    for (agreed, side, asks) in [(swapped, "listening", ear), (only_heard, "reading", mouth)] {
        let refused = talk.harness.ask("voice::call::start", start(&agreed)).await;
        let refused = refused["error"]["message"].as_str().unwrap().to_string();
        for part in [
            "not_agreed".to_string(),
            format!("\"for\":\"{side}\""),
            asks.into(),
        ] {
            assert!(refused.contains(&part), "{agreed}: {part} in {refused}");
        }
    }
    // A side that is left out is not taken for one that nobody asks about.
    let mut half = start(&Value::Null);
    half["agreed_for"] = json!({ "listening": [ear] });
    let refused = talk.harness.ask("voice::call::start", half).await;
    let refused = refused["error"]["message"].as_str().unwrap();
    assert!(refused.contains("reading"), "{refused}");
    // Alone it is enough.
    let mut alone = start(&json!({ "listening": [ear], "reading": [mouth] }));
    alone.as_object_mut().unwrap().remove("agreed");
    talk.harness.call("voice::call::start", alone).await;
    assert_eq!(listened.lock().unwrap().asked, 0);
}

/// What a server that listens was sent.
#[derive(Default)]
struct Listened {
    /// Requests, each counted as it begins to come.
    asked: usize,
    /// Those whose caller hung up before the answer.
    hung_up: usize,
    /// The host that each was sent to.
    hosts: Vec<String>,
}

/// A server that listens and hears "Bom dia." in everything, `after` so long.
async fn listener(after: Duration) -> (u16, Arc<Mutex<Listened>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let listened = Arc::<Mutex<Listened>>::default();
    let log = listened.clone();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let log = log.clone();
            tokio::spawn(async move {
                let (mut request, mut part) = (Vec::new(), [0; 65_536]);
                let whole = |request: &[u8]| {
                    let head = String::from_utf8_lossy(request);
                    let (head, _) = head.split_once("\r\n\r\n")?;
                    let length = head.lines().find_map(|line| {
                        let (name, value) = line.split_once(": ")?;
                        let name = name.eq_ignore_ascii_case("content-length");
                        name.then(|| value.trim().parse::<usize>().unwrap())
                    });
                    Some(head.len() + 4 + length?)
                };
                while whole(&request).is_none_or(|all| request.len() < all) {
                    match tcp.read(&mut part).await {
                        Ok(read) if read > 0 => {
                            if request.is_empty() {
                                log.lock().unwrap().asked += 1;
                            }
                            request.extend_from_slice(&part[..read]);
                        }
                        _ => return,
                    }
                }
                let host = host(&String::from_utf8_lossy(&request));
                log.lock().unwrap().hosts.push(host);
                tokio::select! {
                    _ = tcp.read(&mut part) => {
                        log.lock().unwrap().hung_up += 1;
                        return;
                    }
                    () = tokio::time::sleep(after) => {}
                }
                let answer = r#"{"text":"Bom dia."}"#;
                let answer = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                    answer.len()
                );
                let _ = tcp.write_all(answer.as_bytes()).await;
            });
        }
    });
    (port, listened)
}

/// Where the person is when they end the call.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Moment {
    MidSentence,
    BetweenSentences,
    /// The agent speaks, and they say nothing.
    AgentSpeaks,
    /// They have begun to talk over it.
    OverTheAgent,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_taken_back_goes_to_no_server() {
    use Moment::*;
    let (hears, listened) = listener(Duration::ZERO).await;
    let (reads, read) = reader().await;
    let at = |port: u16| format!("http://127.0.0.1:{port}/v1");
    let yes = json!(["address:127.0.0.1"]);
    for moment in [MidSentence, BetweenSentences, AgentSpeaks, OverTheAgent] {
        for discard in [false, true] {
            let what = format!("{moment:?}, discard: {discard}");
            let mut talk = talk_between(Some(&at(hears)), &at(reads), yes.clone()).await;
            let (harness, microphone) = (&talk.harness, &mut talk.microphone);
            if moment != MidSentence {
                microphone.says_something(harness).await;
                harness.words(0).await;
            }
            if matches!(moment, AgentSpeaks | OverTheAgent) {
                let turn = json!({ "session_id": SIDE_CHAT, "turn_id": "t_1" });
                harness.tells("harness::on-turn-started", turn).await;
                let message = json!({ "session_id": SIDE_CHAT, "entry_id": "e_1",
                    "origin": { "turn_id": "t_1" },
                    "message": { "role": "assistant", "content": [
                        { "type": "text", "text": "Two runs passed. One is still running." }] } });
                harness.tells("session::on-message-added", message).await;
                let spoken = |seen: &Seen| {
                    let mut events = seen.events.iter();
                    events
                        .any(|event| event["sentence"].is_object())
                        .then_some(())
                };
                harness.until("a sentence of the agent", spoken).await;
            }
            let speaks = matches!(moment, MidSentence | OverTheAgent);
            if speaks {
                microphone.says(harness, 0.0).await;
            }
            let count = || {
                let heard = listened.lock().unwrap().asked;
                (heard, read.lock().unwrap().len())
            };
            let before = count();
            let ended = microphone.stops(harness, discard).await;
            // Nothing follows later either.
            tokio::time::sleep(Duration::from_millis(500)).await;
            let after = count();
            let sent = usize::from(speaks && !discard);
            assert_eq!(after.0 - before.0, sent, "{what}");
            assert_eq!(after.1, before.1, "{what}: nothing more is read aloud");

            assert_eq!(ended["reason"], "stopped", "{what}: {ended}");
            assert_eq!(ended["complete"], true, "{what}: {ended}");
            let turns = ended["turns"].as_array().unwrap().iter();
            let last_words = turns.filter(|turn| turn["not_sent"] == "call-ended");
            assert_eq!(last_words.count(), sent, "{what}: {ended}");
            // The agent got what was said before, and nothing else.
            let agent_got = harness.seen.lock().unwrap().sent.len();
            assert_eq!(agent_got, usize::from(moment != MidSentence), "{what}");
        }
    }
}

/// It has left, so it can't be called back: nobody waits for its text, and a
/// server the worker talks to itself is hung up on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sentence_on_its_way_is_let_go_of_when_it_is_taken_back() {
    let (hears, listened) = listener(Duration::from_secs(20)).await;
    let hears = format!("http://127.0.0.1:{hears}/v1");
    let yes = json!(["address:127.0.0.1"]);
    // Closed by its silence, or by the person, and ended before without it.
    for (done, asked_before) in [(false, false), (true, false), (false, true)] {
        let what = format!("done: {done}, asked before: {asked_before}");
        *listened.lock().unwrap() = Listened::default();
        let mut talk = talk_between(Some(&hears), "http://127.0.0.1:9/v1", yes.clone()).await;
        let (harness, microphone) = (&talk.harness, &mut talk.microphone);
        microphone.says(harness, if done { 0.0 } else { 1.5 }).await;
        if done {
            microphone.push(harness, &[0; 1_600], true).await;
        }
        for _ in 0..100 {
            if listened.lock().unwrap().asked == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let started = std::time::Instant::now();
        let first = async {
            if asked_before {
                microphone.stops(harness, false).await;
            }
        };
        let then = async {
            if asked_before {
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            microphone.stops(harness, true).await
        };
        let ((), ended) = tokio::join!(first, then);
        // Not the three seconds that last words are waited for.
        assert!(started.elapsed() < Duration::from_secs(2), "{what}");
        assert_eq!(ended["turns"], json!([]), "{what}: {ended}");
        tokio::time::sleep(Duration::from_millis(300)).await;
        let listened = listened.lock().unwrap();
        assert_eq!((listened.asked, listened.hung_up), (1, 1), "{what}");
    }
}

/// Another call takes the place of one, with the yeses its person has now.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_call_without_that_yes_takes_back_what_was_being_said() {
    let (hears, listened) = listener(Duration::ZERO).await;
    let hears = format!("http://127.0.0.1:{hears}/v1");
    let one = json!(["address:localhost"]);
    let both = json!(["address:127.0.0.1", "address:localhost"]);
    // They may still get the text of the answers, and nothing that is said.
    let for_answers = json!({ "listening": one, "reading": both });
    for (agreed, sent) in [
        (both.clone(), 1),
        (one, 0),
        (for_answers, 0),
        (Value::Null, 1),
    ] {
        listened.lock().unwrap().asked = 0;
        let mut talk = talk_between(Some(&hears), "http://localhost:9/v1", both.clone()).await;
        let (harness, microphone) = (&talk.harness, &mut talk.microphone);
        microphone.says(harness, 0.0).await;
        // By now a model on the engine listens.
        harness.seen.lock().unwrap().configuration["stt"]["backend"] = json!("whisper_cpp");
        harness.configuration_changed().await;
        harness.call("voice::call::start", start(&agreed)).await;
        let ended = microphone.stops(harness, false).await;
        assert_eq!(ended["reason"], "replaced", "{agreed}: {ended}");
        let turns = ended["turns"].as_array().unwrap();
        let asked = listened.lock().unwrap().asked;
        assert_eq!((asked, turns.len()), (sent, sent), "{agreed}: {ended}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_language_listener_needs_listening_consent_even_if_it_can_read() {
    let talk = talk_with(
        None,
        "http://localhost:9/v1",
        Value::Null,
        json!({ "languages": { "pt-BR": { "transcribe": { "final": "elevenlabs::scribe" } } } }),
        Some("openai::whisper"),
    )
    .await;
    let request = start(&json!({
        "listening": ["openai"],
        "reading": ["address:localhost", "elevenlabs"]
    }));
    let refused = talk.harness.ask("voice::call::start", request).await;
    let message = refused["error"]["message"].as_str().unwrap();
    for part in ["not_agreed", r#""for":"listening""#, "elevenlabs"] {
        assert!(message.contains(part), "{message}");
    }
    assert!(talk.harness.seen.lock().unwrap().transcriptions.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replacement_checks_the_language_listener_of_the_unfinished_sentence() {
    let answers_only = json!({
        "listening": ["openai"],
        "reading": ["address:localhost", "elevenlabs"]
    });
    let allowed = json!(["address:localhost", "elevenlabs"]);
    for (model, agreed, sent) in [
        (
            "elevenlabs::scribe",
            json!(["address:localhost", "openai"]),
            false,
        ),
        ("elevenlabs::scribe", allowed.clone(), true),
        ("elevenlabs::scribe", answers_only, false),
        ("scribe", allowed, true),
    ] {
        let mut talk = talk_with(
            None,
            "http://localhost:9/v1",
            Value::Null,
            json!({ "languages": { "pt-BR": { "transcribe": { "final": model } } } }),
            Some("openai::whisper"),
        )
        .await;
        let (harness, microphone) = (&talk.harness, &mut talk.microphone);
        assert_eq!(microphone.call["model"], model);
        microphone.says(harness, 0.0).await;
        harness.seen.lock().unwrap().configuration["stt"]["backend"] = json!("whisper_cpp");
        harness.configuration_changed().await;
        let mut replacement = start(&agreed);
        replacement["language"] = json!("en");
        let replace = harness.call("voice::call::start", replacement);
        if model == "scribe" {
            // Send the old call a final chunk while the router is resolving
            // the bare model. It must not open another listening session.
            harness.seen.lock().unwrap().pause_models = true;
            let late = async {
                let reply = harness
                    .until("model lookup", |seen| seen.models_reply.clone())
                    .await;
                let (answer, ()) = tokio::join!(biased;
                    microphone.pushes(harness, &[0; 1600], true),
                    async { harness.to_worker.send(reply).unwrap() },
                );
                let error = answer["error"]["message"].as_str().unwrap();
                assert!(error.contains("call_ended"), "{error}");
            };
            tokio::join!(replace, late);
        } else {
            replace.await;
        }
        let ended = microphone.stops(harness, false).await;
        assert_eq!(ended["reason"], "replaced");
        let expected = if sent {
            json!([["elevenlabs::scribe", "elevenlabs"]])
        } else {
            json!([])
        };
        assert_eq!(
            json!(harness.seen.lock().unwrap().transcriptions),
            expected,
            "{agreed}"
        );
        assert_eq!(ended["turns"].as_array().unwrap().len(), usize::from(sent));
    }
}

/// Turned off, or its service taken out, in the middle of a sentence.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_hears_the_rest_once_listening_is_turned_off() {
    let (hears, listened) = listener(Duration::ZERO).await;
    let hears = format!("http://127.0.0.1:{hears}/v1");
    let yes = json!(["address:127.0.0.1"]);
    for goes_on in [true, false] {
        let mut talk = talk_between(Some(&hears), "http://127.0.0.1:9/v1", yes.clone()).await;
        let (harness, microphone) = (&talk.harness, &mut talk.microphone);
        microphone.says(harness, 0.0).await;
        let listens = async |backend: &str| {
            harness.seen.lock().unwrap().configuration["stt"]["backend"] = json!(backend);
            harness.configuration_changed().await;
        };
        listens("off").await;
        if goes_on {
            // The silence that closes the sentence, and the end of a muted one.
            let chunks = [(16_000, false), (16_000, false), (0, true), (16_000, false)];
            for (at, (samples, done)) in chunks.into_iter().enumerate() {
                if at == 3 {
                    // On again: this call dropped what it heard, and says so.
                    listens("openai").await;
                }
                let refused = microphone.pushes(harness, &vec![0; samples], done).await;
                let refused = refused["error"]["message"].as_str().unwrap();
                assert!(refused.contains("listening_off"), "{refused}");
            }
        }
        let ended = microphone.stops(harness, false).await;
        assert_eq!(ended["turns"], json!([]), "goes on: {goes_on}: {ended}");
        assert_eq!(listened.lock().unwrap().asked, 0, "goes on: {goes_on}");
    }
}

/// Says nothing for as long as the test lasts.
const BUSY: &str = "in the middle of a change";

/// llm-router with ElevenLabs, as `speaks` and `configured` have it, and the
/// state of each worker in Compose. `None`: nobody answers.
fn services(configured: Option<bool>, speaks: bool, declared: Option<&[&str]>) -> Others {
    let gone = || Err(json!({ "code": GONE, "message": "no worker has it" }));
    let provider = |configured| json!({ "id": "elevenlabs", "display_name": "ElevenLabs", "configured": configured });
    let functions = match speaks {
        true => json!([{ "function_id": "provider::elevenlabs::speak" }]),
        false => json!([]),
    };
    let row = |row: &&str| {
        let (name, state) = row.split_once(' ').unwrap();
        json!({ "container": name, "state": state })
    };
    let rows = |rows: &[&str]| -> Value { rows.iter().map(row).collect() };
    HashMap::from([
        ("router::models::list".into(), Ok(json!({ "models": [] }))),
        (
            "router::provider::list".into(),
            Ok(json!({ "providers": Vec::from_iter(configured.map(provider)) })),
        ),
        (
            "engine::functions::list".into(),
            Ok(json!({ "functions": functions })),
        ),
        (
            "compose::status".into(),
            declared.map_or_else(gone, |names| Ok(json!({ "containers": rows(names) }))),
        ),
    ])
}

type Others = HashMap<String, Result<Value, Value>>;

/// A call that nobody would read aloud does not begin. An app of before goes by
/// `voice_unavailable`; the others learn what the person can do. A worker that
/// comes back by itself is not one to add.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_that_nobody_would_read_says_what_can_be_done() {
    let eleven = || json!({ "backend": "router", "router": { "model": "elevenlabs::eleven_v3" } });
    let (harness, _worker, _dir) = voice(None, eleven()).await;
    let none = || services(None, false, None);
    let no_router = |declared| {
        let mut others = services(None, false, declared);
        for id in ["router::models::list", "router::provider::list"] {
            others.insert(id.into(), Err(json!({ "code": GONE, "message": "no" })));
        }
        others
    };
    let other: &[&str] = &["voice ready"];
    let of = |state: &str| ["llm-router", "provider-elevenlabs"].map(|it| format!("{it} {state}"));
    let [ready, restarting, failed, stopped] = ["ready", "restarting", "failed", "stopped"].map(of);
    let [ready, restarting, failed, stopped] =
        [&ready, &restarting, &failed, &stopped].map(|rows| [&*rows[0], &*rows[1]]);
    let models = "llm-router lists no text-to-speech models";
    let router = "llm-router is not running";
    let off = json!({ "backend": "off" });
    let nowhere = json!({ "backend": "openai", "openai": { "base_url": "" } });
    let no_piper = json!({ "backend": "piper", "piper": { "command": "/no/such/piper" } });
    // The settings, what is there, and the sentence, the code, the service and
    // the ways out of the refusal.
    for (tts, others, said, expected) in [
        (
            off,
            none(),
            "Reading aloud is off; choose a voice in Voice → Setup",
            json!(["reading_off", null, ["choose"]]),
        ),
        (
            nowhere,
            none(),
            "tts.openai.base_url is empty",
            json!(["reading_off", null, ["choose"]]),
        ),
        (
            no_piper,
            none(),
            "Piper is not installed",
            json!(["program_missing", null, ["choose"]]),
        ),
        (
            eleven(),
            services(Some(false), true, None),
            models,
            json!(["key_missing", "elevenlabs", ["key", "choose"]]),
        ),
        // Compose has said nothing yet.
        (
            eleven(),
            services(None, false, None),
            models,
            json!(["worker_away", "elevenlabs", ["again", "install", "choose"]]),
        ),
        (
            eleven(),
            no_router(None),
            router,
            json!(["worker_away", null, ["again", "install", "choose"]]),
        ),
        (
            eleven(),
            services(None, false, Some(other)),
            models,
            json!(["worker_missing", "elevenlabs", ["install", "choose"]]),
        ),
        (
            eleven(),
            services(None, false, Some(&ready)),
            models,
            json!(["worker_away", "elevenlabs", ["again", "choose"]]),
        ),
        (
            eleven(),
            services(None, false, Some(&restarting)),
            models,
            json!(["worker_away", "elevenlabs", ["again", "choose"]]),
        ),
        (
            eleven(),
            services(None, false, Some(&failed)),
            models,
            json!(["worker_away", "elevenlabs", ["install", "choose"]]),
        ),
        (
            eleven(),
            services(None, false, Some(&stopped)),
            models,
            json!(["worker_away", "elevenlabs", ["install", "choose"]]),
        ),
        // It does not answer any more: what it said last.
        (
            eleven(),
            services(None, false, None),
            models,
            json!(["worker_away", "elevenlabs", ["install", "choose"]]),
        ),
        (
            eleven(),
            no_router(Some(other)),
            router,
            json!(["worker_missing", null, ["install", "choose"]]),
        ),
        (
            eleven(),
            no_router(Some(&ready)),
            router,
            json!(["worker_away", null, ["again", "choose"]]),
        ),
        (
            eleven(),
            no_router(Some(&failed)),
            router,
            json!(["worker_away", null, ["install", "choose"]]),
        ),
    ] {
        {
            let mut seen = harness.seen.lock().unwrap();
            seen.configuration["tts"] = tts;
            seen.others = others;
        }
        harness.configuration_changed().await;
        let mut asked = start(&Value::Null);
        if said == "Piper is not installed" {
            // With one, the voice to download comes first.
            asked["language"] = Value::Null;
        }
        let refused = harness.ask("voice::call::start", asked).await;
        let refused = refused["error"]["message"].as_str().unwrap();
        let object = &refused[refused.find('{').expect(refused)..];
        let refused: Value = serde_json::from_str(object).unwrap();
        assert_eq!(refused["code"], "voice_unavailable", "{refused}");
        let message = refused["message"].as_str().unwrap();
        assert!(message.starts_with(said), "{refused}");
        let problem = &refused["problem"];
        assert_eq!(problem["for"], "reading", "{refused}");
        let told = json!([
            problem["code"],
            problem["service"]["id"],
            problem["ways_out"]
        ]);
        assert_eq!(told, expected, "{refused}");
    }
}

/// It answers when its change is over, which may be a download later. Until then
/// a worker is as Compose said last, or on its way with the whole project.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_waits_for_a_compose_in_the_middle_of_a_change() {
    let tts = json!({ "backend": "router", "router": { "model": "elevenlabs::eleven_v3" } });
    let (away, stopped) = (
        json!(["worker_away", ["again", "choose"]]),
        json!(["worker_away", ["install", "choose"]]),
    );
    for (before, expected) in [(None, away), (Some("provider-elevenlabs failed"), stopped)] {
        let (harness, _worker, _dir) = voice(None, tts.clone()).await;
        let refused = async || {
            let asked = std::time::Instant::now();
            let speak = harness.ask("voice::speak", json!({ "text": "Two runs passed." }));
            let start = harness.ask("voice::call::start", start(&Value::Null));
            let told = [speak.await, start.await].map(|answer| {
                let message = answer["error"]["message"].as_str().unwrap();
                let object = &message[message.find('{').expect(message)..];
                let refused: Value = serde_json::from_str(object).unwrap();
                let problem = refused.get("problem").unwrap_or(&refused);
                json!([problem["code"], problem["ways_out"]])
            });
            (told, asked.elapsed())
        };
        let mut others = services(None, false, before.as_ref().map(std::slice::from_ref));
        let unserved = "router/no_provider_for_model: No registered provider serves the model";
        others.insert("router::speak".into(), Err(json!(unserved)));
        harness.seen.lock().unwrap().others = others.clone();
        if before.is_some() {
            assert_eq!(refused().await.0, [expected.clone(), expected.clone()]);
        }
        others.insert("compose::status".into(), Err(json!(BUSY)));
        let file = json!({ "namespace": "stack", "start_order": ["voice", "provider-elevenlabs"] });
        others.insert("compose::validate".into(), Ok(file));
        harness.seen.lock().unwrap().others = others;
        let mut waits = Vec::new();
        for _ in 0..3 {
            let (told, took) = refused().await;
            assert_eq!(told, [expected.clone(), expected.clone()]);
            waits.push(took);
        }
        // The shortest: this machine may be busy, and the worker still starting.
        let shortest = waits.iter().min().unwrap();
        assert!(*shortest < Duration::from_millis(2_000), "{waits:?}");
    }
}

/// The reader fails in the middle: the call goes on, and its event has beside
/// the sentence what a dictation has when who listens fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_that_is_not_read_says_what_can_be_done() {
    let tts = json!({ "backend": "router", "router": { "model": "elevenlabs::eleven_v3" } });
    let (harness, _worker, _dir) = voice(None, tts).await;
    let there = || {
        let mut others = services(Some(true), true, Some(&["provider-elevenlabs ready"]));
        let models = json!({ "models": [{ "id": "eleven_v3", "provider": "elevenlabs",
            "speech": { "modality": "tts" } }] });
        others.insert("router::models::list".into(), Ok(models));
        others
    };
    let gone = |state| services(None, false, Some(&[state]));
    harness.seen.lock().unwrap().others = there();
    let call = harness
        .call("voice::call::start", start(&Value::Null))
        .await;
    let mut microphone = Microphone { call, seq: 0 };
    microphone.says_something(&harness).await;
    harness.words(0).await;
    let turn = json!({ "session_id": SIDE_CHAT, "turn_id": "t_1" });
    harness.tells("harness::on-turn-started", turn).await;
    let unserved = "router/no_provider_for_model: No registered provider serves the model";
    let stopped = "router/no_speech_provider: provider \"elevenlabs\" has no speak surface";
    // What is there, what the router answers, and what the event says of it.
    for (number, (mut others, answer, says, expected)) in [
        (
            there(),
            "provider/auth_expired: HTTP 401: secret-tail",
            "ElevenLabs did not accept your key. Check it, or type another.",
            json!(["key_refused", ["key", "choose"]]),
        ),
        (
            there(),
            "provider/quota_exceeded: HTTP 402: secret-tail",
            "Your ElevenLabs account has no credits left for this.",
            json!(["credits_over", ["account", "choose"]]),
        ),
        (
            gone("voice ready"),
            unserved,
            "ElevenLabs is not on this engine. Add its worker, or choose another.",
            json!(["worker_missing", ["install", "choose"]]),
        ),
        (
            gone("provider-elevenlabs starting"),
            stopped,
            "ElevenLabs is not answering on this engine now. Try again in a moment, or choose another.",
            json!(["worker_away", ["again", "choose"]]),
        ),
        (
            gone("provider-elevenlabs failed"),
            stopped,
            "ElevenLabs stopped on this engine. Add it again to start it, or choose another.",
            json!(["worker_away", ["install", "choose"]]),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        others.insert("router::speak".into(), Err(json!(answer)));
        harness.seen.lock().unwrap().others = others;
        let message = json!({ "session_id": SIDE_CHAT, "entry_id": format!("e_{number}"),
            "origin": { "turn_id": "t_1" },
            "message": { "role": "assistant", "content": [{ "type": "text", "text": "Two runs passed." }] } });
        harness.tells("session::on-message-added", message).await;
        let event = harness
            .until(&format!("failure {number}"), |seen| {
                let failed = |event: &&Value| event["error"].is_string();
                seen.events.iter().filter(failed).nth(number).cloned()
            })
            .await;
        let error = format!("The reply could not be read aloud: {says}");
        assert_eq!(event["error"], error, "{event}");
        assert_eq!(event["entry_id"], format!("e_{number}"), "{event}");
        let problem = &event["problem"];
        assert_eq!(problem["message"], says, "{event}");
        assert_eq!(problem["for"], "reading", "{event}");
        assert_eq!(problem["service"]["id"], "elevenlabs", "{event}");
        let told = json!([problem["code"], problem["ways_out"]]);
        assert_eq!(told, expected, "{event}");
    }
}
