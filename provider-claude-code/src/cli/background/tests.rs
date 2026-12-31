use std::sync::Arc;

use serde_json::{Value, json};

use super::*;
use crate::cli::sess::Sess;
use crate::cli::surface::{BackgroundListRequest, BackgroundReadRequest, BackgroundStopRequest};
use crate::cli::worker::Worker;
use crate::cli::worker::tests_support::{calls, record_calls, worker};

/// Claude Code 2.1.346's transcript of a probe session (Haiku), trimmed to
/// the lines about background tasks, paths renamed: a background Bash
/// (`ticker`, exit 0), a Monitor (`events`, 4 events and a stderr line), a
/// Bash stopped with TaskStop (`sleeper`), a command the person moved to the
/// background (`waiter`), a Bash whose group got SIGTERM from outside
/// (`longsleep`, exit 144) and a Monitor ended the same way (`heartbeat`).
const TRANSCRIPT: &str = include_str!("../../../tests/fixtures/background/claude-2.1.346.jsonl");
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/background");
const TASKS: &str = "/tmp/claude-1000/-home-me-app/11111111-2222-3333-4444-555555555555/tasks";

fn entries() -> Vec<Value> {
    TRANSCRIPT
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn replay(t: &mut Tracker, root: &str, transcript: &str, upto: usize) -> Vec<Change> {
    let mut changes = Vec::new();
    for entry in entries().into_iter().take(upto) {
        let at = entry["timestamp"].as_str().and_then(timestamp_ms).unwrap();
        let ctx = Ctx {
            root,
            transcript,
            at,
            now: at,
            base: 1_000,
            claude_session: None,
        };
        for seen in parse_entry(&entry) {
            changes.extend(t.apply(seen, &ctx));
        }
    }
    changes
}

#[test]
fn the_probe_s_transcript_makes_its_items() {
    let mut t = Tracker::default();
    let changes = replay(&mut t, "s1", "s1", usize::MAX);
    let ids: Vec<(&str, &str, u32, &str)> = t
        .items
        .iter()
        .map(|i| (i.id.as_str(), i.kind.as_str(), i.n, i.state.as_str()))
        .collect();
    assert_eq!(
        ids,
        [
            ("bxkblepyy", "shell", 1, "exited"),
            ("bqyv311lg", "monitor", 1, "exited"),
            ("bwijvox72", "shell", 2, "stopped"),
            ("bh7t7ms5q", "shell", 3, "exited"),
            ("blgzxeeqx", "shell", 4, "exited"),
            ("b4a23pe3f", "monitor", 2, "exited"),
        ]
    );
    let item = |id: &str| t.item(id).unwrap().json();

    let ticker = item("bxkblepyy");
    assert_eq!(ticker["description"], "ticker");
    assert_eq!(
        ticker["command"],
        "for i in 1 2 3 4 5 6; do echo tick $i; sleep 3; done; echo bye >&2"
    );
    assert_eq!(ticker["exit_code"], 0);
    assert_eq!(ticker["tool_call_id"], "toolu_01Wj7Nht5svBq8Hx69ZiwBjn");
    assert_eq!(ticker["transcript_session_id"], "s1");
    assert!(ticker.get("subagent_session_id").is_none());
    assert_eq!(ticker["started_at_ms"], 1797166414342u64);
    assert_eq!(
        t.item("bxkblepyy").unwrap().output.as_deref(),
        Some(Path::new(&format!("{TASKS}/bxkblepyy.output")))
    );

    // A monitor: its deadline from timeoutMs, its file from the end's
    // notification; "stream ended" names no exit code (the file does).
    let events = item("bqyv311lg");
    assert_eq!(events["description"], "events");
    assert_eq!(
        events["deadline_ms"].as_u64().unwrap() - events["started_at_ms"].as_u64().unwrap(),
        300_000
    );
    assert_eq!(events["exit_code"], Value::Null);
    assert_eq!(events["event_count"], 0);
    assert!(events.get("output_gen").is_none());
    assert_eq!(
        t.item("bqyv311lg").unwrap().output.as_deref(),
        Some(Path::new(&format!("{TASKS}/bqyv311lg.output")))
    );

    // TaskStop, the agent's.
    let sleeper = item("bwijvox72");
    assert_eq!(sleeper["stopped_by"], "agent");
    assert!(sleeper.get("exit_code").is_none());
    // Moved to the background by the person: a shell like any other.
    assert_eq!(item("bh7t7ms5q")["description"], "waiter");
    assert_eq!(item("bh7t7ms5q")["exit_code"], 0);
    // Failed: the summary's code.
    assert_eq!(item("blgzxeeqx")["exit_code"], 144);
    assert_eq!(item("b4a23pe3f")["exit_code"], 144);

    // Each item was added once, then ended once (the queue-operation and
    // the prompt carry the same notification).
    let added = changes.iter().filter(|(_, c)| *c == "added").count();
    let ended = changes.iter().filter(|(_, c)| *c == "state").count();
    assert_eq!((added, ended), (6, 6));
    // No call is left waiting for its result.
    assert!(t.calls.is_empty());
}

#[test]
fn a_running_item_is_listed_until_a_minute_after_its_end() {
    let mut t = Tracker::default();
    // Up to the ticker's start only.
    replay(&mut t, "s1", "s1", 2);
    let started = t.items[0].started_at_ms;
    assert_eq!(t.listed(false, None, started + 10)[0]["state"], "running");
    replay(&mut t, "s1", "s1", 4);
    let ended = t.items[0].ended_at_ms.unwrap();
    assert_eq!(t.listed(false, None, ended + 59_000).len(), 1);
    assert!(t.listed(false, None, ended + 61_000).is_empty());
    assert_eq!(t.listed(true, None, ended + 61_000).len(), 1);
    // Another transcript's only.
    assert!(t.listed(true, Some("child"), ended).is_empty());
}

#[test]
fn notifications_are_read() {
    let text = "<task-notification>\n<task-id>bqyv311lg</task-id>\n<summary>Monitor event: \"events\"</summary>\n<event>ev 1</event>\n</task-notification>";
    let n = &notifications(text)[0];
    assert_eq!(n.task_id, "bqyv311lg");
    assert_eq!(n.event.as_deref(), Some("ev 1"));
    assert!(n.status.is_none());
    // A task id that could name another file is no notification.
    assert!(
        notifications(
            "<task-notification><task-id>../x</task-id><status>completed</status></task-notification>"
        )
        .is_empty()
    );
    assert_eq!(
        summary_exit_code("Background command \"ticker\" completed (exit code 0)"),
        Some(0)
    );
    assert_eq!(
        summary_exit_code("Background command \"x\" failed with exit code 144"),
        Some(144)
    );
    assert_eq!(
        summary_exit_code("Monitor \"heartbeat\" script failed (exit 144)"),
        Some(144)
    );
    assert_eq!(summary_exit_code("Monitor \"events\" stream ended"), None);
}

#[test]
fn only_a_task_s_own_output_path_is_taken() {
    let good = "/tmp/claude-1000/-home-me-app/u/tasks/b1.output";
    assert!(output_path(good, "b1").is_some());
    assert!(output_path("tmp/claude/tasks/b1.output", "b1").is_none());
    assert!(output_path("/tmp/claude/tasks/../tasks/b1.output", "b1").is_none());
    assert!(output_path("/tmp/claude/tasks/b2.output", "b1").is_none());
    assert!(output_path("/tmp/claude/other/b1.output", "b1").is_none());
    assert!(output_path("/etc/passwd", "b1").is_none());
    assert!(output_path("/tmp/claude/tasks/x.y.output", "x.y").is_none());
}

#[test]
fn timestamps_read_as_milliseconds() {
    assert_eq!(timestamp_ms("1970-01-01T00:00:00.000Z"), Some(0));
    assert_eq!(
        timestamp_ms("2026-12-13T12:53:34.342Z"),
        Some(1797166414342)
    );
    assert_eq!(timestamp_ms("2000-02-29T23:59:59Z"), Some(951868799000));
    assert_eq!(timestamp_ms("2026-12-13 12:53:34"), None);
}

#[test]
fn file_endings_are_read() {
    assert_eq!(
        ending(b"[exited with code 0]"),
        Some(Ending::Exited(Some(0)))
    );
    assert_eq!(
        ending(b"[exited with code 144]"),
        Some(Ending::Exited(Some(144)))
    );
    assert_eq!(
        ending(b"[exited with code unknown]"),
        Some(Ending::Exited(None))
    );
    assert_eq!(ending(b"[killed]"), Some(Ending::Killed));
    assert_eq!(ending(b"killed"), None);
}

/// A tracker with one running item of `kind`, its file at `path`.
fn running(kind: Kind, id: &str, path: Option<&Path>) -> Tracker {
    let mut t = Tracker::default();
    let mut item = Item::new(id, kind, 1, "toolu_1", "s1", "s1");
    item.started_at_ms = 1;
    item.rev = 1_000;
    item.output = path.map(Path::to_path_buf);
    item.command = Some("cmd".into());
    t.items.push(item);
    t
}

/// One read of every item's file, as a tick does; the state changes.
fn tick(t: &mut Tracker, now: u64) -> Vec<Change> {
    let jobs: Vec<Job> = t
        .items
        .iter()
        .filter_map(|i| i.job(now, &t.dirs, "/home/me/app", None))
        .collect();
    let mut changes = Vec::new();
    for done in jobs.into_iter().map(work) {
        let id = done.id.clone();
        if t.item_mut(&id).unwrap().apply(done, now, 1_000) {
            changes.push((id, "state"));
        }
    }
    for item in &mut t.items {
        if item.check(now, 1_000) {
            changes.push((item.id.clone(), "state"));
        }
    }
    changes
}

fn append(path: &Path, text: &str) {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    f.write_all(text.as_bytes()).unwrap();
}

#[test]
fn a_shell_s_output_is_followed_to_its_ending() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks").join("bk1.output");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut t = running(Kind::Shell, "bk1", Some(&path));
    append(&path, "tick 1\ntick 2\n\x1b[32mpart");
    assert!(tick(&mut t, 1_000).is_empty());
    let item = &t.items[0];
    assert_eq!(item.bytes(), 23);
    assert_eq!(item.last_line.as_deref(), Some("part"));
    let notices = notices_for(&mut t, "s1", Vec::new(), 1_000);
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0]["change"], "output");
    assert_eq!(notices[0]["session_id"], "s1");
    assert_eq!(notices[0]["bytes"], 23);
    // At most 4 a second.
    append(&path, "ial\n");
    tick(&mut t, 1_100);
    assert!(notices_for(&mut t, "s1", Vec::new(), 1_100).is_empty());
    assert_eq!(notices_for(&mut t, "s1", Vec::new(), 1_300).len(), 1);
    assert_eq!(t.items[0].last_line.as_deref(), Some("partial"));
    // A blank line is held: it may be the ending's.
    append(&path, "\n");
    tick(&mut t, 1_400);
    assert_eq!(t.items[0].bytes(), 27);
    append(&path, "[exited with code 3]\n");
    assert_eq!(tick(&mut t, 1_500), [("bk1".to_string(), "state")]);
    let json = t.items[0].json();
    assert_eq!(json["state"], "exited");
    assert_eq!(json["exit_code"], 3);
    assert_eq!(json["bytes"], 27);
    assert_eq!(json["ended_at_ms"], 1_500);
}

