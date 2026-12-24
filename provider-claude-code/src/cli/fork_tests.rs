use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::cli::config::Config;

fn said(id: &str, uuid: &str, block: Value, stop: Value) -> String {
    json!({ "type": "assistant", "uuid": uuid, "isSidechain": false,
            "timestamp": "2026-12-24T10:00:00.000Z",
            "message": { "id": id, "role": "assistant", "model": "claude-haiku-4-5",
                         "content": [block], "stop_reason": stop } })
    .to_string()
}

fn text(id: &str, uuid: &str) -> String {
    said(
        id,
        uuid,
        json!({ "type": "text", "text": "ok" }),
        json!("end_turn"),
    )
}

fn call(id: &str, uuid: &str, call: &str) -> String {
    said(
        id,
        uuid,
        json!({ "type": "tool_use", "id": call, "name": "Bash", "input": {} }),
        json!("tool_use"),
    )
}

fn result(uuid: &str, call: &str) -> String {
    json!({ "type": "user", "uuid": uuid, "timestamp": "2026-12-24T10:00:01.000Z",
            "message": { "role": "user", "content": [
                { "type": "tool_result", "tool_use_id": call, "content": "done" }] } })
    .to_string()
}

fn at(lines: &[String], entry: Option<&str>, writing: bool) -> Result<Point, No> {
    point(&steps(lines.join("\n").as_bytes()).unwrap(), entry, writing)
}

fn found(entry: &str, through: &str, row: &str) -> Result<Point, No> {
    Ok(Point {
        entry_id: entry.into(),
        through: through.into(),
        row: row.into(),
    })
}

#[test]
fn a_reply_is_cut_at_its_last_row_and_a_step_at_its_last_result() {
    let lines = [
        text("m1", "a1"),
        said(
            "m2",
            "a2",
            json!({ "type": "text", "text": "Looking" }),
            json!("tool_use"),
        ),
        call("m2", "a3", "t1"),
        call("m2", "a4", "t2"),
        result("r2", "t2"),
        result("r1", "t1"),
        text("m3", "a5"),
    ];
    assert_eq!(at(&lines, None, false), found("cc_m3", "cc_m3", "a5"));
    assert_eq!(
        at(&lines, Some("cc_m1"), false),
        found("cc_m1", "cc_m1", "a1")
    );
    // Both calls returned: with what they returned, the later one last.
    let step = found("cc_m2", "cc_r_t1", "r1");
    assert_eq!(at(&lines, Some("cc_m2"), false), step);
    assert_eq!(at(&lines, Some("cc_r_t2"), true), step);
    assert_eq!(at(&lines, Some("cc_m9"), false), Err(No::NotInSession));
    assert_eq!(at(&lines, Some("e_1"), false), Err(No::NotInSession));
    assert_eq!(at(&[], None, true), Err(No::NoReply));
}

#[test]
fn a_conversation_at_work_is_cut_before_what_still_runs() {
    let lines = [
        call("m1", "a1", "t1"),
        result("r1", "t1"),
        said(
            "m2",
            "a2",
            json!({ "type": "text", "text": "Now" }),
            json!("tool_use"),
        ),
        call("m2", "a3", "t2"),
        call("m2", "a4", "t3"),
        result("r2", "t2"),
    ];
    // The newest finished step, with one call of two still running.
    assert_eq!(at(&lines, None, true), found("cc_m1", "cc_r_t1", "r1"));
    // That very reply: what it said, without its calls.
    assert_eq!(
        at(&lines, Some("cc_m2"), true),
        found("cc_m2", "cc_m2", "a2")
    );
    // The first reply of all still works.
    assert_eq!(at(&lines[2..], None, true), found("cc_m2", "cc_m2", "a2"));
    assert_eq!(at(&lines[3..], None, true), Err(No::NoReply));
}

#[test]
fn a_reply_with_more_to_come_is_no_point_until_it_ends() {
    let lines = [
        text("m1", "a1"),
        said(
            "m2",
            "a2",
            json!({ "type": "text", "text": "Fir" }),
            Value::Null,
        ),
    ];
    assert_eq!(at(&lines, None, true), found("cc_m1", "cc_m1", "a1"));
    assert_eq!(at(&lines, Some("cc_m2"), true), Err(No::StillWriting));
    // Interrupted: nothing more comes.
    assert_eq!(
        at(&lines, Some("cc_m2"), false),
        found("cc_m2", "cc_m2", "a2")
    );
}

