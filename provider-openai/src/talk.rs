//! `provider::openai::talk`: somebody talks with GPT-Live. The sound goes in
//! while it is said and the voice comes out while it speaks, over one
//! WebSocket (`wss://…/v1/live/sessions`), with the key the router resolves:
//! no other worker, app, log or trace sees it.
//!
//! What GPT-Live cannot answer by itself it hands over (client delegation):
//! the caller gets an id, does the work and tells the answer. Every minute
//! the link is open is billed, silence included, so it closes with the
//! caller: at the end of its stream, when that is given up, and when nobody
//! reads what comes out.
//!
//! Written from OpenAI's reference of the primary WebSocket.

use std::time::Duration;

use base64::Engine as _;
use futures::{SinkExt, Stream, StreamExt};
use iii_sdk::errors::Error;
use iii_sdk::protocol::ChannelItem;
use iii_sdk::{IIIClient, InputStream, OutputStream};
use llm_router::provider_scaffold::cache::ScaffoldCache;
use llm_router::provider_scaffold::endpoint_count::sibling_url;
use llm_router::talk::{
    TALK_TIMEOUT_MS, TalkEnd, TalkMessage, TalkModel, TalkOptions, TalkRole, TalkState, TalkVoice,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message};

use crate::config::{ConfigError, config_from_resolve};
use crate::state;

/// The model that talks when none is named, and the voice.
pub const DEFAULT_MODEL: &str = "gpt-live-1.2";
pub const DEFAULT_VOICE: &str = "marin";
/// Their price of a minute with sound, read on 25 December 2026. No key tells
/// it, so it is here:
/// <https://developers.openai.com/api/docs/pricing.md#live-session-duration>.
const USD_PER_MINUTE: f64 = 0.05;
const MODELS: [(&str, &str); 3] = [
    ("gpt-live-1.2", "GPT-Live 1.2"),
    ("gpt-live-1.1", "GPT-Live 1.1"),
    ("gpt-live-1", "GPT-Live 1"),
];
/// `(id, name, language, gender)` of the natural voices, by their voice
/// options; the first of a language is the one it starts with.
const VOICES: [(&str, &str, &str, &str); 14] = [
    ("marin", "Marin", "en", "feminine"),
    ("cedar", "Cedar", "en", "masculine"),
    ("bossa", "Bossa", "pt-BR", "feminine"),
    ("tempo", "Tempo", "pt-BR", "masculine"),
    ("luciernaga", "Luciérnaga", "es-MX", "feminine"),
    ("destello", "Destello", "es-MX", "masculine"),
    ("brise", "Brise", "fr", "feminine"),
    ("sillage", "Sillage", "fr", "masculine"),
    ("nuri", "Nuri", "de", "feminine"),
    ("flitz", "Flitz", "de", "masculine"),
    ("harema", "Harema", "ja", "feminine"),
    ("noeul", "Noeul", "ko", "feminine"),
    ("bailin", "Bailin", "zh", "feminine"),
    ("nira", "Nira", "hi", "feminine"),
];

const RATES: [u32; 2] = [16_000, 24_000];
/// Their limits of what a session starts with.
const MOST_HISTORY: usize = 128;
/// 500 tokens of a text appended later. A token of any language they speak is
/// at least a byte, and in common ones three or four: the caller cuts by
/// sentence, this only cuts what cannot fit, for one long text is no reason to
/// end what two are saying.
const MOST_TOLD_CHARS: usize = 4_000;
const MOST_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
/// Messages that wait to leave: more says they stopped taking them.
const MOST_WAITING: usize = 512;

#[derive(Debug, Clone, Copy)]
struct Limits {
    /// Until they say that the session began.
    connect: Duration,
    /// For one message to leave.
    send: Duration,
    /// From our goodbye to theirs, which has the final time. The connection
    /// is dropped after it all the same.
    close: Duration,
    /// For all of it: the router gives up a little later.
    whole: Duration,
}

