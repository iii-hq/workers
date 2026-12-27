//! Which requests reach the ADE: the `Host` check on every route and the
//! `Origin` check on the engine sockets.
//!
//! The ADE has no sign-in, and `/ws`, its stream sockets and `/probe` act on
//! the engine with the worker's own rights. Two kinds of page could reach
//! them:
//!
//! - **A page on another site.** It can open a WebSocket to any address, so
//!   the sockets check `Origin` ([`browser_origin_allowed`]). Its `fetch`
//!   to `/probe` needs a JSON content type, which forces a preflight the
//!   ADE never answers.
//! - **A page that re-points its own name at this machine (DNS rebinding).**
//!   It is then same-origin with the ADE, and its `Origin` agrees with
//!   `Host`, so neither check above stops it. Its `Host` is the attacker's
//!   name, though. Every request is therefore refused unless `Host` names
//!   this machine without DNS (an IP literal, `localhost`, `*.localhost`)
//!   or is a host from `allowed_origins` ([`refuse_unknown_host`]), the way
//!   Vite's `server.allowedHosts` and Jupyter's `allow_remote_access` work.

use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode, header, uri::Authority};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

/// The origins this process admits besides its own direct addresses (see
/// [`crate::server::allowed_origins`]).
fn current() -> Vec<String> {
    crate::server::allowed_origins()
}

/// Router layer: refuses a request whose `Host` is neither direct nor a host
/// of `allowed_origins`. A request without `Host` (HTTP/1.0, never a
/// browser) passes.
pub async fn refuse_unknown_host(request: Request, next: Next) -> Response {
    if host_allowed(request.headers(), &current()) {
        return next.run(request).await;
    }
    tracing::warn!(
        host = ?request.headers().get(header::HOST),
        path = %request.uri().path(),
        "refused a request for a host name that is not this machine's address, localhost or a host of allowed_origins"
    );
    (
        StatusCode::FORBIDDEN,
        "This ADE does not answer under this host name. If you serve it under this name on purpose, \
         add the page's origin (for example https://console.example) to allowed_origins in the \
         console configuration.",
    )
        .into_response()
}

/// Whether the engine sockets admit this upgrade (see [`browser_origin_allowed`]).
pub fn socket_admitted(headers: &HeaderMap) -> bool {
    browser_origin_allowed(headers, &current())
}

fn host_allowed(headers: &HeaderMap, allowed_origins: &[String]) -> bool {
    let Some(host) = headers.get(header::HOST) else {
        return true;
    };
    let Some(name) = host.to_str().ok().and_then(host_name) else {
        return false;
    };
    is_direct_name(&name)
        || allowed_origins.iter().any(|origin| {
            url::Url::parse(origin)
                .ok()
                .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
                .is_some_and(|allowed| allowed.trim_matches(['[', ']']) == name)
        })
}

/// The lowercase host name of a `Host` header, brackets and one trailing dot
/// removed.
fn host_name(host: &str) -> Option<String> {
    let authority = host.parse::<Authority>().ok()?;
    let name = authority.host().trim_matches(['[', ']']);
    let name = name.strip_suffix('.').unwrap_or(name);
    Some(name.to_ascii_lowercase())
}

/// A name no DNS answer decides: an IP literal, `localhost`, or a name under
/// `localhost`, which browsers pin to loopback.
fn is_direct_name(name: &str) -> bool {
    name == "localhost" || name.ends_with(".localhost") || name.parse::<std::net::IpAddr>().is_ok()
}

/// Browsers always send `Origin` on a WebSocket handshake. An upgrade
/// carrying one is admitted only when its origin is listed in
/// `allowed_origins`, or when it is a page of this ADE reached directly: an
/// `http` origin (the ADE serves no TLS itself) whose host and port match the
/// request `Host`, on a direct name. Clients that omit `Origin` pass.
pub fn browser_origin_allowed(headers: &HeaderMap, allowed_origins: &[String]) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Ok(origin) = origin.to_str() else {
        return false;
    };
    let Ok(origin) = url::Url::parse(origin) else {
        return false;
    };
    if !matches!(origin.scheme(), "http" | "https") {
        return false;
    }
    let serialized = origin.origin().ascii_serialization();
    if allowed_origins
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(&serialized))
    {
        return true;
    }
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
    else {
        return false;
    };
    origin.scheme() == "http"
        && host_name(host).is_some_and(|name| is_direct_name(&name))
        && origin_matches_host(&origin, host)
}

