//! ElevenLabs in Rust and in iii side by side: each on an engine of its own, with the same calls and the same made-up service,
//! and the same asked of both: what the service gets, what the caller hears, and what the router is told.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use iii_sdk::protocol::ChannelItem;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction, errors::Error, register_worker};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;

#[path = "../../../../../llm-router/tests/support/engine_fixture.rs"]
mod engine_fixture;
use engine_fixture::*;

const KEY: &str = "sk_made-up-key";
/// Loud, for so many milliseconds at 16 kHz.
fn loud(ms: usize) -> Vec<u8> {
    5000i16.to_le_bytes().repeat(16 * ms)
}

// ── the service

/// What it answers on routes that begin so: the status, its headers and the body. Asked again it gives the next one, and the last
/// one for ever.
type Answers = Vec<(&'static str, Vec<(u16, &'static str, Vec<u8>)>)>;
/// What a live line does.
#[derive(Clone, Debug, PartialEq, Default)]
enum Line {
    #[default]
    Writes,
    RefusesTheKey,
    NeverBegins,
    /// Says this once the second text was asked for.
    Ends(&'static str),
    Closes,
    /// The sockets of this one take nothing more once it began.
    Stuck,
}
#[derive(Default)]
struct Plays {
    answers: Answers,
    line: Line,
}
#[derive(Default)]
struct World {
    plays: Mutex<Plays>,
    asked: Mutex<Vec<Value>>,
    told: Mutex<Vec<Value>>,
    /// What the router says of the key.
    resolved: Mutex<Value>,
}

/// A form without its boundary: name, file, kind and size of each part.
fn form(head: &str, body: &[u8]) -> Option<Value> {
    let boundary = head
        .split("boundary=")
        .nth(1)?
        .lines()
        .next()?
        .trim_matches('"')
        .to_string();
    let text = body.iter().map(|b| *b as char).collect::<String>();
    let mark = format!("--{boundary}");
    let parts = text.split(&mark).filter(|p| p.contains("\r\n\r\n"));
    let all: Vec<Value> = parts
        .map(|p| {
            let (head, data) = p.split_once("\r\n\r\n").unwrap();
            let mut lines: Vec<String> = head.trim().lines().map(|l| l.to_ascii_lowercase()).collect();
            lines.sort();
            let data = &data[..data.len() - 2];
            json!({"head": lines, "data": if data.len() > 200 { json!(data.len()) } else { json!(data) }})
        })
        .collect();
    Some(json!(all))
}

async fn live(tcp: TcpStream, line: Line, world: Arc<World>) {
    let w = world.clone();
    #[allow(clippy::result_large_err)]
    let shake = |r: &tokio_tungstenite::tungstenite::handshake::server::Request, a| {
        w.asked.lock().unwrap().push(json!({"live": r.uri().to_string(), "key": r.headers()["xi-api-key"].to_str().unwrap()}));
        Ok(a)
    };
    let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, shake).await else {
        return;
    };
    if line == Line::NeverBegins {
        while let Some(Ok(_)) = ws.next().await {}
        return;
    }
    let begun = json!({"message_type": "session_started"});
    let _ = ws.send(Message::text(begun.to_string())).await;
    if line == Line::Stuck {
        tokio::time::sleep(Duration::from_secs(60)).await;
        return;
    }
    let (mut stretch, mut texts) = (0usize, 0);
    while let Some(Ok(m)) = ws.next().await {
        let Message::Text(text) = m else { continue };
        let j: Value = serde_json::from_str(&text).unwrap();
        // A piece may be larger or smaller: how the sound is cut depends on when it comes.
        stretch += j["audio_base_64"].as_str().unwrap().len() / 4 * 3;
        if j["commit"] != json!(true) {
            let so_far = json!({"message_type": "partial_transcript", "text": format!("so far {}", texts + 1)});
            let _ = ws.send(Message::text(so_far.to_string())).await;
            continue;
        }
        texts += 1;
        let rate = j["sample_rate"].as_u64().unwrap() as usize;
        world
            .asked
            .lock()
            .unwrap()
            .push(json!({"stretch_ms": (stretch * 10 / rate / 2) * 100, "rate": rate}));
        stretch = 0;
        if texts == 2
            && let Line::Ends(said) = line
        {
            let _ = ws.send(Message::text(said)).await;
            continue;
        }
        if line == Line::Closes {
            let _ = ws.close(None).await;
            return;
        }
        let done =
            json!({"message_type": "committed_transcript", "text": format!(" Part {texts}. ")});
        let _ = ws.send(Message::text(done.to_string())).await;
    }
}
async fn serve(mut tcp: TcpStream, world: Arc<World>, counts: Arc<Mutex<BTreeMap<String, usize>>>) {
    // A line that was used before can become a live one.
    while let Some(next) = serve_one(tcp, &world, &counts).await {
        tcp = next;
    }
}
async fn serve_one(
    mut tcp: TcpStream,
    world: &Arc<World>,
    counts: &Mutex<BTreeMap<String, usize>>,
) -> Option<TcpStream> {
    let mut first = [0u8; 1024];
    let first = loop {
        let n = tcp.peek(&mut first).await.unwrap_or(0);
        if n == 0 || first[..n].contains(&b'\n') {
            break String::from_utf8_lossy(&first[..n]).to_string();
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    };
    if first.contains("/realtime?") {
        let line = world.plays.lock().unwrap().line.clone();
        if line != Line::RefusesTheKey {
            live(tcp, line, world.clone()).await;
            return None;
        }
    }
    let (mut all, mut chunk) = (vec![], vec![0u8; 65536]);
    loop {
        let Some(end) = all.windows(4).position(|w| w == b"\r\n\r\n") else {
            match tcp.read(&mut chunk).await {
                Ok(n) if n > 0 => all.extend_from_slice(&chunk[..n]),
                _ => return None,
            }
            continue;
        };
        let head = String::from_utf8_lossy(&all[..end]).to_string();
        let header = |name: &str| {
            head.lines().find_map(|l| {
                l.split_once(':')
                    .filter(|(n, _)| n.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v.trim().to_string())
            })
        };
        let size: usize = header("content-length").map_or(0, |n| n.parse().unwrap());
        while all.len() < end + 4 + size {
            match tcp.read(&mut chunk).await {
                Ok(n) if n > 0 => all.extend_from_slice(&chunk[..n]),
                _ => return None,
            }
        }
        let body: Vec<u8> = all.drain(..end + 4 + size).skip(end + 4).collect();
        let line = head.lines().next().unwrap().to_string();
        let route = line.split(' ').nth(1).unwrap().to_string();
        let shown = form(&head, &body).unwrap_or_else(|| {
            serde_json::from_slice(&body).unwrap_or(json!(String::from_utf8_lossy(&body)))
        });
        world.asked.lock().unwrap().push(json!({"line": line, "key": header("xi-api-key"), "kind": header("content-type").map(|k| k.split(';').next().unwrap().to_string()).filter(|_| size > 0), "body": shown}));
        let answer = {
            let p = world.plays.lock().unwrap();
            let found = p.answers.iter().find(|(r, _)| route.starts_with(r));
            found.map(|(r, all)| {
                let mut c = counts.lock().unwrap();
                let at = c.entry(r.to_string()).or_default();
                *at += 1;
                all[(*at - 1).min(all.len() - 1)].clone()
            })
        };
        let (status, more, body) =
            answer.unwrap_or((404, "", b"{\"detail\":\"Not Found\"}".to_vec()));
        // Cut short where it says so.
        let size = if more.contains("x-cut") {
            body.len() + 100
        } else {
            body.len()
        };
        let head = format!("HTTP/1.1 {status} X\r\ncontent-length: {size}\r\n{more}\r\n");
        if tcp
            .write_all(&[head.as_bytes(), &body].concat())
            .await
            .is_err()
            || more.contains("x-cut")
        {
            return None;
        }
        return Some(tcp);
    }
}

// ── one side

struct Side {
    iii: IIIClient,
    world: Arc<World>,
    counts: Arc<Mutex<BTreeMap<String, usize>>>,
}
impl Side {
    async fn new(engine: &str) -> Side {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let (world, counts) = (
            Arc::new(World::default()),
            Arc::new(Mutex::new(BTreeMap::new())),
        );
        *world.resolved.lock().unwrap() = json!({"credential": {"type": "api_key", "key": KEY}, "credential_source": "config", "configured": true, "source": "config"});
        let (w, c) = (world.clone(), counts.clone());
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                tokio::spawn(serve(tcp, w.clone(), c.clone()));
            }
        });
        let iii = register_worker(engine, test_init_options());
        for (name, answer) in [
            ("state::get", json!("token-1")),
            ("state::set", Value::Null),
            ("router::ready", Value::Null),
        ] {
            iii.register_function(
                name,
                RegisterFunction::new_async(move |_: Value| {
                    let a = answer.clone();
                    async move { Ok::<Value, Error>(a) }
                }),
            );
        }
        let w = world.clone();
        iii.register_function(
            "router::provider::resolve",
            RegisterFunction::new_async(move |_: Value| {
                let mut r = w.resolved.lock().unwrap().clone();
                r["api_url"] = json!(url);
                async move { Ok::<Value, Error>(r) }
            }),
        );
        for name in ["router::provider::register", "router::models::reconcile"] {
            let w = world.clone();
            iii.register_function(
                name,
                RegisterFunction::new_async(move |mut v: Value| {
                    v.as_object_mut().unwrap().remove("_caller_worker_id");
                    let count = v["models"].as_array().map_or(0, |m| m.len());
                    w.told
                        .lock()
                        .unwrap()
                        .push(json!({"function": name, "payload": v}));
                    async move {
                        Ok::<Value, Error>(
                            json!({"ok": true, "registration_token": "token-1", "count": count}),
                        )
                    }
                }),
            );
        }
        Side { iii, world, counts }
    }
    fn set(&self, answers: &Answers, line: &Line) {
        *self.world.plays.lock().unwrap() = Plays {
            answers: answers.clone(),
            line: line.clone(),
        };
        self.world.asked.lock().unwrap().clear();
        self.world.told.lock().unwrap().clear();
        self.counts.lock().unwrap().clear();
    }
    async fn call(&self, name: &str, payload: Value) -> Value {
        let request = CallRequest {
            function_id: format!("provider::elevenlabs::{name}"),
            payload,
            action: None,
            timeout_ms: Some(40_000),
        };
        match self.iii.call(request).await {
            Ok(v) => json!({"ok": v}),
            Err(Error::Remote { code, message, .. }) => {
                json!({"code": code, "message": message.strip_prefix("handler error: ").unwrap_or(&message)})
            }
            Err(e) => json!({"code": "?", "message": e.to_string()}),
        }
    }
    fn seen(&self, answer: Value) -> Value {
        let mut asked = self.world.asked.lock().unwrap().clone();
        // Some ask for several things at once.
        asked.sort_by_key(|a| a.to_string());
        let mut told = self.world.told.lock().unwrap().clone();
        // Ours says for which worker it asks.
        for t in &mut told {
            if let Some(p) = t["payload"].as_object_mut() {
                p.remove("for_worker");
            }
        }
        json!({"answer": answer, "asked": asked, "told": told})
    }
    /// The sound goes in pieces of this size, and then ends or is given up.
    async fn say(&self, mut payload: Value, sound: &[u8], piece: usize, ends: bool) -> Value {
        let (up, down) = (
            self.iii.pipe().await.unwrap(),
            self.iii.pipe().await.unwrap(),
        );
        payload["audio"] = serde_json::to_value(&up.input).unwrap();
        payload["partials"] = serde_json::to_value(&down.output).unwrap();
        let news = tokio::spawn(async move {
            let (mut items, mut last, mut count) = (down.input.frames(), Value::Null, 0);
            while let Some(Ok(item)) = items.next().await {
                if let ChannelItem::Text(t) = item {
                    last = serde_json::from_str(&t).unwrap();
                    count += 1;
                }
            }
            (last, count)
        });
        let writer = up.output;
        let pieces: Vec<Vec<u8>> = sound.chunks(piece).map(|p| p.to_vec()).collect();
        let saying = tokio::spawn(async move {
            for p in pieces {
                if writer.write(&p).await.is_err() {
                    return;
                }
            }
            let _ = if ends {
                writer.close().await
            } else {
                writer.abort("given up").await
            };
        });
        let answer = self.call("transcribe_live", payload).await;
        saying.abort();
        let (last, count) = tokio::time::timeout(Duration::from_secs(5), news)
            .await
            .expect("the words end")
            .unwrap();
        json!({"answer": answer, "last": last, "some": count > 0})
    }
}

