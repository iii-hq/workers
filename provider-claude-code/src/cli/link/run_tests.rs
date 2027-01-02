//! A conversation over the stream from its message to its end, with a stand-in
//! for Claude Code that keeps a transcript as Claude Code does.

use super::way::Way;
use crate::cli::owner::tests::fake_worker_with;
use crate::cli::sess::{Turn, Want};
use crate::cli::worker::{Worker, slug_for, tests_support::calls};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// Answers every message with "ok", one that says `wait` only once it is
/// stopped, and one that says `busy` after the end of a turn of its own. One
/// that says `refuse` or `ignore` runs on, whatever becomes of its Stop, and one
/// that says `deaf` ends without an answer to that. One that says `long` runs a
/// command until that is moved to the background, and one that says `unheard` is
/// not read by the first Claude Code. With a file `says-cut` it writes that it
/// was interrupted when it is told to end, and with a file `slow` it takes two
/// seconds to start. Knows the background session
/// until it is told to stop it.
const CLAUDE: &str = r##"#!/bin/bash
root=ROOT
echo "$*" >> "$root/calls"
case "$1" in
--version) echo '2.1.358 (Claude Code)' ;;
agents)
  if [ -e "$root/stopped" ]; then echo '[]'; else
    echo '[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"idle"}]'
  fi ;;
stop) touch "$root/stopped" ;;
--output-format*)
  [ -e "$root/ending" ] && touch "$root/overlap"
  for arg in "$@"; do case "$arg" in --session-id=*|--resume=*) session=${arg#*=} ;; esac; done
  file="PROJECT/$session.jsonl"
  trap '[ -e "$root/says-cut" ] && echo "{\"type\":\"user\",\"uuid\":\"cut\",\"message\":{\"role\":\"user\",\"content\":\"[Request interrupted by user]\"}}" >> "$file"; exit 143' TERM
  field() { printf '%s' "$line" | sed "s/.*\"$1\":\"\([^\"]*\)\".*/\1/"; }
  answered() { printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{}}}\n' "$(field request_id)"; }
  while read -r line; do
    case "$line" in
    *'"subtype":"initialize"'*) [ -e "$root/slow" ] && sleep 2; answered ;;
    *'"subtype":"set_model"'*|*'"subtype":"apply_flag_settings"'*)
      echo "$line" >> "$root/asked"
      case "$line" in *'"model":"none"'*)
        printf '{"type":"control_response","response":{"subtype":"error","request_id":"%s","error":"no such model"}}\n' "$(field request_id)"
        continue ;;
      esac
      answered ;;
    *'"subtype":"background_tasks"'*)
      echo "$line" >> "$root/asked"
      moved=false; [ "$(grep -c background_tasks "$root/asked")" -gt 1 ] && moved=true
      printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{"backgrounded":%s}}}\n' "$(field request_id)" "$moved"
      [ "$moved" = true ] || continue
      printf '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","content":"moved"}]}}\n'
      case "$last" in *batch*) continue ;; esac
      printf '{"type":"command_lifecycle","state":"started","command_uuid":"%s"}\n' "$steered"
      printf '{"type":"result","subtype":"success","is_error":false,"result":"ok","num_turns":2,"user_message_uuids":["%s","%s"]}\n' "$uuid" "$steered" ;;
    *'"subtype":"interrupt"'*)
      case "$last" in
      *refuse*)
        printf '{"type":"control_response","response":{"subtype":"error","request_id":"%s","error":"no"}}\n' "$(field request_id)"
        continue ;;
      *ignore*) while :; do sleep 0.2; done ;;
      *deaf*) ;;
      *) answered ;;
      esac
      for left in $steers; do printf '{"type":"command_lifecycle","state":"cancelled","command_uuid":"%s"}\n' "$left"; done
      steers=
      printf '{"type":"user","uuid":"i-%s","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}}\n' "$uuid" >> "$file"
      printf '{"type":"result","subtype":"error_during_execution","is_error":true,"terminal_reason":"aborted_streaming","num_turns":1,"user_message_uuids":["%s"]}\n' "$uuid" ;;
    *'"type":"control_response"'*)
      printf '%s\n' "$line" >> "$root/replies"
      [ -e "$root/no-result" ] && continue
      printf '%s\n' '{"type":"user","uuid":"out","message":{"content":[{"type":"tool_result","tool_use_id":"call1","content":"done"}]}}' >> "$file" ;;
    *'"type":"user"'*)
      # Read only once the command before it made room.
      case "$last$line" in *long*'"priority":"next"'*)
        steered=$(field uuid)
        steers="$steers $steered"
        echo "$steered" > "$root/steered"
        continue ;;
      esac
      case "$line" in *unheard*)
        if [ ! -e "$root/once" ]; then touch "$root/once"; while :; do sleep 0.2; done; fi ;;
      esac
      uuid=$(field uuid)
      last=$line
      case "$line" in *busy*)
        printf '{"type":"command_lifecycle","state":"queued","command_uuid":"%s"}\n' "$uuid"
        echo '{"type":"result","subtype":"success","is_error":false,"result":"The build is done.","num_turns":1,"origin":{"kind":"task-notification"}}'
        sleep 0.5 ;;
      esac
      printf '{"type":"command_lifecycle","state":"started","command_uuid":"%s"}\n' "$uuid"
      printf '%s\n' "$line" >> "$file"
      case "$line" in *wait-card*)
        printf '%s\n' '{"type":"assistant","uuid":"in","message":{"id":"ask","content":[{"type":"tool_use","id":"call1","name":"Bash","input":{"command":"touch rye"}}]}}' >> "$file"
        echo '{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_use_id":"call1","tool_name":"Bash","input":{"command":"touch rye"}}}' ;;
      esac
      case "$line" in
      *long-batch*)
        echo '{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"sleep 20"}},{"type":"tool_use","id":"second","name":"Bash"},{"type":"tool_use","id":"third","name":"Bash"}]}}' ;;
      *long*)
        echo '{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"sleep 99"}}]}}' ;;
      esac
      case "$line" in *wait*|*refuse*|*ignore*|*deaf*|*long*) continue ;; esac
      case "$line" in *continue*) [ -e "$root/hangs" ] && continue ;; esac
      said="{\"type\":\"assistant\",\"uuid\":\"a-$uuid\",\"message\":{\"id\":\"msg-$uuid\",\"role\":\"assistant\",\"model\":\"m\",\"content\":[{\"type\":\"text\",\"text\":\"ok\"}],\"stop_reason\":\"end_turn\"}}"
      echo "$said" >> "$file"
      echo "$said"
      printf '{"type":"result","subtype":"success","is_error":false,"result":"ok","num_turns":1,"user_message_uuids":["%s"]}\n' "$uuid"
      case "$line" in *close-input*)
        exec <&-
        touch "$root/closed"
        while :; do sleep 0.2; done ;;
      *close-output*)
        touch "$root/ending"
        exec >&-
        sleep 1
        rm "$root/ending"
        exit ;;
      esac ;;
    esac
  done ;;
