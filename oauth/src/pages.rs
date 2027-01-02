//! What the browser sees on iii's http worker: a redirect to the provider, and a page at the end. Every text is fixed;
//! nothing of an address reaches a page.
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Serialize;

use crate::secret::Secret;
use crate::sign_in::{LIFE, Opened, cookie_name};

pub const START_PATH: &str = "/oauth/start";
pub const CALLBACK_PATH: &str = "/oauth/callback";

const PAGE: &str = include_str!("page.html");
const CONFIRM_PAGE: &str = include_str!("confirm.html");

/// The reply the http worker sends as it is. No `Debug`: it carries the cookie.
#[derive(Serialize, JsonSchema)]
pub struct HttpReply {
    pub status_code: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

/// How a sign-in ended, for the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Done,
    /// The provider gave fewer rights than asked for.
    DoneWithLess,
    Declined,
    /// Cancelled, or another one was started, while this one was under way.
    Stopped,
    Failed,
    /// No sign-in belongs to this address in this browser.
    Unknown,
}

impl Ending {
    pub const ALL: [Self; 6] = [
        Self::Done,
        Self::DoneWithLess,
        Self::Declined,
        Self::Stopped,
        Self::Failed,
        Self::Unknown,
    ];

    /// The heading, and what to know.
    pub fn texts(self) -> (&'static str, &'static str) {
        match self {
            Self::Done => (
                "Signed in",
                "iii has the access it asked for. You can close this page.",
            ),
            Self::DoneWithLess => (
                "Signed in, with less access",
                "You are signed in, but the provider granted less than iii asked for, so some things may not work. You can close this page.",
            ),
            Self::Declined => (
                "Not signed in",
                "Access was declined at the provider, so nothing has changed. You can close this page.",
            ),
            Self::Stopped => (
                "Not signed in",
                "This sign-in was cancelled, or a newer one was started. Nothing has changed. You can close this page.",
            ),
            Self::Failed => (
                "The sign-in did not work",
                "Nothing has changed. You can close this page and start the sign-in again in iii.",
            ),
            Self::Unknown => (
                "This link no longer works",
                "A sign-in link works once, for ten minutes, and only in the browser that opened it. You can close this page and start the sign-in again in iii.",
            ),
        }
    }
}

