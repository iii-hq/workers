//! `provider::elevenlabs::transcribe_live`: speech written while it is said,
//! on their realtime speech to text. The sound goes on as it comes; its end
//! asks for the final text. All the sound sent is billed, silence too, so
//! what is sent is the caller's to choose.

use std::time::Duration;

use base64::Engine as _;
use futures::{SinkExt, Stream, StreamExt};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, InputStream, OutputStream};
use llm_router::provider_scaffold::cache::ScaffoldCache;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message};

use crate::answers::said;
use crate::errors::upstream_status;
use crate::speech::{Resolved, TranscribeResponse, resolve};

const RATES: [u32; 6] = [8_000, 16_000, 22_050, 24_000, 44_100, 48_000];
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// From the end of the sound to its text.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(15);
/// A message of theirs holds the text of one stretch of speech.
const MOST_MESSAGE_BYTES: usize = 1024 * 1024;
/// They settle a stretch by themselves at about 36 seconds. Asked for before
/// that, each settled text answers one request; at a pause no word is cut.
const SETTLE_AT_A_PAUSE_SECS: usize = 20;
const SETTLE_SECS: usize = 30;
/// Of full scale: nobody is speaking.
const PAUSE_LEVEL: i16 = 400;
/// Less sound than this is refused when it is to be settled.
const LEAST_MS: usize = 500;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TranscribeLiveRequest {
    /// Speech-to-text model id; `scribe_v3` when omitted. The realtime model
    /// of the same version writes.
    #[serde(default)]
    pub model: Option<String>,
    /// 16-bit little-endian mono PCM, while it is said. Its end asks for the
    /// final text; aborted, nothing is written.
    pub audio: InputStream,
    /// Samples a second: 8000, 16000 (default), 22050, 24000, 44100, 48000.
    #[serde(default)]
    pub sample_rate: Option<u32>,
    /// Gets `{text}` messages: the text so far, each in place of the one
    /// before.
    pub partials: OutputStream,
    /// Language code; detected when omitted.
    #[serde(default)]
    pub language: Option<String>,
}

#[derive(Debug, Serialize)]
struct Partial<'a> {
    text: &'a str,
}

/// The realtime model of the version that `model` names.
pub(crate) fn live_model(model: &str) -> Option<&'static str> {
    match model {
        // Their batch endpoint answers the two of v1 with v3.
        "" | "scribe_v3" | "scribe_v3_live" | "scribe_v1" | "scribe_v1_experimental" => {
            Some("scribe_v3_live")
        }
        "scribe_v2" | "scribe_v2_realtime" => Some("scribe_v2_realtime"),
        _ => None,
    }
}

#[derive(Debug, Clone)]
struct Ask {
    model: &'static str,
    rate: u32,
    language: Option<String>,
}

impl Ask {
    fn of(model: Option<&str>, rate: Option<u32>, language: Option<&str>) -> Result<Self, Error> {
        let model = model.unwrap_or_default().trim();
        let Some(live) = live_model(model) else {
            return Err(invalid(format!("model `{model}` does not write live")));
        };
        let rate = rate.unwrap_or(16_000);
        if !RATES.contains(&rate) {
            return Err(invalid(format!(
                "sample_rate {rate} is not one of {RATES:?}"
            )));
        }
        // They take `pt`, not `pt-BR`.
        let language = language
            .and_then(|tag| tag.trim().split(['-', '_']).next())
            .map(str::to_ascii_lowercase)
            .filter(|code| !code.is_empty());
        if let Some(code) = &language
            && !code.chars().all(|c| c.is_ascii_alphabetic())
        {
            return Err(invalid("language is not a language code".into()));
        }
        Ok(Self {
            model: live,
            rate,
            language,
        })
    }

    fn bytes(&self, millis: usize) -> usize {
        self.rate as usize * 2 * millis / 1000 / 2 * 2
    }

