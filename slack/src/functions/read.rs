//! `slack::files::read`: a Slack file in a form the model can use. A text file
//! and a PDF (converted by the `pdf` worker) come back as text, one window at a
//! time; a picture, and the first page of a scanned PDF, as an image block.

use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::download::{Found, find};
use crate::clients::slack::Route;
use crate::deps::Deps;

/// Bytes of text, and of a picture, in one answer. The harness drops a result of
/// more than 256 KB, with the content counted twice, and the model gets no more
/// than 80 KB of a text.
const RESULT_TEXT: usize = 60_000;
const RESULT_PICTURE: u64 = 95_000;
/// The largest picture that goes with a message. The pictures of a conversation
/// are sent again on each turn, and a provider refuses the turn when they pass
/// 32 MB together or one of them this many pixels a side.
pub const MESSAGE_PICTURE: u64 = 1_000_000;
const PICTURE_EDGE: u64 = 8_000;
/// Slack's previews of a picture, the largest first.
const PREVIEWS: [&str; 6] = [
    "thumb_1024",
    "thumb_960",
    "thumb_720",
    "thumb_480",
    "thumb_360",
    "thumb_160",
];
const PDF_TIMEOUT_MS: u64 = 30_000;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadReq {
    /// File id, e.g. `F0123ABC`.
    pub file: String,
    /// The configured Slack workspace the file is in (a name from `workspaces`,
    /// or `default`). Absent means the default workspace.
    #[serde(default)]
    pub workspace: Option<String>,
    /// Character of the text to start at: a long text says where it goes on.
    #[serde(default)]
    pub offset: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReadResponse {
    pub content: Vec<Block>,
}

/// A piece of a message to the model, as the harness takes it.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Text {
        text: String,
    },
    Image {
        mime: String,
        /// Base64.
        data: String,
    },
}

/// What is in a file: text, a picture, or both.
#[derive(Debug, Default)]
pub struct Content {
    pub text: String,
    pub picture: Option<Block>,
}

fn fail(message: impl std::fmt::Display) -> Error {
    Error::Handler(format!("files.read: {message}"))
}

pub async fn read(deps: &Deps, req: ReadReq) -> Result<ReadResponse, Error> {
    let content = content(deps, &req.file, req.workspace, RESULT_PICTURE).await?;
    let mut blocks = Vec::new();
    if !content.text.is_empty() || content.picture.is_none() {
        let text = window(&content.text, req.offset, RESULT_TEXT, in_json);
        blocks.push(Block::Text { text });
    }
    blocks.extend(content.picture);
    Ok(ReadResponse { content: blocks })
}

/// Bytes of a character in the JSON of a result.
fn in_json(c: char) -> usize {
    match c {
        '"' | '\\' | '\n' | '\r' | '\t' => 2,
        c if c.is_ascii_control() => 6,
        c => c.len_utf8(),
    }
}

/// `text` from character `offset` on, at most `bytes` of it by `size`, and where
/// the rest starts.
pub fn window(text: &str, offset: usize, bytes: usize, size: fn(char) -> usize) -> String {
    let mut left = bytes;
    let fits = |c: &char| match left.checked_sub(size(*c)) {
        Some(rest) => {
            left = rest;
            true
        }
        None => false,
    };
    let mut out: String = text.chars().skip(offset).take_while(fits).collect();
    let total = text.chars().count();
    let end = offset.saturating_add(out.chars().count());
    if end < total {
        out.push_str(&format!(
            "\n[cut at character {end} of {total}: slack::files::read goes on from offset {end}]"
        ));
    }
    out
}

/// Whether [`content`] can read a file of this type.
pub fn is_picture(mime: &str) -> bool {
    mime.starts_with("image/") && !mime.ends_with("+xml")
}

pub fn is_pdf(mime: &str) -> bool {
    mime == "application/pdf"
}

/// What the file holds, with a picture of at most `max_picture` bytes.
pub async fn content(
    deps: &Deps,
    file: &str,
    workspace: Option<String>,
    max_picture: u64,
) -> Result<Content, Error> {
    let route = Route {
        workspace,
        use_user_token: false,
    };
    let found = find(deps, file, &route).await?;
    let mime = found.text("mimetype").unwrap_or_default();
    if is_picture(mime) {
        return picture(deps, &found, max_picture).await;
    }
    let max = deps.cfg().await.max_download_bytes;
    let bytes = found.original(deps, max).await?;
    if is_pdf(mime) {
        return pdf(deps, &found, &bytes, max_picture).await;
    }
    let text = String::from_utf8(bytes).map_err(|_| {
        fail("it is not text, a PDF or a picture; slack::files::download returns its bytes")
    })?;
    Ok(Content {
        text,
        picture: None,
    })
}

