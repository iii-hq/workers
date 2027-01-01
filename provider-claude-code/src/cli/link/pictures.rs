//! Images for Claude Code's input. The paths stay in the prompt so the
//! person can ask Claude to edit one, and a restart reads those same files.

use crate::cli::worker::Worker;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

/// Below the API's 5 MB per image, including the base64 overhead. All the
/// pictures together encode to at most 4 MiB, as for results in `chat.rs`.
const PICTURE: usize = 2 * 1024 * 1024;
const MESSAGE: usize = 3 * 1024 * 1024;
/// Stay within the API's allowance for full-size images.
const COUNT: usize = 20;

fn mime(bytes: &[u8]) -> Option<&'static str> {
    // As in attachment-download: a phone's copy can differ from the original.
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

impl Worker {
    pub(crate) async fn pictures(self: &Arc<Self>, id: &str, files: &[PathBuf]) -> Vec<Value> {
        if files.is_empty() {
            return Vec::new();
        }
        let copies = self
            .with(id, |s| {
                if s.delegated || s.limited {
                    return Vec::new();
                }
                files
                    .iter()
                    .filter_map(|file| s.copies.iter().rev().find(|c| c.path() == file).cloned())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let me = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut room = MESSAGE;
            let mut images = Vec::new();
            for copy in copies {
                if images.len() == COUNT || room == 0 {
                    break;
                }
                if !me.is_ours(copy.path()) {
                    continue;
                }
                let Some(bytes) = copy.read_copy(room.min(PICTURE)) else {
                    continue;
                };
                let Some(mime) = mime(&bytes) else { continue };
                room -= bytes.len().next_multiple_of(3);
                images.push(json!({"type":"image", "source":{
                    "type":"base64", "media_type":mime, "data":STANDARD.encode(bytes)
                }}));
            }
            images
        })
        .await
        .unwrap_or_default()
    }
}

/// Claude Code reads a skill command only in the last text block.
pub(crate) fn with_text(
    mut images: Vec<Value>,
    prompt: String,
    skill: Option<Vec<Value>>,
) -> Value {
    match skill {
        Some(blocks) => images.extend(blocks),
        None if images.is_empty() => return prompt.into(),
        None => images.push(json!({"type":"text", "text":prompt})),
    }
    Value::Array(images)
}

pub(crate) fn image_blocks(message: &mut Value) -> impl Iterator<Item = &mut Value> {
    let blocks = match message {
        Value::Array(blocks) => Some(blocks),
        _ => message.get_mut("content").and_then(Value::as_array_mut),
    };
    blocks
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "image")
}

/// The file or its stored attachment id is enough for another start.
pub(crate) fn omit_data(message: &mut Value) {
    for block in image_blocks(message) {
        if let Some(fields) = block.as_object_mut() {
            fields.remove("data");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::sess::Sess;
    use crate::cli::worker::tests_support::worker;

    #[tokio::test]
    async fn pictures_share_one_budget_and_a_large_one_leaves_room_for_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        w.world().sessions.insert("c1".into(), Sess::new("c1", "/"));
        let block = |header: &[u8], size: usize| {
            let mut bytes = header.to_vec();
            bytes.resize(size, 0);
            json!({"type":"image","data":STANDARD.encode(bytes)})
        };
        let message = json!({"content":[
            block(b"GIF89a", PICTURE + 1), block(b"\xff\xd8\xff", PICTURE - 2),
            block(b"not an image", 12), block(b"GIF87a", MESSAGE - PICTURE + 10),
            block(b"RIFF1234WEBP", 12), block(b"GIF89a", 6)
        ]});
        let said = w.message_text("c1", &message).await;
        let images = w.pictures("c1", &said.files).await;
        let types: Vec<_> = images
            .iter()
            .map(|i| i["source"]["media_type"].as_str().unwrap())
            .collect();
        assert_eq!(types, ["image/jpeg", "image/webp", "image/gif"]);
        assert_eq!(said.prompt.matches("\n- ").count(), 6);
        w.stop();
    }
}
