//! Against a server that speaks as OpenAI's reference of the primary
//! WebSocket says. Nothing here reaches OpenAI.

use std::sync::{Arc, Mutex};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::{WebSocketStream, accept_async, accept_hdr_async};

use super::*;

const KEY: &str = "test-key";
const SOON: Limits = Limits {
    connect: Duration::from_millis(400),
    send: Duration::from_millis(400),
    close: Duration::from_millis(400),
    whole: Duration::from_secs(20),
};

/// What the service of a test got.
#[derive(Debug, Default)]
struct Got {
    uri: String,
    key: String,
    /// Every message, in order; the sound as `audio:<bytes>`.
    said: Vec<Value>,
    /// The connection is gone.
    closed: bool,
}

impl Got {
    fn kinds(&self) -> Vec<String> {
        let kind = |said: &Value| said["type"].as_str().unwrap().to_string();
        self.said.iter().map(kind).collect()
    }

    fn find(&self, kind: &str) -> Value {
        let found = self.said.iter().find(|said| said["type"] == kind);
        found
            .unwrap_or_else(|| panic!("no {kind}: {:?}", self.kinds()))
            .clone()
    }
}

async fn until(what: impl Fn() -> bool) {
    for _ in 0..300 {
        if what() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it did not come");
}

/// What it says to a message of ours.
type Says = Box<dyn Fn(&Value) -> Vec<Value> + Send + Sync>;

/// Accepts the session, and closes it when asked to.
fn agreeable(event: &Value) -> Vec<Value> {
    match event["type"].as_str().unwrap() {
        "session.start" => vec![started()],
        "session.close" => vec![closed("close_requested", 12.5)],
        _ => vec![],
    }
}

fn started() -> Value {
    json!({ "type": "session.started", "event_id": "e1",
        "session": { "id": "live_1", "expires_at": 1_788_307_200, "status": "active" } })
}

fn closed(reason: &str, seconds: f64) -> Value {
    json!({ "type": "session.closed", "reason": reason, "usage": { "seconds": seconds } })
}

struct Service {
    url: String,
    got: Arc<Mutex<Got>>,
    /// Says something by itself; `null` hangs up.
    push: tokio::sync::mpsc::UnboundedSender<Value>,
}

/// `refuses`: the answer to the handshake.
async fn service(refuses: Option<(u16, &'static str)>, says: Says) -> Service {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/v1/live/sessions", listener.local_addr().unwrap());
    let got = Arc::new(Mutex::new(Got::default()));
    let log = got.clone();
    let (push, mut pushed) = tokio::sync::mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let asked = log.clone();
        #[allow(clippy::result_large_err)]
        let shake = move |request: &Request, response: Response| {
            let mut got = asked.lock().unwrap();
            got.uri = request.uri().to_string();
            let key = request.headers().get("authorization").unwrap();
            got.key = key.to_str().unwrap().to_string();
            match refuses {
                None => Ok(response),
                Some((status, body)) => {
                    let mut no = ErrorResponse::new(Some(body.to_string()));
                    *no.status_mut() = status.try_into().unwrap();
                    Err(no)
                }
            }
        };
        let Ok(mut socket) = accept_hdr_async(socket, shake).await else {
            return;
        };
        loop {
            let answers = tokio::select! {
                message = socket.next() => match message {
                    Some(Ok(Message::Text(text))) => {
                        let mut event: Value = serde_json::from_str(&text).unwrap();
                        if let Some(audio) = event["audio"].as_str() {
                            let sound = base64::engine::general_purpose::STANDARD.decode(audio);
                            event["bytes"] = json!(sound.unwrap().len());
                        }
                        let answers = says(&event);
                        log.lock().unwrap().said.push(event);
                        answers
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    Some(Ok(_)) => continue,
                },
                Some(event) = pushed.recv() => vec![event],
            };
            for answer in answers {
                if answer.is_null() {
                    log.lock().unwrap().closed = true;
                    return;
                }
                let last = answer["type"] == "session.closed";
                let _ = socket.send(Message::text(answer.to_string())).await;
                if last {
                    let _ = socket.close(None).await;
                }
            }
        }
        log.lock().unwrap().closed = true;
    });
    Service { url, got, push }
}

/// A talk that goes on.
struct Talk {
    /// The caller's stream. Dropped, it ends.
    input: Option<UnboundedSender<Result<ChannelItem, Error>>>,
    output: mpsc::Receiver<Out>,
    talking: tokio::task::JoinHandle<Result<TalkEnd, Error>>,
}

fn request(extra: Value) -> TalkRequest {
    let end = |id: &str, direction: &str| json!({ "channel_id": id, "access_key": "k", "direction": direction });
    let mut whole = json!({
        "instructions": "Be brief.",
        "input": end("input", "read"),
        "output": end("output", "write"),
    });
    for (name, value) in extra.as_object().unwrap() {
        whole[name] = value.clone();
    }
    serde_json::from_value(whole).unwrap()
}

impl Talk {
    fn with(url: &str, limits: Limits) -> Self {
        let (input, heard): (_, UnboundedReceiver<_>) = unbounded();
        let (out, output) = mpsc::channel(64);
        let start = Start {
            model: DEFAULT_MODEL.into(),
            session: json!({ "model": DEFAULT_MODEL }),
        };
        let url = url.to_string();
        let talking =
            tokio::spawn(async move { converse(&url, KEY, &start, heard, &out, limits).await });
        Self {
            input: Some(input),
            output,
            talking,
        }
    }

    fn sound(&self, bytes: usize) {
        self.frame(ChannelItem::Binary(vec![7; bytes]));
    }

    fn tell(&self, message: Value) {
        self.frame(ChannelItem::Text(message.to_string()));
    }

    fn frame(&self, frame: ChannelItem) {
        self.input
            .as_ref()
            .unwrap()
            .unbounded_send(Ok(frame))
            .unwrap();
    }

    async fn next(&mut self) -> Out {
        let next = tokio::time::timeout(Duration::from_secs(3), self.output.recv());
        next.await.expect("in time").expect("it goes on")
    }

    async fn end(mut self) -> Result<TalkEnd, String> {
        drop(self.input.take());
        self.over().await
    }

    async fn over(self) -> Result<TalkEnd, String> {
        let ended = tokio::time::timeout(Duration::from_secs(5), self.talking).await;
        ended
            .expect("a talk ends by itself")
            .unwrap()
            .map_err(|e| e.to_string())
    }
}

#[tokio::test]
async fn both_talk_at_once_and_the_time_is_theirs() {
    let says: Says = Box::new(|event| match event["type"].as_str().unwrap() {
        "session.input_audio.append" => vec![
            json!({ "type": "session.input_transcript.delta", "delta": "Que horas",
                "start_ms": 120, "end_ms": 640, "event_id": "e2" }),
            json!({ "type": "session.output_audio.delta", "delta": "AQID" }),
            json!({ "type": "session.output_transcript.delta", "delta": "São dez.",
                "start_ms": 700, "end_ms": 900, "event_id": "e3" }),
            json!({ "type": "session.usage.updated", "usage": { "seconds": 3 },
                "context_window": { "usage_ratio": 0.25 } }),
            json!({ "type": "session.something.new", "delta": "?" }),
        ],
        _ => agreeable(event),
    });
    let service = service(None, says).await;
    let mut talk = Talk::with(&service.url, SOON);
    let event = |event: Value| Out::Event(event);
    assert_eq!(
        talk.next().await,
        event(json!({ "type": "started", "expires_at": 1_788_307_200 }))
    );
    talk.sound(640);
    assert_eq!(
        talk.next().await,
        event(json!({ "type": "heard", "text": "Que horas", "start_ms": 120, "end_ms": 640 }))
    );
    assert_eq!(talk.next().await, Out::Sound(vec![1, 2, 3]));
    assert_eq!(
        talk.next().await,
        event(json!({ "type": "spoken", "text": "São dez.", "start_ms": 700, "end_ms": 900 }))
    );
    assert_eq!(
        talk.next().await,
        event(json!({ "type": "usage", "seconds": 3.0, "context": 0.25 }))
    );
    let end = talk.end().await.unwrap();
    assert_eq!(
        end,
        TalkEnd {
            model: DEFAULT_MODEL.into(),
            seconds: 12.5,
            reason: "close_requested".into(),
            confirmed: true,
        }
    );
    until(|| service.got.lock().unwrap().closed).await;
    let got = service.got.lock().unwrap();
    // The key is in the header and nowhere in the address.
    assert_eq!(got.key, "Bearer test-key");
    assert_eq!(got.uri, "/v1/live/sessions");
    assert_eq!(
        got.kinds(),
        [
            "session.start",
            "session.input_audio.append",
            "session.close"
        ]
    );
    assert_eq!(got.said[1]["bytes"], 640);
}

#[test]
fn a_talk_starts_as_their_reference_says() {
    let start = Start::of(&request(json!({
        "voice": "bossa",
        "sample_rate": 16_000,
        "history": [
            { "role": "developer", "text": "They work on the shop." },
            { "role": "user", "text": "Oi." },
            { "role": "assistant", "text": "  " },
            { "role": "assistant", "text": "Olá." },
        ],
    })))
    .unwrap();
    assert_eq!(start.model, "gpt-live-1.2");
    let text = |role: &str, kind: &str, text: &str| json!({ "type": "message", "role": role, "content": [{ "type": kind, "text": text }] });
    assert_eq!(
        start.session,
        json!({
            "model": "gpt-live-1.2",
            "instructions": "Be brief.",
            "input": [
                text("developer", "input_text", "They work on the shop."),
                text("user", "input_text", "Oi."),
                text("assistant", "output_text", "Olá."),
            ],
            "audio": {
                "format": { "type": "audio/pcm", "rate": 16_000 },
                "output": { "voice": "bossa" },
            },
            "delegation": { "type": "client" },
            "store": false,
        })
    );
}

#[test]
fn what_their_limits_refuse_never_opens_a_session() {
    let many = vec![json!({ "role": "user", "text": "Oi." }); 129];
    for (bad, says) in [
        (json!({ "sample_rate": 48_000 }), "sample_rate"),
        (json!({ "history": many }), "128 messages"),
        (json!({ "voice": "a/b" }), "no name"),
        (json!({ "model": "x\ny" }), "no name"),
    ] {
        let error = Start::of(&request(bad)).unwrap_err().to_string();
        assert!(error.contains("provider/invalid_input"), "{error}");
        assert!(error.contains(says), "{error}");
    }
}

#[tokio::test]
async fn what_it_cannot_answer_is_asked_here_and_told_back() {
    let says: Says = Box::new(|event| match event["type"].as_str().unwrap() {
        "session.input_audio.append" => vec![json!({ "type": "session.delegation.created",
            "offset_ms": 900,
            "delegation": { "id": "item_9", "type": "delegation", "target": "client" } })],
        kind @ ("session.commentary.append"
        | "session.thinking.append"
        | "session.instructions.append") => {
            vec![json!({ "type": format!("{kind}ed"), "client_event_id": event["event_id"] })]
        }
        _ => agreeable(event),
    });
    let service = service(None, says).await;
    let mut talk = Talk::with(&service.url, SOON);
    talk.next().await;
    talk.sound(320);
    assert_eq!(
        talk.next().await,
        Out::Event(json!({ "type": "asks", "id": "item_9" }))
    );
    for (id, how, of) in [
        ("p1", "progress", json!("item_9")),
        ("a1", "answer", json!("item_9")),
        ("i1", "instruct", Value::Null),
    ] {
        talk.tell(json!({ "type": "tell", "id": id, "how": how, "for": of, "text": id }));
        assert_eq!(
            talk.next().await,
            Out::Event(json!({ "type": "told", "id": id }))
        );
    }
    talk.tell(json!({ "type": "mute" }));
    talk.tell(json!({ "type": "unmute" }));
    talk.end().await.unwrap();
    let got = service.got.lock().unwrap();
    assert_eq!(
        got.find("session.commentary.append"),
        json!({ "type": "session.commentary.append", "event_id": "a1",
            "delegation_id": "item_9", "content": "a1" })
    );
    assert_eq!(
        got.find("session.thinking.append")["delegation_id"],
        "item_9"
    );
    // It must be there, and null: a text for the whole session.
    let whole = got.find("session.instructions.append");
    assert_eq!(whole.get("delegation_id"), Some(&Value::Null));
    assert_eq!(
        got.kinds()[5..],
        [
            "session.input_audio.mute",
            "session.input_audio.unmute",
            "session.close"
        ]
    );
}

#[tokio::test]
async fn nothing_that_is_said_leaves_before_the_session_is_accepted() {
    let service = service(None, Box::new(|_| vec![])).await;
    let talk = Talk::with(&service.url, SOON);
    talk.sound(320);
    let error = talk.over().await.unwrap_err();
    assert!(error.contains("provider/upstream_transient"), "{error}");
    assert!(error.contains("no answer in time"), "{error}");
    until(|| service.got.lock().unwrap().closed).await;
    assert_eq!(service.got.lock().unwrap().kinds(), ["session.start"]);
}

#[tokio::test]
async fn a_refusal_keeps_its_meaning_and_not_the_key() {
    for (status, body, code) in [
        (
            401,
            r#"{"error":{"type":"invalid_request_error","code":"invalid_api_key","message":"Incorrect API key provided: test-key."}}"#,
            "provider/auth_expired",
        ),
        (403, "", "provider/permission_denied"),
        (
            429,
            r#"{"error":{"type":"insufficient_quota","code":"insufficient_quota","message":"You exceeded your quota."}}"#,
            "provider/quota_exceeded",
        ),
        (429, "{}", "provider/rate_limited"),
        (503, "", "provider/upstream_transient"),
    ] {
        let service = service(Some((status, body)), Box::new(agreeable)).await;
        let error = Talk::with(&service.url, SOON).over().await.unwrap_err();
        assert!(error.contains(code), "{status}: {error}");
        assert!(!error.contains(KEY), "{error}");
    }
    let says: Says = Box::new(|_| {
        vec![
            json!({ "type": "error", "error": { "type": "invalid_request_error",
            "code": "model_not_found", "message": "No access for test-key." } }),
        ]
    });
    let service = service(None, says).await;
    let error = Talk::with(&service.url, SOON).over().await.unwrap_err();
    assert!(error.contains("provider/model_not_found"), "{error}");
    assert!(error.contains("No access for [key]."), "{error}");
}

#[tokio::test]
async fn an_error_on_the_way_is_a_note_and_the_talk_goes_on() {
    let service = service(None, Box::new(agreeable)).await;
    let mut talk = Talk::with(&service.url, SOON);
    talk.next().await;
    let error = json!({ "type": "error", "error": { "type": "invalid_request_error",
        "code": null, "message": "test-key cannot do that" } });
    service.push.send(error).unwrap();
    assert_eq!(
        talk.next().await,
        Out::Event(json!({ "type": "note", "code": "invalid_request_error",
            "message": "[key] cannot do that" }))
    );
    assert!(talk.end().await.unwrap().confirmed);
}

#[tokio::test]
async fn a_talk_nobody_hears_is_closed_at_the_service() {
    let service = service(None, Box::new(agreeable)).await;
    let mut talk = Talk::with(&service.url, SOON);
    talk.next().await;
    talk.output.close();
    let error = talk.over().await.unwrap_err();
    assert!(error.contains("provider/cancelled"), "{error}");
    let got = service.got.lock().unwrap();
    assert_eq!(got.kinds(), ["session.start", "session.close"]);
}

#[tokio::test]
async fn a_sound_given_up_ends_the_talk_and_its_time_is_known() {
    let service = service(None, Box::new(agreeable)).await;
    let mut talk = Talk::with(&service.url, SOON);
    talk.next().await;
    let gone = Error::Handler("the reader left".into());
    let input = talk.input.as_ref().unwrap();
    input.unbounded_send(Err(gone)).unwrap();
    let end = talk.over().await.unwrap();
    assert_eq!((end.seconds, end.confirmed), (12.5, true));
}

#[tokio::test]
async fn a_message_that_is_not_one_ends_it_too() {
    let service = service(None, Box::new(agreeable)).await;
    let mut talk = Talk::with(&service.url, SOON);
    talk.next().await;
    talk.tell(json!({ "type": "sing" }));
    let error = talk.over().await.unwrap_err();
    assert!(error.contains("a message of `input`"), "{error}");
    let got = service.got.lock().unwrap();
    assert_eq!(got.kinds(), ["session.start", "session.close"]);
}

// Prevents: a talk that ends because of one long text.
#[test]
fn a_text_told_that_is_too_long_is_cut_and_goes() {
    let long = "é".repeat(MOST_TOLD_CHARS + 9);
    let tell = json!({ "type": "tell", "id": "a", "how": "progress", "text": long });
    let message = message_of(ChannelItem::Text(tell.to_string()))
        .unwrap()
        .unwrap();
    assert_eq!(message["type"], "session.thinking.append");
    let content = message["content"].as_str().unwrap();
    assert_eq!(content.chars().count(), MOST_TOLD_CHARS);
}

#[tokio::test]
async fn without_their_goodbye_the_time_is_the_last_they_told() {
    let usage = json!({ "type": "session.usage.updated", "usage": { "seconds": 9 } });
    let says: Says = Box::new(move |event| match event["type"].as_str().unwrap() {
        "session.input_audio.append" => vec![usage.clone(), Value::Null],
        "session.close" => vec![],
        _ => agreeable(event),
    });
    // It hangs up by itself.
    let service = service(None, says).await;
    let mut talk = Talk::with(&service.url, SOON);
    talk.next().await;
    talk.sound(320);
    let end = talk.over().await.unwrap();
    assert_eq!(end.reason, "connection_lost");
    assert_eq!((end.seconds, end.confirmed), (9.0, false));
}

#[tokio::test]
async fn a_service_that_never_says_goodbye_is_not_waited_for() {
    let says: Says = Box::new(|event| match event["type"].as_str().unwrap() {
        "session.close" => vec![],
        _ => agreeable(event),
    });
    let service = service(None, says).await;
    let mut talk = Talk::with(&service.url, SOON);
    talk.next().await;
    let end = talk.end().await.unwrap();
    assert_eq!(end.reason, "close_requested");
    assert!(!end.confirmed);
    until(|| service.got.lock().unwrap().closed).await;
}

#[tokio::test]
async fn why_they_ended_it_is_told() {
    for reason in ["expired", "content"] {
        let service = service(None, Box::new(agreeable)).await;
        let mut talk = Talk::with(&service.url, SOON);
        talk.next().await;
        service.push.send(closed(reason, 61.0)).unwrap();
        let end = talk.over().await.unwrap();
        assert_eq!(end.reason, reason);
        assert_eq!((end.seconds, end.confirmed), (61.0, true));
    }
}

#[tokio::test]
async fn a_talk_is_not_open_for_ever() {
    let service = service(None, Box::new(agreeable)).await;
    let short = Limits {
        whole: Duration::from_millis(300),
        ..SOON
    };
    let talk = Talk::with(&service.url, short);
    let _open = talk.input.clone();
    assert_eq!(talk.over().await.unwrap().reason, "close_requested");
}

#[test]
fn the_sessions_are_beside_the_endpoint_of_the_key() {
    for (api_url, url) in [
        (
            crate::config::DEFAULT_API_URL,
            "wss://api.openai.com/v1/live/sessions",
        ),
        (
            "https://eu.api.openai.com/v1/chat/completions?x=1",
            "wss://eu.api.openai.com/v1/live/sessions",
        ),
        (
            "http://127.0.0.1:9/v1/responses",
            "ws://127.0.0.1:9/v1/live/sessions",
        ),
    ] {
        assert_eq!(sessions_url(api_url).unwrap(), url);
    }
    // Never a guess: the key would go to it.
    let error = sessions_url("https://gateway.example/llm").unwrap_err();
    assert!(error.to_string().contains("provider/config"), "{error}");
}

/// A local engine: it answers what the state and the router keep, and is the
/// other end of the two streams.
struct Bus {
    api_url: String,
    key: Option<&'static str>,
    /// How many times the key was resolved.
    resolved: Mutex<usize>,
    /// What was written to the stream; `None` at its end.
    output: Mutex<Vec<Option<Message>>>,
}

impl Bus {
    async fn start(api_url: String, key: Option<&'static str>) -> (Arc<Self>, IIIClient) {
        let bus = Arc::new(Self {
            api_url,
            key,
            resolved: Mutex::default(),
            output: Mutex::default(),
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let all = bus.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                tokio::spawn(all.clone().serve(tcp));
            }
        });
        let iii = iii_sdk::register_worker(&url, iii_sdk::InitOptions::default());
        (bus, iii)
    }

    async fn serve(self: Arc<Self>, tcp: TcpStream) {
        let mut path = String::new();
        #[allow(clippy::result_large_err)]
        let shake = |request: &Request, response: Response| {
            path = request.uri().path().to_string();
            Ok(response)
        };
        let Ok(mut ws) = accept_hdr_async(tcp, shake).await else {
            return;
        };
        match path.as_str() {
            "/ws/channels/output" => {
                while let Some(Ok(message)) = ws.next().await {
                    if message.is_text() || message.is_binary() {
                        self.output.lock().unwrap().push(Some(message));
                    }
                }
                self.output.lock().unwrap().push(None);
            }
            "/ws/channels/input" => {
                let _ = ws.send(Message::binary(vec![7; 320])).await;
                tokio::time::sleep(Duration::from_millis(200)).await;
                let _ = ws.close(None).await;
                while let Some(Ok(_)) = ws.next().await {}
            }
            _ => self.answer(ws).await,
        }
    }

    async fn answer(&self, mut ws: WebSocketStream<TcpStream>) {
        let hello = json!({ "type": "workerregistered", "worker_id": "test" });
        let _ = ws.send(Message::text(hello.to_string())).await;
        while let Some(Ok(message)) = ws.next().await {
            let Message::Text(text) = message else {
                continue;
            };
            let frame: Value = serde_json::from_str(&text).unwrap();
            if frame["type"] != "invokefunction" || !frame["invocation_id"].is_string() {
                continue;
            }
            let id = frame["function_id"].as_str().unwrap();
            let result = match id {
                "state::get" => json!("token"),
                "router::provider::resolve" => {
                    *self.resolved.lock().unwrap() += 1;
                    json!({
                        "configured": self.key.is_some(),
                        "source": "config",
                        "api_url": self.api_url,
                        "credential": self.key.map(|key| json!({ "type": "api_key", "key": key })),
                    })
                }
                other => panic!("{other} is not here"),
            };
            let answer = json!({ "type": "invocationresult", "function_id": id,
                "invocation_id": frame["invocation_id"], "result": result });
            let _ = ws.send(Message::text(answer.to_string())).await;
        }
    }

    async fn output_ends(&self) {
        until(|| self.output.lock().unwrap().last() == Some(&None)).await;
    }
}

