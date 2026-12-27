//! `provider::elevenlabs::transcribe_live`: speech written while it is said,
//! on their realtime speech to text. The sound goes on as it comes; its end
//! asks for the final text. All the sound sent is billed, silence too, so
//! what is sent is the caller's to choose.

use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use base64::Engine as _;
use futures::{FutureExt, SinkExt, Stream, StreamExt};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, InputStream, OutputStream};
use llm_router::provider_scaffold::cache::ScaffoldCache;
use llm_router::provider_scaffold::terms::{TermLimits, fitting};
use llm_router::speech::LIVE_TIMEOUT_MS;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::answers::said;
use crate::errors::upstream_status;
use crate::speech::{Resolved, TranscribeResponse, resolve};

const RATES: [u32; 6] = [8_000, 16_000, 22_050, 24_000, 44_100, 48_000];

/// How long each step may take.
#[derive(Debug, Clone, Copy)]
struct Limits {
    /// To the first thing they say.
    connect: Duration,
    /// For a second of sound to leave.
    send: Duration,
    /// From the last of the sound to its text.
    answer: Duration,
    /// To say goodbye. The connection is dropped after it all the same.
    close: Duration,
    /// For all of it. The router gives up then: nobody waits for the text,
    /// and a caller that forgot its microphone would go on paying.
    whole: Duration,
    /// Sound that is kept while they do not begin, or a piece does not leave,
    /// so that its end and its being given up are heard. More holds the caller
    /// back.
    kept_secs: usize,
}

const LIMITS: Limits = Limits {
    connect: Duration::from_secs(10),
    send: Duration::from_secs(10),
    answer: Duration::from_secs(15),
    close: Duration::from_secs(1),
    whole: Duration::from_millis(LIVE_TIMEOUT_MS),
    // Voice brings up to 8 seconds that waited for the sentence before, and
    // goes on for as long as they take to begin.
    kept_secs: 20,
};
/// An engine also closes a stream that nobody ever came to read, once it is
/// five minutes old, and to its writer both look the same. Made for its call it
/// is as old as that, so in the first minute only a reader that left closes it.
/// Later there is nothing to take back: they have begun, and what waited went.
const SURELY_ITS_READER: Duration = Duration::from_secs(60);
/// A message of theirs holds the text of one stretch of speech.
const MOST_MESSAGE_BYTES: usize = 1024 * 1024;
/// More than anybody says in a call.
const MOST_TEXT_BYTES: usize = 256 * 1024;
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
    /// final text; aborted, no more of it is sent and nothing is written.
    pub audio: InputStream,
    /// Samples a second: 8000, 16000 (default), 22050, 24000, 44100, 48000.
    #[serde(default)]
    pub sample_rate: Option<u32>,
    /// Gets `{text}` messages: the text so far, each in place of the one
    /// before. Keep it open until the reply: once `audio` ended, a reader that
    /// closes it in the first minute, with sound still to go, ends the call with
    /// `provider/cancelled`. One that is slow, or never opened it, does not.
    pub partials: OutputStream,
    /// Language code; detected when omitted.
    #[serde(default)]
    pub language: Option<String>,
    /// As in `transcribe`, at most 50 of at most 20 characters.
    #[serde(default)]
    pub terms: Vec<String>,
}

/// Their own clients name these limits, their guide wider ones: the narrower
/// ones are safe, as one term too long would end the session.
const TERMS: TermLimits = TermLimits {
    count: 50,
    chars: 20,
    words: 5,
    refused: crate::speech::REFUSED_IN_TERMS,
};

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
    terms: Vec<String>,
}

/// Of the terms in an address; servers take one of 8 KB.
const MOST_TERMS_BYTES: usize = 4096;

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
        let language = crate::speech::language_code(language);
        if let Some(code) = &language
            && !code.chars().all(|c| c.is_ascii_alphabetic())
        {
            return Err(invalid("language is not a language code".into()));
        }
        Ok(Self {
            model: live,
            rate,
            language,
            terms: Vec::new(),
        })
    }

    fn listening_for(mut self, terms: &[String]) -> Self {
        self.terms = fitting(terms, TERMS);
        self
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
            terms,
        } = self;
        let language = language
            .as_ref()
            .map(|code| format!("&language_code={code}"))
            .unwrap_or_default();
        // One field for each, as their own clients send the list. The first ones
        // that fit into the address: a letter of some scripts takes nine there.
        let field = |term: &String| {
            let url = reqwest::Url::parse_with_params("wss://terms", [("keyterms", term)]);
            url.ok().and_then(|url| Some(format!("&{}", url.query()?)))
        };
        let mut room = MOST_TERMS_BYTES;
        let terms: String = terms
            .iter()
            .filter_map(field)
            .take_while(|field| {
                let fits = field.len() <= room;
                room = room.saturating_sub(field.len());
                fits
            })
            .collect();
        format!(
            "{address}/speech-to-text/realtime?model_id={model}&audio_format=pcm_{rate}\
             &commit_strategy=manual{language}{terms}"
        )
    }
}

fn invalid(what: String) -> Error {
    Error::Handler(format!("provider/invalid_input: {what}"))
}

fn cancelled(what: &str) -> Error {
    Error::Handler(format!("provider/cancelled: {what}"))
}

fn is_cancelled(error: &Error) -> bool {
    matches!(error, Error::Handler(e) if e.starts_with("provider/cancelled"))
}

fn late(what: &str) -> Error {
    Error::Handler(format!("provider/upstream_transient: {what}"))
}

/// What they say when a session ends badly, by their list of error events. One
/// that is not in it ends it as well, in their words.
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
        _ if !message.is_empty() => "provider/upstream_status",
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

/// What of the speech is written so far.
struct Written<'a> {
    so_far: &'a watch::Sender<String>,
    settled: Vec<String>,
    /// How many of `settled` are surely the text of the sound up to here, in
    /// bytes. An answer does not say which request it is of: one that comes
    /// while more are owed may have been skipped before it.
    sure: (usize, usize),
    /// Texts asked for that did not come yet: the sound sent when each was.
    owed: VecDeque<usize>,
    /// Bytes of sound sent.
    sent: usize,
}

