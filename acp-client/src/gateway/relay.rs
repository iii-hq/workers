//! The way from an agent to the person's gateway. The agent asks a port of
//! this computer with a word made for its one process, and only here the
//! request gets the key. So no agent has it. The word is good for nothing
//! else, and ends when the worker lets go of the process.

mod limit;

use std::collections::HashMap;
use std::convert::Infallible;
use std::future::poll_fn;
use std::pin::Pin;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use hyper::body::{Body as _, Incoming};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Method, Request, Response, StatusCode, Version};
use hyper_util::rt::{TokioIo, TokioTimer};
use reqwest::Body;
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinHandle;

use super::Gateway;

/// As many connections at once.
const MOST: usize = 256;
/// What is read of a request that is refused, and for how long at most.
const READ_OUT: usize = 64 * 1024 * 1024;
const READ_FOR: Duration = Duration::from_secs(10);

/// The ways of asking a model; nothing else of the gateway is reached.
const ASKS: [&str; 4] = [
    "/v1/chat/completions",
    "/v1/responses",
    "/v1/messages",
    "/v1/messages/count_tokens",
];

/// Where an agent puts its word, and the gateway looks for the key.
const GOOGLE: HeaderName = HeaderName::from_static("x-goog-api-key");
static SIGNED: [HeaderName; 3] = [
    header::AUTHORIZATION,
    HeaderName::from_static("x-api-key"),
    GOOGLE,
];

/// What belongs to one connection, or to whoever keeps cookies.
static STAYS: [HeaderName; 13] = [
    header::CONNECTION,
    header::CONTENT_LENGTH,
    header::COOKIE,
    header::EXPECT,
    header::HOST,
    HeaderName::from_static("keep-alive"),
    header::PROXY_AUTHENTICATE,
    header::PROXY_AUTHORIZATION,
    header::SET_COOKIE,
    header::TE,
    header::TRAILER,
    header::TRANSFER_ENCODING,
    header::UPGRADE,
];

/// The gateway as it is set now, with its key.
struct Way {
    gateway: Gateway,
    key: String,
}

/// A word lasts one process. After a long 429 no retry under that word
/// reaches the gateway, including while the process is stopping.
type Limit = watch::Sender<Option<String>>;

#[derive(Clone)]
struct Route {
    limit: Limit,
    gemini: Option<Arc<str>>,
}

impl Route {
    fn accepts(&self, signed: &HeaderName, path: &str) -> bool {
        let Some(model) = &self.gemini else {
            return *signed != GOOGLE && ASKS.contains(&path);
        };
        let Some((name, action)) = path
            .strip_prefix("/v1beta/models/")
            .and_then(|p| p.rsplit_once(':'))
        else {
            return false;
        };
        *signed == GOOGLE
            && name == model.as_ref()
            && matches!(
                action,
                "generateContent" | "streamGenerateContent" | "countTokens"
            )
    }
}

struct State {
    way: RwLock<Option<Arc<Way>>>,
    /// Of each word only its hash.
    words: Mutex<HashMap<[u8; 32], Route>>,
    client: reqwest::Client,
}

/// One for the worker, for as long as it runs.
pub(crate) struct Relay {
    state: Arc<State>,
    url: String,
    task: JoinHandle<()>,
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The word of one process. It ends with this.
pub(crate) struct Pass {
    pub word: String,
    pub limit: watch::Receiver<Option<String>>,
    state: Arc<State>,
}

impl Drop for Pass {
    fn drop(&mut self) {
        let mut words = self.state.words.lock().unwrap_or_else(|e| e.into_inner());
        words.remove(&hash(self.word.as_bytes()));
    }
}

fn hash(word: &[u8]) -> [u8; 32] {
    Sha256::digest(word).into()
}

impl Relay {
    pub(crate) async fn start() -> Result<Relay, String> {
        let failed = |_| "The way to the gateway could not be opened.".to_string();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(failed)?;
        let port = listener.local_addr().map_err(failed)?.port();
        // Past any proxy and to that address alone, for the key goes along. A
        // model may think for long without a word, so nothing ends its answer.
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| "The gateway could not be asked.".to_string())?;
        let state = Arc::new(State {
            way: RwLock::default(),
            words: Mutex::default(),
            client,
        });
        Ok(Relay {
            task: tokio::spawn(serve(listener, state.clone())),
            url: format!("http://127.0.0.1:{port}"),
            state,
        })
    }

    /// Where an agent asks; without `/v1`.
    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    /// Running agents ask what `set` says from now on; none refuses them. It is
    /// read under the lock: of two who point here at once, the later one has the
    /// newer settings.
    pub(crate) fn point(&self, set: impl FnOnce() -> Option<(Gateway, String)>) {
        let mut way = self.state.way.write().unwrap_or_else(|e| e.into_inner());
        *way = set().map(|(gateway, key)| Arc::new(Way { gateway, key }));
    }

    pub(crate) fn pass(&self) -> Result<Pass, String> {
        self.issue(None)
    }

