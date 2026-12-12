//! Pictures an ACP agent shows: an `image` chunk of its message, a
//! `resource` chunk with an image blob, a `resource_link` to an image file on
//! this machine, and an `image` in a tool call's content. Each is parked with
//! `session::put-attachment` as `image-<n>.<ext>` (`<n>` counts the turn's
//! pictures from 1) and written as the apps write a person's picture:
//! `{type: "image", mime, data, attachment_id}`. A picture that can't be
//! shown (over [`MAX_IMAGE_BYTES`], unreadable, or of a type the apps don't
//! draw) becomes the text `[image: <name or MIME type>, not shown]`; any
//! other `resource_link` becomes a markdown link to its URI. A local file is
//! a picture only when its own bytes are one: never by its name or the type
//! the agent gave.
//!
//! [`Pictures::prepare`] rewrites an update in place before the mapper reads
//! it, every `image` it carries included (whatever keys the agent put on
//! one): a resolved picture is a block built here, `{type: "image", mime,
//! data, attachment_id?}`. The mapper writes pictures only from an update
//! handed to [`Mapper::update_prepared`](crate::transcript::Mapper::update_prepared);
//! [`Mapper::update`](crate::transcript::Mapper::update) drops them.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use base64::Engine;
use serde_json::{Value, json};

use crate::host::Host;

/// The largest picture shown, decoded: the apps' attachment limit
/// (file-attachments D6).
pub const MAX_IMAGE_BYTES: u64 = 11 * 1024 * 1024;
const PUT_ATTACHMENT: &str = "session::put-attachment";
/// Up to 11 MB of base64 goes in one call.
const PUT_TIMEOUT_MS: u64 = 30_000;
const DELETE_ATTACHMENT: &str = "session::delete-attachment";
const DELETE_TIMEOUT_MS: u64 = 10_000;

/// The picture types the apps draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Png,
    Jpeg,
    Gif,
    Webp,
    Heic,
}

impl Kind {
    /// A MIME type's kind, its parameters ignored.
    pub fn from_mime(mime: &str) -> Option<Kind> {
        let base = mime.split(';').next().unwrap_or_default().trim();
        match base.to_ascii_lowercase().as_str() {
            "image/png" => Some(Kind::Png),
            "image/jpeg" | "image/jpg" | "image/pjpeg" => Some(Kind::Jpeg),
            "image/gif" => Some(Kind::Gif),
            "image/webp" => Some(Kind::Webp),
            "image/heic" | "image/heif" | "image/heic-sequence" | "image/heif-sequence" => {
                Some(Kind::Heic)
            }
            _ => None,
        }
    }

    /// The kind a file name's extension says, compared ignoring case.
    pub fn from_extension(name: &str) -> Option<Kind> {
        let (_, extension) = name.rsplit_once('.')?;
        match extension.to_ascii_lowercase().as_str() {
            "png" => Some(Kind::Png),
            "jpg" | "jpeg" => Some(Kind::Jpeg),
            "gif" => Some(Kind::Gif),
            "webp" => Some(Kind::Webp),
            "heic" | "heif" => Some(Kind::Heic),
            _ => None,
        }
    }

    /// What a file's first bytes say it is.
    pub fn sniff(bytes: &[u8]) -> Option<Kind> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Kind::Png)
        } else if bytes.starts_with(b"\xff\xd8\xff") {
            Some(Kind::Jpeg)
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            Some(Kind::Gif)
        } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            Some(Kind::Webp)
        } else if bytes.len() >= 12
            && &bytes[4..8] == b"ftyp"
            && matches!(
                &bytes[8..12],
                b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"mif1" | b"msf1"
            )
        {
            Some(Kind::Heic)
        } else {
            None
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Kind::Png => "image/png",
            Kind::Jpeg => "image/jpeg",
            Kind::Gif => "image/gif",
            Kind::Webp => "image/webp",
            Kind::Heic => "image/heic",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Kind::Png => "png",
            Kind::Jpeg => "jpg",
            Kind::Gif => "gif",
            Kind::Webp => "webp",
            Kind::Heic => "heic",
        }
    }
}

/// What a picture becomes in the reply.
#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    /// session-manager's `image` block, its bytes inline.
    Image(Value),
    Text(String),
}

impl Shown {
    /// As the `content` of an `agent_message_chunk` the mapper reads.
    fn into_content(self) -> Value {
        match self {
            Shown::Image(block) => block,
            Shown::Text(text) => json!({"type": "text", "text": text}),
        }
    }
}

