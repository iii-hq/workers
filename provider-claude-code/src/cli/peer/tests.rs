use super::*;
use crate::cli::held::tests::dialog;
use crate::cli::owner::tests::fake_worker_with;
use crate::cli::sess::Turn;
use crate::cli::worker::tests_support::{calls, reply};
use serde_json::json;

const LINES: &str = include_str!("../../../tests/fixtures/held/claude-2.1.357-peer.jsonl");
const LONG_BODY: &str = include_str!("../../../tests/fixtures/held/long.body");
const LONG: &str = include_str!("../../../tests/fixtures/held/claude-2.1.357-long.txt");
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
        assert_eq!(session_at(&folders, at), None, "{wrong}");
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

/// A transcript of [`ID`] in `folder`, with a `SendMessage` for each text.
fn sent(folder: &Path, texts: &[&str]) -> PathBuf {
    let dir = folder.join("projects/-w-acme-api");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{ID}.jsonl"));
    std::fs::write(&file, sends(texts)).unwrap();
    file
}

fn sends(texts: &[&str]) -> String {
    texts
        .iter()
        .map(|text| {
            format!(
                "{}\n",
                json!({ "type": "assistant", "message": { "role": "assistant", "content": [
                    { "type": "tool_use", "id": "t1", "name": "SendMessage",
                      "input": { "to": "Webhook retries", "summary": "x", "message": text } }
                ] } })
            )
        })
        .collect()
}

// Prevents: a card that calls whole a text which is not the one held.
#[test]
fn the_whole_text_is_the_one_the_sender_sent() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("main");
    let session = Session {
        folder: folder.clone(),
        id: ID.into(),
        cwd: "/w/acme-api".into(),
    };
    let held = held::read(LONG).unwrap();
    assert_eq!(session.text_of(&held), None);
    let file = sent(&folder, &["another", LONG_BODY, "…"]);
    assert_eq!(session.text_of(&held).as_deref(), Some(LONG_BODY));
    // Sent twice, it is the same; two that differ past what shows are not.
    let twin = LONG_BODY.replace("parks it", "drops it");
    sent(&folder, &[LONG_BODY, LONG_BODY]);
    assert!(session.text_of(&held).is_some());
    sent(&folder, &[LONG_BODY, &twin]);
    assert_eq!(session.text_of(&held), None);
    // A sub-agent of it sent it.
    sent(&folder, &["another"]);
    let agents = file.with_extension("").join("subagents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("agent-a1.jsonl"), sends(&[LONG_BODY])).unwrap();
    assert_eq!(session.text_of(&held).as_deref(), Some(LONG_BODY));
    // Not from outside its folder's projects.
    let outside = root.path().join("outside.jsonl");
    std::fs::write(&outside, sends(&[LONG_BODY])).unwrap();
    std::fs::remove_dir_all(&agents).unwrap();
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(&outside, &file).unwrap();
    assert_eq!(session.text_of(&held), None);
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
            own_deadline: false,
        })
    });
    w.on_peer("c1", &read, true).await;
    assert_eq!(how(&w)["how"], "setting");
    let mut same = user.clone();
    same["permissionMode"] = json!("default");
    w.on_peer("c1", &same, true).await;
    assert_eq!(how(&w)["how"], "direct");
    // One it held and let go of once the setting changed.
    let mut released = line("released");
    released["content"] = json!(
        "Released 1 held cross-session message to Claude's queue (crossSessionInbound now accepts)."
    );
    assert!(w.on_told("c1", &released));
    w.on_peer("c1", &same, true).await;
    assert_eq!(how(&w)["how"], "setting");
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
    w.peers_while_away("c1");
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
    w.peers_while_away("c1");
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
            .map(|(at, _, _)| at % 60_000 / 1_000)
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
