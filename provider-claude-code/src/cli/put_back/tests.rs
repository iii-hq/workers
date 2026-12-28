use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::json;

use super::*;
use crate::cli::owner::tests::fake_worker_with;
use crate::cli::sess::Steer;

/// Claude Code's prompt (2.1.358), as a terminal of 200 columns drew it.
fn shown(name: &str) -> vt100::Parser {
    let screens = include_str!("../../../tests/fixtures/put_back/claude-2.1.358.txt");
    let (_, screen) = screens
        .split_once(&format!("=== {name}\n"))
        .unwrap_or_else(|| panic!("no {name}"));
    let screen = screen.split("=== ").next().unwrap().trim_end();
    let mut parser = vt100::Parser::new(50, 200, 0);
    parser.process(
        format!("● Done.\n\n{screen}")
            .replace('\n', "\r\n")
            .as_bytes(),
    );
    parser
}

/// Whether `texts` are all that stands in the prompt `name`.
fn only(name: &str, texts: &[&str]) -> bool {
    let texts: Vec<String> = texts.iter().map(|text| text.to_string()).collect();
    let draft = Draft::read(shown(name).screen()).expect(name);
    draft.keys(&texts).is_some()
}

fn tall() -> String {
    let lines: Vec<String> = (0..40).map(|n| format!("line {n}")).collect();
    format!("/plain HANG {}", lines.join("\n"))
}

// Prevents: a message Claude Code put back not known for the one the Chat
// sent, in any of the forms it is drawn in, and the next one glued to it.
#[test]
fn what_was_put_back_is_known() {
    let (words, wrapped, tall) = (
        format!("HANG {}", "word ".repeat(170)),
        format!("HANG {}", "some words ".repeat(50)),
        tall(),
    );
    for (name, texts) in [
        (
            "words",
            &["HANG see `src/main.rs` and tell me what it does"][..],
        ),
        ("lines", &["HANG one\n  two\n\nthree"]),
        ("long", &["HANG one\ntwo\nthree\nfour\nfive\nsix"]),
        ("long line", &[&words]),
        ("wrapped", &[&wrapped]),
        ("others", &["HANG a\tb 👩‍🚀 é e\u{301} ção 日本 ✅ ok 👍 end"]),
        ("shell", &["!sleep 30\necho 2\necho 3\necho 4\necho 5"]),
        ("command", &["/plain HANG 1\n2\n3\n4\n5"]),
        ("name alone", &["/hinted\n"]),
        ("tall", &[&tall]),
        ("steers", &["a steer\na b\nc\nd\ne", "one more"]),
    ] {
        assert!(only(name, texts), "{name}");
    }
}

// Prevents: a message with an emoji made of several, of which the terminal
// keeps a part, left there; or one the person added taken for the message's.
#[test]
fn an_emoji_may_show_in_part() {
    let drawn = |text: &str| {
        let rule = "─".repeat(200);
        let mut parser = vt100::Parser::new(50, 200, 0);
        parser.process(format!("{rule}\r\n❯ {text}\r\n{rule}\r\n").as_bytes());
        Draft::read(parser.screen()).unwrap()
    };
    let known = |shown: &str, text: &str| drawn(shown).keys(&[text.to_string()]).is_some();
    let sent = "see 👩‍🚀 and 👍🏽 at 9 🏳️‍🌈 end";
    assert!(known("see 👩 and 👍 at 9 🏳 end", sent));
    assert!(known("👍", "👍"));
    assert!(!known("see 👩 and 👍 at 8 🏳 end", sent));
    assert!(!known("see it 👍", "see it"));
    assert!(!known("👍", "👩‍🚀"));
}