esac
"##;

/// Waits until the stand-in just written in `root` can be started: a test beside
/// this one that starts a program may still hold it open for writing.
fn can_be_started(root: &Path) {
    for _ in 0..200 {
        let ran = std::process::Command::new(root.join("claude"))
            .arg("--version")
            .output();
        match ran {
            Err(error) if error.to_string().contains("Text file busy") => {
                std::thread::sleep(Duration::from_millis(10));
            }
            ran => return drop(ran.unwrap()),
        }
    }
    panic!("the stand-in stays busy");
}

/// A worker set to the stream, whose conversation `c1` ran in the background.
fn worker(root: &Path) -> Arc<Worker> {
    worker_on(root, None)
}

/// [`worker`], whose sessions get `engine_url`.
fn worker_on(root: &Path, engine_url: Option<&str>) -> Arc<Worker> {
    let folder = root.join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = folder.canonicalize().unwrap();
    let folder = folder.to_str().unwrap();
    let account = root.join("slot");
    let project = account.join("projects").join(slug_for(folder));
    std::fs::create_dir_all(&project).unwrap();
    let before = "{\"type\":\"user\",\"uuid\":\"old\"}\n";
    std::fs::write(project.join("u1.jsonl"), before).unwrap();
    let trusts = json!({ "projects": { folder: { "hasTrustDialogAccepted": true } } });
    std::fs::write(account.join(".claude.json"), trusts.to_string()).unwrap();

    let script = CLAUDE
        .replace("ROOT", root.to_str().unwrap())
        .replace("PROJECT", project.to_str().unwrap());
    let mut w = fake_worker_with(root, &script);
    can_be_started(root);
    let own = Arc::get_mut(&mut w).expect("nothing else holds it yet");
    own.config.connection = Way::Stream;
    own.config.engine_url = engine_url.map(str::to_string);
    own.config.config_dir_env = Some(account);
    w.with("c1", |s| {
        s.cwd = folder.into();
        s.offset = before.len() as u64;
        s.last_ts = None;
    });
    w
}

/// The worker after the one of [`worker`] stopped, with what that one saved.
async fn worker_again(root: &Path) -> Arc<Worker> {
    let mut w = fake_worker_with(root, &std::fs::read_to_string(root.join("claude")).unwrap());
    can_be_started(root);
    let own = Arc::get_mut(&mut w).expect("nothing else holds it yet");
    own.config.connection = Way::Stream;
    own.config.config_dir_env = Some(root.join("slot"));
    w.world().sessions.clear();
    w.load_state().await;
    w
}

async fn send(w: &Arc<Worker>, turn: &str, text: &str) {
    let message = json!({ "role": "user", "content": [{ "type": "text", "text": text }] });
    send_message(w, turn, message).await;
}

async fn send_message(w: &Arc<Worker>, turn: &str, message: Value) {
    let mut own = Turn::new(turn, 0);
    own.want = Some(Want::default());
    own.untyped = true;
    w.with("c1", |s| {
        s.turn = Some(own);
        s.unsent = Some(message.clone());
    });
    w.run_turn("c1", turn, &message, None, Want::default(), None)
        .await;
}

