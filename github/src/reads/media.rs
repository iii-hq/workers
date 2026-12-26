//! `github::pr::artifact-media`: the bytes of a picture, a video or an HTML
//! page of a pull request, in parts, for the iii app's `media.file`.
//!
//! The addresses come from Markdown strangers write, so:
//!
//! - only GitHub's own hosts are asked, by exact name and over https, and
//!   every redirect is checked against them again ([`hop`]);
//! - the token goes to github.com alone, and never follows a redirect;
//! - what came is judged by its bytes ([`sniff`]), never by what the server
//!   calls it: SVG and HTML are no picture;
//! - a file has a size and a time it may take.
//!
//! What was fetched stays on disk, 200 MB at most, in a folder only this user
//! can read, under a name that holds who gh was signed in as: another login
//! never reads it. A picture made smaller ([`small`]) stays beside it.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime};

use base64::Engine;
use iii_sdk::errors::Error;
use image::metadata::Orientation;
use reqwest::Url;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{Semaphore, watch};

use super::gh::{Repo, failure};
use super::small::{self, as_seen};
use super::who;
use crate::config::Config;
use crate::gh::GhError;
use crate::repo;

pub const MEDIA_ID: &str = "github::pr::artifact-media";
pub const MEDIA_DESC: &str = "Read-only. Part of a file a pull request or an issue shows, as `{ data, size, mime }` with `data` in base64: a picture or a video attached on GitHub (`url`), or an artifact that is an HTML page (`artifact`). Only GitHub's own hosts are read. Ask for it part by part with `offset` and `length`.";

/// Bytes of a part, as the iii app asks for them.
pub const PART: u64 = 786_432;
/// What the iii app shows at most.
const PICTURE_BYTES: u64 = 8 * 1024 * 1024;
const FILE_BYTES: u64 = 100 * 1024 * 1024;
/// Everything kept on disk, whatever the configuration says.
pub const KEPT_MB: u64 = 200;

/// For a file: from the first byte asked for to the last one.
const TAKES: Duration = Duration::from_secs(300);
/// Between two pieces of it.
const SILENCE: Duration = Duration::from_secs(20);
/// A part is answered before the caller gives up.
const PART_TAKES: Duration = Duration::from_secs(25);
/// How long the first part waits, besides that, for the end of a picture that
/// says there how it was held.
const END_TAKES: Duration = Duration::from_secs(4);
const REDIRECTS: usize = 4;
/// Files fetched at once.
static LANES: Semaphore = Semaphore::const_new(4);
/// Pictures made smaller at once: each on the one its name gives, so that two
/// who ask for the same wait for one.
static BENCHES: [tokio::sync::Mutex<()>; 2] = [const { tokio::sync::Mutex::const_new(()) }; 2];

pub(crate) const TOKEN_HOST: &str = "github.com";
/// Where an address may point.
const HOSTS: [&str; 4] = [
    TOKEN_HOST,
    "raw.githubusercontent.com",
    "user-images.githubusercontent.com",
    "private-user-images.githubusercontent.com",
];
/// Where github.com sends a request for its files on to, besides those.
const STORES: [&str; 3] = [
    "github-production-user-asset-6210df.s3.amazonaws.com",
    "objects.githubusercontent.com",
    "media.githubusercontent.com",
];

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MediaRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// Pull request or issue it is shown in.
    pub number: u64,
    /// Address of a picture or a video, as github::pr::artifact gives it in
    /// `media`, or as written in a text of github::item. Or give `artifact`.
    pub url: Option<String>,
    /// Number of an artifact that is an HTML page.
    pub artifact: Option<u64>,
    /// Which of its versions; the last one when omitted.
    pub version: Option<u64>,
    /// Of a picture: one made smaller, for somewhere it is drawn this many
    /// pixels wide. It is 384, 768, 1152 or 1600 wide, the first that is
    /// enough, as a JPEG or, when something is seen through it, a PNG; of one
    /// that moves, its first frame. The whole one when that is no wider, or
    /// can't be made smaller.
    pub width: Option<u32>,
    /// With `url`: who has to be signed in at github.com, by login. With
    /// anybody else the call is refused with `account_changed`: for who keeps
    /// the answer under that name.
    pub login: Option<String>,
    /// First byte wanted (0 by default).
    pub offset: Option<u64>,
    /// How many bytes at most (786,432, which is also the most).
    pub length: Option<u64>,
}

/// `github::pr::artifact-media` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MediaResponse {
    /// The bytes from `offset`, in base64. Empty past the end.
    pub data: String,
    /// The whole file's size, in bytes.
    pub size: u64,
    /// What its bytes are: image/png, image/jpeg, image/gif, image/webp,
    /// video/mp4, video/quicktime, video/webm or text/html.
    pub mime: String,
    /// Of a picture, asked for from its first byte: how wide and how tall the
    /// whole one is, in pixels, also when a smaller one was asked for. Asked for
    /// with `length: 1`, it is little else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

/// A picture or a video in a Markdown text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Media {
    pub kind: MediaKind,
    /// Its address, as written.
    pub url: String,
    /// What its author says it shows.
    pub alt: String,
    /// True when github::pr::artifact-media can read it: it is on GitHub's own
    /// hosts. Any other address is shown as a link, never fetched.
    pub readable: bool,
    /// True when it stands under "Before" in a table: how it was.
    pub before: bool,
    /// How wide and how tall a picture is, in pixels, when it was read before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Picture,
    /// GitHub writes a video as its bare address on a line.
    Video,
}

// ---- the text ----

/// The pictures and videos of a Markdown text, in order: `![alt](address)`,
/// `<img>`, `<video>`, and an attachment's address alone on a line. Code is
/// passed over, and so is an address that comes twice.
pub(crate) fn media_in(markdown: &str) -> Vec<Media> {
    let mut found: Vec<Media> = Vec::new();
    let mut add = |kind, url: &str, alt: &str, before| {
        if !url.is_empty() && !found.iter().any(|m| m.url == url) {
            found.push(Media {
                kind,
                url: url.to_string(),
                alt: alt.trim().to_string(),
                readable: address(url).is_some(),
                before,
                width: None,
                height: None,
            });
        }
    };
    let mut above = "";
    // Which columns of the table this line is in say how it was.
    let mut was: Vec<bool> = Vec::new();
    for line in lines(markdown) {
        let bare = line.trim();
        if !bare.contains('|') {
            was.clear();
        } else if bare.contains("--") && bare.chars().all(|c| "|-: ".contains(c)) {
            was = above
                .trim()
                .trim_start_matches('|')
                .split('|')
                .map(is_before)
                .collect();
        }
        above = line;
        if bare.starts_with("https://github.com/")
            && !bare.contains(char::is_whitespace)
            && address(bare).is_some_and(|u| u.path().contains("/assets/"))
        {
            add(MediaKind::Video, bare, "", false);
            continue;
        }
        let mut rest = line;
        while let Some(i) = rest.find(['!', '<']) {
            let at = &rest[i..];
            let column = line[..line.len() - at.len()]
                .trim_start()
                .trim_start_matches('|')
                .matches('|')
                .count();
            let before = was.get(column) == Some(&true);
            if let Some((alt, url, len)) = picture(at) {
                add(MediaKind::Picture, url, alt, before);
                rest = &at[len..];
            } else if let Some((name, tag, len)) = tag(at) {
                match name.as_str() {
                    "img" => add(
                        MediaKind::Picture,
                        &attribute(tag, "src"),
                        &attribute(tag, "alt"),
                        before,
                    ),
                    "video" | "source" => add(MediaKind::Video, &attribute(tag, "src"), "", before),
                    _ => {}
                }
                rest = &at[len..];
            } else {
                rest = &at[1..];
            }
        }
    }
    found
}

