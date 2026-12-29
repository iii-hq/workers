//! One relay's port on this computer: who may come in, and with which of the
//! two requests a fetch is made of.

use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hmac::{Hmac, Mac};
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Body as _, Bytes, Incoming};
use hyper::header::{
    CACHE_CONTROL, CONTENT_ENCODING, CONTENT_TYPE, HOST, HeaderMap, HeaderName, HeaderValue, ORIGIN,
};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinSet;
use tokio::time::Instant;
use tracing::Instrument;

use super::login::Login;
use super::sieve::{Broken, Sieve};
use super::upstream::{Ask, Upstream};

/// The header with the secret, and the paths. The `ide` worker has the same:
/// `tests/fixtures/relay.json` is read by the tests of both.
pub(super) const SECRET: HeaderName = HeaderName::from_static("x-iii-relay");
pub(super) const REFS: &str = "/repository/info/refs?service=git-upload-pack";
pub(super) const PACK: &str = "/repository/git-upload-pack";
pub(super) const PROOF: &str = "/proof/";

/// Git uses one connection at a time, and `ide` one before that.
const CONNECTIONS: usize = 4;
const HEAD: usize = 16 * 1024;
const HEADERS: usize = 32;
const HEAD_TAKES: Duration = Duration::from_secs(10);
/// Git names every branch and tag it wants, fifty bytes each.
const BODY: usize = 32 * 1024 * 1024;

type Answer = Response<UnsyncBoxBody<Bytes, Broken>>;

pub(super) struct Door {
    /// `127.0.0.1:<port>`, as `Host` has to say it.
    pub host: String,
    /// Of the secret, which this worker never gets to know.
    pub hash: [u8; 32],
    pub full_name: String,
    pub login: Login,
    pub upstream: Arc<Upstream>,
    pub silence: Duration,
    pub last: Mutex<Instant>,
    /// Somebody without the secret came. Said once: they could come for ever.
    pub turned_away: AtomicBool,
}

impl Door {
    /// Something of the fetch moved. What strangers send does not count.
    pub fn heard(&self) {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }

    fn turn_away(&self) -> Answer {
        if !self.turned_away.swap(true, Ordering::Relaxed) {
            tracing::warn!("somebody who may not use this relay was turned away");
        }
        says(StatusCode::FORBIDDEN, "This is not for you.")
    }

    fn quiet_at(&self) -> Instant {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) + self.silence
    }
}

/// Until `stop` says so or its other end is gone, or nothing was heard for
/// too long. Then every connection has ended.
pub(super) async fn serve(listener: TcpListener, door: Arc<Door>, mut stop: oneshot::Receiver<()>) {
    tracing::info!("a relay is open: Git may fetch one repository with this worker's login");
    let mut open = JoinSet::new();
    let why = loop {
        let quiet_at = door.quiet_at();
        tokio::select! {
            biased;
            _ = &mut stop => break "it was closed",
            () = tokio::time::sleep_until(quiet_at) => {
                if door.quiet_at() <= Instant::now() {
                    break "nothing was heard of it for too long";
                }
            }
            Some(_) = open.join_next() => {}
            came = listener.accept(), if open.len() < CONNECTIONS => match came {
                Ok((stream, _)) => {
                    open.spawn(connection(stream, door.clone()).in_current_span());
                }
                // No file handle is free, say: not again at once.
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            },
        }
    };
    drop(listener);
    open.shutdown().await;
    tracing::info!(why, "a relay has ended");
}

async fn connection(stream: TcpStream, door: Arc<Door>) {
    let service = service_fn(move |request| {
        let door = door.clone();
        async move { Ok::<_, Infallible>(answer(door, request).await) }
    });
    // How it ended is nobody's to know: Git says what it missed.
    let _ = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEAD_TAKES)
        .max_buf_size(HEAD)
        .max_headers(HEADERS)
        .keep_alive(false)
        .serve_connection(TokioIo::new(stream), service)
        .await;
}

