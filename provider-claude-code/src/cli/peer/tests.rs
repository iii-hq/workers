use super::*;
use crate::cli::held::tests::dialog;
use crate::cli::owner::tests::fake_worker_with;
use crate::cli::sess::{Sess, Turn};
use crate::cli::worker::tests_support::{calls, reply};
use serde_json::json;

const LINES: &str = include_str!("../../../tests/fixtures/held/claude-2.1.357-peer.jsonl");
const LONG_BODY: &str = include_str!("../../../tests/fixtures/held/long.body");
const LONG: &str = include_str!("../../../tests/fixtures/held/claude-2.1.357-long.txt");
const ROSTER: &str = include_str!("../../../tests/fixtures/held/claude-2.1.357-roster.json");
const SESSIONS: &str = include_str!("../../../tests/fixtures/held/claude-2.1.357-sessions.jsonl");
const ID: &str = "52cd752c-28a9-4046-a023-4a883b0a6720";

/// The captured line of `kind`: held, released, user, attachment, or a
/// sub-agent's report.
fn line(kind: &str) -> Value {
    let at = ["held", "released", "user", "attachment", "report"];
    let at = at.iter().position(|k| *k == kind).unwrap();
    serde_json::from_str(LINES.lines().nth(at).unwrap()).unwrap()
}

/// `folder/sessions/<pid>.json` for the live process `pid`, with `change`.
fn session_file(folder: &Path, pid: u32, change: Value) -> PathBuf {
    let mut said = json!({
        "pid": pid, "sessionId": ID, "cwd": "/w/acme-api", "procStart": started(pid),
        "messagingSocketPath": format!("/run/{pid}.sock"), "name": "Release checklist",
    });
    for (key, value) in change.as_object().into_iter().flatten() {
        said[key] = value.clone();
    }
    std::fs::create_dir_all(folder.join("sessions")).unwrap();
    let file = folder.join("sessions").join(format!("{pid}.json"));
    std::fs::write(&file, said.to_string()).unwrap();
    file
}

// Prevents: another session's file, a stale one of a process number used
// again, or a planted one, naming the sender of a message.
#[test]
fn a_session_file_counts_only_for_its_own_process() {
    let root = tempfile::tempdir().unwrap();
    let (main, studio) = (root.path().join("main"), root.path().join("studio"));
    let folders = [main.clone(), studio.clone()];
    let pid = std::process::id();
    let from = format!("uds:/run/{pid}.sock");
    let at = Address {
        from: Some(&from),
        pid: Some(pid),
        started: None,
    };
    assert_eq!(session_at(&folders, at), None);
    // In another account's folder.
    let file = session_file(&studio, pid, Value::Null);
    let session = session_at(&folders, at).unwrap();
    assert_eq!(session.folder, studio);
    assert_eq!(
        (session.id.as_str(), session.cwd.as_str()),
        (ID, "/w/acme-api")
    );
    for wrong in [
        json!({ "pid": pid + 1 }),
        json!({ "procStart": "1" }),
        json!({ "procStart": null }),
        json!({ "messagingSocketPath": "/run/1.sock" }),
        json!({ "sessionId": "../../../etc/passwd" }),
        json!({ "cwd": "acme" }),
    ] {
        session_file(&studio, pid, wrong.clone());
        let known = wrong.get("procStart").is_some() && !tells_starts();
        assert_eq!(session_at(&folders, at).is_some(), known, "{wrong}");
    }
    session_file(&studio, pid, Value::Null);
    for address in [
        Address {
            from: Some("bridge:x"),
            ..at
        },
        Address { from: None, ..at },
        Address { pid: None, ..at },
        Address { pid: Some(0), ..at },
        // Verified as a process that started another time.
        Address {
            started: Some("1"),
            ..at
        },
    ] {
        assert_eq!(session_at(&folders, address), None, "{address:?}");
    }
    // Not a link to somewhere else.
    let other = root.path().join("other.json");
    std::fs::rename(&file, &other).unwrap();
    std::os::unix::fs::symlink(&other, &file).unwrap();
    assert_eq!(session_at(&folders, at), None);
}

/// 21:22:`second`, plus `ms`, on the day of the captures.
fn at(second: u64, ms: u64) -> String {
    format!("2026-12-23T21:22:{second:02}.{ms:03}Z")
}

fn ms(at: &str) -> u64 {
    crate::cli::background::timestamp_ms(at).unwrap()
}

/// A `SendMessage` of `text` made at `made` and answered at `answered`.
fn send(id: &str, text: &str, made: &str, answered: Option<&str>) -> String {
    let call = json!({ "type": "assistant", "timestamp": made, "message": { "role": "assistant", "content": [
        { "type": "tool_use", "id": id, "name": "SendMessage",
          "input": { "to": "Webhook retries", "summary": "x", "message": text } }
    ] } });
    let answer = answered.map(|at| {
        json!({ "type": "user", "timestamp": at, "message": { "role": "user", "content": [
            { "type": "tool_result", "tool_use_id": id, "content": [{ "type": "text", "text": "{\"success\":true}" }] }
        ] } })
    });
    format!(
        "{call}\n{}",
        answer.map(|a| format!("{a}\n")).unwrap_or_default()
    )
}