#[test]
fn errors_filler_sub_agents_and_a_half_written_line_are_no_replies() {
    let mut error: Value = serde_json::from_str(&text("m2", "a2")).unwrap();
    error["isApiErrorMessage"] = json!(true);
    let mut filler: Value = serde_json::from_str(&text("m3", "a3")).unwrap();
    filler["message"]["model"] = json!("<synthetic>");
    let mut side: Value = serde_json::from_str(&text("m4", "a4")).unwrap();
    side["isSidechain"] = json!(true);
    let half = text("m5", "a5");
    let lines = [
        text("m1", "a1"),
        error.to_string(),
        filler.to_string(),
        side.to_string(),
        half[..half.len() - 9].to_string(),
    ];
    assert_eq!(at(&lines, None, false), found("cc_m1", "cc_m1", "a1"));
}

#[test]
fn a_note_follows_the_message_but_never_a_command() {
    let turn = |message: Value| with_note(json!({ "message": message, "note": "(A note.)" }));
    let blocks = turn(json!({ "role": "user", "content": [{ "type": "text", "text": "Hi" }] }));
    assert_eq!(blocks["message"]["content"][0]["text"], "Hi");
    assert_eq!(blocks["message"]["content"][1]["text"], "(A note.)");
    let plain = turn(json!({ "role": "user", "content": "Hi" }));
    assert_eq!(plain["message"]["content"][0]["text"], "Hi");
    assert_eq!(plain["message"]["content"][1]["text"], "(A note.)");
    let command =
        turn(json!({ "role": "user", "content": [{ "type": "text", "text": "/compact" }] }));
    assert_eq!(command["message"]["content"].as_array().unwrap().len(), 1);
    let retry = with_note(json!({ "retry": true }));
    assert_eq!(retry, json!({ "retry": true }));
}

/// A worker whose `claude` is `body`, following `c1`, whose transcript has
/// one reply.
fn worker(root: &Path, body: &str) -> (Arc<Worker>, PathBuf) {
    let bin = root.join("claude");
    std::fs::write(
        root.join("claude.sh"),
        format!("OUT='{}'\n{body}\n", root.display()),
    )
    .unwrap();
    std::fs::write(&bin, "#!/bin/sh\nexec /bin/sh \"$0.sh\" \"$@\"\n").unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let projects = root.join("config/projects/-proj");
    std::fs::create_dir_all(&projects).unwrap();
    std::fs::create_dir_all(root.join("state")).unwrap();
    let config = Config {
        claude_bin: bin,
        claude_args: Vec::new(),
        config_dir: root.join("config"),
        config_dir_env: None,
        state_dir: root.join("state"),
        stream: false,
        proxy_port: 0,
        compact: false,
        debug: false,
        others_content: Vec::new(),
        engine_url: None,
    };
    let w = Worker::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"), config);
    let mut s = Sess::new("c1", &root.to_string_lossy());
    s.claude_session_id = Some("u1".into());
    s.started = true;
    w.world().sessions.insert("c1".into(), s);
    let file = projects.join("u1.jsonl");
    std::fs::write(&file, text("m1", "a1") + "\n").unwrap();
    (w, file)
}

/// Copies the transcript as Claude Code would: `$6` is the new session's id.
const COPIES: &str = r#"printf '%s\n' "$*" >> "$OUT/args"
cp "$OUT/config/projects/-proj/u1.jsonl" "$OUT/config/projects/-proj/$6.jsonl""#;

fn args(root: &Path) -> String {
    std::fs::read_to_string(root.join("args")).unwrap_or_default()
}