async fn talk_on(bus: &IIIClient, cache: &ScaffoldCache) -> Result<TalkEnd, String> {
    let request = request(json!({}));
    request.input.bind(bus);
    request.output.bind(bus);
    let talked = tokio::time::timeout(Duration::from_secs(10), talk(bus, cache, request));
    talked.await.expect("it ends").map_err(|e| e.to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_talk_goes_through_the_callers_streams_with_the_routers_key() {
    let says: Says = Box::new(|event| match event["type"].as_str().unwrap() {
        "session.input_audio.append" => {
            vec![json!({ "type": "session.output_audio.delta", "delta": "AQID" })]
        }
        _ => agreeable(event),
    });
    let service = service(None, says).await;
    let api_url = service
        .url
        .replace("ws://", "http://")
        .replace("live/sessions", "responses");
    let (bus, iii) = Bus::start(api_url, Some(KEY)).await;
    let end = talk_on(&iii, &ScaffoldCache::new()).await.unwrap();
    assert_eq!((end.seconds, end.confirmed), (12.5, true));
    bus.output_ends().await;
    let output = bus.output.lock().unwrap();
    let Some(Message::Text(started)) = &output[0] else {
        panic!("{output:?}");
    };
    assert!(started.contains("\"started\""), "{started}");
    assert_eq!(output[1], Some(Message::binary(vec![1, 2, 3])));
    assert_eq!(service.got.lock().unwrap().key, "Bearer test-key");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_key_it_says_so_and_ends_the_stream() {
    let (bus, iii) = Bus::start("http://127.0.0.1:9/v1/responses".into(), None).await;
    let error = talk_on(&iii, &ScaffoldCache::new()).await.unwrap_err();
    assert!(error.contains("provider/not_configured"), "{error}");
    // Whoever reads it is not left waiting.
    bus.output_ends().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_they_refuse_is_asked_for_again() {
    let service = service(Some((401, "")), Box::new(agreeable)).await;
    let api_url = service
        .url
        .replace("ws://", "http://")
        .replace("live/sessions", "responses");
    let (bus, iii) = Bus::start(api_url, Some(KEY)).await;
    let cache = ScaffoldCache::new();
    let error = talk_on(&iii, &cache).await.unwrap_err();
    assert!(error.contains("provider/auth_expired"), "{error}");
    resolved(&iii, &cache).await.unwrap();
    assert_eq!(*bus.resolved.lock().unwrap(), 2);
}

/// Answers one request to their model endpoint, and gives what was asked.
async fn models(status: u16, body: &'static str) -> (String, tokio::task::JoinHandle<String>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/responses", listener.local_addr().unwrap());
    let asked = tokio::spawn(async move {
        let (mut tcp, _) = listener.accept().await.unwrap();
        let mut request = vec![0; 8192];
        let read = tcp.read(&mut request).await.unwrap();
        let answer = format!(
            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        tcp.write_all(answer.as_bytes()).await.unwrap();
        String::from_utf8_lossy(&request[..read]).into_owned()
    });
    (url, asked)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whether_it_can_talk_is_known_for_free() {
    let http = reqwest::Client::new();
    let refused = r#"{"error":{"message":"Incorrect API key provided: test-key"}}"#;
    for (status, body, state) in [
        (200, r#"{"id":"gpt-live-1.2"}"#, TalkState::Ready),
        (401, refused, TalkState::KeyRefused),
        (404, "{}", TalkState::NoModel),
        (500, "", TalkState::Unknown),
    ] {
        let (url, asked) = models(status, body).await;
        let (_bus, iii) = Bus::start(url, Some(KEY)).await;
        let cache = ScaffoldCache::new();
        let options = options(&iii, &http, &cache, TalkOptionsRequest::default());
        let options = options.await.unwrap();
        assert_eq!(options.state, state, "{status}");
        let asked = asked.await.unwrap();
        // A model by its name: no session, nothing billed.
        assert!(asked.starts_with("GET /v1/models/gpt-live-1.2 "), "{asked}");
        let told = serde_json::to_string(&options).unwrap();
        assert!(!told.contains(KEY), "{told}");
        assert_eq!(options.models[0].usd_per_minute, Some(0.05));
        let brazilian = options
            .voices
            .iter()
            .find(|v| v.language == "pt-BR")
            .unwrap();
        assert_eq!(brazilian.id, "bossa");
    }
    let (_bus, iii) = Bus::start("http://127.0.0.1:9/v1/responses".into(), None).await;
    let request = TalkOptionsRequest::default();
    let options = options(&iii, &http, &ScaffoldCache::new(), request)
        .await
        .unwrap();
    assert_eq!(options.state, TalkState::NoKey);
    assert_eq!(options.key_name.as_deref(), Some("OPENAI_API_KEY"));
}

/// Reads nothing after the handshake.
#[tokio::test]
async fn a_service_that_stops_taking_the_sound_ends_the_talk() {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.set_recv_buffer_size(8 * 1024).unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = socket.listen(1).unwrap();
    let url = format!("ws://{}/v1/live/sessions", listener.local_addr().unwrap());
    let stuck = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut socket = accept_async(socket).await.unwrap();
        let _ = socket.send(Message::text(started().to_string())).await;
        std::future::pending::<()>().await;
    });
    let mut talk = Talk::with(&url, SOON);
    talk.next().await;
    let input = talk.input.clone().unwrap();
    let talking = tokio::spawn(async move {
        let sound = ChannelItem::Binary(vec![7; 32_000]);
        while input.unbounded_send(Ok(sound.clone())).is_ok() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    });
    let error = talk.over().await.unwrap_err();
    assert!(error.contains("stopped taking the sound"), "{error}");
    talking.await.unwrap();
    stuck.abort();
}
