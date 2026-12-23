//! A call never lets words past what waits for a tap. The real `voice` binary
//! runs against a loopback engine whose harness refuses a message, and gives
//! back another it had taken. No model: the sound is measured by its volume,
//! and the Whisper fixture hears "Bom dia." in all of it.

#![cfg(unix)]

mod common;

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

#[derive(Default)]
struct Seen {
    /// The settings of the worker.
    configuration: Value,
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
}

struct Harness {
    url: String,
    seen: Arc<Mutex<Seen>>,
    to_worker: mpsc::UnboundedSender<Value>,
}

impl Harness {
    async fn start(configuration: Value) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (to_worker, mut from_test) = mpsc::unbounded_channel::<Value>();
        let seen = Arc::new(Mutex::new(Seen {
            configuration,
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
            "invocationresult" => {
                self.answers.push(frame);
                None
            }
            "invokefunction" => {
                let function_id = frame["function_id"].as_str()?;
                let result = self.answer(function_id, &frame["data"]);
                let mut answer = json!({ "type": "invocationresult",
                    "invocation_id": frame["invocation_id"], "function_id": function_id });
                match result {
                    Ok(result) => answer["result"] = result,
                    Err(message) => {
                        answer["error"] =
                            json!({ "code": "invocation_failed", "message": message.to_string() })
                    }
                }
                frame["invocation_id"].is_string().then_some(answer)
            }
            _ => None,
        }
    }

    fn answer(&mut self, id: &str, data: &Value) -> Result<Value, Value> {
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
            "configuration::get" => match data["id"].as_str() {
                Some("voice") => json!({ "value": self.configuration }),
                Some(id) if id.starts_with("voice-speech-") => json!({ "value": { "speech": {} } }),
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
    /// Syllables for a second, then a pause that closes the sentence, as fast
    /// as they are said: the call reckons when they began.
    async fn says_something(&mut self, harness: &Harness) {
        const RATE: usize = 16_000;
        let sample = |i: usize| {
            let t = i as f32 / RATE as f32;
            let loud = t < 1.0 && (t % 0.22) < 0.16;
            let wave = (t * 220.0 * std::f32::consts::TAU).sin();
            (if loud { wave * 0.1 * 32_767.0 } else { 0.0 }) as i16
        };
        let sound: Vec<i16> = (0..RATE * 5 / 2).map(sample).collect();
        for chunk in sound.chunks(RATE / 4) {
            self.seq += 1;
            let bytes: Vec<u8> = chunk.iter().flat_map(|s| s.to_le_bytes()).collect();
            let sound = base64::engine::general_purpose::STANDARD.encode(bytes);
            let push = json!({ "call_id": self.call["call_id"], "seq": self.seq,
                "call_token": self.call["call_token"], "pcm16_base64": sound });
            tokio::time::sleep(Duration::from_millis(250)).await;
            harness.call("voice::call::push", push).await;
        }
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

/// With this server reading, and these yeses of its person.
async fn talk_read_at(reads: &str, agreed: Value) -> Talk {
    let dir = tempfile::tempdir().unwrap();
    let model = dir.path().join("model.bin");
    std::fs::write(&model, b"custom weights").unwrap();
    let whisper = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/whisper-cli.sh");
    let harness = Harness::start(json!({
        "stt": { "backend": "whisper_cpp",
                 "whisper_cpp": { "model": model, "command": whisper } },
        "tts": { "backend": "openai", "openai": { "base_url": reads } },
    }))
    .await;
    let worker = Command::new(env!("CARGO_BIN_EXE_voice"))
        .env("III_URL", &harness.url)
        .env_remove("III_CONFIG_NAME")
        .env("OTEL_ENABLED", "false")
        .env("NO_PROXY", "127.0.0.1")
        .env("HOME", dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn voice");
    let worker = Worker(worker);
    harness
        .until("voice::call::stop", |seen| {
            let ready = |id: &String| id == "voice::call::stop";
            seen.registered.iter().any(ready).then_some(())
        })
        .await;
    let start = json!({ "session_id": SIDE_CHAT, "output_function_id": APP, "language": "pt-BR",
                        "agreed": agreed });
    let call = harness.call("voice::call::start", start).await;
    Talk {
        harness,
        microphone: Microphone { call, seq: 0 },
        _worker: worker,
        _dir: dir,
    }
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
            let host = head.lines().find_map(|line| {
                let (name, value) = line.split_once(": ")?;
                let name = name.eq_ignore_ascii_case("host");
                name.then(|| value.split(':').next().unwrap_or_default().to_string())
            });
            let body: Value = serde_json::from_str(body).unwrap_or_default();
            let text = body["input"].as_str().unwrap_or_default().to_string();
            log.lock().unwrap().push((host.unwrap_or_default(), text));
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
        let changed = common::observed(
            "configuration::on-updated",
            &json!({ "id": "voice", "event_type": "configuration:updated" }),
        );
        talk.harness.call("voice::on-config-change", changed).await;
        let second = says(1, "One is still running.").await;
        assert_eq!(second, (then.into(), "One is still running.".into()));
    }
}