// Prevents: a conversation that once ran a background shell counted busy
// for good (`shells` numbers every task ever started), so the idle restart
// that drops its removed permission rules never came (PR #2225 review).
#[test]
fn only_a_live_item_keeps_a_conversation_busy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bk9.output");
    let mut t = running(Kind::Shell, "bk9", Some(&path));
    t.shells = 1;
    assert!(t.busy());
    append(&path, "done\n");
    tick(&mut t, 1_000);
    assert!(t.busy());
    append(&path, "\n");
    tick(&mut t, 1_400);
    append(&path, "[exited with code 0]\n");
    tick(&mut t, 1_500);
    assert!(!t.items[0].state.is_live());
    assert!(!t.busy(), "the shell ended");
    // A tracker read back after a restart keeps its numbers, not a task.
    let mut stored = t.stored();
    stored.restore(2_000);
    assert_eq!(stored.shells, 1);
    assert!(!stored.busy());
}

#[test]
fn a_command_s_own_killed_line_is_output() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bk2.output");
    let mut t = running(Kind::Shell, "bk2", Some(&path));
    append(&path, "\n[killed]\nmore\n");
    assert!(tick(&mut t, 10).is_empty());
    assert_eq!(t.items[0].state, State::Running);
    assert_eq!(t.items[0].last_line.as_deref(), Some("more"));
    assert_eq!(t.items[0].bytes(), 15);
}

