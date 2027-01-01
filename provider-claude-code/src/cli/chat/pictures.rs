//! A result's pictures live in the session. A reader gets the bytes with
//! `session::get-attachment`, even when the whole page is screenshots.

use super::{Worker, limit_text};
use serde_json::{Value, json};

pub(crate) fn has_pictures(message: &Value) -> bool {
    message["role"] == "function_result"
        && message["content"]
            .as_array()
            .is_some_and(|blocks| blocks.iter().any(|block| block["type"] == "image"))
}

impl Worker {
    /// One append, also for a result from an imported transcript. A replay
    /// has the same entry id, but each put would make a new attachment.
    pub(crate) async fn append_pictured_result(
        &self,
        id: &str,
        mut payload: Value,
    ) -> anyhow::Result<()> {
        let lookup = json!({
            "session_id": id, "entry_id": payload["entry_id"], "include_image_data": false,
        });
        let can_store = match self.call("session::get-message", lookup, 10_000).await {
            Ok(existing) if !existing["entry"].is_null() => return Ok(()),
            Ok(_) => true,
            // An idempotent append of text is still safe.
            Err(_) => false,
        };
        let mut stored = Vec::new();
        if let Some(blocks) = payload["message"]["content"].as_array_mut() {
            let images = blocks.iter_mut().filter(|b| b["type"] == "image");
            for (index, block) in images.enumerate() {
                if can_store && let Some(key) = self.store_picture(id, index + 1, block).await {
                    block["attachment_id"] = json!(key);
                    block["data"] = json!("");
                    stored.push(key);
                } else {
                    *block = json!({ "type": "text", "text": "[image]" });
                }
            }
            // Placeholders count against the same budget as the other words.
            limit_text(blocks);
        }
        if let Err(error) = self.written("session::append", payload).await {
            // Even if only the answer was lost: session-manager refuses to
            // delete an attachment an entry holds.
            for key in stored {
                let unused = json!({ "session_id": id, "attachment_id": key });
                let _ = self
                    .call("session::delete-attachment", unused, 10_000)
                    .await;
            }
            return Err(error);
        }
        Ok(())
    }

    async fn store_picture(&self, id: &str, n: usize, block: &mut Value) -> Option<String> {
        let mime = block["mime"].as_str()?;
        let extension = crate::cli::attachments::extension_for(Some(mime));
        let mut payload = json!({
            "session_id": id, "name": format!("image-{n}{extension}"), "mime": mime,
        });
        payload["data"] = block["data"].take();
        let reply = self
            .call("session::put-attachment", payload, 30_000)
            .await
            .ok()?;
        reply["attachment"]["attachment_id"]
            .as_str()
            .filter(|key| !key.is_empty())
            .map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::worker::tests_support::{calls, record_calls, reply, worker};

    fn result(call: &str, data: &str) -> Value {
        json!([{ "type": "tool_result", "tool_use_id": call, "content": [
            { "type": "text", "text": "Original" },
            { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": data } },
            { "type": "text", "text": "Modified" },
            { "type": "image", "source": { "type": "base64", "media_type": "image/jpeg", "data": "Yg==" } }
        ] }])
    }

    #[tokio::test]
    async fn a_page_of_screenshots_carries_only_attachment_ids() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        reply(&w, "session::put-attachment", |p| {
            assert_eq!(p["session_id"], "c1");
            assert!(!p["data"].as_str().unwrap().is_empty());
            json!({ "attachment": { "attachment_id": p["name"] } })
        });
        let large = "A".repeat(super::super::MAX_PICTURES - 4);
        let mut page = Vec::new();
        for i in 0..5 {
            record_calls(&w);
            w.on_tool_results("c1", &result(&format!("t{i}"), &large))
                .await;
            let (_, append) = calls(&w)
                .into_iter()
                .find(|(f, _)| f == "session::append")
                .unwrap();
            let blocks = &append["message"]["content"];
            assert_eq!(blocks[0]["text"], "Original");
            assert_eq!(
                blocks[1],
                json!({"type":"image","mime":"image/png","data":"","attachment_id":"image-1.png"})
            );
            assert_eq!(blocks[2]["text"], "Modified");
            assert_eq!(
                blocks[3],
                json!({"type":"image","mime":"image/jpeg","data":"","attachment_id":"image-2.jpg"})
            );
            page.push(append);
        }
        assert!(serde_json::to_vec(&page).unwrap().len() < 4096);
    }

    #[tokio::test]
    async fn rereading_a_result_stores_no_more_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        record_calls(&w);
        reply(&w, "session::get-message", |p| {
            assert_eq!(p["entry_id"], "cc_r_t1");
            assert_eq!(p["include_image_data"], false);
            json!({ "entry": { "id": "cc_r_t1" } })
        });
        w.on_tool_results("c1", &result("t1", "YQ==")).await;
        let sent = calls(&w);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, "session::get-message");
    }

    #[tokio::test]
    async fn pictures_the_store_refuses_leave_their_place_in_the_text() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        record_calls(&w);
        reply(&w, "session::put-attachment", |p| {
            match p["mime"].as_str() {
                Some("image/png") => json!({ "__error": "too large" }),
                _ => json!({ "attachment": {} }),
            }
        });
        w.on_tool_results("c1", &result("t1", "YQ==")).await;
        let sent = calls(&w);
        let blocks = &sent.last().unwrap().1["message"]["content"];
        assert_eq!(blocks[1], json!({"type":"text","text":"[image]"}));
        assert_eq!(blocks[3], blocks[1]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_append_gives_back_the_pictures_it_did_not_use() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        record_calls(&w);
        reply(
            &w,
            "session::put-attachment",
            |p| json!({ "attachment": { "attachment_id": p["name"] } }),
        );
        reply(
            &w,
            "session::append",
            |_| json!({ "__error": "store down" }),
        );
        w.on_tool_results("c1", &result("t1", "YQ==")).await;
        let sent = calls(&w);
        let count = |name: &str| sent.iter().filter(|(f, _)| f == name).count();
        assert_eq!(count("session::put-attachment"), 2);
        assert_eq!(count("session::delete-attachment"), 2);
    }
}