    /// `http` stays without TLS, for a server of the person's own.
    fn url(&self, api_url: &str) -> String {
        let address = match api_url.split_once("://") {
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => format!("ws://{rest}"),
            Some((_, rest)) => format!("wss://{rest}"),
            None => format!("wss://{api_url}"),
        };
        let Self {
            model,
            rate,
            language,
        } = self;
        let language = language
            .as_ref()
            .map(|code| format!("&language_code={code}"))
            .unwrap_or_default();
        format!(
            "{address}/speech-to-text/realtime?model_id={model}&audio_format=pcm_{rate}\
             &commit_strategy=manual{language}"
        )
    }
}

fn invalid(what: String) -> Error {
    Error::Handler(format!("provider/invalid_input: {what}"))
}

/// What they say when a session ends badly, by their list of error events.
fn failed(kind: &str, message: &str, credential: &str) -> Option<Error> {
    let code = match kind {
        "auth_error" => "provider/auth_expired",
        "quota_exceeded" => "provider/quota_exceeded",
        "rate_limited" | "queue_overflow" | "commit_throttled" => "provider/rate_limited",
        "input_error" | "invalid_request" | "chunk_size_exceeded" => "provider/invalid_input",
        "unaccepted_terms" => "provider/upstream_status",
        "error"
        | "transcriber_error"
        | "resource_exhausted"
        | "session_time_limit_exceeded"
        | "insufficient_audio_activity" => "provider/upstream_transient",
        _ => return None,
    };
    let message = said(message, credential);
    Some(Error::Handler(format!("{code}: {kind}: {message}")))
}

fn lost(error: tungstenite::Error, credential: &str) -> Error {
    match error {
        tungstenite::Error::Http(response) => {
            let status = response.status().as_u16();
            let body = response.into_body().unwrap_or_default();
            upstream_status(status, &String::from_utf8_lossy(&body), credential)
        }
        error => Error::Handler(format!(
            "provider/upstream: {}",
            said(&error.to_string(), credential)
        )),
    }
}

/// The kind of a message and its text; a failure, or the end, is the error.
fn event(
    message: Option<Result<Message, tungstenite::Error>>,
    credential: &str,
) -> Result<(String, String), Error> {
    let text = match message {
        Some(Ok(Message::Text(text))) => text,
        Some(Ok(Message::Close(_))) | None => {
            return Err(Error::Handler(
                "provider/upstream_transient: the service closed before the end".into(),
            ));
        }
        Some(Ok(_)) => return Ok(Default::default()),
        Some(Err(e)) => return Err(lost(e, credential)),
    };
    let said: Value = serde_json::from_str(&text).unwrap_or_default();
    let field = |name: &str| said[name].as_str().unwrap_or_default().trim().to_string();
    let kind = field("message_type");
    match failed(&kind, &field("error"), credential) {
        Some(error) => Err(error),
        None => Ok((kind, field("text"))),
    }
}

fn is_a_pause(pcm: &[u8]) -> bool {
    pcm.chunks_exact(2)
        .all(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() < PAUSE_LEVEL.unsigned_abs())
}