/// How the turn ended, as the harness is told.
async fn end_of(w: &Arc<Worker>, turn: &str) -> Value {
    for _ in 0..200 {
        let end = calls(w).into_iter().find(|(function, payload)| {
            function == "harness::turn::report"
                && payload["turn_id"] == turn
                && payload["kind"] == "completed"
        });
        if let Some((_, payload)) = end {
            // Seen only when the test fails.
            println!("{payload}");
            return payload;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{turn} never ended: {:?}", calls(w));
}

/// Waits until the Chat knows all that `c1`'s Claude Code did.
async fn free(w: &Worker) -> Arc<super::open::Open> {
    let open = w.links.get("c1").expect("it runs");
    for _ in 0..200 {
        if open.free() {
            return open;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never free: {:?}", calls(w));
}

fn starts(root: &Path) -> Vec<String> {
    let ran = std::fs::read_to_string(root.join("calls")).unwrap();
    let starts = ran.lines().filter(|call| call.starts_with("--output"));
    starts.map(str::to_string).collect()
}

#[tokio::test]
async fn a_background_conversation_goes_on_over_the_stream() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    for turn in ["t1", "t2"] {
        send(&w, turn, "bake").await;
        assert_eq!(end_of(&w, turn).await["status"], "completed");
    }
    // The same session, once its background session let go, in one process.
    assert!(root.join("stopped").exists());
    let starts = starts(&root);
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert!(starts[0].contains("--resume=u1"), "{starts:?}");
    assert!(starts[0].contains("--permission-mode auto"), "{starts:?}");
    let (way, bg) = w.with("c1", |s| (s.way, s.bg.clone())).unwrap();
    assert_eq!((way, bg), (Way::Stream, None));

    // Each answer once, though the transcript and the stream both have it.
    let answers = calls(&w).into_iter().filter(|(function, payload)| {
        function == "session::append" && payload["message"]["role"] == "assistant"
    });
    let answers: Vec<_> = answers.map(|(_, payload)| payload).collect();
    assert_eq!(answers.len(), 2, "{answers:?}");
    assert_eq!(answers[0]["message"]["content"][0]["text"], "ok");
    w.stop();
}

#[tokio::test]
async fn a_bad_file_stops_the_start_and_the_chat_names_it() {
    for name in [
        "app/.mcp.json",
        "app/.claude/settings.local.json",
        "app/.claude/settings.json",
        "slot/settings.json",
        "slot/.claude.json",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let w = worker(&root);
        let file = root.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{"bad":"\ud800"}"#).unwrap();
        send(&w, "t1", "bake").await;
        let end = end_of(&w, "t1").await;
        assert_eq!(end["status"], "failed", "{end}");
        let why = end["reason"].as_str().unwrap();
        assert!(why.contains(name) && why.contains("try again"), "{why}");
        assert!(starts(&root).is_empty());
        w.stop();
    }
}

// Prevents: a command from the project's `.mcp.json` run without a question.
#[tokio::test]
async fn a_projects_new_mcp_server_stays_off_and_the_chat_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    let servers = json!({ "mcpServers": { "acme-db": { "command": "acme" } } });
    std::fs::write(root.join("app/.mcp.json"), servers.to_string()).unwrap();
    for turn in ["t1", "t2"] {
        send(&w, turn, "bake").await;
        assert_eq!(end_of(&w, turn).await["status"], "completed");
    }
    let file = w.config.conversation_settings_file("c1");
    let settings: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    assert_eq!(settings["disabledMcpjsonServers"], json!(["acme-db"]));
    let told = crate::cli::worker::tests_support::notices(&w);
    let told = told.iter().filter(|line| line.contains("acme-db")).count();
    assert_eq!(told, 1);
    w.stop();
}

// Prevents: a conversation with limits run over the stream by a Claude Code that
// nothing holds to them, or without questions.
#[tokio::test]
async fn limits_hold_over_the_stream_as_in_the_background() {
    use crate::cli::limited::{BEGAN_BEFORE, NO_ENGINE, NO_GATE};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let failed = async |w: &Arc<Worker>, turn: &str, why: &str| {
        send(w, turn, "bake").await;
        let end = end_of(w, turn).await;
        assert_eq!(end["status"], "failed", "{end}");
        assert!(end["reason"].to_string().contains(why), "{end}");
    };
    let with_hooks = |w: &Worker| {
        w.hooks_on.store(true, std::sync::atomic::Ordering::SeqCst);
        let (program, socket) = (Path::new("/bin/w"), w.config.hook_socket());
        let settings = crate::cli::hooks::settings(program, Some(&socket), None, None);
        w.settings.set(settings).unwrap();
    };
    let w = worker(&root);
    w.with("c1", |s| s.limited = true);
    failed(&w, "n1", NO_GATE).await;
    with_hooks(&w);
    failed(&w, "n2", NO_ENGINE).await;
    assert!(starts(&root).is_empty());
    w.stop();

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker_on(&root, Some("ws://127.0.0.1:9"));
    with_hooks(&w);
    // One from before the limits, at work: the message does not go to it.
    send(&w, "t1", "wait").await;
    w.with("c1", |s| s.limited = true);
    failed(&w, "t2", BEGAN_BEFORE).await;
    w.links.get("c1").expect("it runs").stop().await.unwrap();
    free(&w).await;

    let skips = Want {
        skip_permissions: Some(true),
        ..Default::default()
    };
    for turn in ["t3", "t4"] {
        let mut own = Turn::new(turn, 0);
        own.want = Some(skips.clone());
        w.with("c1", |s| s.turn = Some(own));
        let message = json!({ "role": "user", "content": "bake" });
        w.run_turn("c1", turn, &message, None, skips.clone(), None)
            .await;
        assert_eq!(end_of(&w, turn).await["status"], "completed");
    }
    let starts = starts(&root);
    assert_eq!(starts.len(), 2, "{starts:?}");
    assert!(starts[1].contains("--resume=u1"), "{starts:?}");
    assert!(
        starts[1].contains("--permission-mode default"),
        "{starts:?}"
    );
    assert!(!starts[1].contains(crate::cli::skip::FLAG), "{starts:?}");
    let file = w.config.conversation_settings_file("c1");
    let settings: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let before = settings["hooks"]["PreToolUse"].as_array().unwrap();
    assert_eq!(before.len(), 1, "{settings}");
    let gate = &before[0]["hooks"][0];
    let command = gate["command"].as_str().unwrap();
    assert!(command.ends_with(" --gate --limited"), "{settings}");
    assert_eq!(gate["onFailure"], "block");
    assert_eq!(settings["disableAllHooks"], false);
    // The question itself comes over the stream.
    assert!(settings["hooks"].get("PermissionRequest").is_none());
    w.stop();
}

#[tokio::test]
async fn a_stop_ends_the_turn_and_the_next_message_goes_to_the_same_claude() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "wait").await;
    stop(&w, "t1").await;
    let began = std::time::Instant::now();
    assert_eq!(end_of(&w, "t1").await["status"], "cancelled");
    assert!(began.elapsed() < Duration::from_secs(5), "waited it out");
    send(&w, "t2", "bake").await;
    assert_eq!(end_of(&w, "t2").await["status"], "completed");
    assert_eq!(starts(&root).len(), 1);
    w.stop();
}

async fn stop(w: &Arc<Worker>, turn: &str) {
    let stop = json!({ "session_id": "c1", "turn_id": turn });
    assert_eq!(w.on_cancel(stop).await["cancelling"], true);
}

// Prevents: a turn the Chat calls stopped whose Claude Code works on.
#[tokio::test]
async fn a_claude_that_refuses_a_stop_ends() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "refuse").await;
    stop(&w, "t1").await;
    let began = std::time::Instant::now();
    assert_eq!(end_of(&w, "t1").await["status"], "cancelled");
    assert!(began.elapsed() < Duration::from_secs(5), "waited it out");
    send(&w, "t2", "bake").await;
    assert_eq!(end_of(&w, "t2").await["status"], "completed");
    assert_eq!(starts(&root).len(), 2);
    w.stop();
}

// Prevents: "Could not reach Claude Code" for the message after a Stop that
// Claude Code did not hear.
#[tokio::test]
async fn the_message_after_a_stop_nobody_heard_starts_another_claude() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "ignore").await;
    stop(&w, "t1").await;
    assert_eq!(end_of(&w, "t1").await["status"], "cancelled");
    let old = w.links.get("c1");
    assert!(old.is_none_or(|open| open.ending()));
    send(&w, "t2", "bake").await;
    assert_eq!(end_of(&w, "t2").await["status"], "completed");
    assert_eq!(starts(&root).len(), 2);
    w.stop();
}

// Prevents: a Claude Code killed at the next message, for a Stop it took
// without a word.
#[tokio::test]
async fn a_stop_that_worked_without_an_answer_ends_no_claude() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "deaf").await;
    stop(&w, "t1").await;
    assert_eq!(end_of(&w, "t1").await["status"], "cancelled");
    send(&w, "t2", "wait").await;
    tokio::time::sleep(Duration::from_millis(crate::cli::turns::CANCEL_GRACE_MS)).await;
    assert!(w.turn_is("c1", "t2"), "{:?}", calls(&w));
    assert!(w.links.get("c1").is_some_and(|open| !open.ending()));
    assert_eq!(starts(&root).len(), 1);
    w.stop();
}

