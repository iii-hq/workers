//! One read of one link: the bytes through `web::fetch`, then the worker that can read them.
use std::collections::BTreeMap;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::calls::{Caller, ask};
use crate::config::Settings;
use crate::contract::Account;
use crate::failure::Failure;
use crate::kinds::{self, Kind};
use crate::shelf::MOST_TEXT_BYTES;

pub const FETCH: &str = "web::fetch";
pub const PDF: &str = "pdf::to-markdown";
pub const DOCUMENT: &str = "document::to-markdown";

/// Enough to tell what a file is, and as much of a page as `web` reads at first.
const START_BYTES: u64 = 256 * 1024;
const START_MS: u64 = 30_000;
/// What `web` is given for each address on the way. Its own ceiling is 120 s at first.
const FETCH_MS: u64 = 110_000;
/// How long the reader waits for one worker's answer.
const CALL_MS: u64 = 150_000;

/// What `web` sends for a page when its caller names no header of its own (`web/src/convert.rs`). With others the site
/// could give the reader something else than `web`.
pub const WEBS_HEADERS: [(&str, &str); 3] = [
    ("user-agent", USER_AGENT),
    (
        "accept",
        "text/markdown;q=1.0, text/x-markdown;q=0.9, text/plain;q=0.8, text/html;q=0.7, */*;q=0.1",
    ),
    ("accept-language", "en-US,en;q=0.9"),
];
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";

/// `web` withholds a text whose way there is longer than this, or has a longer address in it.
const MOST_REDIRECTS: usize = 20;
const MOST_URL_CHARS: usize = 2_048;

/// The most characters of a warning that `web` passes on.
const MOST_WARNING_CHARS: usize = 1_024;

pub struct Link {
    pub url: String,
    pub headers: BTreeMap<String, String>,
}

/// A text, as it is kept: every window and both formats come from it. No `Debug`, so that no log can show it.
pub struct Read {
    pub markdown: String,
    pub status: u16,
    pub status_text: String,
    pub redirect_chain: Vec<String>,
    pub final_url: Option<String>,
    pub account: Account,
}

#[derive(Clone)]
pub enum Found {
    Text(Arc<Read>),
    /// `web` reads this link as well by itself.
    Pass,
}

pub type Outcome = Result<Found, Failure>;

/// What the reader uses of `web::fetch`'s answer.
#[derive(Deserialize)]
struct Fetched {
    ok: bool,
    #[serde(default)]
    error: String,
    #[serde(default)]
    status: u16,
    #[serde(default)]
    status_text: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    body: String,
    #[serde(default)]
    response_format: String,
    #[serde(default)]
    bytes_truncated: bool,
    #[serde(default)]
    redirect_chain: Vec<String>,
    #[serde(default)]
    final_url: Option<String>,
}

/// What the reader uses of `pdf::to-markdown`'s and `document::to-markdown`'s answer.
#[derive(Deserialize)]
struct Converted {
    body: Body,
    #[serde(default)]
    pages_needing_ocr: Vec<u32>,
    #[serde(default)]
    has_encoding_issues: bool,
}

#[derive(Deserialize)]
struct Body {
    text: String,
    #[serde(default)]
    truncated: bool,
}

/// A text and what is missing of it.
struct Text {
    kind: &'static str,
    markdown: String,
    missing: Vec<String>,
}

/// A link as `web` answered it.
struct Opened {
    fetched: Fetched,
    kind: Kind,
    /// It may be a file for `pdf` or `document`.
    is_file: bool,
    size: usize,
    /// In Base64.
    file: String,
}

/// `turns` limits how many files are fetched whole and converted at a time: each is in memory several times over.
pub async fn read(
    workers: &dyn Caller,
    link: Link,
    settings: Settings,
    turns: &Semaphore,
) -> Outcome {
    let limit = settings.max_download_bytes;
    // The start first: `web` fetches an ordinary page itself afterwards, so it should cost little here.
    let Some(mut opened) = open(workers, &link, START_BYTES.min(limit), START_MS).await? else {
        return Ok(Found::Pass);
    };
    if !opened.is_file {
        return Ok(Found::Pass);
    }
    let _turn = turns.acquire().await;
    if opened.fetched.bytes_truncated && limit > START_BYTES {
        match open(workers, &link, limit, FETCH_MS).await? {
            Some(whole) => opened = whole,
            None => return Ok(Found::Pass),
        }
    }
    let (kind, function) = match opened.kind {
        _ if opened.fetched.bytes_truncated => {
            return Err(Failure::too_large(opened.size, limit));
        }
        Kind::Pdf => ("pdf", PDF),
        Kind::Document => ("document", DOCUMENT),
        Kind::Other => return Ok(Found::Pass),
    };
    let text = convert(workers, kind, function, opened.file).await?;
    keep(opened.fetched, text)
}

/// The first `max_bytes` of a link, and what they are. `None`: `web` does better alone.
async fn open(
    workers: &dyn Caller,
    link: &Link,
    max_bytes: u64,
    timeout_ms: u64,
) -> Result<Option<Opened>, Failure> {
    let mut fetched = fetch(workers, link, max_bytes, timeout_ms).await?;
    // A site that checks for a browser first: `web` has its own second try for it.
    if fetched.headers.get("cf-mitigated").map(String::as_str) == Some("challenge") {
        return Ok(None);
    }
    if let Some(refusal) = Failure::refusal(fetched.status) {
        return Err(refusal);
    }
    if !(200..300).contains(&fetched.status) {
        return Ok(None);
    }
    let file = std::mem::take(&mut fetched.body);
    let content_type = media_type(&fetched.headers);
    // Off the runtime: a large file takes a while to look through.
    let looked = tokio::task::spawn_blocking(move || {
        let bytes = BASE64.decode(&file).ok()?;
        let kind = kinds::of(&bytes, &content_type);
        let is_file = matches!(kind, Kind::Pdf | Kind::Document) || kinds::is_ole(&bytes);
        Some((kind, is_file, bytes.len(), file))
    });
    let (kind, is_file, size, file) = looked
        .await
        .map_err(|_| Failure::internal())?
        .ok_or_else(|| Failure::odd_answer("web"))?;
    Ok(Some(Opened {
        fetched,
        kind,
        is_file,
        size,
        file,
    }))
}

