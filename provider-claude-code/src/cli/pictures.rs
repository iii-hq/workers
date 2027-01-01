//! The pictures in a tool's result (a screenshot Claude Code read, one a
//! browser tool took): kept with the conversation and written as the apps
//! write a person's picture, `{type: "image", mime, data, attachment_id}`, so
//! the Chat draws them where Claude Code shows them.

use serde_json::{Value, json};

use crate::cli::mirror::result_content;
use crate::cli::worker::Worker;

const PUT_ATTACHMENT: &str = "session::put-attachment";
const PUT_TIMEOUT_MS: u64 = 30_000;
/// The most base64 one written message carries: the write, and the event that
/// follows it, each go as one frame of at most 16 MiB (as `acp-client` has
/// it). A picture past it is read by its `attachment_id`.
const INLINE_BUDGET: usize = 12 * 1024 * 1024;

struct Picture {
    mime: String,
    /// What a file of its type ends in.
    extension: &'static str,
    data: String,
}

/// The picture of a result's block, its bytes taken out of it; `None` for any
/// other block, and for a picture of a type the apps don't draw.
fn take_picture(block: &mut Value) -> Option<Picture> {
    if block["type"] != "image" || block["source"]["type"] != "base64" {
        return None;
    }
    let mime = block["source"]["media_type"].as_str()?.to_string();
    let extension = match mime.as_str() {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => return None,
    };
    let data = match block["source"]["data"].take() {
        Value::String(data) if !data.is_empty() => data,
        _ => return None,
    };
    Some(Picture {
        mime,
        extension,
        data,
    })
}