// Prevents: a retry told as done, with no answer, because the turn before it
// ended only now.
#[tokio::test]
async fn a_late_end_is_none_of_a_turn_whose_message_is_still_to_be_sent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "wait").await;
    // A retry is not marked as a message on its way.
    let mut retry = Turn::new("t2", 0);
    retry.want = Some(Want::default());
    w.with("c1", |s| s.turn = Some(retry));
    let open = w.links.get("c1").expect("it runs");
    open.stop().await.unwrap();
    while open.at_work() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(w.turn_is("c1", "t2"), "{:?}", calls(&w));

    let message = json!({ "role": "user", "content": [{ "type": "text", "text": "bake" }] });
    w.run_turn("c1", "t2", &message, None, Want::default(), None)
        .await;
    assert_eq!(end_of(&w, "t2").await["status"], "completed");
    w.stop();
}

// Prevents: a message sent beside an open card dropped once the card is
// answered.
#[tokio::test]
async fn a_message_that_waited_for_a_card_goes_to_the_same_claude() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "bake").await;
    assert_eq!(end_of(&w, "t1").await["status"], "completed");
    free(&w).await;
    // As the turn that answered the card leaves it.
    w.with("c1", |s| {
        let mut turn = Turn::new("t2", 0);
        turn.prompt_seen = true;
        s.turn = Some(turn);
        s.behind = vec![waiting("with rye", "e2")];
    });
    w.behind_tick("c1").await;
    assert_eq!(end_of(&w, "t2").await["status"], "completed");
    let file = w.jsonl_path("c1").expect("its transcript");
    let said = std::fs::read_to_string(file).unwrap();
    assert!(said.contains("with rye"), "{said}");
    assert_eq!(starts(&root).len(), 1);
    w.stop();
}

fn waiting(text: &str, entry: &str) -> crate::cli::behind::Behind {
    let message = json!({ "role": "user", "content": text });
    serde_json::from_value(json!({ "message": message, "entry": entry })).unwrap()
}

// Prevents: a turn that ends with the answer to the first of two messages, and
// the answer to the second told as something Claude began by itself.
#[tokio::test]
async fn the_second_message_that_waited_waits_for_the_firsts_answer() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "bake").await;
    assert_eq!(end_of(&w, "t1").await["status"], "completed");
    let open = free(&w).await;
    w.with("c1", |s| {
        let mut turn = Turn::new("t2", 0);
        turn.prompt_seen = true;
        s.turn = Some(turn);
        s.behind = vec![waiting("wait", "e2"), waiting("with rye", "e3")];
    });
    w.behind_tick("c1").await;
    // Read: from here on the turn could take the next.
    for _ in 0..100 {
        if w.with("c1", |s| s.turn.as_ref().is_some_and(|t| t.prompt_seen)) == Some(true) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        w.poll_session("c1").await;
    }
    assert!(open.at_work());
    w.behind_tick("c1").await;
    assert_eq!(w.with("c1", |s| s.behind.len()), Some(1));
    w.stop();
}

// Prevents: the turn that follows a message sent into a stopped one ended by
// that one's late end.
#[tokio::test]
async fn a_late_end_is_none_of_what_claude_does_next() {
    use super::open::News;
    use super::turns::End;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "bake").await;
    assert_eq!(end_of(&w, "t1").await["status"], "completed");
    w.with("c1", |s| {
        let mut turn = Turn::new("w1", 0);
        turn.prompt_seen = true;
        turn.wake = true;
        s.turn = Some(turn);
        s.steers.push(crate::cli::sess::Steer {
            entry_id: "e2".into(),
            turn_id: "t1".into(),
            text: Some("wait".into()),
            typed: None,
            held: false,
        });
    });
    let open = free(&w).await;
    assert_eq!(open.say(None, "wait", || true), Ok(true));
    let late = News::Ended(Some("t1".into()), End::Stopped { by_person: true });
    w.on_news("c1", &open, vec![late]).await;
    assert!(w.turn_is("c1", "w1"), "{:?}", calls(&w));
    // What it follows failed, and Claude goes on with the message.
    let failed = |of: Option<&str>, words: &str| {
        let mut failure = super::failure::Failure::gone();
        failure.kind = super::failure::Kind::Other;
        failure.words = words.into();
        News::Ended(of.map(str::to_string), End::Failed(failure))
    };
    w.on_news("c1", &open, vec![failed(Some("t1"), "before")])
        .await;
    assert!(w.with("c1", |s| s.failure.is_none()).unwrap());
    w.on_news("c1", &open, vec![failed(None, "its own")]).await;
    assert!(w.with("c1", |s| s.failure.is_some()).unwrap());
    assert!(w.turn_is("c1", "w1"));
    open.stop().await.unwrap();
    end_of(&w, "w1").await;
    w.stop();
}

#[tokio::test]
async fn an_old_follower_cannot_end_the_replacements_turn() {
    use super::open::News;
    use super::turns::End;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "bake").await;
    end_of(&w, "t1").await;
    let old = free(&w).await;
    w.end_link("c1").await;
    send(&w, "t2", "wait").await;
    let current = w.links.get("c1").unwrap();
    assert!(!Arc::ptr_eq(&old, &current));
    for _ in 0..100 {
        w.poll_session("c1").await;
        if w.with("c1", |s| s.turn.as_ref().is_some_and(|t| t.prompt_seen)) == Some(true) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        w.with("c1", |s| s.turn.as_ref().unwrap().prompt_seen)
            .unwrap()
    );
    let mut failure = super::failure::Failure::gone();
    failure.kind = super::failure::Kind::Other;
    let late = vec![
        News::Ended(None, End::Failed(failure)),
        News::Ended(Some("t1".into()), End::Done),
    ];
    w.on_news("c1", &old, late).await;
    assert!(w.turn_is("c1", "t2"));
    assert!(w.with("c1", |s| s.failure.is_none()).unwrap());
    w.stop();
}