/// The head of a table's column that shows how it was.
fn is_before(head: &str) -> bool {
    let head = head.trim_matches([' ', '*', '_', '`']).to_ascii_lowercase();
    ["before", "baseline", "old"].contains(&head.as_str())
}

/// A Markdown text as words: without pictures, tags, link addresses, tables'
/// rules and the marks of headings, lists and emphasis.
pub(crate) fn words(markdown: &str) -> String {
    let mut out = String::new();
    for line in lines(markdown) {
        let line = line.trim_start_matches([' ', '#', '>', '-', '*', '+', '|']);
        if line.starts_with("https://") || line.chars().all(|c| "|-: =_*".contains(c)) {
            continue;
        }
        let mut rest = line;
        while let Some(i) = rest.find(['!', '<', '[', '*', '`', '|']) {
            out.push_str(&rest[..i]);
            let at = &rest[i..];
            if let Some((_, _, len)) = picture(at) {
                rest = &at[len..];
            } else if let Some((_, _, len)) = tag(at) {
                rest = &at[len..];
            } else if let Some((text, _, len)) = link(at) {
                out.push_str(text);
                rest = &at[len..];
            } else {
                if at.starts_with(['!', '<', '[']) {
                    out.push_str(&at[..1]);
                }
                rest = &at[1..];
            }
        }
        out.push_str(rest);
        out.push(' ');
    }
    out
}

/// The lines that are not in a code block or an HTML comment.
pub(crate) fn lines(markdown: &str) -> impl Iterator<Item = &str> {
    let mut fence: Option<&str> = None;
    let mut comment = false;
    markdown.lines().filter(move |line| {
        let trimmed = line.trim_start();
        if let Some(open) = fence {
            if trimmed.starts_with(open) {
                fence = None;
            }
            return false;
        }
        if comment {
            comment = !line.contains("-->");
            return false;
        }
        for mark in ["```", "~~~"] {
            if trimmed.starts_with(mark) {
                fence = Some(mark);
                return false;
            }
        }
        if trimmed.starts_with("<!--") {
            comment = !line.contains("-->");
            return false;
        }
        true
    })
}

/// `![alt](address "title")` at the start of `s`: alt, address, length.
fn picture(s: &str) -> Option<(&str, &str, usize)> {
    let (alt, url, len) = link(s.strip_prefix('!')?)?;
    Some((alt, url, len + 1))
}

/// `[text](address "title")` at the start of `s`.
fn link(s: &str) -> Option<(&str, &str, usize)> {
    let close = s.strip_prefix('[')?.find("](")? + 1;
    let text = &s[1..close];
    if text.contains('\n') {
        return None;
    }
    let inside = &s[close + 2..];
    let end = inside.find(')')?;
    let url = inside[..end].split_whitespace().next().unwrap_or("");
    Some((
        text,
        url.trim_start_matches('<').trim_end_matches('>'),
        close + 2 + end + 1,
    ))
}

/// An HTML tag at the start of `s`: its name, all of it, its length.
fn tag(s: &str) -> Option<(String, &str, usize)> {
    let inside = s.strip_prefix('<')?;
    let name: String = inside
        .trim_start_matches('/')
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect();
    if name.is_empty() {
        return None;
    }
    let end = s.find('>')? + 1;
    Some((name.to_ascii_lowercase(), &s[..end], end))
}

/// An attribute of a tag, quoted or not; empty when it has none.
fn attribute(tag: &str, name: &str) -> String {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name) {
        let start = from + i;
        from = start + name.len();
        let alone = lower[..start].ends_with(|c: char| c.is_whitespace() || c == '"' || c == '\'');
        let Some(value) = tag[from..].trim_start().strip_prefix('=') else {
            continue;
        };
        if !alone {
            continue;
        }
        let value = value.trim_start();
        return match value.chars().next() {
            Some(q @ ('"' | '\'')) => value[1..].split(q).next().unwrap_or(""),
            _ => value
                .split(|c: char| c.is_whitespace() || c == '>')
                .next()
                .unwrap_or("")
                .trim_end_matches('/'),
        }
        .replace("&amp;", "&");
    }
    String::new()
}

// ---- the address ----

/// An address this fetches: one of GitHub's files, at one of [`HOSTS`].
pub(crate) fn address(url: &str) -> Option<Url> {
    let mut url = Url::parse(url).ok()?;
    if !https(&url) || !HOSTS.contains(&url.host_str()?) {
        return None;
    }
    url.set_fragment(None);
    if url.host_str() == Some(TOKEN_HOST) {
        let parts: Vec<&str> = url.path_segments()?.collect();
        let file = match parts[..] {
            ["user-attachments", "assets", id] => !id.is_empty(),
            [_, _, "assets", owner, id] => {
                owner.bytes().all(|b| b.is_ascii_digit()) && !id.is_empty()
            }
            [_, _, "raw" | "blob", _, _, ..] => true,
            _ => false,
        };
        if !file {
            return None;
        }
        // A file's page is not the file.
        if parts.get(2) == Some(&"blob") {
            let path = url.path().replacen("/blob/", "/raw/", 1);
            url.set_path(&path);
        }
    }
    Some(url)
}

fn https(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

/// The next address of a redirect, when it is one that may be followed.
fn hop(from: &Url, location: &str) -> Option<Url> {
    let next = from.join(location).ok()?;
    let host = next.host_str()?;
    (https(&next) && (HOSTS.contains(&host) || STORES.contains(&host))).then_some(next)
}

/// The bytes behind it never change: an attachment has an id of its own, and a
/// commit its files. Those of a branch do. The iii app keeps the same ones
/// (`isFixed` in `native-ui/src/model/text.ts`).
fn is_fixed(url: &Url) -> bool {
    let parts: Vec<&str> = url.path_segments().into_iter().flatten().collect();
    let commit = |id: &str| id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit());
    match (url.host_str().unwrap_or_default(), &parts[..]) {
        ("user-images.githubusercontent.com", _) => true,
        (TOKEN_HOST, ["user-attachments", "assets", _] | [_, _, "assets", _, _]) => true,
        (TOKEN_HOST, [_, _, "raw", id, _, ..]) => commit(id),
        ("raw.githubusercontent.com", [_, _, id, _, ..]) => commit(id),
        _ => false,
    }
}