// Prevents: a card that calls whole a text which is not the one held: one of
// the same shape sent before, or one of two sent at once.
#[test]
fn the_whole_text_is_the_one_the_sender_sent_just_now() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("main");
    let session = Session {
        folder: folder.clone(),
        id: ID.into(),
        cwd: "/w/acme-api".into(),
        conversation: None,
    };
    let dir = folder.join("projects/-w-acme-api");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{ID}.jsonl"));
    let dialog = held::read(LONG).unwrap();
    let held = |now: &[u64], said: &[u64]| HeldAt {
        now: now.iter().map(|s| ms(&at(*s, 0))).collect(),
        said: said.iter().map(|s| ms(&at(*s, 0))).collect(),
    };
    let whole = |sent: &[String], held: &HeldAt| {
        std::fs::write(&file, sent.concat()).unwrap();
        session.text_of(&dialog, held)
    };
    let one = held(&[30], &[30]);
    let (body, twin) = (LONG_BODY, LONG_BODY.replace("parks it", "drops it"));
    assert_eq!(session.text_of(&dialog, &one), None);
    // As measured: made a moment before it was held, answered one after.
    let now = send("t1", body, &at(29, 978), Some(&at(30, 14)));
    let other = send("t0", "another", &at(29, 900), Some(&at(30, 0)));
    let found = Some(body.to_string());
    assert_eq!(whole(&[other.clone(), now.clone()], &one), found);
    // Its answer not written yet; or the person asked first whether it may.
    let early = send("t1", body, &at(29, 978), None);
    assert_eq!(whole(&[early], &one), found);
    let asked = send("t1", body, &at(2, 0), Some(&at(30, 14)));
    assert_eq!(whole(&[asked], &one), found);
    // Not one of before, nor of after, nor one that still waits.
    for (made, answered) in [
        (at(20, 0), Some(at(20, 40))),
        (at(33, 0), Some(at(33, 40))),
        (at(20, 0), None),
    ] {
        let old = send("t1", body, &made, answered.as_deref());
        assert_eq!(whole(&[old], &one), None, "{made}");
    }
    assert_eq!(whole(std::slice::from_ref(&now), &held(&[], &[])), None);
    // Sent twice, it is the same; two that differ past what shows are not.
    let again = send("t2", body, &at(29, 990), Some(&at(30, 20)));
    let differs = send("t2", &twin, &at(29, 990), Some(&at(30, 20)));
    let two = held(&[30, 31], &[30, 31]);
    assert_eq!(whole(&[now.clone(), again.clone()], &two), found);
    assert_eq!(whole(&[now.clone(), differs.clone()], &one), None);
    // Held twice and sent once: one came some other way.
    assert_eq!(whole(std::slice::from_ref(&now), &two), None);
    assert_eq!(
        whole(std::slice::from_ref(&now), &held(&[30], &[30, 31])),
        None
    );
    // Two that wait, far apart: which of them shows is not known.
    let later = held(&[30, 50], &[30, 50]);
    let second = |text: &str| send("t2", text, &at(49, 990), Some(&at(50, 20)));
    assert_eq!(whole(&[now.clone(), second(&twin)], &later), None);
    assert_eq!(whole(std::slice::from_ref(&now), &later), None);
    assert_eq!(whole(&[now.clone(), second(body)], &later), found);

    // A sub-agent of it sent it.
    std::fs::write(&file, other).unwrap();
    let agents = file.with_extension("").join("subagents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("agent-a1.jsonl"), &now).unwrap();
    assert_eq!(session.text_of(&dialog, &one), found);
    // Not from outside its folder's projects.
    let outside = root.path().join("outside.jsonl");
    std::fs::write(&outside, &now).unwrap();
    std::fs::remove_dir_all(&agents).unwrap();
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(&outside, &file).unwrap();
    assert_eq!(session.text_of(&dialog, &one), None);
}

// Prevents: a version of Claude Code that leaves out a character without
// saying so, and a card that shows it as whole.
#[test]
fn a_text_with_more_than_what_shows_is_the_one_sent() {
    let root = tempfile::tempdir().unwrap();
    let session = Session {
        folder: root.path().into(),
        id: ID.into(),
        cwd: "/w/acme-api".into(),
        conversation: None,
    };
    let dir = root.path().join("projects/-w-acme-api");
    std::fs::create_dir_all(&dir).unwrap();
    let dialog = dialog(&[" Is CI green?"]);
    let one = HeldAt {
        now: vec![ms(&at(30, 0))],
        said: vec![ms(&at(30, 0))],
    };
    let whole = |texts: &[&str]| {
        let sent: String = texts
            .iter()
            .enumerate()
            .map(|(i, text)| send(&format!("t{i}"), text, &at(29, 990), Some(&at(30, 9))))
            .collect();
        std::fs::write(dir.join(format!("{ID}.jsonl")), sent).unwrap();
        session.text_of(&dialog, &one)
    };
    let more = "Is CI\u{e0061}\u{e0062} green?";
    assert_eq!(whole(&[more]).as_deref(), Some(more));
    assert_eq!(
        whole(&[more, "Is CI green?"]).as_deref(),
        Some("Is CI green?")
    );
    assert_eq!(whole(&["Is CI green now?"]), None);
}

#[test]
fn a_peers_message_is_told_from_the_other_lines() {
    assert!(
        origin(&line("user")).unwrap()["body"]
            .as_str()
            .unwrap()
            .starts_with("Answers about")
    );
    assert_eq!(
        origin(&line("attachment")).unwrap()["body"],
        "short one\nand two"
    );
    for kind in ["held", "released"] {
        assert_eq!(origin(&line(kind)), None);
        assert!(held::told(&line(kind)).is_some());
    }
    // A sub-agent's report, and the person's own words.
    let report = line("report");
    assert_eq!(report["origin"]["kind"], "peer");
    assert_eq!(origin(&report), None);
    let mut own = line("user");
    own["isMeta"] = json!(false);
    assert_eq!(origin(&own), None);
    own["origin"] = json!({ "kind": "human" });
    assert_eq!(origin(&own), None);
}

fn calls_to(w: &Worker, function: &str) -> Vec<Value> {
    calls(w)
        .into_iter()
        .filter(|(f, _)| f == function)
        .map(|(_, p)| p)
        .collect()
}

fn worker(root: &Path) -> Arc<Worker> {
    std::fs::create_dir_all(root.join("slot")).unwrap();
    let w = fake_worker_with(root, "#!/bin/sh\n");
    reply(&w, "harness::send", |_| json!({ "queued": true }));
    w
}

/// What `line` says, as the message of a dialog that showed.
fn shown(line: &Value) -> Dialog {
    let origin = origin(line).unwrap();
    let rows: Vec<String> = match origin["body"].as_str().unwrap() {
        one if !one.contains('\n') => vec![format!(" {one}")],
        more => {
            let mut rows: Vec<String> = more.split('\n').map(|l| format!(" │ {l}")).collect();
            rows.push(format!(
                " │ …[{} lines, {} chars total — full body will be delivered on approve]",
                rows.len(),
                more.encode_utf16().count()
            ));
            rows
        }
    };
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    let mut dialog = dialog(&rows);
    dialog.pid = origin["verifiedPeerPid"].as_u64().map(|p| p as u32);
    dialog
}