impl Written<'_> {
    fn hear(&mut self, kind: &str, text: String) -> Result<(), Error> {
        let long = self.settled.iter().map(String::len).sum::<usize>() + text.len();
        if long > MOST_TEXT_BYTES {
            return Err(Error::Handler(
                "provider/bad_response: more text came than anybody said".into(),
            ));
        }
        match kind {
            // Between a request and its answer it may be of either stretch.
            "partial_transcript" if self.owed.is_empty() && !text.is_empty() => {
                self.so_far.send_replace(joined(&self.settled, &text));
            }
            "committed_transcript" => {
                let to = self.owed.pop_front().unwrap_or(self.sure.1);
                if !text.is_empty() {
                    self.settled.push(text);
                    self.so_far.send_replace(joined(&self.settled, ""));
                }
                if self.owed.is_empty() {
                    self.sure = (self.settled.len(), to);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// The rest failed. What is settled was paid for, so it stays with the
    /// caller, who is told how far it goes.
    fn failed(self, error: Error, rate: u32) -> Error {
        let (texts, bytes) = self.sure;
        let text = joined(&self.settled[..texts], "");
        if text.is_empty() || is_cancelled(&error) {
            return error;
        }
        self.so_far.send_replace(text);
        let what = match error {
            Error::Handler(what) => what,
            other => other.to_string(),
        };
        let secs = bytes as f64 / 2.0 / f64::from(rate);
        Error::Handler(format!(
            "{what}; the first {secs:.1} seconds are written, their text is the last of `partials`"
        ))
    }
}

/// The sound as it comes.
struct Heard<S, L> {
    sound: S,
    /// Whether whoever waits for its text left.
    left: L,
    /// What of it did not leave yet.
    waiting: Vec<u8>,
    /// More than this holds the caller back.
    most: usize,
    /// The caller said its last.
    ended: bool,
}

impl<S, L, B, E> Heard<S, L>
where
    S: Stream<Item = Result<B, E>> + Unpin,
    B: AsRef<[u8]>,
{
    fn takes_more(&self) -> bool {
        !self.ended && self.waiting.len() < self.most
    }

    /// One piece more, or the end.
    async fn next(&mut self) -> Result<(), Error> {
        match self.sound.next().await {
            Some(Ok(piece)) => self.waiting.extend_from_slice(piece.as_ref()),
            Some(Err(_)) => return Err(cancelled("the sound was given up")),
            None => {
                self.ended = true;
                self.waiting.truncate(self.waiting.len() / 2 * 2);
            }
        }
        Ok(())
    }

    /// All that is here already: it may end with its being given up.
    fn catch_up(&mut self) -> Result<(), Error> {
        while self.takes_more() {
            match self.next().now_or_never() {
                Some(heard) => heard?,
                None => break,
            }
        }
        Ok(())
    }
}

/// Sends `sound` and gives back its text; `so_far` holds the text meanwhile.
/// `left` says whether whoever waits for it went away.
async fn write_live<S, B, E>(
    resolved: &Resolved,
    ask: &Ask,
    sound: S,
    so_far: &watch::Sender<String>,
    left: impl Fn() -> bool,
    limits: Limits,
) -> Result<TranscribeResponse, Error>
where
    S: Stream<Item = Result<B, E>> + Unpin,
    B: AsRef<[u8]>,
{
    let over = Instant::now() + limits.whole;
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
    let config = WebSocketConfig::default()
        .max_message_size(Some(MOST_MESSAGE_BYTES))
        .max_frame_size(Some(MOST_MESSAGE_BYTES));
    let opening = async {
        let connecting = tokio_tungstenite::connect_async_with_config(request, Some(config), true);
        let (mut socket, _) = connecting.await.map_err(|e| lost(e, key))?;
        // A key that is refused gets no sound.
        while event(socket.next().await, key)?.0 != "session_started" {}
        Ok::<_, Error>(socket)
    };
    let mut opening = std::pin::pin!(tokio::time::timeout(limits.connect, opening));
    let mut heard = Heard {
        sound,
        left,
        waiting: Vec::new(),
        most: ask.bytes(limits.kept_secs * 1_000),
        ended: false,
    };
    // Given up before they begin, the connection is dropped and nothing leaves.
    let mut socket = loop {
        tokio::select! {
            biased;
            more = heard.next(), if heard.takes_more() => more?,
            opened = &mut opening => {
                break opened.map_err(|_| late("no answer in time"))??;
            }
        }
    };
    let mut written = Written {
        so_far,
        settled: Vec::new(),
        sure: (0, 0),
        owed: VecDeque::new(),
        sent: 0,
    };
    let ended = hold(&mut socket, key, ask, heard, &mut written, limits, over).await;
    // However it ended, no connection is left behind. To say goodbye would send
    // a piece that did not leave yet, so one that is given up is just dropped.
    if ended.as_ref().is_err_and(is_cancelled) {
        drop(socket);
    } else {
        let _ = tokio::time::timeout(limits.close, socket.close(None)).await;
    }
    if let Err(error) = ended {
        return Err(written.failed(error, ask.rate));
    }
    Ok(TranscribeResponse {
        model: ask.model.to_string(),
        text: joined(&written.settled, ""),
        segments: Vec::new(),
        language: ask.language.clone(),
        duration_secs: Some(written.sent as f64 / 2.0 / f64::from(ask.rate)),
    })
}

/// The conversation itself, until the last text came.
async fn hold<S, L, B, E>(
    socket: &mut WebSocketStream<MaybeTlsStream<TcpStream>>,
    key: &str,
    ask: &Ask,
    mut heard: Heard<S, L>,
    written: &mut Written<'_>,
    limits: Limits,
    over: Instant,
) -> Result<(), Error>
where
    S: Stream<Item = Result<B, E>> + Unpin,
    L: Fn() -> bool,
    B: AsRef<[u8]>,
{
    let (mut to, mut from) = socket.split();
    let (least, most) = (ask.bytes(100), ask.bytes(1_000));
    // Sound sent since a text was last asked for.
    let mut open = 0;
    // While a piece is leaving, and once the last one left.
    let mut leave_by: Option<Instant> = None;
    let mut answer_by: Option<Instant> = None;
    // They take no more, and say why in what they said last.
    let mut closed = false;
    loop {
        // Before the next piece leaves.
        if leave_by.is_none() {
            heard.catch_up()?;
        }
        // Everything went at a pause, and its text was not asked for yet.
        if heard.ended && heard.waiting.is_empty() && open > 0 {
            heard.waiting.resize(least, 0);
        }
        // A second at most leaves at a time, so that what they say is heard
        // while a long wait is caught up with.
        let ready = match heard.ended {
            false => heard.waiting.len() >= least,
            true => !heard.waiting.is_empty(),
        };
        if ready && leave_by.is_none() {
            // A sound that ended can't be given up any more. Its reader can go.
            if heard.ended && (heard.left)() {
                return Err(cancelled("nobody waits for the text"));
            }
            // A pause is looked for in small pieces: a second hides it.
            let most = match open >= ask.bytes(SETTLE_AT_A_PAUSE_SECS * 1_000) {
                false => most,
                true => least,
            };
            // A last bit waits for what follows, or for the end: with nothing
            // left by then, its text would be asked for with silence.
            let much = match (heard.waiting.len().min(most), heard.ended) {
                (much, false) => much / least * least,
                (much, true) => much,
            };
            let mut piece: Vec<u8> = heard.waiting.drain(..much).collect();
            open += piece.len();
            let last = heard.ended && heard.waiting.is_empty();
            if last && open < ask.bytes(LEAST_MS) {
                let quiet = ask.bytes(LEAST_MS) - open;
                piece.resize(piece.len() + quiet, 0);
            }
            written.sent += piece.len();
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
                written.owed.push_back(written.sent);
                open = 0;
            }
            // The one before has left, so it is taken at once.
            closed |= to.feed(Message::text(message.to_string())).await.is_err();
            leave_by = Some(Instant::now() + limits.send);
        }
        if heard.ended && heard.waiting.is_empty() && leave_by.is_none() {
            if written.owed.is_empty() {
                return Ok(());
            }
            answer_by.get_or_insert_with(|| Instant::now() + limits.answer);
        }
        let next = leave_by.or(answer_by).unwrap_or(over).min(over);
        tokio::select! {
            said = from.next() => {
                let (kind, text) = event(said, key)?;
                written.hear(&kind, text)?;
            }
            left = to.flush(), if leave_by.is_some() && !closed => match left {
                Ok(()) => leave_by = None,
                Err(_) => closed = true,
            },
            more = heard.next(), if heard.takes_more() => more?,
            () = tokio::time::sleep_until(next) => {
                return Err(if next == over {
                    invalid(format!("a call is {} minutes at most", limits.whole.as_secs() / 60))
                } else if leave_by.is_some() {
                    late("the service stopped taking the sound")
                } else {
                    late("the final text did not come in time")
                });
            }
        }
    }
}

fn joined(settled: &[String], open: &str) -> String {
    let texts = settled.iter().map(String::as_str).chain([open]);
    texts
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whoever reads the words.
#[derive(Clone)]
struct Reader {
    partials: OutputStream,
    /// Since when its leaving is heard, and whether it had left by then.
    since: Arc<OnceLock<(Instant, bool)>>,
}

impl Reader {
    /// Opens the stream, so that its leaving is heard. The engine forgets a
    /// stream as its reader leaves, and answers 404 to who comes to write; one
    /// that never came leaves it there. Any other failure says nothing of it.
    async fn open(&self) {
        let gone = match self.partials.write(&[]).await {
            Ok(()) => false,
            Err(Error::StreamClosed(why)) if why.contains("HTTP error: 404") => true,
            Err(_) => return,
        };
        let _ = self.since.set((Instant::now(), gone));
    }

    /// It was there and closed the stream, for good. One that is slow only
    /// makes a write wait, and one that never came leaves the stream open.
    fn left(&self) -> bool {
        let Some((since, gone)) = self.since.get() else {
            return false;
        };
        // An empty write sends nothing, and fails on a closed stream. One that
        // has to wait is behind a text on its way.
        since.elapsed() < SURELY_ITS_READER
            && (*gone || matches!(self.partials.write(&[]).now_or_never(), Some(Err(_))))
    }
}

/// On its own: a reader that is slow never holds the sound back, and gets the
/// latest text.
async fn tell(reader: Reader, mut news: watch::Receiver<String>) {
    reader.open().await;
    let Reader { partials, .. } = reader;
    while news.changed().await.is_ok() {
        let text = news.borrow_and_update().clone();
        if partials.send(&Partial { text: &text }).await.is_err() {
            break;
        }
    }
    let _ = partials.close().await;
}

pub async fn transcribe_live(
    iii: &IIIClient,
    cache: &ScaffoldCache,
    req: TranscribeLiveRequest,
) -> Result<TranscribeResponse, Error> {
    let (so_far, news) = watch::channel(String::new());
    // Before anything can be refused: whoever reads the words gets their end.
    let reader = Reader {
        partials: req.partials,
        since: Arc::default(),
    };
    let telling = tokio::spawn(tell(reader.clone(), news));
    let written = async {
        let ask = Ask::of(
            req.model.as_deref(),
            req.sample_rate,
            req.language.as_deref(),
        )?
        .listening_for(&req.terms);
        let resolved = resolve(iii, cache).await?;
        let left = || reader.left();
        write_live(&resolved, &ask, req.audio, &so_far, left, LIMITS).await
    }
    .await;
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
    use std::cell::Cell;
    use std::sync::Mutex;

    use tokio::net::TcpListener;
    use tokio::sync::Semaphore;
    use tokio_tungstenite::accept_hdr_async;
    use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};

    use super::*;
    use crate::test_bus::Bus;

    const SOON: Limits = Limits {
        connect: Duration::from_millis(300),
        send: Duration::from_millis(300),
        answer: Duration::from_millis(300),
        ..LIMITS
    };

    /// What the service of a test got.
    #[derive(Debug, Default)]
    struct Got {
        /// The connection was asked for; `path` once the handshake is answered.
        called: bool,
        path: String,
        key: String,
        /// Bytes of each piece, and whether its text was asked for.
        pieces: Vec<(usize, bool)>,
        /// All of them, one after the other.
        sound: Vec<u8>,
        /// The connection is gone.
        closed: bool,
    }

    impl Got {
        async fn is_closed(got: &Mutex<Self>) -> bool {
            for _ in 0..200 {
                if got.lock().unwrap().closed {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            false
        }
    }

    /// What it says to a piece: messages, or `None` to close.
    type Says = Box<dyn Fn(usize, bool) -> Option<Vec<Value>> + Send + Sync>;

    /// A server that speaks as their realtime reference says. `refuses`: the
    /// answer to the handshake.
    async fn service(
        refuses: Option<(u16, &'static str)>,
        says: Says,
    ) -> (Resolved, Arc<Mutex<Got>>) {
        service_that_opens(Arc::new(Semaphore::new(2)), refuses, says).await
    }

    /// One that waits for a permit of `steps` to answer the handshake, and for
    /// another to begin.
    async fn service_that_opens(
        steps: Arc<Semaphore>,
        refuses: Option<(u16, &'static str)>,
        says: Says,
    ) -> (Resolved, Arc<Mutex<Got>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let got = Arc::new(Mutex::new(Got::default()));
        let log = got.clone();
        tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            log.lock().unwrap().called = true;
            steps.acquire().await.unwrap().forget();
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
                log.lock().unwrap().closed = true;
                return;
            };
            steps.acquire().await.unwrap().forget();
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
                {
                    let mut got = log.lock().unwrap();
                    got.pieces.push((sound.len(), commit));
                    got.sound.extend_from_slice(&sound);
                }
                match says(sound.len(), commit) {
                    Some(messages) => {
                        for message in messages {
                            let _ = socket.send(Message::text(message.to_string())).await;
                        }
                    }
                    None => return,
                }
            }
            log.lock().unwrap().closed = true;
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

    /// One that takes the connection, says `first`, and reads nothing until it
    /// is told to; then it answers how much was sent before the connection
    /// was gone, and whether with a goodbye, or `None` if it never was.
    async fn stuck(first: &'static str) -> (Resolved, impl AsyncFnOnce() -> Option<(usize, bool)>) {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(8 * 1024).unwrap();
        socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let listener = socket.listen(1).unwrap();
        let api_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let taking = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(socket).await.unwrap();
            if !first.is_empty() {
                let hello = json!({ "message_type": first }).to_string();
                socket.send(Message::text(hello)).await.unwrap();
            }
            socket
        });
        let gone = async move || {
            let mut socket = taking.await.unwrap();
            let (mut sent, mut goodbye) = (0, false);
            let all = async {
                while let Some(Ok(message)) = socket.next().await {
                    goodbye = message.is_close();
                    sent += message.len();
                }
            };
            let gone = tokio::time::timeout(Duration::from_secs(5), all).await;
            gone.is_ok().then_some((sent, goodbye))
        };
        let credential = "test-key".to_string();
        (
            Resolved {
                credential,
                api_url,
            },
            gone,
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

    fn a_microphone_left_on() -> impl Stream<Item = Result<Vec<u8>, String>> {
        futures::stream::unfold((), |()| async {
            tokio::time::sleep(Duration::from_millis(5)).await;
            Some((sound(0.1, 5_000).remove(0), ()))
        })
    }

    async fn write(
        resolved: &Resolved,
        pieces: Vec<Result<Vec<u8>, String>>,
    ) -> (Result<TranscribeResponse, String>, String) {
        write_within(LIMITS, resolved, futures::stream::iter(pieces)).await
    }

    async fn write_within(
        limits: Limits,
        resolved: &Resolved,
        sound: impl Stream<Item = Result<Vec<u8>, String>>,
    ) -> (Result<TranscribeResponse, String>, String) {
        write_for(|| false, limits, resolved, sound).await
    }

    /// `left`: whether its reader did.
    async fn write_for(
        left: impl Fn() -> bool,
        limits: Limits,
        resolved: &Resolved,
        sound: impl Stream<Item = Result<Vec<u8>, String>>,
    ) -> (Result<TranscribeResponse, String>, String) {
        let ask = Ask::of(None, None, Some("pt-BR")).unwrap();
        let (so_far, last) = watch::channel(String::new());
        let sound = std::pin::pin!(sound);
        let writing = write_live(resolved, &ask, sound, &so_far, left, limits);
        let written = tokio::time::timeout(Duration::from_secs(20), writing).await;
        let written = written.expect("a call ends by itself");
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
        let (resolved, log) = service(None, says).await;
        let (written, shown) = write(&resolved, sound(2.0, 5_000)).await;
        let written = written.unwrap();
        assert_eq!(written.text, "O pedido saiu às oito.");
        assert_eq!(written.model, "scribe_v3_live");
        assert_eq!(shown, "O pedido saiu às oito.");
        assert!(Got::is_closed(&log).await, "nothing stays open");
        let got = log.lock().unwrap();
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
    async fn a_service_that_never_begins_gets_no_sound() {
        let (resolved, gone) = stuck("").await;
        let pieces = futures::stream::iter(sound(1.0, 5_000));
        let (written, _) = write_within(SOON, &resolved, pieces).await;
        assert!(written.unwrap_err().contains("no answer in time"));
        assert_eq!(gone().await, Some((0, false)));
    }

    #[tokio::test]
    async fn a_service_that_stops_taking_the_sound_ends_the_call() {
        let (resolved, gone) = stuck("session_started").await;
        // Far more than what the system holds for it.
        let pieces = futures::stream::iter(sound(900.0, 5_000));
        let (written, _) = write_within(SOON, &resolved, pieces).await;
        let error = written.unwrap_err();
        assert!(error.contains("provider/upstream_transient"), "{error}");
        assert!(error.contains("stopped taking the sound"), "{error}");
        assert!(gone().await.unwrap().0 > 0, "the connection is gone");
    }

    #[tokio::test]
    async fn sound_given_up_is_noticed_while_a_piece_does_not_leave() {
        let (resolved, gone) = stuck("session_started").await;
        let given_up = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            Err("gone".to_string())
        };
        let pieces = futures::stream::iter(sound(900.0, 5_000));
        let pieces = pieces.chain(futures::stream::once(given_up));
        let patient = Limits {
            kept_secs: 1_000,
            send: Duration::from_secs(60),
            ..LIMITS
        };
        // It reads again as soon as that happens.
        let reads = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            gone().await
        };
        let ((written, _), gone) = tokio::join!(write_within(patient, &resolved, pieces), reads);
        let error = written.unwrap_err();
        assert!(error.contains("provider/cancelled"), "{error}");
        let (sent, goodbye) = gone.expect("the connection is gone");
        assert!(sent > 0 && !goodbye, "the piece in between stays here");
    }

    #[tokio::test]
    async fn a_final_text_that_never_comes_is_not_waited_for() {
        let (resolved, got) = service(None, Box::new(|_, _| Some(vec![]))).await;
        let pieces = futures::stream::iter(sound(1.0, 5_000));
        let (written, _) = write_within(SOON, &resolved, pieces).await;
        assert!(written.unwrap_err().contains("did not come in time"));
        assert!(Got::is_closed(&got).await);
    }

    #[tokio::test]
    async fn sound_nobody_waits_for_is_not_sent_for_ever() {
        let (resolved, got) = service(None, Box::new(|_, _| Some(vec![]))).await;
        let pieces = a_microphone_left_on();
        let short = Limits {
            whole: Duration::from_millis(500),
            ..LIMITS
        };
        let (written, _) = write_within(short, &resolved, pieces).await;
        let error = written.unwrap_err();
        assert!(error.contains("minutes at most"), "{error}");
        assert!(Got::is_closed(&got).await);
    }

    #[tokio::test]
    async fn text_that_was_paid_for_outlives_a_late_failure() {
        let count = Mutex::new(0);
        let says: Says = Box::new(move |_, commit| {
            let mut count = count.lock().unwrap();
            *count += usize::from(commit);
            Some(match (*count, commit) {
                (1, true) => vec![committed("The first part.")],
                (1, false) => vec![partial("and the sec")],
                (2, true) => vec![json!({ "message_type": "commit_throttled", "error": "slower" })],
                _ => vec![],
            })
        });
        let (resolved, _) = service(None, says).await;
        let mut pieces = sound(21.0, 5_000);
        pieces.extend(sound(1.0, 0));
        // Said slowly enough for the words of the second part to be shown.
        let rest = a_microphone_left_on().take(50);
        let pieces = futures::stream::iter(pieces).chain(rest);
        let (written, shown) = write_within(LIMITS, &resolved, pieces).await;
        let error = written.unwrap_err();
        assert!(error.contains("provider/rate_limited"), "{error}");
        // The rest is to be written again from there; nothing of it is shown.
        let secs = error.split("the first ").nth(1).expect("it says how far");
        let secs: f64 = secs.split(' ').next().unwrap().parse().unwrap();
        assert!((20.0..=22.0).contains(&secs), "{error}");
        assert_eq!(shown, "The first part.");
    }

    /// Which stretch an answer is of is not said, so what may have a hole
    /// before it is not given as the text of the beginning.
    #[tokio::test]
    async fn a_stretch_without_an_answer_is_not_counted_as_written() {
        for (skipped, kept) in [(1, ""), (2, "Part 1.")] {
            let count = Mutex::new(0);
            let says: Says = Box::new(move |_, commit| {
                let mut count = count.lock().unwrap();
                *count += usize::from(commit);
                Some(match commit && *count != skipped {
                    true => vec![committed(&format!("Part {count}."))],
                    false => vec![],
                })
            });
            let (resolved, _) = service(None, says).await;
            let stretch = |_| {
                let mut stretch = sound(21.0, 5_000);
                stretch.extend(sound(0.2, 0));
                futures::stream::iter(stretch)
            };
            // Said, not poured: an answer comes before the next stretch ends.
            let pieces = futures::stream::iter(0..4).then(|n| async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                stretch(n)
            });
            let pieces = std::pin::pin!(pieces.flatten());
            let limits = Limits {
                answer: SOON.answer,
                ..LIMITS
            };
            let (written, shown) = write_within(limits, &resolved, pieces).await;
            let error = written.unwrap_err();
            assert!(error.contains("did not come in time"), "{error}");
            let told = error.split("the first ").nth(1);
            let told = told.and_then(|rest| rest.split('.').next());
            assert_eq!(told, (!kept.is_empty()).then_some("21"), "{error}");
            assert!(kept.is_empty() || shown == kept, "{shown}");
        }
    }

    /// Two answers that come late, one after the other, have no hole.
    #[tokio::test]
    async fn late_answers_count_once_they_all_came() {
        let (so_far, _news) = watch::channel(String::new());
        let mut written = Written {
            so_far: &so_far,
            settled: Vec::new(),
            sure: (0, 0),
            owed: VecDeque::from([32_000, 64_000]),
            sent: 64_000,
        };
        let part = |n| format!("Part {n}.");
        written.hear("committed_transcript", part(1)).unwrap();
        assert_eq!(written.sure, (0, 0));
        written.hear("committed_transcript", part(2)).unwrap();
        assert_eq!(written.sure, (2, 64_000));
        let error = written.failed(late("gone"), 16_000).to_string();
        assert!(error.contains("the first 2.0 seconds"), "{error}");
        assert_eq!(*so_far.borrow(), "Part 1. Part 2.");
    }

    /// Somebody who talks for longer than an answer may take.
    #[tokio::test]
    async fn the_wait_for_the_last_text_begins_when_the_sound_ends() {
        let says: Says = Box::new(|_, commit| {
            Some(match commit {
                true => vec![committed("O pedido saiu.")],
                false => vec![],
            })
        });
        let (resolved, _) = service(None, says).await;
        let slowly = a_microphone_left_on().take(200);
        let begun = Instant::now();
        let (written, _) = write_within(SOON, &resolved, slowly).await;
        assert_eq!(written.unwrap().text, "O pedido saiu.");
        assert!(begun.elapsed() > 2 * SOON.answer);
    }

    #[tokio::test]
    async fn a_service_that_never_stops_talking_is_left() {
        let says: Says = Box::new(|_, _| Some(vec![committed(&"word ".repeat(200)); 400]));
        let (resolved, got) = service(None, says).await;
        let (written, _) = write_within(LIMITS, &resolved, a_microphone_left_on()).await;
        let error = written.unwrap_err();
        assert!(error.contains("provider/bad_response"), "{error}");
        assert!(Got::is_closed(&got).await);
    }

    /// The function as the router calls it.
    async fn call(
        bus: &Bus,
        iii: &IIIClient,
        cache: &ScaffoldCache,
        language: &str,
    ) -> Result<TranscribeResponse, String> {
        let end = |id: &str, direction: &str| json!({ "channel_id": id, "access_key": "k", "direction": direction });
        let req: TranscribeLiveRequest = serde_json::from_value(json!({
            "audio": end("sound", "read"),
            "partials": end("words", "write"),
            "language": language,
            "terms": ["Acme web"],
        }))
        .unwrap();
        req.audio.bind(iii);
        req.partials.bind(iii);
        let written = transcribe_live(iii, cache, req).await;
        let ended = tokio::time::timeout(Duration::from_secs(5), bus.words_ended.notified()).await;
        assert!(ended.is_ok(), "whoever reads the words gets their end");
        written.map_err(|e| e.to_string())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_words_reach_their_reader_and_end_whatever_happens() {
        let says: Says = Box::new(|_, commit| {
            Some(match commit {
                false => vec![partial("O pedido")],
                true => vec![committed("O pedido saiu.")],
            })
        });
        let (resolved, log) = service(None, says).await;
        let sound: Vec<u8> = sound(2.0, 5_000)
            .into_iter()
            .flat_map(Result::unwrap)
            .collect();
        let (bus, iii) = Bus::start(&resolved.api_url, sound).await;
        let cache = ScaffoldCache::new();
        let written = call(&bus, &iii, &cache, "pt").await.unwrap();
        assert_eq!(written.text, "O pedido saiu.");
        let path = log.lock().unwrap().path.clone();
        assert!(path.ends_with("&keyterms=Acme+web"), "{path}");
        let words = std::mem::take(&mut *bus.words.lock().unwrap());
        assert_eq!(words.last(), Some(&json!({ "text": "O pedido saiu." })));

        // Refused before anything is sent.
        let error = call(&bus, &iii, &cache, "p&t").await.unwrap_err();
        assert!(error.contains("language"), "{error}");

        // A key that is refused is read again the next time. The token stays:
        // it is this process's own, and nothing works while the state is down.
        let refuses = || Some((401, r#"{"detail":{"status":"invalid_api_key"}}"#));
        let (refused, _) = service(refuses(), Box::new(|_, _| None)).await;
        *bus.api_url.lock().unwrap() = refused.api_url;
        cache.forget_resolved();
        let error = call(&bus, &iii, &cache, "pt").await.unwrap_err();
        assert!(error.contains("provider/auth_expired"), "{error}");
        *bus.key.lock().unwrap() = None;
        let error = call(&bus, &iii, &cache, "pt").await.unwrap_err();
        assert!(error.contains("provider/not_configured"), "{error}");
        assert_eq!(bus.asked("router::provider::resolve"), 3);
        assert_eq!(bus.asked("state::get"), 1);
        assert!(bus.words.lock().unwrap().is_empty());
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
        let mut pieces = sound(22.3, 5_000);
        // Between two whole seconds, and the sound comes by the second.
        pieces.extend(sound(0.2, 0));
        pieces.extend(sound(31.0, 5_000));
        let whole: Vec<u8> = pieces.into_iter().flat_map(Result::unwrap).collect();
        let pieces = whole.chunks(32_000).map(|second| Ok(second.to_vec()));
        let pieces = pieces.collect();
        let (written, _) = write(&resolved, pieces).await;
        assert_eq!(written.unwrap().text, "Part 1. Part 2. Part 3.");
        let (mut open, mut first) = (0, None);
        for (bytes, commit) in &got.lock().unwrap().pieces {
            open += bytes;
            if *commit {
                first.get_or_insert(open as f32 / 32_000.0);
            }
            // Never as long as they would settle it by themselves.
            assert!(open <= 31 * 32_000, "{open}");
            open = if *commit { 0 } else { open };
        }
        assert_eq!(open, 0, "the end was asked for");
        let first = first.unwrap();
        assert!((22.3..=22.6).contains(&first), "at the pause: {first}");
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

    /// Takes 400 ms to begin, and writes at the end.
    async fn slow_service() -> (Resolved, Arc<Mutex<Got>>) {
        let says: Says = Box::new(|_, commit| {
            Some(match commit {
                true => vec![committed("O pedido saiu.")],
                false => vec![],
            })
        });
        let steps = Arc::new(Semaphore::new(0));
        let opens = steps.clone();
        tokio::spawn(async move {
            for _ in 0..2 {
                tokio::time::sleep(Duration::from_millis(200)).await;
                opens.add_permits(1);
            }
        });
        service_that_opens(steps, None, says).await
    }

    #[tokio::test]
    async fn sound_given_up_while_they_open_never_leaves() {
        // Before they answer the handshake, and between it and their beginning.
        for answered in [false, true] {
            let steps = Arc::new(Semaphore::new(usize::from(answered)));
            let says: Says = Box::new(|_, _| None);
            let (resolved, got) = service_that_opens(steps.clone(), None, says).await;
            let log = got.clone();
            let given_up = async move {
                let there = || {
                    let got = log.lock().unwrap();
                    got.called && (!answered || !got.path.is_empty())
                };
                while !there() {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                Err("gone".to_string())
            };
            let pieces = futures::stream::iter(sound(3.0, 5_000));
            let pieces = pieces.chain(futures::stream::once(given_up));
            // They do not begin until it is over.
            let (written, shown) = write_within(LIMITS, &resolved, pieces).await;
            steps.add_permits(2);
            let error = written.unwrap_err();
            assert!(error.contains("provider/cancelled"), "{answered}: {error}");
            assert_eq!(shown, "");
            assert!(Got::is_closed(&got).await, "{answered}");
            assert_eq!(got.lock().unwrap().pieces, [], "{answered}");
        }
        // Before anything: they are not even called.
        let (resolved, got) = slow_service().await;
        let mut pieces = sound(3.0, 5_000);
        pieces.push(Err("gone".into()));
        let (written, _) = write(&resolved, pieces).await;
        assert!(written.unwrap_err().contains("provider/cancelled"));
        tokio::time::sleep(Duration::from_millis(500)).await;
        let got = got.lock().unwrap();
        assert!(got.path.is_empty() && got.pieces.is_empty());
    }

    /// Just after they began: what came with the giving up stays here.
    #[tokio::test]
    async fn sound_given_up_between_two_pieces_ends_with_the_first() {
        let (resolved, got) = slow_service().await;
        let log = got.clone();
        let first_left = async move {
            while log.lock().unwrap().pieces.is_empty() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            let mut rest = sound(0.3, 5_000);
            rest.push(Err("gone".into()));
            futures::stream::iter(rest)
        };
        let pieces = futures::stream::iter(sound(0.3, 5_000));
        let pieces = pieces.chain(futures::stream::once(first_left).flatten());
        let (written, _) = write_within(LIMITS, &resolved, pieces).await;
        assert!(written.unwrap_err().contains("provider/cancelled"));
        assert!(Got::is_closed(&got).await);
        assert_eq!(got.lock().unwrap().pieces, [(9_600, false)]);
    }

    /// A sentence that ended can't be given up by its sound any more.
    #[tokio::test]
    async fn a_sentence_that_ended_stays_here_once_its_reader_left() {
        for secs in [0.3, 3.0] {
            let (resolved, got) = slow_service().await;
            let pieces = futures::stream::iter(sound(secs, 5_000));
            let (written, _) = write_for(|| true, LIMITS, &resolved, pieces).await;
            assert!(written.unwrap_err().contains("provider/cancelled"));
            assert!(Got::is_closed(&got).await);
            assert_eq!(got.lock().unwrap().pieces, []);
        }
        // Between two pieces.
        let (resolved, got) = slow_service().await;
        let asked = Cell::new(0);
        let left = || asked.replace(asked.get() + 1) > 0;
        let pieces = futures::stream::iter(sound(3.0, 5_000));
        let (written, _) = write_for(left, LIMITS, &resolved, pieces).await;
        assert!(written.unwrap_err().contains("provider/cancelled"));
        assert!(Got::is_closed(&got).await);
        assert_eq!(got.lock().unwrap().pieces, [(32_000, false)]);
    }

    /// Its own sound says when it is given up, until it ends.
    #[tokio::test]
    async fn a_reader_that_left_does_not_stop_a_sentence_that_goes_on() {
        let (resolved, got) = slow_service().await;
        let short = Limits {
            whole: Duration::from_secs(1),
            ..LIMITS
        };
        let pieces = a_microphone_left_on();
        let (written, _) = write_for(|| true, short, &resolved, pieces).await;
        let error = written.unwrap_err();
        assert!(error.contains("minutes at most"), "{error}");
        assert!(!got.lock().unwrap().pieces.is_empty());
    }

    #[tokio::test]
    async fn what_is_said_while_they_open_goes_whole_and_in_order() {
        // No two samples near each other are the same.
        let said: Vec<u8> = (0..40_123_u32)
            .flat_map(|n| ((n % 30_011) as i16 + 1).to_le_bytes())
            .collect();
        // All of it before they begin; some of it after; only its end after.
        for (pause, end) in [(0, 0), (20, 0), (0, 600)] {
            let (resolved, got) = slow_service().await;
            let pieces: Vec<Vec<u8>> = said.chunks(1_777).map(<[u8]>::to_vec).collect();
            let pieces = futures::stream::iter(pieces).then(|piece| async move {
                tokio::time::sleep(Duration::from_millis(pause)).await;
                Ok(piece)
            });
            let ends = async move {
                tokio::time::sleep(Duration::from_millis(end)).await;
                futures::stream::empty()
            };
            let pieces = pieces.chain(futures::stream::once(ends).flatten());
            let (written, shown) = write_within(LIMITS, &resolved, pieces).await;
            assert_eq!(written.unwrap().text, "O pedido saiu.");
            assert_eq!(shown, "O pedido saiu.");
            let got = got.lock().unwrap();
            assert!(
                got.sound == said,
                "every byte once, in order: {pause} {end}"
            );
            let asked: Vec<bool> = got.pieces.iter().map(|(_, commit)| *commit).collect();
            assert_eq!(asked.iter().filter(|commit| **commit).count(), 1);
            assert!(asked.last().unwrap());
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_a_reader_that_left_takes_back_a_sentence_that_ended() {
        let whole: Vec<u8> = sound(0.6, 5_000)
            .into_iter()
            .flat_map(Result::unwrap)
            .collect();
        for reader in ["reads", "never came", "leaves", "had left"] {
            let steps = Arc::new(Semaphore::new(0));
            let says: Says = Box::new(|_, _| Some(vec![committed("O pedido saiu.")]));
            let (resolved, got) = service_that_opens(steps.clone(), None, says).await;
            let (bus, iii) = Bus::start(&resolved.api_url, whole.clone()).await;
            let cache = ScaffoldCache::new();
            if reader == "had left" {
                *bus.refuses_words.lock().unwrap() = Some("404 Not Found");
            }
            // The sentence ends, its reader leaves, and only then they open.
            let opening = async {
                let nobody = match reader {
                    "never came" => Some(bus.reads.lock().await),
                    _ => None,
                };
                let long = Duration::from_secs(5);
                let read = tokio::time::timeout(long, bus.sound_ended.notified()).await;
                assert!(read.is_ok(), "the sound is heard while they open");
                if reader == "leaves" {
                    bus.reader_leaves.notify_one();
                }
                if ["leaves", "had left"].contains(&reader) {
                    bus.words_ended.notified().await;
                    // `call` waits for it too.
                    bus.words_ended.notify_one();
                }
                steps.add_permits(2);
                // Nobody takes a word before all of the sound went.
                while nobody.is_some() && got.lock().unwrap().sound.len() < whole.len() {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            };
            let calling = call(&bus, &iii, &cache, "pt");
            let both = async { tokio::join!(calling, opening) };
            let ended = tokio::time::timeout(Duration::from_secs(20), both).await;
            let (written, ()) = ended.expect(reader);
            assert!(Got::is_closed(&got).await, "{reader}");
            let sound = got.lock().unwrap().sound.len();
            if ["leaves", "had left"].contains(&reader) {
                let error = written.unwrap_err();
                assert!(error.contains("provider/cancelled"), "{reader}: {error}");
                assert_eq!(sound, 0, "{reader}");
            } else {
                assert_eq!(written.unwrap().text, "O pedido saiu.", "{reader}");
                assert_eq!(sound, whole.len(), "{reader}");
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_reader_left_only_when_it_is_surely_so() {
        let (bus, iii) = Bus::start("http://127.0.0.1:1", Vec::new()).await;
        let words = json!({ "channel_id": "words", "access_key": "k", "direction": "write" });
        let partials: OutputStream = serde_json::from_value(words).unwrap();
        partials.bind(&iii);
        let reader = Reader {
            partials: partials.clone(),
            since: Arc::default(),
        };
        assert!(!reader.left(), "nothing is known yet");
        reader.open().await;
        assert!(!reader.left());
        // Slow: more than the way there holds waits for it, and then goes.
        let slow = bus.reads.lock().await;
        let much = partials.clone();
        let much = tokio::spawn(async move { much.write(&vec![0; 64 << 20]).await });
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            assert!(!reader.left(), "it is slow");
        }
        assert!(!much.is_finished(), "the write waits for its reader");
        drop(slow);
        much.await.unwrap().unwrap();
        assert!(!reader.left());
        bus.reader_leaves.notify_one();
        for _ in 0..200 {
            if reader.left() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(reader.left());
        // The engine may have closed it by itself.
        let long_ago = Instant::now() - SURELY_ITS_READER;
        for gone in [false, true] {
            let since = Arc::new(OnceLock::from((long_ago, gone)));
            let partials = partials.clone();
            assert!(!Reader { partials, since }.left());
        }
        // It cannot be opened: only a stream that is not there had a reader.
        for (status, left) in [("404 Not Found", true), ("503 Service Unavailable", false)] {
            *bus.refuses_words.lock().unwrap() = Some(status);
            let words = json!({ "channel_id": "words", "access_key": "k", "direction": "write" });
            let partials: OutputStream = serde_json::from_value(words).unwrap();
            partials.bind(&iii);
            let since = Arc::default();
            let reader = Reader { partials, since };
            reader.open().await;
            assert_eq!(reader.left(), left, "{status}");
        }
        assert!(bus.words.lock().unwrap().is_empty(), "it wrote nothing");
    }

    #[tokio::test]
    async fn a_failure_midway_has_its_code_and_never_the_key() {
        for (kind, code) in [
            ("auth_error", "provider/auth_expired"),
            ("quota_exceeded", "provider/quota_exceeded"),
            ("rate_limited", "provider/rate_limited"),
            ("resource_exhausted", "provider/upstream_transient"),
            ("input_error", "provider/invalid_input"),
            ("one_they_add_later", "provider/upstream_status"),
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

    #[test]
    fn a_session_listens_for_the_terms_that_fit() {
        let ask = |terms: &[&str]| {
            let terms: Vec<String> = terms.iter().map(|term| term.to_string()).collect();
            let ask = Ask::of(None, None, None).unwrap().listening_for(&terms);
            ask.url("https://api.elevenlabs.io/v1")
        };
        let plain = ask(&[]);
        assert!(plain.ends_with("&commit_strategy=manual"), "{plain}");
        assert_eq!(ask(&["a term longer than theirs", "<b>"]), plain);
        assert_eq!(
            ask(&["Acme web", "a&b=c"]),
            format!("{plain}&keyterms=Acme+web&keyterms=a%26b%3Dc")
        );
        let many: Vec<String> = (0..50)
            .map(|i| format!("東京都港区虎ノ門一丁目{i}"))
            .collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let long = ask(&many);
        assert!(long.contains("&keyterms="), "{long}");
        assert!(
            long.len() <= plain.len() + MOST_TERMS_BYTES,
            "{}",
            long.len()
        );
    }
}