/// The text a picture that can't be shown leaves.
pub fn not_shown(what: &str) -> String {
    format!("[image: {what}, not shown]")
}

/// `[name](uri)`: the name's brackets escaped, a URI with spaces or
/// parentheses in angle brackets.
pub fn markdown_link(name: &str, uri: &str) -> String {
    let name = if name.trim().is_empty() { uri } else { name };
    let name = name.replace('[', "\\[").replace(']', "\\]");
    if uri.contains([' ', '(', ')', '<', '>']) {
        format!("[{name}](<{}>)", uri.replace('>', "%3E"))
    } else {
        format!("[{name}]({uri})")
    }
}

/// The decoded size of standard base64, without decoding it.
pub fn decoded_len(data: &str) -> u64 {
    let data = data.trim_end();
    let padding = data.bytes().rev().take_while(|b| *b == b'=').count() as u64;
    (data.len() as u64 / 4 * 3
        + match data.len() % 4 {
            2 => 1,
            3 => 2,
            _ => 0,
        })
    .saturating_sub(padding)
}

/// The first bytes of standard base64, for sniffing.
fn head(data: &str) -> Vec<u8> {
    let cut = data.len().min(32) / 4 * 4;
    base64::engine::general_purpose::STANDARD
        .decode(&data.as_bytes()[..cut])
        .unwrap_or_default()
}

/// The local file a URI names: a `file://` URI (host empty or `localhost`,
/// percent-decoded) or an absolute path.
pub fn local_path(uri: &str) -> Option<PathBuf> {
    if let Some(rest) = uri.strip_prefix("file://") {
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        if !rest.starts_with('/') {
            return None;
        }
        let path = percent_decode(rest)?;
        return Some(PathBuf::from(native_path(path)));
    }
    Path::new(uri).is_absolute().then(|| PathBuf::from(uri))
}

/// A file URI's path as the platform writes it: on Windows `/C:/x.png`
/// (from `file:///C:/x.png`) is `C:/x.png`; elsewhere it is as it came.
fn native_path(path: String) -> String {
    if cfg!(windows)
        && let Some(drive) = drive_path(&path)
    {
        return drive.to_string();
    }
    path
}