#[tokio::test]
async fn a_failed_write_ends_the_process_that_kept_its_output_open() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "close-input").await;
    end_of(&w, "t1").await;
    let open = free(&w).await;
    let pid = open.pid().unwrap();
    for _ in 0..200 {
        if root.join("closed").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(root.join("closed").exists());
    open.link.write(json!({})).unwrap();
    for _ in 0..250 {
        if w.links.get("c1").is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(w.links.get("c1").is_none());
    // SAFETY: signal 0 only asks whether the process is there.
    assert_ne!(unsafe { libc::kill(pid as i32, 0) }, 0);
    w.stop();
}

#[tokio::test]
async fn a_new_start_waits_for_the_process_that_closed_its_output() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "close-output").await;
    assert_eq!(end_of(&w, "t1").await["status"], "completed");
    for _ in 0..200 {
        if w.links.get("c1").is_none_or(|open| open.ending()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    send(&w, "t2", "bake").await;
    assert_eq!(end_of(&w, "t2").await["status"], "completed");
    assert_eq!(starts(&root).len(), 2);
    assert!(!root.join("overlap").exists());
    w.stop();
}

// Prevents: a conversation that says it works for ever after its Claude Code
// crashed.
#[tokio::test]
async fn a_claude_that_dies_fails_the_turn_and_the_next_message_starts_another() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "wait").await;
    w.links.get("c1").expect("it runs").end().await;
    let end = end_of(&w, "t1").await;
    assert_eq!(end["status"], "failed");
    assert_eq!(end["error_kind"], "agent_exited");
    send(&w, "t2", "bake").await;
    assert_eq!(end_of(&w, "t2").await["status"], "completed");
    assert_eq!(starts(&root).len(), 2);
    w.stop();
}

// Prevents: a message sent while Claude Code was at something of its own told
// as answered when that ended.
#[tokio::test]
async fn an_end_of_claude_codes_own_turn_is_none_of_a_waiting_message() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "busy").await;
    assert_eq!(end_of(&w, "t1").await["status"], "completed");
    let calls = calls(&w);
    let at = |found: fn(&(String, Value)) -> bool| calls.iter().position(found);
    let answered = at(|(function, payload)| {
        function == "session::append" && payload["message"]["role"] == "assistant"
    });
    let ended = at(|(function, payload)| {
        function == "harness::turn::report" && payload["kind"] == "completed"
    });
    assert!(answered.is_some() && answered < ended, "{calls:?}");
    w.stop();
}

/// What Claude Code was asked beside the messages.
fn asked(root: &Path) -> Vec<Value> {
    let asked = std::fs::read_to_string(root.join("asked")).unwrap_or_default();
    let asked = asked
        .lines()
        .map(|line| serde_json::from_str(line).unwrap());
    asked.map(|line: Value| line["request"].clone()).collect()
}

// Prevents: a background command ended for another model or effort.
#[tokio::test]
async fn another_model_or_effort_starts_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    let turn = async |turn: &str, model: &str, effort: &str| {
        let want = Want {
            model: Some(model.into()),
            effort: Some(effort.into()),
            ..Want::default()
        };
        let message = json!({ "role": "user", "content": [{ "type": "text", "text": "bake" }] });
        let mut own = Turn::new(turn, 0);
        own.want = Some(want.clone());
        w.with("c1", |s| s.turn = Some(own));
        w.run_turn("c1", turn, &message, None, want, None).await;
        assert_eq!(end_of(&w, turn).await["status"], "completed");
        free(&w).await;
    };
    turn("t1", "rye", "low").await;
    assert!(asked(&root).is_empty());
    turn("t2", "rye", "high").await;
    turn("t3", "spelt", "high").await;
    turn("t4", "spelt", "high").await;
    assert_eq!(starts(&root).len(), 1);
    // One it does not take comes with a new start.
    turn("t5", "none", "high").await;
    let all = starts(&root);
    assert_eq!(all.len(), 2, "{all:?}");
    assert!(all[1].contains("--model none"), "{all:?}");
    assert_eq!(
        asked(&root),
        [
            json!({ "subtype": "apply_flag_settings", "settings": { "effortLevel": "high" } }),
            json!({ "subtype": "set_model", "model": "spelt" }),
            json!({ "subtype": "set_model", "model": "none" }),
        ]
    );
    let launch = w.with("c1", |s| s.launch.clone()).flatten().unwrap();
    assert_eq!(launch.model.as_deref(), Some("none"));
    assert_eq!(launch.effort.as_deref(), Some("high"));
    w.stop();
}

// Prevents: a size chosen in iii that Claude Code never hears of, and a new
// start with every message for it.
#[tokio::test]
async fn a_chosen_compact_size_comes_with_one_new_start() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    let turn = async |turn: &str, size: Value| {
        let payload = json!({ "auto_compact": size });
        let want = Want {
            auto_compact: crate::cli::window::AutoCompact::from_turn(&payload),
            ..Want::default()
        };
        let message = json!({ "role": "user", "content": [{ "type": "text", "text": "bake" }] });
        let mut own = Turn::new(turn, 0);
        own.want = Some(want.clone());
        w.with("c1", |s| s.turn = Some(own));
        w.run_turn("c1", turn, &message, None, want, None).await;
        assert_eq!(end_of(&w, turn).await["status"], "completed");
        free(&w).await;
        let file = std::fs::read(w.config.conversation_settings_file("c1")).unwrap();
        let file: Value = serde_json::from_slice(&file).unwrap();
        let size = file["env"][crate::cli::catalog::WINDOW_VAR].clone();
        (starts(&root).len(), size)
    };
    // Nobody chose one: it runs as it is.
    let default = json!({ "tokens": 400_000, "default": true });
    assert_eq!(turn("t1", default).await, (1, json!("")));
    let chosen = json!({ "tokens": 160_000 });
    assert_eq!(turn("t2", chosen.clone()).await, (2, json!("160000")));
    assert_eq!(turn("t3", chosen).await, (2, json!("160000")));
    w.stop();
}

// Prevents: the background session a person started stopped for a message from
// the Chat, before the worker has one of its own.
#[tokio::test]
async fn a_session_that_began_outside_the_chat_starts_in_the_background_first() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    w.with("c1", |s| s.outside = true);
    assert_eq!(w.settle_way("c1").await, Way::Background);
    assert!(!root.join("stopped").exists());
    w.with("c1", |s| s.outside = false);
    assert_eq!(w.settle_way("c1").await, Way::Stream);
    assert!(root.join("stopped").exists());
    w.stop();
}

/// The records Claude Code keeps of two processes in one session: the one the
/// worker talks to, and, `with_terminal`, one in the person's terminal.
fn records(w: &Worker, session: &str, with_terminal: bool) {
    let records = w.claude_config("c1").config_dir.join("sessions");
    std::fs::create_dir_all(&records).unwrap();
    for (file, entrypoint) in [("1.json", "sdk-cli"), ("2.json", "cli")] {
        let said = json!({
            "pid": std::process::id(), "sessionId": session,
            "kind": "interactive", "entrypoint": entrypoint, "status": "idle",
        });
        if entrypoint == "sdk-cli" || with_terminal {
            std::fs::write(records.join(file), said.to_string()).unwrap();
        }
    }
}

