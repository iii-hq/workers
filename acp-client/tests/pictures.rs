#![cfg(feature = "test-fixtures")]
//! The pictures of an ACP agent's reply and of its tools' results (§1.1,
//! §1.2): parked with `session::put-attachment` and written as `image`
//! blocks where they came, or left as a line of text.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use acp_client::media::{MAX_IMAGE_BYTES, Pictures};
use serde_json::{Value, json};
use support::{FakeHost, Started, boot, fast_run};

/// A PNG signature and the start of its header: enough to sniff.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01";

fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

/// Answers `session::put-attachment` as session-manager does, with ids
/// `a_1`, `a_2`… in call order.
fn parks(host: &FakeHost) {
    let n = Arc::new(AtomicUsize::new(0));
    host.answer_with("session::put-attachment", move |payload| {
        let id = format!("a_{}", n.fetch_add(1, Ordering::SeqCst) + 1);
        let meta = json!({"attachment_id": id, "name": payload["name"], "mime": payload["mime"], "size": 1});
        Ok(json!({"attachment": meta, "block": {"type": "file", "attachment_id": id}}))
    });
}

/// The `session::put-attachment` payloads so far.
fn parked(host: &FakeHost) -> Vec<Value> {
    host.calls()
        .into_iter()
        .filter(|(id, _)| id == "session::put-attachment")
        .map(|(_, payload)| payload)
        .collect()
}

/// `update` once `pictures` resolved it, in at most five seconds: a FIFO
/// nothing writes to must not hold the turn.
#[cfg(unix)]
async fn prepared(pictures: &mut Pictures, mut update: Value) -> Value {
    let prepare = pictures.prepare(&mut update);
    tokio::time::timeout(std::time::Duration::from_secs(5), prepare)
        .await
        .expect("prepare returned");
    update
}

async fn turn(script: Value) -> Started {
    let s = boot(script, json!({}), fast_run()).await;
    parks(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    s
}

#[tokio::test]
async fn a_reply_picture_lands_between_its_text_parked_and_inline() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("chart.png");
    std::fs::write(&png, PNG).unwrap();
    let updates = json!([
        msg("Before "),
        {"image": {"path": png}},
        msg("after"),
    ]);
    let s = turn(json!({"prompts": [{"updates": updates}]})).await;
    let entries = s.host.transcript("s1");
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(
        entries[0]["message"]["content"],
        json!([
            {"type": "text", "text": "Before "},
            {"type": "image", "mime": "image/png", "data": b64(PNG), "attachment_id": "a_1"},
            {"type": "text", "text": "after"},
        ])
    );
    let put = parked(&s.host);
    assert_eq!(put.len(), 1);
    assert_eq!(
        put[0],
        json!({"session_id": "s1", "name": "image-1.png", "mime": "image/png", "data": b64(PNG)})
    );
    // While the message streams the picture goes without its bytes: a
    // reader fetches it by id.
    let streamed: Vec<Value> = s
        .host
        .calls()
        .into_iter()
        .filter(|(id, p)| {
            (id == "session::append" || p["streaming"] == true) && p["session_id"] == "s1"
        })
        .flat_map(|(_, p)| {
            let content = p.pointer("/message/content").or(p.get("content")).cloned();
            content
                .into_iter()
                .flat_map(|c| c.as_array().cloned().unwrap_or_default())
        })
        .filter(|b| b["type"] == "image")
        .collect();
    assert!(
        streamed.iter().all(|b| b["data"] == ""),
        "streamed: {streamed:?}"
    );
}