// Prevents: a message from another session read by Claude and shown nowhere,
// shown twice, or shown as the person's own.
#[tokio::test]
async fn a_message_claude_read_is_in_the_conversation() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let read = line("user");
    w.on_peer("c1", &read, true).await;
    let entries = calls_to(&w, "session::append");
    assert_eq!(entries.len(), 1, "{entries:?}");
    let uuid = read["uuid"].as_str().unwrap();
    assert_eq!(entries[0]["entry_id"], format!("e_idem_cc_peer_{uuid}"));
    let content = entries[0]["message"]["content"].as_array().unwrap();
    assert_eq!(content.len(), 1);
    assert_eq!(
        content[0]["text"],
        format!(
            "[notification] Message from Release checklist\n\n{}",
            read["origin"]["body"].as_str().unwrap()
        )
    );
    let from = &entries[0]["origin"];
    assert_eq!(from["notification"], true);
    assert_eq!(from["peer_message"]["how"], "direct");
    assert_eq!(from["peer_message"]["v"], 1);
    assert_eq!(from["peer_message"]["chars_total"], 346);
    assert!(from["peer_message"].get("hidden_chars").is_none());
    assert_eq!(from["peer_message"]["msg_id"], read["origin"]["msg_id"]);
    assert_eq!(from["peer_message"]["sender"]["where"], "unknown");
    assert!(from["peer_message"].get("question_id").is_none());
    // Claude goes on with it: a turn, and no other entry for it.
    let sent = calls_to(&w, "harness::send");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["idempotency_key"], format!("cc_peer_{uuid}"));
    assert_eq!(
        w.with("c1", |s| s.external.clone()).unwrap(),
        [format!("peer_{uuid}")]
    );

    // Into a turn that runs: its entry there, and no other turn.
    w.with("c1", |s| {
        s.external.clear();
        s.turn = Some(Turn::new("t1", 1));
    });
    w.on_peer("c1", &line("attachment"), true).await;
    let entries = calls_to(&w, "session::append");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1]["origin"]["turn_id"], "t1");
    assert_eq!(calls_to(&w, "harness::send").len(), 1);
}

#[tokio::test]
async fn a_message_says_who_let_it_through() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    w.with("c1", |s| s.turn = Some(Turn::new("t1", 1)));
    let how = |w: &Worker| {
        let last = calls_to(w, "session::append").pop().unwrap();
        last["origin"]["peer_message"].clone()
    };
    // Delivered before another that is up now and reads the same.
    let read = line("attachment");
    let given = |how: How, question: Option<&str>| Given {
        dialog: shown(&read),
        sender: Sender::here(
            Some("Release\nchecklist"),
            Some("s_rel".into()),
            "/w/acme-api",
        ),
        how,
        question: question.map(str::to_string),
    };
    w.with("c1", |s| {
        keep_given(&mut s.let_through, given(How::Person, Some("cc_msg_1")));
        keep_given(&mut s.let_through, given(How::Rule, None));
    });
    w.on_peer("c1", &read, true).await;
    let first = how(&w);
    assert_eq!(
        (&first["how"], &first["question_id"]),
        (&json!("person"), &json!("cc_msg_1"))
    );
    assert_eq!(first["sender"]["session_id"], "s_rel");
    assert_eq!(first["sender"]["name"], "Release checklist");
    w.on_peer("c1", &read, true).await;
    assert_eq!(how(&w)["how"], "rule");
    assert_eq!(w.with("c1", |s| s.let_through.len()), Some(0));
    // Another text of the same process is another message.
    w.with("c1", |s| {
        keep_given(&mut s.let_through, given(How::Person, Some("cc_msg_2")))
    });
    let mut other = read.clone();
    other["attachment"]["origin"]["body"] = json!("short one\nand 2nd");
    w.on_peer("c1", &other, true).await;
    assert_eq!(how(&w)["how"], "direct");
    assert_eq!(w.with("c1", |s| s.let_through.len()), Some(1));

    // Between two classes of permission mode, only the setting lets one
    // through unasked.
    let user = line("user");
    std::fs::write(
        root.path().join("slot/settings.json"),
        "{ \"crossSessionInbound\": \"accept\" }",
    )
    .unwrap();
    w.on_peer("c1", &user, true).await;
    assert_eq!(how(&w)["how"], "setting");
    // Taken in mid-turn, where the line names no mode of its own.
    w.with("c1", |s| s.let_through.clear());
    w.on_peer("c1", &read, true).await;
    assert_eq!(how(&w)["how"], "direct");
    w.with("c1", |s| {
        s.launch = Some(crate::cli::sess::Launch {
            version: 1,
            hooks: true,
            stream: true,
            model: None,
            effort: None,
            config_dir: None,
            skip_permissions: Some(true),
            skip_seen: None,
            mode_reset: false,
            waits_ms: None,
            own_settings: true,
            limited: false,
            auto_compact: None,
            engine_url: None,
            follows: false,
            mode: None,
        })
    });
    w.on_peer("c1", &read, true).await;
    assert_eq!(how(&w)["how"], "setting");
    let mut same = user.clone();
    same["permissionMode"] = json!("default");
    w.on_peer("c1", &same, true).await;
    assert_eq!(how(&w)["how"], "direct");
}

// Prevents: a message Claude read while the worker was away lost, or one it
// told before the restart told again.
#[tokio::test]
async fn what_came_while_the_worker_was_away_is_told_once() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let file = root.path().join("t.jsonl");
    let (mut before, mut after) = (line("user"), line("attachment"));
    before["timestamp"] = json!("2026-12-23T21:22:52.355Z");
    after["timestamp"] = json!("2026-12-23T21:34:10.959Z");
    let first = format!("{before}\n");
    std::fs::write(&file, format!("{first}{after}\n")).unwrap();
    w.with("c1", |s| {
        s.file = Some(file.clone());
        s.offset = first.len() as u64;
        s.last_ts = Some("2026-12-23T21:22:52.355Z".into());
    });
    w.peers_while_away("c1", w.transcript_end("c1").unwrap());
    assert_eq!(w.with("c1", |s| s.away.len()), Some(1));
    w.peers_resumed("c1").await;
    w.peers_resumed("c1").await;
    let entries = calls_to(&w, "session::append");
    assert_eq!(entries.len(), 1);
    let uuid = after["uuid"].as_str().unwrap();
    assert_eq!(entries[0]["entry_id"], format!("e_idem_cc_peer_{uuid}"));
    // Claude's own output opens the turn, if it goes on.
    assert!(calls_to(&w, "harness::send").is_empty());
    // A transcript written anew (a copy) from its start: told before.
    w.with("c1", |s| {
        s.offset = 0;
        s.last_ts = Some("2026-12-23T21:34:10.959Z".into());
    });
    w.peers_while_away("c1", w.transcript_end("c1").unwrap());
    assert_eq!(w.with("c1", |s| s.away.len()), Some(0));
}