// Prevents: words of the person's erased, for the Chat's message beside them.
#[test]
fn the_persons_words_are_theirs() {
    let see = "HANG see it";
    for name in ["behind", "around", "moved", "empty", "queued", "words"] {
        assert!(!only(name, &[see]), "{name}");
    }
    let six = "HANG one\ntwo\nthree\nfour\nfive\nsix";
    assert!(!only("behind long", &[six]));
    // A paste of theirs, with another number of lines or from a short message.
    assert!(!only("lines", &[six]));
    assert!(!only("long", &["five\nor\nsix"]));
    assert!(!only("long line", &["a line"]));
    // Two in the prompt, and one was the Chat's.
    assert!(!only("steers", &["one more"]));
    assert!(!only("steers", &["a steer\na b\nc\nd\ne"]));
    assert!(!only(
        "steers",
        &["first", "a steer\na b\nc\nd\ne", "one more"]
    ));
    // A tall one that ends otherwise.
    assert!(!only("tall", &[&format!("{}0", tall())]));
    assert!(!only(
        "shell",
        &["sleep 30\necho 2\necho 3\necho 4\necho 5"]
    ));
}

// Prevents: a dialog's frame read as the prompt, whose keys would go to it.
#[test]
fn a_dialog_is_no_prompt() {
    let rule = "─".repeat(200);
    for body in [
        " Bash command\r\n ❯ 1. Yes\r\n   2. No",
        "  HANG see it",
        "1. Yes",
    ] {
        let mut parser = vt100::Parser::new(50, 200, 0);
        parser.process(format!("{rule}\r\n{body}\r\n{rule}\r\n").as_bytes());
        assert_eq!(Draft::read(parser.screen()), None, "{body}");
    }
    let mut parser = vt100::Parser::new(50, 200, 0);
    parser.process(b"nothing yet");
    assert_eq!(Draft::read(parser.screen()), None);
}

// Prevents: the Backspaces of a long paste taking what the person wrote
// before it, where one takes it all.
#[test]
fn a_stopped_paste_goes_alone() {
    let keys = |name: &str, text: &str| {
        let parser = shown(name);
        Draft::read(parser.screen()).unwrap().keys_behind(text)
    };
    assert_eq!(keys("long", "HANG one\ntwo\nthree\nfour\nfive\nsix"), 1);
    assert_eq!(keys("behind", " and more"), 9);
    assert_eq!(keys("empty", "olá\nok\t"), 14);
}

fn line(kind: &str, text: &str) -> Value {
    json!({ "type": kind, "message": { "role": kind, "content": text } })
}

fn after(typed: Option<&str>, entries: &[Value]) -> Option<Typed> {
    let mut s = Sess::new("s1", "/work");
    s.typed = typed.map(Typed::new);
    for text in ["one", "two\n2\n3\n4"] {
        s.steers.push(Steer {
            entry_id: text.into(),
            turn_id: "t1".into(),
            text: Some(text.replace('\n', " ")),
            held: false,
        });
    }
    for entry in entries {
        follow(&mut s, entry);
    }
    s.typed
}

