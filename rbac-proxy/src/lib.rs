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

/// Strip userinfo (`user:pass@`), the query and the fragment from a URL
/// before logging or returning it. The engine WebSocket URL is
/// operator-controlled and can carry credentials in `wss://user:secret@host`
/// or `?token=` form, and a channel URL carries its access key in the query;
/// the redactor keeps them out of `tracing` output and out of the
/// agent-callable `rbac-proxy::status` probe. A string that does not parse is
/// cut at its first `?`.
pub fn redact_url(s: &str) -> String {
    match url::Url::parse(s) {
        Ok(mut u) => {
            let _ = u.set_username("");
            let _ = u.set_password(None);
            u.set_query(None);
            u.set_fragment(None);
            u.to_string()
        }
        Err(_) => s.split('?').next().unwrap_or_default().to_string(),
    }
}

/// `scheme://host[:port]` of `s` and nothing else: no userinfo, path, query
/// or fragment, any of which can carry a credential. For the startup log.
pub fn url_origin(s: &str) -> String {
    match url::Url::parse(s) {
        Ok(u) => match (u.host_str(), u.port()) {
            (Some(h), Some(p)) => format!("{}://{h}:{p}", u.scheme()),
            (Some(h), None) => format!("{}://{h}", u.scheme()),
            _ => format!("{}://", u.scheme()),
        },
        Err(_) => "<unparseable url>".to_string(),
    }
}

/// The one startup line naming the upstream the proxy forwards to and why.
pub fn upstream_notice(engine_url: &str, source: &str) -> String {
    format!("upstream engine {} (from {source})", url_origin(engine_url))
}

#[cfg(test)]
mod redact_tests {
    use super::{redact_url, upstream_notice};

    #[test]
    fn the_upstream_notice_holds_only_scheme_host_and_port() {
        let line = upstream_notice("ws://user:secret@host:49134/path?token=x#f", "III_URL");
        assert_eq!(line, "upstream engine ws://host:49134 (from III_URL)");
        for leak in ["user", "secret", "path", "token"] {
            assert!(!line.contains(leak), "{line}");
        }
        assert!(!upstream_notice("garbage?token=x", "config").contains("token"));
    }

    #[test]
    fn redact_url_strips_userinfo_only() {
        assert_eq!(redact_url("ws://127.0.0.1:49134"), "ws://127.0.0.1:49134/");
        assert_eq!(
            redact_url("wss://user:secret@iii.example.com:1234/path"),
            "wss://iii.example.com:1234/path"
        );
        assert_eq!(redact_url("not a url"), "not a url");
    }

    #[test]
    fn redact_url_drops_query_credentials() {
        assert_eq!(
            redact_url("ws://e:1/ws/channels/c?key=secret&dir=read"),
            "ws://e:1/ws/channels/c"
        );
        assert_eq!(redact_url("ws://e:1/?token=t#frag"), "ws://e:1/");
        assert_eq!(redact_url("not a url?key=secret"), "not a url");
    }
}
