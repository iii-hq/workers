//! `slack::files::download`: `files.info` for the file's `url_private_download`,
//! then a GET of it with the token. Slack warns that a file's URL can point
//! anywhere (a remote file's does), so the token is sent only to Slack's own file
//! host for the API root in use: `files.slack.com` for `slack.com`, and the same
//! origin for a loopback stand-in. GovSlack's file host is not documented, so a
//! GovSlack workspace's downloads are refused rather than guessed. Redirects are
//! followed by hand: within that origin with the token; to another https host
//! of Slack's (`slack.com`, `*.slack.com`, `*.slack-edge.com`) without it, since
//! Slack is reported to answer downloads with a 302 to `files-origin.slack.com`;
//! anywhere else not at all. A file above the size limit is refused without
//! reading past it.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use reqwest::Url;
use reqwest::header::{CONTENT_TYPE, LOCATION};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clients::slack::{self, Route};
use crate::config::is_loopback;
use crate::deps::Deps;

/// Hops followed after the first request.
const MAX_REDIRECTS: usize = 5;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DownloadReq {
    /// File id, e.g. `F0123ABC`.
    pub file: String,
    /// The configured Slack workspace the file is in (a name from `workspaces`,
    /// or `default`). Absent means the default workspace.
    #[serde(default)]
    pub workspace: Option<String>,
    /// Download with the configured user token (`xoxp-`), as that person, instead
    /// of the bot. Default false; with no `bot_token` the user token is used.
    #[serde(default)]
    pub use_user_token: bool,
    /// Refuse a file larger than this many bytes. Defaults to, and cannot exceed,
    /// the `max_download_bytes` setting.
    #[serde(default)]
    pub max_bytes: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DownloadResponse {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mimetype: Option<String>,
    /// Bytes downloaded.
    pub size: u64,
    pub content_base64: String,
}

fn fail(message: impl std::fmt::Display) -> Error {
    Error::Handler(format!("files.download: {message}"))
}

/// The only origin a download may send the token to, for an API root.
pub fn file_origin(api_base: &str) -> Result<Url, String> {
    let base = Url::parse(api_base).map_err(|e| format!("api_base_url is not a URL ({e})"))?;
    let host = base.host_str().unwrap_or_default();
    if is_loopback(host) {
        let mut origin = base.clone();
        origin.set_path("/");
        return Ok(origin);
    }
    match (base.scheme(), host) {
        ("https", "slack.com") => Ok(Url::parse("https://files.slack.com/").expect("valid")),
        ("https", "slack-gov.com") => Err(
            "GovSlack's file host is not documented, so downloads from a slack-gov.com workspace are refused rather than sending the token to a guessed host"
                .into(),
        ),
        _ => Err(format!(
            "no known Slack file host for API host {host}; downloads are refused"
        )),
    }
}

/// What a download does with the target of a redirect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hop {
    /// The token's own origin: follow, with the token.
    WithToken,
    /// Another https host of Slack's: follow, without any credential.
    WithoutToken,
    /// Anything else: stop.
    Refuse,
}

/// The rule for a redirect from a download. The token goes only to `origin`, and
/// only while it has not been dropped (`token_kept`): once a hop has left the
/// origin, the rest of the chain goes without it. Another host is followed only
/// over https on the default port when it is `slack.com`, `*.slack.com` or
/// `*.slack-edge.com`.
pub fn redirect_hop(url: &Url, origin: &Url, token_kept: bool) -> Hop {
    if same_origin(url, origin) {
        return if token_kept {
            Hop::WithToken
        } else {
            Hop::WithoutToken
        };
    }
    let slack_host = url.domain().is_some_and(|d| {
        d == "slack.com" || d.ends_with(".slack.com") || d.ends_with(".slack-edge.com")
    });
    if url.scheme() == "https" && url.port().is_none() && slack_host {
        Hop::WithoutToken
    } else {
        Hop::Refuse
    }
}

/// The GET of one hop: the bearer token only when `token` is given, and no other
/// credential (the download client keeps no cookies and sets no default headers).
pub fn hop_request(
    client: &reqwest::Client,
    url: Url,
    token: Option<&str>,
    timeout_ms: u64,
) -> Result<reqwest::Request, reqwest::Error> {
    let request = client
        .get(url)
        .timeout(Duration::from_millis(timeout_ms.max(1000)));
    match token {
        Some(token) => request.bearer_auth(token),
        None => request,
    }
    .build()
}