// Prevents: a message Claude Code kept waited for in its prompt, where the
// person may have written the same; or one it put back forgotten.
#[tokio::test]
async fn the_transcript_says_what_is_kept() {
    let ours = line("user", "look at it");
    let interrupted = line("user", "[Request interrupted by user]");
    let done = json!({ "type": "system", "subtype": "turn_duration" });
    let reply = line("assistant", "ok");
    let kept = |typed: &str, entries: &[&Value]| {
        let entries: Vec<Value> = entries.iter().map(|entry| (*entry).clone()).collect();
        after(Some(typed), &entries).is_none()
    };
    for end in [&interrupted, &done, &reply] {
        assert!(kept("look at it", &[&ours, end]), "{end}");
        // About what ran before it.
        assert!(!kept("look at it", &[end]), "{end}");
        assert!(!kept("look at it", &[end, &ours]), "{end}");
    }
    // What Claude Code writes on its own says nothing of it.
    let mut meta = line("user", "<system-reminder>");
    meta["isMeta"] = json!(true);
    let mut aside = reply.clone();
    aside["isSidechain"] = json!(true);
    let retry = json!({ "type": "system", "subtype": "api_error" });
    let ended = line("user", "<task-notification>");
    assert!(!kept("look at it", &[&ours, &meta, &aside, &retry]));
    assert!(!kept("look at it", &[&ours, &ended, &reply, &done]));
    // Another prompt: the person sent what stood there, or one from before.
    let theirs = line("user", "look at it, please");
    assert!(kept("look at it", &[&ours, &theirs]));
    assert!(!kept("look at it", &[&theirs, &reply]));

    let command = line("user", "<command-name>/plain</command-name>");
    let output = line("user", "<local-command-stdout>done</local-command-stdout>");
    assert!(!kept("/plain x", &[&command]));
    assert!(kept("/plain x", &[&command, &output]));
    assert!(kept("look at it", &[&ours, &command]));

    let ran = line("user", "<bash-input>git log</bash-input>");
    let printed = line(
        "user",
        "<bash-stdout>1</bash-stdout><bash-stderr></bash-stderr>",
    );
    assert!(kept("!git log", &[&ran, &printed, &reply]));
    assert!(!kept("!git status", &[&ran, &printed, &reply]));

    let long = "\n\n<pasted_content id=\"f292\">\n1\n2\n3\n4\n</pasted_content id=\"f292\">\n";
    assert!(!kept("1\n2\n3\n4", &[&line("user", long)]));
    assert!(kept("1\n2\n3\n4", &[&line("user", long), &reply]));
}

// Prevents: two messages sent into a turn, stopped once and again, glued to
// the next one.
#[tokio::test]
async fn what_ran_after_a_stop_is_followed_too() {
    let interrupted = line("user", "[Request interrupted by user]");
    let (one, two) = (
        line("user", "one"),
        line(
            "user",
            "<pasted_content id=\"c20a\">\ntwo\n2\n3\n4\n</pasted_content id=\"c20a\">",
        ),
    );
    let first = line("user", "first");
    let ran = [first, interrupted.clone(), one.clone(), two.clone()];
    let typed = after(Some("first"), &ran).unwrap();
    assert_eq!(typed.texts, ["one", "two\n2\n3\n4"]);
    assert!(typed.read);
    assert_eq!(
        after(None, std::slice::from_ref(&two)).unwrap().texts,
        ["two\n2\n3\n4"]
    );
    let ran = [one.clone(), line("assistant", "ok"), two];
    assert_eq!(after(None, &ran).unwrap().texts, ["two\n2\n3\n4"]);
    // With a line typed in the terminal among them.
    assert_eq!(after(None, &[line("user", "one\nand mine")]), None);
    assert_eq!(after(None, &[one, interrupted]), None);
}