const LIMITS: Limits = Limits {
    connect: Duration::from_secs(10),
    send: Duration::from_secs(10),
    close: Duration::from_secs(15),
    whole: Duration::from_millis(TALK_TIMEOUT_MS - 60_000),
};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TalkRequest {
    /// A model of `provider::openai::talk_options`; `gpt-live-1.2` when omitted.
    #[serde(default)]
    pub model: Option<String>,
    /// A voice of `provider::openai::talk_options`; `marin` when omitted.
    #[serde(default)]
    pub voice: Option<String>,
    /// How it behaves, for the whole talk.
    pub instructions: String,
    /// What it knows when it starts, oldest first: 128 messages and 8,192
    /// tokens at most.
    #[serde(default)]
    pub history: Vec<TalkMessage>,
    /// Samples a second of the sound both ways: 16000 or 24000 (default).
    #[serde(default)]
    pub sample_rate: Option<u32>,
    /// Bytes: what the person says, 16-bit little-endian mono PCM. Messages:
    /// `{type: "tell", id, how: "answer" | "progress" | "instruct", for?, text}`
    /// (`answer` is spoken, `progress` is only known, `for` is the `id` of an
    /// `asks`), `{type: "mute"}` and `{type: "unmute"}`. Its end ends the talk.
    pub input: InputStream,
    /// Bytes: the voice, in the same form. Messages: `{type: "started",
    /// expires_at?}`, `{type: "heard" | "spoken", text, start_ms?, end_ms?}`,
    /// `{type: "asks", id}` (it needs something looked up or done), `{type:
    /// "told", id}`, `{type: "usage", seconds, context?}` and `{type: "note",
    /// code, message}`. Read it to its end: a reader that leaves ends the talk.
    pub output: OutputStream,
}

/// A message of the caller's stream.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Ask {
    Tell {
        id: String,
        how: How,
        #[serde(default, rename = "for")]
        of: Option<String>,
        text: String,
    },
    Mute,
    Unmute,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum How {
    Answer,
    Progress,
    Instruct,
}

#[derive(Debug, Clone, PartialEq)]
enum Out {
    Sound(Vec<u8>),
    Event(Value),
}

fn invalid(what: impl std::fmt::Display) -> Error {
    Error::Handler(format!("provider/invalid_input: {what}"))
}

fn late(what: &str) -> Error {
    Error::Handler(format!("provider/upstream_transient: {what}"))
}

/// Their words, for an error: without the key, and not many.
fn said(text: &str, key: &str) -> String {
    let text = match key {
        "" => text.to_string(),
        key => text.replace(key, "[key]"),
    };
    text.chars().take(300).collect()
}

/// What an error of theirs means to the caller, by its code, its type and the
/// status it came with.
fn refused(status: Option<u16>, error: &Value, key: &str) -> Error {
    let text = |name: &str| error[name].as_str().unwrap_or_default();
    let code = match (text("code"), text("type"), status) {
        ("insufficient_quota" | "credit_balance_exhausted", _, _)
        | (_, "insufficient_quota", _) => "provider/quota_exceeded",
        ("model_not_found", _, _) => "provider/model_not_found",
        ("invalid_api_key" | "account_deactivated", _, _)
        | (_, "authentication_error", _)
        | (_, _, Some(401)) => "provider/auth_expired",
        (_, "permission_error", _) | (_, _, Some(403)) => "provider/permission_denied",
        (_, _, Some(404)) => "provider/model_not_found",
        (_, "rate_limit_error", _) | (_, _, Some(429)) => "provider/rate_limited",
        (_, "server_error", _) | (_, _, Some(500..)) => "provider/upstream_transient",
        (_, "invalid_request_error", _) => "provider/invalid_input",
        _ => "provider/upstream_status",
    };
    let message = match (text("message"), status) {
        ("", Some(status)) => format!("HTTP {status}"),
        (message, _) => said(message, key),
    };
    Error::Handler(format!("{code}: {message}"))
}

fn lost(error: tungstenite::Error, key: &str) -> Error {
    match error {
        tungstenite::Error::Http(response) => {
            let status = response.status().as_u16();
            let body = response.into_body().unwrap_or_default();
            let body: Value = serde_json::from_slice(&body).unwrap_or_default();
            refused(Some(status), &body["error"], key)
        }
        error => late(&said(&error.to_string(), key)),
    }
}