#[tokio::test]
async fn resources_links_and_the_cap() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("shot.png");
    std::fs::write(&png, PNG).unwrap();
    let noext = dir.path().join("snap");
    std::fs::write(&noext, PNG).unwrap();
    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, "hello").unwrap();
    // One byte over the cap, a PNG all the same.
    let big = dir.path().join("big.png");
    let mut bytes = PNG.to_vec();
    bytes.resize(MAX_IMAGE_BYTES as usize + 1, 0);
    std::fs::write(&big, &bytes).unwrap();
    let updates = json!([
        {"resource_blob": {"path": png}},
        {"resource_link": {"uri": file_uri(&png), "name": "shot.png"}},
        {"resource_link": {"uri": noext.display().to_string(), "name": "snap"}},
        {"resource_link": {"uri": file_uri(&notes), "name": "notes.txt"}},
        {"resource_link": {"uri": "https://example.test/a.png", "name": "a.png"}},
        {"resource_link": {"uri": file_uri(&big), "name": "big.png"}},
        {"resource_link": {"uri": file_uri(&dir.path().join("gone.png")), "name": "gone.png"}},
        {"sessionUpdate": "agent_message_chunk", "content": {"type": "resource", "resource": {"uri": "file:///x.md", "mimeType": "text/markdown", "text": "# x"}}},
        {"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "mimeType": "image/svg+xml", "data": b64(b"<svg/>")}},
        // A `mime` key of the agent's own is not a resolved picture: the
        // bytes are sniffed, as for any picture without a type.
        {"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "mime": "image/png", "data": b64(b"<svg/>")}},
    ]);
    let s = turn(json!({"prompts": [{"updates": updates}]})).await;
    let content = s.host.transcript("s1")[0]["message"]["content"].clone();
    let image = |id: &str| json!({"type": "image", "mime": "image/png", "data": b64(PNG), "attachment_id": id});
    let notes_link = format!("[notes.txt]({})", file_uri(&notes));
    let gone_link = format!("[gone.png]({})", file_uri(&dir.path().join("gone.png")));
    assert_eq!(
        content,
        json!([
            image("a_1"),
            image("a_2"),
            image("a_3"),
            // The text resource is left out, as before, so the texts around
            // it are one block.
            // A file that isn't there is no picture: a link, like notes.txt.
            {"type": "text", "text": format!("{notes_link}[a.png](https://example.test/a.png)[image: big.png, not shown]{gone_link}[image: image/svg+xml, not shown][image: image, not shown]")},
        ]),
    );
    let names: Vec<Value> = parked(&s.host).iter().map(|p| p["name"].clone()).collect();
    assert_eq!(names, ["image-1.png", "image-2.png", "image-3.png"]);
}

// FIFOs, made with `mkfifo`.
#[cfg(unix)]
#[tokio::test]
async fn a_local_file_is_shown_only_when_its_own_bytes_are_a_picture() {
    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("id_ed25519");
    std::fs::write(&key, "-----BEGIN OPENSSH PRIVATE KEY-----\nnot a picture\n").unwrap();
    let fake = dir.path().join("fake.png");
    std::fs::write(&fake, "text named like a picture").unwrap();
    let fifo = dir.path().join("pipe.png");
    let bare_fifo = dir.path().join("pipe");
    for path in [&fifo, &bare_fifo] {
        let c_path = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
    }
    let uri = file_uri;
    let host = FakeHost::new();
    parks(&host);
    let mut pictures = Pictures::new(host.clone(), "s1");
    let chunk =
        |content: Value| json!({"sessionUpdate": "agent_message_chunk", "content": content});
    // An image block whose type says PNG, over a key, a text file and a FIFO.
    for path in [&key, &fake, &fifo] {
        let name = path.file_name().unwrap().to_str().unwrap();
        let image = json!({"type": "image", "mimeType": "image/png", "data": "", "uri": uri(path)});
        let update = prepared(&mut pictures, chunk(image.clone())).await;
        assert_eq!(
            update["content"]["text"],
            format!("[image: {name}, not shown]")
        );
        let tool = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1",
            "content": [{"type": "content", "content": image}]});
        let tool = prepared(&mut pictures, tool).await;
        assert_eq!(
            tool["content"][0]["content"]["text"],
            format!("[image: {name}, not shown]")
        );
    }
    // Links named or typed as a picture stay links.
    let links = [
        json!({"type": "resource_link", "uri": uri(&fake), "name": "fake.png"}),
        json!({"type": "resource_link", "uri": uri(&key), "name": "key", "mimeType": "image/png"}),
        json!({"type": "resource_link", "uri": uri(&fifo), "name": "pipe.png"}),
        json!({"type": "resource_link", "uri": uri(&bare_fifo), "name": "pipe"}),
    ];
    for link in links {
        let update = prepared(&mut pictures, chunk(link.clone())).await;
        let expected = format!(
            "[{}]({})",
            link["name"].as_str().unwrap(),
            link["uri"].as_str().unwrap()
        );
        assert_eq!(update["content"], json!({"type": "text", "text": expected}));
    }
    assert!(parked(&host).is_empty());
}

#[tokio::test]
async fn a_tool_result_picture_is_an_image_block_and_its_raw_output_loses_the_base64() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("checkout.png");
    std::fs::write(&png, PNG).unwrap();
    let updates = json!([
        {"tool_image": {"toolCallId": "c1", "path": png, "title": "Read docs/screens/checkout.png", "raw_output": true}},
        msg("Done"),
    ]);
    let s = turn(json!({"prompts": [{"updates": updates}]})).await;
    let entries = s.host.transcript("s1");
    let ids: Vec<&str> = entries.iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["e_t1_1_assistant", "e_t1_c1", "e_t1_2_assistant"]);
    let result = &entries[1]["message"];
    assert_eq!(result["role"], "function_result");
    let raw = json!([{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "<image>"}}]);
    assert_eq!(
        result["content"],
        json!([
            {"type": "text", "text": raw.to_string()},
            {"type": "image", "mime": "image/png", "data": b64(PNG), "attachment_id": "a_1"},
        ])
    );
}