/// A worker whose `claude attach` has Claude Code's prompt: `<root>/box` is
/// what stands in it, and `<root>/sent` what was sent, a line each. Escape puts
/// the last one back a moment later, with `<root>/more` behind it, or not at all
/// when `<root>/keeps` is there. `<root>/type` is typed by the person.
fn worker(root: &Path) -> Arc<Worker> {
    let script = format!(
        r#"#!/bin/bash
PATH=/usr/bin:/bin
cd '{root}'
case "$1" in
--bg) echo 'backgrounded · ab12cd34' ;;
agents) echo '[{{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"idle"}}]' ;;
attach)
  stty raw -echo min 0 time 1 2>/dev/null
  key() {{ k=$(dd bs=1 count=1 2>/dev/null; echo "$?."); case "$k" in *0.) k=${{k%0.}};; *) exit 0;; esac; }}
  rule=────────────────────────────────────────
  box=$(cat box 2>/dev/null); last=
  draw() {{
    mark='❯'; text=$box; foot='? for shortcuts'
    case "$text" in '!'*) mark='!'; text=${{text#!}}; foot='! for shell mode' ;; esac
    text=${{text//$'\n'/$'\r\n  '}}
    printf '%s' "$box" > box.new; mv box.new box
    printf '%s' $'\033[2J\033[H● done\r\n'"$rule"$'\r\n'"$mark $text"$'\r\n'"$rule"$'\r\n'"  $foot"
  }}
  printf '\033[?2004h'; draw
  while true; do
    key
    case "$k" in
    '') [ -e type ] && {{ box=$box$(cat type); rm type; draw; }}; continue ;;
    $'\177') case "$box" in *' lines]') box=${{box%\[*}} ;; *) box=${{box%?}} ;; esac ;;
    $'\r') printf '%s\n' "${{box//$'\n'/ / }}" >> sent; last=$box; box= ;;
    $'\033')
      key
      if [ "$k" = '[' ]; then
        while [ "$k" != '~' ]; do key; done
        paste=; until IFS= read -r -d $'\033' part; do paste=$paste$part; done
        paste=$paste$part; key
        ends=${{paste//[!$'\n']/}}
        [ ${{#ends}} -ge 3 ] && paste="[Pasted text #1 +${{#ends}} lines]"
        box=$box$paste
        while [ "$k" != '~' ]; do key; done
      elif [ -z "$box" ] && [ ! -e keeps ]; then
        sleep 0.4; box=$last$(cat more 2>/dev/null); last=
      fi ;;
    *) box=$box$k ;;
    esac
    draw
  done ;;
esac
"#,
        root = root.display()
    );
    let w = fake_worker_with(root, &script);
    w.with("c1", |s| s.cwd = root.display().to_string());
    w
}

struct Rig {
    root: std::path::PathBuf,
    w: Arc<Worker>,
    turns: usize,
    _dir: tempfile::TempDir,
}

impl Rig {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let w = worker(&root);
        Rig {
            root,
            w,
            turns: 0,
            _dir: dir,
        }
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.root.join(file)).unwrap_or_default()
    }

    async fn until(&self, what: &str, done: impl Fn(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(self) {
            let (sent, prompt) = (self.read("sent"), self.read("box"));
            assert!(
                Instant::now() < end,
                "{what}: sent {sent:?}, prompt {prompt:?}"
            );
            sleep_ms(20).await;
        }
    }

    /// Sends `message` from the Chat. Not waited for.
    async fn start(&mut self, message: &str) {
        self.turns += 1;
        let payload = json!({
            "session_id": "c1", "turn_id": format!("t{}", self.turns), "harness": "claude-code",
            "cwd": self.root, "message": { "role": "user", "content": message },
            "user_entry_id": format!("e{}", self.turns),
        });
        assert_eq!(self.w.on_turn(payload).await["accepted"], true);
    }

    async fn send(&mut self, message: &str) {
        let before = self.read("sent").lines().count();
        self.start(message).await;
        self.until("not sent", |rig| rig.read("sent").lines().count() > before)
            .await;
        // Its Enter is written before the turn knows it.
        self.until("not typed", |rig| {
            rig.w
                .with("c1", |s| s.turn.as_ref().is_some_and(|t| !t.untyped))
                == Some(true)
        })
        .await;
    }

    async fn stop(&self) {
        let payload = json!({ "session_id": "c1", "turn_id": format!("t{}", self.turns) });
        self.w.on_cancel(payload).await;
    }

    async fn stopped(&self) {
        self.until("still runs", |rig| {
            rig.w.with("c1", |s| s.turn.is_none()) == Some(true)
        })
        .await;
    }

    /// What Claude Code wrote since the worker last read, 120 bytes in.
    fn transcript(&self, entries: &[Value]) {
        let folder = self.root.join("slot/projects/-home-dev-app");
        std::fs::create_dir_all(&folder).unwrap();
        let mut lines = format!("{}\n", "x".repeat(119));
        for (at, entry) in entries.iter().enumerate() {
            let mut entry = entry.clone();
            entry["uuid"] = json!(format!("u{at}"));
            lines.push_str(&format!("{entry}\n"));
        }
        std::fs::write(folder.join("u1.jsonl"), lines).unwrap();
    }

    fn sent(&self) -> Vec<String> {
        self.read("sent").lines().map(str::to_string).collect()
    }
}

// Prevents: the message after a stopped one glued to it, whichever of the two
// is words, a command of Claude Code's or one for the shell.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_message_is_not_read_with_the_next() {
    let mut rig = Rig::new();
    let messages = [
        "Answer TEAL-FIRST.",
        "!sleep 30",
        "/plain a\nb",
        "and now?",
        "!ls",
        "/plain",
        "bye",
    ];
    for message in &messages[..6] {
        rig.send(message).await;
        rig.stop().await;
        rig.stopped().await;
        rig.until("left there", |rig| rig.read("box").is_empty())
            .await;
        assert_eq!(rig.w.with("c1", |s| s.typed.clone()), Some(None));
    }
    rig.send(messages[6]).await;
    let sent = [
        "Answer TEAL-FIRST.",
        "!sleep 30",
        "/plain a / b",
        "and now?",
        "!ls",
        "/plain / ",
        "bye",
    ];
    assert_eq!(rig.sent(), sent);
    // Nor on the disk: the next worker would look for it.
    rig.w.save_now().await.unwrap();
    let saved = std::fs::read_to_string(rig.w.config.state_file()).unwrap();
    assert!(!saved.contains("sleep 30"), "{saved}");
}