/// Where the sessions are: beside the endpoint the key is for, never another
/// host. `http` stays without TLS, for a server of the person's own.
fn sessions_url(api_url: &str) -> Result<String, Error> {
    let url = sibling_url(
        api_url,
        &["/responses", "/chat/completions"],
        "live/sessions",
    )
    .ok_or_else(|| {
        Error::Handler(
            "provider/config: the configured api_url has no Live sessions beside it".into(),
        )
    })?;
    Ok(match url.split_once("://") {
        Some(("http", rest)) => format!("ws://{rest}"),
        Some((_, rest)) => format!("wss://{rest}"),
        None => url,
    })
}

/// What a talk starts with.
#[derive(Debug, Clone)]
struct Start {
    model: String,
    session: Value,
}

impl Start {
    fn of(req: &TalkRequest) -> Result<Self, Error> {
        let named = |name: &Option<String>, or: &str| -> Result<String, Error> {
            let name = name.as_deref().map(str::trim).filter(|n| !n.is_empty());
            let name = name.unwrap_or(or);
            let plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
            match name.chars().all(plain) {
                true => Ok(name.to_string()),
                false => Err(invalid(format!(
                    "`{name}` is no name of a model or a voice"
                ))),
            }
        };
        let model = named(&req.model, DEFAULT_MODEL)?;
        let voice = named(&req.voice, DEFAULT_VOICE)?;
        let rate = req.sample_rate.unwrap_or(24_000);
        if !RATES.contains(&rate) {
            return Err(invalid(format!(
                "sample_rate {rate} is not one of {RATES:?}"
            )));
        }
        if req.history.len() > MOST_HISTORY {
            return Err(invalid(format!(
                "history has more than {MOST_HISTORY} messages"
            )));
        }
        let input: Vec<Value> = req
            .history
            .iter()
            .filter(|said| !said.text.trim().is_empty())
            .map(|said| {
                let kind = match said.role {
                    TalkRole::Assistant => "output_text",
                    _ => "input_text",
                };
                json!({ "type": "message", "role": said.role,
                    "content": [{ "type": kind, "text": said.text }] })
            })
            .collect();
        let session = json!({
            "model": model,
            "instructions": req.instructions,
            "input": input,
            "audio": {
                "format": { "type": "audio/pcm", "rate": rate },
                "output": { "voice": voice },
            },
            "delegation": { "type": "client" },
            // No recording and no copy of the session is kept.
            "store": false,
        });
        Ok(Self { model, session })
    }
}

/// How the link stands.
#[derive(Default)]
struct Link {
    seconds: f64,
    closed: Option<String>,
}

impl Link {
    /// One event of theirs, for the caller.
    fn hear(&mut self, event: &Value, key: &str) -> Option<Out> {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let mut seconds = |event: &Value| {
            if let Some(seconds) = event["usage"]["seconds"].as_f64() {
                // It only grows: an older one that comes late takes nothing.
                self.seconds = self.seconds.max(seconds);
            }
        };
        let words = |kind: &str| {
            Out::Event(json!({ "type": kind, "text": event["delta"],
                "start_ms": event["start_ms"], "end_ms": event["end_ms"] }))
        };
        match event["type"].as_str().unwrap_or_default() {
            "session.output_audio.delta" => {
                let sound = event["delta"].as_str().unwrap_or_default();
                let sound = base64::engine::general_purpose::STANDARD
                    .decode(sound)
                    .ok()?;
                (!sound.is_empty()).then_some(Out::Sound(sound))
            }
            "session.input_transcript.delta" => Some(words("heard")),
            "session.output_transcript.delta" => Some(words("spoken")),
            "session.delegation.created" => Some(Out::Event(
                json!({ "type": "asks", "id": event["delegation"]["id"] }),
            )),
            "session.commentary.appended"
            | "session.thinking.appended"
            | "session.instructions.appended" => Some(Out::Event(
                json!({ "type": "told", "id": event["client_event_id"] }),
            )),
            "session.usage.updated" => {
                seconds(event);
                Some(Out::Event(
                    json!({ "type": "usage", "seconds": self.seconds,
                    "context": event["context_window"]["usage_ratio"] }),
                ))
            }
            "session.closed" => {
                seconds(event);
                self.closed = Some(match text(&event["reason"]) {
                    reason if reason.is_empty() => "remote_hangup".into(),
                    reason => reason,
                });
                None
            }
            // Theirs may end a phrase and not the session, which says so.
            "error" | "info" => {
                let what = match event["type"].as_str() {
                    Some("error") => &event["error"],
                    _ => event,
                };
                Some(Out::Event(json!({ "type": "note",
                    "code": what["code"].as_str().or(what["type"].as_str()).unwrap_or("error"),
                    "message": said(&text(&what["message"]), key) })))
            }
            _ => None,
        }
    }
}