// Prevents: a Stop that tells the person to press Escape in a terminal, for a
// Claude Code the worker runs itself, and one that says nothing of a real one.
#[tokio::test]
async fn only_a_claude_code_of_the_persons_is_a_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    let session = "0b0f5a0e-6c1e-4f0e-9a6b-2f4a5d1c7e11";
    w.with("c1", |s| {
        s.claude_session_id = Some(session.into());
        s.bg = None;
        s.way = Way::Stream;
    });
    records(&w, session, false);
    assert!(w.followed_in_terminal("c1").is_none());
    records(&w, session, true);
    let said = w.followed_in_terminal("c1").expect("the terminal");
    assert_eq!(said["entrypoint"], "cli");
    w.stop();
}

// Prevents: two Claude Codes that write into one session.
#[tokio::test]
async fn a_session_open_in_a_terminal_as_well_goes_on_in_the_background() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "bake").await;
    assert_eq!(end_of(&w, "t1").await["status"], "completed");
    free(&w).await;
    let session = "0b0f5a0e-6c1e-4f0e-9a6b-2f4a5d1c7e11";
    w.with("c1", |s| s.claude_session_id = Some(session.into()));
    records(&w, session, false);
    assert_eq!(w.settle_way("c1").await, Way::Stream);
    assert!(w.links.get("c1").is_some());
    records(&w, session, true);
    assert_eq!(w.settle_way("c1").await, Way::Background);
    assert!(w.links.get("c1").is_none(), "the worker's own ended");
    assert_eq!(w.with("c1", |s| s.way), Some(Way::Background));
    // And it does not move back while the terminal has it.
    assert_eq!(w.settle_way("c1").await, Way::Background);
    w.stop();
}

#[path = "after_tests.rs"]
mod after_tests;
#[path = "picture_tests.rs"]
mod picture_tests;
#[path = "steer_tests.rs"]
mod steer_tests;

/// The harness still runs `turn` when the next worker asks.
fn still_runs(w: &Worker, turn: &'static str) {
    crate::cli::worker::tests_support::reply(
        w,
        "harness::status",
        move |_| json!({ "status": "running", "turn_id": turn, "open_asks": 0 }),
    );
}

/// Waits until `c1`'s transcript has `words`.
async fn written(w: &Arc<Worker>, words: &str) -> String {
    for _ in 0..200 {
        let lines = w.jsonl_path("c1").map(std::fs::read_to_string);
        if let Some(Ok(lines)) = lines.filter(|l| l.as_ref().is_ok_and(|l| l.contains(words))) {
            w.poll_session("c1").await;
            return lines;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{words} was never written");
}

// Prevents: the first message of a new conversation lost with an update of the
// worker, before anything was looked up for it.
#[tokio::test]
async fn a_first_message_nothing_was_started_for_is_for_the_next_worker() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    let message = json!({ "role": "user", "content": [{ "type": "text", "text": "late" }] });
    let mut turn = Turn::new("t1", 0);
    turn.want = Some(Want {
        model: Some("sonnet".into()),
        effort: Some("high".into()),
        ..Want::default()
    });
    turn.untyped = true;
    w.with("c1", |s| {
        (s.started, s.way, s.bg) = (false, Way::Background, None);
        s.claude_session_id = None;
        (s.turn, s.unsent) = (Some(turn), Some(message));
    });
    stopped(w).await;

    let again = worker_again(&root).await;
    still_runs(&again, "t1");
    again.resume_turns().await;
    again.mark_resumed();
    assert_eq!(end_of(&again, "t1").await["status"], "completed");
    let flags = &starts(&root)[0];
    assert!(flags.contains("--model sonnet --effort high"), "{flags}");
    let lines = std::fs::read_to_string(again.jsonl_path("c1").unwrap()).unwrap();
    assert_eq!(lines.matches("late").count(), 1, "{lines}");
    again.stop();
}

// Prevents: a message that runs without permission questions because they were
// off when it was sent, though the person turned them on again meanwhile.
#[tokio::test]
async fn an_unsent_message_runs_with_questions_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    let message = json!({ "role": "user", "content": [{ "type": "text", "text": "late" }] });
    let want = Want {
        model: Some("sonnet".into()),
        skip_permissions: Some(true),
        ..Want::default()
    };
    let mut turn = Turn::new("t1", 0);
    turn.want = Some(want);
    turn.untyped = true;
    w.with("c1", |s| {
        (s.started, s.way, s.bg) = (false, Way::Background, None);
        s.claude_session_id = None;
        (s.turn, s.unsent) = (Some(turn), Some(message));
    });
    stopped(w).await;

    let again = worker_again(&root).await;
    still_runs(&again, "t1");
    again.resume_turns().await;
    again.mark_resumed();
    assert_eq!(end_of(&again, "t1").await["status"], "completed");
    let flags = &starts(&root)[0];
    assert!(flags.contains("--model sonnet"), "{flags}");
    assert!(!flags.contains(crate::cli::skip::FLAG), "{flags}");
    again.stop();
}

// The same, for a message that waits behind a card.
#[tokio::test]
async fn a_message_behind_a_card_runs_with_questions_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    w.with("c1", |s| {
        s.way = Way::Stream;
        s.behind.push(crate::cli::behind::Behind {
            message: json!({ "role": "user", "content": "late" }),
            entry: None,
            want: Want {
                effort: Some("high".into()),
                skip_permissions: Some(true),
                ..Want::default()
            },
            tries: 0,
        });
    });
    stopped(w).await;
    let again = worker_again(&root).await;
    let want = again.with("c1", |s| s.behind[0].want.clone()).unwrap();
    assert_eq!(want.skip_permissions, Some(false));
    assert_eq!(want.effort.as_deref(), Some("high"));
    again.stop();
}