// Prevents: the next message typed before the stopped one is back, and glued
// to it a moment later; or a second Stop leaving it there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_right_after_the_stop_waits_for_it() {
    let mut rig = Rig::new();
    rig.send("first").await;
    rig.stop().await;
    rig.send("second").await;
    assert_eq!(rig.sent(), ["first", "second"]);
    rig.stop().await;
    rig.stop().await;
    rig.send("third").await;
    assert_eq!(rig.sent(), ["first", "second", "third"]);
}

// Prevents: a long one, which is back as `[Pasted text …]`, left there; or what
// the person wrote before it erased, when it is stopped before its Enter.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_message_goes_as_the_paste_it_is() {
    let mut rig = Rig::new();
    let long = "one\ntwo\nthree\nfour\nfive";
    rig.send(long).await;
    rig.stop().await;
    rig.stopped().await;
    rig.until("left there", |rig| rig.read("box").is_empty())
        .await;
    rig.send("second").await;
    assert_eq!(rig.sent(), ["[Pasted text #1 +4 lines]", "second"]);
    rig.w.end_turn("c1", "completed", json!({}), false).await;

    std::fs::write(rig.root.join("type"), "mine: ").unwrap();
    rig.until("not written", |rig| rig.read("box") == "mine: ")
        .await;
    let pane = rig.w.pane("c1").unwrap();
    assert!(!pane.paste_and_enter(long, || true).await.unwrap());
    rig.until("not erased", |rig| !rig.read("box").ends_with("lines]"))
        .await;
    sleep_ms(300).await;
    assert_eq!(rig.read("box"), "mine: ");
    assert_eq!(rig.sent().len(), 2);
}

// Prevents: a Stop that waited for a held message's dialog to go leaving the
// message in the prompt, its turn over long before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_pressed_later_takes_it_back_too() {
    let mut rig = Rig::new();
    rig.send("first").await;
    rig.w.end_turn("c1", "cancelled", json!({}), false).await;
    rig.w.with("c1", |s| {
        s.stop_owed = Some(crate::cli::message::Owed::now(s))
    });
    let pane = rig.w.pane("c1").unwrap();
    let busy = "✻ Working… (12s · esc to interrupt)\n────\n❯ \n────\n";
    for _ in 0..2 {
        rig.w.stop_owed("c1", &pane, busy, false).await;
    }
    rig.until("not back", |rig| rig.read("box") == "first")
        .await;
    rig.w.terminal_tick().await;
    rig.until("left there", |rig| rig.read("box").is_empty())
        .await;
}