/// What the bytes are, for what the iii app shows.
pub(crate) fn sniff(start: &[u8]) -> Option<&'static str> {
    let at = |i: usize, what: &[u8]| start.get(i..i + what.len()) == Some(what);
    if at(0, b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if at(0, b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if at(0, b"GIF87a") || at(0, b"GIF89a") {
        Some("image/gif")
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        Some("image/webp")
    } else if at(4, b"ftyp") {
        match start.get(8..12)? {
            b"qt  " => Some("video/quicktime"),
            b"avif" | b"avis" | b"heic" | b"heix" | b"mif1" | b"msf1" => None,
            _ => Some("video/mp4"),
        }
    } else if at(0, b"\x1a\x45\xdf\xa3") {
        Some("video/webm")
    } else {
        None
    }
}

/// Where a picture says its size: most of them in the first bytes, a photo
/// after what its camera wrote.
const HEAD: u64 = 64 * 1024;

/// Whether a picture that begins so says only at its end how it was held: a
/// WebP with something of its camera, which comes after the picture.
fn turns_late(start: &[u8]) -> bool {
    sniff(start) == Some("image/webp")
        && start.get(12..16) == Some(b"VP8X")
        && start.get(20).is_some_and(|flags| flags & 0x08 != 0)
}

/// How wide and how tall the picture in `file` is, as it is seen; `start`: how
/// it begins.
fn shape_of(file: &Path, start: &[u8]) -> Option<(u32, u32)> {
    if turns_late(start) {
        small::sides(file)
    } else {
        shape(start)
    }
}

/// The same from how it begins, for one that says all of it there.
fn shape(start: &[u8]) -> Option<(u32, u32)> {
    let be16 = |i: usize| {
        Some(u32::from(u16::from_be_bytes(
            start.get(i..i + 2)?.try_into().ok()?,
        )))
    };
    let le16 = |i: usize| {
        Some(u32::from(u16::from_le_bytes(
            start.get(i..i + 2)?.try_into().ok()?,
        )))
    };
    let be32 = |i: usize| Some(u32::from_be_bytes(start.get(i..i + 4)?.try_into().ok()?));
    let le24 = |i: usize| Some(le16(i)? | u32::from(*start.get(i + 2)?) << 16);
    let (w, h) = match sniff(start)? {
        "image/png" => (be32(16)?, be32(20)?),
        "image/gif" => (le16(6)?, le16(8)?),
        "image/webp" => match start.get(12..16)? {
            b"VP8X" => (le24(24)? + 1, le24(27)? + 1),
            b"VP8L" => {
                let bits = u32::from_le_bytes(start.get(21..25)?.try_into().ok()?);
                ((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1)
            }
            b"VP8 " => (le16(26)? & 0x3fff, le16(28)? & 0x3fff),
            _ => return None,
        },
        "image/jpeg" => {
            let mut turn = Orientation::NoTransforms;
            let mut i = 2;
            loop {
                if *start.get(i)? != 0xff {
                    return None;
                }
                match *start.get(i + 1)? {
                    // Padding, and markers that stand alone.
                    0xff => i += 1,
                    0x01 | 0xd0..=0xd8 => i += 2,
                    0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                        break as_seen((be16(i + 7)?, be16(i + 5)?), turn);
                    }
                    0xe1 if start.get(i + 4..i + 10) == Some(b"Exif\0\0") => {
                        let end = (i + 2 + be16(i + 2)? as usize).min(start.len());
                        let said = start.get(i + 10..end).unwrap_or_default();
                        turn = Orientation::from_exif_chunk(said).unwrap_or(turn);
                        i += 2 + be16(i + 2)?.max(2) as usize;
                    }
                    _ => i += 2 + be16(i + 2)?.max(2) as usize,
                }
            }
        }
        _ => return None,
    };
    (w > 0 && h > 0).then_some((w, h))
}

fn most(mime: &str) -> u64 {
    if mime.starts_with("image/") {
        PICTURE_BYTES
    } else {
        FILE_BYTES
    }
}

// ---- the file ----

/// How a fetch goes.
#[derive(Debug, Clone, Default)]
struct Progress {
    written: u64,
    size: Option<u64>,
    mime: Option<&'static str>,
    end: Option<Result<(), GhError>>,
}

/// The fetches going on, by name of their file.
static FETCHES: LazyLock<Mutex<HashMap<PathBuf, watch::Receiver<Progress>>>> =
    LazyLock::new(Mutex::default);

/// How to reach the hosts: a test gives its own server for them.
#[derive(Clone)]
struct Net {
    client: reqwest::Client,
    #[cfg(test)]
    server: Option<std::net::SocketAddr>,
}

impl Net {
    fn new() -> Self {
        Self {
            client: reqwest::Client::builder()
                // Each one is checked, and followed without the token.
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(10))
                .read_timeout(SILENCE)
                .user_agent(concat!("iii-github/", env!("CARGO_PKG_VERSION")))
                .build()
                .expect("a client without a certificate of its own builds"),
            #[cfg(test)]
            server: None,
        }
    }

    fn get(&self, url: &Url) -> reqwest::RequestBuilder {
        #[cfg(test)]
        if let Some(server) = self.server {
            let local = format!("http://{server}/{}{}", url.host_str().unwrap(), url.path());
            return self.client.get(local);
        }
        self.client.get(url.clone())
    }

    /// The answer at the end of the redirects.
    async fn open(&self, url: &Url, token: Option<&str>) -> Result<reqwest::Response, GhError> {
        let mut url = url.clone();
        for n in 0..=REDIRECTS {
            let mut request = self.get(&url);
            if let (0, Some(token), Some(TOKEN_HOST)) = (n, token, url.host_str()) {
                // As gh writes it.
                request = request.header(reqwest::header::AUTHORIZATION, format!("token {token}"));
            }
            let answer = request.send().await.map_err(|e| offline(&e))?;
            let status = answer.status();
            if status.is_redirection() {
                let location = answer
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|l| l.to_str().ok())
                    .unwrap_or("");
                url = hop(&url, location).ok_or_else(|| {
                    GhError::new(
                        "forbidden",
                        "GitHub sent the file on to a host this does not read",
                    )
                })?;
                continue;
            }
            return match status.as_u16() {
                200 => Ok(answer),
                // GitHub answers 404 for a file the token may not see.
                401 | 403 => Err(GhError::new("forbidden", "GitHub refused the file")),
                404 | 410 => Err(GhError::new(
                    "not_found",
                    "GitHub does not have the file, or not for this login",
                )),
                429 => Err(GhError::new("rate_limited", "GitHub asks to wait")),
                other => Err(GhError::new(
                    "github_error",
                    format!("GitHub answered {other}"),
                )),
            };
        }
        Err(GhError::new(
            "github_error",
            "GitHub sent the file on too many times",
        ))
    }
}

fn offline(e: &reqwest::Error) -> GhError {
    // The address may hold a signature: it stays out of the message.
    let what = if e.is_timeout() {
        "GitHub did not answer in time"
    } else {
        "GitHub could not be reached"
    };
    GhError::new("offline", what)
}

static NET: LazyLock<Net> = LazyLock::new(Net::new);

/// Fetch `url` into `file`, saying how it goes.
async fn fetch(
    net: Net,
    url: Url,
    token: Option<String>,
    file: PathBuf,
    max_bytes: u64,
    say: &watch::Sender<Progress>,
) -> Result<(), GhError> {
    let _lane = LANES.acquire().await;
    let disk =
        |e: std::io::Error| GhError::new("storage_failure", format!("the media folder: {e}"));
    let mut answer = net.open(&url, token.as_deref()).await?;
    let size = answer.content_length();
    let part = part_of(&file);
    let mut out = private_file(&part).map_err(disk)?;
    let mut start: Vec<u8> = Vec::new();
    let mut mime = None;
    let mut written: u64 = 0;
    while let Some(bytes) = answer.chunk().await.map_err(|e| offline(&e))? {
        if mime.is_none() {
            start.extend_from_slice(&bytes[..bytes.len().min(16)]);
            if start.len() >= 12 || size.is_some_and(|s| s <= written + bytes.len() as u64) {
                let found = sniff(&start).ok_or_else(|| {
                    GhError::new("unsupported", "this is not a picture or a video")
                })?;
                mime = Some(found);
            }
        }
        written += bytes.len() as u64;
        let limit = mime.map_or(PICTURE_BYTES, most);
        if size.unwrap_or(0).max(written) > limit {
            return Err(GhError::new(
                "too_big",
                format!("over {} MB", limit / 1024 / 1024),
            ));
        }
        out.write_all(&bytes).map_err(disk)?;
        say.send_modify(|p| {
            p.written = written;
            p.size = size;
            p.mime = mime;
        });
    }
    if written == 0 || mime.is_none() {
        return Err(GhError::new("unsupported", "the file is empty"));
    }
    if size.is_some_and(|s| s != written) {
        return Err(GhError::new("offline", "the file stopped half way"));
    }
    out.sync_data().map_err(disk)?;
    drop(out);
    std::fs::rename(&part, &file).map_err(disk)?;
    if let Some(folder) = file.parent() {
        make_room(folder, max_bytes, &file);
    }
    Ok(())
}