/// The path after the slash a file URI puts before a drive letter:
/// `/C:/x.png` is `C:/x.png`; any other path has none.
fn drive_path(path: &str) -> Option<&str> {
    let bytes = path.as_bytes();
    let drive =
        bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':';
    (drive && matches!(bytes.get(3), None | Some(b'/'))).then(|| &path[1..])
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// What an `image` block is called in the not-shown line: its file's name,
/// else its MIME type.
fn image_what(content: &Value) -> String {
    let mime = content["mimeType"].as_str().unwrap_or_default();
    let uri = content["uri"].as_str().unwrap_or_default();
    match file_name(uri) {
        Some(name) if !uri.is_empty() => name,
        _ if !mime.is_empty() => mime.to_string(),
        _ => "image".to_string(),
    }
}

/// The text a chunk's picture becomes when [`Pictures::prepare`] did not
/// resolve it (one the agent sends between turns, or a sub-agent's): an
/// `image`, or a `resource` with an image blob, is the not-shown line,
/// whatever keys it carries; a `resource_link` is a markdown link to its
/// URI, never opened. `None` for any other content.
pub fn unresolved(content: &Value) -> Option<String> {
    match content.get("type").and_then(Value::as_str)? {
        "image" => Some(not_shown(&image_what(content))),
        "resource" => {
            let resource = &content["resource"];
            resource["blob"].as_str()?;
            let mime = resource["mimeType"].as_str().unwrap_or_default();
            let uri = resource["uri"].as_str().unwrap_or_default();
            let named = mime.is_empty() && Kind::from_extension(uri).is_some();
            let what = || file_name(uri).unwrap_or_else(|| mime.to_string());
            (mime.starts_with("image/") || named).then(|| not_shown(&what()))
        }
        "resource_link" => {
            let uri = content["uri"].as_str().unwrap_or_default();
            let name = content["name"].as_str().unwrap_or_default();
            Some(markdown_link(name, uri))
        }
        _ => None,
    }
}

/// The last segment of a path or URI, for a name.
fn file_name(uri: &str) -> Option<String> {
    let path = uri.split(['?', '#']).next().unwrap_or_default();
    let last = path.rsplit('/').next().filter(|s| !s.is_empty())?;
    Some(percent_decode(last).unwrap_or_else(|| last.to_string()))
}

/// Blanks the base64 a tool's raw output carries: a string equal to one of
/// `known` (the call's pictures), a `data:image/…;base64,` URL, and the
/// `data` of an object that says it is an image (`type` `image`, an image
/// MIME type under `mimeType`, `mime_type`, `media_type` or `mime`, or
/// `type` `base64` with no MIME type, right under an `image` object, as an
/// Anthropic image's `source`). Each becomes `"<image>"`; the base64 of
/// anything else (a PDF `document`, say) stays.
pub fn blank_images(value: &mut Value, known: &[&str]) {
    blank(value, known, false);
}

/// [`blank_images`]; `in_image`: `value` is a field of an `image` object.
fn blank(value: &mut Value, known: &[&str], in_image: bool) {
    match value {
        Value::String(s) => {
            let data_url = s.starts_with("data:image/") && s.contains(";base64,");
            if data_url || known.contains(&s.as_str()) {
                *s = "<image>".into();
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| blank(v, known, false)),
        Value::Object(map) => {
            let kind = map.get("type").and_then(Value::as_str);
            let mimes: Vec<&str> = ["mimeType", "mime_type", "media_type", "mime"]
                .iter()
                .filter_map(|k| map.get(*k).and_then(Value::as_str))
                .collect();
            let image_mime = mimes.iter().any(|m| m.starts_with("image/"));
            let image_source = kind == Some("base64") && in_image && mimes.is_empty();
            let image = kind == Some("image");
            if (image || image_mime || image_source)
                && let Some(Value::String(data)) = map.get_mut("data")
                && !data.is_empty()
            {
                *data = "<image>".into();
            }
            map.values_mut().for_each(|v| blank(v, known, image));
        }
        _ => {}
    }
}

/// `update` carries what [`Pictures::prepare`] resolves: a message chunk's
/// `image`, `resource` or `resource_link`, or an image in a tool call's
/// content. Any other is the same prepared or not.
pub fn carries_pictures(update: &Value) -> bool {
    match update.get("sessionUpdate").and_then(Value::as_str) {
        Some("agent_message_chunk") => matches!(
            update["content"]["type"].as_str(),
            Some("image" | "resource" | "resource_link")
        ),
        Some("tool_call" | "tool_call_update") => {
            update["content"].as_array().is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item["type"] == "content" && item["content"]["type"] == "image")
            })
        }
        _ => false,
    }
}

/// A picture to park: its kind and its bytes as base64.
struct Picture {
    kind: Kind,
    data: String,
}

/// One turn's pictures, parked in its session. A clone shares the count and
/// the list of what was parked, so an update can be prepared apart from
/// the turn and dropped half-way.
#[derive(Clone)]
pub struct Pictures {
    host: Arc<dyn Host>,
    session_id: String,
    parked: Arc<Mutex<Parked>>,
    max_bytes: u64,
}

#[derive(Default)]
struct Parked {
    /// The pictures named so far, `image-<n>`.
    count: u32,
    /// The attachment ids session-manager gave, in order.
    ids: Vec<String>,
}

impl Pictures {
    pub fn new(host: Arc<dyn Host>, session_id: &str) -> Pictures {
        Pictures {
            host,
            session_id: session_id.to_string(),
            parked: Arc::default(),
            max_bytes: MAX_IMAGE_BYTES,
        }
    }

    fn parked(&self) -> MutexGuard<'_, Parked> {
        self.parked.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The attachment ids parked so far, in order.
    pub fn ids(&self) -> Vec<String> {
        self.parked().ids.clone()
    }

    /// Deletes the parked pictures `ids` (`session::delete-attachment`):
    /// ones no write of the turn holds, as a tool's snapshot a later one
    /// replaced, or a picture whose update was dropped. session-manager
    /// refuses one a transcript entry points at, so a held one stays.
    pub async fn delete(&self, ids: &[String]) {
        for id in ids {
            let payload = json!({"session_id": self.session_id, "attachment_id": id});
            if let Err(error) = self
                .host
                .call(DELETE_ATTACHMENT, payload, DELETE_TIMEOUT_MS)
                .await
            {
                tracing::warn!(session_id = %self.session_id, attachment_id = %id, %error, "could not delete an unused picture");
            }
        }
    }

