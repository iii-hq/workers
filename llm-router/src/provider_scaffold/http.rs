//! The HTTP client every provider with a configurable `api_url` builds on. The
//! router reports a loopback endpoint as `local` and callers send it what must
//! not leave the machine, so a request to one goes straight there: never
//! through a proxy, never on to another host by redirect.

use reqwest::redirect::Policy;
use reqwest::{ClientBuilder, NoProxy, Proxy, Url};

const LOOPBACK: &str = "localhost,127.0.0.0/8,::ffff:127.0.0.0/104,::1,0.0.0.0,::";

/// `url` reaches this machine: a loopback address or name, or the unspecified
/// address, which connects to it.
pub fn is_loopback(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.to_canonical().is_loopback() || ip.is_unspecified(),
        Err(_) => host == "localhost" || host.ends_with(".localhost"),
    }
}

/// Refuses a `local_only` call whose endpoint is not on this machine. Call it
/// with the url the request is about to go to: the router checked the one in
/// its configuration, which an edit can have replaced since.
pub fn require_local(local_only: bool, api_url: &str) -> Result<(), String> {
    if !local_only || Url::parse(api_url).is_ok_and(|url| is_loopback(&url)) {
        return Ok(());
    }
    Err(
        "provider/not_local: the call is local_only and this provider's endpoint is not on this machine"
            .into(),
    )
}

/// Refuses every `local_only` call: for a provider that always uses an account
/// service, whatever its `api_url` says. The router refuses it first; this is
/// for a call that did not come through the router.
pub fn refuse_local_only(local_only: bool) -> Result<(), String> {
    if !local_only {
        return Ok(());
    }
    Err("provider/not_local: the call is local_only and this provider always uses a remote account service".into())
}

/// `reqwest::Client::builder()` that keeps loopback requests on this machine.
/// Requests to any other host use the environment's proxies and follow
/// redirects as reqwest does by default.
pub fn client_builder() -> ClientBuilder {
    with_env_proxies(reqwest::Client::builder().redirect(redirects()), |name| {
        std::env::var(name).ok().filter(|value| !value.is_empty())
    })
}

/// reqwest's default policy, except that a request that started on loopback
/// fails when it is sent on to another host: a 307 or 308 repeats the body.
fn redirects() -> Policy {
    Policy::custom(|attempt| {
        if attempt.previous().iter().any(is_loopback) && !is_loopback(attempt.url()) {
            return attempt.error("a loopback endpoint redirected to another host");
        }
        Policy::default().redirect(attempt)
    })
}

/// The proxies reqwest reads from the environment, with loopback added to
/// `NO_PROXY`: without it, `HTTP_PROXY` alone sends a loopback request, body
/// included, to the proxy.
fn with_env_proxies(
    mut builder: ClientBuilder,
    env: impl Fn(&str) -> Option<String>,
) -> ClientBuilder {
    let first = |names: [&str; 2]| names.into_iter().find_map(&env);
    let direct = match first(["NO_PROXY", "no_proxy"]) {
        Some(hosts) => format!("{hosts},{LOOPBACK}"),
        None => LOOPBACK.to_string(),
    };
    // As reqwest: in a CGI process HTTP_PROXY is a request header.
    let http = first(["HTTP_PROXY", "http_proxy"]).filter(|_| env("REQUEST_METHOD").is_none());
    let proxies = [
        http.map(Proxy::http),
        first(["HTTPS_PROXY", "https_proxy"]).map(Proxy::https),
        first(["ALL_PROXY", "all_proxy"]).map(Proxy::all),
    ];
    // An unreadable proxy url is skipped, as reqwest does.
    for proxy in proxies.into_iter().flatten().flatten() {
        builder = builder.proxy(proxy.no_proxy(NoProxy::from_string(&direct)));
    }
    builder
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Answers one request with `reply` and returns what it received.
    async fn serve_once(reply: String) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let served = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0; 4096];
            let n = socket.read(&mut buf).await.unwrap();
            socket.write_all(reply.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&buf[..n]).into_owned()
        });
        (addr, served)
    }

    const OK: &str = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok";

    #[test]
    fn only_this_machine_is_loopback() {
        for (url, want) in [
            ("http://127.0.0.1:8080", true),
            ("http://[::1]:8080", true),
            ("http://api.localhost", true),
            ("http://0.0.0.0:8080", true),
            ("http://10.0.0.1", false),
            ("http://localhost.example.com", false),
        ] {
            assert_eq!(is_loopback(&Url::parse(url).unwrap()), want, "{url}");
        }
    }

    #[test]
    fn only_a_local_only_call_needs_a_loopback_endpoint() {
        assert!(require_local(true, "http://127.0.0.1:8080/v1").is_ok());
        assert!(require_local(false, "https://api.example.com/v1").is_ok());
        for url in [
            "https://api.example.com/v1",
            "http://10.0.0.1/v1",
            "",
            "not a url",
        ] {
            let error = require_local(true, url).unwrap_err();
            assert!(error.starts_with("provider/not_local"), "{url}: {error}");
        }
    }

    #[test]
    fn an_account_service_refuses_every_local_only_call() {
        assert!(refuse_local_only(false).is_ok());
        let error = refuse_local_only(true).unwrap_err();
        assert!(error.starts_with("provider/not_local"), "{error}");
    }

    #[tokio::test]
    async fn a_loopback_endpoint_cannot_send_the_body_on_to_another_host() {
        let (addr, _served) = serve_once(
            "HTTP/1.1 307 Temporary Redirect\r\nlocation: http://192.0.2.1/v1\r\n\
             content-length: 0\r\nconnection: close\r\n\r\n"
                .into(),
        )
        .await;
        let error = client_builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap()
            .post(format!("http://{addr}/v1"))
            .body("private")
            .send()
            .await
            .unwrap_err();
        assert!(error.is_redirect(), "{error:?}");
    }

    #[tokio::test]
    async fn a_proxy_gets_remote_requests_and_never_loopback_ones() {
        let (proxy, proxied) = serve_once(OK.into()).await;
        let (endpoint, direct) = serve_once(OK.into()).await;
        let http = with_env_proxies(reqwest::Client::builder(), |name| {
            (name == "HTTP_PROXY").then(|| format!("http://{proxy}"))
        })
        .build()
        .unwrap();

        // Whether or not anything listens there, the proxy is not asked.
        for host in [
            "localhost",
            "api.localhost",
            "[::1]",
            "[::ffff:127.0.0.1]",
            "0.0.0.0",
            "[::]",
        ] {
            let _ = http
                .get(format!("http://{host}:9/v1"))
                .timeout(std::time::Duration::from_millis(300))
                .send()
                .await;
            assert!(!proxied.is_finished(), "{host} went to the proxy");
        }
        let sent = http.post(format!("http://{endpoint}/v1")).body("private");
        sent.send().await.unwrap();
        assert!(direct.await.unwrap().ends_with("private"));
        assert!(!proxied.is_finished(), "the proxy saw nothing");

        http.get("http://remote.example/v1").send().await.unwrap();
        let seen = proxied.await.unwrap();
        assert!(seen.starts_with("GET http://remote.example/v1"), "{seen}");
    }
}