fn differ(at: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let names: std::collections::BTreeSet<_> = x.keys().chain(y.keys()).collect();
            for n in names {
                differ(
                    &format!("{at}.{n}"),
                    x.get(n).unwrap_or(&Value::Null),
                    y.get(n).unwrap_or(&Value::Null),
                    out,
                );
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .enumerate()
            .for_each(|(i, (x, y))| differ(&format!("{at}[{i}]"), x, y, out)),
        // When the end comes after all of the sound left, a tenth of a second of silence follows it.
        (Value::Number(x), Value::Number(y))
            if (x.as_f64().unwrap() - y.as_f64().unwrap()).abs()
                < match at.rsplit('.').next() {
                    Some("stretch_ms") => 101.0,
                    Some("duration_secs") => 0.101,
                    _ => 1e-9,
                } => {}
        _ if a == b => {}
        _ => {
            let short = |v: &Value| v.to_string().chars().take(300).collect::<String>();
            out.push(format!(
                "{at}\n    rust {}\n    ours {}",
                short(a),
                short(b)
            ));
        }
    }
}
/// What each one calls a request or an answer that it cannot read is its own; the code is not.
const OWN_WORDS: [&str; 9] = [
    "speak: no text",
    "speak: broken off",
    "voices: not a list",
    "voices: no json",
    "refresh_models: not a list",
    "refresh_models: a bad row",
    "transcribe: no base64",
    "transcribe: a mime that is none",
    "transcribe: no transcript",
];
fn without_words(v: &mut Value) {
    if let Some(m) = v["answer"].get_mut("message") {
        let all = m.as_str().unwrap().replace("handler error: ", "");
        let code = all
            .split(": ")
            .next()
            .unwrap()
            .replace("upstream", "bad_response");
        *m = json!(if code.starts_with("provider/") {
            code
        } else {
            String::new()
        });
    }
}
struct Both {
    _engines: [Engine; 2],
    rust: Side,
    ours: Side,
    wrong: Vec<String>,
    done: usize,
}
impl Both {
    async fn start() -> Option<Both> {
        let (e1, e2) = (spawn_bare_engine().await?, spawn_bare_engine().await?);
        let (rust, ours) = (Side::new(&e1.url).await, Side::new(&e2.url).await);
        let refused: Answers = vec![("/v1/models", vec![(401, "", detail("missing_permissions"))])];
        for s in [&rust, &ours] {
            s.set(&refused, &Line::Writes);
        }
        real_elevenlabs::register::register_provider(register_worker(&e1.url, test_init_options()))
            .await
            .unwrap();
        provider_shim::register::start_all(
            &register_worker(&e2.url, test_init_options()),
            "provider-elevenlabs",
        );
        for s in [&rust, &ours] {
            let soon = std::time::Instant::now() + Duration::from_secs(10);
            while s.world.told.lock().unwrap().len() < 2 && std::time::Instant::now() < soon {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        let mut both = Both {
            _engines: [e1, e2],
            rust,
            ours,
            wrong: vec![],
            done: 0,
        };
        let (mut a, mut b) = (both.rust.seen(Value::Null), both.ours.seen(Value::Null));
        b["told"][0]["payload"]
            .as_object_mut()
            .unwrap()
            .remove("default_models");
        // Its models come right after here.
        for s in [&mut a, &mut b] {
            let p = s["told"][0]["payload"].as_object_mut().unwrap();
            // Whether the last token was there in time.
            p.remove("token");
            p.remove("models");
            s["told"].as_array_mut().unwrap().truncate(1);
        }
        both.compare("registration", a, b);
        Some(both)
    }
    fn compare(&mut self, what: &str, mut a: Value, mut b: Value) {
        self.done += 1;
        if OWN_WORDS.contains(&what) {
            without_words(&mut a);
            without_words(&mut b);
        }
        let mut all = vec![];
        differ("", &a, &b, &mut all);
        if !all.is_empty() {
            self.wrong.push(format!("{what}\n  {}", all.join("\n  ")));
        }
    }
    async fn ask(&mut self, what: &str, name: &str, payload: Value, answers: &Answers) {
        for s in [&self.rust, &self.ours] {
            s.set(answers, &Line::Writes);
        }
        let (a, b) = tokio::join!(
            self.rust.call(name, payload.clone()),
            self.ours.call(name, payload.clone())
        );
        let (a, b) = (self.rust.seen(a), self.ours.seen(b));
        self.compare(&format!("{name}: {what}"), a, b);
    }
    async fn say(
        &mut self,
        what: &str,
        payload: Value,
        sound: &[u8],
        piece: usize,
        ends: bool,
        line: Line,
    ) {
        for s in [&self.rust, &self.ours] {
            s.set(
                &vec![(
                    "/v1/speech-to-text/realtime",
                    vec![(401, "", detail("invalid_api_key"))],
                )],
                &line,
            );
        }
        let (a, b) = tokio::join!(
            self.rust.say(payload.clone(), sound, piece, ends),
            self.ours.say(payload.clone(), sound, piece, ends)
        );
        let (mut a, mut b) = (self.rust.seen(a), self.ours.seen(b));
        for s in [&mut a, &mut b] {
            // Whether the first text is surely known by then is a matter of time.
            if let Some((why, _)) = s["answer"]["answer"]["message"]
                .as_str()
                .and_then(|m| m.split_once("; the first "))
            {
                s["answer"]["answer"]["message"] = json!(why);
            }
        }
        self.compare(&format!("live: {what}"), a, b);
    }
    fn end(self) {
        println!("{} compared", self.done);
        assert!(
            self.wrong.is_empty(),
            "{} differ\n{}",
            self.wrong.len(),
            self.wrong.join("\n")
        );
    }
}

// ── what the service says

fn detail(code: &str) -> Vec<u8> {
    json!({"detail": {"code": code, "message": format!("no: {code} for {KEY}")}})
        .to_string()
        .into_bytes()
}
fn is(v: Value) -> Vec<u8> {
    v.to_string().into_bytes()
}
/// A second of MP3, as its frames.
fn mp3() -> Vec<u8> {
    let frame = [&[0xff, 0xfb, 0x90, 0x00][..], &[0; 413]].concat();
    frame.repeat(40)
}
const ONE: &str = "Demo0Voice0Id0000001";
/// Each way in which the service can refuse, or answer something else.
fn refusals() -> Vec<(u16, &'static str, Vec<u8>)> {
    let mut all: Vec<_> = [
        "invalid_api_key",
        "missing_permissions",
        "quota_exceeded",
        "voice_not_found",
        "subscription_required",
        "model_access_denied",
        "never_heard_of",
    ]
    .iter()
    .flat_map(|c| [401, 400, 403].map(|s| (s, "", detail(c))))
    .collect();
    all.extend([402, 404, 405, 422, 429, 500, 503].map(|s| (s, "", b"{}".to_vec())));
    all.push((401, "", is(json!({"detail": "a text"}))));
    all.push((
        500,
        "content-type: text/html\r\n",
        format!("<h1>{}</h1>", "x".repeat(900)).into_bytes(),
    ));
    all
}

#[tokio::test(flavor = "multi_thread")]
async fn speaks_the_same() {
    let Some(mut both) = Both::start().await else {
        return;
    };
    let sound = (
        200,
        "content-type: audio/mpeg\r\ncharacter-cost: 70\r\n",
        mp3(),
    );
    let plain: Answers = vec![
        ("/v1/text-to-speech", vec![sound.clone()]),
        (
            "/v1/voices/",
            vec![(
                200,
                "",
                is(json!({"voice_id": ONE, "labels": {"language": "pt", "accent": "brazilian"}})),
            )],
        ),
        (
            "/v1/voices",
            vec![(
                200,
                "",
                is(
                    json!({"voices": [{"voice_id": ONE, "name": "Mira - Calm"}, {"voice_id": "other"}]}),
                ),
            )],
        ),
    ];
    for (what, p) in [
        ("least", json!({"text": " Hi. "})),
        ("nothing", json!({"text": " "})),
        ("no text", json!({})),
        (
            "all of it",
            json!({"model": "eleven_v3", "text": "Oi", "voice": "mira", "language": "pt-BR", "speed": 1.1, "voice_settings": {"stability": 0.5, "style": 0, "use_speaker_boost": true}}),
        ),
        ("a name nobody has", json!({"text": "a", "voice": "nobody"})),
        ("an id", json!({"text": "a", "voice": ONE, "model": ""})),
        (
            "an id that is none",
            json!({"text": "a", "voice": "../x y"}),
        ),
        (
            "from there already",
            json!({"text": "a", "voice": ONE, "model": "eleven_v3", "voice_settings": {"accent": "pt-BR"}}),
        ),
        (
            "another accent",
            json!({"text": "a", "voice": ONE, "model": "eleven_v3", "voice_settings": {"accent": "pt-PT"}}),
        ),
        (
            "an accent of no model",
            json!({"text": "a", "voice_settings": {"accent": "pt-PT"}}),
        ),
        (
            "an accent that is none",
            json!({"text": "a", "model": "eleven_v3", "voice_settings": {"accent": "xx"}}),
        ),
        (
            "an unknown setting",
            json!({"text": "a", "voice_settings": {"pitch": 1}}),
        ),
        ("too fast", json!({"text": "a", "speed": 1.3})),
        ("format none", json!({"text": "a", "format": "flac"})),
        ("wav", json!({"text": "a", "format": "wav"})),
        ("pcm16", json!({"text": "a", "format": "pcm16"})),
        ("ogg", json!({"text": "a", "format": "ogg"})),
        ("too long", json!({"text": "a".repeat(80_000)})),
        ("long", json!({"text": "a".repeat(40_000)})),
    ] {
        both.ask(what, "speak", p, &plain).await;
    }
    for (i, r) in refusals().into_iter().enumerate() {
        both.ask(
            &format!("refusal {i}"),
            "speak",
            json!({"text": "a"}),
            &vec![("/v1/text-to-speech", vec![r.clone()])],
        )
        .await;
        both.ask(
            &format!("names refused {i}"),
            "speak",
            json!({"text": "a", "voice": format!("v{i}")}),
            &vec![("/v1/voices", vec![r])],
        )
        .await;
    }
    for (what, body, head) in [
        ("a page", b"<html>".to_vec(), "content-type: text/html\r\n"),
        ("empty", vec![], ""),
        (
            "broken off",
            mp3(),
            "content-type: audio/mpeg\r\nx-cut: 1\r\n",
        ),
        ("a charge that is none", mp3(), "character-cost: 7.5\r\n"),
    ] {
        both.ask(
            what,
            "speak",
            json!({"text": "a"}),
            &vec![("/v1/text-to-speech", vec![(200, head, body)])],
        )
        .await;
    }
    let times = json!({"characters": ["H", "i", " ", "y", "o", "u"], "character_start_times_seconds": [0.0, 0.1, 0.2, 0.3, 0.4, 0.5], "character_end_times_seconds": [0.1, 0.2, 0.3, 0.4, 0.5, 0.6]});
    let encoded = json!("//uQAAAA");
    for (what, j) in [
        (
            "times",
            json!({"audio_base64": encoded, "alignment": times, "normalized_alignment": times}),
        ),
        (
            "only the second",
            json!({"audio_base64": encoded, "alignment": null, "normalized_alignment": times}),
        ),
        ("no times", json!({"audio_base64": encoded})),
        ("no sound", json!({"alignment": times})),
        ("bad sound", json!({"audio_base64": "!!"})),
        ("a list", json!([])),
    ] {
        both.ask(
            what,
            "speak",
            json!({"text": "Hi you", "words": true}),
            &vec![(
                "/v1/text-to-speech",
                vec![(200, "content-type: application/json\r\n", is(j))],
            )],
        )
        .await;
    }
    both.ask("", "accents", json!({}), &vec![]).await;
    for s in [&both.rust, &both.ours] {
        *s.world.resolved.lock().unwrap() =
            json!({"credential": null, "configured": false, "source": "none"});
    }
    // The Rust worker remembers the key for 30 seconds.
    both.ask("no key", "voices", json!({}), &vec![]).await;
    both.ask("no key", "check", json!({}), &vec![]).await;
    both.ask("no key", "speak", json!({"text": "a"}), &vec![])
        .await;
    both.ask("no key", "refresh_models", json!({}), &vec![])
        .await;
    both.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_writes_and_checks_the_same() {
    let Some(mut both) = Both::start().await else {
        return;
    };
    let voice = |id: &str| json!({"voice_id": id, "name": format!("Voice {id}"), "category": "cloned", "description": "Calm", "labels": {"gender": "female", "language": "pt", "accent": "brazilian", "age": "middle_aged"}, "preview_url": "https://example.com/a.mp3", "verified_languages": [{"language": "en", "locale": "en-US"}, {"language": "pt"}]});
    let page = |ids: &[&str], more: bool, next: Value| {
        (
            200,
            "",
            is(
                json!({"voices": ids.iter().map(|i| voice(i)).collect::<Vec<_>>(), "has_more": more, "next_page_token": next}),
            ),
        )
    };
    let old = (
        "/v1/voices",
        vec![(
            200,
            "",
            is(json!({"voices": [voice("old"), {"name": "no id"}, voice("old")]})),
        )],
    );
    for (what, p, answers) in [
        (
            "one page",
            json!({}),
            vec![("/v2/voices", vec![page(&["a", "b"], false, Value::Null)])],
        ),
        (
            "two pages",
            json!({"search": " a b&c "}),
            vec![(
                "/v2/voices",
                vec![
                    page(&["a", "b"], true, json!("n/ 1")),
                    page(&["b", "c"], false, json!("")),
                ],
            )],
        ),
        (
            "for ever",
            json!({}),
            vec![("/v2/voices", vec![page(&["a"], true, json!("x"))])],
        ),
        (
            "a later page fails",
            json!({}),
            vec![(
                "/v2/voices",
                vec![page(&["a"], true, json!("x")), (500, "", vec![])],
            )],
        ),
        (
            "a later page is missing",
            json!({}),
            vec![(
                "/v2/voices",
                vec![page(&["a"], true, json!("x")), (404, "", vec![])],
            )],
        ),
        ("no pages there", json!({"search": "x"}), vec![old.clone()]),
        ("nothing there", json!({}), vec![]),
        (
            "not a list",
            json!({}),
            vec![("/v2/voices", vec![(200, "", is(json!({"voices": 7})))])],
        ),
        (
            "no json",
            json!({}),
            vec![("/v2/voices", vec![(200, "", b"<html>".to_vec())])],
        ),
    ] {
        both.ask(what, "voices", p, &answers).await;
    }
    for (i, r) in refusals().into_iter().enumerate() {
        both.ask(
            &format!("refusal {i}"),
            "voices",
            json!({}),
            &vec![("/v2/voices", vec![r.clone()]), old.clone()],
        )
        .await;
        both.ask(
            &format!("refusal {i}"),
            "refresh_models",
            json!({}),
            &vec![("/v1/models", vec![r.clone()])],
        )
        .await;
        both.ask(
            &format!("refusal {i}"),
            "transcribe",
            json!({"audio_base64": "YWJj"}),
            &vec![("/v1/speech-to-text", vec![r.clone()])],
        )
        .await;
        both.ask(
            &format!("all refused {i}"),
            "check",
            json!({"spend": i % 2 == 0}),
            &vec![("/", vec![r])],
        )
        .await;
    }
    for (what, j) in [
        (
            "a list",
            json!([{"model_id": "eleven_v3", "name": "Eleven v3", "can_do_text_to_speech": true, "languages": [{"language_id": "en"}, {"language_id": "pt"}]}, {"model_id": "sts", "can_do_text_to_speech": false}, {"model_id": "eleven_flash_v2_5", "can_do_text_to_speech": true}]),
        ),
        ("not a list", json!({"models": []})),
        ("a bad row", json!([{"model_id": 7}])),
    ] {
        both.ask(
            what,
            "refresh_models",
            json!({}),
            &vec![("/v1/models", vec![(200, "", is(j))])],
        )
        .await;
    }
    let words = json!({"language_code": "eng", "text": " Hello there. Yes ", "words": [{"text": "Hello", "start": 0.0, "end": 0.4, "type": "word"}, {"text": " ", "start": 0.4, "end": 0.5, "type": "spacing"}, {"text": "there.", "start": 0.5, "end": 0.9, "type": "word"}, {"text": "Yes", "start": 2.5, "end": 2.9, "type": "word"}]});
    for (what, p, j) in [
        (
            "all",
            json!({"audio_base64": " YWJj\n", "mime": "audio/webm; codecs=opus", "language": "pt-BR", "model": "scribe_v2", "prompt": "x"}),
            words.clone(),
        ),
        (
            "least",
            json!({"audio_base64": "YWJj"}),
            json!({"text": "a"}),
        ),
        (
            "large",
            json!({"audio_base64": "YWJj".repeat(300_000)}),
            words.clone(),
        ),
        ("no base64", json!({"audio_base64": "!"}), words.clone()),
        ("empty", json!({"audio_base64": ""}), words.clone()),
        (
            "a mime that is none",
            json!({"audio_base64": "YWJj", "mime": "a\r\nb"}),
            words.clone(),
        ),
        (
            "no transcript",
            json!({"audio_base64": "YWJj"}),
            json!({"x": 1}),
        ),
    ] {
        both.ask(
            what,
            "transcribe",
            p,
            &vec![("/v1/speech-to-text", vec![(200, "", is(j))])],
        )
        .await;
    }
    let account: Answers = vec![
        ("/v2/voices", vec![page(&["a"], false, Value::Null)]),
        (
            "/v1/user/subscription",
            vec![(
                200,
                "",
                is(
                    json!({"tier": "starter", "character_count": 2000, "character_limit": 30000, "next_character_count_reset_unix": 1_800_000_000}),
                ),
            )],
        ),
        (
            "/v1/text-to-speech/iii-key-check",
            vec![(422, "", b"{}".to_vec())],
        ),
        (
            "/v1/text-to-speech/",
            vec![(200, "content-type: audio/mpeg\r\n", mp3())],
        ),
        (
            "/v1/speech-to-text",
            vec![
                (422, "", b"{}".to_vec()),
                (200, "", is(json!({"text": ""}))),
            ],
        ),
    ];
    for spend in [false, true] {
        both.ask("a good key", "check", json!({"spend": spend}), &account)
            .await;
        both.ask(
            "a page",
            "check",
            json!({"spend": spend}),
            &vec![(
                "/",
                vec![(200, "content-type: text/html\r\n", b"<html>".to_vec())],
            )],
        )
        .await;
    }
    both.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn writes_live_the_same() {
    let Some(mut both) = Both::start().await else {
        return;
    };
    let two = [loud(21_000), vec![0; 32 * 200], loud(1_000)].concat();
    for (what, p, sound, piece, ends, line) in [
        (
            "two seconds",
            json!({"language": "pt-BR"}),
            loud(2_000),
            3200,
            true,
            Line::Writes,
        ),
        (
            "odd pieces",
            json!({"model": "scribe_v2"}),
            loud(1_300),
            777,
            true,
            Line::Writes,
        ),
        (
            "half a sample",
            json!({}),
            loud(900)[1..].to_vec(),
            1000,
            true,
            Line::Writes,
        ),
        (
            "a short word",
            json!({}),
            loud(90),
            3200,
            true,
            Line::Writes,
        ),
        ("nothing", json!({}), vec![], 3200, true, Line::Writes),
        (
            "given up at once",
            json!({}),
            vec![],
            3200,
            false,
            Line::Writes,
        ),
        (
            "given up",
            json!({}),
            loud(2_000),
            3200,
            false,
            Line::NeverBegins,
        ),
        (
            "two stretches",
            json!({}),
            two.clone(),
            32000,
            true,
            Line::Writes,
        ),
        (
            "another rate",
            json!({"sample_rate": 8000}),
            loud(1_000),
            3200,
            true,
            Line::Writes,
        ),
        (
            "no rate",
            json!({"sample_rate": 12345}),
            loud(1_000),
            3200,
            true,
            Line::Writes,
        ),
        (
            "no model",
            json!({"model": "whisper"}),
            loud(1_000),
            3200,
            true,
            Line::Writes,
        ),
        (
            "no language",
            json!({"language": "p&x=1"}),
            loud(1_000),
            3200,
            true,
            Line::Writes,
        ),
        (
            "a refused key",
            json!({}),
            loud(1_000),
            3200,
            true,
            Line::RefusesTheKey,
        ),
        (
            "no credits midway",
            json!({}),
            two.clone(),
            32000,
            true,
            Line::Ends(r#"{"message_type":"quota_exceeded","error":"none left"}"#),
        ),
        (
            "an error of no name",
            json!({}),
            two.clone(),
            32000,
            true,
            Line::Ends(r#"{"message_type":"new","error":"what"}"#),
        ),
        ("closes", json!({}), loud(1_000), 3200, true, Line::Closes),
        (
            "never begins",
            json!({}),
            loud(1_000),
            3200,
            true,
            Line::NeverBegins,
        ),
        (
            "takes no more",
            json!({}),
            loud(18_000),
            32000,
            true,
            Line::Stuck,
        ),
    ] {
        both.say(what, p, &sound, piece, ends, line).await;
    }
    both.end();
}