    /// A smaller cap, for tests.
    pub fn with_max_bytes(mut self, max_bytes: u64) -> Pictures {
        self.max_bytes = max_bytes;
        self
    }

    /// Resolves, in place, the pictures `update` carries: an
    /// `agent_message_chunk`'s `content`, and each image item of a tool
    /// call's `content`. Anything else is left as it is.
    pub async fn prepare(&mut self, update: &mut Value) {
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("agent_message_chunk") => {
                let Some(content) = update.get_mut("content") else {
                    return;
                };
                if let Some(shown) = self.message_content(content).await {
                    *content = shown.into_content();
                }
            }
            Some("tool_call" | "tool_call_update") => {
                let Some(items) = update.get_mut("content").and_then(Value::as_array_mut) else {
                    return;
                };
                for item in items {
                    if item["type"] == "content" && item["content"]["type"] == "image" {
                        let shown = self.image(&item["content"]).await;
                        item["content"] = shown.into_content();
                    }
                }
            }
            _ => {}
        }
    }

    /// An `agent_message_chunk`'s content as the reply shows it; `None`
    /// leaves it as it is (text, or a kind the reply never shows).
    async fn message_content(&mut self, content: &Value) -> Option<Shown> {
        match content.get("type").and_then(Value::as_str)? {
            "image" => Some(self.image(content).await),
            "resource" => self.resource(&content["resource"]).await,
            "resource_link" => Some(self.link(content).await),
            _ => None,
        }
    }

    /// An ACP `image` content block. One with no data but a local `uri` is
    /// read from that file when its bytes are a picture.
    async fn image(&mut self, content: &Value) -> Shown {
        let data = content["data"].as_str().unwrap_or_default();
        let mime = content["mimeType"].as_str().unwrap_or_default();
        let uri = content["uri"].as_str().unwrap_or_default();
        let what = image_what(content);
        if data.is_empty() {
            let local = match local_path(uri) {
                Some(path) => self.file(&path).await,
                None => Local::Other,
            };
            return match local {
                Local::Picture(picture) => self.park(picture).await,
                Local::TooBig | Local::Other => Shown::Text(not_shown(&what)),
            };
        }
        self.inline(data, mime, &what).await
    }

    /// Base64 bytes the agent sent, of MIME type `mime` (sniffed when that
    /// names no kind the apps draw).
    async fn inline(&mut self, data: &str, mime: &str, what: &str) -> Shown {
        if decoded_len(data) > self.max_bytes {
            return Shown::Text(not_shown(what));
        }
        // Sniffed only without a type: one that names another (an SVG,
        // say) is not shown.
        let kind = match mime {
            "" => Kind::sniff(&head(data)),
            mime => Kind::from_mime(mime),
        };
        let Some(kind) = kind else {
            return Shown::Text(not_shown(what));
        };
        self.park(Picture {
            kind,
            data: data.to_string(),
        })
        .await
    }

    /// A `resource` chunk: shown when it is an image blob; any other
    /// resource is left out of the reply, as before.
    async fn resource(&mut self, resource: &Value) -> Option<Shown> {
        let blob = resource["blob"].as_str()?;
        let mime = resource["mimeType"].as_str().unwrap_or_default();
        let uri = resource["uri"].as_str().unwrap_or_default();
        let named = Kind::from_extension(uri).filter(|_| mime.is_empty());
        if !mime.starts_with("image/") && named.is_none() {
            return None;
        }
        let what = file_name(uri).unwrap_or_else(|| mime.to_string());
        let mime = match named {
            Some(kind) => kind.mime(),
            None => mime,
        };
        Some(self.inline(blob, mime, &what).await)
    }

    /// A `resource_link`: a local file whose bytes are a picture is read and
    /// shown; anything else is a markdown link to its URI (never fetched:
    /// D2).
    async fn link(&mut self, content: &Value) -> Shown {
        let uri = content["uri"].as_str().unwrap_or_default();
        let name = content["name"].as_str().unwrap_or_default();
        let mime = content["mimeType"].as_str().unwrap_or_default();
        let link = || Shown::Text(markdown_link(name, uri));
        let Some(path) = local_path(uri) else {
            return link();
        };
        // A name or type that says it is something else isn't even opened.
        let named_other = path.extension().is_some_and(|e| {
            !e.is_empty() && Kind::from_extension(&path.to_string_lossy()).is_none()
        }) || (!mime.is_empty() && Kind::from_mime(mime).is_none());
        if named_other {
            return link();
        }
        let what = match name.trim() {
            "" => file_name(uri).unwrap_or_else(|| uri.to_string()),
            name => name.to_string(),
        };
        match self.file(&path).await {
            Local::Picture(picture) => self.park(picture).await,
            Local::TooBig => Shown::Text(not_shown(&what)),
            Local::Other => link(),
        }
    }

    /// A local file, read only when its own bytes are a picture: its name
    /// and the type the agent gave never make another file one (they would
    /// let an agent show any file it can name, past its permission card).
    async fn file(&mut self, path: &Path) -> Local {
        let max = self.max_bytes;
        let path = path.to_path_buf();
        tokio::task::spawn_blocking(move || read_picture(&path, max))
            .await
            .unwrap_or(Local::Other)
    }

    /// Parks the picture as `image-<n>.<ext>`; without an id (an engine
    /// that can't store files, say) the block keeps its bytes alone.
    async fn park(&mut self, picture: Picture) -> Shown {
        let n = {
            let mut parked = self.parked();
            parked.count += 1;
            parked.count
        };
        let name = format!("image-{n}.{}", picture.kind.extension());
        let mime = picture.kind.mime();
        let payload = json!({
            "session_id": self.session_id,
            "name": name,
            "mime": mime,
            "data": picture.data,
        });
        let parked = self
            .host
            .call(PUT_ATTACHMENT, payload, PUT_TIMEOUT_MS)
            .await;
        let mut block = json!({"type": "image", "mime": mime, "data": picture.data});
        match parked {
            Ok(answer) => match answer.pointer("/attachment/attachment_id") {
                Some(Value::String(id)) => {
                    self.parked().ids.push(id.clone());
                    block["attachment_id"] = json!(id);
                }
                _ => {
                    tracing::warn!(session_id = %self.session_id, "session::put-attachment answered no attachment id");
                }
            },
            Err(error) => {
                tracing::warn!(session_id = %self.session_id, %error, "could not park a picture of the reply; it stays inline");
            }
        }
        Shown::Image(block)
    }
}