/// Waits until Claude Code was started `times` times.
async fn started(root: &Path, times: usize) {
    for _ in 0..200 {
        let ran = std::fs::read_to_string(root.join("calls")).unwrap_or_default();
        if ran.matches("--output-format").count() >= times {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("Claude Code was not started {times} times");
}

async fn stopped(w: Arc<Worker>) {
    w.end_links().await;
    w.stop();
    w.save_now().await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let ended = |(function, payload): &(String, Value)| {
        function == "harness::turn::report" && payload["turn_id"] != "t0"
    };
    assert!(!calls(&w).iter().any(ended), "{:?}", calls(&w));
}

// Prevents: a turn cut by an update of the worker that the person has to start
// again, or one that takes the worker down each time and runs for ever.
#[tokio::test]
async fn a_turn_goes_on_after_a_restart_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "wait for it").await;
    written(&w, "wait for it").await;
    // Its last line says who stopped it, not that the person did.
    std::fs::write(root.join("says-cut"), "").unwrap();
    stopped(w).await;

    std::fs::write(root.join("hangs"), "").unwrap();
    let again = worker_again(&root).await;
    still_runs(&again, "t1");
    again.resume_turns().await;
    again.mark_resumed();
    let lines = written(&again, "continue").await;
    assert_eq!(lines.matches("wait for it").count(), 1, "{lines}");
    assert!(lines.contains("interrupted"), "{lines}");
    stopped(again).await;

    // It went on once already.
    let third = worker_again(&root).await;
    still_runs(&third, "t1");
    third.resume_turns().await;
    third.mark_resumed();
    assert_eq!(end_of(&third, "t1").await["status"], "failed");
    assert_eq!(starts(&root).len(), 2);
    third.stop();
}

// A worker that stopped between the write and its note saved the UUID
// beside a message it still called unsent.
#[tokio::test]
async fn a_queued_message_is_repeated_only_if_it_never_arrived() {
    for (text, arrived) in [("wait here", true), ("unheard", false)] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let w = worker(&root);
        send(&w, "t0", "bake").await;
        end_of(&w, "t0").await;
        let open = free(&w).await;
        let mut turn = Turn::new("t1", 0);
        turn.want = Some(Want::default());
        turn.untyped = true;
        w.with("c1", |s| {
            s.turn = Some(turn);
            s.unsent = Some(json!({"role":"user", "content":text}));
        });
        open.say(Some("t1"), text, || true).unwrap();
        let file = w.jsonl_path("c1").unwrap();
        let ready = || {
            if arrived {
                std::fs::read_to_string(&file).unwrap().contains(text)
            } else {
                root.join("once").exists()
            }
        };
        for _ in 0..200 {
            if ready() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(ready());
        stopped(w).await;
        let again = worker_again(&root).await;
        let saved = again.with("c1", |s| s.began.clone()).flatten().unwrap();
        assert!(saved.unsent && saved.lines.len() == 1);
        still_runs(&again, "t1");
        again.resume_turns().await;
        again.mark_resumed();
        assert_eq!(end_of(&again, "t1").await["status"], "completed");
        let lines = std::fs::read_to_string(&file).unwrap();
        assert_eq!(lines.matches(text).count(), 1, "{lines}");
        assert_eq!(lines.contains("continue"), arrived, "{lines}");
        again.stop();
    }
}

// Prevents: a message Claude Code never got, taken for answered by the answer to
// the one before it.
#[tokio::test]
async fn a_message_nobody_read_is_sent_again_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t0", "bake").await;
    end_of(&w, "t0").await;
    free(&w).await;
    send(&w, "t1", "unheard").await;
    for _ in 0..200 {
        if root.join("once").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    stopped(w).await;

    let again = worker_again(&root).await;
    still_runs(&again, "t1");
    again.resume_turns().await;
    again.mark_resumed();
    assert_eq!(end_of(&again, "t1").await["status"], "completed");
    let lines = std::fs::read_to_string(again.jsonl_path("c1").unwrap()).unwrap();
    assert_eq!(lines.matches("unheard").count(), 1, "{lines}");
    assert!(!lines.contains("continue"), "{lines}");
    again.stop();
}

// Prevents: a second Claude Code in a session the first still ends in, or a
// message lost because it came while the worker stopped.
#[tokio::test]
async fn a_message_that_comes_as_the_worker_stops_is_for_the_next_one() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t0", "bake").await;
    end_of(&w, "t0").await;
    free(&w).await;
    w.end_links().await;
    send(&w, "t1", "late").await;
    stopped(w).await;
    assert_eq!(starts(&root).len(), 1);

    let again = worker_again(&root).await;
    still_runs(&again, "t1");
    again.resume_turns().await;
    again.mark_resumed();
    assert_eq!(end_of(&again, "t1").await["status"], "completed");
    let lines = std::fs::read_to_string(again.jsonl_path("c1").unwrap()).unwrap();
    assert_eq!(lines.matches("late").count(), 1, "{lines}");
    assert!(!lines.contains("continue"), "{lines}");
    again.stop();
}

// Prevents: the first message after a quiet while lost with an update of the
// worker, whose Claude Code was still starting.
#[tokio::test]
async fn a_message_whose_claude_code_still_starts_is_for_the_next_worker() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    std::fs::write(root.join("slow"), "").unwrap();
    let starting = tokio::spawn({
        let w = w.clone();
        async move { send(&w, "t1", "late").await }
    });
    started(&root, 1).await;
    stopped(w).await;
    starting.abort();
    let _ = starting.await;
    std::fs::remove_file(root.join("slow")).unwrap();

    let again = worker_again(&root).await;
    still_runs(&again, "t1");
    again.resume_turns().await;
    again.mark_resumed();
    assert_eq!(end_of(&again, "t1").await["status"], "completed");
    let lines = std::fs::read_to_string(again.jsonl_path("c1").unwrap()).unwrap();
    assert_eq!(lines.matches("late").count(), 1, "{lines}");
    assert!(!lines.contains("continue"), "{lines}");
    again.stop();
}

// Prevents: "Try again" that sends `continue` for a message nobody ever read.
#[tokio::test]
async fn a_message_cut_twice_before_it_was_sent_is_still_to_be_sent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    std::fs::write(root.join("slow"), "").unwrap();
    let starting = tokio::spawn({
        let w = w.clone();
        async move { send(&w, "t1", "late").await }
    });
    started(&root, 1).await;
    stopped(w).await;
    starting.abort();

    let second = worker_again(&root).await;
    still_runs(&second, "t1");
    second.resume_turns().await;
    second.mark_resumed();
    started(&root, 2).await;
    stopped(second).await;

    // Not a third time by itself.
    let again = worker_again(&root).await;
    still_runs(&again, "t1");
    again.resume_turns().await;
    again.mark_resumed();
    let end = end_of(&again, "t1").await;
    assert_eq!(end["status"], "failed", "{end}");
    assert_eq!(end["undelivered"], true, "{end}");
    let unsent = again.with("c1", |s| s.unsent.clone()).flatten().unwrap();
    assert_eq!(unsent["content"][0]["text"], "late");
    again.stop();
}

