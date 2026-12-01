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
pub mod config;
pub mod configuration;
pub mod endpoints;
pub mod engine_overrides;
pub mod functions;
pub mod interceptor;
pub mod manifest;
pub mod proxy;
pub mod rbac;
pub mod server;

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

/// The one startup line naming where the upstream engine came from.
pub fn upstream_notice(engine_url: &str, source: &str) -> String {
    format!("upstream engine from {source} ({})", url_shape(engine_url))
}

#[cfg(test)]
mod redact_tests {
    use super::{upstream_notice, url_shape};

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
