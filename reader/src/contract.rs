//! The page reader contract: what `web` asks, and what the reader answers (`web/contracts/page-reader`).
use std::collections::BTreeMap;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::failure::Failure;
use crate::read::Read;
use crate::text;

/// The headers `web` hands on. Any other may be a key for the site, and its text must not be kept for others.
const NEGOTIATION: [&str; 3] = ["accept", "accept-language", "user-agent"];

/// The reader answers this much before the time `web` gave it is up.
const ANSWER_EARLY: Duration = Duration::from_millis(200);

/// What it says of a read takes at most this part of `max_bytes`; the text comes first.
const ACCOUNT_SHARE: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Markdown,
    Text,
}

/// What `web` asks. Unknown fields are let through. No `Debug`: the link would show.
#[derive(Deserialize, JsonSchema)]
pub struct Request {
    /// The link, as `web` checked it.
    pub url: String,
    /// The form of the text.
    pub format: Format,
    /// `GET`, or left out.
    #[serde(default)]
    pub method: Option<String>,
    /// Only `accept`, `accept-language` and `user-agent`.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// How long the caller waits for this answer.
    pub timeout_ms: u64,
    /// The length of the window, in bytes.
    pub max_bytes: u64,
    /// Where the window starts, in bytes of the reader's own text.
    #[serde(default)]
    pub offset: u64,
    /// Read again rather than answer from what was kept. Counts for a first window only.
    #[serde(default)]
    pub fresh: bool,
}

impl Request {
    /// `None` when the request isn't one. Serde's own words would quote it.
    pub fn parse(payload: Value) -> Option<Self> {
        serde_json::from_value::<Self>(payload)
            .ok()
            .filter(|request| request.max_bytes > 0 && request.authority().is_some())
    }

    /// Whether this is a request `web` would make. The reader passes others: a text read with somebody's key or
    /// password must not be kept.
    pub fn is_plain(&self) -> bool {
        self.method.as_deref().is_none_or(|method| method == "GET")
            && self
                .headers
                .keys()
                .all(|name| NEGOTIATION.contains(&name.to_ascii_lowercase().as_str()))
            && self.authority().is_some_and(|host| !host.contains('@'))
    }

    fn authority(&self) -> Option<&str> {
        let rest = self
            .url
            .strip_prefix("https://")
            .or_else(|| self.url.strip_prefix("http://"))?;
        rest.split(['/', '?', '#', '\\'])
            .next()
            .filter(|host| !host.is_empty())
    }

    pub fn wants_fresh(&self) -> bool {
        self.fresh && self.offset == 0
    }

    pub fn patience(&self) -> Duration {
        Duration::from_millis(self.timeout_ms).saturating_sub(ANSWER_EARLY)
    }

    pub fn window(&self) -> Window {
        Window {
            format: self.format,
            offset: self.offset,
            max_bytes: self.max_bytes,
        }
    }
}

/// What one caller wants of a text.
#[derive(Clone, Copy, Debug)]
pub struct Window {
    pub format: Format,
    pub offset: u64,
    pub max_bytes: u64,
}

/// What the reader says of its read.
#[derive(Clone, Serialize, JsonSchema)]
pub struct Account {
    /// `pdf` or `document`.
    pub kind: &'static str,
    /// `false`: something of the original is missing, and `warnings` says what.
    pub complete: bool,
    pub warnings: Vec<String>,
}

/// One of four answers: a text, `timeout` (still reading), a failure with its own code, or a pass.
#[derive(Default, Serialize, JsonSchema)]
pub struct Reply {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    /// `true`: `web` reads this link as well by itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pass: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The site's status.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_text: Option<String>,
    /// The window of the text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transformed: Option<Format>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_truncated: Option<bool>,
    /// Where the next window starts, while the text goes on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub redirect_chain: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reader: Option<Account>,
}

impl Reply {
    pub fn pass() -> Self {
        Self {
            pass: Some(true),
            ..Self::default()
        }
    }

    pub fn failed(failure: Failure) -> Self {
        Self {
            ok: Some(false),
            error: Some(failure.code.to_owned()),
            message: Some(failure.message),
            ..Self::default()
        }
    }

    /// The only answer that binds the reader: the read goes on, and the next call for the link joins it.
    pub fn still_reading() -> Self {
        Self {
            ok: Some(false),
            error: Some("timeout".to_owned()),
            message: Some(
                "This link takes longer to read, and the read goes on. Call again with the same url."
                    .to_owned(),
            ),
            ..Self::default()
        }
    }

    pub fn text(read: &Read, window: Window) -> Self {
        let plain;
        let (whole, content_type) = match window.format {
            Format::Markdown => (read.markdown.as_str(), "text/markdown"),
            Format::Text => {
                plain = text::plain(&read.markdown);
                (plain.as_str(), "text/plain")
            }
        };
        let room = room_for_text(&read.account, window.max_bytes);
        let (body, next) = window_of(whole, window.offset, room);
        Self {
            ok: Some(true),
            status: Some(read.status),
            status_text: Some(read.status_text.clone()),
            body: Some(body.to_owned()),
            content_type: Some(content_type.to_owned()),
            transformed: Some(window.format),
            bytes_truncated: Some(next.is_some()),
            next_offset: next,
            redirect_chain: read.redirect_chain.clone(),
            final_url: read.final_url.clone(),
            reader: Some(read.account.clone()),
            ..Self::default()
        }
    }
}