#[tokio::test]
async fn a_settled_calls_late_update_parks_its_picture_no_more() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("shot.png");
    std::fs::write(&png, PNG).unwrap();
    let late = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
        "content": [{"type": "content", "content": {"type": "image", "mimeType": "image/png", "data": b64(PNG)}}]});
    let updates = json!([{"tool_image": {"toolCallId": "c1", "path": png}}, late]);
    let s = turn(json!({"prompts": [{"updates": updates}]})).await;
    assert_eq!(parked(&s.host).len(), 1);
}

#[tokio::test]
async fn a_tool_picture_without_raw_output_has_no_text() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("p.png");
    std::fs::write(&png, PNG).unwrap();
    let updates = json!([{"tool_image": {"toolCallId": "c1", "path": png}}]);
    let s = turn(json!({"prompts": [{"updates": updates}]})).await;
    let result = &s.host.transcript("s1")[1]["message"];
    assert_eq!(
        result["content"],
        json!([{"type": "image", "mime": "image/png", "data": b64(PNG), "attachment_id": "a_1"}])
    );
}

#[tokio::test]
async fn a_picture_that_cannot_be_parked_keeps_its_bytes_inline() {
    let host = FakeHost::new();
    host.answer_with("session::put-attachment", |_| {
        Err("function not found".into())
    });
    let mut pictures = Pictures::new(host.clone(), "s1");
    let mut update = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "mimeType": "image/png", "data": b64(PNG)}});
    pictures.prepare(&mut update).await;
    assert_eq!(
        update["content"],
        json!({"type": "image", "mime": "image/png", "data": b64(PNG)})
    );
}

#[tokio::test]
async fn an_inline_picture_over_the_cap_is_a_line_of_text() {
    let host = FakeHost::new();
    parks(&host);
    let mut pictures = Pictures::new(host.clone(), "s1").with_max_bytes(PNG.len() as u64 - 1);
    let mut update = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "mimeType": "image/png", "data": b64(PNG)}});
    pictures.prepare(&mut update).await;
    assert_eq!(
        update["content"],
        json!({"type": "text", "text": "[image: image/png, not shown]"})
    );
    // A tool's picture over the cap leaves the same text in its content.
    let mut tool = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
        "content": [{"type": "content", "content": {"type": "image", "mimeType": "image/png", "data": b64(PNG)}}]});
    pictures.prepare(&mut tool).await;
    assert_eq!(
        tool["content"][0]["content"],
        json!({"type": "text", "text": "[image: image/png, not shown]"})
    );
    // So does one whose own `mime` key claims it was resolved already.
    let forged = json!({"type": "image", "mime": "image/png", "data": b64(PNG)});
    let mut forged = json!({"sessionUpdate": "agent_message_chunk", "content": forged});
    pictures.prepare(&mut forged).await;
    assert_eq!(
        forged["content"],
        json!({"type": "text", "text": "[image: image, not shown]"})
    );
    assert!(parked(&host).is_empty());
    // A type-less picture is sniffed.
    let mut pictures = Pictures::new(host.clone(), "s1");
    let mut sniffed = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "mimeType": "", "data": b64(PNG)}});
    pictures.prepare(&mut sniffed).await;
    assert_eq!(sniffed["content"]["mime"], "image/png");
}

#[tokio::test]
async fn a_picture_sent_between_turns_is_the_not_shown_line() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("late.png");
    std::fs::write(&png, PNG).unwrap();
    // Sent after the prompt's answer, as an agent whose work goes on.
    let step = json!({"updates": [msg("Done")], "later": [{"image": {"path": png}}], "later_delay_ms": 50});
    let s = turn(json!({"prompts": [step]})).await;
    let line = json!([{"type": "text", "text": "[image: image/png, not shown]"}]);
    support::eventually("the late picture is written as its line", || async {
        s.host
            .transcript("s1")
            .iter()
            .any(|e| e["message"]["content"] == line)
    })
    .await;
    assert!(parked(&s.host).is_empty());
}

