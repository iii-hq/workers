//! The tailnet admin API (`https://api.tailscale.com/api/v2`).
//!
//! The CLI functions drive this host's node; these drive the whole tailnet.
//! Every request goes through [`Api::send`], which takes a short-lived access
//! token from [`credentials`] and pins the request to the configured origin.
//! Every function passes what it returns through [`secrets::withhold`] or
//! picks typed fields that hold no credential. `policy::get` alone answers the
//! file as stored: what it left out, the next save would lose.

pub mod credentials;
pub mod hujson;
pub mod secrets;
pub mod this_node;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::{CallRequest, IIIClient};
use reqwest::Method;
use serde_json::Value;
use url::Url;

use crate::config::{ApiConfig, SharedConfig};

/// The worker's own name: the consumer named on secrets it stores, and the
/// prefix of the `state` scope it claims.
pub const WORKER_NAME: &str = "tailscale";

/// The namespace this worker is in, and with it every call it makes without naming one: iii-sdk
/// reads `III_NAMESPACE`, which Compose sets, and `main` names none itself. A blank one is unset.
pub fn own_namespace() -> String {
    std::env::var("III_NAMESPACE")
        .ok()
        .filter(|namespace| !namespace.trim().is_empty())
        .unwrap_or_else(|| "default".to_string())
}

/// Calls another function on the engine. A seam so tests can stand in for
/// `auth::get_token`, `secrets::*` and `state::*`.
pub type EngineCall = Arc<
    dyn Fn(String, Value) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>
        + Send
        + Sync,
>;

/// A value may be kept by another worker, for which `secrets` waits up to 9 s:
/// giving up sooner would miss one that is stored, or read, a moment later.
fn engine_timeout_ms(function_id: &str) -> u64 {
    match function_id {
        secrets::STORE_FN | secrets::RESOLVE_FN => 10_000,
        _ => 5_000,
    }
}

/// An [`EngineCall`] over the worker's engine connection.
pub fn engine(iii: IIIClient) -> EngineCall {
    Arc::new(move |function_id: String, payload: Value| {
        let iii = iii.clone();
        let timeout_ms = engine_timeout_ms(&function_id);
        Box::pin(async move {
            iii.call(CallRequest {
                function_id,
                payload,
                action: None,
                timeout_ms: Some(timeout_ms),
            })
            .await
            .map_err(|error| error.to_string())
        })
    })
}

/// A request to the admin API. `path` is relative to `/api/v2` and starts with `/`.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: Method,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub body: Body,
    pub accept: Option<&'static str>,
    pub if_match: Option<String>,
    /// A 2xx answer's body is neither read nor parsed: the status alone says the
    /// request applied. A non-2xx answer's body is still read for the error.
    pub discard_body: bool,
    /// Ends an error that leaves open whether the request applied.
    pub if_unsure: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub enum Body {
    None,
    Json(Value),
    /// A raw body, such as a HuJSON policy file.
    Text {
        content_type: &'static str,
        text: String,
    },
}

impl Request {
    pub fn new(method: Method, path: impl Into<String>) -> Self {
        Self {
            method,
            path: path.into(),
            query: Vec::new(),
            body: Body::None,
            accept: None,
            if_match: None,
            discard_body: false,
            if_unsure: None,
        }
    }

    pub fn get(path: impl Into<String>) -> Self {
        Self::new(Method::GET, path)
    }

    pub fn post(path: impl Into<String>, body: Value) -> Self {
        Self::new(Method::POST, path).json(body)
    }

    pub fn json(mut self, body: Value) -> Self {
        self.body = Body::Json(body);
        self
    }

    pub fn query(mut self, key: &str, value: impl Into<String>) -> Self {
        self.query.push((key.to_string(), value.into()));
        self
    }

    /// For a write whose answer nothing reads: a 2xx status means applied, whatever
    /// its body, so a body that stalls, breaks off or is malformed cannot fail it.
    pub fn discard_body(mut self) -> Self {
        self.discard_body = true;
        self
    }

    /// For a write that must not be repeated blindly: `note` ends every error after
    /// which it may have applied (no answer, a 5xx, or a success that cannot be read).
    pub fn if_unsure(mut self, note: &'static str) -> Self {
        self.if_unsure = Some(note);
        self
    }