fn part_of(file: &Path) -> PathBuf {
    file.with_extension("part")
}

/// The media folder, for this user alone.
fn private_folder(folder: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)?;
    // One that was there before keeps the mode it had.
    #[cfg(unix)]
    std::fs::set_permissions(folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    // Left by a worker that stopped half way, or put there by somebody: a new
    // file, never what a link points to.
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Delete the files read longest ago until the rest fits in `max`, and what a
/// stopped fetch left behind.
fn make_room(folder: &Path, max: u64, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            Some((meta.modified().ok()?, meta.len(), e.path()))
        })
        .collect();
    files.sort();
    let mut total: u64 = files.iter().map(|(_, len, _)| len).sum();
    let hour_ago = SystemTime::now() - Duration::from_secs(3600);
    for (at, len, path) in files {
        let part = path.extension().is_some_and(|e| e == "part");
        let left_behind = part && at < hour_ago;
        let too_many = total > max && !part && path != keep;
        if (left_behind || too_many) && std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

/// `length` bytes of a file from `offset`, and its size.
fn read(path: &Path, offset: u64, length: u64) -> std::io::Result<(Vec<u8>, u64)> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::with_capacity(length.min(size) as usize);
    file.take(length).read_to_end(&mut bytes)?;
    Ok((bytes, size))
}

/// The start of a kept file says what it is.
fn kept_mime(path: &Path) -> Option<&'static str> {
    sniff(&read(path, 0, 16).ok()?.0)
}

struct Wanted<'a> {
    folder: &'a Path,
    max_bytes: u64,
    login: &'a str,
    token: Option<String>,
    offset: u64,
    length: u64,
    /// Made smaller, to one of [`small::WIDTHS`].
    width: Option<u32>,
}

/// The name of a file: who fetched it and from where, and for one that can
/// change, the hour.
pub(super) fn name(login: &str, url: &Url, now: SystemTime) -> String {
    let hour = if is_fixed(url) {
        0
    } else {
        now.duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() / 3600)
    };
    let mut hash = Sha256::new();
    for part in [
        login.to_ascii_lowercase().as_str(),
        url.as_str(),
        &hour.to_string(),
    ] {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    hex::encode(hash.finalize())
}

/// Read now: the last to leave.
fn touch(file: &Path) {
    if let Ok(opened) = std::fs::File::options().write(true).open(file) {
        let _ = opened.set_modified(SystemTime::now());
    }
}

/// The fetch that brings `file`, one that goes on or a new one; None when it is
/// on the disk already.
fn fetching(
    net: &Net,
    url: &Url,
    want: &Wanted<'_>,
    file: &Path,
) -> Option<watch::Receiver<Progress>> {
    let mut fetches = FETCHES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(going) = fetches.get(file) {
        return Some(going.clone());
    }
    if kept_mime(file).is_some() {
        return None;
    }
    let (say, hear) = watch::channel(Progress::default());
    fetches.insert(file.to_path_buf(), hear.clone());
    let (net, url, token) = (net.clone(), url.clone(), want.token.clone());
    let (file, max) = (file.to_path_buf(), want.max_bytes);
    tokio::spawn(async move {
        let end = tokio::time::timeout(TAKES, fetch(net, url, token, file.clone(), max, &say))
            .await
            .unwrap_or_else(|_| Err(GhError::new("timeout", "the file took too long")));
        if end.is_err() {
            let _ = std::fs::remove_file(part_of(&file));
        }
        // Off the list first: who comes next finds the file, or tries again.
        FETCHES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&file);
        say.send_modify(|p| p.end = Some(end));
    });
    Some(hear)
}

/// How the fetch stands once `there`, or why it failed.
async fn until(
    mut progress: watch::Receiver<Progress>,
    there: impl FnMut(&Progress) -> bool,
) -> Result<Progress, Error> {
    let state = tokio::time::timeout(PART_TAKES, progress.wait_for(there))
        .await
        .map_err(|_| failure("timeout", "the file is still coming; ask again"))?
        .map_err(|_| failure("github_error", "the fetch stopped"))?
        .clone();
    match state.end {
        Some(Err(error)) => Err(error.into()),
        _ => Ok(state),
    }
}

/// How many bytes a smaller picture has before it: how wide and how tall the
/// whole one is. Its file is empty when it is answered whole.
const SIDES: u64 = 8;

/// The picture in `file` made `width` pixels wide, kept as `to`.
fn make_small(file: &Path, to: &Path, width: u32) -> std::io::Result<()> {
    let small = small::make(&std::fs::read(file)?, width);
    let part = part_of(to);
    let mut out = private_file(&part)?;
    if let Some(small) = small {
        out.write_all(&small.whole.0.to_be_bytes())?;
        out.write_all(&small.whole.1.to_be_bytes())?;
        out.write_all(&small.bytes)?;
    }
    drop(out);
    std::fs::rename(&part, to)
}

/// A part of the picture made smaller; None when it is answered whole.
fn small_part(small: &Path, want: &Wanted<'_>) -> Option<MediaResponse> {
    let (sides, on_disk) = read(small, 0, SIDES).ok()?;
    let side = |i: usize| Some(u32::from_be_bytes(sides.get(i..i + 4)?.try_into().ok()?));
    let (w, h) = (side(0)?, side(4)?);
    let mime = sniff(&read(small, SIDES, 16).ok()?.0)?;
    let from = SIDES.saturating_add(want.offset);
    let (bytes, _) = read(small, from, want.length).ok()?;
    let first = want.offset == 0;
    Some(MediaResponse {
        data: base64::engine::general_purpose::STANDARD.encode(bytes),
        size: on_disk - SIDES,
        mime: mime.to_string(),
        width: first.then_some(w),
        height: first.then_some(h),
    })
}

/// The smaller ones that could not be written: whole from then on, for the parts
/// that somebody puts together are all of one file.
static WHOLE: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);
const MANY: usize = 1000;