// Prevents: two Claude Codes in one session, once a worker was killed.
#[tokio::test]
async fn a_claude_code_that_outlived_its_worker_ends() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "wait").await;
    let mark = w.with("c1", |s| s.process.clone()).flatten().unwrap();
    assert_eq!(super::left::Mark::now(mark.pid), Some(mark.clone()));
    w.save_now().await.unwrap();
    let again = worker_again(&root).await;
    again.end_left_over().await;
    assert_ne!(super::left::Mark::now(mark.pid), Some(mark));
    assert_eq!(again.with("c1", |s| s.process.clone()).flatten(), None);
    again.stop();
    w.stop();
}

// Prevents: a Claude Code for every conversation ever opened, or one ended with
// something still to do.
#[tokio::test]
async fn a_claude_code_nobody_uses_ends() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "bake").await;
    end_of(&w, "t1").await;
    let open = free(&w).await;
    let long_ago = || {
        w.with("c1", |s| s.last_activity = 0);
        open.silent_since(super::unused::UNUSED);
    };
    w.end_unused().await;
    assert!(w.links.get("c1").is_some(), "used just now");
    long_ago();
    open.read(&json!({ "type": "assistant", "message": { "content": [
        { "type": "tool_use", "id": "w1", "name": "ScheduleWakeup", "input": { "delaySeconds": 600 } },
    ] } }));
    open.read(&json!({ "type": "result", "subtype": "success", "result": "ok", "num_turns": 1 }));
    open.told();
    long_ago();
    w.end_unused().await;
    assert!(w.links.get("c1").is_some(), "it wants to wake up");
    open.read(&json!({ "type": "assistant", "message": { "content": [
        { "type": "tool_use", "id": "w2", "name": "ScheduleWakeup", "input": { "stop": true } },
    ] } }));
    open.read(&json!({ "type": "result", "subtype": "success", "result": "ok", "num_turns": 1 }));
    open.told();
    long_ago();
    // A sub-agent in one long call writes nothing.
    let child = w.new_child("c1", "a1", "c1-a1").unwrap();
    w.with(&child, |c| (c.ready, c.done) = (true, false));
    w.end_unused().await;
    assert!(w.links.get("c1").is_some(), "a sub-agent works");
    // Its end was missed.
    let file = w.with(&child, |c| c.file.clone()).flatten().unwrap();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let old = std::time::SystemTime::now() - Duration::from_secs(3 * 60 * 60);
    std::fs::File::create(&file)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let steer = crate::cli::sess::Steer {
        entry_id: "e2".into(),
        turn_id: "t1".into(),
        text: None,
        typed: None,
        held: false,
    };
    w.with("c1", |s| s.steers.push(steer));
    w.end_unused().await;
    assert!(w.links.get("c1").is_some(), "a message is on its way");
    w.with("c1", |s| s.steers.clear());
    w.end_unused().await;
    assert!(w.links.get("c1").is_none());
    // The next message starts one in the same session.
    send(&w, "t2", "bake").await;
    assert_eq!(end_of(&w, "t2").await["status"], "completed");
    assert_eq!(starts(&root).len(), 2);
    w.stop();
}

#[tokio::test]
async fn a_long_tool_call_keeps_a_sub_agent_alive() {
    let call = json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"a"}]}});
    let result =
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a"}]}});
    for (hours, tail, live) in [
        (3, format!("{call}\n"), true),
        (3, format!("{call}\n{result}\n"), false),
        (28, format!("{call}\n"), false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let w = worker(&root);
        send(&w, "t1", "bake").await;
        end_of(&w, "t1").await;
        let open = free(&w).await;
        let child = w.new_child("c1", "a1", "c1-a1").unwrap();
        w.with(&child, |c| (c.ready, c.done) = (true, false));
        let file = w.with(&child, |c| c.file.clone()).flatten().unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, tail).unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(hours * 3600);
        std::fs::File::open(&file)
            .unwrap()
            .set_modified(old)
            .unwrap();
        w.with("c1", |s| s.last_activity = 0);
        open.silent_since(super::unused::UNUSED);
        w.end_unused().await;
        assert_eq!(w.links.get("c1").is_some(), live);
        w.stop();
    }
}

#[tokio::test]
async fn a_turn_nothing_comes_of_ends_with_words() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "wait").await;
    let open = w.links.get("c1").unwrap();
    let turn = w.with("c1", |s| s.turn.clone()).flatten().unwrap();
    w.end_silent("c1", &open, &turn).await;
    assert!(w.turn_is("c1", "t1"));
    w.with("c1", |s| s.last_activity = 0);
    open.silent_since(super::watch::SILENT);
    w.end_silent("c1", &open, &turn).await;
    let end = end_of(&w, "t1").await;
    assert_eq!(end["status"], "failed", "{end}");
    assert!(end["reason"].to_string().contains("10 minutes"), "{end}");
    w.stop();
}

#[tokio::test]
async fn a_steer_given_up_never_reaches_a_new_process() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "wait").await;
    written(&w, "wait").await;
    w.with("c1", |s| {
        s.steers.push(crate::cli::sess::Steer {
            entry_id: "e2".into(),
            turn_id: "t1".into(),
            text: Some("late".into()),
            typed: Some("late".into()),
            held: false,
        })
    });
    w.give_up_steers("c1", "Claude Code starts again").await;
    w.end_link("c1").await;
    end_of(&w, "t1").await;
    send(&w, "t2", "wait again").await;
    written(&w, "wait again").await;
    let open = w.links.get("c1").unwrap();
    assert_eq!(w.say_steer("c1", &open, "e2", "late", false), Ok(false));
    assert!(!open.unread());
    w.stop();
}

// Prevents: a message that waits an hour for the command before it.
#[tokio::test]
async fn a_long_command_makes_room_for_a_message() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    send(&w, "t1", "long").await;
    let open = w.links.get("c1").unwrap();
    for _ in 0..200 {
        if !open.calls().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    open.say(None, "faster", || true).unwrap();
    w.make_room("c1", &open);
    assert_eq!(end_of(&w, "t1").await["status"], "completed");
    // Refused once, as one that Claude Code does not list yet.
    let asks = json!({ "subtype": "background_tasks", "tool_use_id": "toolu_1" });
    assert_eq!(asked(&root), [asks.clone(), asks]);
    w.stop();
}