/// The message of ours for one frame of the caller's.
fn message_of(frame: ChannelItem) -> Result<Option<Value>, Error> {
    let ask = match frame {
        ChannelItem::Binary(sound) if sound.is_empty() => return Ok(None),
        ChannelItem::Binary(sound) => {
            let audio = base64::engine::general_purpose::STANDARD.encode(&sound);
            return Ok(Some(
                json!({ "type": "session.input_audio.append", "audio": audio }),
            ));
        }
        ChannelItem::Text(text) => serde_json::from_str::<Ask>(&text)
            .map_err(|e| invalid(format!("a message of `input`: {e}")))?,
    };
    Ok(Some(match ask {
        Ask::Mute => json!({ "type": "session.input_audio.mute" }),
        Ask::Unmute => json!({ "type": "session.input_audio.unmute" }),
        Ask::Tell { id, how, of, text } => {
            let text = match text.char_indices().nth(MOST_TOLD_CHARS) {
                Some((end, _)) => {
                    tracing::warn!("a text told is longer than 500 tokens and was cut");
                    text[..end].to_string()
                }
                None => text,
            };
            let kind = match how {
                How::Answer => "session.commentary.append",
                How::Progress => "session.thinking.append",
                How::Instruct => "session.instructions.append",
            };
            json!({ "type": kind, "event_id": id, "delegation_id": of, "content": text })
        }
    }))
}