#[tokio::test]
async fn the_messages_held_now_are_known_by_the_transcript() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let file = root.path().join("t.jsonl");
    w.with("c1", |s| s.file = Some(file.clone()));
    let mut lines = Vec::new();
    let mut say = |kind: &str, content: Option<&str>, at: &str| {
        let mut line = line(kind);
        line["timestamp"] = json!(at);
        if let Some(content) = content {
            line["content"] = json!(content);
        }
        lines.push(line.to_string());
        std::fs::write(&file, format!("{}\n", lines.join("\n"))).unwrap();
        w.holding("c1")
            .iter()
            .map(|held| held.at % 60_000 / 1_000)
            .collect::<Vec<u64>>()
    };
    let content = line("held")["content"].as_str().unwrap().to_string();
    let two = content.replace("(1 held)", "(2 held)");
    assert_eq!(say("held", None, "2026-12-23T21:00:01.000Z"), [1]);
    assert_eq!(say("held", Some(&two), "2026-12-23T21:00:02.000Z"), [1, 2]);
    assert_eq!(say("released", None, "2026-12-23T21:00:03.000Z"), [2]);
    assert_eq!(say("held", Some(&two), "2026-12-23T21:00:04.000Z"), [2, 4]);
    // One was declined, which no line tells: the count does.
    assert_eq!(say("held", Some(&two), "2026-12-23T21:00:05.000Z"), [4, 5]);
    assert_eq!(
        say(
            "held",
            Some("A held message was dropped because nobody answered in time."),
            "2026-12-23T21:00:06.000Z"
        ),
        [5]
    );
}

// Prevents: a session that writes another conversation's id in its own file
// shown with that one's name, folder and text, and let in by its rule.
#[tokio::test]
async fn a_session_cannot_pass_for_another() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    let folder = root.join("slot");
    let (pid, mut other) = (
        std::process::id(),
        std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap(),
    );
    let from = format!("uds:/run/{pid}.sock");
    let at = Address {
        from: Some(&from),
        pid: Some(pid),
        started: None,
    };
    session_file(&folder, pid, Value::Null);
    assert_eq!(w.session_at(at).await.unwrap().id, ID);
    // The process that has it is alive.
    let theirs = session_file(
        &folder,
        other.id(),
        json!({ "sessionId": ID.to_uppercase() }),
    );
    assert_eq!(w.session_at(at).await, None);
    // One of another time does not count.
    session_file(&folder, other.id(), json!({ "procStart": "1" }));
    assert_eq!(w.session_at(at).await.is_some(), tells_starts());
    std::fs::remove_file(&theirs).unwrap();

    // The id of a conversation here, from a process that is not the one that
    // runs for it.
    w.with("c1", |s| {
        s.claude_session_id = Some(ID.into());
        s.bg = Some("ab12cd34".into());
    });
    roster(&folder, "ab12cd34", other.id(), None);
    assert_eq!(w.session_at(at).await, None);
    let at_start = started(other.id());
    roster(&folder, "ab12cd34", other.id(), at_start.as_deref());
    assert_eq!(w.session_at(at).await, None);
    roster(&folder, "ab12cd34", pid, started(pid).as_deref());
    let session = w.session_at(at).await.unwrap();
    let sender = w.sender(Some(&session), Some("acme-api-3c")).await;
    assert_eq!(sender.session_id.as_deref(), Some("c1"));
    let _ = other.kill();
    let _ = other.wait();
}

/// Whether this computer says when a process started: macOS does not, and a
/// process is known by its number alone there.
fn tells_starts() -> bool {
    started(std::process::id()).is_some()
}

/// `folder/daemon/roster.json` as Claude Code writes it, where the background
/// session `bg` runs as the process `pid`, the one that started at `at`.
fn roster(folder: &Path, bg: &str, pid: u32, at: Option<&str>) {
    let mut said: Value = serde_json::from_str(ROSTER).unwrap();
    let mut row = said["workers"]["d17827be"].clone();
    row["replPid"] = json!(pid);
    row["replProcStart"] = json!(at);
    said["workers"][bg] = row;
    std::fs::create_dir_all(folder.join("daemon")).unwrap();
    std::fs::write(folder.join("daemon/roster.json"), said.to_string()).unwrap();
}

// Prevents: a version of Claude Code whose list says it otherwise, and every
// conversation shown by the name Claude Code gives it. As recorded: a new
// conversation, one that started again after its process ended, a copy, and
// one after `/clear` in its terminal.
#[test]
fn claude_codes_own_list_names_the_process_of_each_session() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("daemon")).unwrap();
    std::fs::write(root.path().join("daemon/roster.json"), ROSTER).unwrap();
    let list: Value = serde_json::from_str(ROSTER).unwrap();
    let mut same_id = Vec::new();
    for said in SESSIONS.lines() {
        let said: Value = serde_json::from_str(said).unwrap();
        let bg = said["jobId"].as_str().unwrap();
        let (pid, at) = daemon_row(&list["workers"], bg).unwrap();
        assert_eq!(said["pid"], pid, "{bg}");
        assert_eq!(said["procStart"].as_str(), at.as_deref(), "{bg}");
        same_id.push(list["workers"][bg]["sessionId"] == said["sessionId"]);
    }
    assert_eq!(same_id, [true, true, true, false]);
    assert_eq!(daemon_row(&list["workers"], "00000000"), None);
    assert_eq!(daemon_list(root.path()).unwrap(), list["workers"]);
}

// Prevents: an ordinary message of a conversation here with "Sender not
// verified", because Claude Code's own list of what it runs is not there, is
// in another shape, has another id for the session (its terminal's `/clear`),
// or no longer has it (stopped, then gone on in a terminal).
#[tokio::test]
async fn an_ordinary_message_is_never_from_nobody() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let folder = root.path().join("slot");
    let pid = std::process::id();
    let from = format!("uds:/run/{pid}.sock");
    let sender = async || {
        let at = Address {
            from: Some(&from),
            pid: Some(pid),
            started: None,
        };
        let session = w.session_at(at).await;
        w.sender(session.as_ref(), Some("acme-api-3c")).await
    };
    session_file(&folder, pid, Value::Null);
    w.with("c1", |s| {
        s.claude_session_id = Some(ID.into());
        s.bg = Some("ab12cd34".into());
    });
    // The list has it, under whatever id: it is the conversation.
    roster(&folder, "ab12cd34", pid, started(pid).as_deref());
    let known = sender().await;
    assert_eq!(known.session_id.as_deref(), Some("c1"));

    // Nothing says it is, nor that it is not: a session of this computer,
    // by the name it has, and not the conversation.
    let file = folder.join("daemon/roster.json");
    let unsure = async |why: &str| {
        let sender = sender().await;
        assert!(sender.is_here(), "{why}");
        assert_eq!(sender.name, "acme-api-3c", "{why}");
        assert_eq!(sender.session_id, None, "{why}");
        assert_eq!(sender.folder_name.as_deref(), Some("acme-api"), "{why}");
    };
    roster(&folder, "00000000", pid, started(pid).as_deref());
    unsure("not in the list").await;
    if tells_starts() {
        roster(&folder, "ab12cd34", pid, Some("1"));
        unsure("a process number used again").await;
    }
    roster(&folder, "ab12cd34", 4_194_999, Some("1"));
    unsure("a process that ended").await;
    for text in ["", "{", "[]", r#"{"workers":{"ab12cd34":{"replPid":"1"}}}"#] {
        std::fs::write(&file, text).unwrap();
        unsure(text).await;
    }
    std::fs::remove_file(&file).unwrap();
    unsure("no list").await;
    w.with("c1", |s| s.bg = None);
    unsure("no background session").await;
}