/// Whether an HTML answer is Slack's sign-in page rather than the file. Slack
/// answers a token it will not honour (expired, revoked, no `files:read`) with
/// its sign-in page, sometimes after redirecting away from the file. That is
/// told apart without trusting the file's mimetype alone: HTML that arrived at
/// a URL that is no longer the file (the chain left the file's path, and the
/// final path is not a `/files-pri/` file path) is the sign-in page, whatever
/// the file is; HTML for a file that is not HTML is too. A real HTML file,
/// served at its own path (or another `/files-pri/` path), is kept.
pub fn looks_like_sign_in(
    content_type: Option<&str>,
    file_is_html: bool,
    first: &Url,
    last: &Url,
) -> bool {
    let html = content_type.is_some_and(|t| t.trim_start().starts_with("text/html"));
    let left_the_file = last.path() != first.path() && !last.path().contains("/files-pri/");
    html && (left_the_file || !file_is_html)
}

/// When `files.info` states the file's size, the body must be exactly that long,
/// whatever its type. A heuristic, not a proof: it does not depend on how Slack
/// answers a token it will not honour, and refuses a sign-in page served at the
/// file's own path unless that page happens to have the file's exact length.
/// Without a stated size there is nothing to compare.
pub fn check_size(expected: Option<u64>, got: u64) -> Result<(), Error> {
    match expected {
        Some(expected) if expected != got => Err(fail(format!(
            "the download is not the file (got {got} bytes, expected {expected}); it may be Slack's sign-in page: reconnect the workspace or check the token's files:read scope"
        ))),
        _ => Ok(()),
    }
}

/// Whether the exact-size check applies to a file of this `files.info` `mode`:
/// an uploaded file (`hosted`, or no mode given) downloads as the bytes `size`
/// counts; Slack's own kinds (snippets, posts, canvases) may download in another
/// form, so only the byte cap applies to them.
pub fn size_is_exact(mode: Option<&str>) -> bool {
    matches!(mode, None | Some("hosted"))
}

/// Whether `url` is on `allowed`'s origin (same scheme, host and port).
pub fn same_origin(url: &Url, allowed: &Url) -> bool {
    url.origin() == allowed.origin()
}

/// A file as `files.info` describes it, and the token that reads it.
pub(crate) struct Found {
    creds: slack::Credentials,
    pub file: Value,
}

pub(crate) async fn find(deps: &Deps, file: &str, route: &Route) -> Result<Found, Error> {
    let creds = slack::credentials(deps, "files.info", route).await?;
    let info = slack::call_with_token(
        deps,
        &creds.api_base,
        "files.info",
        json!({ "file": file }),
        &creds.token,
        creds.timeout_ms,
    )
    .await?;
    let file = info.get("file").cloned().unwrap_or(Value::Null);
    Ok(Found { creds, file })
}

impl Found {
    pub fn text(&self, key: &str) -> Option<&str> {
        self.file.get(key).and_then(Value::as_str)
    }

    pub fn size(&self) -> Option<u64> {
        self.file.get("size").and_then(Value::as_u64)
    }

    /// The file itself.
    pub async fn original(&self, deps: &Deps, max: u64) -> Result<Vec<u8>, Error> {
        if let Some(size) = self.size()
            && size > max
        {
            return Err(fail(format!(
                "file is {size} bytes, above the {max}-byte limit"
            )));
        }
        let bytes = self.get(deps, "url_private_download", max).await?;
        if size_is_exact(self.text("mode")) {
            check_size(self.size(), bytes.len() as u64)?;
        }
        Ok(bytes)
    }

    /// What the file's URL under `key` answers: the file, or a preview of it.
    pub async fn get(&self, deps: &Deps, key: &str, max: u64) -> Result<Vec<u8>, Error> {
        let url = self
            .text(key)
            .ok_or_else(|| fail(format!("the file has no {key} (external or deleted file)")))?;
        let url = Url::parse(url).map_err(|_| fail(format!("{key} is not a URL")))?;
        let allowed = file_origin(&self.creds.api_base).map_err(fail)?;
        let get = Get {
            token: &self.creds.token,
            timeout_ms: self.creds.timeout_ms,
            max,
            html_file: self
                .text("mimetype")
                .is_some_and(|m| m.starts_with("text/html")),
        };
        fetch(deps, url, &allowed, &get).await
    }
}