/// The picture itself, or the largest preview that fits of one that is too large
/// or in a format models do not take (HEIC). Slack says the size of each picture
/// it could open: without one the file may be broken, and a provider would refuse
/// it on every later turn.
async fn picture(deps: &Deps, found: &Found, max: u64) -> Result<Content, Error> {
    let side = |key: &str| found.file.get(key).and_then(Value::as_u64);
    let size = side("original_w").zip(side("original_h"));
    let mut last = fail("Slack has no preview of this picture");
    if size.is_some_and(|(w, h)| w.max(h) <= PICTURE_EDGE) {
        match found.original(deps, max).await {
            Ok(bytes) => {
                if let Some(block) = image(&bytes) {
                    return Ok(Content {
                        text: String::new(),
                        picture: Some(block),
                    });
                }
            }
            Err(error) => last = error,
        }
    }
    for key in PREVIEWS {
        if found.text(key).is_some() {
            match found.get(deps, key, max).await {
                Ok(bytes) => {
                    if let Some(block) = image(&bytes) {
                        let of = size.map_or(String::new(), |(w, h)| format!(" of {w}x{h} pixels"));
                        return Ok(Content {
                            text: format!("[A smaller preview of the picture{of}.]"),
                            picture: Some(block),
                        });
                    }
                }
                Err(error) => last = error,
            }
        }
    }
    Err(last)
}

/// An image block, by what the bytes are and not by what the file says: a
/// provider refuses a picture under the wrong type.
fn image(bytes: &[u8]) -> Option<Block> {
    let mime = match bytes {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xff, 0xd8, 0xff, ..] => "image/jpeg",
        [b'G', b'I', b'F', b'8', ..] => "image/gif",
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => "image/webp",
        _ => return None,
    };
    Some(Block::Image {
        mime: mime.into(),
        data: STANDARD.encode(bytes),
    })
}

async fn pdf(deps: &Deps, found: &Found, bytes: &[u8], max_picture: u64) -> Result<Content, Error> {
    let request = CallRequest {
        function_id: "pdf::to-markdown".into(),
        payload: json!({ "bytes_base64": STANDARD.encode(bytes), "max_chars": 0 }),
        action: None,
        timeout_ms: Some(PDF_TIMEOUT_MS),
    };
    let answer = deps.iii.call(request).await.map_err(|error| match &error {
        Error::Remote { code, .. } if code.eq_ignore_ascii_case("function_not_found") => {
            fail("reading a PDF needs the `pdf` worker on this engine")
        }
        _ => fail(error),
    })?;
    let mut text = answer["body"]["text"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_string();
    let scanned = &answer["pages_needing_ocr"];
    if text.is_empty() {
        return Ok(Content {
            text: format!(
                "[A PDF of {} page(s) with no text in it, such as a scan. The picture is its first page.]",
                answer["page_count"]
            ),
            picture: match found.get(deps, "thumb_pdf", max_picture).await {
                Ok(bytes) => image(&bytes),
                Err(_) => None,
            },
        });
    }
    if scanned.as_array().is_some_and(|pages| !pages.is_empty()) {
        text.push_str(&format!("\n[Pages {scanned} are pictures without text.]"));
    }
    Ok(Content {
        text,
        picture: None,
    })
}

pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    super::register(
        iii,
        deps,
        "slack::files::read",
        "Read a Slack file by its id: the text of a text file or a PDF, or a small version of a picture. A picture sent with the message itself arrives larger.",
        None,
        |d, req: ReadReq| async move { read(&d, req).await },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_says_where_it_goes_on() {
        let first = window("ééééé", 1, 5, char::len_utf8);
        assert!(first.starts_with("éé\n[cut at character 3 of 5"));
        assert!(first.ends_with("from offset 3]"));
        assert_eq!(window("ééééé", 3, 5, char::len_utf8), "éé");
        assert_eq!(window("abc", 9, 5, char::len_utf8), "");
        for text in ["a\0\"\n\\é\u{7f}", "\t\r\u{8}\u{1f}"] {
            let size: usize = text.chars().map(in_json).sum();
            assert!(size + 2 >= serde_json::to_string(text).unwrap().len());
        }
    }

    #[test]
    fn a_picture_is_what_its_bytes_say() {
        assert!(
            matches!(image(b"\x89PNG\r\n"), Some(Block::Image { mime, .. }) if mime == "image/png")
        );
        assert!(
            matches!(image(b"RIFF1234WEBPVP8 "), Some(Block::Image { mime, .. }) if mime == "image/webp")
        );
        assert_eq!(image(b"\0\0\0\x18ftypheic"), None);
        assert_eq!(image(b"<html>"), None);
    }
}