// Prevents: what the person wrote in the terminal erased with the message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_beside_it_stay() {
    let mut rig = Rig::new();
    std::fs::write(rig.root.join("more"), " and mine").unwrap();
    rig.send("first").await;
    rig.stop().await;
    rig.stopped().await;
    assert_eq!(rig.read("box"), "first and mine");
    rig.send(" second").await;
    assert_eq!(rig.sent()[1], "first and mine second");
}

// Prevents: the same words, written by the person where Claude Code kept the
// message, erased.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_claude_code_kept_is_not_erased() {
    let mut rig = Rig::new();
    std::fs::write(rig.root.join("keeps"), "").unwrap();
    rig.send("first").await;
    rig.stop().await;
    let lines = [
        line("user", "first"),
        line("user", "[Request interrupted by user]"),
    ];
    std::fs::write(rig.root.join("type"), "first").unwrap();
    rig.until("not written", |rig| rig.read("box") == "first")
        .await;
    rig.transcript(&lines);
    rig.stopped().await;
    sleep_ms(500).await;
    assert_eq!(rig.read("box"), "first");
    assert_eq!(rig.w.with("c1", |s| s.typed.clone()), Some(None));
}

// Prevents: the text gone from under whoever pressed Escape in the terminal to
// change it; or the Chat's next message glued to it when they left it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_escape_in_the_terminal_leaves_it_until_the_next_message() {
    let mut rig = Rig::new();
    rig.send("first").await;
    let pane = rig.w.pane("c1").unwrap();
    pane.write(b"\x1b").unwrap();
    rig.until("not back", |rig| rig.read("box") == "first")
        .await;
    assert!(!rig.w.take_back("c1", &pane, true).await);
    assert_eq!(rig.read("box"), "first");
    rig.w.end_turn("c1", "completed", json!({}), false).await;
    rig.send("second").await;
    assert_eq!(rig.sent(), ["first", "second"]);

    // For the Chat the turn still runs: its next message goes into it.
    pane.write(b"\x1b").unwrap();
    rig.until("not back", |rig| rig.read("box") == "second")
        .await;
    rig.w.mark_resumed();
    rig.w
        .with("c1", |s| s.turn.as_mut().unwrap().prompt_seen = true);
    let sent = json!({
        "session_id": "c1", "turn_id": "t2", "user_entry_id": "e3",
        "message": { "role": "user", "content": "third" },
    });
    assert_eq!(rig.w.on_steer(sent).await["accepted"], true);
    rig.until("not sent", |rig| rig.sent().len() == 3).await;
    assert_eq!(rig.sent()[2], "third");
}

// Prevents: a worker that started again between the Stop and the next message
// not knowing what stands in the prompt.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_that_started_again_knows_it() {
    let mut rig = Rig::new();
    rig.send("first").await;
    rig.w.save_now().await.unwrap();
    // It went away right after the Stop.
    std::fs::write(rig.root.join("box"), "first").unwrap();
    let again = worker(&rig.root);
    again.load_state().await;
    assert_eq!(
        again.with("c1", |s| s.typed.clone()).flatten(),
        Some(Typed::new("first"))
    );
    rig.w.pane("c1").unwrap().close();
    rig.w = again;
    rig.send("second").await;
    assert_eq!(rig.sent(), ["first", "second"]);
    rig.w.save_now().await.unwrap();

    // Answered while the worker was away.
    for (entry, left) in [("third", Some("second")), ("second", None)] {
        rig.transcript(&[line("user", entry), line("assistant", "ok")]);
        let again = worker(&rig.root);
        again.load_state().await;
        let typed = again.with("c1", |s| s.typed.clone()).flatten();
        assert_eq!(typed.map(|t| t.texts.concat()).as_deref(), left, "{entry}");
    }
}