    fn unsure(&self, error: String) -> String {
        match self.if_unsure {
            Some(note) => format!("{error}; {note}"),
            None => error,
        }
    }
}

/// An answer from the admin API. `body` is JSON, or a JSON string for a text
/// answer (a HuJSON policy file), or `null` for an empty one.
#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub etag: Option<String>,
    pub body: Value,
}

pub struct Api {
    config: SharedConfig,
    engine: EngineCall,
    http: reqwest::Client,
    tokens: Arc<credentials::Tokens>,
    /// The one token of a [`Api::held`] client.
    held: Option<String>,
}

impl Api {
    pub fn new(config: SharedConfig, engine: EngineCall) -> Self {
        Self {
            config,
            tokens: Arc::new(credentials::Tokens::new(engine.clone())),
            held: None,
            engine,
            http: reqwest::Client::builder()
                // A credential must never follow a redirect to another origin.
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("reqwest client builds"),
        }
    }

    /// This client with the settings as they are now and one new token, for as long as it lives.
    /// Several requests that must reach the same tailnet go through one of these: neither a
    /// change of the settings nor a renewed token moves it to another.
    pub async fn held(&self) -> Result<Self, String> {
        let config = self.config.load_full();
        let (token, _) = self.tokens.fetch(&config.api).await?;
        Ok(Self {
            config: Arc::new(arc_swap::ArcSwap::new(config)),
            engine: self.engine.clone(),
            http: self.http.clone(),
            tokens: self.tokens.clone(),
            held: Some(token),
        })
    }

    pub fn settings(&self) -> ApiConfig {
        self.config.load().api.clone()
    }

    /// The worker's settings as they are now.
    pub fn worker(&self) -> Arc<crate::config::WorkerConfig> {
        self.config.load_full()
    }

    pub fn engine(&self) -> &EngineCall {
        &self.engine
    }

    /// `/tailnet/{tailnet}` for the configured tailnet.
    pub fn tailnet_path(&self, rest: &str) -> String {
        format!("/tailnet/{}{rest}", self.settings().tailnet)
    }

    /// Send a request, renewing the token once if the API refuses it (never a [`Api::held`] one).
    pub async fn send(&self, request: Request) -> Result<Response, String> {
        let settings = self.settings();
        let mut renewed = false;
        loop {
            let token = match &self.held {
                Some(token) => token.clone(),
                None => self.tokens.token(&settings).await?,
            };
            let response = self.send_once(&settings, &request, &token).await?;
            if response.status == 401 && !renewed && self.held.is_none() {
                self.tokens.forget();
                renewed = true;
                continue;
            }
            let status = response.status;
            return into_result(response, &token).map_err(|error| match status {
                500..=599 => request.unsure(error),
                _ => error,
            });
        }
    }

    async fn send_once(
        &self,
        settings: &ApiConfig,
        request: &Request,
        token: &str,
    ) -> Result<Response, String> {
        let url = endpoint(&settings.base_url, &request.path, &request.query)?;
        let mut builder = self
            .http
            .request(request.method.clone(), url)
            .bearer_auth(token)
            .timeout(Duration::from_millis(settings.timeout_ms));
        if let Some(accept) = request.accept {
            builder = builder.header(reqwest::header::ACCEPT, accept);
        }
        if let Some(etag) = &request.if_match {
            builder = builder.header(reqwest::header::IF_MATCH, etag);
        }
        builder = match &request.body {
            Body::None => builder,
            Body::Json(value) => builder.json(value),
            Body::Text { content_type, text } => builder
                .header(reqwest::header::CONTENT_TYPE, *content_type)
                .body(text.clone()),
        };
        let response = builder.send().await.map_err(|error| {
            let never_sent = error.is_connect() || error.is_builder();
            let message = format!(
                "unavailable: the Tailscale admin API did not answer: {}",
                error.without_url()
            );
            if never_sent {
                message
            } else {
                request.unsure(message)
            }
        })?;
        let status = response.status().as_u16();
        let etag = response
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|value| value.to_str().ok())
            .map(ToOwned::to_owned);
        if request.discard_body && (200..300).contains(&status) {
            // Dropping the answer stops reading its body.
            drop(response);
            return Ok(Response {
                status,
                etag,
                body: Value::Null,
            });
        }
        let is_json = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.contains("json") && !value.contains("hujson"));
        let text = match response.text().await {
            Ok(text) => text,
            // A refusal is decided by its status: an unreadable body must not keep a refused token.
            Err(_) if status == 401 => String::new(),
            Err(error) => {
                let message =
                    format!("unavailable: reading the admin API's answer failed: {error}");
                // A 4xx refused the request, whatever its body would have said.
                return Err(if (400..500).contains(&status) {
                    message
                } else {
                    request.unsure(message)
                });
            }
        };
        let body = if text.trim().is_empty() {
            Value::Null
        } else if is_json {
            match serde_json::from_str(&text) {
                Ok(value) => value,
                // A success that is not the JSON it claims must not read as an empty answer.
                Err(error) if (200..300).contains(&status) => {
                    return Err(request.unsure(format!(
                        "api_error: the admin API answered {status} with malformed JSON: {error}"
                    )));
                }
                Err(_) => Value::String(text),
            }
        } else {
            serde_json::from_str::<Value>(&text)
                .ok()
                .filter(|_| request.accept != Some(HUJSON))
                .unwrap_or(Value::String(text))
        };
        Ok(Response { status, etag, body })
    }
}