    pub(super) fn issue(&self, gemini: Option<Arc<str>>) -> Result<Pass, String> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(|_| "No word could be made.".to_string())?;
        let word: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let word = format!("iii-{word}");
        let mut words = self.state.words.lock().unwrap_or_else(|e| e.into_inner());
        let (notify, limit) = watch::channel(None);
        words.insert(
            hash(word.as_bytes()),
            Route {
                limit: notify,
                gemini,
            },
        );
        Ok(Pass {
            word,
            limit,
            state: self.state.clone(),
        })
    }
}

async fn serve(listener: TcpListener, state: Arc<State>) {
    // Any program of this computer can come here; the worker's file handles are
    // for its agents too.
    let places = Arc::new(Semaphore::new(MOST));
    while let Ok(place) = places.clone().acquire_owned().await {
        let Ok((stream, _)) = listener.accept().await else {
            // Out of file handles, say: not in a circle.
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        // An answer's pieces are small, and each is waited for.
        let _ = stream.set_nodelay(true);
        let state = state.clone();
        tokio::spawn(async move {
            let _place = place;
            let service = hyper::service::service_fn(move |asked| {
                let state = state.clone();
                async move { Ok::<_, Infallible>(answer(&state, asked).await) }
            });
            // An agent that goes away ends the gateway's answer with it.
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

fn refuse(status: StatusCode, why: &str) -> Response<Body> {
    let said = serde_json::json!({ "error": { "type": "iii_gateway", "message": why } });
    let mut answer = Response::new(Body::from(said.to_string()));
    *answer.status_mut() = status;
    let json = HeaderValue::from_static("application/json");
    answer.headers_mut().insert(header::CONTENT_TYPE, json);
    answer
}

impl State {
    /// The header with a word of ours.
    fn signed(&self, headers: &HeaderMap) -> Option<(HeaderName, Route)> {
        let words = self.words.lock().unwrap_or_else(|e| e.into_inner());
        SIGNED.iter().find_map(|name| {
            let value = headers.get(name)?.as_bytes();
            let word = value.strip_prefix(b"Bearer ").unwrap_or(value);
            Some((name.clone(), words.get(&hash(word))?.clone()))
        })
    }
}

/// Reads `body` and throws it away: an agent still sending it would find the
/// connection gone instead of the answer.
async fn read_out(mut body: Incoming) {
    let read = async {
        let mut left = READ_OUT;
        while let Some(Ok(frame)) = poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
            let size = frame.data_ref().map_or(0, |data| data.len());
            let Some(rest) = left.checked_sub(size) else {
                return;
            };
            left = rest;
        }
    };
    let _ = tokio::time::timeout(READ_FOR, read).await;
}

async fn answer(state: &State, asked: Request<Incoming>) -> Response<Body> {
    let (asked, body) = asked.into_parts();
    let Some((signed, route)) = state.signed(&asked.headers) else {
        return refuse(
            StatusCode::UNAUTHORIZED,
            "Only an agent the worker started may ask here.",
        );
    };
    let path = match asked.uri.path() {
        // Goose uses the versionless path to request Chat explicitly.
        "/chat/completions" => "/v1/chat/completions",
        path => path,
    };
    if asked.method != Method::POST || !route.accepts(&signed, path) {
        return refuse(StatusCode::NOT_FOUND, "Only a model can be asked here.");
    }
    let limit = route.limit;
    let limited = limit.borrow().clone();
    if let Some(reason) = limited {
        read_out(body).await;
        return refuse(StatusCode::BAD_REQUEST, &reason);
    }
    let way = state.way.read().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(way) = way else {
        read_out(body).await;
        return refuse(
            StatusCode::FORBIDDEN,
            "The worker's settings have no gateway any more.",
        );
    };
    let key = match signed == header::AUTHORIZATION {
        true => format!("Bearer {}", way.key),
        false => way.key.clone(),
    };
    let Ok(mut key) = HeaderValue::from_str(&key) else {
        return refuse(StatusCode::BAD_GATEWAY, "The gateway's key is no key.");
    };
    key.set_sensitive(true);
    let mut headers = asked.headers;
    for name in STAYS.iter().chain(&SIGNED) {
        headers.remove(name);
    }
    headers.insert(signed, key);
    let query = asked.uri.query().map(|query| format!("?{query}"));
    let url = format!(
        "{}{path}{}",
        way.gateway.url,
        query.as_deref().unwrap_or_default()
    );
    let sent = (state.client.post(url))
        .headers(headers)
        .body(Body::wrap(body))
        .send()
        .await;
    let Ok(said) = sent else {
        return refuse(StatusCode::BAD_GATEWAY, "The gateway did not answer.");
    };
    // The agent would go there itself, with the whole conversation.
    if said.status().is_redirection() {
        return refuse(
            StatusCode::BAD_GATEWAY,
            "The gateway says it is at another address. Put that one in the worker's settings.",
        );
    }
    let said = match limit::check(said, &way.key).await {
        Ok(said) => said,
        Err(reason) => {
            limit.send_if_modified(|first| {
                if first.is_some() {
                    return false;
                }
                *first = Some(reason.clone());
                true
            });
            return refuse(StatusCode::BAD_REQUEST, &reason);
        }
    };
    let mut said: Response<Body> = said.into();
    *said.version_mut() = Version::HTTP_11;
    for name in STAYS.iter().filter(|name| **name != header::CONTENT_LENGTH) {
        said.headers_mut().remove(name);
    }
    said
}

#[cfg(test)]
mod tests;