pub async fn download(deps: &Deps, req: DownloadReq) -> Result<DownloadResponse, Error> {
    let limit = deps.cfg().await.max_download_bytes;
    let max = req.max_bytes.map_or(limit, |m| m.min(limit));
    let route = Route {
        workspace: req.workspace,
        use_user_token: req.use_user_token,
    };
    let found = find(deps, &req.file, &route).await?;
    let bytes = found.original(deps, max).await?;
    Ok(DownloadResponse {
        name: found.text("name").unwrap_or(&req.file).to_string(),
        mimetype: found.text("mimetype").map(str::to_string),
        size: bytes.len() as u64,
        content_base64: base64::engine::general_purpose::STANDARD.encode(&bytes),
    })
}

#[derive(Clone, Copy)]
struct Get<'a> {
    token: &'a str,
    timeout_ms: u64,
    max: u64,
    /// The file itself is a web page, so an HTML answer is not Slack's sign-in page.
    html_file: bool,
}

/// GET `url` with the token, following redirects as [`redirect_hop`] says, and
/// read at most `max` bytes.
async fn fetch(deps: &Deps, mut url: Url, allowed: &Url, get: &Get<'_>) -> Result<Vec<u8>, Error> {
    let Get {
        token,
        timeout_ms,
        max,
        html_file,
    } = *get;
    let allowed_host = allowed.host_str().unwrap_or_default().to_string();
    // The file's own URL must be on the token's origin.
    if !same_origin(&url, allowed) {
        return Err(fail(format!(
            "refusing to send the token to {}; only {allowed_host} is allowed",
            url.host_str().unwrap_or("an unknown host")
        )));
    }
    let first = url.clone();
    let mut token_kept = true;
    for _ in 0..=MAX_REDIRECTS {
        let request = hop_request(
            &deps.downloads,
            url.clone(),
            token_kept.then_some(token),
            timeout_ms,
        )
        .map_err(|e| fail(e.without_url()))?;
        let mut resp = deps
            .downloads
            .execute(request)
            .await
            .map_err(|e| fail(e.without_url()))?;
        let status = resp.status();
        if status.is_redirection() {
            let location = resp
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| fail(format!("HTTP {status} without a location")))?;
            url = url
                .join(location)
                .map_err(|_| fail("redirect location is not a URL"))?;
            match redirect_hop(&url, allowed, token_kept) {
                Hop::WithToken => {}
                Hop::WithoutToken => token_kept = false,
                Hop::Refuse => {
                    return Err(fail(format!(
                        "refusing a redirect to {} {}: the token goes only to {allowed_host}, and only https Slack hosts are followed without it",
                        url.scheme(),
                        url.host_str().unwrap_or("an unknown host")
                    )));
                }
            }
            continue;
        }
        if !status.is_success() {
            return Err(fail(format!("HTTP {status}")));
        }
        let content_type = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok());
        if looks_like_sign_in(content_type, html_file, &first, &url) {
            return Err(fail(
                "Slack answered with its sign-in page instead of the file; the token may have expired or lack the files:read scope",
            ));
        }
        if let Some(length) = resp.content_length()
            && length > max
        {
            return Err(fail(format!(
                "file is {length} bytes, above the {max}-byte limit"
            )));
        }
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| fail(e.without_url()))? {
            if body.len() as u64 + chunk.len() as u64 > max {
                return Err(fail(format!("file is above the {max}-byte limit")));
            }
            body.extend_from_slice(&chunk);
        }
        return Ok(body);
    }
    Err(fail(format!("more than {MAX_REDIRECTS} redirects")))
}

pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    super::register(
        iii,
        deps,
        "slack::files::download",
        "Download a Slack file's content (base64) by file id, up to a size limit.",
        Some(false),
        |d, req: DownloadReq| async move { download(&d, req).await },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_host_follows_the_api_root() {
        let origin = |base: &str| file_origin(base).map(|u| u.to_string());
        assert_eq!(
            origin("https://slack.com/api").as_deref(),
            Ok("https://files.slack.com/")
        );
        assert!(
            origin("https://slack-gov.com/api")
                .unwrap_err()
                .contains("GovSlack's file host is not documented")
        );
        assert_eq!(
            origin("http://127.0.0.1:4000/api").as_deref(),
            Ok("http://127.0.0.1:4000/")
        );
        assert!(origin("https://example.com/api").is_err());
    }

    #[test]
    fn redirects_keep_the_token_on_its_origin_and_drop_it_for_slack_hosts() {
        let origin = file_origin("https://slack.com/api").unwrap();
        let hop = |u: &str, kept: bool| redirect_hop(&Url::parse(u).unwrap(), &origin, kept);
        assert_eq!(
            hop("https://files.slack.com/files-pri/x", true),
            Hop::WithToken
        );
        for followed in [
            "https://files-origin.slack.com/files-pri/x",
            "https://slack.com/x",
            "https://a.b.slack-edge.com/x",
        ] {
            assert_eq!(hop(followed, true), Hop::WithoutToken, "{followed}");
        }
        // Once dropped, the token stays dropped, even back on its origin.
        assert_eq!(hop("https://files.slack.com/x", false), Hop::WithoutToken);
        for refused in [
            "http://files-origin.slack.com/x",
            "https://files-origin.slack.com:8443/x",
            "https://evil.example/x",
            "https://slack.com.evil.example/x",
            "https://evilslack.com/x",
            "https://slack-edge.com.evil.example/x",
            "https://notslack-edge.com/x",
            "https://127.0.0.1/x",
        ] {
            assert_eq!(hop(refused, true), Hop::Refuse, "{refused}");
        }

        let loopback = file_origin("http://127.0.0.1:4000/api").unwrap();
        let hop = |u: &str| redirect_hop(&Url::parse(u).unwrap(), &loopback, true);
        assert_eq!(hop("http://127.0.0.1:4000/files/a"), Hop::WithToken);
        assert_eq!(hop("http://127.0.0.1:4001/files/a"), Hop::Refuse);
    }

    #[test]
    fn a_hop_without_the_token_carries_no_credential() {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let url = Url::parse("https://files-origin.slack.com/files-pri/x").unwrap();
        let with = hop_request(&client, url.clone(), Some("xoxb-1"), 1000).unwrap();
        assert_eq!(with.headers()["authorization"], "Bearer xoxb-1");
        let without = hop_request(&client, url, None, 1000).unwrap();
        assert!(without.headers().get("authorization").is_none());
        assert!(without.headers().get("cookie").is_none());
        assert!(without.headers().is_empty(), "{:?}", without.headers());
    }

    #[test]
    fn the_sign_in_page_is_told_apart_from_an_html_file() {
        let url = |u: &str| Url::parse(u).unwrap();
        let file = url("https://files.slack.com/files-pri/T1-F1/download/page.html");
        let html = Some("text/html; charset=utf-8");
        // A real HTML file at its own path, or moved to files-origin.
        assert!(!looks_like_sign_in(html, true, &file, &file));
        assert!(!looks_like_sign_in(
            html,
            true,
            &file,
            &url("https://files-origin.slack.com/files-pri/T1-F1/download/page.html")
        ));
        // Redirected off the file to a sign-in path: refused even when the
        // file's own mimetype is HTML.
        let sign_in = url("https://acme.slack.com/?redir=%2Ffiles-pri%2FT1-F1");
        assert!(looks_like_sign_in(html, true, &file, &sign_in));
        assert!(looks_like_sign_in(html, false, &file, &sign_in));
        // HTML in place of a file that is not HTML, even at the file's path.
        let png = url("https://files.slack.com/files-pri/T1-F1/download/a.png");
        assert!(looks_like_sign_in(html, false, &png, &png));
        // Not HTML: never the sign-in page.
        assert!(!looks_like_sign_in(
            Some("image/png"),
            false,
            &png,
            &sign_in
        ));
        assert!(!looks_like_sign_in(None, false, &png, &png));
    }

    #[test]
    fn the_body_must_be_the_stated_size() {
        assert!(size_is_exact(None));
        assert!(size_is_exact(Some("hosted")));
        assert!(!size_is_exact(Some("snippet")));
        assert!(!size_is_exact(Some("quip")));
        assert!(check_size(Some(24), 24).is_ok());
        assert!(check_size(None, 7).is_ok());
        let error = check_size(Some(24), 31).unwrap_err().to_string();
        assert!(
            error.contains("the download is not the file (got 31 bytes, expected 24)"),
            "{error}"
        );
    }

    #[test]
    fn only_the_exact_origin_gets_the_token() {
        let allowed = file_origin("https://slack.com/api").unwrap();
        let ok = |u: &str| same_origin(&Url::parse(u).unwrap(), &allowed);
        assert!(ok("https://files.slack.com/files-pri/T1-F1/download/a.png"));
        assert!(ok("https://files.slack.com:443/x"));
        for bad in [
            "http://files.slack.com/x",
            "https://files.slack.com:8443/x",
            "https://files.slack.com.evil.example/x",
            "https://evil.example/files.slack.com",
            "https://slack.com/x",
            "https://edgefiles.slack.com/x",
        ] {
            assert!(!ok(bad), "{bad}");
        }
    }
}
