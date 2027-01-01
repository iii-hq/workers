use crate::{Outcome::*, Step, Suite, Verdict};
use anyhow::{Result, ensure};
use serde_json::{Value, json};

// One pixel, PNG, in the same encoding a chat sends.
const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

impl Suite<'_> {
    pub(crate) async fn picture(&self, s: &Step) -> Verdict {
        let request = |block: Value| {
            json!({"harness":self.id,"message":{"role":"user","timestamp":1,"content":[
            {"type":"text","text":s.say},block]}})
        };
        let t = self
            .send_request(request(
                json!({"type":"image","mime":"image/png","data":PNG}),
            ))
            .await?;
        self.end(&t, "completed", 1).await?;
        if s.receipts {
            let hits = self.events(&t, "image/png")?;
            ensure!(
                hits.len() == 1 && hits[0]["text"] == PNG,
                "the stand-in did not get the picture bytes"
            );
        }
        let bad = self.send_request(request(json!({
            "type":"file","name":"missing.txt","attachment_id":"a_missing","mime":"text/plain","size":3
        }))).await?;
        let (event, status) = self.terminal(&bad, 1).await?;
        let rows = self.rows(&bad).await?;
        let expected = if s.expect.is_empty() {
            "missing.txt"
        } else {
            &s.expect
        };
        check_missing(&event, &status, &rows, expected)?;
        if !s.receipts {
            return Ok((Open, "the stand-in must confirm the picture bytes"));
        }
        Ok((
            Pass,
            "The picture arrived and the missing file was explained.",
        ))
    }
}

// Inspect what the person sees. A file block already names the file, even
// when the worker silently drops it. The agent's prompt alone is private.
fn check_missing(event: &Value, status: &Value, rows: &[Value], expected: &str) -> Result<()> {
    let failed = event["status"] == "failed";
    ensure!(
        failed || event["status"] == "completed",
        "the missing file turn did not finish"
    );
    let readable = |v: &Value| v.as_str().is_some_and(|s| !s.trim().is_empty());
    if failed && (readable(&event["reason"]) || readable(&status["result_error"])) {
        return Ok(());
    }
    let expected = expected.to_lowercase();
    let names_file = |s: &str| s.to_lowercase().contains(&expected);
    let shown = rows.iter().any(|row| {
        let custom = &row["custom"];
        if matches!(custom["custom_type"].as_str(), Some("notice" | "error")) {
            return custom["data"]["message"].as_str().is_some_and(names_file);
        }
        let message = &row["message"];
        if !matches!(message["role"].as_str(), Some("assistant" | "user")) {
            return false;
        }
        let words: String = message["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect();
        names_file(&words)
    });
    ensure!(
        shown,
        "the chat did not explain the missing file ({expected})"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_reference_or_private_thought_does_not_explain_a_missing_file() {
        let event = json!({"session_id":"s","turn_id":"t","terminal":true,"status":"completed"});
        let status = json!({"turn_id":"t","status":"completed"});
        let mut user = json!({"entry_id":"e_t_user","message":{"role":"user","timestamp":1,
            "content":[{"type":"text","text":"Look"},{"type":"file","name":"missing.txt",
                "attachment_id":"a_missing","mime":"text/plain","size":3}]}});
        let mut reply = json!({"entry_id":"e_t_reply","origin":{"turn_id":"t"},"message":{
            "role":"assistant","model":"oak","provider":"pine","agent":"pine",
            "timestamp":2,"stop_reason":"end","content":[
                {"type":"thinking","text":"Cannot read missing.txt"},{"type":"text","text":"done"}]}});
        let shown = |rows: &[Value]| check_missing(&event, &status, rows, "missing.txt").is_ok();
        assert!(!shown(&[user.clone(), reply.clone()]));
        reply["message"]["content"][1]["text"] = json!("missing.txt (couldn't be read)");
        assert!(shown(&[reply]));
        user["message"]["content"][0]["text"] = json!("Look — missing.txt unavailable");
        assert!(shown(&[user]));
        let notice = json!({"entry_id":"e_t_note","custom":{"custom_type":"notice",
            "data":{"message":"Could not read missing.txt"}}});
        assert!(shown(&[notice]));
    }

    #[test]
    fn a_failed_turn_needs_a_reason() {
        let mut event =
            json!({"session_id":"s","turn_id":"t","terminal":true,"status":"failed","reason":" "});
        let status = json!({"turn_id":"t","status":"failed"});
        assert!(check_missing(&event, &status, &[], "missing.txt").is_err());
        event["reason"] = json!("Could not open the attachment");
        assert!(check_missing(&event, &status, &[], "missing.txt").is_ok());
    }
}
