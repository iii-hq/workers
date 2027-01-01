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

/// Whether `relay_urls` names `api_url`: the same address as a whole, scheme,
/// host, port, path and query, slashes at the end aside. An entry that does not
/// parse names nothing here; [`relay_problem`] finds it. For what may be sent
/// to a relay; whether an endpoint is local is [`reaches_relay`]'s question.
pub fn is_relay(api_url: &str, relay_urls: &[String]) -> bool {
    let read = |url: &str| {
        let mut url = Url::parse(url.trim()).ok()?;
        let path = url.path().trim_end_matches('/').to_string();
        url.set_path(&path);
        Some(url)
    };
    read(api_url).is_some_and(|url| {
        relay_urls
            .iter()
            .any(|relay| read(relay).as_ref() == Some(&url))
    })
}

/// Whether `api_url` is on this machine and at the port of an entry of
/// `relay_urls` that is too: the same gateway, however either names this
/// machine and whatever the path.
pub fn reaches_relay(api_url: &str, relay_urls: &[String]) -> bool {
    let port_here = |url: &str| {
        Url::parse(url.trim())
            .ok()
            .filter(is_loopback)?
            .port_or_known_default()
    };
    port_here(api_url).is_some_and(|port| {
        relay_urls
            .iter()
            .any(|relay| port_here(relay) == Some(port))
    })
}

/// What is wrong with the first entry of `relay_urls` that is not an http or
/// https address. It may have been meant for any address, so with one in the
/// list no loopback endpoint counts as local. Says the entry's place, not its
/// text, which could hold a key.
pub fn relay_problem(relay_urls: &[String]) -> Option<String> {
    let place = relay_urls.iter().position(|url| {
        !Url::parse(url.trim()).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
    })? + 1;
    Some(format!(
        "entry {place} of relay_urls is not an address; relay_urls is a list of whole addresses, such as [\"http://127.0.0.1:8080/v1/responses\"]"
    ))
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

/// [`require_local`], and refuses a loopback address that [`reaches_relay`] as
/// well: it passes the request on to the vendor. Any may while the list has a
/// [`relay_problem`]. The list must come from the same resolve as `api_url`.
pub fn require_local_beyond_relays(
    local_only: bool,
    api_url: &str,
    relay_urls: &[String],
) -> Result<(), String> {
    require_local(local_only, api_url)?;
    if !local_only {
        return Ok(());
    }
    if reaches_relay(api_url, relay_urls) {
        return Err("provider/not_local: the call is local_only and this provider's endpoint passes requests on to the vendor".into());
    }
    match relay_problem(relay_urls) {
        Some(problem) => Err(format!(
            "provider/not_local: the call is local_only and {problem}"
        )),
        None => Ok(()),
    }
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

    #[test]
    fn a_relay_is_the_whole_address() {
        let listed = [
            "not a url".to_string(),
            " http://127.0.0.1:8317/v1/responses/ ".into(),
        ];
        assert!(is_relay("http://127.0.0.1:8317/v1/responses", &listed));
        for other in [
            "http://127.0.0.1/v1/responses",
            "http://localhost:8317/v1/responses",
            "http://key@127.0.0.1:8317/v1/responses",
            "http://127.0.0.1:8317/v1/responses?a=b",
            "http://127.0.0.1:8317/v1",
            "not a url",
            "",
        ] {
            assert!(!is_relay(other, &listed), "{other}");
        }
        let relay = "http://127.0.0.1:8317/v1/responses";
        assert!(!is_relay(relay, &[]));
        assert!(require_local_beyond_relays(true, relay, &listed).is_err());
        assert!(require_local_beyond_relays(false, relay, &listed).is_ok());
        assert!(require_local_beyond_relays(true, relay, &[]).is_ok());
        assert!(require_local_beyond_relays(true, "https://api.openai.com", &[]).is_err());
    }

    #[test]
    fn no_address_at_a_relays_port_is_local() {
        let listed = ["http://127.0.0.1:8317/v1/responses".to_string()];
        for same in [
            "http://127.0.0.1:8317/v1/responses",
            "http://127.0.0.1:8317/v1/chat/completions",
            "http://localhost:8317/v1/responses",
            "http://[::1]:8317/v1/responses",
            "http://0.0.0.0:8317",
            "https://127.0.0.1:8317/v1/responses",
        ] {
            assert!(reaches_relay(same, &listed), "{same}");
            let error = require_local_beyond_relays(true, same, &listed).unwrap_err();
            assert!(error.contains("passes requests on"), "{same}: {error}");
            assert!(require_local_beyond_relays(false, same, &listed).is_ok());
        }
        for other in ["http://127.0.0.1:8080/v1/responses", "http://127.0.0.1/v1"] {
            assert!(!reaches_relay(other, &listed), "{other}");
            assert!(require_local_beyond_relays(true, other, &listed).is_ok());
        }
        for (endpoint, relay, same) in [
            ("http://127.0.0.1/v1", "http://localhost:80/v1", true),
            ("http://localhost:80/v1", "http://127.0.0.1", true),
            ("https://localhost/v1", "http://127.0.0.1:443", true),
            ("http://localhost/v1", "https://localhost/v1", false),
            ("http://127.0.0.1:8317", "http://192.0.2.1:8317", false),
            ("http://192.0.2.1:8317", "http://127.0.0.1:8317", false),
        ] {
            assert_eq!(
                reaches_relay(endpoint, &[relay.into()]),
                same,
                "{endpoint} {relay}"
            );
        }
    }

    #[test]
    fn a_relay_entry_that_is_no_address_leaves_no_endpoint_local() {
        let here = "http://127.0.0.1:8317/v1/responses";
        let other = "https://gateway.example.com/v1/responses";
        assert_eq!(relay_problem(&[]), None);
        assert_eq!(relay_problem(&[other.into(), format!(" {here} ")]), None);
        for wrong in [
            "127.0.0.1:8317/v1/responses",
            "localhost:8317/v1/responses",
            "//127.0.0.1:8317/v1/responses",
            "ws://127.0.0.1:8317/v1/responses",
            "http://",
            "sk-key",
            "",
        ] {
            let listed = [other.to_string(), wrong.into()];
            let error = require_local_beyond_relays(true, here, &listed).unwrap_err();
            assert!(error.starts_with("provider/not_local"), "{wrong}: {error}");
            assert!(error.contains("entry 2 of relay_urls"), "{wrong}: {error}");
            assert!(!error.contains("sk-key"), "{error}");
            assert!(require_local_beyond_relays(false, here, &listed).is_ok());
        }
    }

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