pub const HUJSON: &str = "application/hujson";

/// An error for a non-2xx answer; its text never carries a credential, the
/// bearer the request was sent with included.
fn into_result(response: Response, bearer: &str) -> Result<Response, String> {
    if (200..300).contains(&response.status) {
        return Ok(response);
    }
    let code = match response.status {
        400 => "invalid_request",
        401 => "unauthorized",
        403 => "forbidden",
        404 => "not_found",
        409 | 412 => "conflict",
        429 => "rate_limited",
        500..=599 => "unavailable",
        _ => "api_error",
    };
    // An error must not carry a credential the API echoed back.
    let (body, _) = secrets::withhold(response.body);
    let (detail, whole) = match body.get("message").and_then(Value::as_str) {
        Some(message) => (message.to_owned(), true),
        None => match &body {
            Value::String(text) => (text.clone(), false),
            Value::Null => (String::new(), true),
            other => (other.to_string(), false),
        },
    };
    // Redact before shortening: a bearer cut in two would no longer match.
    let detail = if bearer.is_empty() {
        detail
    } else {
        detail.replace(bearer, secrets::WITHHELD)
    };
    let detail = secrets::scrub(&detail);
    let detail = if whole {
        detail
    } else {
        detail.chars().take(300).collect()
    };
    Err(format!(
        "{code}: the Tailscale admin API answered {}{}",
        response.status,
        if detail.is_empty() {
            String::new()
        } else {
            format!(": {detail}")
        }
    ))
}

/// The full URL for `path` under `/api/v2` of `base_url`. `path` must be a
/// plain absolute path: no scheme, host, `..`, query or fragment, so a caller
/// can never point the token at another origin.
pub fn endpoint(base_url: &str, path: &str, query: &[(String, String)]) -> Result<Url, String> {
    check_path(path)?;
    let base = base_url.trim().trim_end_matches('/');
    let mut url = Url::parse(&format!("{base}/api/v2{path}"))
        .map_err(|error| format!("invalid_request: `{path}` is not a valid API path: {error}"))?;
    let origin = Url::parse(base_url).map_err(|error| format!("invalid_config: {error}"))?;
    if url.origin() != origin.origin() {
        return Err(format!("invalid_request: `{path}` leaves the admin API"));
    }
    if !query.is_empty() {
        url.query_pairs_mut().extend_pairs(query);
    }
    Ok(url)
}

pub fn check_path(path: &str) -> Result<(), String> {
    let refuse = |why: &str| Err(format!("invalid_request: API path `{path}` {why}"));
    if !path.starts_with('/') || path.starts_with("//") {
        return refuse("must start with a single `/` (relative to /api/v2)");
    }
    if path.contains(['?', '#', '\\', '%']) || path.chars().any(char::is_whitespace) {
        return refuse("must not contain a query, fragment, escape or whitespace");
    }
    if path
        .split('/')
        .any(|segment| segment == ".." || segment == ".")
    {
        return refuse("must not contain `.` or `..` segments");
    }
    Ok(())
}