/// Holds the talk until one side ends it. `heard` is the caller's stream,
/// `out` whoever writes to it.
async fn converse<S>(
    url: &str,
    key: &str,
    start: &Start,
    mut heard: S,
    out: &mpsc::Sender<Out>,
    limits: Limits,
) -> Result<TalkEnd, Error>
where
    S: Stream<Item = Result<ChannelItem, Error>> + Unpin,
{
    let over = Instant::now() + limits.whole;
    let mut request = url
        .into_client_request()
        .map_err(|_| Error::Handler("provider/config: the address is not one".into()))?;
    let mut header = HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| {
        Error::Handler("provider/auth_expired: the key has characters no key has".into())
    })?;
    header.set_sensitive(true);
    request.headers_mut().insert("authorization", header);
    let config = WebSocketConfig::default()
        .max_message_size(Some(MOST_MESSAGE_BYTES))
        .max_frame_size(Some(MOST_MESSAGE_BYTES));
    let opening = async {
        let connecting = tokio_tungstenite::connect_async_with_config(request, Some(config), true);
        let (mut socket, _) = connecting.await.map_err(|e| lost(e, key))?;
        let first = json!({ "type": "session.start", "event_id": "start",
            "session": start.session });
        socket
            .send(Message::text(first.to_string()))
            .await
            .map_err(|e| lost(e, key))?;
        // Nothing the person says leaves before they accept the session.
        loop {
            let event = match socket.next().await {
                Some(Ok(Message::Text(text))) => {
                    serde_json::from_str::<Value>(&text).unwrap_or_default()
                }
                Some(Ok(Message::Close(_))) | None => {
                    return Err(late("the service closed before it began"));
                }
                Some(Ok(_)) => continue,
                Some(Err(e)) => return Err(lost(e, key)),
            };
            match event["type"].as_str().unwrap_or_default() {
                "session.started" => return Ok((socket, event)),
                "error" => return Err(refused(None, &event["error"], key)),
                "session.closed" => return Err(late("the service closed before it began")),
                _ => {}
            }
        }
    };
    // What comes meanwhile waits in the stream, which holds its writer back.
    let (socket, started) = tokio::select! {
        opened = tokio::time::timeout(limits.connect, opening) => {
            opened.map_err(|_| late("no answer in time"))??
        }
        () = out.closed() => return Err(gone()),
    };
    let expires_at = &started["session"]["expires_at"];
    let _ = out
        .send(Out::Event(
            json!({ "type": "started", "expires_at": expires_at }),
        ))
        .await;

    let (mut to, mut from) = socket.split();
    let (sends, mut leaving) = mpsc::channel::<Message>(MOST_WAITING);
    // On its own: a message that waits to leave never keeps theirs unread.
    let mut sending = tokio::spawn(async move {
        while let Some(message) = leaving.recv().await {
            if !matches!(
                tokio::time::timeout(limits.send, to.send(message)).await,
                Ok(Ok(()))
            ) {
                break;
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(1), to.close()).await;
    });

    let mut link = Link::default();
    // Since when we said goodbye, and why the call fails after it.
    let mut closing: Option<Instant> = None;
    let mut failed: Option<Error> = None;
    let bye = || Message::text(json!({ "type": "session.close", "event_id": "close" }).to_string());
    while link.closed.is_none() {
        let mut end = None;
        tokio::select! {
            theirs = from.next() => match theirs {
                Some(Ok(Message::Text(text))) => {
                    let event: Value = serde_json::from_str(&text).unwrap_or_default();
                    if let Some(told) = link.hear(&event, key)
                        && out.try_send(told).is_err()
                        && closing.is_none()
                    {
                        end = Some(Some(gone()));
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
            frame = heard.next(), if closing.is_none() => match frame {
                Some(Ok(frame)) => match message_of(frame) {
                    Ok(Some(message)) => {
                        if sends.try_send(Message::text(message.to_string())).is_err() {
                            end = Some(Some(late("the service stopped taking the sound")));
                        }
                    }
                    Ok(None) => {}
                    Err(error) => end = Some(Some(error)),
                },
                // Given up, or at its end: either way nobody talks any more.
                Some(Err(_)) | None => end = Some(None),
            },
            () = out.closed(), if closing.is_none() => end = Some(Some(gone())),
            () = tokio::time::sleep_until(closing.map_or(over, |at| at + limits.close)) => {
                match closing {
                    Some(_) => break,
                    None => end = Some(None),
                }
            }
        }
        if let Some(error) = end {
            // The time goes on until they hear it.
            closing = Some(Instant::now());
            failed = error;
            if sends.try_send(bye()).is_err() {
                break;
            }
        }
    }
    drop(sends);
    if tokio::time::timeout(limits.send, &mut sending)
        .await
        .is_err()
    {
        sending.abort();
    }
    if let Some(error) = failed {
        return Err(error);
    }
    Ok(TalkEnd {
        model: start.model.clone(),
        seconds: link.seconds,
        confirmed: link.closed.is_some(),
        reason: link.closed.unwrap_or_else(|| {
            let ours = closing.is_some();
            if ours {
                "close_requested"
            } else {
                "connection_lost"
            }
            .into()
        }),
    })
}

fn gone() -> Error {
    Error::Handler("provider/cancelled: nobody hears the talk".into())
}

/// Writes what comes of the talk, in its order, until it ends or its reader
/// leaves.
async fn write(output: OutputStream, mut news: mpsc::Receiver<Out>) {
    while let Some(out) = news.recv().await {
        let written = match out {
            Out::Sound(sound) => output.write(&sound).await,
            Out::Event(event) => output.send(&event).await,
        };
        if written.is_err() {
            return;
        }
    }
    let _ = output.close().await;
}

/// The key and the endpoint it is for.
async fn resolved(iii: &IIIClient, cache: &ScaffoldCache) -> Result<(String, String), Error> {
    let token = cache.load_token(iii, state::STATE_SCOPE).await;
    let resolved = cache
        .resolve(
            iii,
            crate::PROVIDER_ID,
            token.as_deref(),
            Some(crate::register::CREDENTIAL_ENV_VAR),
        )
        .await?;
    let config = config_from_resolve(DEFAULT_MODEL, None, &resolved).map_err(|e| match e {
        ConfigError::NotConfigured => {
            Error::Handler("provider/not_configured: OpenAI has no key on this engine".into())
        }
        other => Error::Handler(format!("provider/config: {other}")),
    })?;
    Ok((config.credential_value, config.api_url))
}

pub async fn talk(
    iii: &IIIClient,
    cache: &ScaffoldCache,
    req: TalkRequest,
) -> Result<TalkEnd, Error> {
    let (out, news) = mpsc::channel(MOST_WAITING * 4);
    // Before anything is refused: whoever reads it gets its end.
    let writing = tokio::spawn(write(req.output.clone(), news));
    let talked = async {
        let start = Start::of(&req)?;
        let (key, api_url) = resolved(iii, cache).await?;
        let url = sessions_url(&api_url)?;
        converse(&url, &key, &start, req.input.frames(), &out, LIMITS).await
    }
    .await;
    drop(out);
    let _ = tokio::time::timeout(Duration::from_secs(5), writing).await;
    if talked
        .as_ref()
        .is_err_and(|e| e.to_string().contains("provider/auth_expired"))
    {
        cache.forget_resolved();
    }
    talked
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct TalkOptionsRequest {
    /// The model to look for with the key; `gpt-live-1.2` when omitted.
    #[serde(default)]
    pub model: Option<String>,
}

/// Whether the key has the model: their model endpoint, which costs nothing.
async fn look(
    http: &reqwest::Client,
    api_url: &str,
    key: &str,
    model: &str,
) -> (TalkState, Option<String>) {
    let route = format!("models/{model}");
    let Some(url) = sibling_url(api_url, &["/responses", "/chat/completions"], &route) else {
        return (TalkState::NoModel, None);
    };
    let asking = http
        .get(url)
        .bearer_auth(key)
        .timeout(Duration::from_secs(8))
        .send();
    let response = match asking.await {
        Ok(response) => response,
        Err(error) => {
            let error = error.without_url().to_string();
            return (TalkState::Unknown, Some(said(&error, key)));
        }
    };
    let state = match response.status().as_u16() {
        200..=299 => return (TalkState::Ready, None),
        401 => TalkState::KeyRefused,
        403 | 404 => TalkState::NoModel,
        _ => TalkState::Unknown,
    };
    let body: Value = response.json().await.unwrap_or_default();
    let words = body["error"]["message"]
        .as_str()
        .map(|text| said(text, key));
    (state, words)
}

pub async fn options(
    iii: &IIIClient,
    http: &reqwest::Client,
    cache: &ScaffoldCache,
    req: TalkOptionsRequest,
) -> Result<TalkOptions, Error> {
    let model = req
        .model
        .filter(|model| MODELS.iter().any(|(id, _)| id == model));
    let model = model.unwrap_or_else(|| DEFAULT_MODEL.into());
    // Who asks may have typed the key a moment ago.
    cache.forget_resolved();
    let (state, detail) = match resolved(iii, cache).await {
        Ok((key, api_url)) => look(http, &api_url, &key, &model).await,
        Err(Error::Handler(why)) if why.starts_with("provider/not_configured") => {
            (TalkState::NoKey, None)
        }
        Err(error) => return Err(error),
    };
    Ok(TalkOptions {
        name: "OpenAI".into(),
        state,
        detail,
        key_name: Some(crate::register::CREDENTIAL_ENV_VAR.into()),
        model,
        models: MODELS
            .iter()
            .map(|(id, name)| TalkModel {
                id: id.to_string(),
                name: name.to_string(),
                usd_per_minute: Some(USD_PER_MINUTE),
            })
            .collect(),
        voice: DEFAULT_VOICE.into(),
        voices: VOICES
            .iter()
            .map(|(id, name, language, gender)| TalkVoice {
                id: id.to_string(),
                name: name.to_string(),
                language: language.to_string(),
                gender: Some(gender.to_string()),
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests;