/// `web` drops the account when text and account don't fit `max_bytes` together, and with it the pages that need OCR.
/// So the text leaves room for it, unless the window is too small for that.
fn room_for_text(account: &Account, max_bytes: u64) -> usize {
    let most = usize::try_from(max_bytes).unwrap_or(usize::MAX);
    match serde_json::to_string(account) {
        Ok(account) if account.len() <= most / ACCOUNT_SHARE => most - account.len(),
        _ => most,
    }
}

/// The window of `len` bytes at `offset`, both ends between two characters, and where the next one starts while the
/// text goes on. It holds at least one whole character, so that every window moves on. The same rule as web's own
/// (`web/src/fetch.rs`, `window_of`).
fn window_of(text: &str, offset: u64, len: usize) -> (&str, Option<u64>) {
    let mut start = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(text.len());
    while !text.is_char_boundary(start) {
        start += 1;
    }
    let mut end = start.saturating_add(len).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if end == start
        && let Some(first) = text[start..].chars().next()
    {
        end += first.len_utf8();
    }
    (&text[start..end], (end < text.len()).then_some(end as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(more: Value) -> Option<Request> {
        let mut payload = json!({
            "url": "https://example.org/a", "format": "markdown", "method": "GET",
            "timeout_ms": 1000, "max_bytes": 512,
        });
        payload
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        Request::parse(payload)
    }

    fn read(markdown: &str, warnings: &[&str]) -> Read {
        Read {
            markdown: markdown.to_owned(),
            status: 200,
            status_text: "OK".to_owned(),
            redirect_chain: Vec::new(),
            final_url: None,
            account: Account {
                kind: "pdf",
                complete: warnings.is_empty(),
                warnings: warnings.iter().map(|&warning| warning.to_owned()).collect(),
            },
        }
    }

    #[test]
    fn only_what_web_would_ask_is_read() {
        assert!(request(json!({})).unwrap().is_plain());
        assert!(
            request(json!({ "headers": { "Accept-Language": "de" } }))
                .unwrap()
                .is_plain()
        );
        for other in [
            json!({ "method": "POST" }),
            json!({ "headers": { "Authorization": "Bearer x" } }),
            json!({ "url": "https://me:secret@example.org/a" }),
        ] {
            assert!(!request(other.clone()).unwrap().is_plain(), "{other}");
        }
        for wrong in [
            json!({ "url": "file:///etc/passwd" }),
            json!({ "url": "https:///a" }),
            json!({ "max_bytes": 0 }),
            json!({ "format": "html" }),
            json!({ "offset": -1 }),
        ] {
            assert!(request(wrong.clone()).is_none(), "{wrong}");
        }
    }

    #[test]
    fn r9_fresh_counts_for_a_first_window_only() {
        assert!(request(json!({ "fresh": true })).unwrap().wants_fresh());
        assert!(
            request(json!({ "fresh": true, "offset": 0 }))
                .unwrap()
                .wants_fresh()
        );
        assert!(
            !request(json!({ "fresh": true, "offset": 8 }))
                .unwrap()
                .wants_fresh()
        );
    }

    #[test]
    fn r7_windows_are_cut_between_characters_and_put_together_give_the_text() {
        let text = "aé€😀 the end";
        for len in 1..=text.len() {
            let (mut all, mut offset) = (String::new(), 0);
            loop {
                let (part, next) = window_of(text, offset, len);
                assert!(part.len() <= len || part.chars().count() == 1);
                all.push_str(part);
                match next {
                    Some(next) => {
                        assert!(next > offset);
                        offset = next;
                    }
                    None => break,
                }
            }
            assert_eq!(all, text, "windows of {len}");
        }
        assert_eq!(window_of(text, 2, 2), ("€", Some(6)), "from inside é to €");
        assert_eq!(window_of(text, 999, 5), ("", None));
        assert_eq!(window_of("", 0, 5), ("", None));
    }

    #[test]
    fn r1_the_account_keeps_its_room_beside_the_text() {
        let read = read(&"x".repeat(5_000), &["Needs OCR: page 3."]);
        let window = |max_bytes| Window {
            format: Format::Markdown,
            offset: 0,
            max_bytes,
        };
        let reply = Reply::text(&read, window(1_000));
        let account = serde_json::to_string(&reply.reader).unwrap().len();
        let body = reply.body.unwrap();
        assert_eq!(body.len() + account, 1_000);
        assert_eq!(reply.next_offset, Some(body.len() as u64));
        // Too small for both: the text wins.
        assert_eq!(Reply::text(&read, window(20)).body.unwrap().len(), 20);
    }

    #[test]
    fn r8_the_reader_answers_before_its_time_is_up() {
        let patience = request(json!({ "timeout_ms": 1000 })).unwrap().patience();
        assert_eq!(patience, Duration::from_millis(800));
    }
}
