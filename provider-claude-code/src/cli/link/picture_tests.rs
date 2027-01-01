use super::*;
use crate::cli::link::pictures::with_text;
use base64::{Engine as _, engine::general_purpose::STANDARD};

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";

fn message(text: &str) -> Value {
    json!({"role":"user","content":[
        {"type":"text","text":text}, {"type":"image","mime":"image/png","data":PNG}
    ]})
}

fn picture(lines: &str, text: &str) -> Value {
    let entries = lines
        .lines()
        .filter(|l| l.contains(text))
        .collect::<Vec<_>>();
    assert_eq!(entries.len(), 1, "{lines}");
    let entry: Value = serde_json::from_str(entries[0]).unwrap();
    let content = &entry["message"]["content"];
    assert_eq!(
        content[0],
        json!({"type":"image","source":{
            "type":"base64","media_type":"image/png","data":PNG
        }})
    );
    let prompt = content[1]["text"].as_str().unwrap();
    let (_, path) = prompt.rsplit_once("\n- ").unwrap();
    assert_eq!(STANDARD.encode(std::fs::read(path).unwrap()), PNG);
    entry
}

#[tokio::test]
async fn a_picture_in_a_prompt_and_one_sent_into_it_each_match_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    w.mark_resumed();
    send_message(&w, "t1", message("wait here")).await;
    let lines = written(&w, "wait here").await;
    let first = picture(&lines, "wait here");
    assert!(w.links.said.waiting("t1").is_empty());
    assert!(
        w.with("c1", |s| s.turn.as_ref().unwrap().prompt_seen)
            .unwrap()
    );
    let sent = w
        .on_steer(json!({
            "session_id":"c1","turn_id":"t1","user_entry_id":"e2","message":message("wait there")
        }))
        .await;
    assert_eq!(sent["accepted"], true, "{sent}");
    let lines = written(&w, "wait there").await;
    let next = picture(&lines, "wait there");
    assert_eq!(next["priority"], "next");
    assert_ne!(first["uuid"], next["uuid"]);
    assert!(w.with("c1", |s| s.steers.is_empty()).unwrap());
    let queued = json!({
        "type":"queued_command","source_uuid":next["uuid"], "prompt":next["message"]["content"]
    });
    let prompt = crate::cli::chat::user_text(&next["message"]["content"]);
    w.with("c1", |s| {
        s.steers.push(crate::cli::sess::Steer {
            entry_id: "e3".into(),
            turn_id: "t1".into(),
            text: Some(prompt.split_whitespace().collect::<Vec<_>>().join(" ")),
            typed: Some(prompt),
            held: false,
        })
    });
    w.on_queued_command("c1", &queued);
    assert!(w.with("c1", |s| s.steers.is_empty()).unwrap());
    assert!(
        !calls(&w)
            .iter()
            .any(|(function, _)| function == "harness::send")
    );
    stopped(w).await;
    let again = worker_again(&root).await;
    still_runs(&again, "t1");
    again.resume_turns().await;
    again.mark_resumed();
    assert_eq!(end_of(&again, "t1").await["status"], "completed");
    let lines = written(&again, "continue").await;
    assert_eq!(lines.matches(PNG).count(), 2);
    again.stop();
}

#[tokio::test]
async fn an_unread_picture_is_sent_from_the_saved_file_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send_message(&w, "t1", message("unheard")).await;
    for _ in 0..200 {
        if root.join("once").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(root.join("once").exists());
    let state = w.config.state_file();
    stopped(w).await;
    let saved = std::fs::read_to_string(state).unwrap();
    assert!(!saved.contains(PNG));
    let again = worker_again(&root).await;
    still_runs(&again, "t1");
    again.resume_turns().await;
    again.mark_resumed();
    assert_eq!(end_of(&again, "t1").await["status"], "completed");
    let lines = written(&again, "unheard").await;
    let entry = picture(&lines, "unheard");
    let prompt = entry["message"]["content"][1]["text"].as_str().unwrap();
    assert!(saved.contains(prompt.rsplit_once("\n- ").unwrap().1));
    assert!(!lines.contains("continue"));
    assert_eq!(again.with("c1", |s| s.copies.len()), Some(1));
    again.stop();
}

#[tokio::test]
async fn a_picture_waiting_for_the_first_start_stays_out_of_sessions_json() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t0", "bake").await;
    end_of(&w, "t0").await;
    free(&w).await;
    w.end_links().await;
    send_message(&w, "t1", message("late picture")).await;
    let state = w.config.state_file();
    stopped(w).await;
    assert!(!std::fs::read_to_string(state).unwrap().contains(PNG));
    let again = worker_again(&root).await;
    still_runs(&again, "t1");
    again.resume_turns().await;
    again.mark_resumed();
    assert_eq!(end_of(&again, "t1").await["status"], "completed");
    picture(&written(&again, "late picture").await, "late picture");
    again.stop();
}

#[tokio::test]
async fn an_edited_or_replaced_picture_only_has_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    let said = w.message_text("c1", &message("bake")).await;
    let path = &said.files[0];
    for (limited, delegated) in [(true, false), (false, true), (false, false)] {
        w.with("c1", |s| (s.limited, s.delegated) = (limited, delegated));
        let images = w.pictures("c1", &said.files).await;
        assert_eq!(images.is_empty(), limited || delegated);
    }
    let other = root.join("other");
    std::fs::write(&other, STANDARD.decode(PNG).unwrap()).unwrap();
    std::fs::write(path, b"GIF89a changed").unwrap();
    assert!(w.pictures("c1", &said.files).await.is_empty());
    std::fs::remove_file(path).unwrap();
    std::os::unix::fs::symlink(&other, path).unwrap();
    let images = w.pictures("c1", &said.files).await;
    assert_eq!(with_text(images, said.prompt.clone(), None), said.prompt);
    w.stop();
}

#[tokio::test]
async fn an_original_and_its_preview_give_claude_one_picture() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    crate::cli::worker::tests_support::reply(
        &w,
        "session::get-attachment",
        |_| json!({"attachment":{"name":"one.png","mime":"image/png"}, "data":PNG}),
    );
    let message = json!({"content":[
        {"type":"file","name":"one.png","attachment_id":"one","mime":"image/png"},
        {"type":"image","attachment_id":"one","mime":"image/png","data":PNG}
    ]});
    let said = w.message_text("c1", &message).await;
    assert_eq!(said.prompt.matches("\n- ").count(), 2);
    assert_eq!(w.pictures("c1", &said.files).await.len(), 1);
    w.stop();
}

#[tokio::test]
async fn a_picture_read_as_a_queued_command_is_not_sent_again() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    let mut turn = Turn::new("t1", 0);
    turn.want = Some(Want::default());
    w.with("c1", |s| {
        s.way = Way::Stream;
        s.turn = Some(turn);
    });
    w.links.said.note("source", "t1");
    let prompt = json!([
        {"type":"image","source":{"type":"base64","media_type":"image/png","data":PNG}},
        {"type":"text","text":"bake"}
    ]);
    w.on_queued_command(
        "c1",
        &json!({
            "type":"queued_command","source_uuid":"source","prompt":prompt
        }),
    );
    assert!(w.links.said.waiting("t1").is_empty());
    assert!(
        w.with("c1", |s| s.turn.as_ref().unwrap().prompt_seen)
            .unwrap()
    );
    assert!(calls(&w).is_empty());
    w.stop();
}