#[tokio::test]
async fn a_side_chat_is_a_copy_nothing_runs_until_its_first_turn() {
    let root = tempfile::tempdir().unwrap();
    let (w, original) = worker(root.path(), COPIES);
    let before = std::fs::read(&original).unwrap();
    let point = w.on_fork_point(json!({ "session_id": "c1" })).await;
    assert_eq!(
        point,
        json!({ "found": true, "entry_id": "cc_m1", "through_entry_id": "cc_m1", "point": "a1" })
    );
    let made = w
        .on_fork(json!({ "session_id": "c1", "side_session_id": "s1", "point": "a1" }))
        .await;
    assert_eq!(made, json!({ "forked": true }));
    let args = args(root.path());
    assert!(
        args.starts_with("-p --resume u1 --fork-session --session-id "),
        "{args}"
    );
    assert!(args.contains(" --resume-session-at a1 "), "{args}");
    assert!(args.trim_end().ends_with("/rename Side chat"), "{args}");
    assert_eq!(std::fs::read(&original).unwrap(), before);

    let copy = w.jsonl_path("s1").expect("its transcript");
    assert_ne!(copy, original);
    w.with("s1", |s| {
        assert!(s.unsent_copy && s.started && s.bg.is_none());
        // Read from its end: the Chat has what was said.
        assert_eq!(s.offset, before.len() as u64);
        let launch = s.launch.as_ref().unwrap();
        assert!(launch.forgotten() && launch.mode_reset);
        assert_eq!(launch.skip_permissions, Some(false));
    })
    .unwrap();
    // Asked twice for the same side chat, nothing is copied over it.
    let again = w
        .on_fork(json!({ "session_id": "c1", "side_session_id": "s1", "point": "a1" }))
        .await;
    assert_eq!(again["forked"], false);

    // Closed unused: its copy goes, the conversation stays.
    w.forget("s1").await;
    assert!(!copy.exists());
    assert!(original.exists() && w.with("c1", |_| ()).is_some());
}

#[tokio::test]
async fn an_unsent_copy_survives_a_restart_and_is_not_started_without_its_transcript() {
    let root = tempfile::tempdir().unwrap();
    let (w, _) = worker(root.path(), COPIES);
    w.on_fork(json!({ "session_id": "c1", "side_session_id": "s1", "point": "a1" }))
        .await;
    let saved = std::fs::read_to_string(w.config.state_file()).unwrap();
    assert!(saved.contains("\"unsent_copy\""), "{saved}");
    let again = Worker::new(
        iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
        w.config.clone(),
    );
    again.load_state().await;
    assert_eq!(again.with("s1", |s| s.unsent_copy), Some(true));
    assert_eq!(again.with("c1", |s| s.unsent_copy), Some(false));

    std::fs::remove_file(again.jsonl_path("s1").unwrap()).unwrap();
    let started = again
        .ensure_claude_for(
            "s1",
            &crate::cli::sess::Want::default(),
            crate::cli::turns::Owner::Current,
            None,
        )
        .await;
    match started {
        Err(crate::cli::turns::EnsureError::Failed(why)) => assert_eq!(why, COPY_GONE),
        other => panic!("started with no copy: {}", other.is_ok()),
    }
}

#[tokio::test]
async fn a_copy_claude_code_refuses_says_why_and_leaves_nothing() {
    let root = tempfile::tempdir().unwrap();
    let (w, _) = worker(
        root.path(),
        "echo 'No message found with message.uuid of: a7' >&2; exit 1",
    );
    let made = w
        .on_fork(json!({ "session_id": "c1", "side_session_id": "s1", "point": "a7" }))
        .await;
    assert_eq!(made["forked"], false);
    assert!(
        made["message"]
            .as_str()
            .unwrap()
            .contains("No message found")
    );
    assert!(w.with("s1", |_| ()).is_none());
}

#[tokio::test]
async fn a_session_of_another_sign_in_is_copied_with_leave_to_switch() {
    let root = tempfile::tempdir().unwrap();
    let body = format!(
        "case \"$*\" in *--allow-account-switch*) ;; *) \
         echo 'To continue on the current sign-in, add --allow-account-switch (same session)' >&2; exit 1;; esac\n{COPIES}"
    );
    let (w, _) = worker(root.path(), &body);
    let made = w
        .on_fork(json!({ "session_id": "c1", "side_session_id": "s1", "point": "a1" }))
        .await;
    assert_eq!(made, json!({ "forked": true }));
}

#[tokio::test]
async fn a_conversation_with_no_session_of_its_own_has_no_point() {
    let root = tempfile::tempdir().unwrap();
    let (w, original) = worker(root.path(), COPIES);
    let reason = async |id: &str| {
        w.on_fork_point(json!({ "session_id": id })).await["reason"]
            .as_str()
            .map(str::to_string)
    };
    assert_eq!(reason("nobody").await.as_deref(), Some("not_followed"));
    w.world()
        .sessions
        .insert("new".into(), Sess::new("new", "/tmp"));
    assert_eq!(reason("new").await.as_deref(), Some("no_reply"));
    w.with("c1", |s| s.delegated = true);
    assert_eq!(reason("c1").await.as_deref(), Some("sub_agent"));
    w.with("c1", |s| s.delegated = false);
    std::fs::remove_file(original).unwrap();
    assert_eq!(reason("c1").await.as_deref(), Some("not_followed"));
}