async fn answer(door: Arc<Door>, request: Request<Incoming>) -> Answer {
    let headers = request.headers();
    // A web page can reach this port too, by another name of this computer
    // as well.
    if one(headers, HOST) != Some(door.host.as_bytes()) || headers.contains_key(ORIGIN) {
        return door.turn_away();
    }
    let target = request.uri().to_string();
    if request.method() == Method::GET
        && let Some(number) = target.strip_prefix(PROOF)
    {
        return match is_hex(number) {
            true => says(StatusCode::OK, &proof(&door.hash, &door.host, number)),
            false => says(StatusCode::BAD_REQUEST, "That is no number."),
        };
    }
    let secret = one(headers, SECRET).unwrap_or_default();
    let given: [u8; 32] = Sha256::digest(secret).into();
    if !bool::from(given[..].ct_eq(&door.hash[..])) {
        return door.turn_away();
    }
    match (request.method(), &*target) {
        (&Method::GET, REFS) | (&Method::POST, PACK) => {}
        _ => {
            return says(
                StatusCode::NOT_FOUND,
                "Only one repository can be fetched here.",
            );
        }
    }
    door.heard();
    let version = match headers.get("git-protocol") {
        None => None,
        Some(_) => match one(headers, HeaderName::from_static("git-protocol")) {
            Some(b"version=1") => Some("version=1"),
            Some(b"version=2") => Some("version=2"),
            _ => {
                return says(
                    StatusCode::BAD_REQUEST,
                    "Not this version of Git's protocol.",
                );
            }
        },
    };
    let ask = match ask(&door, request) {
        Ok(ask) => ask,
        Err((status, words)) => return says(status, words),
    };
    let kind = ask.kind();
    let what = ask.what();
    let sent = door
        .upstream
        .send(&door.login, &door.full_name, version, ask);
    let Some(came) = sent.await else {
        tracing::warn!(what, "GitHub could not be reached");
        return says(StatusCode::BAD_GATEWAY, "GitHub could not be reached.");
    };
    door.heard();
    tracing::info!(what, status = came.status().as_u16(), "GitHub answered");
    pass_on(door, came, kind)
}

/// Its path is one of the two by now.
fn ask(door: &Arc<Door>, request: Request<Incoming>) -> Result<Ask, (StatusCode, &'static str)> {
    let bad = |what| Err((StatusCode::BAD_REQUEST, what));
    let headers = request.headers();
    if request.method() == Method::GET {
        return match request.body().is_end_stream() {
            true => Ok(Ask::Refs),
            false => bad("This request has no body."),
        };
    }
    if one(headers, CONTENT_TYPE) != Some(b"application/x-git-upload-pack-request") {
        return bad("That is not what Git sends.");
    }
    let gzip = headers.contains_key(CONTENT_ENCODING);
    if gzip && one(headers, CONTENT_ENCODING) != Some(b"gzip") {
        return bad("That is not how Git packs it.");
    }
    if request.body().size_hint().lower() > BODY as u64 {
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "That is too much."));
    }
    let length = request.body().size_hint().exact();
    let door = door.clone();
    let body = Limited::new(request.into_body(), BODY).map_frame(move |frame| {
        door.heard();
        frame
    });
    let body = reqwest::Body::wrap(body);
    Ok(Ask::Pack { body, length, gzip })
}

/// Of GitHub's answer only a good one goes on, with nothing but its body and
/// its kind. Git would ask the person's own helpers after a 401.
fn pass_on(door: Arc<Door>, came: reqwest::Response, kind: &'static str) -> Answer {
    let odd = || {
        says(
            StatusCode::BAD_GATEWAY,
            "GitHub did not answer as it should.",
        )
    };
    let headers = came.headers();
    let ours = |part: &[u8]| door.login.is_in(part);
    if (headers.iter()).any(|(name, value)| ours(name.as_ref()) || ours(value.as_bytes())) {
        tracing::error!("GitHub's answer had this worker's login in it, and was not passed on");
        return odd();
    }
    match came.status() {
        StatusCode::OK => {}
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            return says(
                StatusCode::FORBIDDEN,
                "GitHub does not let this account read the repository.",
            );
        }
        StatusCode::NOT_FOUND | StatusCode::GONE => {
            return says(
                StatusCode::NOT_FOUND,
                "GitHub has no such repository, or not for this account.",
            );
        }
        StatusCode::TOO_MANY_REQUESTS => {
            return says(StatusCode::TOO_MANY_REQUESTS, "GitHub asks to wait.");
        }
        // Another place, too: that is not followed, and not told.
        _ => return odd(),
    }
    let packed = headers.contains_key(CONTENT_ENCODING);
    if one(headers, CONTENT_TYPE) != Some(kind.as_bytes()) || packed {
        return odd();
    }
    let body = hyper::Response::<reqwest::Body>::from(came).into_body();
    with_kind(StatusCode::OK, kind, Sieve::new(body, door).boxed_unsync())
}

/// The value of a header that is there once.
fn one(headers: &HeaderMap, name: HeaderName) -> Option<&[u8]> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?;
    values.next().is_none().then(|| value.as_bytes())
}

fn is_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// That this relay is the one that was opened for this secret, and at this
/// very address: nobody has to send the secret to find out.
pub(super) fn proof(hash: &[u8; 32], host: &str, number: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(hash).expect("any length is a key");
    mac.update(format!("iii relay\n{host}\n{number}").as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

fn says(status: StatusCode, words: &str) -> Answer {
    let words = Full::new(Bytes::copy_from_slice(words.as_bytes()));
    let words = words.map_err(|never: Infallible| match never {});
    with_kind(status, "text/plain", words.boxed_unsync())
}

fn with_kind(status: StatusCode, kind: &'static str, body: UnsyncBoxBody<Bytes, Broken>) -> Answer {
    let mut answer = Response::new(body);
    *answer.status_mut() = status;
    let headers = answer.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(kind));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    answer
}