impl Worker {
    /// What the Chat shows of the result `block` of `function`: its words,
    /// then its pictures, each kept in the conversation `id` first. One that
    /// can't be kept goes with its bytes alone, or as `[image]` when they
    /// don't fit.
    pub(crate) async fn result_with_pictures(
        &self,
        id: &str,
        function: &str,
        block: &Value,
    ) -> Value {
        let mut words = block.clone();
        let mut pictures = Vec::new();
        if let Some(blocks) = words["content"].as_array_mut() {
            blocks.retain_mut(|b| match take_picture(b) {
                Some(picture) => {
                    pictures.push(picture);
                    false
                }
                None => true,
            });
        }
        let mut content = result_content(function, &words);
        if pictures.is_empty() {
            return content;
        }
        let Some(blocks) = content.as_array_mut() else {
            return content;
        };
        blocks.retain(|b| b["text"] != "");
        let mut inline = 0;
        for picture in pictures {
            let payload = json!({
                "session_id": id,
                "name": format!("image.{}", picture.extension),
                "mime": picture.mime,
                "data": picture.data,
            });
            let kept = match self.call(PUT_ATTACHMENT, payload, PUT_TIMEOUT_MS).await {
                Ok(answer) => answer["attachment"]["attachment_id"]
                    .as_str()
                    .map(str::to_string),
                Err(error) => {
                    tracing::warn!(%error, "could not keep a picture of a result");
                    None
                }
            };
            let fits = inline + picture.data.len() <= INLINE_BUDGET;
            if fits {
                inline += picture.data.len();
            }
            let data = if fits { picture.data } else { String::new() };
            blocks.push(match kept {
                Some(kept) => json!({
                    "type": "image",
                    "mime": picture.mime,
                    "data": data,
                    "attachment_id": kept,
                }),
                None if fits => json!({ "type": "image", "mime": picture.mime, "data": data }),
                None => json!({ "type": "text", "text": "[image]" }),
            });
        }
        content
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::worker::tests_support;

    fn result(content: Value) -> Value {
        json!({ "type": "tool_result", "tool_use_id": "call_a", "content": content })
    }

    fn image(mime: &str, data: &str) -> Value {
        json!({ "type": "image", "source": { "type": "base64", "media_type": mime, "data": data } })
    }

    /// What the Chat is given of `block`, a file read, and what was kept.
    async fn shown(block: Value, kept: fn(&Value) -> Value) -> (Value, Vec<Value>) {
        let dir = tempfile::tempdir().unwrap();
        let w = tests_support::worker(dir.path());
        w.world()
            .sessions
            .insert("s1".into(), crate::cli::sess::Sess::new("s1", "/tmp"));
        w.with("s1", |s| {
            s.calls.insert("call_a".into(), "claude-code::Read".into())
        });
        tests_support::record_calls(&w);
        tests_support::reply(&w, PUT_ATTACHMENT, kept);
        w.on_tool_results("s1", &json!([block])).await;
        let calls = tests_support::calls(&w);
        let of = |name: &str| -> Vec<Value> {
            (calls.iter())
                .filter(|(function, _)| function == name)
                .map(|(_, payload)| payload.clone())
                .collect()
        };
        let written = of("session::append");
        assert_eq!(written.len(), 1);
        (written[0]["message"]["content"].clone(), of(PUT_ATTACHMENT))
    }

    // Prevents: a picture Claude Code read shown as the word "[image]".
    #[tokio::test]
    async fn a_picture_read_is_kept_and_shown() {
        let (content, kept) = shown(
            result(json!([image("image/png", "QUJD")])),
            |_| json!({ "attachment": { "attachment_id": "a_1" } }),
        )
        .await;
        assert_eq!(
            content,
            json!([{ "type": "image", "mime": "image/png", "data": "QUJD", "attachment_id": "a_1" }])
        );
        assert_eq!(
            kept,
            [
                json!({ "session_id": "s1", "name": "image.png", "mime": "image/png", "data": "QUJD" })
            ]
        );
    }

    // Prevents: a screenshot tool's words lost beside its picture, and a
    // picture no app draws left out without a word.
    #[tokio::test]
    async fn the_words_of_a_result_stay_beside_its_pictures() {
        let blocks = json!([
            { "type": "text", "text": "Took a screenshot" },
            image("image/jpeg", "QUJD"),
            image("image/tiff", "REVG"),
        ]);
        let (content, kept) = shown(
            result(blocks),
            |_| json!({ "attachment": { "attachment_id": "a_1" } }),
        )
        .await;
        assert_eq!(
            content,
            json!([
                { "type": "text", "text": "Took a screenshot\n[image]" },
                { "type": "image", "mime": "image/jpeg", "data": "QUJD", "attachment_id": "a_1" },
            ])
        );
        assert_eq!(kept.len(), 1);
    }

    // Prevents: a result lost, or its picture, when the engine can't keep it.
    #[tokio::test]
    async fn a_picture_that_cant_be_kept_goes_with_its_bytes() {
        let (content, _) = shown(
            result(json!([image("image/png", "QUJD")])),
            |_| json!({ "__error": "session/attachment_too_large: no" }),
        )
        .await;
        assert_eq!(
            content,
            json!([{ "type": "image", "mime": "image/png", "data": "QUJD" }])
        );
    }

    // Prevents: a write over the engine's frame, which takes the result with
    // it: what does not fit is read by its id, or is the word it was.
    #[tokio::test]
    async fn pictures_past_the_budget_go_without_their_bytes() {
        let large = "A".repeat(INLINE_BUDGET / 2 + 1);
        let blocks = json!([image("image/png", &large), image("image/png", &large)]);
        let (content, _) = shown(
            result(blocks.clone()),
            |_| json!({ "attachment": { "attachment_id": "a_1" } }),
        )
        .await;
        assert_eq!(content[0]["data"].as_str().unwrap().len(), large.len());
        assert_eq!(
            content[1],
            json!({ "type": "image", "mime": "image/png", "data": "", "attachment_id": "a_1" })
        );

        let (content, _) = shown(result(blocks), |_| json!({ "__error": "x: no" })).await;
        assert_eq!(content[1], json!({ "type": "text", "text": "[image]" }));
    }
}
