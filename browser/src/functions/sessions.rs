//! `browser::sessions::start` / `list` / `stop` — tab lifecycle. A session is
//! a tab in the worker's browser: it stays open until stopped (or until its
//! optional `ttl_ms` elapses), sleeps after `inactive_after_ms` unused and
//! unwatched, and wakes on the next call.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::caller::Conversation;
use crate::config::{WorkerConfig, normalize_proxy};
use crate::holder::Holder;
use crate::local_server::AwaitedServer;
use crate::session::{TabProxy, proxy_engine_check};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StartInput {
    /// URL to open immediately. Omit to start on about:blank.
    #[serde(default)]
    pub url: Option<String>,
    /// Force a visible window, overriding the configured `headless` default.
    /// Applies when this call launches the browser process; a browser that
    /// is already running keeps its mode.
    #[serde(default)]
    pub headful: Option<bool>,
    /// Inspection-only session for its whole lifetime: act, evaluate, execute
    /// and styles::write are rejected; navigation and reads work.
    #[serde(default)]
    pub read_only: Option<bool>,
    /// INCOGNITO TAB. Opens the tab in a private browser context: it shares
    /// no cookies, logins, or storage with the regular tabs, nothing it does
    /// is saved to disk (no cookies, no history, no tab record), it does not
    /// come back after a restart, and inactivity closes it for good instead
    /// of putting it to sleep. Everything lives in memory for as long as the
    /// tab does. Use it for logins you do not want kept, or to see a site
    /// signed out.
    #[serde(default)]
    pub incognito: Option<bool>,
    /// Incognito only: send this tab's traffic through a proxy,
    /// `scheme://host:port` with scheme http, https, socks4 or socks5 (no
    /// credentials: a proxy login is refused, and call inputs are traced).
    /// Other tabs keep their own network path. Chromium sends WebRTC UDP
    /// direct, and with socks4 resolves hostnames locally; use socks5 or
    /// http(s) when DNS must go through the proxy. The operator lists the
    /// proxies a tab may use in `allowed_proxies`; with that list empty (the
    /// default) every proxy is refused. Use it to browse from another network
    /// or region in one tab, or to keep one identity's traffic apart from the
    /// rest.
    #[serde(default)]
    pub proxy: Option<String>,
    /// With `proxy` only: hosts that skip the proxy, in Chromium's bypass
    /// list syntax (hosts and patterns separated by `;` or `,`, e.g.
    /// `*.internal.example;10.0.0.0/8`). Chromium sends loopback and
    /// link-local addresses direct unless the list has `<-loopback>`.
    #[serde(default)]
    pub proxy_bypass: Option<String>,
    /// Optional lifetime in milliseconds: the tab closes on its own this
    /// long after it opened, even while in use, but not while a person has it
    /// or was asked for something there, nor in the two minutes after. Omit
    /// for a tab that stays until stopped (what the console does).
    #[serde(default)]
    pub ttl_ms: Option<u64>,
    /// Whether consoles pop a live preview of the new tab (default true).
    /// The console's own tab controls pass `false`: the page that opened
    /// the tab already shows it, in every console window. Agents leave it.
    #[serde(default)]
    pub preview: Option<bool>,
    /// The conversation this tab belongs to: an agent in a shell passes
    /// `$III_SESSION_ID`. A call from a harness turn carries it by itself, and
    /// that wins. It says whose page this is to whoever watches it, and which
    /// conversation hears once a person is done with it, never what may be done
    /// with it.
    #[serde(default)]
    pub conversation_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StartOutput {
    /// Pass this to every other browser function.
    pub session_id: String,
    pub url: String,
    pub headless: bool,
    pub read_only: bool,
    /// True for a private tab; see `incognito` on the request.
    pub incognito: bool,
    /// True when the requested url's load event did not fire inside the
    /// default navigation timeout; the tab is open and the page may still be
    /// usable; snapshot to check.
    pub timed_out: bool,
    /// Chromium's error text when the requested url did not load and the tab
    /// shows the browser's error page instead (a network failure, or an
    /// empty HTTP error response such as a 400). Absent when the page came
    /// up. The tab is open either way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListInput {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SessionInfo {
    pub session_id: String,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The page's icon for a tab strip, as a `data:` URL. Absent when the page
    /// has none, when it could not be read or is too big, and until the page
    /// reported it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub favicon: Option<String>,
    pub headless: bool,
    pub read_only: bool,
    /// Private tab: nothing persisted, closes instead of sleeping.
    pub incognito: bool,
    /// True while the tab has its page open. A sleeping tab (false) is
    /// listed and usable; the next call on it reopens the page at `url`.
    pub active: bool,
    /// Of a window that a site opened: the tab whose page opened it, while
    /// that is there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opener: Option<String>,
    /// Lifetime the tab was opened with, when any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl_ms: Option<u64>,
    pub created_ms: i64,
    pub last_used_ms: i64,
    /// When the page on show was loaded, 0 before the first. It stays while
    /// the page only changes its own address, as single-page apps do.
    pub loaded_ms: i64,
    /// The page on show is an error page: `url` did not load.
    pub unreachable: bool,
    /// Console entries captured since the page opened; 0 while asleep.
    pub console_entries: u64,
    /// Things that went wrong on the page since it was opened, each counted
    /// once however often it happened (`browser::wrong::read`); 0 while asleep.
    pub wrong: u64,
    /// Steps this tab waits for a human to do, oldest first.
    pub handoffs: Vec<super::handoff::WaitingHandoff>,
    /// True when `localhost` in this tab may not be the answer's `localhost`:
    /// it is in a browser the worker attached to, which can run on another
    /// machine, or its proxy takes loopback addresses too.
    pub other_localhost: bool,
    /// The dev server this tab was told to open and that wasn't up. Absent
    /// when the tab waits for none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub awaited: Option<AwaitedServer>,
    /// The conversation the tab was opened for, if any. Not a permission: any
    /// caller can use any tab.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    /// The same as a person knows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation: Option<Conversation>,
    /// Who has the page now: the agent that acts in it, or the person who took
    /// it or was asked for something there. Null: nobody.
    pub holder: Option<Holder>,
    /// How many questions of the page wait for the person who watches it
    /// (`browser::ask::get`).
    pub asks: u32,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListOutput {
    pub sessions: Vec<SessionInfo>,
    /// Names the `localhost` that pages in the worker's own browser reach: the
    /// machine, and in it the network a container may have to itself. Only
    /// good for comparing with the key another worker gives, such as
    /// `shell::servers::list`. Absent where the system doesn't tell it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub localhost: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StopInput {
    /// Tab to close. Closing an unknown or already-closed id succeeds.
    pub session_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TakeInput {
    pub session_id: String,
    /// The screen it is taken on, as in `browser::screencast::start`.
    pub viewer_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GiveBackInput {
    pub session_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TakeOutput {
    pub ok: bool,
    /// Who has the page now, as in `browser::sessions::list`.
    pub holder: Option<Holder>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StopOutput {
    pub ok: bool,
    /// False when the session was already gone.
    pub was_running: bool,
}

/// The proxy a `sessions::start` call asked for, checked: only an incognito
/// tab takes one (a regular tab shares the profile and network path of every
/// other regular tab), only on Chromium, and only one the operator listed in
/// `allowed_proxies`. A `proxy` that is present but blank (an empty
/// configuration variable) is refused, never read as no proxy: the tab would
/// otherwise open on the host's own network. Errors never repeat a refused
/// value, which may carry a password.
pub fn check_proxy(
    cfg: &WorkerConfig,
    incognito: bool,
    proxy: Option<&str>,
    bypass: Option<&str>,
) -> Result<Option<TabProxy>, String> {
    if proxy.is_some_and(|p| p.trim().is_empty()) {
        return Err(
            "proxy is empty; leave it out to use the browser's own network, or name a proxy \
             from allowed_proxies"
                .to_string(),
        );
    }
    let proxy = proxy.map(str::trim);
    let bypass = bypass.map(str::trim).filter(|b| !b.is_empty());
    let Some(proxy) = proxy else {
        if bypass.is_some() {
            return Err("proxy_bypass applies only together with proxy".to_string());
        }
        return Ok(None);
    };
    if !incognito {
        return Err(
            "proxy applies only to an incognito tab; pass incognito: true (regular tabs share \
             one profile and one network path)"
                .to_string(),
        );
    }
    if cfg.allowed_proxies.is_empty() {
        return Err(
            "per-tab proxies are disabled; list the proxies tabs may use in `allowed_proxies` \
             in the browser worker config"
                .to_string(),
        );
    }
    proxy_engine_check(cfg.engine)?;
    let server = normalize_proxy(proxy)?;
    let allowed = cfg
        .allowed_proxies
        .iter()
        .any(|entry| normalize_proxy(entry).is_ok_and(|entry| entry == server));
    if !allowed {
        return Err(format!("proxy {server} is not in `allowed_proxies`"));
    }
    if let Some(bypass) = bypass
        && bypass.chars().any(char::is_control)
    {
        return Err("proxy_bypass must not contain control characters".to_string());
    }
    Ok(Some(TabProxy {
        server,
        bypass: bypass.map(str::to_string),
    }))
}

/// Scheme allowlist check shared by `sessions::start` and `navigate`.
pub fn check_scheme(cfg: &WorkerConfig, raw_url: &str) -> Result<(), String> {
    let parsed = url::Url::parse(raw_url).map_err(|e| format!("invalid url: {e}"))?;
    let scheme = parsed.scheme();
    if cfg.allowed_schemes.iter().any(|s| s == scheme) {
        Ok(())
    } else {
        Err(format!(
            "scheme '{scheme}' is not allowed (allowed: {})",
            cfg.allowed_schemes.join(", ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::BrowserEngine;

    #[test]
    fn scheme_allowlist() {
        let cfg = WorkerConfig::default();
        assert!(check_scheme(&cfg, "http://localhost:3000").is_ok());
        assert!(check_scheme(&cfg, "https://example.com/a?b=c").is_ok());
        // `file` ships enabled so a local document can be rendered.
        assert!(check_scheme(&cfg, "file:///tmp/report.pdf").is_ok());
        assert!(check_scheme(&cfg, "chrome://settings").is_err());
        assert!(check_scheme(&cfg, "not a url").is_err());
    }

    /// The list is what gates navigation, so an operator narrowing it has to
    /// actually close the door — including on the scheme that now ships open.
    #[test]
    fn a_narrowed_list_still_refuses_what_it_drops() {
        let cfg = WorkerConfig {
            allowed_schemes: vec!["https".to_string()],
            ..WorkerConfig::default()
        };
        assert!(check_scheme(&cfg, "https://example.com").is_ok());
        assert!(check_scheme(&cfg, "file:///etc/passwd").is_err());
        assert!(check_scheme(&cfg, "http://example.com").is_err());
    }

    fn with_proxies(list: &[&str]) -> WorkerConfig {
        WorkerConfig {
            allowed_proxies: list.iter().map(|p| p.to_string()).collect(),
            ..WorkerConfig::default()
        }
    }

    #[test]
    fn no_proxy_is_no_proxy() {
        let cfg = WorkerConfig::default();
        assert_eq!(check_proxy(&cfg, false, None, None), Ok(None));
        assert_eq!(check_proxy(&cfg, true, None, None), Ok(None));
    }

    #[test]
    fn a_blank_proxy_is_refused_not_read_as_none() {
        // An empty configuration variable must not open the tab on the host's network.
        let cfg = with_proxies(&["socks5://127.0.0.1:1080"]);
        for blank in ["", "  "] {
            for incognito in [true, false] {
                let error = check_proxy(&cfg, incognito, Some(blank), None).unwrap_err();
                assert!(error.starts_with("proxy is empty"), "{error}");
            }
        }
    }

    #[test]
    fn a_listed_proxy_opens_an_incognito_tab_through_it() {
        let cfg = with_proxies(&["socks5://127.0.0.1:1080", "http://proxy.example:3128"]);
        assert_eq!(
            check_proxy(&cfg, true, Some("SOCKS5://127.0.0.1"), None),
            Ok(Some(TabProxy {
                server: "socks5://127.0.0.1:1080".to_string(),
                bypass: None,
            }))
        );
        assert_eq!(
            check_proxy(
                &cfg,
                true,
                Some("http://proxy.example:3128"),
                Some("*.internal.example;10.0.0.0/8")
            ),
            Ok(Some(TabProxy {
                server: "http://proxy.example:3128".to_string(),
                bypass: Some("*.internal.example;10.0.0.0/8".to_string()),
            }))
        );
    }

    #[test]
    fn a_regular_tab_refuses_a_proxy() {
        let cfg = with_proxies(&["socks5://127.0.0.1:1080"]);
        let error = check_proxy(&cfg, false, Some("socks5://127.0.0.1:1080"), None).unwrap_err();
        assert!(error.contains("incognito: true"), "{error}");
    }

    #[test]
    fn proxies_are_refused_until_the_operator_lists_them() {
        let error = check_proxy(
            &WorkerConfig::default(),
            true,
            Some("socks5://127.0.0.1:1080"),
            None,
        )
        .unwrap_err();
        assert!(error.contains("allowed_proxies"), "{error}");

        let cfg = with_proxies(&["socks5://127.0.0.1:1080"]);
        for other in [
            "socks5://127.0.0.1:1081",
            "socks4://127.0.0.1:1080",
            "http://127.0.0.1:1080",
            "socks5://relay.example:1080",
        ] {
            let error = check_proxy(&cfg, true, Some(other), None).unwrap_err();
            assert!(
                error.contains("not in `allowed_proxies`"),
                "{other}: {error}"
            );
        }
    }

    #[test]
    fn a_proxy_with_credentials_is_refused_without_repeating_them() {
        let cfg = with_proxies(&["http://proxy.example:3128"]);
        let error = check_proxy(
            &cfg,
            true,
            Some("http://user:s3cret@proxy.example:3128"),
            None,
        )
        .unwrap_err();
        assert!(error.contains("credentials"), "{error}");
        assert!(!error.contains("s3cret"), "{error}");
    }

    #[test]
    fn bypass_needs_a_proxy_and_plain_text() {
        let cfg = with_proxies(&["socks5://127.0.0.1:1080"]);
        let error = check_proxy(&cfg, true, None, Some("*.example")).unwrap_err();
        assert!(error.contains("proxy_bypass"), "{error}");
        let error = check_proxy(
            &cfg,
            true,
            Some("socks5://127.0.0.1:1080"),
            Some("a.example\nb.example"),
        )
        .unwrap_err();
        assert!(error.contains("control characters"), "{error}");
    }

    #[test]
    fn other_engines_refuse_a_proxy() {
        let cfg = WorkerConfig {
            engine: BrowserEngine::Lightpanda,
            ..with_proxies(&["socks5://127.0.0.1:1080"])
        };
        let error = check_proxy(&cfg, true, Some("socks5://127.0.0.1:1080"), None).unwrap_err();
        assert!(error.contains("chromium engine"), "{error}");
    }
}
