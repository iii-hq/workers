//! The HTTP clients. Both run on rustls with aws-lc-rs and Mozilla's roots
//! (webpki-roots); reqwest gets the TLS configuration ready-made, so it never
//! chooses a crypto provider of its own. Redirects are never followed.
//!
//! - APNs: HTTP/2 only (ALPN `h2` and prior knowledge). reqwest keeps one
//!   connection per host, so each environment has one multiplexed connection.
//! - FCM and Google's token endpoint: HTTP/2 or HTTP/1.1, whichever the
//!   server offers.

use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::CertificateDer;
use rustls::{ClientConfig, RootCertStore};

/// The largest response body read from a provider: their error bodies are a
/// few hundred bytes.
pub const MAX_BODY_BYTES: usize = 16 * 1024;
const USER_AGENT: &str = concat!("iii-push/", env!("CARGO_PKG_VERSION"));
/// HTTP/2 PINGs on the APNs connection, also while it is idle, so a
/// connection APNs or a middlebox dropped is noticed and replaced before the
/// next send needs it.
pub const H2_KEEPALIVE: Duration = Duration::from_secs(30);
/// A PING not answered within this closes the connection.
pub const H2_KEEPALIVE_TIMEOUT: Duration = Duration::from_secs(10);
const POOL_IDLE: Duration = Duration::from_secs(600);

/// Extra trust anchors on top of Mozilla's roots. Empty in production; a
/// test adds its fake server's CA.
#[derive(Clone, Default)]
pub struct TrustAnchors(pub Vec<CertificateDer<'static>>);

fn tls_config(anchors: &TrustAnchors, alpn: &[&[u8]]) -> Result<ClientConfig, String> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    for anchor in &anchors.0 {
        roots
            .add(anchor.clone())
            .map_err(|e| format!("invalid trust anchor: {e}"))?;
    }
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS setup: {e}"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    Ok(config)
}

/// The APNs client: HTTP/2 only.
pub fn apns_client(timeout: Duration, anchors: &TrustAnchors) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .use_preconfigured_tls(tls_config(anchors, &[b"h2"])?)
        .http2_prior_knowledge()
        .http2_keep_alive_interval(H2_KEEPALIVE)
        .http2_keep_alive_timeout(H2_KEEPALIVE_TIMEOUT)
        .http2_keep_alive_while_idle(true)
        .pool_idle_timeout(POOL_IDLE)
        .connect_timeout(timeout)
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| format!("HTTP client setup: {e}"))
}

/// The FCM and OAuth client.
pub fn google_client(timeout: Duration, anchors: &TrustAnchors) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .use_preconfigured_tls(tls_config(anchors, &[b"h2", b"http/1.1"])?)
        .pool_idle_timeout(POOL_IDLE)
        .connect_timeout(timeout)
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| format!("HTTP client setup: {e}"))
}

/// The body, up to [`MAX_BODY_BYTES`]; the rest is dropped. A body that
/// fails midway is what was read.
pub async fn read_capped(mut response: reqwest::Response) -> Vec<u8> {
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

/// A short, URL-free name for a transport failure: reqwest's own message
/// carries the request URL, and an APNs URL carries the device token.
pub fn transport_reason(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "Timeout"
    } else if error.is_connect() {
        "ConnectionFailed"
    } else {
        "TransportError"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clients_build_with_the_aws_lc_provider_and_no_default_installed() {
        let anchors = TrustAnchors::default();
        apns_client(Duration::from_secs(5), &anchors).unwrap();
        google_client(Duration::from_secs(5), &anchors).unwrap();
        let apns = tls_config(&anchors, &[b"h2"]).unwrap();
        assert_eq!(apns.alpn_protocols, vec![b"h2".to_vec()]);
    }

    #[test]
    fn a_bad_anchor_is_refused() {
        let anchors = TrustAnchors(vec![CertificateDer::from(vec![1, 2, 3])]);
        assert!(apns_client(Duration::from_secs(5), &anchors).is_err());
    }
}