// Prevents: a conversation that got `/clear` in its terminal, so another
// session there, named as a stranger; or one that says it is another taken
// for it because of that.
#[tokio::test]
async fn a_conversation_is_known_by_its_process_after_a_clear() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let folder = root.path().join("slot");
    let pid = std::process::id();
    let from = format!("uds:/run/{pid}.sock");
    let conversation = async || {
        let at = Address {
            from: Some(&from),
            pid: Some(pid),
            started: None,
        };
        w.session_at(at).await.map(|session| session.conversation)
    };
    // Its file has the new id; the worker knows the one before.
    session_file(&folder, pid, Value::Null);
    w.with("c1", |s| s.bg = Some("ab12cd34".into()));
    roster(&folder, "ab12cd34", pid, started(pid).as_deref());
    assert_eq!(conversation().await, Some(Some("c1".into())));
    // A session of the person's own, which no daemon runs for us.
    roster(&folder, "00000000", pid, started(pid).as_deref());
    assert_eq!(conversation().await, Some(None));
    // It says it is another conversation, whose own process runs.
    let mut other = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let mut second = Sess::new("c2", "/w/acme-api");
    second.claude_session_id = Some(ID.into());
    second.bg = Some("ef56ab78".into());
    w.world().sessions.insert("c2".into(), second);
    let mut list: Value = serde_json::from_str(ROSTER).unwrap();
    for (bg, runs) in [("ab12cd34", pid), ("ef56ab78", other.id())] {
        let mut row = list["workers"]["d17827be"].clone();
        row["replPid"] = json!(runs);
        row["replProcStart"] = json!(started(runs));
        list["workers"][bg] = row;
    }
    std::fs::write(folder.join("daemon/roster.json"), list.to_string()).unwrap();
    assert_eq!(conversation().await, None);
    let _ = other.kill();
    let _ = other.wait();
}

// Prevents: a message Claude read with no entry in the conversation, because
// the Chat did not take it then: its line is not read again.
#[tokio::test]
async fn an_entry_the_chat_did_not_take_goes_again() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let down = |_: &Value| json!({ "__error": "timeout" });
    reply(&w, "session::append", down);
    w.on_peer("c1", &line("user"), false).await;
    let due = |w: &Worker| w.with("c1", |s| s.due.len()).unwrap();
    assert_eq!(due(&w), 1);
    let entry = calls_to(&w, "session::append")[0].clone();
    // Over a restart too.
    w.save_now().await.unwrap();
    let again = worker(root.path());
    again.world().sessions.clear();
    again.load_state().await;
    assert_eq!(due(&again), 1);
    reply(&again, "session::append", down);
    let end = now_ms() + 10_000;
    let asked = |w: &Worker| calls_to(w, "session::append");
    while asked(&again).len() < 6 && now_ms() < end {
        again.terminal_tick().await;
        crate::cli::util::sleep_ms(50).await;
    }
    assert_eq!(due(&again), 1);
    reply(&again, "session::append", |_| json!({}));
    while due(&again) > 0 && now_ms() < end {
        again.terminal_tick().await;
        crate::cli::util::sleep_ms(50).await;
    }
    assert_eq!(due(&again), 0);
    // The very same entry: the Chat keeps one.
    assert!(asked(&again).iter().all(|sent| *sent == entry));
    let sent = asked(&again).len();
    again.terminal_tick().await;
    assert_eq!(asked(&again).len(), sent);
}

// Prevents: the messages Claude read in another order in the conversation,
// because the Chat did not take one and took the next; or how a card went
// told late, behind them.
#[tokio::test]
async fn an_entry_waits_for_those_read_before_it() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    reply(&w, "session::append", |_| json!({ "__error": "timeout" }));
    let read = |n: u64| {
        let mut line = line("user");
        line["uuid"] = json!(uuid::Uuid::from_u128(n.into()).to_string());
        line
    };
    let asked = |w: &Worker| {
        let sent = calls_to(w, "session::append").into_iter();
        sent.map(|p| p["entry_id"].clone()).collect::<Vec<_>>()
    };
    let due = |w: &Worker| w.with("c1", |s| s.due.len()).unwrap();
    w.on_peer("c1", &read(1), false).await;
    let first = asked(&w)[0].clone();
    // The Chat is back; the first one's time has not come.
    reply(&w, "session::append", |_| json!({}));
    w.with("c1", |s| s.due[0].next_ms = now_ms() + 60_000);
    let sent = asked(&w).len();
    w.on_peer("c1", &read(2), false).await;
    w.on_peer("c1", &read(3), false).await;
    let relay = Due::new("harness::ask::relay", json!({ "question_id": "q1" }));
    w.with("c1", |s| s.keep_due(relay.clone()));
    assert!(w.send_due("c1", &relay).await);
    for _ in 0..3 {
        w.terminal_tick().await;
        crate::cli::util::sleep_ms(50).await;
    }
    assert_eq!((asked(&w).len(), due(&w)), (sent, 3));
    // Nor are they taken up, and saved, on every tick.
    w.send_all_due("c1");
    let ready = w.with("c1", |s| s.due[1..].iter().all(|d| d.next_ms == 0));
    assert_eq!(ready, Some(true));
    w.with("c1", |s| s.due[0].next_ms = 0);
    let end = now_ms() + 10_000;
    while due(&w) > 0 && now_ms() < end {
        w.terminal_tick().await;
        crate::cli::util::sleep_ms(50).await;
    }
    let sent = asked(&w).split_off(sent);
    assert_eq!((sent.len(), &sent[0]), (3, &first));
    assert!(sent[1].as_str().unwrap().contains("-0000-000000000002"));
    assert!(sent[2].as_str().unwrap().contains("-0000-000000000003"));
}