#[test]
fn an_exit_without_its_code_learns_it_from_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bk3.output");
    let mut t = running(Kind::Shell, "bk3", Some(&path));
    let ctx = Ctx {
        root: "s1",
        transcript: "s1",
        at: 5,
        now: 5,
        base: 1_000,
        claude_session: None,
    };
    let n = Notification {
        task_id: "bk3".into(),
        status: Some("completed".into()),
        summary: Some("Background command \"x\" completed".into()),
        ..Default::default()
    };
    assert_eq!(t.apply(Seen::Notification(n), &ctx).len(), 1);
    assert_eq!(t.items[0].json()["exit_code"], Value::Null);
    let rev = t.items[0].rev;
    append(&path, "done\n\n[exited with code 0]\n");
    assert_eq!(tick(&mut t, 10).len(), 1);
    assert_eq!(t.items[0].json()["exit_code"], 0);
    assert!(t.items[0].rev > rev);
}

#[test]
fn a_monitor_s_lines_are_its_events() {
    let mut t = running(
        Kind::Monitor,
        "bqyv311lg",
        Some(Path::new(&format!("{FIXTURES}/bqyv311lg.output"))),
    );
    assert_eq!(tick(&mut t, 10).len(), 1);
    let item = &t.items[0];
    let lines: Vec<(u64, &str, bool)> = item
        .rt
        .events
        .iter()
        .map(|e| (e.seq, e.line.as_str(), e.stderr))
        .collect();
    assert_eq!(
        lines,
        [
            (1, "ev 1", false),
            (2, "ev 2", false),
            (3, "ev 3", false),
            (4, "ev 4", false),
            (5, "oops", true)
        ]
    );
    let json = item.json();
    assert_eq!(json["state"], "exited");
    assert_eq!(json["exit_code"], 0);
    assert_eq!(json["event_count"], 5);
    assert_eq!(json["last_line"], "oops");
    let notice = notices_for(&mut t, "s1", vec![("bqyv311lg".into(), "state")], 20).remove(0);
    assert_eq!(notice["change"], "state");
    assert_eq!(notice["next"], 5);
    assert_eq!(notice["events"].as_array().unwrap().len(), 5);
    assert_eq!(
        notice["events"][4],
        json!({"seq": 5, "at_ms": 10, "line": "oops", "stderr": true})
    );
}

#[test]
fn a_monitor_whose_file_is_not_found_takes_the_notifications_events() {
    let mut t = running(Kind::Monitor, "bnofile1", None);
    t.items[0].rt.grew_ms = 10;
    tick(&mut t, 10);
    assert!(!t.items[0].events_from_notices);
    tick(&mut t, 2_500);
    assert!(t.items[0].events_from_notices);
    let ctx = Ctx {
        root: "s1",
        transcript: "s1",
        at: 3_000,
        now: 3_000,
        base: 1_000,
        claude_session: None,
    };
    for line in ["ev 1", "ev 2"] {
        let n = Notification {
            task_id: "bnofile1".into(),
            event: Some(line.into()),
            ..Default::default()
        };
        t.apply(Seen::Notification(n), &ctx);
    }
    assert_eq!(t.items[0].event_count, 2);
    assert_eq!(t.items[0].last_line.as_deref(), Some("ev 2"));
}

#[test]
fn a_monitor_past_its_deadline_with_no_ending_is_lost() {
    let mut t = running(Kind::Monitor, "bm1", None);
    t.items[0].events_from_notices = true;
    t.items[0].deadline_ms = Some(1_000);
    assert!(tick(&mut t, 20_000).is_empty());
    assert_eq!(tick(&mut t, 31_001).len(), 1);
    assert_eq!(t.items[0].state, State::Lost);
}

#[test]
fn a_shell_nobody_writes_any_more_is_lost() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bk4.output");
    append(&path, "started\n");
    let mut t = running(Kind::Shell, "bk4", Some(&path));
    tick(&mut t, 10);
    // Quiet for 30 s, no writer: once, then again 5 s later.
    assert!(tick(&mut t, 30_100).is_empty());
    assert!(t.items[0].rt.orphan_since.is_some());
    assert!(tick(&mut t, 32_000).is_empty());
    assert_eq!(tick(&mut t, 35_200).len(), 1);
    assert_eq!(t.items[0].state, State::Lost);
}

#[test]
fn a_shell_whose_file_goes_away_is_lost() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bk5.output");
    let mut t = running(Kind::Shell, "bk5", Some(&path));
    assert!(tick(&mut t, 10).is_empty());
    assert!(tick(&mut t, 20_000).is_empty());
    assert_eq!(tick(&mut t, 30_100).len(), 1);
    assert_eq!(t.items[0].state, State::Lost);
}

#[test]
fn a_replaced_file_starts_a_new_output_generation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bk6.output");
    append(&path, "first run with a long line\n");
    let mut t = running(Kind::Shell, "bk6", Some(&path));
    tick(&mut t, 10);
    std::fs::remove_file(&path).unwrap();
    append(&path, "again\n");
    tick(&mut t, 20);
    let item = &t.items[0];
    assert_eq!(item.output_gen, 1);
    assert_eq!(item.bytes(), 6);
    assert_eq!(item.last_line.as_deref(), Some("again"));
}

#[test]
fn escapes_and_returns_leave_the_last_line() {
    assert_eq!(
        strip_escapes("\x1b[1;32mok\x1b[0m \x1b]0;title\x07done"),
        "ok done"
    );
    assert_eq!(after_returns("10%\r50%\r100%"), "100%");
    assert_eq!(clip("ééé", 4), "…");
    assert_eq!(clip("ééé", 5), "é…");
    assert_eq!(single_line("a\tb\n", 10), "a b");
}

// ---------------------------------------------------------------------------
// The worker's functions

fn with_conversation(w: &Worker, id: &str, tracker: Tracker) {
    let mut s = Sess::new(id, "/home/me/app");
    s.claude_session_id = Some("11111111-2222-3333-4444-555555555555".into());
    s.background = tracker;
    w.world().sessions.insert(id.into(), s);
}

fn notices(w: &Worker) -> Vec<Value> {
    calls(w)
        .into_iter()
        .filter(|(f, _)| f == crate::cli::surface::BACKGROUND_ON_CHANGED_ID)
        .map(|(_, p)| p)
        .collect()
}