/// The same, made now when it was not before.
async fn smaller(
    net: &Net,
    url: &Url,
    want: &Wanted<'_>,
    file: &Path,
    width: u32,
) -> Result<Option<MediaResponse>, Error> {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let small = file.with_file_name(format!("{name}-{width}"));
    let whole = || WHOLE.lock().unwrap_or_else(|e| e.into_inner());
    if whole().contains(&small) {
        return Ok(None);
    }
    if !small.is_file() {
        let picture = |mime: Option<&str>| mime.is_none_or(|m| m.starts_with("image/"));
        if let Some(progress) = fetching(net, url, want, file) {
            // A video is not waited for.
            until(progress, |p| p.end.is_some() || !picture(p.mime)).await?;
        }
        if !kept_mime(file).is_some_and(|mime| picture(Some(mime))) {
            return Ok(None);
        }
        let bench = &BENCHES[name.bytes().map(usize::from).sum::<usize>() % BENCHES.len()];
        let bench = bench.lock().await;
        if !small.is_file() {
            let (from, to) = (file.to_path_buf(), small.clone());
            let made = tokio::task::spawn_blocking(move || {
                // Until it is done, also when nobody waits for it any more.
                let _bench = bench;
                make_small(&from, &to, width)
            });
            // A disk that is full, or a picture that breaks what opens it: whole.
            if !matches!(made.await, Ok(Ok(()))) {
                let mut whole = whole();
                if whole.len() >= MANY {
                    whole.clear();
                }
                whole.insert(small);
                return Ok(None);
            }
            make_room(want.folder, want.max_bytes, &small);
        }
    }
    touch(&small);
    Ok(small_part(&small, want))
}

/// A part of the file at `url`: from the disk, or from the fetch that brings
/// it, as soon as that part is there.
async fn part(net: &Net, url: Url, want: Wanted<'_>) -> Result<MediaResponse, Error> {
    let disk = |e: std::io::Error| failure("storage_failure", format!("the media folder: {e}"));
    private_folder(want.folder).map_err(disk)?;
    let file = want.folder.join(name(want.login, &url, SystemTime::now()));
    if let Some(width) = want.width
        && let Some(small) = smaller(net, &url, &want, &file, width).await?
    {
        return Ok(small);
    }
    // From the start, enough of it to know its shape.
    let read_too = if want.offset == 0 {
        want.length.max(HEAD)
    } else {
        want.length
    };
    let answer = |mut bytes: Vec<u8>, size: u64, mime: &str| {
        let shape = (want.offset == 0)
            .then(|| shape_of(&file, &bytes))
            .flatten();
        bytes.truncate(want.length as usize);
        MediaResponse {
            data: base64::engine::general_purpose::STANDARD.encode(bytes),
            size,
            mime: mime.to_string(),
            width: shape.map(|s| s.0),
            height: shape.map(|s| s.1),
        }
    };
    let Some(mut progress) = fetching(net, &url, &want, &file) else {
        let (bytes, size) = read(&file, want.offset, read_too).map_err(disk)?;
        touch(&file);
        let mime = kept_mime(&file).unwrap_or("application/octet-stream");
        return Ok(answer(bytes, size, mime));
    };
    let end = want.offset.saturating_add(read_too);
    let state = until(progress.clone(), |p| {
        p.end.is_some() || p.mime.is_some() && p.size.is_some_and(|size| p.written >= end.min(size))
    })
    .await?;
    // The fetch may finish, and move the file, between the two.
    let (bytes, on_disk) = read(&part_of(&file), want.offset, read_too)
        .or_else(|_| read(&file, want.offset, read_too))
        .map_err(disk)?;
    if want.offset == 0 && turns_late(&bytes) {
        // Not for long: without its shape it is a picture all the same.
        let end = progress.wait_for(|p| p.end.is_some());
        let _ = tokio::time::timeout(END_TAKES, end).await;
    }
    let size = state.size.unwrap_or(on_disk);
    let mime = state.mime.unwrap_or("application/octet-stream");
    Ok(answer(bytes, size, mime))
}

/// Says how large the pictures are that `login` read here before. Nothing is
/// fetched for it.
pub(crate) async fn measure<'a>(
    cfg: &Config,
    login: &str,
    all: impl Iterator<Item = &'a mut Media>,
) {
    let pictures: Vec<&mut Media> = all
        .filter(|m| m.readable && m.kind == MediaKind::Picture)
        .collect();
    let folder = Path::new(&cfg.media.path);
    let file = |m: &&mut Media| {
        let url = address(&m.url)?;
        Some(folder.join(name(login, &url, SystemTime::now())))
    };
    let files: Vec<Option<PathBuf>> = pictures.iter().map(file).collect();
    let shapes = tokio::task::spawn_blocking(move || {
        let sides = |file: Option<PathBuf>| {
            let file = file?;
            shape_of(&file, &read(&file, 0, HEAD).ok()?.0)
        };
        files.into_iter().map(sides).collect::<Vec<_>>()
    });
    for (m, shape) in pictures.into_iter().zip(shapes.await.into_iter().flatten()) {
        (m.width, m.height) = shape.unzip();
    }
}

