//! The HTTPS client to the push relay: `POST <relay>/v1/send` with the
//! sender secret as the bearer (contract §10.4). It runs on rustls with
//! aws-lc-rs and Mozilla's roots (webpki-roots); reqwest gets the TLS
//! configuration ready-made, so it never picks a crypto provider of its own.
//! Redirects are never followed: the sender secret goes only to the host
//! the configuration allows.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::Url;
use rustls::{ClientConfig, RootCertStore};
use serde_json::Value;

/// The largest response body read: the relay's answers are tiny.
pub const MAX_BODY_BYTES: usize = 16 * 1024;
const USER_AGENT: &str = concat!("iii-push-client/", env!("CARGO_PKG_VERSION"));

/// What the relay answered.
#[derive(Debug, Clone, PartialEq)]
pub struct RelayAnswer {
    pub status: u16,
    /// `Retry-After` in seconds, else the body's `retry_after_s`.
    pub retry_after_s: Option<u64>,
    /// The body as JSON (`null` when it is not JSON).
    pub body: Value,
}

impl RelayAnswer {
    /// The error body's `code`.
    pub fn code(&self) -> Option<String> {
        self.body
            .get("code")
            .and_then(Value::as_str)
            .map(str::to_owned)
    }
}

/// A request that got no answer: the reason, free of URLs and secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportError(pub &'static str);

#[async_trait]
pub trait Relay: Send + Sync {
    async fn post(
        &self,
        url: &Url,
        bearer: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<RelayAnswer, TransportError>;
}

fn tls_config() -> Result<ClientConfig, String> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS setup: {e}"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(config)
}

/// The relay over HTTPS (or plain HTTP to a loopback relay).
pub struct HttpRelay {
    client: reqwest::Client,
}

impl HttpRelay {
    pub fn new() -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(tls_config()?)
            .redirect(reqwest::redirect::Policy::none())
            .pool_idle_timeout(Duration::from_secs(90))
            .user_agent(USER_AGENT)
            .build()
            .map_err(|e| format!("HTTP client setup: {e}"))?;
        Ok(Self { client })
    }
}

/// `Retry-After` in seconds (the relay sends seconds; an HTTP date is not
/// read), at most a day.
fn retry_after(headers: &reqwest::header::HeaderMap, body: &Value) -> Option<u64> {
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .or_else(|| body.get("retry_after_s").and_then(Value::as_u64))
        .map(|s| s.min(86_400))
}

async fn read_capped(mut response: reqwest::Response) -> Vec<u8> {
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        let room = MAX_BODY_BYTES - body.len();
        body.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if body.len() >= MAX_BODY_BYTES {
            break;
        }
    }
    body
}

/// A short, URL-free name for a failure (reqwest's message carries the URL).
fn transport_reason(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "Timeout"
    } else if error.is_connect() {
        "ConnectionFailed"
    } else {
        "TransportError"
    }
}

#[async_trait]
impl Relay for HttpRelay {
    async fn post(
        &self,
        url: &Url,
        bearer: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<RelayAnswer, TransportError> {
        let response = self
            .client
            .post(url.clone())
            .bearer_auth(bearer)
            .json(body)
            .timeout(timeout)
            .send()
            .await
            .map_err(|e| TransportError(transport_reason(&e)))?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let bytes = read_capped(response).await;
        let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Ok(RelayAnswer {
            status,
            retry_after_s: retry_after(&headers, &body),
            body,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER};
    use serde_json::json;

    #[test]
    fn the_client_builds_with_the_aws_lc_provider() {
        HttpRelay::new().unwrap();
    }

    #[test]
    fn retry_after_comes_from_the_header_then_the_body() {
        let mut headers = HeaderMap::new();
        assert_eq!(retry_after(&headers, &json!({})), None);
        assert_eq!(retry_after(&headers, &json!({"retry_after_s": 7})), Some(7));
        headers.insert(RETRY_AFTER, HeaderValue::from_static("12"));
        assert_eq!(
            retry_after(&headers, &json!({"retry_after_s": 7})),
            Some(12)
        );
        headers.insert(RETRY_AFTER, HeaderValue::from_static("999999"));
        assert_eq!(retry_after(&headers, &json!({})), Some(86_400));
        headers.insert(
            RETRY_AFTER,
            HeaderValue::from_static("Wed, 21 Oct 2026 07:28:00 GMT"),
        );
        assert_eq!(retry_after(&headers, &json!({})), None);
    }
}