/// What a local file an agent named turned out to be.
enum Local {
    /// A picture of at most the cap.
    Picture(Picture),
    /// A picture past the cap.
    TooBig,
    /// Not a regular file, unreadable, or not a picture.
    Other,
}

/// The regular file at `path` (symlinks followed) and its metadata; `None`
/// for anything else. Opened without blocking, so a FIFO or a device never
/// holds the turn.
#[cfg(unix)]
fn open_regular(path: &Path) -> Option<(std::fs::File, std::fs::Metadata)> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    meta.is_file().then_some((file, meta))
}

/// [`open_regular`] on Windows: a path that isn't a regular file (a named
/// pipe, a device) is never opened.
#[cfg(not(unix))]
fn open_regular(path: &Path) -> Option<(std::fs::File, std::fs::Metadata)> {
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    meta.is_file().then_some((file, meta))
}

/// The picture in the regular file at `path` (symlinks followed): its
/// first bytes are sniffed before the rest is read, and at most `max`
/// bytes are. Anything but a regular file is [`Local::Other`].
fn read_picture(path: &Path, max: u64) -> Local {
    let Some((mut file, meta)) = open_regular(path) else {
        return Local::Other;
    };
    let mut head = [0u8; 16];
    let Ok(n) = file.read(&mut head) else {
        return Local::Other;
    };
    if Kind::sniff(&head[..n]).is_none() {
        return Local::Other;
    }
    if meta.len() > max {
        return Local::TooBig;
    }
    let mut bytes = head[..n].to_vec();
    if file
        .take((max + 1).saturating_sub(n as u64))
        .read_to_end(&mut bytes)
        .is_err()
    {
        return Local::Other;
    }
    if bytes.len() as u64 > max {
        return Local::TooBig;
    }
    match Kind::sniff(&bytes) {
        Some(kind) => Local::Picture(Picture {
            kind,
            data: base64::engine::general_purpose::STANDARD.encode(&bytes),
        }),
        None => Local::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    const HEIC: &[u8] = b"\0\0\0\x18ftypheic\0\0\0\0";

    #[test]
    fn kinds_come_from_the_type_the_name_or_the_bytes() {
        assert_eq!(Kind::from_mime("image/PNG"), Some(Kind::Png));
        assert_eq!(Kind::from_mime("image/jpeg; q=1"), Some(Kind::Jpeg));
        assert_eq!(Kind::from_mime("image/heif"), Some(Kind::Heic));
        assert_eq!(Kind::from_mime("image/svg+xml"), None);
        assert_eq!(Kind::from_extension("/a/b/Shot.JPEG"), Some(Kind::Jpeg));
        assert_eq!(Kind::from_extension("x.svg"), None);
        assert_eq!(Kind::from_extension("noext"), None);
        assert_eq!(Kind::sniff(PNG), Some(Kind::Png));
        assert_eq!(Kind::sniff(HEIC), Some(Kind::Heic));
        assert_eq!(Kind::sniff(b"<svg"), None);
        assert_eq!(Kind::Jpeg.extension(), "jpg");
    }

    #[test]
    fn decoded_len_counts_padding() {
        let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        for n in 0..10 {
            assert_eq!(decoded_len(&b64(&vec![1u8; n])), n as u64, "{n}");
        }
    }

    #[test]
    fn local_paths_are_file_uris_or_absolute_paths() {
        assert_eq!(
            local_path("file:///tmp/a%20b.png"),
            Some(PathBuf::from("/tmp/a b.png"))
        );
        assert_eq!(
            local_path("file://localhost/x.png"),
            Some(PathBuf::from("/x.png"))
        );
        #[cfg(unix)]
        assert_eq!(local_path("/abs/y.gif"), Some(PathBuf::from("/abs/y.gif")));
        #[cfg(windows)]
        {
            assert_eq!(
                local_path(r"C:\abs\y.gif"),
                Some(PathBuf::from(r"C:\abs\y.gif"))
            );
            assert_eq!(
                local_path("file:///C:/Users/a%20b/y.gif"),
                Some(PathBuf::from("C:/Users/a b/y.gif"))
            );
        }
        assert_eq!(local_path("file://host/x.png"), None);
        assert_eq!(local_path("https://example.com/x.png"), None);
        assert_eq!(local_path("rel/x.png"), None);
    }

    #[test]
    fn a_file_uri_names_a_windows_drive_after_its_slash() {
        assert_eq!(drive_path("/C:/Users/x.png"), Some("C:/Users/x.png"));
        assert_eq!(drive_path("/d:"), Some("d:"));
        assert_eq!(drive_path("/tmp/x.png"), None);
        assert_eq!(drive_path("/C:x.png"), None);
        assert_eq!(drive_path("/1:/x.png"), None);
        assert_eq!(drive_path("C:/x.png"), None);
    }

    #[test]
    fn links_escape_their_name_and_odd_uris() {
        assert_eq!(
            markdown_link("spec.pdf", "https://x.test/spec.pdf"),
            "[spec.pdf](https://x.test/spec.pdf)"
        );
        assert_eq!(
            markdown_link("a [b]", "file:///a b.txt"),
            "[a \\[b\\]](<file:///a b.txt>)"
        );
        assert_eq!(markdown_link("", "/x.txt"), "[/x.txt](/x.txt)");
    }

    #[test]
    fn raw_output_loses_its_base64() {
        let mut raw = json!([
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}},
            {"type": "text", "text": "kept"},
            {"nested": {"mimeType": "image/gif", "data": "BBBB"}},
            "data:image/png;base64,CCCC",
            "KNOWN",
            {"type": "text", "data": "not an image"},
            {"type": "image", "source": {"type": "base64", "data": "DDDD"}},
        ]);
        blank_images(&mut raw, &["KNOWN"]);
        assert_eq!(
            raw,
            json!([
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "<image>"}},
                {"type": "text", "text": "kept"},
                {"nested": {"mimeType": "image/gif", "data": "<image>"}},
                "<image>",
                "<image>",
                {"type": "text", "data": "not an image"},
                {"type": "image", "source": {"type": "base64", "data": "<image>"}},
            ])
        );
    }

    #[test]
    fn base64_that_is_not_a_picture_stays() {
        let document = json!({"type": "document", "source": {"type": "base64", "media_type": "application/pdf", "data": "JVBERi0xLjc="}});
        let bare = json!({"type": "base64", "data": "JVBERi0xLjc="});
        for value in [document, bare] {
            let mut raw = value.clone();
            blank_images(&mut raw, &[]);
            assert_eq!(raw, value);
        }
    }
}