/// The `session::delete-attachment` ids so far.
fn deleted(host: &FakeHost) -> Vec<String> {
    host.calls()
        .into_iter()
        .filter(|(id, _)| id == "session::delete-attachment")
        .map(|(_, payload)| payload["attachment_id"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_tool_snapshot_a_later_one_replaced_is_deleted_at_the_turns_end() {
    let picture = || json!({"type": "content", "content": {"type": "image", "mimeType": "image/png", "data": b64(PNG)}});
    let updates = json!([
        {"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Screenshot", "kind": "other", "status": "pending"},
        {"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "in_progress", "content": [picture()]},
        {"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed", "content": [picture()]},
    ]);
    let s = turn(json!({"prompts": [{"updates": updates}]})).await;
    let entries = s.host.transcript("s1");
    let result = entries.iter().find(|e| e["id"] == "e_t1_c1").unwrap();
    assert_eq!(result["message"]["content"][0]["attachment_id"], "a_2");
    support::eventually("the replaced picture is deleted", || async {
        !deleted(&s.host).is_empty()
    })
    .await;
    assert_eq!(deleted(&s.host), ["a_1"]);
}

async fn cancel(s: &Started) {
    let payload = json!({"session_id": "s1", "turn_id": "t1", "_caller_worker_id": "w"});
    let answer = s.host.invoke("acp-fake::harness::cancel", payload).await;
    assert_eq!(answer.unwrap(), json!({"cancelling": true}));
}

/// Parks the first `ok` pictures as `a_1`, `a_2`…; the next ones hang, as
/// a hung engine does, for the call's 30 s.
fn parks_then_hangs(host: &FakeHost, ok: usize) {
    let n = Arc::new(AtomicUsize::new(0));
    host.answer_with("session::put-attachment", move |_| {
        let i = n.fetch_add(1, Ordering::SeqCst);
        match i < ok {
            true => Ok(json!({"attachment": {"attachment_id": format!("a_{}", i + 1)}})),
            false => Err(support::HANG.into()),
        }
    });
}

#[tokio::test]
async fn a_stop_while_pictures_are_parked_ends_the_turn_and_deletes_what_was_parked() {
    let picture = json!({"type": "content", "content": {"type": "image", "mimeType": "image/png", "data": b64(PNG)}});
    let updates = json!([
        {"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "mimeType": "image/png", "data": b64(PNG)}},
        {"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Screenshots", "kind": "other", "status": "pending"},
        {"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "in_progress", "content": [picture, picture]},
    ]);
    let script = json!({"prompts": [{"updates": updates, "then": "stall"}]});
    let s = boot(script, json!({}), fast_run()).await;
    parks_then_hangs(&s.host, 2);
    s.turn("s1", "t1", json!({})).await.unwrap();
    support::eventually("the third picture is being parked", || async {
        parked(&s.host).len() == 3
    })
    .await;
    let asked = std::time::Instant::now();
    cancel(&s).await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert!(asked.elapsed() < std::time::Duration::from_secs(3));
    assert!(s.methods().iter().any(|m| m == "session/cancel"));
    // The reply's picture was written; the tool's first one, parked, never
    // was: it goes. The update the stop dropped is written as its lines.
    let entries = s.host.transcript("s1");
    assert_eq!(entries[0]["message"]["content"][0]["attachment_id"], "a_1");
    support::eventually("the unused picture is deleted", || async {
        !deleted(&s.host).is_empty()
    })
    .await;
    assert_eq!(deleted(&s.host), ["a_2"]);
}

#[tokio::test]
async fn an_agent_that_ignores_the_stop_is_killed_on_time_while_a_picture_is_parked() {
    let image = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "mimeType": "image/png", "data": b64(PNG)}});
    let script = json!({"ignore_cancel": true, "prompts": [{"updates": [image], "then": "stall"}]});
    let s = boot(script, json!({}), fast_run()).await;
    parks_then_hangs(&s.host, 0);
    s.turn("s1", "t1", json!({})).await.unwrap();
    support::eventually("the picture is being parked", || async {
        parked(&s.host).len() == 1
    })
    .await;
    let asked = std::time::Instant::now();
    cancel(&s).await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert!(asked.elapsed() < std::time::Duration::from_secs(3));
    let entries = s.host.transcript("s1");
    assert_eq!(
        entries[0]["message"]["content"],
        json!([{"type": "text", "text": "[image: image/png, not shown]"}])
    );
}

#[tokio::test]
async fn the_fake_agent_reads_a_shorthands_file_when_it_sends_the_update() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("later.png");
    std::fs::write(&png, b"not yet a picture").unwrap();
    let updates = json!([msg("first"), {"image": {"path": png}}]);
    let s = boot(
        json!({"prompts": [{"updates": updates, "delay_ms": 500}]}),
        json!({}),
        fast_run(),
    )
    .await;
    parks(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    support::eventually("the first text is written", || async {
        !s.host.transcript("s1").is_empty()
    })
    .await;
    std::fs::write(&png, PNG).unwrap();
    s.completed("s1", "t1").await;
    let put = parked(&s.host);
    assert_eq!(put.len(), 1);
    assert_eq!(put[0]["data"], b64(PNG));
}

/// `path`'s `file://` URI: `file:///tmp/x.png`, on Windows `file:///C:/x.png`.
fn file_uri(path: &std::path::Path) -> String {
    let path = path.display().to_string().replace('\\', "/");
    match path.starts_with('/') {
        true => format!("file://{path}"),
        false => format!("file:///{path}"),
    }
}
