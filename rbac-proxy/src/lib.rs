//! `rbac-proxy` worker library surface — exposed for integration tests and
//! so the binary (`main.rs`) and the test harness share one implementation.
//!
//! `rbac-proxy` is the [`ade`](../../ade) reverse-proxy with an RBAC
//! interceptor spliced into the frame pump: it opens its own public WebSocket
//! port, speaks the iii worker protocol verbatim, and transparently proxies
//! every frame (functions *and* channels) to a trusted engine listener —
//! authenticating the connection, gating each invocation, namespacing
//! registrations, gating observers (their source and their target), the frames
//! a host exchanges about its observers and the calls it makes through them,
//! running middleware and registration hooks, and rewriting the results of the
//! built-in `engine::*` discovery functions so a caller only ever sees what
//! its boundaries allow.

pub mod channels;
pub mod claim;
pub mod config;
pub mod configuration;
pub mod endpoints;
pub mod engine_overrides;
pub mod functions;
pub mod instance;
pub mod interceptor;
pub mod manifest;
pub mod proxy;
pub mod rbac;
pub mod server;
pub mod sessions;

pub fn worker_name() -> &'static str {
    "rbac-proxy"
}

/// The scheme and port of `s`, for the startup log. A URL can carry a
/// credential in its userinfo, host, path or query, so nothing else is logged.
pub fn url_shape(s: &str) -> String {
    match url::Url::parse(s) {
        Ok(u) => match u.port_or_known_default() {
            Some(p) => format!("{}, port {p}", u.scheme()),
            None => u.scheme().to_string(),
        },
        Err(_) => "unparseable url".to_string(),
    }
}

/// The kind of a dial failure, never its text: a TLS error prints the host it
/// checked, and other errors can print the URL.
pub fn dial_error_kind(e: &tokio_tungstenite::tungstenite::Error) -> String {
    use tokio_tungstenite::tungstenite::Error;
    match e {
        Error::Io(e) => format!("io: {:?}", e.kind()),
        Error::Tls(_) => "tls".into(),
        Error::Http(resp) => format!("http status {}", resp.status().as_u16()),
        Error::Url(_) => "url".into(),
        Error::Protocol(_) | Error::HttpFormat(_) => "protocol".into(),
        _ => "other".into(),
    }
}

/// The URL the worker was started against, and where it came from: `from`
/// (`--url`, `III_URL` or `default`), or `default` when the value is blank.
pub fn start_url(raw: &str, from: &'static str) -> (String, &'static str) {
    let raw = raw.trim();
    if raw.is_empty() {
        (config::DEFAULT_ENGINE_URL.to_string(), "default")
    } else {
        (raw.to_string(), from)
    }
}

/// Whether two engine URLs name the same upstream (parsed, so a trailing slash
/// is no difference). For a warning that logs neither value.
pub fn same_upstream(a: &str, b: &str) -> bool {
    match (url::Url::parse(a), url::Url::parse(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// The one startup line naming where the upstream engine came from.
pub fn upstream_notice(engine_url: &str, source: &str) -> String {
    format!("upstream engine from {source} ({})", url_shape(engine_url))
}

#[cfg(test)]
mod redact_tests {
    use super::{dial_error_kind, same_upstream, start_url, upstream_notice, url_shape};

    #[test]
    fn a_dial_error_logs_its_kind_not_its_text() {
        use tokio_tungstenite::tungstenite::Error;
        let io = Error::Io(std::io::Error::other(
            "certificate not valid for name tok.eng.example",
        ));
        assert_eq!(dial_error_kind(&io), "io: Other");
    }

    #[test]
    fn a_trailing_slash_is_not_a_different_upstream() {
        assert!(same_upstream("ws://h:1", "ws://h:1/"));
        assert!(!same_upstream("ws://h:1", "ws://h:2"));
        assert!(!same_upstream("ws://h:1/?a=1", "ws://h:1/"));
    }

    #[test]
    fn a_blank_start_url_is_the_default_and_whitespace_is_trimmed() {
        assert_eq!(
            start_url("  ", "III_URL"),
            ("ws://127.0.0.1:49134".into(), "default")
        );
        assert_eq!(
            start_url(" ws://h:1 ", "III_URL"),
            ("ws://h:1".into(), "III_URL")
        );
    }

    #[test]
    fn the_upstream_notice_holds_only_the_source_scheme_and_port() {
        let line = upstream_notice(
            "ws://user:secret@tok3n.host.example:49134/path?token=x#f",
            "III_URL",
        );
        assert_eq!(line, "upstream engine from III_URL (ws, port 49134)");
        for leak in ["user", "secret", "tok3n", "host.example", "path", "token"] {
            assert!(!line.contains(leak), "{line}");
        }
        assert!(!upstream_notice("garbage?token=x", "config").contains("token"));
        // A channel URL carries its access key in the query.
        assert_eq!(url_shape("ws://e:1/ws/channels/c?key=secret"), "ws, port 1");
    }
}
