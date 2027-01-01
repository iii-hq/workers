//! The sound of the microphone and of the voice that answers stays out of the
//! traces. The real `voice` binary runs against a loopback engine that keeps
//! every byte the worker sends it, on every connection, with its log at debug
//! and traces on. Only the answers of the calls may hold any of it.

#![cfg(unix)]

use std::collections::HashMap;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

/// Said to the worker and read aloud by it. Spelled only here.
const WORDS: &str = "Zanzibar marmalade";
/// A voice the speech service does not have.
const REFUSED: &str = "nobody";

/// Every frame the worker sent: the path of its connection, and its bytes.
type Wire = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

struct Engine {
    port: u16,
    wire: Wire,
    configuration: Value,
    /// Frames for the worker's bus connection.
    to_worker: mpsc::UnboundedSender<Value>,
    answers: Mutex<Vec<Value>>,
    /// What each registered function says about itself.
    registered: Mutex<HashMap<String, Value>>,
}

impl Engine {
    async fn start(configuration: Value) -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (to_worker, from_test) = mpsc::unbounded_channel();
        let engine = Arc::new(Self {
            port: listener.local_addr().unwrap().port(),
            wire: Wire::default(),
            configuration,
            to_worker,
            answers: Mutex::default(),
            registered: Mutex::default(),
        });
        let from_test = Arc::new(tokio::sync::Mutex::new(from_test));
        let accepting = engine.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                tokio::spawn(accepting.clone().serve(tcp, from_test.clone()));
            }
        });
        engine
    }

    async fn serve(
        self: Arc<Self>,
        tcp: TcpStream,
        from_test: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Value>>>,
    ) {
        let mut path = String::new();
        #[allow(clippy::result_large_err)]
        let seen = |request: &Request, response: Response| {
            path = request.uri().path().to_string();
            Ok(response)
        };
        let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, seen).await else {
            return;
        };
        let bus = path == "/" || path.is_empty();
        let mut from_test = if bus {
            let hello = json!({
                "type": "workerregistered",
                "worker_id": "voice-test",
                "features": ["observe.v1", "observe.v2"],
            });
            let _ = ws.send(WsMessage::Text(hello.to_string().into())).await;
            Some(from_test.lock().await)
        } else {
            None
        };
        loop {
            let inbound = tokio::select! {
                outbound = async { from_test.as_mut().unwrap().recv().await }, if bus => {
                    let Some(outbound) = outbound else { return };
                    let _ = ws.send(WsMessage::Text(outbound.to_string().into())).await;
                    continue;
                }
                inbound = ws.next() => inbound,
            };
            let Some(Ok(message)) = inbound else { return };
            let bytes = match &message {
                WsMessage::Text(text) => text.as_bytes().to_vec(),
                WsMessage::Binary(bytes) => bytes.to_vec(),
                _ => continue,
            };
            self.wire
                .lock()
                .unwrap()
                .push((path.clone(), bytes.clone()));
            let Some(frame) = bus
                .then(|| serde_json::from_slice::<Value>(&bytes).ok())
                .flatten()
            else {
                continue;
            };
            match frame["type"].as_str() {
                Some("registerfunction") => {
                    let id = frame["id"].as_str().unwrap().to_string();
                    let mut registered = self.registered.lock().unwrap();
                    registered.insert(id, frame);
                }
                Some("invocationresult") => self.answers.lock().unwrap().push(frame),
                Some("invokefunction") if frame["invocation_id"].is_string() => {
                    // Voice reads the deployment and its speech policy
                    // separately. This test starts with no language presets.
                    let value = match frame["data"]["id"].as_str() {
                        Some("voice") => self.configuration.clone(),
                        Some(id) if id.starts_with("voice-speech-") => json!({"speech": {}}),
                        _ => Value::Null,
                    };
                    let answer = json!({
                        "type": "invocationresult",
                        "invocation_id": frame["invocation_id"],
                        "function_id": frame["function_id"],
                        "result": { "value": value },
                    });
                    let _ = ws.send(WsMessage::Text(answer.to_string().into())).await;
                }
                _ => {}
            }
        }
    }

    async fn until<T>(&self, what: &str, mut look: impl FnMut(&Self) -> Option<T>) -> T {
        for _ in 0..600 {
            if let Some(found) = look(self) {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{what} never came");
    }

    /// Calls the worker as anybody on the bus does; the whole answer.
    async fn call(&self, number: u32, function_id: &str, data: Value) -> Value {
        self.call_as(number, function_id, data, Value::Null).await
    }

    /// The same, with who the engine says that calls.
    async fn call_as(&self, number: u32, function_id: &str, data: Value, caller: Value) -> Value {
        let id = format!("00000000-0000-4000-8000-{number:012}");
        self.to_worker
            .send(json!({
                "type": "invokefunction",
                "invocation_id": id,
                "function_id": function_id,
                "data": data,
                "caller": caller,
            }))
            .unwrap();
        self.until(function_id, |engine| {
            let answers = engine.answers.lock().unwrap();
            answers.iter().find(|a| a["invocation_id"] == id).cloned()
        })
        .await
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

/// A speech service that answers every text with `sound`, and the voice
/// [`REFUSED`] with an error that repeats the text.
async fn speech_service(sound: Vec<u8>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let mut asked = Vec::new();
            // The request is small, and its body ends with a brace.
            while !asked.ends_with(b"}") {
                let mut part = [0; 4096];
                match tcp.read(&mut part).await {
                    Ok(read) if read > 0 => asked.extend_from_slice(&part[..read]),
                    _ => break,
                }
            }
            let (status, body) = if holds(&asked, REFUSED) {
                let error = json!({ "error": {
                    "message": format!("this voice cannot read \"{WORDS}\""),
                    "type": "invalid_request_error",
                    "param": "voice",
                    "code": null,
                } });
                ("400 Bad Request", error.to_string().into_bytes())
            } else {
                ("200 OK", sound.clone())
            };
            let head = format!(
                "HTTP/1.1 {status}\r\ncontent-type: audio/wav\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = tcp.write_all(head.as_bytes()).await;
            let _ = tcp.write_all(&body).await;
        }
    });
    port
}

/// The spans that ended in one frame of telemetry. The SDK also announces each
/// span as it starts, by the same name, with a zero end and no payload yet:
/// that one proves nothing.
fn ended_spans(frame: &[u8]) -> Vec<String> {
    let json = frame.iter().position(|byte| *byte == b'{');
    let Some(Ok(batch)) = json.map(|at| serde_json::from_slice::<Value>(&frame[at..])) else {
        return Vec::new();
    };
    let each = |value: &Value, key: &str| value[key].as_array().cloned().unwrap_or_default();
    each(&batch, "resourceSpans")
        .iter()
        .flat_map(|resource| each(resource, "scopeSpans"))
        .flat_map(|scope| each(&scope, "spans"))
        .filter(|span| {
            span["endTimeUnixNano"]
                .as_str()
                .is_some_and(|end| end != "0")
        })
        .filter_map(|span| span["name"].as_str().map(str::to_string))
        .collect()
}

fn holds(bytes: &[u8], what: &str) -> bool {
    bytes.windows(what.len()).any(|w| w == what.as_bytes())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_sound_and_no_words_go_to_the_traces() {
    let base64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    let microphone: Vec<u8> = (0..3_200u32).map(|i| (i * 7 % 251) as u8).collect();
    let voice: Vec<u8> = (0..4_800u32).map(|i| (i * 11 % 241) as u8).collect();
    let service = speech_service(voice.clone()).await;
    let engine = Engine::start(json!({
        // It would send the words of a dictation to another worker. A call that
        // wants it all the same finds this model.
        "stt": { "cleanup": { "enabled": false, "model": "demo::scripted" } },
        "tts": {
            "backend": "openai",
            "openai": { "base_url": format!("http://127.0.0.1:{service}/v1") },
        },
    }))
    .await;
    let log = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("trace-payloads-{}.log", std::process::id()));
    let out = std::fs::File::create(&log).unwrap();
    let worker = Command::new(env!("CARGO_BIN_EXE_voice"))
        .env("III_URL", format!("ws://127.0.0.1:{}", engine.port))
        // Asked to keep payloads and to log more: neither may bring them back.
        .env("III_DISABLE_TRACE_PAYLOADS", "0")
        .env("RUST_LOG", "debug")
        .env_remove("III_CONFIG_NAME")
        .env_remove("OTEL_ENABLED")
        .env("NO_PROXY", "127.0.0.1")
        .env("HOME", env!("CARGO_TARGET_TMPDIR"))
        .stdout(Stdio::from(out.try_clone().unwrap()))
        .stderr(Stdio::from(out))
        .spawn()
        .expect("spawn voice");
    let mut worker = Worker(worker);
    // What each call gets, and what its answer says: a refusal is kept with its
    // span, so it names the field and never what was in it.
    let sound = base64(&microphone);
    let calls = [
        (
            "voice::dictation::push",
            json!({ "session_id": "d_0", "seq": 1, "pcm16_base64": sound }),
            "session_id",
        ),
        (
            "voice::dictation::push",
            json!({ "session_id": sound, "seq": 1, "pcm16_base64": "" }),
            "session_id",
        ),
        (
            "voice::dictation::push",
            json!({ "session_id": "d_0", "seq": sound, "pcm16_base64": "" }),
            "`seq` is not valid",
        ),
        (
            "voice::dictation::start",
            json!({ "output_function_id": WORDS }),
            "output_function_id",
        ),
        (
            "voice::dictation::start",
            json!({ "output_function_id": "app::words", "language": WORDS }),
            "`language`",
        ),
        (
            "voice::dictation::stop",
            json!({ "session_id": WORDS }),
            "session_id",
        ),
        ("voice::transcribe", json!({ "path": sound }), "`path`"),
        ("voice::transcribe", json!({ "path": WORDS }), "`path`"),
        (
            "voice::models::inspect_custom",
            json!({ "path": WORDS }),
            "`path`",
        ),
        ("voice::models::download", json!({ "id": WORDS }), "`id`"),
        ("voice::models::remove", json!({ "id": WORDS }), "`id`"),
        (
            "voice::choices::set",
            json!({ "for": "reading", "option": WORDS }),
            "`option`",
        ),
        (
            "voice::speak",
            json!({ "text": "Hi", "text_format": WORDS }),
            "`text_format` is not valid",
        ),
        (
            "voice::speak",
            json!({ "text": "Hi", "preset": WORDS }),
            "unknown preset",
        ),
        (
            "voice::presets::get",
            json!({ "id": WORDS }),
            "no preset with this id",
        ),
        (
            "voice::presets::set",
            json!({ "id": "a", "preset": { "chain": [], (WORDS): 1 } }),
            "`preset` is not valid",
        ),
        (
            "voice::presets::set",
            json!({ "id": WORDS, "preset": { "chain": [{"model": "sample"}] } }),
            "preset id",
        ),
        (
            "voice::settings::set",
            json!({ "settings": { "languages": { "en": { "speak": WORDS } } } }),
            "speak",
        ),
        (
            "voice::settings::set",
            json!({ "settings": { "presets": { (WORDS): { "chain": false } } } }),
            "`settings` is not valid",
        ),
        (
            "voice::settings::set",
            json!({ "settings": [0, 1.0, null, { (WORDS): false }] }),
            "`settings` is not valid",
        ),
        // The service refuses this voice, and repeats the text as it does.
        (
            "voice::speak",
            json!({ "text": WORDS, "voice": REFUSED }),
            "400 Bad Request (invalid_request_error, voice)",
        ),
        (
            "voice::call::push",
            json!({ "call_id": "c_0", "seq": 1, "pcm16_base64": sound }),
            "call_not_found",
        ),
        (
            "voice::call::push",
            json!({ "call_id": sound, "call_token": WORDS, "seq": 1, "pcm16_base64": "" }),
            "call_id",
        ),
        (
            "voice::call::push",
            json!({ "call_id": "c_0", "seq": 1, "pcm16_base64": "", "playing": sound }),
            "`playing` is not valid",
        ),
        (
            "voice::call::cut",
            json!({ "call_id": WORDS, "call_token": WORDS }),
            "call_id",
        ),
        (
            "voice::call::stop",
            json!({ "call_id": WORDS, "call_token": WORDS }),
            "call_id",
        ),
        (
            "voice::call::start",
            json!({ "session_id": WORDS, "output_function_id": "app::voice-call" }),
            "harness_missing",
        ),
        (
            "voice::cleanup",
            json!({ "text": WORDS, "cleanup": WORDS }),
            "`cleanup` is not valid",
        ),
        // The model gets the words, and its answer is no clean-up of them.
        (
            "voice::cleanup",
            json!({ "text": format!("{WORDS} goes out today"), "hints": [WORDS], "cleanup": true }),
            "does not look like a clean-up",
        ),
        (
            "voice::talk::push",
            json!({ "talk_id": "k_0", "talk_token": WORDS, "seq": 1, "pcm16_base64": sound }),
            "talk_not_found",
        ),
        (
            "voice::talk::push",
            json!({ "talk_id": "k_0", "talk_token": WORDS, "seq": sound, "pcm16_base64": "" }),
            "`seq` is not valid",
        ),
        (
            "voice::talk::hush",
            json!({ "talk_id": WORDS, "talk_token": WORDS }),
            "talk_id",
        ),
        (
            "voice::talk::stop",
            json!({ "talk_id": WORDS, "talk_token": WORDS }),
            "talk_id",
        ),
        (
            "voice::talk::start",
            json!({ "session_id": WORDS, "output_function_id": "app::talk" }),
            "harness_missing",
        ),
        ("voice::speak", json!({ "text": WORDS }), "audio_base64"),
        ("voice::doctor", json!({}), "keeps"),
    ];
    // The last one that the worker registers is not among the calls.
    let last = ["voice::choices::check", "voice::voices::sample"];
    for function_id in calls.iter().map(|call| call.0).chain(last) {
        engine
            .until(function_id, |engine| {
                let registered = engine.registered.lock().unwrap();
                registered.contains_key(function_id).then_some(())
            })
            .await;
    }

    {
        // Ten spans a second would bury the rest of a trace page.
        let registered = engine.registered.lock().unwrap();
        for push in [
            "voice::call::push",
            "voice::talk::push",
            "voice::dictation::push",
        ] {
            assert_eq!(registered[push]["metadata"]["trace_hidden"], true, "{push}");
        }
        assert_ne!(registered["voice::speak"]["metadata"]["trace_hidden"], true);
        // Who observes a function gets its sound, or the token of a call.
        let sealed = |id: &str| registered[id]["observable"] == false;
        for id in [
            "dictation::push",
            "transcribe",
            "cleanup",
            "speak",
            "choices::check",
            "voices::sample",
            "settings::get",
            "settings::set",
            "presets::list",
            "presets::get",
            "presets::set",
            "presets::remove",
        ] {
            assert!(sealed(&format!("voice::{id}")), "{id}");
        }
        for id in ["start", "push", "cut", "stop"] {
            assert!(sealed(&format!("voice::call::{id}")), "{id}");
        }
        for id in ["start", "push", "hush", "stop"] {
            assert!(sealed(&format!("voice::talk::{id}")), "{id}");
        }
        for id in [
            "voice::on-transcript",
            "voice::on-call",
            "voice::doctor",
            "voice::on-settings-changed",
        ] {
            assert!(!sealed(id), "{id}");
        }
    }

    let mut answers = Vec::new();
    for (number, (function_id, data, says)) in (1..).zip(&calls) {
        let answer = engine.call(number, function_id, data.clone()).await;
        assert!(answer.to_string().contains(says), "{function_id}: {answer}");
        let answered = ["audio_base64", "keeps", "does not look like a clean-up"];
        let refused = !answered.contains(says);
        assert_eq!(
            answer["error"].is_object(),
            refused,
            "{function_id}: {answer}"
        );
        if refused {
            assert!(
                !answer.to_string().contains(WORDS),
                "{function_id} repeated the input"
            );
        }
        answers.push(answer);
    }
    // The yes to a pipe is no yes to who hears the person, nor to a download,
    // nor to what a service charges for.
    let step = json!({ "worker_id": "c-fp", "worker_name": "fp" });
    let choice = json!({ "for": "listening", "option": "off" });
    let calls_of_a_step = [
        ("voice::settings::get", json!({}), true),
        ("voice::settings::set", json!({"settings":{}}), true),
        ("voice::presets::list", json!({}), true),
        ("voice::presets::get", json!({"id":"test"}), true),
        (
            "voice::presets::set",
            json!({"id":"test","preset":{"chain":[]}}),
            true,
        ),
        ("voice::presets::remove", json!({"id":"test"}), true),
        ("voice::choices::set", choice.clone(), true),
        ("voice::choices::check", choice.clone(), true),
        ("voice::choices::remove", json!({ "option": "off" }), true),
        (
            "voice::voices::sample",
            json!({ "option": "off", "voice": "any" }),
            true,
        ),
        (
            "voice::models::download",
            json!({ "id": "no-such-model" }),
            true,
        ),
        (
            "voice::models::remove",
            json!({ "id": "no-such-model" }),
            true,
        ),
        (
            "voice::call::start",
            json!({ "session_id": "s_0", "output_function_id": "app::voice-call" }),
            true,
        ),
        (
            "voice::talk::start",
            json!({ "session_id": "s_0", "output_function_id": "app::talk" }),
            true,
        ),
        // The text would go to the speech service; the sound stays here.
        ("voice::speak", json!({ "text": "Hi" }), true),
        (
            "voice::transcribe",
            json!({ "path": "/nowhere.wav" }),
            false,
        ),
        ("voice::models::list", json!({}), false),
        ("voice::choices::list", json!({}), false),
    ];
    for (number, (function_id, data, refused)) in (100..).zip(calls_of_a_step) {
        let answer = engine
            .call_as(number, function_id, data, step.clone())
            .await;
        let says = answer.to_string().contains("not supported as a step");
        assert_eq!(says, refused, "{function_id}: {answer}");
    }
    let [.., spoken, doctor] = &answers[..] else {
        unreachable!()
    };
    assert_eq!(spoken["result"]["audio_base64"], base64(&voice), "{spoken}");
    // The worker says what the rest of this test finds.
    assert_eq!(
        doctor["result"]["keeps"],
        json!({ "sound": false, "words": false }),
        "{doctor}"
    );

    // A span carries its payloads once it ends, and leaves in a later batch.
    for (function_id, ..) in &calls {
        let span = format!("execute {function_id}");
        let made = calls.iter().filter(|(id, ..)| id == function_id).count();
        engine
            .until(&format!("the ended spans of {function_id}"), |engine| {
                let wire = engine.wire.lock().unwrap();
                let frames = wire.iter().filter(|(path, _)| path == "/otel");
                let ended = frames.flat_map(|(_, bytes)| ended_spans(bytes));
                (ended.filter(|name| *name == span).count() >= made).then_some(())
            })
            .await;
    }

    let stopped = Command::new("kill")
        .args(["-TERM", &worker.0.id().to_string()])
        .status()
        .unwrap();
    assert!(stopped.success());
    tokio::task::spawn_blocking(move || worker.0.wait())
        .await
        .unwrap()
        .unwrap();

    let wire = std::mem::take(&mut *engine.wire.lock().unwrap());
    let traces: Vec<_> = wire.iter().filter(|(path, _)| path == "/otel").collect();
    let logged = std::fs::read(&log).unwrap();
    std::fs::remove_file(&log).unwrap();
    assert!(holds(&logged, "voice worker ready"), "the log was not kept");
    // Any part of it, wherever it would start.
    let marks = [
        ("the microphone", base64(&microphone)[400..480].to_string()),
        ("the voice", base64(&voice)[400..480].to_string()),
        ("the words", WORDS.to_string()),
    ];
    for (what, mark) in marks {
        let kept = traces.iter().any(|(_, bytes)| holds(bytes, &mark));
        assert!(!kept, "{what} went to the traces");
        assert!(!holds(&logged, &mark), "{what} went to the log");
    }
}