// Prevents: one entry the Chat refuses every time holding those behind it for
// good; or one given up on because the Chat was away for long.
#[tokio::test]
async fn only_an_entry_the_chat_refuses_is_given_up() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let read = |n: u64| {
        let mut line = line("user");
        line["uuid"] = json!(uuid::Uuid::from_u128(n.into()).to_string());
        line
    };
    let first = |w: &Worker| {
        w.with("c1", |s| s.due.first().map(|d| (d.tries, d.refused)))
            .unwrap()
    };
    let again = |w: &Worker, tries: u32, refused: u32| {
        w.with("c1", |s| {
            let due = &mut s.due[0];
            (due.tries, due.refused, due.next_ms) = (tries, refused, 0);
        })
    };
    let last = crate::cli::chat::DUE_TRIES - 1;
    for away in ["timeout", "function_not_found", "invocation_stopped"] {
        reply(&w, "session::append", move |_| json!({ "__error": away }));
        if first(&w).is_none() {
            w.on_peer("c1", &read(1), false).await;
        }
        again(&w, 1000, last);
        let sent = w.with("c1", |s| s.due[0].clone()).unwrap();
        assert!(!w.send_due("c1", &sent).await);
        assert_eq!(first(&w), Some((1001, last)), "{away}");
    }
    // As ever on its way, over the tick.
    again(&w, 1000, last);
    reply(&w, "session::append", |p| {
        match p["entry_id"].as_str().unwrap().ends_with("1") {
            true => json!({ "__error": "session/invalid" }),
            false => json!({}),
        }
    });
    w.on_peer("c1", &read(2), false).await;
    assert_eq!(w.with("c1", |s| s.due.len()), Some(2));
    let end = now_ms() + 10_000;
    while first(&w).is_some() && now_ms() < end {
        w.terminal_tick().await;
        crate::cli::util::sleep_ms(50).await;
    }
    assert_eq!(first(&w), None);
    let sent = calls_to(&w, "session::append").pop().unwrap();
    assert!(sent["entry_id"].as_str().unwrap().ends_with("2"));
}

// Prevents: messages Claude read while the worker was away lost by a worker
// that stops again before it told them all.
#[tokio::test]
async fn what_came_meanwhile_is_kept_until_it_is_told() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("slot/projects/-home-dev-app");
    std::fs::create_dir_all(&project).unwrap();
    let peers = (1..=3).map(|n| {
        let mut line = line("attachment");
        line["uuid"] = json!(uuid::Uuid::from_u128(n).to_string());
        line["timestamp"] = json!(format!("2026-12-23T21:34:{n:02}.000Z"));
        format!("{line}\n")
    });
    std::fs::write(project.join("u1.jsonl"), peers.collect::<String>()).unwrap();
    let w = worker(root.path());
    w.with("c1", |s| {
        s.offset = 0;
        s.last_ts = None;
    });
    w.save_now().await.unwrap();
    let restarted = async || {
        let w = worker(root.path());
        w.world().sessions.clear();
        w.load_state().await;
        w
    };
    let kept = |w: &Worker| w.with("c1", |s| (s.due.len(), s.away.len())).unwrap();
    // Read, and none told yet.
    let w = restarted().await;
    assert_eq!(kept(&w), (0, 3));
    w.save_now().await.unwrap();
    // It looks for the sender of one as it stops.
    let w = restarted().await;
    tokio::select! {
        biased;
        _ = w.peers_resumed("c1") => {}
        _ = std::future::ready(()) => {}
    }
    let (due, away) = kept(&w);
    assert!(due + away + calls_to(&w, "session::append").len() >= 3);
    // One is told as it stops.
    let w = restarted().await;
    assert_eq!(kept(&w), (0, 3));
    reply(&w, "session::append", |_| json!({ "__wait_ms": 60_000 }));
    let resumed = tokio::spawn({
        let w = w.clone();
        async move { w.peers_resumed("c1").await }
    });
    let end = now_ms() + 10_000;
    while calls_to(&w, "session::append").is_empty() && now_ms() < end {
        crate::cli::util::sleep_ms(10).await;
    }
    assert_eq!(kept(&w), (1, 2));
    w.save_now().await.unwrap();
    resumed.abort();
    let w = restarted().await;
    assert_eq!(kept(&w), (1, 2));
    w.peers_resumed("c1").await;
    while kept(&w) != (0, 0) && now_ms() < end {
        w.terminal_tick().await;
        crate::cli::util::sleep_ms(50).await;
    }
    let told = calls_to(&w, "session::append");
    let told = told.iter().map(|p| p["entry_id"].as_str().unwrap());
    let told = told.map(|id| id.chars().last().unwrap());
    assert_eq!(told.collect::<String>(), "123");
}

// Prevents: a message Claude read as the worker started told by neither the
// recovery nor the next read; or one of long ago left out because much was
// written since.
#[tokio::test]
async fn what_the_recovery_does_not_read_is_read_next() {
    use std::io::Write;
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let project = root.path().join("slot/projects/-home-dev-app");
    std::fs::create_dir_all(&project).unwrap();
    let peer = |n: u32| {
        let mut line = line("attachment");
        line["uuid"] = json!(format!("aca79f7f-c40f-4685-9fe0-9e50f0347{n:03}"));
        line["timestamp"] = json!(format!("2026-12-23T21:34:{n:02}.000Z"));
        format!("{line}\n")
    };
    let mut out = std::fs::File::create(project.join("u1.jsonl")).unwrap();
    out.write_all(peer(1).as_bytes()).unwrap();
    let filler = format!("{}\n", json!({ "type": "x", "pad": "x".repeat(1 << 20) }));
    for _ in 0..20 {
        out.write_all(filler.as_bytes()).unwrap();
    }
    // One it is still writing.
    let second = peer(2);
    let (half, rest) = second.split_at(40);
    write!(out, "{half}").unwrap();
    w.with("c1", |s| {
        s.offset = 0;
        s.last_ts = None;
    });
    let end = w.transcript_end("c1").unwrap();
    // What it writes meanwhile is after that point for all.
    write!(out, "{rest}{}", peer(3)).unwrap();
    w.peers_while_away("c1", end);
    w.skip_to("c1", end);
    w.peers_resumed("c1").await;
    let told = |w: &Worker| calls_to(w, "session::append").len();
    assert_eq!(told(&w), 1);
    w.catch_up("c1").await;
    assert_eq!(told(&w), 3);
    // Half a line read as the worker stops is not lost either.
    let fourth = peer(4);
    let (half, rest) = fourth.split_at(40);
    write!(out, "{half}").unwrap();
    w.catch_up("c1").await;
    w.save_now().await.unwrap();
    write!(out, "{rest}").unwrap();
    let again = worker(root.path());
    again.world().sessions.clear();
    again.load_state().await;
    again.peers_resumed("c1").await;
    assert_eq!(told(&again), 1);
}