/// The bytes. Without `format`, so `web` answers them itself and never asks a page reader about them.
async fn fetch(
    workers: &dyn Caller,
    link: &Link,
    max_bytes: u64,
    timeout_ms: u64,
) -> Result<Fetched, Failure> {
    let mut headers = link.headers.clone();
    for (name, value) in WEBS_HEADERS {
        if !headers.keys().any(|own| own.eq_ignore_ascii_case(name)) {
            headers.insert(name.to_owned(), value.to_owned());
        }
    }
    let request = json!({
        "url": link.url,
        "method": "GET",
        "headers": headers,
        "response_format": "base64",
        "max_bytes": max_bytes,
        "timeout_ms": timeout_ms,
    });
    let fetched: Fetched = ask(workers, FETCH, request, CALL_MS).await?;
    if !fetched.ok {
        return Err(Failure::not_fetched(&fetched.error));
    }
    if fetched.response_format != "base64" {
        return Err(Failure::odd_answer("web"));
    }
    Ok(fetched)
}

/// The bare media type, in lower case.
fn media_type(headers: &BTreeMap<String, String>) -> String {
    headers
        .get("content-type")
        .and_then(|value| value.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// `file` is the file in Base64, as `web` answered it.
async fn convert(
    workers: &dyn Caller,
    kind: &'static str,
    function: &'static str,
    file: String,
) -> Result<Text, Failure> {
    // 0: the whole text.
    let mut request = json!({ "max_chars": 0 });
    request["bytes_base64"] = Value::String(file);
    let converted: Converted = ask(workers, function, request, CALL_MS).await?;
    let pages = page_list(&converted.pages_needing_ocr);
    if converted.body.text.trim().is_empty() {
        return Err(Failure::no_text(if pages.is_empty() {
            "This file has no text."
        } else {
            "This file has no text, only pictures of its pages. They need OCR."
        }));
    }
    let mut missing = Vec::new();
    if !pages.is_empty() {
        missing.push(format!(
            "These pages need OCR, their text is missing or incomplete: {pages}"
        ));
    }
    if converted.has_encoding_issues {
        missing.push("Some of the text could not be decoded.".to_owned());
    }
    if converted.body.truncated {
        missing.push("The text stops before the end of the file.".to_owned());
    }
    Ok(Text {
        kind,
        markdown: converted.body.text,
        missing,
    })
}

/// `1, 4-6, 9`. Cut where a warning ends.
fn page_list(pages: &[u32]) -> String {
    let mut pages = pages.to_vec();
    pages.sort_unstable();
    pages.dedup();
    let mut list = String::new();
    for run in pages.chunk_by(|a, b| a + 1 == *b) {
        if list.len() > MOST_WARNING_CHARS - 100 {
            list.push_str(" and more");
            break;
        }
        if !list.is_empty() {
            list.push_str(", ");
        }
        list.push_str(&match run {
            [first, .., last] => format!("{first}-{last}"),
            _ => run[0].to_string(),
        });
    }
    list
}

fn keep(fetched: Fetched, text: Text) -> Outcome {
    if text.markdown.len() > MOST_TEXT_BYTES {
        return Err(Failure::new(
            "too_large",
            "The text of this file is too large to keep.",
        ));
    }
    let mut account = Account {
        kind: text.kind,
        complete: text.missing.is_empty(),
        warnings: text.missing,
    };
    let too_long = |url: &String| url.chars().nth(MOST_URL_CHARS).is_some();
    let (mut redirect_chain, mut final_url) = (fetched.redirect_chain, fetched.final_url);
    if redirect_chain.len() > MOST_REDIRECTS
        || redirect_chain.iter().chain(&final_url).any(too_long)
    {
        (redirect_chain, final_url) = (Vec::new(), None);
        account
            .warnings
            .push("The link redirects to an address too long to report.".to_owned());
    }
    Ok(Found::Text(Arc::new(Read {
        markdown: text.markdown,
        status: fetched.status,
        status_text: fetched.status_text,
        redirect_chain,
        final_url,
        account,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r1_pages_are_listed_in_short() {
        assert_eq!(page_list(&[]), "");
        assert_eq!(page_list(&[3]), "3");
        assert_eq!(page_list(&[9, 1, 4, 5, 6, 5]), "1, 4-6, 9");
        assert_eq!(page_list(&[u32::MAX, 0]), "0, 4294967295");
        let odd: Vec<u32> = (0..100_000).map(|page| page * 2).collect();
        let list = page_list(&odd);
        assert!(list.len() < MOST_WARNING_CHARS - 70 && list.ends_with("and more"));
    }

    #[test]
    fn r3_the_content_type_is_read_without_its_parameters() {
        let headers = |value: &str| BTreeMap::from([("content-type".to_owned(), value.to_owned())]);
        assert_eq!(
            media_type(&headers("Text/HTML; charset=utf-8")),
            "text/html"
        );
        assert_eq!(media_type(&BTreeMap::new()), "");
    }
}
