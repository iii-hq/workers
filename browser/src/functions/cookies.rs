//! `browser::cookies::list` / `set` / `clear` — the session's cookies, the
//! way a browser's cookie manager and "import cookies" work. Import accepts a
//! parsed list (the console reads a JSON or Netscape file into it). List and
//! clear use the same scope, either the engine's default or explicit URLs.

use percent_encoding::percent_decode_str;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::{BrowserEngine, WorkerConfig, origin_policy_config_key_for, origin_policy_for};

/// One cookie as read from or written to the session. A subset of the CDP
/// cookie shape: what a person setting a cookie actually provides.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct CookieSpec {
    pub name: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// Whether the cookie is `domain`'s alone (true) or its subdomains' too
    /// (false). Without this a leading dot in `domain` says it: with one they
    /// get it, without one they don't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Seconds since the Unix epoch; omitted for a session cookie.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secure: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_only: Option<bool>,
    /// `Strict`, `Lax`, or `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_site: Option<String>,
}

/// Most URLs one `urls` list may name.
pub const MAX_URLS: usize = 32;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CookiesListInput {
    pub session_id: String,
    /// The http(s) URLs whose cookies to list: every cookie a request to one
    /// of them would send. Any URL the session could navigate to, on this
    /// site (another path or host) or another one (a sign-in provider).
    /// Partitioned cookies only in the current page's partition. Chromium
    /// only. Omitted: the cookies of the current page and its frames. At most
    /// 32; no credentials in them.
    #[serde(default, deserialize_with = "url_list")]
    #[schemars(length(min = 1, max = 32))]
    pub urls: Option<Vec<String>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CookiesListOutput {
    pub cookies: Vec<CookieSpec>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CookiesSetInput {
    pub session_id: String,
    /// Cookies to set. A cookie without a domain is scoped to the current
    /// page's URL.
    pub cookies: Vec<CookieSpec>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CookiesSetOutput {
    /// False when one of them can't be set; `refused` says which.
    pub ok: bool,
    /// How many cookies were set. Obscura drops a bad one without a word, so
    /// there it is how many were sent.
    pub count: usize,
    /// The places in `cookies` (from 0) of those that can't be set, such as a
    /// `__Host-` cookie with a path of its own or `SameSite=None` without
    /// `Secure`. The others are set all the same.
    pub refused: Vec<usize>,
}

/// Where a cookie to set belongs, as Chromium wants to be told.
#[derive(Debug, PartialEq, Eq)]
pub enum Place {
    /// One address: its host alone gets the cookie.
    Url(String),
    /// A domain with its subdomains.
    Domain(String),
    /// Nothing was said: the current page's address.
    Page,
}

/// A leading dot in `domain` decides whether subdomains get the cookie too, as
/// in Chromium, unless `host_only` says it. A host-only cookie goes by its
/// address, the one way that also fits a `__Host-` cookie. `None` for a
/// host-only cookie whose domain is no plain host.
pub fn place(cookie: &CookieSpec) -> Option<Place> {
    let Some(domain) = cookie.domain.as_deref() else {
        return Some(Place::Page);
    };
    match cookie.host_only {
        Some(true) => {}
        Some(false) if !domain.is_empty() && !domain.starts_with('.') => {
            return Some(Place::Domain(format!(".{domain}")));
        }
        _ => return Some(Place::Domain(domain.to_string())),
    }
    let host = domain.trim_start_matches('.');
    let scheme = if cookie.secure == Some(true) {
        "https"
    } else {
        "http"
    };
    let url = url::Url::parse(&format!("{scheme}://{host}/")).ok()?;
    // Nothing but a host: no path, port or user came along.
    let plain = format!("{scheme}://{}/", url.host_str()?);
    (url.as_str() == plain).then_some(Place::Url(plain))
}

/// Chromium answers yes to a `SameSite=None` cookie without `Secure` and then
/// drops it without a word. One without a domain is Secure by itself when the
/// page it goes to is https.
pub fn dropped_in_silence(cookie: &CookieSpec, page_url: &str) -> bool {
    let secure_by_page = cookie.domain.is_none() && page_url.starts_with("https:");
    cookie.secure != Some(true)
        && !secure_by_page
        && cookie
            .same_site
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("none"))
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CookiesClearInput {
    pub session_id: String,
    /// The http(s) URLs whose cookies to delete, as in
    /// `browser::cookies::list`: every cookie a request to one of them would
    /// send, on whichever site. Partitioned cookies only in the current
    /// page's partition. Chromium only. Omitted: the cookies of the current
    /// page and its frames. At most 32; no credentials in them.
    #[serde(default, deserialize_with = "url_list")]
    #[schemars(length(min = 1, max = 32))]
    pub urls: Option<Vec<String>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CookiesClearOutput {
    pub ok: bool,
}

/// Serde's type error can repeat a URL containing a token.
fn url_list<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<String>>, D::Error> {
    Option::<Vec<String>>::deserialize(deserializer)
        .map_err(|_| serde::de::Error::custom("urls must be a list of strings"))
}

/// Check a caller's `urls` before they reach `Network.getCookies`: a
/// non-empty list of at most [`MAX_URLS`] absolute http(s) URLs with a host
/// and no userinfo, each one a URL the session could navigate to
/// (`allowed_schemes`, and the origin policy's `access`), so `urls` reaches
/// no cookie a page of the session could not. Errors name the entry by index
/// with a fixed reason and never repeat any part of it, since a URL can carry
/// a token.
pub fn check_urls(
    config: &WorkerConfig,
    urls: Option<Vec<String>>,
) -> Result<Option<Vec<String>>, String> {
    let Some(urls) = urls else {
        return Ok(None);
    };
    if urls.is_empty() {
        return Err("urls must contain at least one URL".to_string());
    }
    if urls.len() > MAX_URLS {
        return Err(format!(
            "urls names {} URLs; at most {MAX_URLS} are accepted",
            urls.len()
        ));
    }
    urls.iter()
        .enumerate()
        .map(|(i, raw)| check_url(config, raw).map_err(|reason| format!("urls[{i}]: {reason}")))
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

/// The reasons are fixed text (and a config key name), never the URL's. The
/// `url` crate refuses an http(s) URL without a host, so a passing URL has one.
fn check_url(config: &WorkerConfig, raw: &str) -> Result<String, String> {
    let url = url::Url::parse(raw).map_err(|_| "not an absolute URL".to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("not an http(s) URL".to_string());
    }
    if !config.allowed_schemes.iter().any(|s| s == url.scheme()) {
        return Err("its scheme is not in allowed_schemes".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("credentials in a URL are not accepted".to_string());
    }
    if !origin_policy_for(config, url.as_str()).access {
        return Err(format!(
            "its origin is denied by {} (access)",
            origin_policy_config_key_for(config, url.as_str())
        ));
    }
    Ok(url.into())
}

/// `urls` needs Chromium. Obscura ignores the filter and answers with the
/// whole profile, so a clear for one URL would delete every cookie in it.
/// Lightpanda's cookies lack fields the CDP client requires.
pub fn check_engine(engine: BrowserEngine, urls: Option<&[String]>) -> Result<(), String> {
    if urls.is_none() || engine == BrowserEngine::Chromium {
        return Ok(());
    }
    Err(format!(
        "urls needs the chromium engine; this browser runs {}",
        engine.as_str()
    ))
}

/// Whether a request to one of `urls` could send a cookie with this domain and
/// path (RFC 6265, 5.1.3 and 5.1.4). An attached browser counts as Chromium
/// without proof, and an engine that ignores `urls` answers with every cookie it
/// has: this tells before any of them is listed or deleted. Paths are compared
/// decoded, since Chromium and the `url` crate escape different characters; an
/// escaped slash then counts as a slash, which only accepts more.
pub fn covered(urls: &[String], domain: &str, path: &str) -> bool {
    let path: Vec<u8> = percent_decode_str(path).collect();
    urls.iter()
        .filter_map(|raw| url::Url::parse(raw).ok())
        .any(|url| {
            let host = url.host_str().unwrap_or_default();
            let in_domain = match domain.strip_prefix('.') {
                Some(parent) => {
                    host == parent
                        || host
                            .strip_suffix(parent)
                            .is_some_and(|rest| rest.ends_with('.'))
                }
                None => host == domain,
            };
            let url_path: Vec<u8> = percent_decode_str(url.path()).collect();
            let on_path = url_path.strip_prefix(path.as_slice()).is_some_and(|rest| {
                rest.is_empty() || path.ends_with(b"/") || rest.starts_with(b"/")
            });
            in_domain && on_path
        })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::config::{OriginPolicy, OriginPolicyDecision};

    fn urls(list: &[&str]) -> Option<Vec<String>> {
        Some(list.iter().map(|s| s.to_string()).collect())
    }

    fn check(list: Option<Vec<String>>) -> Result<Option<Vec<String>>, String> {
        check_urls(&WorkerConfig::default(), list)
    }

    #[test]
    fn wrong_url_shapes_are_refused_without_their_values() {
        let url = "https://example.com/?token=hunter2";
        for raw in [
            serde_json::json!({ "session_id": "s", "urls": url }),
            serde_json::json!({ "session_id": "s", "urls": [url, 7] }),
        ] {
            for error in [
                serde_json::from_value::<CookiesListInput>(raw.clone()).unwrap_err(),
                serde_json::from_value::<CookiesClearInput>(raw).unwrap_err(),
            ] {
                assert_eq!(error.to_string(), "urls must be a list of strings");
            }
        }
    }

    #[test]
    fn list_and_clear_decode_optional_urls() {
        let url = "https://example.com/auth";
        for (raw, expected) in [
            (serde_json::json!({ "session_id": "s" }), None),
            (serde_json::json!({ "session_id": "s", "urls": null }), None),
            (
                serde_json::json!({ "session_id": "s", "urls": [url] }),
                urls(&[url]),
            ),
        ] {
            let list: CookiesListInput = serde_json::from_value(raw.clone()).unwrap();
            let clear: CookiesClearInput = serde_json::from_value(raw).unwrap();
            assert_eq!(list.urls, expected);
            assert_eq!(clear.urls, expected);
        }
    }

    #[test]
    fn a_host_only_cookie_goes_by_its_address() {
        let at = |domain: Option<&str>, host_only: Option<bool>, secure: bool| {
            place(&CookieSpec {
                name: "c".into(),
                value: "made-up".into(),
                domain: domain.map(Into::into),
                host_only,
                path: None,
                expires: None,
                secure: Some(secure),
                http_only: None,
                same_site: None,
            })
        };
        let url = |url: &str| Some(Place::Url(url.into()));
        let domain = |domain: &str| Some(Place::Domain(domain.into()));
        assert_eq!(
            at(Some("a.example.com"), Some(true), true),
            url("https://a.example.com/")
        );
        assert_eq!(
            at(Some("127.0.0.1"), Some(true), false),
            url("http://127.0.0.1/")
        );
        assert_eq!(at(Some("[::1]"), Some(true), false), url("http://[::1]/"));
        assert_eq!(at(Some("a.test"), None, true), domain("a.test"));
        assert_eq!(at(Some(".a.test"), None, true), domain(".a.test"));
        assert_eq!(at(Some(".a.test"), Some(false), true), domain(".a.test"));
        assert_eq!(at(Some("a.test"), Some(false), true), domain(".a.test"));
        assert_eq!(at(None, Some(true), true), Some(Place::Page));
        for odd in [
            "",
            "a.test/path",
            "a.test:81",
            "me@a.test",
            "a.test?x",
            "a b",
        ] {
            assert_eq!(at(Some(odd), Some(true), true), None, "{odd}");
        }
    }

    #[test]
    fn a_cookie_chromium_would_drop_in_silence_is_known() {
        let on = |domain: Option<&str>, page: &str, same_site: Option<&str>, secure| {
            let cookie = CookieSpec {
                name: "c".into(),
                value: "made-up".into(),
                domain: domain.map(Into::into),
                host_only: None,
                path: None,
                expires: None,
                secure,
                http_only: None,
                same_site: same_site.map(Into::into),
            };
            dropped_in_silence(&cookie, page)
        };
        let dropped = |same_site, secure| on(None, "http://a.test/", same_site, secure);
        assert!(!on(None, "https://a.test/", Some("None"), None));
        assert!(on(Some("a.test"), "https://a.test/", Some("None"), None));
        assert!(dropped(Some("None"), None) && dropped(Some("none"), Some(false)));
        assert!(!dropped(Some("None"), Some(true)));
        assert!(!dropped(Some("Lax"), Some(false)) && !dropped(None, None));
    }

    #[test]
    fn omitted_urls_mean_the_current_page() {
        assert_eq!(check(None), Ok(None));
    }

    #[test]
    fn http_and_https_urls_pass() {
        let checked = check(urls(&[
            "https://example.com/auth/refresh",
            "http://127.0.0.1:8080/",
            "https://api.example.com",
        ]))
        .expect("valid");
        assert_eq!(
            checked,
            urls(&[
                "https://example.com/auth/refresh",
                "http://127.0.0.1:8080/",
                "https://api.example.com/",
            ])
        );
    }

    #[test]
    fn an_empty_or_oversized_list_is_refused() {
        assert!(check(Some(Vec::new())).is_err());
        let many = vec!["https://example.com/".to_string(); MAX_URLS + 1];
        assert!(check(Some(many)).is_err());
        let most = vec!["https://example.com/".to_string(); MAX_URLS];
        assert!(check(Some(most)).is_ok());
    }

    #[test]
    fn only_chromium_takes_urls() {
        let url = ["https://example.com/?token=hunter2".to_string()];
        assert_eq!(check_engine(BrowserEngine::Chromium, Some(&url)), Ok(()));
        for engine in [BrowserEngine::Obscura, BrowserEngine::Lightpanda] {
            assert_eq!(check_engine(engine, None), Ok(()));
            let error = check_engine(engine, Some(&url)).expect_err(engine.as_str());
            assert!(error.contains(engine.as_str()), "{error}");
            assert!(!error.contains("hunter2"), "{error}");
        }
    }

    #[test]
    fn only_cookies_the_urls_would_send_are_covered() {
        let one = |url: &str, domain: &str, path: &str| covered(&[url.to_string()], domain, path);
        let app = "https://app.example.com/auth/refresh?x=1";
        for (domain, path) in [
            ("app.example.com", "/"),
            (".app.example.com", "/auth"),
            (".example.com", "/auth/"),
            (".example.com", "/auth/refresh"),
        ] {
            assert!(one(app, domain, path), "{domain} {path}");
        }
        for (domain, path) in [
            ("example.com", "/"),
            ("other.example.com", "/"),
            (".ample.com", "/"),
            (".other.test", "/"),
            ("app.example.com", "/aut"),
            ("app.example.com", "/auth/refresh/more"),
        ] {
            assert!(!one(app, domain, path), "{domain} {path}");
        }
        for (url, path) in [
            ("https://a.test/a|b/x", "/a%7Cb"),
            ("https://a.test/c%2ed/x", "/c.d"),
            ("https://a.test/c%2ed/x", "/c%2ed"),
            ("https://a.test/\u{e9}/x", "/%C3%A9"),
        ] {
            assert!(one(url, "a.test", path), "{url} {path}");
        }
        assert!(one("http://127.0.0.1:8080/", "127.0.0.1", "/"));
        assert!(one("http://[::1]:8080/", "[::1]", "/"));
        let both = ["https://a.test/".to_string(), "https://b.test/".to_string()];
        assert!(covered(&both, "b.test", "/"));
        assert!(!covered(&[], "b.test", "/"));
    }

    /// The schema's `maxItems` is a literal (schemars takes no constant);
    /// keep it on [`MAX_URLS`].
    #[test]
    fn the_schema_bound_is_max_urls() {
        for schema in [
            serde_json::to_value(schemars::schema_for!(CookiesListInput)),
            serde_json::to_value(schemars::schema_for!(CookiesClearInput)),
        ] {
            let schema = schema.expect("schema");
            assert_eq!(
                schema["properties"]["urls"]["maxItems"], MAX_URLS,
                "{schema}"
            );
        }
    }

    #[test]
    fn other_schemes_and_bad_urls_are_refused() {
        for bad in [
            "file:///etc/passwd",
            "chrome://settings",
            "javascript:alert(1)",
            "data:text/plain,x",
            "/relative/path",
            "not a url",
        ] {
            assert!(check(urls(&[bad])).is_err(), "{bad} passed");
        }
    }

    /// Errors name the entry, never any of its text: a URL can carry a token,
    /// and a scheme-less `user:token@host` parses with `user` as its scheme.
    #[test]
    fn errors_never_repeat_the_url() {
        for bad in [
            "https://user:hunter2@example.com/",
            "https://hunter2@example.com/",
            "ftp://example.com/hunter2",
            "hunter2:pw@example.com",
            "https://[hunter2/",
        ] {
            let err = check(urls(&["https://example.com/", bad])).expect_err(bad);
            assert!(err.starts_with("urls[1]: "), "{err}");
            assert!(!err.contains("hunter2"), "{err}");
        }
    }

    /// A URL the session may not navigate to is refused.
    #[test]
    fn the_navigation_policy_applies() {
        let deny = OriginPolicy {
            access: Some(OriginPolicyDecision::Deny),
            ..OriginPolicy::default()
        };
        let config = WorkerConfig {
            origin_policies: Some(BTreeMap::from([("accounts.example.com".to_string(), deny)])),
            ..WorkerConfig::default()
        };
        assert!(check_urls(&config, urls(&["https://app.example.com/"])).is_ok());
        let err = check_urls(&config, urls(&["https://accounts.example.com/x"]))
            .expect_err("denied origin");
        assert_eq!(
            err,
            "urls[0]: its origin is denied by origin_policies (access)"
        );

        let https_only = WorkerConfig {
            allowed_schemes: vec!["https".to_string()],
            ..WorkerConfig::default()
        };
        assert!(check_urls(&https_only, urls(&["https://example.com/"])).is_ok());
        assert!(check_urls(&https_only, urls(&["http://example.com/"])).is_err());
    }
}