fn origin_matches_host(origin: &url::Url, host: &str) -> bool {
    let Some(origin_host) = origin.host_str() else {
        return false;
    };
    let Ok(authority) = host.parse::<Authority>() else {
        return false;
    };
    let origin_host = origin_host.trim_matches(['[', ']']);
    let request_host = authority.host().trim_matches(['[', ']']);
    let origin_port = origin.port_or_known_default();
    let request_port = authority.port_u16().or_else(|| match origin.scheme() {
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    });
    origin_host.eq_ignore_ascii_case(request_host) && origin_port == request_port
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(origin: Option<&str>, host: Option<&str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        if let Some(origin) = origin {
            headers.insert(header::ORIGIN, origin.parse().unwrap());
        }
        if let Some(host) = host {
            headers.insert(header::HOST, host.parse().unwrap());
        }
        headers
    }

    #[test]
    fn direct_hosts_and_listed_hosts_are_answered() {
        let allowed = vec!["https://console.example".to_string()];
        for host in [
            "127.0.0.1:3113",
            "[::1]:3113",
            "192.168.1.20:3113",
            "localhost:3113",
            "LOCALHOST",
            "localhost.:3113",
            "ade.localhost:3113",
            "console.example",
            "Console.Example:443",
        ] {
            assert!(host_allowed(&headers(None, Some(host)), &allowed), "{host}");
        }
        assert!(host_allowed(&HeaderMap::new(), &allowed));
    }

    #[test]
    fn other_host_names_are_refused() {
        let allowed = vec!["https://console.example".to_string()];
        for host in [
            "attacker.example:3113",
            "evil.console.example",
            "console.example.attacker.example",
            "localhost.attacker.example",
            "console.invalid",
        ] {
            assert!(
                !host_allowed(&headers(None, Some(host)), &allowed),
                "{host}"
            );
        }
        assert!(!host_allowed(&headers(None, Some("console.example")), &[]));
    }

    #[test]
    fn a_direct_page_of_this_console_may_open_the_sockets() {
        for (origin, host) in [
            ("http://127.0.0.1:3113", "127.0.0.1:3113"),
            ("http://[::1]:3113", "[::1]:3113"),
            ("http://localhost:3113", "localhost:3113"),
            ("http://LOCALHOST:3113", "localhost:3113"),
            ("http://ade.localhost:3113", "ade.localhost:3113"),
            ("http://192.168.1.20:3113", "192.168.1.20:3113"),
            ("http://127.0.0.1", "127.0.0.1"),
        ] {
            assert!(
                browser_origin_allowed(&headers(Some(origin), Some(host)), &[]),
                "{origin} on {host}"
            );
        }
    }

    #[test]
    fn other_pages_may_not_open_the_sockets() {
        for (origin, host) in [
            ("http://127.0.0.1:8766", "127.0.0.1:3113"),
            ("http://127.0.0.2:3113", "127.0.0.1:3113"),
            ("https://hostile.invalid", "console.example"),
            // DNS rebinding: Origin and Host agree on the attacker's name.
            ("http://attacker.example:3113", "attacker.example:3113"),
            ("https://console.example", "console.example"),
            // The ADE serves no TLS itself.
            ("https://127.0.0.1:3113", "127.0.0.1:3113"),
            ("https://localhost:443", "localhost"),
            ("null", "127.0.0.1:3113"),
            ("file:///tmp/attack.html", "127.0.0.1:3113"),
        ] {
            assert!(
                !browser_origin_allowed(&headers(Some(origin), Some(host)), &[]),
                "{origin} on {host}"
            );
        }
    }

    #[test]
    fn listed_origins_may_open_the_sockets_whatever_the_host() {
        let allowed = vec![
            "https://console.example".to_string(),
            "http://lan.example:8080".to_string(),
        ];
        for (origin, host) in [
            ("https://console.example", Some("console.example")),
            ("https://console.example:443", Some("127.0.0.1:3113")),
            ("http://lan.example:8080", None),
        ] {
            assert!(
                browser_origin_allowed(&headers(Some(origin), host), &allowed),
                "{origin}"
            );
        }
        for origin in [
            "http://console.example",
            "https://console.example:8443",
            "https://evil.console.example",
            "http://lan.example",
        ] {
            assert!(
                !browser_origin_allowed(&headers(Some(origin), Some("console.example")), &allowed),
                "{origin}"
            );
        }
    }

    #[test]
    fn clients_without_origin_pass_but_browser_upgrades_need_host() {
        assert!(browser_origin_allowed(&HeaderMap::new(), &[]));
        assert!(!browser_origin_allowed(
            &headers(Some("http://127.0.0.1:3113"), None),
            &[]
        ));
    }
}