// Prevents: a message delivered as any other said to come of the setting,
// because one was let go of by it before.
#[tokio::test]
async fn what_the_setting_let_go_of_is_only_that() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let file = root.path().join("t.jsonl");
    let mut released = line("released");
    released["content"] = json!(
        "Released 1 held cross-session message to Claude's queue (crossSessionInbound now accepts)."
    );
    std::fs::write(&file, format!("{}\n{released}\n", line("held"))).unwrap();
    w.with("c1", |s| {
        s.turn = Some(Turn::new("t1", 1));
        s.file = Some(file.clone());
    });
    let how = |w: &Worker| {
        let last = calls_to(w, "session::append").pop().unwrap();
        last["origin"]["peer_message"]["how"].clone()
    };
    let mut read = line("user");
    read["permissionMode"] = json!("default");
    // One on a card, released by the setting too: its entry says so.
    assert!(w.on_told("c1", &released));
    w.with("c1", |s| {
        keep_given(
            &mut s.let_through,
            Given {
                dialog: shown(&read),
                sender: Sender::unknown(None),
                how: How::Setting,
                question: Some("cc_msg_1".into()),
            },
        )
    });
    w.on_peer("c1", &read, true).await;
    assert_eq!(how(&w), "setting");
    // The same words again, later, and asked of nobody.
    w.on_peer("c1", &read, true).await;
    assert_eq!(how(&w), "direct");
    // Let go of with no card of its own; another comes before it.
    assert!(w.on_told("c1", &released));
    let mut other = read.clone();
    other["origin"]["body"] = json!("Another one.");
    w.on_peer("c1", &other, true).await;
    assert_eq!(how(&w), "direct");
    w.on_peer("c1", &read, true).await;
    assert_eq!(how(&w), "setting");
}

// Prevents: every reply Claude Code starts by itself waiting for a message
// from another session; or one to such a message opening a turn that does not
// say why.
#[tokio::test]
async fn only_the_reply_to_a_message_waits_for_its_line() {
    use crate::cli::hooks::Abort;
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    w.mark_resumed();
    let file = root.path().join("t.jsonl");
    std::fs::write(&file, "").unwrap();
    w.with("c1", |s| {
        s.file = Some(file.clone());
        s.claude_session_id = Some(ID.into());
    });
    let submits = async |prompt: &str| {
        let event = json!({ "hook_event_name": "UserPromptSubmit", "session_id": ID,
                            "cwd": "/w/acme-web", "prompt_id": "p2", "prompt": prompt });
        w.on_hook(event, Abort::default()).await
    };
    let began = std::time::Instant::now();
    submits("Is CI green?").await;
    w.wait_for_peer("c1").await;
    assert!(began.elapsed().as_millis() < u128::from(LINE_LOOK_MS));
    assert!(w.needs_wake("c1"));
    submits("<cross-session-message from=\"uds:/run/1.sock\">\none\n</cross-session-message>")
        .await;
    let late = tokio::spawn(async move {
        crate::cli::util::sleep_ms(LINE_LOOK_MS + 50).await;
        std::fs::write(&file, format!("{}\n", line("user"))).unwrap();
    });
    w.wait_for_peer("c1").await;
    late.await.unwrap();
    assert!(!w.needs_wake("c1"));
    let sent = calls_to(&w, "harness::send");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(
        sent[0]["idempotency_key"]
            .as_str()
            .unwrap()
            .starts_with("cc_peer_")
    );
    // Read: the next reply waits for nothing.
    assert_eq!(w.with("c1", |s| s.peer_prompt), Some(false));
}

/// What Claude Code answers to a `SendMessage` that went to `to`.
fn went(to: &str) -> Value {
    let after = match to.starts_with("uds:") {
        true => "; in that session's inbox",
        false => " (another Claude session on this machine; in that session's inbox",
    };
    json!({ "success": true, "message": format!("“x” → {to}{after}, not yet read"), "msg_id": "0b0e" })
}

/// The transcript's lines of a `SendMessage` of `c1` to `to`, made at `made`,
/// which Claude Code answers with `said`; then the result's entry in the Chat.
async fn sent(w: &Arc<Worker>, call: &str, to: &str, made: &str, said: Value) -> Value {
    asks_to_send(w, call, to, made).await;
    answered(w, call, said).await
}

/// The call alone.
async fn asks_to_send(w: &Arc<Worker>, call: &str, to: &str, made: &str) {
    w.on_assistant(
        "c1",
        &json!({ "type": "assistant", "uuid": call, "timestamp": made, "message": {
            "id": format!("m_{call}"), "role": "assistant", "model": "claude-opus-5-6",
            "content": [{ "type": "tool_use", "id": call, "name": "SendMessage",
                "input": { "to": to, "summary": "x", "message": "Is the total ready?" } }],
        } }),
    )
    .await;
}

/// Its result, as the Chat has it: who got the message.
async fn answered(w: &Arc<Worker>, call: &str, said: Value) -> Value {
    let over = json!([{ "type": "tool_result", "tool_use_id": call,
        "is_error": said["is_error"] == true,
        "content": [{ "type": "text", "text": said.to_string() }] }]);
    w.on_tool_results("c1", &over).await;
    let result = calls_to(w, "session::append").pop().unwrap();
    assert_eq!(result["entry_id"], format!("cc_r_{call}"));
    assert_eq!(result["message"]["function_id"], "claude-code::SendMessage");
    result["message"]["details"]["recipient"].clone()
}

/// A worker of two conversations: `c1`, and `c2`, which this process runs in
/// `folder`, by the name "Release checklist" since 21:22:10.
fn with_a_second(root: &Path, folder: &Path) -> Arc<Worker> {
    let w = worker(root);
    let titled = json!({ "meta": { "title": "Phone checkout" } });
    reply(&w, "session::get", move |_| titled.clone());
    let pid = std::process::id();
    let mut second = Sess::new("c2", "/w/acme-api");
    second.claude_session_id = Some(ID.into());
    second.bg = Some("ef56ab78".into());
    second.config_dir = Some(folder.to_path_buf());
    w.world().sessions.insert("c2".into(), second);
    let since = ms(&at(10, 0));
    session_file(
        folder,
        pid,
        json!({ "startedAt": since, "nameSince": since }),
    );
    roster(folder, "ef56ab78", pid, started(pid).as_deref());
    w
}

