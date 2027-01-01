use super::*;
use crate::cli::worker::tests_support::reply;

async fn card(root: &Path, direct: bool) -> Arc<Worker> {
    let w = worker(root);
    w.mark_resumed();
    reply(&w, "harness::send", |_| json!({"queued": true}));
    send(&w, "t0", "wait-card").await;
    end_of(&w, "t0").await;
    assert_eq!(w.with("c1", |s| s.asks.len()), Some(1));
    assert!(w.with("c1", |s| w.began_now(s)).flatten().is_none());
    let entry = if direct {
        let taken = w
            .on_answer(json!({
                "session_id":"c1", "question_id":"cc_p_call1",
                "answers":[{"header":"Permission","choice":"Allow once"}],
            }))
            .await;
        assert_eq!(taken["delivered"], true);
        let key = tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                if let Some(key) = w.with("c1", |s| s.external.front().cloned()).flatten() {
                    break key;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        crate::cli::turns::marker_entry_id(&key)
    } else {
        // The worker hands this answer straight to the waiting hook.
        reply(
            &w,
            "harness::ask::answer",
            |_| json!({"outcome":"not_delivered"}),
        );
        "e1".into()
    };
    let took = w
        .on_turn(json!({
            "session_id":"c1", "turn_id":"t1", "user_entry_id":entry,
            "skip_permissions":{"on":true},
            "message":{"role":"user","content":"Allow once"}
        }))
        .await;
    assert_eq!(took["accepted"], true);
    for _ in 0..200 {
        let replies = std::fs::read_to_string(root.join("replies")).unwrap_or_default();
        if replies.contains("\"behavior\":\"allow\"") {
            assert!(replies.contains("\"request_id\":\"r1\""));
            assert!(replies.contains("\"command\":\"touch rye\""));
            return w;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the card was never answered: {:?}", calls(&w));
}

#[tokio::test]
async fn after_a_card_only_continue_is_sent_with_the_gate_in_place() {
    for direct in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let w = card(&root, direct).await;
        written(&w, "tool_result").await;
        stopped(w).await;
        let again = worker_again(&root).await;
        let saved = again.with("c1", |s| s.began.clone()).flatten().unwrap();
        assert_eq!(saved.turn, "t1");
        assert_eq!(saved.message, crate::cli::turns::retry_message());
        assert!(!serde_json::to_string(&saved).unwrap().contains("touch rye"));
        again
            .hooks_on
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let socket = again.config.hook_socket();
        let settings = crate::cli::hooks::settings(Path::new("/bin/w"), Some(&socket), None, None);
        again.settings.set(settings).unwrap();
        still_runs(&again, "t1");
        again.resume_turns().await;
        again.mark_resumed();
        assert_eq!(end_of(&again, "t1").await["status"], "completed");
        let file = again.config.conversation_settings_file("c1");
        let settings = std::fs::read_to_string(file).unwrap();
        assert!(settings.contains("--gate"));
        let flags = &starts(&root)[1];
        assert!(!flags.contains("skip-permissions"));
        assert!(flags.contains("--permission-prompt-tool=stdio"));
        let lines = written(&again, "continue").await;
        assert_eq!(lines.matches("continue").count(), 1);
        assert_eq!(lines.matches("touch rye").count(), 1);
        assert_eq!(
            std::fs::read_to_string(root.join("replies"))
                .unwrap()
                .lines()
                .count(),
            1
        );
        again.stop();
    }
}

#[tokio::test]
async fn a_call_with_no_result_stops_the_turn_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::write(root.join("no-result"), "").unwrap();
    stopped(card(&root, true).await).await;
    let again = worker_again(&root).await;
    still_runs(&again, "t1");
    again.resume_turns().await;
    again.mark_resumed();
    let end = end_of(&again, "t1").await;
    assert_eq!(end["status"], "failed");
    assert!(
        end["reason"]
            .as_str()
            .unwrap()
            .contains("whether the call ran")
    );
    assert_eq!(starts(&root).len(), 1);
    assert!(
        calls(&again)
            .iter()
            .any(|(name, row)| name == "session::append"
                && row["custom"]["data"]["summary"] == end["reason"])
    );
    again.stop();
}

#[tokio::test]
async fn a_stop_after_the_answer_leaves_nothing_to_continue() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = card(&root, false).await;
    written(&w, "tool_result").await;
    assert!(w.with("c1", |s| w.began_now(s)).flatten().is_some());
    stop(&w, "t1").await;
    assert!(w.with("c1", |s| w.began_now(s)).flatten().is_none());
    w.stop();
}

// The model may ask to do the very same thing after "continue". That
// request needs its own decision, even when the last one was "Allow once".
#[tokio::test]
async fn the_same_command_after_restart_gets_a_new_card_and_can_be_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = card(&root, true).await;
    written(&w, "tool_result").await;
    stopped(w).await;

    std::fs::write(root.join("hangs"), "").unwrap();
    let again = worker_again(&root).await;
    still_runs(&again, "t1");
    again.resume_turns().await;
    again.mark_resumed();
    written(&again, "continue").await;
    let open = again.links.get("c1").unwrap();
    let mut waiting = crate::cli::link::asked::Waiting::default();
    again.ask_person(
        "c1",
        &open,
        &mut waiting,
        "r2".into(),
        json!({
            "subtype":"can_use_tool","tool_use_id":"call2","tool_name":"Bash",
            "input":{"command":"touch rye"}
        }),
    );
    end_of(&again, "t1").await;
    let answers = || std::fs::read_to_string(root.join("replies")).unwrap();
    assert_eq!(answers().lines().count(), 1);
    assert!(
        calls(&again)
            .iter()
            .any(|(name, payload)| name == "harness::ask::open"
                && payload["question_id"] == "cc_p_call2")
    );
    let no = again
        .on_answer(json!({
            "session_id":"c1", "question_id":"cc_p_call2",
            "answers":[{"header":"Permission","choice":"Deny"}]
        }))
        .await;
    assert_eq!(no["delivered"], true);
    for _ in 0..200 {
        if answers().lines().count() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let line: Value = serde_json::from_str(answers().lines().nth(1).unwrap()).unwrap();
    assert_eq!(line["response"]["request_id"], "r2");
    assert_eq!(line["response"]["response"]["behavior"], "deny");
    again.stop();
}

#[tokio::test]
async fn a_bypass_in_settings_stops_automatic_continuation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = card(&root, true).await;
    written(&w, "tool_result").await;
    stopped(w).await;
    std::fs::write(
        root.join("slot/settings.json"),
        r#"{"permissions":{"defaultMode":"bypassPermissions"}}"#,
    )
    .unwrap();
    let again = worker_again(&root).await;
    still_runs(&again, "t1");
    again.resume_turns().await;
    again.mark_resumed();
    let end = end_of(&again, "t1").await;
    assert_eq!(end["status"], "failed");
    assert!(
        end["reason"]
            .as_str()
            .unwrap()
            .contains("permission prompts skipped")
    );
    assert_eq!(starts(&root).len(), 1);
    again.stop();
}