/// One path segment taken from a caller (a device id, a user id, a key id).
pub fn segment(what: &str, value: &str) -> Result<String, String> {
    let value = value.trim();
    let ok = !value.is_empty()
        && value.len() <= 256
        && value != "."
        && value != ".."
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@' | ':'));
    if ok {
        Ok(value.to_string())
    } else {
        Err(format!(
            "invalid_request: {what} `{value}` must be letters, digits and `-_.@:` only"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storing_and_reading_a_value_outlast_the_secrets_worker() {
        // `backend.timeout_ms` in `secrets` is at most 9000.
        assert!(engine_timeout_ms("secrets::compare-and-set") > 9_000);
        assert!(engine_timeout_ms("secrets::resolve") > 9_000);
        assert_eq!(engine_timeout_ms("secrets::get"), 5_000);
    }

    #[test]
    fn endpoint_stays_on_the_api_origin() {
        let url = endpoint("https://api.tailscale.com", "/tailnet/-/devices", &[]).unwrap();
        assert_eq!(
            url.as_str(),
            "https://api.tailscale.com/api/v2/tailnet/-/devices"
        );
        for bad in [
            "tailnet/-/devices",
            "//evil.example/x",
            "/../oauth/token",
            "/tailnet/-/devices?x=1",
            "/a/%2e%2e/b",
            "/a b",
        ] {
            assert!(
                endpoint("https://api.tailscale.com", bad, &[]).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn query_pairs_are_encoded() {
        let url = endpoint(
            "http://127.0.0.1:9",
            "/tailnet/-/acl/preview",
            &[("previewFor".into(), "a@b.c&x=y".into())],
        )
        .unwrap();
        assert_eq!(url.query(), Some("previewFor=a%40b.c%26x%3Dy"));
    }

    #[test]
    fn segments_refuse_path_tricks() {
        assert_eq!(segment("device", "nTrXQ8CNTRL").unwrap(), "nTrXQ8CNTRL");
        assert!(segment("device", "../keys").is_err());
        assert!(segment("device", "a/b").is_err());
        assert!(segment("device", "").is_err());
    }

    #[test]
    fn errors_never_echo_a_credential() {
        let error = into_result(Response {
            status: 400,
            etag: None,
            body: serde_json::json!({"message": "bad key tskey-auth-abc", "key": "tskey-auth-abc"}),
        }, "")
        .unwrap_err();
        assert!(!error.contains("tskey-auth-abc"), "{error}");
        let error = into_result(
            Response {
                status: 400,
                etag: None,
                body: Value::String("echo tskey-auth-abc".into()),
            },
            "",
        )
        .unwrap_err();
        assert!(!error.contains("tskey-auth-abc"), "{error}");
    }

    #[test]
    fn errors_never_echo_the_bearer_they_were_sent_with() {
        let error = into_result(
            Response {
                status: 403,
                etag: None,
                body: serde_json::json!({"message": "token opaque-bearer-123 lacks scope"}),
            },
            "opaque-bearer-123",
        )
        .unwrap_err();
        assert!(!error.contains("opaque-bearer-123"), "{error}");
        assert!(error.contains("lacks scope"), "{error}");
    }

    #[test]
    fn a_bearer_across_the_cut_is_withheld_whole() {
        let bearer = "opaque-bearer-123";
        for padding in [283, 284, 290, 299] {
            let error = into_result(
                Response {
                    status: 403,
                    etag: None,
                    body: Value::String(format!("{}{bearer} lacks scope", "x".repeat(padding))),
                },
                bearer,
            )
            .unwrap_err();
            assert!(!error.contains("opaque-bear"), "{padding}: {error}");
        }
    }

    #[test]
    fn a_padded_base_url_still_builds_an_api_path() {
        let url = endpoint(" https://api.tailscale.com/ ", "/tailnet/-/devices", &[]).unwrap();
        assert_eq!(
            url.as_str(),
            "https://api.tailscale.com/api/v2/tailnet/-/devices"
        );
    }

    #[test]
    fn errors_carry_a_code_and_the_api_message() {
        let error = into_result(
            Response {
                status: 412,
                etag: None,
                body: serde_json::json!({"message": "precondition failed"}),
            },
            "",
        )
        .unwrap_err();
        assert_eq!(
            error,
            "conflict: the Tailscale admin API answered 412: precondition failed"
        );
    }
}