pub(crate) async fn media(cfg: &Config, r: &MediaRequest) -> Result<MediaResponse, Error> {
    let repo = Repo::from(&r.repo);
    let offset = r.offset.unwrap_or(0);
    let length = r.length.unwrap_or(PART).clamp(1, PART);
    match (&r.url, r.artifact) {
        (Some(url), None) => {
            let url = address(url)
                .ok_or_else(|| failure("forbidden", "only files attached on GitHub are read"))?;
            let account = who::account(cfg, Some(TOKEN_HOST)).await?;
            let login = who::login(cfg, &account).await?;
            if r.login
                .as_ref()
                .is_some_and(|l| !l.eq_ignore_ascii_case(&login))
            {
                return Err(who::changed());
            }
            let enough = |wanted: u32| small::WIDTHS.into_iter().find(|w| *w >= wanted);
            let want = Wanted {
                folder: Path::new(&cfg.media.path),
                max_bytes: cfg.media.max_mb.min(KEPT_MB) * 1024 * 1024,
                login: &login,
                token: account.token,
                offset,
                length,
                width: r.width.and_then(enough),
            };
            part(&NET, url, want).await
        }
        (None, Some(artifact)) => {
            let got = super::artifacts::whole(cfg, &repo, r.number, artifact, false).await?;
            let html = got.value.0.html(r.version).ok_or_else(|| {
                failure("not_found", format!("artifact {artifact} has no such page"))
            })?;
            let bytes = html.as_bytes();
            let from = (offset as usize).min(bytes.len());
            let to = (from + length as usize).min(bytes.len());
            Ok(MediaResponse {
                data: base64::engine::general_purpose::STANDARD.encode(&bytes[from..to]),
                size: bytes.len() as u64,
                mime: "text/html".into(),
                width: None,
                height: None,
            })
        }
        _ => Err(failure(
            "invalid_request",
            "give `url` or `artifact`, one of the two",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const SHOT: &str =
        "https://github.com/user-attachments/assets/0b5f7a52-9f1c-4d0e-8a33-51a1f0c3d101";
    const STORE: &str = "https://github-production-user-asset-6210df.s3.amazonaws.com/1/shot.png?X-Amz-Signature=abc";

    fn code(error: Error) -> String {
        match error {
            Error::Remote { code, .. } => code,
            other => panic!("{other}"),
        }
    }

    #[test]
    fn only_githubs_files_are_read() {
        for good in [
            SHOT,
            "https://github.com/acme/shop/assets/12345/0b5f7a52",
            "https://github.com/acme/shop/raw/main/docs/a.png",
            "https://user-images.githubusercontent.com/1/a.png",
            "https://raw.githubusercontent.com/acme/shop/main/a.png",
        ] {
            assert!(address(good).is_some(), "{good}");
        }
        for bad in [
            "http://github.com/user-attachments/assets/x",
            "https://github.com:8443/user-attachments/assets/x",
            "https://me@github.com/user-attachments/assets/x",
            "https://github.com.evil.test/user-attachments/assets/x",
            "https://evil.test/user-attachments/assets/x",
            "https://github.com/settings/tokens",
            "https://github.com/user-attachments/assets/",
            "https://github.com/user-attachments/assets/x/../../../logout",
            "https://api.github.com/user",
            "https://169.254.169.254/latest/meta-data",
            "file:///etc/passwd",
            "data:image/png;base64,AA==",
            "javascript:alert(1)",
        ] {
            assert!(address(bad).is_none(), "{bad}");
        }
        let page = address("https://github.com/acme/shop/blob/main/a.png?raw=true#x").unwrap();
        assert_eq!(
            page.as_str(),
            "https://github.com/acme/shop/raw/main/a.png?raw=true"
        );
    }

    #[test]
    fn a_redirect_goes_to_githubs_stores_alone() {
        let from = address(SHOT).unwrap();
        assert!(hop(&from, STORE).is_some());
        assert!(hop(&from, "/user-attachments/assets/other").is_some());
        for bad in [
            "https://other-bucket.s3.amazonaws.com/a.png",
            "http://objects.githubusercontent.com/a.png",
            "https://127.0.0.1/a.png",
            "//evil.test/a.png",
            "",
        ] {
            let next = hop(&from, bad);
            assert!(next.is_none() || bad.is_empty(), "{bad}");
        }
    }

    #[test]
    fn a_file_is_what_its_bytes_are() {
        for (bytes, wants) in [
            (&b"\x89PNG\r\n\x1a\n...."[..], Some("image/png")),
            (b"\xff\xd8\xff\xe0", Some("image/jpeg")),
            (b"GIF89a......", Some("image/gif")),
            (b"RIFF\0\0\0\0WEBPVP8 ", Some("image/webp")),
            (b"\0\0\0\x20ftypisom", Some("video/mp4")),
            (b"\0\0\0\x14ftypqt  ", Some("video/quicktime")),
            (b"\0\0\0\x1cftypavif", None),
            (b"\x1a\x45\xdf\xa3....", Some("video/webm")),
            (b"<svg xmlns=\"http://www.w3.org/2000/svg\">", None),
            (b"<!DOCTYPE html>", None),
            (b"\x89PN", None),
        ] {
            assert_eq!(sniff(bytes), wants, "{bytes:?}");
        }
    }

    #[test]
    fn a_picture_says_how_large_it_is() {
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\x04\x92\0\0\x09\xe4\x08";
        let gif = b"GIF89a\x40\x01\xf0\0rest";
        let lossy = b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0\0\0\0\x9d\x01\x2a\x80\x02\xe0\x01";
        let lossless = b"RIFF\0\0\0\0WEBPVP8L\0\0\0\0\x2f\x7f\xc2\x77\0";
        let extended = b"RIFF\0\0\0\0WEBPVP8X\0\0\0\0\0\0\0\0\x7f\x02\0\xdf\x01\0";
        // What a camera wrote comes first, then the size, tall before wide.
        let mut jpeg = b"\xff\xd8\xff\xe1\x01\x02".to_vec();
        jpeg.extend([0; 256]);
        jpeg.extend(b"\xff\xff\xc2\0\x11\x08\x02\x58\x03\x20\x03");
        // Its camera was held upright, and wrote it lying down.
        let mut turned = b"\xff\xd8\xff\xe1\0\x22Exif\0\0".to_vec();
        turned.extend(b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0");
        turned.extend(b"\xff\xc0\0\x11\x08\x02\x58\x03\x20\x03");
        for (bytes, wants) in [
            (&png[..], Some((1170, 2532))),
            (gif, Some((320, 240))),
            (lossy, Some((640, 480))),
            (lossless, Some((640, 480))),
            (extended, Some((640, 480))),
            (&jpeg, Some((800, 600))),
            (&turned, Some((600, 800))),
            (&jpeg[..40], None),
            (&png[..20], None),
            (b"\xff\xd8\xff\xe0\0\0\0\0\0\0", None),
            (b"\0\0\0\x20ftypisom", None),
            (b"<svg width=\"10\"", None),
        ] {
            assert_eq!(shape(bytes), wants, "{bytes:?}");
        }
    }

    #[test]
    fn the_pictures_and_videos_of_a_text() {
        let text = format!(
            "# How it looks\n\n| Before | After |\n|---|---|\n| ![The error]({SHOT}?a) | <img width=\"300\" alt='Trying again' src=\"{SHOT}?b&amp;c\"> |\n\n\
            <!-- ![hidden](https://github.com/user-attachments/assets/no) -->\n\
            ```\n![code](https://github.com/user-attachments/assets/no)\n```\n\
            {SHOT}\n\n![far](https://evil.test/a.png) ![far](https://evil.test/a.png)\n\n<br> a < b ![open"
        );
        let found = media_in(&text);
        let seen: Vec<_> = found
            .iter()
            .map(|m| (m.kind, m.alt.as_str(), m.readable, m.before))
            .collect();
        assert_eq!(
            seen,
            [
                (MediaKind::Picture, "The error", true, true),
                (MediaKind::Picture, "Trying again", true, false),
                (MediaKind::Video, "", true, false),
                (MediaKind::Picture, "far", false, false),
            ]
        );
        assert_eq!(found[1].url, format!("{SHOT}?b&c"));
        assert_eq!(cut_words(&text), "How it looks Before After a < b !open");
    }

    fn cut_words(text: &str) -> String {
        words(text)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace("![open", "!open")
            .replace("[open", "open")
    }

    /// A server for every host: the path starts with the host asked for.
    async fn server(
        answers: Vec<(&'static str, String, Vec<u8>)>,
    ) -> (Net, Arc<Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let mut net = Net::new();
        net.client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .unwrap();
        net.server = Some(listener.local_addr().unwrap());
        let log = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut request = Vec::new();
                let mut chunk = [0; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = socket.read(&mut chunk).await.unwrap();
                    request.extend_from_slice(&chunk[..n]);
                }
                let request = String::from_utf8_lossy(&request).to_string();
                let path = request.split(' ').nth(1).unwrap().to_string();
                log.lock().unwrap().push(request);
                let missing = ("", "404 Not Found\r\n".to_string(), Vec::new());
                let (_, head, body) = answers
                    .iter()
                    .find(|(p, _, _)| path.starts_with(p))
                    .unwrap_or(&missing);
                let head = format!(
                    "HTTP/1.1 {head}content-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(body).await;
            }
        });
        (net, seen)
    }

    fn png(len: usize) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.resize(len, 7);
        bytes
    }

    fn redirect() -> String {
        format!("302 Found\r\nlocation: {STORE}\r\n")
    }

    fn want<'a>(folder: &'a Path, login: &'a str, offset: u64, length: u64) -> Wanted<'a> {
        Wanted {
            folder,
            max_bytes: 200 * 1024 * 1024,
            login,
            token: Some("gho_demo".into()),
            offset,
            length,
            width: None,
        }
    }

    const ASSET: &str = "/github.com/user-attachments/";
    const S3: &str = "/github-production-user-asset-6210df.s3.amazonaws.com/";

    #[tokio::test]
    async fn the_token_stays_at_github_and_a_kept_file_is_one_logins() {
        let (net, seen) = server(vec![
            (ASSET, redirect(), Vec::new()),
            (
                S3,
                "200 OK\r\ncontent-type: text/html\r\n".into(),
                png(3000),
            ),
        ])
        .await;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("media");
        let url = address(SHOT).unwrap();
        let first = part(&net, url.clone(), want(&folder, "ana", 0, 1000))
            .await
            .unwrap();
        assert_eq!((first.size, first.mime.as_str()), (3000, "image/png"));
        let end = part(&net, url.clone(), want(&folder, "Ana", 2500, 1000))
            .await
            .unwrap();
        assert_eq!((end.size, end.data.len()), (3000, 668));
        let past = part(&net, url.clone(), want(&folder, "ana", 9000, 1000))
            .await
            .unwrap();
        assert_eq!((past.size, past.data.as_str()), (3000, ""));
        {
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 2, "one fetch: {seen:?}");
            assert!(seen[0].contains("token gho_demo"));
            assert!(
                !seen[1].to_lowercase().contains("authorization"),
                "{}",
                seen[1]
            );
        }
        part(&net, url, want(&folder, "leo", 0, 10)).await.unwrap();
        assert_eq!(
            seen.lock().unwrap().len(),
            4,
            "another login fetches its own"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&folder), 0o700);
            for file in std::fs::read_dir(&folder).unwrap().flatten() {
                assert_eq!(mode(&file.path()), 0o600);
            }
        }
    }

    /// The other hosts serve pictures with a signature of their own, or to
    /// anybody: a token there is a token given away.
    #[tokio::test]
    async fn only_github_com_is_ever_shown_the_token() {
        let paths = [
            "/acme/shop/raw/main/a.png",
            "/acme/shop/main/a.png",
            "/1/a.png",
            "/1/2-3.png",
        ];
        for (host, path) in HOSTS.into_iter().zip(paths) {
            let (net, seen) = server(vec![("/", "200 OK\r\n".into(), png(100))]).await;
            let dir = tempfile::tempdir().unwrap();
            let url = address(&format!("https://{host}{path}")).unwrap_or_else(|| panic!("{host}"));
            part(&net, url, want(dir.path(), "ana", 0, 10))
                .await
                .unwrap();
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            let sent = seen[0].to_lowercase().contains("gho_demo");
            assert_eq!(sent, host == "github.com", "{host}: {}", seen[0]);
        }
    }

    #[tokio::test]
    async fn what_is_not_a_picture_or_goes_elsewhere_is_refused() {
        for (answers, wants) in [
            (
                vec![(
                    ASSET,
                    "200 OK\r\ncontent-type: image/png\r\n".to_string(),
                    b"<svg onload=alert(1)>".to_vec(),
                )],
                "unsupported",
            ),
            (
                vec![(
                    ASSET,
                    "302 Found\r\nlocation: https://evil.test/a.png\r\n".to_string(),
                    Vec::new(),
                )],
                "forbidden",
            ),
            (
                vec![(
                    ASSET,
                    "302 Found\r\nlocation: https://github.com/user-attachments/assets/again\r\n"
                        .to_string(),
                    Vec::new(),
                )],
                "github_error",
            ),
            (
                vec![(
                    ASSET,
                    "200 OK\r\n".to_string(),
                    png(PICTURE_BYTES as usize + 1),
                )],
                "too_big",
            ),
            (vec![], "not_found"),
            (
                vec![(ASSET, "403 Forbidden\r\n".to_string(), Vec::new())],
                "forbidden",
            ),
        ] {
            let (net, seen) = server(answers).await;
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path().join("media");
            let got = part(&net, address(SHOT).unwrap(), want(&folder, "ana", 0, 10)).await;
            assert_eq!(code(got.unwrap_err()), wants);
            assert!(
                seen.lock()
                    .unwrap()
                    .iter()
                    .all(|r| !r.contains("evil.test"))
            );
            assert_eq!(
                std::fs::read_dir(&folder).unwrap().count(),
                0,
                "{wants}: nothing is kept"
            );
        }
    }

    #[tokio::test]
    async fn two_that_ask_at_once_wait_for_one_fetch() {
        let (net, seen) = server(vec![(ASSET, "200 OK\r\n".into(), png(2_000_000))]).await;
        let dir = tempfile::tempdir().unwrap();
        let url = address(SHOT).unwrap();
        let (a, b) = tokio::join!(
            part(&net, url.clone(), want(dir.path(), "ana", 0, PART)),
            part(&net, url.clone(), want(dir.path(), "ana", PART, PART)),
        );
        assert_eq!((a.unwrap().size, b.unwrap().size), (2_000_000, 2_000_000));
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn the_files_read_longest_ago_leave_first() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        for (name, len, age) in [
            ("old", 60, 300),
            ("mid", 60, 200),
            ("new", 60, 100),
            ("left.part", 10, 7200),
            ("going.part", 10, 1),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, vec![0; len]).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(now - Duration::from_secs(age)).unwrap();
        }
        make_room(dir.path(), 130, &dir.path().join("new"));
        let mut left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["going.part", "mid", "new"]);
    }

    #[test]
    fn a_file_on_a_branch_is_read_again_after_a_while() {
        let now = SystemTime::now();
        let later = now + Duration::from_secs(7200);
        let shot = address(SHOT).unwrap();
        assert_eq!(name("ana", &shot, now), name("ANA", &shot, later));
        assert_ne!(name("ana", &shot, now), name("leo", &shot, now));
        let branch = address("https://github.com/acme/shop/raw/main/a.png").unwrap();
        assert_ne!(name("ana", &branch, now), name("ana", &branch, later));
        let sha = "9f2c1ab0".repeat(5);
        for (url, fixed) in [
            (
                "https://github.com/acme/shop/assets/1/2-3".to_string(),
                true,
            ),
            (
                "https://user-images.githubusercontent.com/1/2.png".into(),
                true,
            ),
            (
                format!("https://github.com/acme/shop/blob/{sha}/a.png"),
                true,
            ),
            (
                format!("https://raw.githubusercontent.com/acme/shop/{sha}/a.png"),
                true,
            ),
            (
                format!(
                    "https://raw.githubusercontent.com/acme/shop/{}/a.png",
                    &sha[..7]
                ),
                false,
            ),
            (
                format!("https://github.com/acme/shop/raw/main/{sha}/a.png"),
                false,
            ),
            // A branch may have any name.
            (
                "https://github.com/acme/shop/raw/x/assets/1/a.png".into(),
                false,
            ),
            (
                "https://private-user-images.githubusercontent.com/1/2.png".into(),
                false,
            ),
        ] {
            assert_eq!(is_fixed(&address(&url).unwrap()), fixed, "{url}");
        }
    }

    /// A real one, that takes many bytes.
    fn screen(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_fn(w, h, |x, y| {
            let n = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)).wrapping_mul(97);
            image::Rgb([n as u8, (n >> 8) as u8, (n >> 16) as u8])
        })
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
        out.into_inner()
    }

    fn small<'a>(folder: &'a Path, login: &'a str, offset: u64, length: u64) -> Wanted<'a> {
        Wanted {
            width: Some(384),
            ..want(folder, login, offset, length)
        }
    }

    #[tokio::test]
    async fn a_smaller_one_comes_in_parts_and_stays_one_logins() {
        let whole = screen(900, 1200);
        let (net, seen) = server(vec![(ASSET, "200 OK\r\n".into(), whole.clone())]).await;
        let dir = tempfile::tempdir().unwrap();
        let url = address(SHOT).unwrap();
        let decoded = |r: &MediaResponse| {
            let engine = base64::engine::general_purpose::STANDARD;
            engine.decode(&r.data).unwrap()
        };
        // Two at once: one fetch, and it is made once.
        let (first, rest) = tokio::join!(
            part(&net, url.clone(), small(dir.path(), "ana", 0, 1000)),
            part(&net, url.clone(), small(dir.path(), "ana", 1000, PART)),
        );
        let (first, rest) = (first.unwrap(), rest.unwrap());
        assert_eq!(first.mime, "image/jpeg");
        assert_eq!((first.width, first.height), (Some(900), Some(1200)));
        assert_eq!((rest.width, rest.height), (None, None));
        assert_eq!(first.size, rest.size);
        let bytes = [decoded(&first), decoded(&rest)].concat();
        assert_eq!(bytes.len() as u64, first.size);
        assert!(bytes.len() < whole.len() / 2);
        let picture = image::load_from_memory(&bytes).unwrap();
        assert_eq!((picture.width(), picture.height()), (384, 512));
        assert_eq!(seen.lock().unwrap().len(), 1);
        // The whole one is there too, and says the same of itself.
        let got = part(&net, url.clone(), want(dir.path(), "ana", 0, 1)).await;
        let got = got.unwrap();
        assert_eq!(got.size, whole.len() as u64);
        assert_eq!((got.width, got.height), (Some(900), Some(1200)));
        // The smaller one outlives it.
        let file = dir.path().join(name("ana", &url, SystemTime::now()));
        std::fs::remove_file(file).unwrap();
        let again = part(&net, url.clone(), small(dir.path(), "ana", 0, 1000)).await;
        let again = again.unwrap();
        assert_eq!((again.size, again.width), (first.size, Some(900)));
        assert_eq!(seen.lock().unwrap().len(), 1);
        part(&net, url, small(dir.path(), "leo", 0, 1))
            .await
            .unwrap();
        assert_eq!(
            seen.lock().unwrap().len(),
            2,
            "another login fetches its own"
        );
        #[cfg(unix)]
        for file in std::fs::read_dir(dir.path()).unwrap().flatten() {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    /// Whole in its first part and in every other: half of one and half of the
    /// other would be no picture.
    #[tokio::test]
    async fn what_cannot_be_smaller_is_answered_whole() {
        let mut video = b"\0\0\0\x20ftypisom".to_vec();
        video.resize(5000, 7);
        let mut cut = screen(900, 900);
        cut.truncate(cut.len() / 2);
        for (whole, tried) in [
            (png(3000), true),
            (cut, true),
            (screen(300, 300), true),
            (video, false),
        ] {
            let (net, seen) = server(vec![(ASSET, "200 OK\r\n".into(), whole.clone())]).await;
            let dir = tempfile::tempdir().unwrap();
            let url = address(SHOT).unwrap();
            for offset in [0, 1000, 0] {
                let got = part(&net, url.clone(), small(dir.path(), "ana", offset, 1000)).await;
                let got = got.unwrap();
                assert_eq!(got.size, whole.len() as u64);
                let from = offset as usize;
                let wants = &whole[from..from + 1000];
                let engine = base64::engine::general_purpose::STANDARD;
                assert_eq!(engine.decode(&got.data).unwrap(), wants);
            }
            assert_eq!(seen.lock().unwrap().len(), 1);
            let note = format!("{}-384", name("ana", &url, SystemTime::now()));
            let note = std::fs::metadata(dir.path().join(note));
            assert_eq!(note.ok().map(|m| m.len()), tried.then_some(0));
        }
    }

    /// There is room on the disk again before its next part: that is still of
    /// the whole one.
    #[tokio::test]
    async fn one_that_began_whole_ends_so() {
        let whole = screen(900, 1200);
        let (net, _) = server(vec![(ASSET, "200 OK\r\n".into(), whole.clone())]).await;
        let dir = tempfile::tempdir().unwrap();
        let url = address(SHOT).unwrap();
        let small_one = format!("{}-384", name("ana", &url, SystemTime::now()));
        // Nothing can be written where a folder is.
        let taken = part_of(&dir.path().join(small_one));
        std::fs::create_dir(&taken).unwrap();
        for offset in [0, 1000] {
            let got = part(&net, url.clone(), small(dir.path(), "ana", offset, 1000)).await;
            assert_eq!(got.unwrap().size, whole.len() as u64, "from {offset}");
            let _ = std::fs::remove_dir(&taken);
        }
        // Another login's never failed.
        let other = part(&net, url, small(dir.path(), "leo", 0, 1000)).await;
        assert!(other.unwrap().size < whole.len() as u64);
    }

    /// A WebP says after the picture how its camera was held, far from where it
    /// begins.
    #[tokio::test]
    async fn a_webp_is_as_tall_as_it_is_seen() {
        let photo = |turn: u8| {
            let mut out = Vec::new();
            let mut to = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
            let mut exif = b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
            exif.extend([turn, 0, 0, 0, 0, 0, 0]);
            image::ImageEncoder::set_exif_metadata(&mut to, exif).unwrap();
            let of = image::load_from_memory(&screen(1000, 600)).unwrap();
            of.write_with_encoder(to).unwrap();
            out
        };
        for (turn, wants) in [(6, (600, 1000)), (1, (1000, 600))] {
            let bytes = photo(turn);
            assert!(bytes.len() as u64 > 2 * HEAD);
            let (net, _) = server(vec![(ASSET, "200 OK\r\n".into(), bytes)]).await;
            let dir = tempfile::tempdir().unwrap();
            let mut cfg = Config::default();
            cfg.media.path = dir.path().to_str().unwrap().into();
            let url = address(SHOT).unwrap();
            // On its way, from the disk, and made smaller.
            for ask in [want, want, small] {
                let got = part(&net, url.clone(), ask(dir.path(), "ana", 0, 1)).await;
                let got = got.unwrap();
                assert_eq!(got.width.zip(got.height), Some(wants));
            }
            let mut all = media_in(&format!("![a]({SHOT})"));
            measure(&cfg, "ana", all.iter_mut()).await;
            assert_eq!(all[0].width.zip(all[0].height), Some(wants));
        }
    }

    #[tokio::test]
    async fn a_picture_read_before_says_how_large_it_is_to_who_read_it() {
        let (net, seen) = server(vec![(ASSET, "200 OK\r\n".into(), screen(90, 120))]).await;
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = Config::default();
        cfg.media.path = dir.path().to_str().unwrap().into();
        part(&net, address(SHOT).unwrap(), want(dir.path(), "ana", 0, 1))
            .await
            .unwrap();
        let text = format!("![a]({SHOT}) ![b]({SHOT}2) ![c](https://evil.test/a.png)");
        let sides = |all: &[Media]| {
            all.iter()
                .map(|m| m.width.zip(m.height))
                .collect::<Vec<_>>()
        };
        let mut all = media_in(&text);
        measure(&cfg, "ana", all.iter_mut()).await;
        assert_eq!(sides(&all), [Some((90, 120)), None, None]);
        let mut all = media_in(&text);
        measure(&cfg, "leo", all.iter_mut()).await;
        assert_eq!(sides(&all), [None; 3]);
        assert_eq!(seen.lock().unwrap().len(), 1, "nothing is fetched for it");
    }
}