// Prevents: a message Claude Code sent shown as gone to a conversation that
// did not get it, or that nothing says got it.
#[tokio::test]
async fn what_claude_sent_says_who_got_it() {
    const NAME: &str = "Release checklist";
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("slot");
    let w = with_a_second(root.path(), &folder);
    let (socket, made) = (format!("uds:/run/{}.sock", std::process::id()), at(20, 0));
    let c2 = json!({ "session_id": "c2", "name": "Phone checkout" });

    // By its socket, and by the name Claude Code gives it.
    for (call, to) in [("t1", socket.as_str()), ("t2", NAME)] {
        assert_eq!(sent(&w, call, to, &made, went(to)).await, c2, "{to}");
    }
    // To nobody known, to a sub-agent, not gone, failed, sent elsewhere by a
    // hook (to one whose name begins the same), in words not known, or to
    // one of two of that name, where the other may have ended since.
    let with = |key: &str, value: Value| {
        let mut said = went(NAME);
        said[key] = value;
        said
    };
    for (call, to, said) in [
        ("u1", "uds:/run/1.sock", went("uds:/run/1.sock")),
        ("u2", "Release", went("Release")),
        ("u3", NAME, with("msg_id", Value::Null)),
        ("u4", NAME, with("success", json!(false))),
        ("u5", NAME, with("is_error", json!(true))),
        ("u6", NAME, went("Release checklist two")),
        ("v9", NAME, went("Release checklist (two)")),
        ("v10", NAME, went("Release checklist; two")),
        ("u7", NAME, went(&socket)),
        ("u8", NAME, json!("sent")),
        ("u9", "Release checklist [3c]", went(NAME)),
    ] {
        assert_eq!(sent(&w, call, to, &made, said).await, Value::Null, "{call}");
    }
    // It began only since: another had its name, or its number and with it
    // the socket, when the message went, and ended.
    let before = at(5, 0);
    for (call, to) in [("v1", NAME), ("v2", socket.as_str())] {
        let late = sent(&w, call, to, &before, went(to)).await;
        assert_eq!(late, Value::Null, "{to}");
    }
    // It ran, and has the name only since: the socket was its own.
    let named = |since: &str, name: &str| {
        let times = json!({ "startedAt": ms(since), "nameSince": ms(name) });
        session_file(&folder, std::process::id(), times);
    };
    named(&at(1, 0), &at(10, 0));
    let late = sent(&w, "v7", NAME, &before, went(NAME)).await;
    assert_eq!(late, Value::Null);
    assert_eq!(sent(&w, "v8", &socket, &before, went(&socket)).await, c2);
    named(&at(10, 0), &at(10, 0));

    // Two of that name: which one got it is not known.
    let mut other = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let theirs = json!({ "sessionId": "6f2c1f0e-3f0b-4f5e-9a51-0d6f3a1f7b11" });
    session_file(&folder, other.id(), theirs);
    let two = sent(&w, "v3", NAME, &made, went(NAME)).await;
    assert_eq!(two, Value::Null);
    assert_eq!(sent(&w, "v4", &socket, &made, went(&socket)).await, c2);
    let _ = other.kill();
    let _ = other.wait();
    assert_eq!(sent(&w, "v5", NAME, &made, went(NAME)).await, c2);

    // A Claude Code that is no conversation here.
    w.world().sessions.remove("c2");
    let stranger = sent(&w, "v6", &socket, &made, went(&socket)).await;
    assert_eq!(stranger, Value::Null);
    assert_eq!(w.with("c1", |s| s.sends.newest(9).len()), Some(0));
    // Nobody was asked for the accounts.
    assert_eq!(calls_to(&w, "tmux::accounts::list").len(), 0);
}

// Prevents: a conversation of another account, which Claude Code does not
// find by name, taken for the one that got the message.
#[tokio::test]
async fn a_name_is_looked_for_in_the_senders_own_folder() {
    const NAME: &str = "Release checklist";
    let root = tempfile::tempdir().unwrap();
    let studio = root.path().join("studio");
    let w = with_a_second(root.path(), &studio);
    let (socket, made) = (format!("uds:/run/{}.sock", std::process::id()), at(20, 0));
    let named = async |call: &str| sent(&w, call, NAME, &made, went(NAME)).await;
    assert_eq!(named("t1").await, Value::Null);
    let by_socket = sent(&w, "t2", &socket, &made, went(&socket)).await;
    assert_eq!(by_socket["session_id"], "c2");
    w.with("c1", |s| s.config_dir = Some(studio.clone()));
    assert_eq!(named("t3").await["session_id"], "c2");

    // The conversation moved between the call and its result: the name was
    // looked for where it was.
    let moves = async |call: &str, from: Option<&Path>, to: Option<&Path>| {
        w.with("c1", |s| s.config_dir = from.map(Path::to_path_buf));
        asks_to_send(&w, call, NAME, &made).await;
        w.with("c1", |s| s.config_dir = to.map(Path::to_path_buf));
        answered(&w, call, went(NAME)).await
    };
    let into = moves("t4", None, Some(studio.as_path())).await;
    assert_eq!(into, Value::Null);
    let out = moves("t5", Some(studio.as_path()), None).await;
    assert_eq!(out["session_id"], "c2");
}

// Prevents: a reply in the Chat before the result it came after, while who
// got a message is looked up.
#[tokio::test(start_paused = true)]
async fn a_reply_waits_for_who_got_the_message() {
    use tokio::time::{Duration, Instant, sleep_until};
    const NAME: &str = "Release checklist";
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("slot");
    let w = with_a_second(root.path(), &folder);
    w.with("c1", |s| s.config_dir = Some(folder.clone()));
    let looks = |w: &Worker| w.with("c1", |s| s.looks_until.is_some());
    let (seen, asked) = (Arc::new(std::sync::Mutex::new(None)), Arc::downgrade(&w));
    let saw = seen.clone();
    reply(&w, "session::get", move |_| {
        *saw.lock().unwrap() = asked.upgrade().and_then(|w| looks(&w));
        json!({ "meta": { "title": "Phone checkout" } })
    });
    let who = sent(&w, "t1", NAME, &at(20, 0), went(NAME)).await;
    assert_eq!(who["session_id"], "c2");
    assert_eq!(*seen.lock().unwrap(), Some(true), "while it is looked up");
    assert_eq!(looks(&w), Some(false), "and not after");

    // The reader is at it for `reads`, and looks up from `begins` to `ends`
    // of that: also when that begins as the rest of the wait is about to end,
    // and the result is still to be written.
    for (reads, begins, ends, waits) in [
        (2_500, 0, 2_500, 2_500),
        (1_900, 990, 1_900, 1_900),
        (2_500, 990, 1_900, 2_500),
        (2_500, 0, 500, 1_500),
        (600, 0, 0, 600),
    ] {
        let now = Instant::now();
        let at = move |ms: u64| now + Duration::from_millis(ms);
        w.with("c1", |s| s.busy = true);
        let reader = w.clone();
        let done = tokio::spawn(async move {
            sleep_until(at(begins)).await;
            reader.with("c1", |s| s.looks_until = Some(at(ends)));
            sleep_until(at(reads)).await;
            reader.with("c1", |s| s.busy = false);
        });
        tokio::task::yield_now().await;
        w.catch_up("c1").await;
        let waited = now.elapsed().as_millis() as u64;
        assert!(waited.abs_diff(waits) <= 50, "{waited} of {waits} ms");
        done.await.unwrap();
    }
}