/// Sends `sound` and gives back its text; `so_far` holds the text meanwhile.
async fn write_live<S, B, E>(
    resolved: &Resolved,
    ask: &Ask,
    mut sound: S,
    so_far: &watch::Sender<String>,
) -> Result<TranscribeResponse, Error>
where
    S: Stream<Item = Result<B, E>> + Unpin,
    B: AsRef<[u8]>,
    E: std::fmt::Display,
{
    let key = resolved.credential.as_str();
    let mut request = ask
        .url(&resolved.api_url)
        .into_client_request()
        .map_err(|_| invalid("the address of the service is not one".into()))?;
    let mut header = HeaderValue::from_str(key).map_err(|_| {
        Error::Handler("provider/auth_expired: the key has characters no key has".into())
    })?;
    header.set_sensitive(true);
    request.headers_mut().insert("xi-api-key", header);
    let limits = WebSocketConfig::default()
        .max_message_size(Some(MOST_MESSAGE_BYTES))
        .max_frame_size(Some(MOST_MESSAGE_BYTES));
    let opening = async {
        let connecting = tokio_tungstenite::connect_async_with_config(request, Some(limits), true);
        let (mut socket, _) = connecting.await.map_err(|e| lost(e, key))?;
        // A key that is refused gets no sound.
        while event(socket.next().await, key)?.0 != "session_started" {}
        Ok::<_, Error>(socket)
    };
    let (mut to, mut from) = tokio::time::timeout(CONNECT_TIMEOUT, opening)
        .await
        .map_err(|_| Error::Handler("provider/upstream_transient: no answer in time".into()))??
        .split();

    let (least, most) = (ask.bytes(100), ask.bytes(1_000));
    let mut waiting: Vec<u8> = Vec::new();
    // Sound sent since a text was last asked for, and in all.
    let (mut open, mut sent) = (0, 0);
    // Texts asked for that did not come yet.
    let mut owed = 0_u32;
    let mut settled: Vec<String> = Vec::new();
    let mut answer_by: Option<Instant> = None;
    loop {
        // Each round sends what there is, a second at most, so that what they
        // say is heard while a long wait is caught up with.
        let ready = match answer_by {
            None => waiting.len() >= least,
            Some(_) => !waiting.is_empty(),
        };
        if ready {
            let mut piece: Vec<u8> = waiting.drain(..waiting.len().min(most) / 2 * 2).collect();
            open += piece.len();
            let last = answer_by.is_some() && waiting.is_empty();
            if last && open < ask.bytes(LEAST_MS) {
                let quiet = ask.bytes(LEAST_MS) - open;
                piece.resize(piece.len() + quiet, 0);
            }
            sent += piece.len();
            let settle = last
                || open >= ask.bytes(SETTLE_SECS * 1_000)
                || open >= ask.bytes(SETTLE_AT_A_PAUSE_SECS * 1_000) && is_a_pause(&piece);
            let message = json!({
                "message_type": "input_audio_chunk",
                "audio_base_64": base64::engine::general_purpose::STANDARD.encode(&piece),
                "commit": settle,
                "sample_rate": ask.rate,
            });
            if settle {
                owed += 1;
                open = 0;
            }
            // Why it closed is in what they said last.
            if to.send(Message::text(message.to_string())).await.is_err() {
                waiting.clear();
            }
        }
        if answer_by.is_some() && waiting.is_empty() && owed == 0 {
            break;
        }
        let late = async {
            match answer_by {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            biased;
            said = from.next() => {
                let (kind, text) = event(said, key)?;
                match kind.as_str() {
                    // Between a request and its answer it may be of either
                    // stretch.
                    "partial_transcript" if owed == 0 && !text.is_empty() => {
                        so_far.send_replace(joined(&settled, &text));
                    }
                    "committed_transcript" => {
                        owed = owed.saturating_sub(1);
                        if !text.is_empty() {
                            settled.push(text);
                            so_far.send_replace(joined(&settled, ""));
                        }
                    }
                    _ => {}
                }
            }
            piece = sound.next(), if answer_by.is_none() && waiting.len() < least => match piece {
                Some(Ok(piece)) => waiting.extend_from_slice(piece.as_ref()),
                Some(Err(_)) => {
                    let _ = to.close().await;
                    return Err(Error::Handler("provider/cancelled: the sound was given up".into()));
                }
                None => {
                    waiting.truncate(waiting.len() / 2 * 2);
                    answer_by = Some(Instant::now() + ANSWER_TIMEOUT);
                    // Everything went at a pause, and only its text is owed;
                    // or a tail goes yet; or nothing was ever said.
                    if waiting.is_empty() && open > 0 {
                        waiting.resize(ask.bytes(100), 0);
                    }
                }
            },
            () = late => {
                return Err(Error::Handler(
                    "provider/upstream_transient: the final text did not come in time".into(),
                ));
            }
            () = std::future::ready(()), if waiting.len() >= least
                || answer_by.is_some() && !waiting.is_empty() => {}
        }
    }
    let _ = to.close().await;
    Ok(TranscribeResponse {
        model: ask.model.to_string(),
        text: joined(&settled, ""),
        segments: Vec::new(),
        language: ask.language.clone(),
        duration_secs: Some(sent as f64 / 2.0 / f64::from(ask.rate)),
    })
}

fn joined(settled: &[String], open: &str) -> String {
    let texts = settled.iter().map(String::as_str).chain([open]);
    texts
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub async fn transcribe_live(
    iii: &IIIClient,
    cache: &ScaffoldCache,
    req: TranscribeLiveRequest,
) -> Result<TranscribeResponse, Error> {
    let ask = Ask::of(
        req.model.as_deref(),
        req.sample_rate,
        req.language.as_deref(),
    )?;
    let resolved = resolve(iii, cache).await?;
    let (so_far, mut news) = watch::channel(String::new());
    // On its own: a reader that is slow, or gone, never holds the sound back,
    // and gets the latest text.
    let partials = req.partials;
    let telling = tokio::spawn(async move {
        while news.changed().await.is_ok() {
            let text = news.borrow_and_update().clone();
            if partials.send(&Partial { text: &text }).await.is_err() {
                break;
            }
        }
        let _ = partials.close().await;
    });
    let written = write_live(&resolved, &ask, req.audio, &so_far).await;
    drop(so_far);
    let _ = tokio::time::timeout(Duration::from_secs(1), telling).await;
    if written
        .as_ref()
        .is_err_and(|e| e.to_string().contains("provider/auth_expired"))
    {
        cache.forget_resolved();
    }
    written
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_hdr_async;
    use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};

    use super::*;

    /// What the service of a test got.
    #[derive(Debug, Default)]
    struct Got {
        path: String,
        key: String,
        /// Bytes of each piece, and whether its text was asked for.
        pieces: Vec<(usize, bool)>,
    }

    /// What it says to a piece: messages, or `None` to close.
    type Says = Box<dyn Fn(usize, bool) -> Option<Vec<Value>> + Send + Sync>;

    /// A server that speaks as their realtime reference says. `refuses`: the
    /// answer to the handshake.
    async fn service(
        refuses: Option<(u16, &'static str)>,
        says: Says,
    ) -> (Resolved, Arc<Mutex<Got>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let got = Arc::new(Mutex::new(Got::default()));
        let log = got.clone();
        tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let asked = log.clone();
            #[allow(clippy::result_large_err)]
            let shake = move |request: &Request, response: Response| {
                let mut got = asked.lock().unwrap();
                got.path = request.uri().to_string();
                let key = request.headers().get("xi-api-key");
                got.key = key.unwrap().to_str().unwrap().to_string();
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
            let started =
                json!({ "message_type": "session_started", "session_id": "s", "config": {} });
            let _ = socket.send(Message::text(started.to_string())).await;
            while let Some(Ok(Message::Text(text))) = socket.next().await {
                let piece: Value = serde_json::from_str(&text).unwrap();
                assert_eq!(piece["message_type"], "input_audio_chunk");
                assert_eq!(piece["sample_rate"], 16_000);
                let sound = base64::engine::general_purpose::STANDARD
                    .decode(piece["audio_base_64"].as_str().unwrap())
                    .unwrap();
                let commit = piece["commit"].as_bool().unwrap();
                log.lock().unwrap().pieces.push((sound.len(), commit));
                match says(sound.len(), commit) {
                    Some(messages) => {
                        for message in messages {
                            let _ = socket.send(Message::text(message.to_string())).await;
                        }
                    }
                    None => return,
                }
            }
        });
        let credential = "test-key".to_string();
        (
            Resolved {
                credential,
                api_url,
            },
            got,
        )
    }

    fn partial(text: &str) -> Value {
        json!({ "message_type": "partial_transcript", "text": text })
    }

    fn committed(text: &str) -> Value {
        json!({ "message_type": "committed_transcript", "text": text })
    }

    /// `secs` of a voice, or of silence, in pieces of 100 ms.
    fn sound(secs: f32, level: i16) -> Vec<Result<Vec<u8>, String>> {
        let piece: Vec<u8> = level.to_le_bytes().repeat(1_600);
        vec![Ok(piece); (secs * 10.0) as usize]
    }

    async fn write(
        resolved: &Resolved,
        pieces: Vec<Result<Vec<u8>, String>>,
    ) -> (Result<TranscribeResponse, String>, String) {
        let ask = Ask::of(None, None, Some("pt-BR")).unwrap();
        let (so_far, last) = watch::channel(String::new());
        let written = write_live(resolved, &ask, futures::stream::iter(pieces), &so_far).await;
        let shown = last.borrow().clone();
        (written.map_err(|e| e.to_string()), shown)
    }

    #[tokio::test]
    async fn speech_is_written_while_it_is_said() {
        let says: Says = Box::new(|_, commit| {
            Some(match commit {
                false => vec![partial("O pedido")],
                true => vec![partial(""), committed("O pedido saiu às oito.")],
            })
        });
        let (resolved, got) = service(None, says).await;
        let (written, shown) = write(&resolved, sound(2.0, 5_000)).await;
        let written = written.unwrap();
        assert_eq!(written.text, "O pedido saiu às oito.");
        assert_eq!(written.model, "scribe_v3_live");
        assert_eq!(shown, "O pedido saiu às oito.");
        let got = got.lock().unwrap();
        assert_eq!(got.key, "test-key");
        assert_eq!(
            got.path,
            "/v1/speech-to-text/realtime?model_id=scribe_v3_live&audio_format=pcm_16000\
             &commit_strategy=manual&language_code=pt"
        );
        // Every sample went once, and the text was asked for once, at the end.
        let asked: Vec<bool> = got.pieces.iter().map(|(_, commit)| *commit).collect();
        assert_eq!(asked.iter().filter(|commit| **commit).count(), 1);
        assert!(asked.last().unwrap());
        let sent: usize = got.pieces.iter().map(|(bytes, _)| bytes).sum();
        assert!((64_000..=64_000 + 3_200).contains(&sent), "{sent}");
        assert_eq!(written.duration_secs, Some(sent as f64 / 32_000.0));
    }

    #[tokio::test]
    async fn long_speech_is_settled_at_a_pause_and_nothing_of_it_is_lost() {
        let count = Mutex::new(0);
        let says: Says = Box::new(move |_, commit| {
            if !commit {
                return Some(vec![]);
            }
            let mut count = count.lock().unwrap();
            *count += 1;
            Some(vec![committed(&format!("Part {count}."))])
        });
        let (resolved, got) = service(None, says).await;
        let mut pieces = sound(22.0, 5_000);
        pieces.extend(sound(0.2, 0));
        pieces.extend(sound(31.0, 5_000));
        let (written, _) = write(&resolved, pieces).await;
        assert_eq!(written.unwrap().text, "Part 1. Part 2. Part 3.");
        let mut open = 0;
        for (bytes, commit) in &got.lock().unwrap().pieces {
            open += bytes;
            // Never as long as they would settle it by themselves.
            assert!(open <= 31 * 32_000, "{open}");
            open = if *commit { 0 } else { open };
        }
        assert_eq!(open, 0, "the end was asked for");
    }

    #[tokio::test]
    async fn a_short_word_has_the_sound_a_text_needs() {
        let says: Says = Box::new(|_, commit| {
            Some(if commit {
                vec![committed("Sim.")]
            } else {
                vec![]
            })
        });
        let (resolved, got) = service(None, says).await;
        let (written, _) = write(&resolved, sound(0.2, 5_000)).await;
        assert_eq!(written.unwrap().text, "Sim.");
        let sent: usize = got.lock().unwrap().pieces.iter().map(|(b, _)| b).sum();
        assert_eq!(sent, 16_000);
    }

    #[tokio::test]
    async fn nothing_said_is_nothing_sent() {
        let (resolved, got) = service(None, Box::new(|_, _| Some(vec![]))).await;
        let (written, _) = write(&resolved, vec![]).await;
        assert_eq!(written.unwrap().text, "");
        assert!(got.lock().unwrap().pieces.is_empty());
    }

    #[tokio::test]
    async fn sound_given_up_is_not_written() {
        let says: Says = Box::new(|_, commit| {
            assert!(!commit, "no text is asked for");
            Some(vec![partial("O ped")])
        });
        let (resolved, _) = service(None, says).await;
        let mut pieces = sound(0.5, 5_000);
        pieces.push(Err("gone".into()));
        let (written, _) = write(&resolved, pieces).await;
        assert!(written.unwrap_err().contains("provider/cancelled"));
    }

    #[tokio::test]
    async fn a_failure_midway_has_its_code_and_never_the_key() {
        for (kind, code) in [
            ("auth_error", "provider/auth_expired"),
            ("quota_exceeded", "provider/quota_exceeded"),
            ("rate_limited", "provider/rate_limited"),
            ("resource_exhausted", "provider/upstream_transient"),
            ("input_error", "provider/invalid_input"),
        ] {
            let says: Says = Box::new(move |_, _| {
                Some(vec![
                    json!({ "message_type": kind, "error": "no: test-key" }),
                ])
            });
            let (resolved, _) = service(None, says).await;
            let (written, _) = write(&resolved, sound(1.0, 5_000)).await;
            let error = written.unwrap_err();
            assert!(
                error.contains(code) && !error.contains("test-key"),
                "{error}"
            );
        }
        // It just goes.
        let (resolved, _) = service(None, Box::new(|_, _| None)).await;
        let (written, _) = write(&resolved, sound(1.0, 5_000)).await;
        assert!(written.is_err());
        // The handshake itself is refused.
        for (status, body, code) in [
            (
                401,
                r#"{"detail":{"status":"invalid_api_key","message":"test-key"}}"#,
                "auth_expired",
            ),
            (
                403,
                r#"{"detail":{"code":"subscription_required","message":"m"}}"#,
                "plan_denied",
            ),
            (500, "", "upstream_transient"),
        ] {
            let refuses = Some((status, body));
            let (resolved, got) = service(refuses, Box::new(|_, _| Some(vec![]))).await;
            let (written, _) = write(&resolved, sound(1.0, 5_000)).await;
            let error = written.unwrap_err();
            assert!(
                error.contains(code) && !error.contains("test-key"),
                "{error}"
            );
            assert!(got.lock().unwrap().pieces.is_empty());
        }
    }

    #[tokio::test]
    async fn an_address_with_tls_is_reached_with_tls() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_url = format!("https://{}/v1", listener.local_addr().unwrap());
        let hello = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut first = [0_u8; 1];
            socket.readable().await.unwrap();
            socket.try_read(&mut first).unwrap();
            first[0]
        });
        let credential = "test-key".to_string();
        let resolved = Resolved {
            credential,
            api_url,
        };
        assert!(write(&resolved, sound(1.0, 5_000)).await.0.is_err());
        // A TLS handshake record.
        assert_eq!(hello.await.unwrap(), 0x16);
    }

    #[test]
    fn a_request_is_refused_before_anything_is_paid() {
        let no = |model, rate, language| Ask::of(model, rate, language).unwrap_err().to_string();
        assert!(no(Some("scribe_v2_medical"), None, None).contains("does not write live"));
        assert!(no(None, Some(11_025), None).contains("sample_rate"));
        assert!(no(None, None, Some("p&t=1")).contains("language"));
        let ask = Ask::of(Some("scribe_v2"), Some(48_000), Some("")).unwrap();
        assert_eq!(
            ask.url("https://api.elevenlabs.io/v1"),
            "wss://api.elevenlabs.io/v1/speech-to-text/realtime?model_id=scribe_v2_realtime\
             &audio_format=pcm_48000&commit_strategy=manual"
        );
    }
}