#[tokio::test]
async fn transcript_lines_add_items_and_tell_observers() {
    let dir = tempfile::tempdir().unwrap();
    let w = worker(dir.path());
    record_calls(&w);
    with_conversation(&w, "s1", Tracker::default());
    for entry in entries().into_iter().take(4) {
        w.bg_entry("s1", &entry);
    }
    let sent = notices(&w);
    let changes: Vec<(&str, &str, &str)> = sent
        .iter()
        .map(|n| {
            (
                n["change"].as_str().unwrap(),
                n["state"].as_str().unwrap(),
                n["session_id"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        changes,
        [("added", "running", "s1"), ("state", "exited", "s1")]
    );
    assert!(sent[1]["rev"].as_u64() > sent[0]["rev"].as_u64());
    assert!(sent[0]["rev"].as_u64().unwrap() >= w.bg_base());
    assert!(sent[0]["now_ms"].as_u64().is_some());
    assert_eq!(sent[1]["exit_code"], 0);
}

#[tokio::test]
async fn a_sub_agent_s_items_belong_to_its_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let w = worker(dir.path());
    record_calls(&w);
    with_conversation(&w, "s1", Tracker::default());
    let mut child = Sess::new("child-1", "/home/me/app");
    child.parent = Some("s1".into());
    w.world().sessions.insert("child-1".into(), child);
    for entry in entries().into_iter().take(2) {
        w.bg_entry("child-1", &entry);
    }
    let sent = notices(&w);
    assert_eq!(sent[0]["session_id"], "s1");
    assert_eq!(sent[0]["transcript_session_id"], "child-1");
    assert_eq!(sent[0]["subagent_session_id"], "child-1");
    let list = |session: &str| {
        w.bg_list(BackgroundListRequest {
            session_id: session.into(),
            all: true,
        })["items"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(list("s1"), 1);
    assert_eq!(list("child-1"), 1);
    // A conversation the worker does not run has none.
    assert_eq!(list("elsewhere"), 0);
}

// Prevents: a background task that vanishes from its chat without a word, a line about it
// at every look, and a password from its command in the chat.
#[tokio::test]
async fn a_lost_task_is_said_once_in_its_chat() {
    let dir = tempfile::tempdir().unwrap();
    let w = worker(dir.path());
    let mut t = running(Kind::Monitor, "m1", None);
    t.items.extend(running(Kind::Monitor, "m2", None).items);
    for item in &mut t.items {
        item.deadline_ms = Some(1);
        item.command = Some("watch --token=secret".into());
        item.description = None;
    }
    t.items[0].description = Some("Wait for the build".into());
    with_conversation(&w, "s1", t);
    crate::cli::worker::tests_support::record_calls(&w);

    w.bg_tick("s1").await;
    w.bg_tick("s1").await;

    assert_eq!(
        crate::cli::worker::tests_support::notices(&w),
        [
            "Claude Code lost track of “Wait for the build” and a monitor in the background. \
          How they ended is not known."
        ]
    );
}

/// The notes Claude Code writes as it starts again, one for each task.
fn left_behind(w: &Arc<Worker>) {
    for (id, kind) in [("b1", "shell command"), ("m1", "monitor")] {
        let text = format!(
            "<task-notification>\n<task-id>{id}</task-id>\n<status>stopped</status>\n<summary>Background {kind} \"x\" didn't finish before the previous session ended</summary>\n</task-notification>"
        );
        let entry = json!({ "type": "user", "message": { "role": "user", "content": text } });
        w.bg_entry("s1", &entry);
    }
}

/// A conversation with a command and a monitor that run.
fn two_tasks(dir: &Path) -> Arc<Worker> {
    let w = worker(dir);
    let mut t = running(Kind::Shell, "b1", None);
    t.items.extend(running(Kind::Monitor, "m1", None).items);
    t.items[0].description = Some("Wait for the build".into());
    with_conversation(&w, "s1", t);
    crate::cli::worker::tests_support::record_calls(&w);
    w
}

const LEFT: &str = "Claude Code was started again. Ended with its last process: “Wait for the build” and a monitor.";

// Prevents: a task that ended with a crash of Claude Code gone without a word, because the
// person wrote before it counted as lost.
#[tokio::test]
async fn what_ended_with_the_last_process_is_said_once() {
    let dir = tempfile::tempdir().unwrap();
    let w = two_tasks(dir.path());

    left_behind(&w);
    assert_eq!(w.bg_due(), ["s1"]);
    w.bg_tick("s1").await;
    w.bg_tick("s1").await;

    assert_eq!(crate::cli::worker::tests_support::notices(&w), [LEFT]);
}

/// What `w` said of tasks in the chat.
fn said(w: &Worker) -> Vec<String> {
    crate::cli::worker::tests_support::notices(w)
}

// Prevents: a task said again that the notice of a restart named, and one never said
// because that restart broke off before its notice; either also over a restart of the
// worker.
#[tokio::test]
async fn a_planned_stop_speaks_for_what_it_ended_only_when_it_spoke() {
    for (named, restarts) in [(true, false), (true, true), (false, false), (false, true)] {
        let dir = tempfile::tempdir().unwrap();
        let w = two_tasks(dir.path());
        let restart = || {
            if restarts {
                w.with("s1", |s| {
                    let saved = serde_json::to_value(s.background.stored()).unwrap();
                    s.background = serde_json::from_value(saved).unwrap();
                    s.background.restore(now_ms());
                });
            }
        };
        w.with("s1", |s| s.background.stopping(now_ms()));
        restart();
        left_behind(&w);
        w.bg_tick("s1").await;
        assert!(said(&w).is_empty(), "the notice of the stop comes first");

        w.with("s1", |s| s.background.stop_named(named));
        restart();
        w.bg_tick("s1").await;

        let expected: &[&str] = if named { &[] } else { &[LEFT] };
        assert_eq!(said(&w), expected, "restarts: {restarts}");
    }
}

// Prevents: a task said for itself just before the notice of a second stop names it, because
// the first stop's time ran out.
#[test]
fn each_stop_waits_for_its_own_notice() {
    let mut t = running(Kind::Shell, "b1", None);
    t.stopping(1_000);
    t.stopping(200_000);
    assert_eq!(t.items[0].stop_until_ms, 200_000 + STOP_NOTICE_MS);
}

// Prevents: the notice of a stop, which names what ran then, silencing a task that ended
// with an earlier stop nobody spoke for.
#[tokio::test]
async fn a_stop_does_not_speak_for_an_earlier_one() {
    let dir = tempfile::tempdir().unwrap();
    let w = two_tasks(dir.path());
    w.with("s1", |s| s.background.stopping(now_ms()));
    left_behind(&w);
    w.with("s1", |s| {
        s.background
            .items
            .extend(running(Kind::Shell, "b2", None).items);
        s.background.stopping(now_ms());
        s.background.stop_named(true);
    });

    w.bg_tick("s1").await;

    assert_eq!(said(&w), [LEFT]);
}

// Prevents: a line lost, or in the chat twice, because the chat could not be written to
// when it was due.
#[tokio::test]
async fn a_line_goes_again_until_the_chat_has_it() {
    let dir = tempfile::tempdir().unwrap();
    let w = two_tasks(dir.path());
    crate::cli::worker::tests_support::reply(
        &w,
        "session::append",
        |_| json!({ "__error": "function_not_found" }),
    );
    left_behind(&w);
    w.bg_tick("s1").await;
    let kept = || w.with("s1", |s| s.due.clone()).unwrap();
    assert_eq!(kept().len(), 1);
    let line = kept().remove(0);
    assert_eq!(line.payload["custom"]["data"]["message"], LEFT);

    crate::cli::worker::tests_support::reply(&w, "session::append", |_| json!({}));
    record_calls(&w);
    w.bg_tick("s1").await;
    assert!(said(&w).is_empty(), "not a second line");
    assert!(w.send_due("s1", &line).await);

    assert_eq!(said(&w), [LEFT]);
    assert!(kept().is_empty());
}

fn read(id: &str, after: Option<u64>, limit: Option<u64>) -> BackgroundReadRequest {
    BackgroundReadRequest {
        session_id: "s1".into(),
        id: id.into(),
        after,
        limit,
    }
}

#[tokio::test]
async fn read_serves_a_shell_s_bytes_and_a_monitor_s_events() {
    let dir = tempfile::tempdir().unwrap();
    let w = worker(dir.path());
    let shell = format!("{FIXTURES}/bxkblepyy.output");
    let monitor = format!("{FIXTURES}/bqyv311lg.output");
    let mut t = running(Kind::Shell, "bxkblepyy", Some(Path::new(&shell)));
    t.items
        .extend(running(Kind::Monitor, "bqyv311lg", Some(Path::new(&monitor))).items);
    tick(&mut t, 10);
    with_conversation(&w, "s1", t);

    let all = w.bg_read(read("bxkblepyy", None, None)).await.unwrap();
    assert_eq!(
        all["text"],
        "tick 1\ntick 2\ntick 3\ntick 4\ntick 5\ntick 6\nbye\n"
    );
    assert_eq!((&all["from"], &all["next"]), (&json!(0), &json!(46)));
    assert_eq!(
        (&all["more"], &all["truncated"]),
        (&json!(false), &json!(false))
    );
    assert_eq!(all["state"], "exited");
    assert_eq!(all["exit_code"], 0);
    assert_eq!(all["output_gen"], 0);
    let part = w
        .bg_read(read("bxkblepyy", Some(7), Some(7)))
        .await
        .unwrap();
    assert_eq!(part["text"], "tick 2\n");
    assert_eq!(part["next"], 14);
    assert_eq!(part["more"], true);
    let last = w.bg_read(read("bxkblepyy", None, Some(4))).await.unwrap();
    assert_eq!(last["text"], "bye\n");
    assert_eq!(last["truncated"], true);

    let events = w.bg_read(read("bqyv311lg", Some(3), None)).await.unwrap();
    assert_eq!(events["events"].as_array().unwrap().len(), 2);
    assert_eq!(events["next"], 5);
    assert_eq!(events["more"], false);
    assert_eq!(events["truncated"], false);
    assert!(events.get("output_gen").is_none());
    let one = w.bg_read(read("bqyv311lg", None, Some(1))).await.unwrap();
    assert_eq!(one["events"][0]["line"], "ev 1");
    assert_eq!(one["next"], 1);
    assert_eq!(one["more"], true);

    assert!(w.bg_read(read("nope", None, None)).await.is_err());
}

#[tokio::test]
async fn stop_refuses_what_ended_or_is_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let w = worker(dir.path());
    let mut t = Tracker::default();
    replay(&mut t, "s1", "s1", 4);
    with_conversation(&w, "s1", t);
    let stop = |id: &str| BackgroundStopRequest {
        session_id: "s1".into(),
        id: id.into(),
    };
    let ended = w.bg_stop(stop("bxkblepyy")).await.unwrap_err();
    assert!(ended.contains("already ended (exited)"), "{ended}");
    assert!(w.bg_stop(stop("nope")).await.is_err());
}

/// Waits up to 15 s for `f`.
async fn until(mut f: impl FnMut() -> bool) -> bool {
    for _ in 0..150 {
        if f() {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    false
}

// Prevents: a dev server said to be waited for for good, because the command started it in
// a process group of its own after the first look.
#[test]
fn a_process_group_found_later_joins_the_first() {
    let mut item = Item::new("b1", Kind::Shell, 1, "toolu_1", "s1", "s1");
    item.output = Some("/nowhere/b1.output".into());
    let found = |group: &str| Done {
        id: "b1".into(),
        read: false,
        offset: 0,
        found: None,
        chunk: None,
        writer: None,
        groups: Some(vec![group.into()]),
    };
    let start = now_ms();
    item.apply(found("1-1"), start, 0);
    let asked = |item: &Item, after: u64| {
        let job = item.job(start + after, &[], "/w", None);
        job.is_some_and(|job| job.unnamed.is_some())
    };
    assert!(!asked(&item, WRITER_CHECK_EVERY_MS), "not all the time");
    assert!(asked(&item, MORE_GROUPS_EVERY_MS));

    item.apply(found("2-1"), start + MORE_GROUPS_EVERY_MS, 0);

    assert_eq!(item.json()["groups"], json!(["1-1", "2-1"]));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn stop_ends_a_real_shell_and_says_who_stopped_it() {
    use std::os::unix::process::CommandExt;
    let dir = tempfile::tempdir().unwrap();
    let tasks = dir.path().join("tasks");
    std::fs::create_dir_all(&tasks).unwrap();
    let path = tasks.join("bstop1.output");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .unwrap();
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.arg("-c")
        .arg("echo working; sleep 300; echo after")
        .stdin(std::process::Stdio::null())
        .stdout(file.try_clone().unwrap())
        .stderr(file);
    // SAFETY: only setsid between fork and exec, as Claude Code starts a
    // task in its own session.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn().unwrap();
    // This process keeps no handle on the file.
    drop(cmd);
    let pid = child.id() as i32;
    let reaper = std::thread::spawn(move || child.wait().ok());
    assert!(until(|| bgproc::has_writer(&path)).await);

    let w = worker(dir.path());
    record_calls(&w);
    with_conversation(&w, "s1", running(Kind::Shell, "bstop1", Some(&path)));
    // A server the command opened is told by its group.
    w.bg_tick("s1").await;
    let listed = w.bg_list(BackgroundListRequest {
        session_id: "s1".into(),
        all: false,
    });
    let key = iii_processes::group_key(pid as u32).unwrap();
    assert_eq!(listed["items"][0]["groups"], json!([key]));
    // From here on, only what the stop tells.
    record_calls(&w);
    let stop = || BackgroundStopRequest {
        session_id: "s1".into(),
        id: "bstop1".into(),
    };
    let answer = w.bg_stop(stop()).await.unwrap();
    assert_eq!(
        answer,
        json!({"id": "bstop1", "state": "stopping", "via": "signal"})
    );
    // A second stop while the first is on its way.
    assert_eq!(w.bg_stop(stop()).await.unwrap()["via"], "pending");
    let state = |w: &Arc<Worker>| w.with("s1", |s| s.background.items[0].state).unwrap();
    assert!(until(|| state(&w) == State::Stopped).await);
    assert!(reaper.join().unwrap().is_some());
    // SAFETY: signal 0 only checks.
    assert_ne!(unsafe { libc::kill(pid, 0) }, 0);
    let item = w.with("s1", |s| s.background.items[0].json()).unwrap();
    assert_eq!(item["stopped_by"], "user");
    assert!(item["stop_requested_at_ms"].as_u64().is_some());
    let states: Vec<String> = notices(&w)
        .iter()
        .map(|n| n["state"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(states, ["stopping", "stopped"]);
    // The ending Claude Code then writes in the file changes nothing.
    append(&path, "\n[exited with code 143]\n");
    let mut t = w.with("s1", |s| s.background.clone()).unwrap();
    tick(&mut t, now_ms());
    assert_eq!(t.items[0].json()["stopped_by"], "user");
}

#[tokio::test]
async fn a_stop_that_finds_nothing_runs_again_with_why() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks").join("bgone1.output");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    append(&path, "x\n");
    let w = worker(dir.path());
    record_calls(&w);
    with_conversation(&w, "s1", running(Kind::Shell, "bgone1", Some(&path)));
    let answer = w
        .bg_stop(BackgroundStopRequest {
            session_id: "s1".into(),
            id: "bgone1".into(),
        })
        .await
        .unwrap();
    assert_eq!(answer["via"], "signal");
    let item = || w.with("s1", |s| s.background.items[0].json()).unwrap();
    assert!(until(|| item()["state"] == "running").await);
    assert!(
        item()["stop_error"]
            .as_str()
            .unwrap()
            .contains("No process")
    );
    assert!(item().get("stop_requested_at_ms").is_none());
}

#[tokio::test]
async fn items_survive_a_restart_and_what_ended_meanwhile_is_caught_up() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = "/home/me/app";
    let uuid = "11111111-2222-3333-4444-555555555555";
    let projects = dir
        .path()
        .join("claude-config/projects")
        .join(crate::cli::worker::slug_for(cwd));
    std::fs::create_dir_all(&projects).unwrap();
    let transcript = projects.join(format!("{uuid}.jsonl"));
    let lines: Vec<&str> = TRANSCRIPT.lines().collect();
    // Up to the monitor's start and its first event.
    let before: String = lines[..8].iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(&transcript, &before).unwrap();

    let w = worker(dir.path());
    let mut s = Sess::new("s1", cwd);
    s.claude_session_id = Some(uuid.into());
    s.started = true;
    s.offset = before.len() as u64;
    w.world().sessions.insert("s1".into(), s);
    for line in &lines[..8] {
        w.bg_entry("s1", &serde_json::from_str(line).unwrap());
    }
    // The monitor's file, as far as it had come.
    let tasks = dir.path().join("tasks");
    std::fs::create_dir_all(&tasks).unwrap();
    let file = tasks.join("bqyv311lg.output");
    append(&file, "ev 1\nev 2\n");
    w.with("s1", |s| {
        s.background.item_mut("bqyv311lg").unwrap().output = Some(file.clone());
    });
    w.bg_tick("s1").await;
    let before_rev = w
        .with("s1", |s| {
            let item = s.background.item("bqyv311lg").unwrap();
            assert_eq!(item.event_count, 2);
            item.rev
        })
        .unwrap();
    w.save_state();
    w.flush_state().await;

    // While the worker is away: more events, and the monitor ends.
    append(&file, "ev 3\n[stderr] oops\n\n[exited with code 0]\n");
    let after: String = lines[8..16].iter().map(|l| format!("{l}\n")).collect();
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .unwrap();
    std::io::Write::write_all(&mut f, after.as_bytes()).unwrap();

    let again = worker(dir.path());
    record_calls(&again);
    let changed = again.load_state().await;
    assert_eq!(changed, [("s1".to_string(), "bqyv311lg".to_string())]);
    let item = again
        .with("s1", |s| s.background.item("bqyv311lg").unwrap().clone())
        .unwrap();
    assert_eq!(item.state, State::Exited);
    assert!(
        item.rev > before_rev,
        "a rev never goes back across a restart"
    );
    // The ticker, ended before, is still there.
    let listed = again.bg_list(BackgroundListRequest {
        session_id: "s1".into(),
        all: true,
    });
    assert_eq!(listed["items"].as_array().unwrap().len(), 2);
    // Its events come back with the same seqs, and none is news; the exit
    // code the file names is.
    again.bg_tick("s1").await;
    let events = again.bg_read(read("bqyv311lg", None, None)).await.unwrap();
    let seqs: Vec<(u64, String)> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["seq"].as_u64().unwrap(),
                e["line"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        seqs,
        [
            (1, "ev 1".to_string()),
            (2, "ev 2".to_string()),
            (3, "ev 3".to_string()),
            (4, "oops".to_string())
        ]
    );
    let told = notices(&again);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["change"], "state");
    assert_eq!(told[0]["exit_code"], 0);
    assert!(told[0].get("events").is_none());
    again.bg_announce(changed).await;
    let told = notices(&again);
    assert_eq!(told.len(), 2);
    assert_eq!(told[1]["state"], "exited");
}

#[test]
fn the_store_keeps_what_runs_and_the_newest_ended() {
    let mut t = Tracker::default();
    for i in 0..60u64 {
        let mut item = Item::new(&format!("b{i}"), Kind::Shell, i as u32 + 1, "c", "s1", "s1");
        item.started_at_ms = i;
        if i % 10 != 0 {
            item.state = State::Exited;
            item.ended_at_ms = Some(i);
        }
        t.items.push(item);
    }
    let stored = t.stored();
    let running = stored.items.iter().filter(|i| i.state.is_live()).count();
    assert_eq!(running, 6);
    assert_eq!(stored.items.len(), 6 + STORED_ENDED);
    // The oldest ended ones go first.
    assert!(stored.item("b1").is_none() && stored.item("b59").is_some());
}

#[test]
fn every_item_has_the_wire_s_fields_and_nothing_else() {
    let mut t = Tracker::default();
    replay(&mut t, "s1", "s1", usize::MAX);
    for item in &t.items {
        let v = item.json();
        for key in [
            "id",
            "kind",
            "n",
            "tool_call_id",
            "transcript_session_id",
            "state",
            "started_at_ms",
            "bytes",
            "rev",
        ] {
            assert!(v.get(key).is_some(), "{key} missing in {v}");
        }
        match item.kind {
            Kind::Shell => {
                assert!(v.get("output_gen").is_some() && v.get("event_count").is_none())
            }
            Kind::Monitor => {
                assert!(v.get("event_count").is_some() && v.get("output_gen").is_none())
            }
        }
        for key in [
            "output",
            "complete",
            "events_from_notices",
            "stop_by_user",
            "file_done",
        ] {
            assert!(v.get(key).is_none(), "{key} leaked");
        }
    }
}

#[test]
fn a_queued_command_attachment_carries_notifications_too() {
    let entry = json!({
        "type": "attachment",
        "attachment": {
            "type": "queued_command",
            "prompt": "<task-notification>\n<task-id>bxkblepyy</task-id>\n<status>failed</status>\n<summary>Background command \"t\" failed with exit code 2</summary>\n</task-notification>"
        }
    });
    let seen = parse_entry(&entry);
    let Seen::Notification(n) = &seen[0] else {
        panic!("{seen:?}")
    };
    assert_eq!(n.status.as_deref(), Some("failed"));
    assert_eq!(n.summary.as_deref().and_then(summary_exit_code), Some(2));
}

#[test]
fn a_stop_cut_short_by_a_restart_runs_again_with_why() {
    let mut t = running(Kind::Shell, "bk7", None);
    t.items[0].begin_stop(1_000, 1_000);
    let mut saved = t.stored();
    saved.restore(2_000);
    assert!(!saved.items[0].check(10_000, 1_000));
    assert!(saved.items[0].check(16_000, 1_000));
    let json = saved.items[0].json();
    assert_eq!(json["state"], "running");
    assert!(
        json["stop_error"]
            .as_str()
            .unwrap()
            .contains("did not finish")
    );
}

#[test]
fn a_monitor_whose_file_went_away_keeps_its_count_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bm2.output");
    append(&path, "a\nb\nc\n");
    let mut t = running(Kind::Monitor, "bm2", Some(&path));
    tick(&mut t, 1_000);
    assert_eq!(t.items[0].event_count, 3);
    let mut saved = t.stored();
    std::fs::remove_file(&path).unwrap();
    saved.restore(2_000);
    tick(&mut saved, 2_500);
    let item = &saved.items[0];
    assert_eq!((item.event_count, item.complete), (3, 6));
    assert!(item.rt.events.is_empty());
}

#[test]
fn a_quiet_monitor_whose_process_is_gone_is_lost() {
    let mut t = running(Kind::Monitor, "bm3", None);
    let item = &mut t.items[0];
    item.events_from_notices = true;
    item.command = Some(format!("echo {}", uuid::Uuid::new_v4()));
    item.claude_session = Some(uuid::Uuid::new_v4().to_string());
    assert!(tick(&mut t, 20_000).is_empty());
    assert!(t.items[0].rt.orphan_since.is_none());
    assert!(tick(&mut t, 30_100).is_empty());
    assert!(t.items[0].rt.orphan_since.is_some());
    assert_eq!(tick(&mut t, 35_200).len(), 1);
    assert_eq!(t.items[0].state, State::Lost);
}

#[test]
fn every_probe_file_is_read_to_its_ending() {
    // (task, kind, state, exit code, stopped by, events or bytes)
    let cases = [
        ("bxkblepyy", Kind::Shell, State::Exited, Some(0), None, 46),
        ("bh7t7ms5q", Kind::Shell, State::Exited, Some(0), None, 141),
        ("blgzxeeqx", Kind::Shell, State::Exited, Some(144), None, 6),
        // TaskStop's `[killed]`, with no stop of the worker's under way.
        ("bwijvox72", Kind::Shell, State::Stopped, None, None, 0),
        ("bqyv311lg", Kind::Monitor, State::Exited, Some(0), None, 5),
        (
            "b4a23pe3f",
            Kind::Monitor,
            State::Exited,
            Some(144),
            None,
            28,
        ),
    ];
    for (id, kind, state, code, by, size) in cases {
        let path = format!("{FIXTURES}/{id}.output");
        let mut t = running(kind, id, Some(Path::new(&path)));
        assert_eq!(tick(&mut t, 1_000).len(), 1, "{id}");
        let item = &t.items[0];
        assert_eq!(item.state, state, "{id}");
        assert_eq!(item.exit_code, code, "{id}");
        assert_eq!(item.stopped_by.as_deref(), by, "{id}");
        let got = match kind {
            Kind::Shell => item.bytes(),
            Kind::Monitor => item.event_count,
        };
        assert_eq!(got, size, "{id}");
    }
}

// ---------------------------------------------------------------------------
// A stop from the Chat, as the model and the Chat hear of it

/// The prompt Claude Code hands the model (and its UserPromptSubmit hook)
/// when `longsleep` ends: the probe's notification, "failed with exit code
/// 144" after its group got SIGTERM.
fn longsleep_notification() -> String {
    let entry = &entries()[27];
    assert_eq!(entry["type"], "user");
    let text = entry["message"]["content"].as_str().unwrap().to_string();
    assert!(text.contains("<status>failed</status>"), "{text}");
    assert!(text.contains("exit code 144"), "{text}");
    text
}

/// Claude Code 2.1.346's UserPromptSubmit hook input for `prompt`, as the
/// probe logged it (paths renamed).
fn prompt_hook(prompt: &str) -> Value {
    json!({
        "session_id": "11111111-2222-3333-4444-555555555555",
        "transcript_path": "/home/me/.claude/projects/-home-me-app/11111111-2222-3333-4444-555555555555.jsonl",
        "cwd": "/home/me/app",
        "prompt_id": "4fe0bbbd-bf43-411d-ba5e-8df2117e4b26",
        "permission_mode": "auto",
        "hook_event_name": "UserPromptSubmit",
        "prompt": prompt,
    })
}

/// A worker that saw the probe up to `longsleep` running.
fn with_longsleep_running(dir: &Path) -> Arc<Worker> {
    let w = worker(dir);
    record_calls(&w);
    with_conversation(&w, "s1", Tracker::default());
    for entry in entries().into_iter().take(26) {
        w.bg_entry("s1", &entry);
    }
    assert_eq!(
        w.with("s1", |s| s.background.item("blgzxeeqx").map(|i| i.state)),
        Some(Some(State::Running))
    );
    w
}

async fn hook(w: &Arc<Worker>, event: Value) -> Option<Value> {
    w.on_hook(event, crate::cli::hooks::Abort::default()).await
}

// Prevents: a task the person stopped from the Chat reaching the model as
// "Background command … failed with exit code 144" alone, so the model said
// it failed and offered to start it again.
#[tokio::test]
async fn the_model_hears_that_the_person_stopped_the_task() {
    let dir = tempfile::tempdir().unwrap();
    let w = with_longsleep_running(dir.path());
    let notification = longsleep_notification();
    // The stop is under way when Claude Code reports the exit.
    w.with("s1", |s| {
        s.background
            .item_mut("blgzxeeqx")
            .unwrap()
            .begin_stop(now_ms(), 1)
    });
    let answer = hook(&w, prompt_hook(&notification)).await.unwrap();
    assert_eq!(
        answer["hookSpecificOutput"]["hookEventName"],
        "UserPromptSubmit"
    );
    let note = answer["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .to_string();
    for words in [
        "The person stopped the background command \"longsleep\" (task blgzxeeqx)",
        "from the Chat",
        "It did not fail",
        "Do not start it again unless the person asks",
    ] {
        assert!(note.contains(words), "{note}");
    }
    // Once the notification is in the transcript, the item is the person's
    // stop, and a prompt that carries it again gets the same note.
    w.bg_entry("s1", &entries()[26]);
    w.bg_entry("s1", &entries()[27]);
    let item = w
        .with("s1", |s| s.background.item("blgzxeeqx").unwrap().json())
        .unwrap();
    assert_eq!(item["state"], "stopped");
    assert_eq!(item["stopped_by"], "user");
    let again = hook(&w, prompt_hook(&notification)).await.unwrap();
    assert_eq!(again["hookSpecificOutput"]["additionalContext"], note);
    // The Chat's line says the same.
    assert_eq!(
        w.bg_chat_summary("s1", &notification).as_deref(),
        Some("Background command \"longsleep\" was stopped from the Chat.")
    );
}

#[tokio::test]
async fn other_prompts_and_endings_get_no_note() {
    let dir = tempfile::tempdir().unwrap();
    let w = with_longsleep_running(dir.path());
    let notification = longsleep_notification();
    // A task that ended without the Chat's stop: Claude Code's words stand.
    assert_eq!(hook(&w, prompt_hook(&notification)).await, None);
    assert_eq!(w.bg_chat_summary("s1", &notification), None);
    // A prompt with no notification, and a conversation the worker does not run.
    assert_eq!(hook(&w, prompt_hook("say hi")).await, None);
    w.with("s1", |s| {
        s.background
            .item_mut("blgzxeeqx")
            .unwrap()
            .begin_stop(now_ms(), 1)
    });
    let mut elsewhere = prompt_hook(&notification);
    elsewhere["session_id"] = json!("99999999-2222-3333-4444-555555555555");
    assert_eq!(hook(&w, elsewhere).await, None);
    // A stop that found nothing to stop: the task runs on, as Claude Code
    // will report it.
    w.with("s1", |s| {
        s.background
            .item_mut("blgzxeeqx")
            .unwrap()
            .resume("No process of this task was found to stop.", 1)
    });
    assert_eq!(hook(&w, prompt_hook(&notification)).await, None);
}

// Prevents: the note repeated with each of a stopped monitor's queued
// events, as Claude Code runs the hook for every queued notification (seen
// live: four copies for one monitor).
#[tokio::test]
async fn a_stopped_monitor_s_events_get_no_note_its_ending_does() {
    let dir = tempfile::tempdir().unwrap();
    let w = worker(dir.path());
    record_calls(&w);
    with_conversation(&w, "s1", Tracker::default());
    for entry in entries().into_iter().take(30) {
        w.bg_entry("s1", &entry);
    }
    w.with("s1", |s| {
        s.background
            .item_mut("b4a23pe3f")
            .unwrap()
            .begin_stop(now_ms(), 1)
    });
    let text = |i: usize| {
        entries()[i]["message"]["content"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let event = text(31);
    assert!(event.contains("<event>hb</event>"), "{event}");
    assert_eq!(hook(&w, prompt_hook(&event)).await, None);
    assert_eq!(w.bg_chat_summary("s1", &event), None);
    let ending = text(35);
    assert!(ending.contains("script failed (exit 144)"), "{ending}");
    // Both in one prompt, as Claude Code may coalesce them: one note.
    let answer = hook(&w, prompt_hook(&format!("{event}\n{ending}")))
        .await
        .unwrap();
    let note = answer["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(
        note.starts_with(
            "The person stopped the background monitor \"heartbeat\" (task b4a23pe3f)"
        ),
        "{note}"
    );
    assert_eq!(note.matches("The person stopped").count(), 1, "{note}");
    assert_eq!(
        w.bg_chat_summary("s1", &ending).as_deref(),
        Some("Monitor \"heartbeat\" was stopped from the Chat.")
    );
}

// Prevents: the Chat's own line for that turn reading "failed with exit
// code 144" while the person had stopped the task.
#[tokio::test]
async fn the_chat_says_the_person_stopped_it() {
    let dir = tempfile::tempdir().unwrap();
    let w = with_longsleep_running(dir.path());
    w.with("s1", |s| {
        s.background
            .item_mut("blgzxeeqx")
            .unwrap()
            .begin_stop(now_ms(), 1)
    });
    w.on_user("s1", &entries()[27]).await;
    let woke: Vec<String> = calls(&w)
        .into_iter()
        .filter(|(f, _)| f == "harness::send")
        .filter_map(|(_, p)| {
            p["message"]["content"][0]["text"]
                .as_str()
                .map(str::to_string)
        })
        .collect();
    assert_eq!(
        woke,
        ["Background command \"longsleep\" was stopped from the Chat."]
    );
}

// Prevents: a command whose description reads like Claude Code's resume
// note ("Check whether the previous session ended cleanly") taken for one,
// its end then opening no turn: only the note's own words, after the
// quoted description, count.
#[test]
fn only_the_resume_notes_own_words_say_a_restart_left_a_task() {
    let note = |status: &str, summary: &str| {
        format!(
            "<task-notification>\n<task-id>bk2y7q1zd</task-id>\n<status>{status}</status>\n<summary>{summary}</summary>\n</task-notification>"
        )
    };
    for summary in [
        "Background shell command \"Wait for the review\" didn't finish before the previous session ended",
        "Background agent \"Look around\" was restarted after the previous session ended. It is running in the background again.",
        "Background shell command didn't finish before the previous session ended",
    ] {
        assert!(left_by_a_restart(&note("stopped", summary)), "{summary}");
    }
    for summary in [
        "Background command \"Check whether the previous session ended cleanly\" completed (exit code 0)",
        "Background command \"Say the previous session ended\" failed with exit code 1",
        "the previous session ended",
        "Background command \"Tell me\" completed: the previous session ended",
    ] {
        assert!(!left_by_a_restart(&note("completed", summary)), "{summary}");
    }
}