fn headers(more: impl IntoIterator<Item = (&'static str, String)>) -> BTreeMap<String, String> {
    // The address of the way back has a code in it: it goes to no other site and into no cache.
    let fixed = [
        ("cache-control", "no-store".to_owned()),
        ("content-type", "text/html; charset=utf-8".to_owned()),
        (
            "content-security-policy",
            "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'".to_owned(),
        ),
        ("referrer-policy", "no-referrer".to_owned()),
        ("x-content-type-options", "nosniff".to_owned()),
    ];
    fixed
        .into_iter()
        .chain(more)
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
}

/// The cookie counts on the way back only. `public_url` tells whether the browser comes over https.
fn cookie(public_url: &str, provider: &str, name: &str, value: &str, seconds: u64) -> String {
    let secure = match public_url.starts_with("https://") {
        true => "; Secure",
        false => "",
    };
    format!(
        "{name}={value}; Path={CALLBACK_PATH}/{provider}; Max-Age={seconds}; HttpOnly; SameSite=Lax{secure}"
    )
}

/// On to the provider, with the cookie. When a worker asked for the sign-in, the person first sees which one and where
/// it goes.
pub fn go_on(public_url: &str, opened: &Opened) -> HttpReply {
    let cookie = cookie(
        public_url,
        &opened.provider,
        &opened.cookie_name,
        opened.cookie.expose(),
        LIFE.as_secs(),
    );
    if let Some(worker) = &opened.asked_by {
        let host = opened.url.host_str().unwrap_or_default();
        return HttpReply {
            status_code: 200,
            headers: headers([("set-cookie", cookie)]),
            body: CONFIRM_PAGE
                .replace("{{host}}", &escaped(host))
                .replace("{{address}}", &escaped(opened.url.as_str()))
                .replace("{{worker}}", &escaped(worker)),
        };
    }
    HttpReply {
        status_code: 303,
        headers: headers([("location", opened.url.to_string()), ("set-cookie", cookie)]),
        body: String::new(),
    }
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn ending(ending: Ending) -> HttpReply {
    let (heading, next_step) = ending.texts();
    HttpReply {
        status_code: 200,
        headers: headers([]),
        body: PAGE
            .replace("{{heading}}", heading)
            .replace("{{next_step}}", next_step),
    }
}

/// The same, and the cookie of the sign-in `id` is gone.
pub fn ending_of(public_url: &str, provider: &str, id: &str, how: Ending) -> HttpReply {
    let mut reply = ending(how);
    reply.headers.insert(
        "set-cookie".to_owned(),
        cookie(public_url, provider, &cookie_name(id), "", 0),
    );
    reply
}

/// The value of the cookie `name` in a `Cookie` header.
pub fn cookie_in(header: &Secret, name: &str) -> Option<String> {
    header.expose().split(';').find_map(|pair| {
        let (own, value) = pair.trim().split_once('=')?;
        (own == name).then(|| value.to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use url::Url;

    fn opened() -> Opened {
        Opened {
            url: Url::parse("https://as.example/authorize?state=s&nonce=n").unwrap(),
            provider: "google".into(),
            cookie_name: "iii_oauth_1".into(),
            cookie: Secret::new("c00kie"),
            asked_by: None,
        }
    }

    #[test]
    fn a_sign_in_a_worker_asked_for_shows_the_provider_first() {
        let mut opened = opened();
        opened.asked_by = Some("identity-<oidc>".into());
        let reply = go_on("http://127.0.0.1:3111", &opened);
        assert_eq!(reply.status_code, 200);
        assert!(!reply.headers.contains_key("location"));
        assert!(reply.headers["set-cookie"].starts_with("iii_oauth_1=c00kie;"));
        let page = reply.body;
        assert!(page.contains("<h1>as.example</h1>"), "{page}");
        assert!(page.contains("<b>identity-&lt;oidc&gt;</b>"), "{page}");
        let link = "href=\"https://as.example/authorize?state=s&amp;nonce=n\"";
        assert!(page.contains(link), "{page}");
        assert!(!page.contains("{{") && !page.to_lowercase().contains("<script"));
    }

    #[test]
    fn o9_the_cookie_is_for_the_way_back_only() {
        let reply = go_on("http://127.0.0.1:3111", &opened());
        assert_eq!(reply.status_code, 303);
        assert_eq!(
            reply.headers["location"],
            "https://as.example/authorize?state=s&nonce=n"
        );
        assert_eq!(
            reply.headers["set-cookie"],
            "iii_oauth_1=c00kie; Path=/oauth/callback/google; Max-Age=600; HttpOnly; SameSite=Lax"
        );
        let reply = go_on("https://iii.example", &opened());
        assert!(reply.headers["set-cookie"].ends_with("; Secure"));
        let gone = ending_of("https://iii.example", "google", "1", Ending::Done);
        assert!(
            gone.headers["set-cookie"]
                .starts_with("iii_oauth_1=; Path=/oauth/callback/google; Max-Age=0;")
        );
    }

    #[test]
    fn a_cookie_is_found_by_its_whole_name() {
        let header = Secret::new("a=1; iii_oauth_1=x=y;iii_oauth_12=z");
        assert_eq!(cookie_in(&header, "iii_oauth_1").as_deref(), Some("x=y"));
        assert_eq!(cookie_in(&header, "iii_oauth_12").as_deref(), Some("z"));
        assert_eq!(cookie_in(&header, "oauth_1"), None);
        assert_eq!(cookie_in(&Secret::new(""), "a"), None);
    }

    #[test]
    fn o19_the_page_says_what_happened_and_that_it_can_be_closed() {
        for how in Ending::ALL {
            let page = ending(how);
            let (heading, next_step) = how.texts();
            assert_eq!(page.status_code, 200);
            assert!(
                page.body.contains(&format!("<h1>{heading}</h1>")),
                "{how:?}"
            );
            assert!(
                page.body.contains(&format!("<p>{next_step}</p>")),
                "{how:?}"
            );
            assert!(next_step.contains("You can close this page"), "{how:?}");
            assert!(!page.body.contains("{{"), "{how:?}");
            assert_eq!(page.headers["cache-control"], "no-store");
            assert_eq!(page.headers["referrer-policy"], "no-referrer");
            assert!(!page.body.to_lowercase().contains("<script"), "{how:?}");
        }
    }
}
