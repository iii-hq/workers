use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::json;

use super::*;
use crate::cli::earlier::{self, Owed, RENDER_FN};
use crate::cli::owner::tests::fake_worker_with;
use crate::cli::sess::Steer;
use crate::cli::worker::tests_support::{calls, record_calls, reply};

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

fn find(name: &str, texts: &[&str], pasted: Option<u32>) -> Option<Found> {
    let texts: Vec<String> = texts.iter().map(|text| text.to_string()).collect();
    let draft = Draft::read(shown(name).screen()).expect(name);
    draft.find(&texts, pasted)
}

/// Whether `texts` are all that stands in the prompt `name`.
fn only(name: &str, texts: &[&str]) -> bool {
    find(name, texts, None).is_some()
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
        ("others", &["HANG a\tb 👩‍🚀 é e\u{301} ção 日本 ✅ ok 👍🏽 end"]),
        ("shell", &["!sleep 30\necho 2\necho 3\necho 4\necho 5"]),
        ("command", &["/plain HANG 1\n2\n3\n4\n5"]),
        ("name alone", &["/hinted\n"]),
        ("tall", &[&tall]),
        ("steers", &["a steer\na b\nc\nd\ne", "one more"]),
    ] {
        assert!(only(name, texts), "{name}");
    }
}

// Prevents: the person's own paste erased for the Chat's, which had as many
// lines. Each was typed as the paste one number before.
#[test]
fn a_paste_is_known_by_its_number() {
    let six = "HANG one\ntwo\nthree\nfour\nfive\nsix";
    let steers = ["a steer\na b\nc\nd\ne", "one more"];
    for (name, texts, last) in [("long", &[six][..], 3), ("steers", &steers, 10)] {
        let sure = |pasted| find(name, texts, pasted).map(|found| found.sure);
        assert_eq!(sure(Some(last)), Some(true), "{name}");
        assert_eq!(sure(Some(last - 1)), None, "{name}");
        assert_eq!(sure(Some(last + 1)), None, "{name}");
        assert_eq!(sure(None), Some(false), "{name}");
    }
    // Of a tall one only the end shows.
    let sure = |name, text: &str| find(name, &[text], None).map(|found| found.sure);
    assert_eq!(sure("tall", &tall()), Some(false));
    assert_eq!(sure("command", "/plain HANG 1\n2\n3\n4\n5"), Some(true));
}

// Prevents: the person's words, or a paste of theirs, sent for the Chat's
// message that they end like; or the message itself taken for theirs.
#[test]
fn what_the_person_wrote_instead_is_known() {
    let draft = |text: &str| Draft {
        text: text.into(),
        cut: false,
        moved: false,
    };
    let (ours, theirs) = ("[Pastedtext#4+4lines]", "[Pastedtext#5+4lines]");
    for (stands, text, shown, others) in [
        (ours, "1\n2\n3\n4\n5", Some(ours), false),
        (theirs, "1\n2\n3\n4\n5", Some(ours), true),
        // Not drawn before the dialog.
        (ours, "1\n2\n3\n4\n5", None, false),
        ("mine:ok", "ok", Some("mine:ok"), false),
        ("notok", "ok", Some("ok"), true),
        ("andth", "ok", None, true),
        ("", "ok", Some("ok"), false),
    ] {
        let shown = shown.map(draft);
        let said = draft(stands).is_others(text, shown.as_ref());
        assert_eq!(said, others, "{stands} {text:?} {shown:?}");
    }
}

// Prevents: a message with an emoji made of several, of which the terminal
// keeps the first, left there; or one the person added taken for its rest.
// As 2.1.339 and 2.1.358 drew them.
#[test]
fn an_emoji_made_of_several_shows_its_first() {
    let known = |shown: &str, text: &str| {
        let rule = "─".repeat(200);
        let mut parser = vt100::Parser::new(50, 200, 0);
        parser.process(format!("{rule}\r\n❯ {shown}\r\n{rule}\r\n").as_bytes());
        let draft = Draft::read(parser.screen()).unwrap();
        draft.find(&[text.to_string()], None).is_some()
    };
    for (shown, text) in [
        ("see 👩 end", "see 👩‍🚀 end"),
        ("👩", "👩‍🚀"),
        ("👍 a", "👍🏽 a"),
        ("🏳 b", "🏳️‍🌈 b"),
        ("👨 c", "👨‍👩‍👧‍👦 c"),
        ("👩 d", "👩‍❤️‍👩 d"),
        ("🇧🇷 e", "🇧🇷 e"),
        ("1\u{20e3} f", "1️⃣ f"),
        ("❤ ☺h ✅", "❤ ☺️h ✅"),
        ("🧑🧑 i", "🧑🏽‍💻🧑🏽‍💻 i"),
        ("👩🚀 j", "👩‍🚀🚀 j"),
        ("क्ष k", "क्‍ष k"),
    ] {
        assert!(known(shown, text), "{text}");
    }
    for (shown, text) in [
        ("ok 👍🚀", "ok 👍"),
        ("see 👩🚀", "see 👩‍🚀"),
        ("see it 👍", "see it"),
        ("👍", "👩‍🚀"),
        ("see end", "see 👩‍🚀 end"),
    ] {
        assert!(!known(shown, text), "{shown}");
    }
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
    for text in ["one", "two\n2\n3\n4", "one", "<pasted_content>"] {
        s.steers.push(Steer {
            entry_id: text.into(),
            turn_id: "t1".into(),
            text: Some(text.replace('\n', " ")),
            typed: Some(text.into()),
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
    // The same words twice are two of them.
    let ran = [one.clone(), one.clone()];
    assert_eq!(after(None, &ran).unwrap().texts, ["one", "one"]);
    // Claude Code writes the person's own tags in another form.
    let tag = after(None, &[line("user", "<\\pasted_content>")]).unwrap();
    assert_eq!(tag.texts, ["<pasted_content>"]);
    // With a line typed in the terminal among them.
    assert_eq!(after(None, &[line("user", "one\nand mine")]), None);
    assert_eq!(after(None, &[one, interrupted]), None);
}

/// A worker whose `claude attach` has Claude Code's prompt: `<root>/box` is
/// what stands in it, and `<root>/sent` what was sent, a line each. Escape puts
/// the last one back a moment later, with `<root>/more` behind it, or not at all
/// when `<root>/keeps` is there. `<root>/type` is typed by the person. While
/// `<root>/dialog` is there, that dialog has the keys unless words stand in the
/// prompt, and with `<root>/hides` then too; what they chose in it is in
/// `<root>/answered`. `<root>/next` becomes it with the next paste. With
/// `<root>/late` the prompt is drawn a moment after the dialog went, with
/// `<root>/slow` what was erased stays drawn until something else is typed.
fn worker(root: &Path) -> Arc<Worker> {
    let script = format!(
        r#"#!/bin/bash
PATH=/usr/bin:/bin
cd '{root}'
case "$1" in
--bg | --resume) rm -f gone; echo 'backgrounded · ab12cd34' ;;
agents) [ -e gone ] && echo '[]' || echo '[{{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"idle"}}]' ;;
attach)
  stty raw -echo 2>/dev/null; exec < <(exec cat)
  key() {{ k=; IFS= read -r -N1 -t $1 k; [ $? != 1 ] || exit 0; }}
  asks() {{ [ -e dialog ] && {{ [ -z "$box" ] || [ -e hides ]; }}; }}
  answer() {{ echo "$1" >> answered; rm dialog; }}
  rule=────────────────────────────────────────
  box=$(cat box 2>/dev/null); last=; n=0
  draw() {{
    mark='❯'; text=$box; foot='? for shortcuts'
    case "$text" in '!'*) mark='!'; text=${{text#!}}; foot='! for shell mode' ;; esac
    text=${{text//$'\n'/$'\r\n  '}}
    printf '%s' "$box" > box.new; mv box.new box
    gone=$over; asks && over=1 || over=
    [ -z "$over" ] || {{ printf '%s' $'\033[2J\033[H'"$(<dialog)"; return; }}
    [ -z "$gone" ] || [ ! -e late ] || {{ printf '\033[2J\033[H❯ first'; sleep 0.4; }}
    printf '%s' $'\033[2J\033[H● done\r\n'"$rule"$'\r\n'"$mark $text"$'\r\n'"$rule"$'\r\n'"  $foot"
  }}
  printf '\033[?2004h'; draw
  while true; do
    key 0.1
    case "$k" in
    '')
      if [ -e type ]; then box=$box$(cat type); rm type; draw
      elif asks; then [ -n "$over" ] || draw
      else [ -z "$over" ] || draw; fi
      continue ;;
    $'\177')
      case "$box" in *' lines]') box=${{box%\[*}} ;; *) box=${{box%?}} ;; esac
      [ ! -e slow ] || {{ printf '%s' "$box" > box.new; mv box.new box; continue; }} ;;
    $'\r') if asks; then answer yes; elif [ -n "$box" ]; then last=$box; box=; draw; printf '%s\n' "${{last//$'\n'/ / }}" >> sent; fi ;;
    $'\033')
      key 0.5
      if [ "$k" = '[' ]; then
        while [ "$k" != '~' ]; do key 5; done
        IFS= read -r -d $'\033' paste || exit 0
        ends=${{paste//[!$'\n']/}}
        [ ${{#ends}} -ge 3 ] && n=$((n+1)) && paste="[Pasted text #$n +${{#ends}} lines]"
        box=$box$paste
        k=; while [ "$k" != '~' ]; do key 5; done
        [ ! -e next ] || mv next dialog
      elif asks; then answer no
      elif [ -z "$box" ] && [ ! -e keeps ]; then
        case "$last" in '[Pasted'*) n=$((n+1)); last="[Pasted text #$n +${{last#*+}}" ;; esac
        box=$last$(cat more 2>/dev/null); last=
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

/// Five lines, whose Enter leaves the time to draw them.
fn long() -> String {
    format!("one\ntwo\nthree\nfour\n{}", "five ".repeat(2_000))
}

fn prompt_is(pane: &Pane, text: &str) -> bool {
    pane.draft().is_some_and(|draft| draft.text == text)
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

    /// Claude Code asks for a permission, as 2.1.358 drew it.
    fn ask(&self) {
        let screens =
            include_str!("../../../tests/fixtures/permission/claude-2.1.358-over-the-prompt.txt");
        let (_, screen) = screens.split_once("=== the keys\n").unwrap();
        self.show(screen.split("=== ").next().unwrap());
    }

    /// Claude Code draws `screen` over its prompt, or at the next key when
    /// another is there.
    fn show(&self, screen: &str) {
        let screen = screen.trim_end().replace('\n', "\r\n");
        std::fs::write(self.root.join("dialog.new"), screen).unwrap();
        std::fs::rename(self.root.join("dialog.new"), self.root.join("dialog")).unwrap();
    }

    /// Sends `message`, whose turn ends. Nothing says that it was read.
    async fn sent_and_over(&mut self, message: &str) {
        self.send(message).await;
        self.w.end_turn("c1", "completed", json!({}), false).await;
        assert_eq!(self.w.with("c1", |s| s.typed.is_some()), Some(true));
    }

    async fn drawn(&self, text: &str) {
        let pane = self.w.pane("c1").unwrap();
        self.until("not drawn", |_| prompt_is(&pane, text)).await;
    }

    /// What happens once the next message's turn has looked at the prompt, and
    /// before it looks again: the harness is asked there for what came before.
    fn between_the_looks(&self, happens: impl Fn(&Worker) + Send + Sync + 'static) {
        record_calls(&self.w);
        let w = Arc::downgrade(&self.w);
        reply(&self.w, RENDER_FN, move |_| {
            happens(&w.upgrade().unwrap());
            Value::Null
        });
        self.w.with("c1", |s| s.earlier = Some(Owed::default()));
    }

    /// "first" is back in the prompt, over a dialog the message "second" waits
    /// for. Erased, the dialog has the keys again, unless "second" was there
    /// before. It is sent either way, and nothing else is chosen.
    async fn put_back_over_the_dialog(&self) {
        self.until("waits for nothing", |rig| {
            rig.w
                .with("c1", |s| s.turn.as_ref().is_some_and(|t| t.dialog))
                == Some(true)
        })
        .await;
        std::fs::write(self.root.join("type"), "first").unwrap();
        self.until("not typed", |rig| rig.read("box") == "first")
            .await;
        self.until("not erased", |rig| rig.read("box") != "first")
            .await;
        sleep_ms(1_000).await;
        eprintln!("before the answer: sent {:?}", self.sent());
        assert_eq!(self.read("answered"), "");
        self.answered();
        self.until("not sent", |rig| rig.sent() == ["first", "second"])
            .await;
        assert_eq!(self.read("answered"), "");
    }

    /// The person answers it, in the Chat or in the terminal.
    fn answered(&self) {
        std::fs::remove_file(self.root.join("dialog")).unwrap();
    }

    /// Starts `begin` with a text so long that its Enter is more than a second
    /// away, and sends it from the terminal before that, with a permission
    /// asked for.
    async fn sent_by_hand(&mut self, begin: &str) {
        let before = self.sent().len();
        self.start(&format!("{begin}{}", "a line of it\n".repeat(1700)))
            .await;
        self.until("not pasted", |rig| rig.read("box").ends_with("lines]"))
            .await;
        self.ask();
        self.w.pane("c1").unwrap().write(b"\r").unwrap();
        self.until("not sent", |rig| rig.sent().len() > before)
            .await;
    }

    fn untyped(&self) -> bool {
        self.w
            .with("c1", |s| s.turn.as_ref().is_some_and(|t| t.untyped))
            == Some(true)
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

const EARLIER: &str = "<earlier_conversation>\nThe build is red.\n</earlier_conversation>";

/// A session that starts with something before it, and its first message,
/// `first`, which the transcript shows.
async fn first_of_a_session() -> Rig {
    let mut rig = Rig::new();
    record_calls(&rig.w);
    reply(&rig.w, RENDER_FN, move |_| json!({ "text": EARLIER }));
    rig.w.with("c1", |s| s.earlier = Some(Owed::default()));
    rig.send("first").await;
    rig.shows(&format!("{EARLIER}\n\nfirst"));
    rig
}

impl Rig {
    /// The transcript's next line is the person's message `text`.
    fn shows(&self, text: &str) {
        let line = line("user", text);
        self.w.with("c1", |s| {
            follow(s, &line);
            earlier::arrived(s);
        });
    }

    /// Claude goes on from it.
    fn answers(&self) {
        self.w.with("c1", |s| follow(s, &line("assistant", "ok")));
    }

    fn earlier(&self) -> Option<Owed> {
        self.w.with("c1", |s| s.earlier.clone()).flatten()
    }

    /// Whether each message sent brought what came before. `first` and that
    /// are five lines, and shown as a paste; `second` alone is not.
    fn brought(&self) -> Vec<bool> {
        let sent = self.sent();
        sent.iter()
            .map(|text| text.starts_with("[Pasted"))
            .collect()
    }
}

// Prevents: a new session that never hears what came before it, because its
// first message was stopped and Claude Code took it out with them; or one that
// hears it twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_came_before_goes_with_the_message_after_a_stopped_one() {
    // Once it is taken back, and right after the Stop.
    for waits in [true, false] {
        let mut rig = first_of_a_session().await;
        rig.stop().await;
        if waits {
            rig.stopped().await;
            rig.until("left there", |rig| rig.read("box").is_empty())
                .await;
        }
        rig.send("second").await;
        assert_eq!(rig.brought(), [true, true], "waits: {waits}");
        rig.shows(&format!("{EARLIER}\n\nsecond"));
        assert!(rig.earlier().is_some());
        rig.answers();
        assert_eq!(rig.earlier(), None, "waits: {waits}");
    }
}

// Prevents: the same after an Escape in the terminal, whatever the person does
// with the message that stands there then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_came_before_goes_with_the_message_after_an_escape_in_the_terminal() {
    for emptied in [false, true] {
        let mut rig = first_of_a_session().await;
        let pane = rig.w.pane("c1").unwrap();
        pane.write(b"\x1b").unwrap();
        rig.until("not back", |rig| rig.read("box").starts_with("[Pasted"))
            .await;
        if emptied {
            pane.write(&[0x7f; 2]).unwrap();
            rig.until("not empty", |rig| rig.read("box").is_empty())
                .await;
        }
        rig.w.with("c1", |s| s.turn = None);
        rig.send("second").await;
        assert_eq!(rig.brought(), [true, true], "emptied: {emptied}");
        rig.shows(&format!("{EARLIER}\n\nsecond"));
        rig.answers();
        assert_eq!(rig.earlier(), None, "emptied: {emptied}");
    }
}

// Prevents: what came before lost with a stopped message that is gone from the
// prompt, because one sent into the turn is answered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_sent_into_the_turn_does_not_stand_for_what_came_before() {
    let rig = first_of_a_session().await;
    rig.w.with("c1", |s| {
        s.steers.push(Steer {
            entry_id: "e2".into(),
            turn_id: "t1".into(),
            text: Some("one".into()),
            typed: Some("one".into()),
            held: false,
        })
    });
    rig.shows("one");
    rig.answers();
    assert_eq!(rig.earlier().map(|owed| owed.sent), Some(false));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_person_sends_instead_brings_it_or_not() {
    let after = |text: String| async move {
        let rig = first_of_a_session().await;
        rig.w.with("c1", stopped);
        rig.shows(&text);
        rig.answers();
        rig.earlier()
    };
    let owed = after("Something else.".into()).await.unwrap();
    assert_eq!((owed.before.as_deref(), owed.sent), (Some("e1"), false));
    assert_eq!(after(format!("{EARLIER}\n\nfirst, but better")).await, None);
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
    let long = &long();
    rig.send(long).await;
    rig.stop().await;
    rig.stopped().await;
    rig.until("left there", |rig| rig.read("box").is_empty())
        .await;
    // Nobody had the time to change it, also where its number is not known.
    rig.send(long).await;
    rig.w.with("c1", |s| s.pasted = None);
    rig.stop().await;
    rig.send("second").await;
    let pasted = ["[Pasted text #1 +4 lines]", "[Pasted text #3 +4 lines]"];
    assert_eq!(rig.sent(), [pasted[0], pasted[1], "second"]);
    rig.w.end_turn("c1", "completed", json!({}), false).await;

    std::fs::write(rig.root.join("type"), "mine: ").unwrap();
    rig.until("not written", |rig| rig.read("box") == "mine: ")
        .await;
    let pane = rig.w.pane("c1").unwrap();
    assert!(!pane.paste_and_enter(long, || true).await.unwrap());
    // Its number is taken all the same.
    let mut number = None;
    pane.note_paste(long, &mut number);
    assert_eq!(number, Some(5));
    rig.until("not erased", |rig| !rig.read("box").ends_with("lines]"))
        .await;
    sleep_ms(300).await;
    assert_eq!(rig.read("box"), "mine: ");
    assert_eq!(rig.sent().len(), 3);
}

// Prevents: the name of a command with long arguments, a paste of its own, left
// there when it is stopped before its Enter: Claude Code runs the next message
// as that command (2.1.358, each of six times).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_stopped_before_its_enter_goes_with_its_name() {
    let mut rig = Rig::new();
    rig.send("first").await;
    rig.w.end_turn("c1", "completed", json!({}), false).await;
    let pane = rig.w.pane("c1").unwrap();
    for (behind, theirs) in [(" ", ""), ("\n", ""), (" ", "mine: "), ("\n", "mine: ")] {
        let command = format!("/plain{behind}{}", long());
        if !theirs.is_empty() && rig.read("box").is_empty() {
            std::fs::write(rig.root.join("type"), theirs).unwrap();
            rig.until("not written", |rig| rig.read("box") == theirs)
                .await;
        }
        let entered = pane.paste_command_and_enter(&command, || true).await;
        assert_eq!(entered.unwrap(), crate::cli::pane::Entered::Stopped);
        rig.until("not erased", |rig| rig.read("box") == theirs)
            .await;
        sleep_ms(300).await;
        assert_eq!(rig.read("box"), theirs, "{behind:?}");

        // And one that waits under a dialog to be erased.
        let draft = |before: &str| Draft {
            text: format!("{before}/plain[Pastedtext#1+4lines]"),
            cut: false,
            moved: false,
        };
        let texts = [command];
        let found = draft("").find(&texts, None);
        assert!(found.unwrap().keys > "/plain ".len(), "{behind:?}");
        assert_eq!(draft("mine:").find(&texts, None), None);
    }
    assert_eq!(rig.sent(), ["first"]);
}

// Prevents: a permission given by the Enter of a long message, after the person
// sent or cleared it in the terminal and its dialog got the keys (2.1.358); or
// what they write there meanwhile sent by it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_enter_of_a_message_answers_no_dialog() {
    let mut rig = Rig::new();
    // Nor is it closed for the screen of a command.
    for begin in ["", "/plain "] {
        rig.sent_by_hand(begin).await;
        sleep_ms(2_500).await;
        assert_eq!(rig.read("answered"), "");
        assert!(rig.untyped());
        rig.answered();
        rig.until("still waits", |rig| !rig.untyped()).await;
        rig.w.end_turn("c1", "completed", json!({}), false).await;
    }

    rig.sent_by_hand("").await;
    sleep_ms(1_500).await;
    std::fs::write(rig.root.join("type"), "and th").unwrap();
    rig.until("still waits", |rig| !rig.untyped()).await;
    sleep_ms(300).await;
    assert_eq!(rig.read("box"), "and th");
    assert_eq!(rig.sent().len(), 3);
    assert_eq!(rig.read("answered"), "");
}

// Prevents: what the person writes while the Enter waits sent by it, when the
// dialog they answer came after a held message's, which has the text under it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dialog_after_a_held_message_keeps_the_enter_from_their_words() {
    let mut rig = Rig::new();
    rig.sent_by_hand("").await;
    let pane = rig.w.pane("c1").unwrap();
    rig.show(include_str!(
        "../../../tests/fixtures/held/claude-2.1.357-short.txt"
    ));
    pane.write(b"\x7f").unwrap();
    rig.until("not held", |_| crate::cli::held::shows(&pane.screen()))
        .await;
    sleep_ms(2_000).await;
    assert!(rig.untyped());
    rig.ask();
    pane.write(b"\x7f").unwrap();
    rig.until("not asked", |_| pane.screen().contains("tab to amend"))
        .await;
    sleep_ms(1_000).await;
    std::fs::write(rig.root.join("type"), "and th").unwrap();
    rig.until("still waits", |rig| !rig.untyped()).await;
    sleep_ms(300).await;
    assert_eq!(rig.read("box"), "and th");
    assert_eq!(rig.sent().len(), 1);
    assert_eq!(rig.read("answered"), "");
}

// Prevents: a long message left in the prompt without its Enter, taken for a
// paste of the person's, once a dialog that hid it went: also one that came
// before the message was drawn, and with a paste of theirs before it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_message_under_a_dialog_is_sent_after_it() {
    let hidden = async |at_once: bool, before: &str| {
        let mut rig = Rig::new();
        std::fs::write(rig.root.join("hides"), "").unwrap();
        std::fs::write(rig.root.join("box"), before).unwrap();
        if at_once {
            rig.ask();
            std::fs::rename(rig.root.join("dialog"), rig.root.join("next")).unwrap();
        }
        // Its Enter is more than a second away.
        rig.start(&"a line of it\n".repeat(1700)).await;
        let all = format!("{before}[Pasted text #1 +1700 lines]");
        rig.until("not pasted", |rig| rig.read("box") == all).await;
        if !at_once {
            sleep_ms(400).await;
            rig.ask();
        }
        sleep_ms(2_000).await;
        assert!(rig.untyped());
        rig.answered();
        rig.until("not sent", |rig| rig.sent() == [all.as_str()])
            .await;
        assert_eq!(rig.read("answered"), "");
    };
    tokio::join!(
        hidden(false, ""),
        hidden(true, ""),
        hidden(true, "[Pasted text #0 +1700 lines]")
    );
}

// Prevents: a dialog, or a screen they opened, closed as the command's, when
// the person sent or cleared it themselves and wrote on; or its turn that never
// ends then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_without_our_enter_has_no_screen_to_close() {
    let mut rig = Rig::new();
    rig.sent_by_hand("/plain ").await;
    sleep_ms(1_500).await;
    std::fs::write(rig.root.join("type"), "and th").unwrap();
    rig.until("still waits", |rig| !rig.untyped()).await;
    let pane = rig.w.pane("c1").unwrap();
    pane.write(&[0x7f; 6]).unwrap();
    rig.until("not asked", |_| pane.screen().contains("tab to amend"))
        .await;
    sleep_ms(2_000).await;
    assert_eq!(rig.read("answered"), "", "the permission's");
    rig.show("● done\n▔▔▔▔▔▔▔▔▔▔▔▔\n  Status   Config\n\n  Model: Opus\n\n  esc to close");
    pane.write(b"\x7f").unwrap();
    rig.until("not opened", |_| pane.screen().contains("esc to close"))
        .await;
    sleep_ms(2_000).await;
    assert_eq!(rig.read("answered"), "", "their screen");
    assert!(!rig.untyped() && rig.w.with("c1", |s| s.turn.is_some()) == Some(true));
    rig.answered();
    rig.stopped().await;
}

// Prevents: the turn of a message the person cleared before its Enter, to write
// their own, running for good with nothing said in the Chat, also when their
// words read like a dialog's; or one that Claude Code took said to be lost; or
// a paste of theirs, with as many lines, sent for it, also when the prompt is
// drawn after the dialog went.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_cleared_before_its_enter_ends_its_turn() {
    let cleared = async |taken: bool, theirs: &str, left: &str| {
        let mut rig = Rig::new();
        std::fs::write(rig.root.join("late"), "").unwrap();
        crate::cli::worker::tests_support::record_calls(&rig.w);
        rig.start(&long()).await;
        rig.until("not pasted", |rig| rig.read("box").ends_with("lines]"))
            .await;
        sleep_ms(200).await;
        rig.ask();
        let pane = rig.w.pane("c1").unwrap();
        pane.write(b"\x7f").unwrap();
        rig.until("not asked", |_| pane.screen().contains("tab to amend"))
            .await;
        sleep_ms(2_000).await;
        pane.write(format!("\x1b[200~{theirs}\x1b[201~").as_bytes())
            .unwrap();
        rig.until("still waits", |rig| !rig.untyped()).await;
        rig.w
            .with("c1", |s| s.turn.as_mut().unwrap().prompt_seen = taken);
        sleep_ms(9_000).await;
        assert_eq!((rig.read("box").as_str(), rig.sent().len()), (left, 0));
        assert_eq!(rig.read("answered"), "");
        let said = crate::cli::worker::tests_support::notices(&rig.w);
        (
            rig.w.with("c1", |s| s.turn.is_some()) == Some(true),
            said.iter().any(|said| said == crate::cli::steer::LOST),
        )
    };
    let words = "Do you want coffee?";
    let (lost, taken) = tokio::join!(
        cleared(false, words, words),
        cleared(true, "1\n2\n3\n4\n5", "[Pasted text #2 +4 lines]")
    );
    assert_eq!(lost, (false, true), "runs, said lost");
    assert_eq!(taken, (true, false), "runs, said lost");
}

// Prevents: a permission that other work asks for right after a command's Enter
// declined as the command's screen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_permission_is_no_screen_of_a_command() {
    let mut rig = Rig::new();
    rig.send("/plain").await;
    rig.ask();
    sleep_ms(2_500).await;
    assert_eq!(rig.read("answered"), "");
    rig.answered();
    rig.stopped().await;
}

// Prevents: a message typed into a dialog that opened just before it, where a
// question takes it for its answer; or one that waits on after a Stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_waits_for_the_dialog_before_it() {
    let mut rig = Rig::new();
    rig.send("first").await;
    let pane = rig.w.pane("c1").unwrap();
    rig.ask();
    rig.until("not drawn", |_| pane.screen().contains("esc to cancel"))
        .await;
    assert!(!pane.paste_and_enter("stopped", || true).await.unwrap());
    let typing = tokio::spawn({
        let pane = pane.clone();
        async move { pane.paste_and_enter("second", || false).await }
    });
    sleep_ms(1_000).await;
    assert!(!typing.is_finished());
    assert_eq!((rig.read("box"), rig.read("answered")), Default::default());
    rig.answered();
    assert!(typing.await.unwrap().unwrap());
    rig.until("not sent", |rig| rig.sent() == ["first", "second"])
        .await;
}

// Prevents: what the person wrote once they answered a dialog sent by the Enter
// of a message that waited for it, also when the prompt is drawn after the
// dialog went; or that message lost with nothing said, or said to be sent again
// when it still waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_waited_is_not_typed_behind_their_words() {
    use crate::cli::worker::tests_support::{calls, notices, record_calls};
    let mut rig = Rig::new();
    std::fs::write(rig.root.join("late"), "").unwrap();
    rig.send("first").await;
    rig.w.end_turn("c1", "completed", json!({}), false).await;
    let pane = rig.w.pane("c1").unwrap();
    let root = rig.root.clone();
    let writes = async || {
        sleep_ms(1_000).await;
        std::fs::write(root.join("type"), "and th").unwrap();
    };
    let message = json!({ "role": "user", "content": "second" });
    let steer = || Steer {
        entry_id: "e9".into(),
        turn_id: "t9".into(),
        text: None,
        typed: None,
        held: false,
    };
    // One that waited behind the dialog's card, which went with their words.
    let behind = async |rig: &Rig, tries: u8| {
        writes().await;
        // To its last row: it is looked at twice, and not again.
        rig.until("not drawn", |_| pane.screen().contains("? for shortcuts"))
            .await;
        rig.w.with("c1", |s| {
            let mut turn = crate::cli::sess::Turn::new("t8", now_ms());
            turn.behind = true;
            s.turn = Some(turn);
            let waits = json!({ "message": message, "entry": "e8", "tries": tries });
            s.behind.push(serde_json::from_value(waits).unwrap());
        });
        for _ in 0..2 {
            rig.w.behind_tick("c1").await;
        }
    };
    let again = [crate::cli::turns::THEIR_WORDS];
    for way in [
        "pasted",
        "steered",
        "a turn's",
        "behind",
        "behind, given up",
        "behind, steered",
    ] {
        // Each for its own wait, not for the words that kept the one before.
        pane.write(&[0x7f; 6]).unwrap();
        rig.until("not cleared", |_| {
            pane.draft().is_some_and(|d| d.is_empty())
        })
        .await;
        assert!(!pane.keeps_words(false).unwrap());
        rig.ask();
        rig.until("not asked", |_| pane.screen().contains("tab to amend"))
            .await;
        record_calls(&rig.w);
        match way {
            "pasted" => {
                let typing = pane.paste_and_enter("second", || false);
                assert!(!tokio::join!(typing, writes()).0.unwrap());
            }
            "steered" => {
                rig.w.with("c1", |s| s.steers.push(steer()));
                let typing = rig.w.type_steer("c1", "e9", &message, |_| true, false);
                tokio::join!(typing, writes());
                assert_eq!(notices(&rig.w), again);
            }
            "a turn's" => {
                rig.start("second").await;
                writes().await;
                rig.stopped().await;
            }
            "behind" => {
                behind(&rig, 0).await;
                rig.stopped().await;
                // It waits on, for the next turn.
                assert_eq!(rig.w.forget_behind("c1", "over"), 1);
            }
            "behind, given up" => {
                behind(&rig, crate::cli::behind::TRIES - 1).await;
                rig.stopped().await;
                assert_eq!(rig.w.forget_behind("c1", "over"), 0);
            }
            _ => {
                // Into the work that another is on its way to.
                rig.w.with("c1", |s| s.steers.push(steer()));
                behind(&rig, 0).await;
                rig.until("not said", |rig| notices(&rig.w) == again).await;
                assert_eq!(rig.w.with("c1", |s| s.steers.len()), Some(1));
            }
        }
        sleep_ms(500).await;
        assert_eq!(rig.read("box"), "and th", "{way}");
        assert_eq!(rig.sent(), ["first"], "{way}");
        // What became of a message sent into the turn is told apart from its end.
        let (told, ends): (Vec<Value>, Vec<Value>) = calls(&rig.w)
            .into_iter()
            .filter(|(function, _)| function == "harness::turn::report")
            .map(|(_, report)| report)
            .partition(|report| report["kind"] == "progress");
        if way == "steered" {
            let lost: Vec<&Value> = told.iter().map(|report| &report["lost"]).collect();
            assert_eq!(lost, [&json!(["e9"])], "{way}");
        }
        let ends: Vec<Value> = ends
            .iter()
            .map(|end| json!([end["status"], end["undelivered"], end["reason"] == again[0]]))
            .collect();
        let wanted = match way {
            // The harness's retry hands it over again.
            "a turn's" => vec![json!(["failed", true, true])],
            "behind" => vec![json!(["failed", null, false])],
            "behind, given up" => vec![json!(["failed", null, true])],
            _ => vec![],
        };
        assert_eq!(ends, wanted, "{way}");
        rig.answered();
    }
    assert_eq!(rig.read("answered"), "");

    // What Claude Code put back there is the Chat's: it goes, and the next
    // message is typed.
    rig.ask();
    pane.write(&[0x7f; 6]).unwrap();
    rig.until("not asked", |_| pane.screen().contains("tab to amend"))
        .await;
    rig.w.with("c1", |s| (s.steers.clear(), s.turn = None));
    assert_eq!(rig.w.with("c1", |s| s.typed.is_some()), Some(true));
    rig.start("second").await;
    rig.put_back_over_the_dialog().await;
}

// Prevents: the next message that stays behind, when Claude Code puts the one
// before it back in its prompt: here before the worker looks there first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_put_back_before_the_first_look_goes() {
    let mut rig = Rig::new();
    rig.sent_and_over("first").await;
    std::fs::write(rig.root.join("type"), "first").unwrap();
    rig.drawn("first").await;
    rig.start("second").await;
    rig.until("not sent", |rig| rig.sent() == ["first", "second"])
        .await;
}

// Prevents: the same between its two looks, while the harness renders what
// came before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_put_back_between_the_looks_goes() {
    let mut rig = Rig::new();
    rig.sent_and_over("first").await;
    let (root, pane) = (rig.root.clone(), rig.w.pane("c1").unwrap());
    rig.between_the_looks(move |_| {
        std::fs::write(root.join("type"), "first").unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while !prompt_is(&pane, "first") {
            assert!(Instant::now() < end, "not drawn");
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    rig.start("second").await;
    rig.until("not sent", |rig| rig.sent() == ["first", "second"])
        .await;
}

// Prevents: what the first look erased taken for the person's words at the
// second, where it is still drawn, in a turn that waited for a dialog.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_put_back_and_still_drawn_is_not_theirs() {
    let mut rig = Rig::new();
    rig.sent_and_over("first").await;
    std::fs::write(rig.root.join("type"), "first").unwrap();
    rig.drawn("first").await;
    std::fs::write(rig.root.join("slow"), "").unwrap();
    let (root, pane) = (rig.root.clone(), rig.w.pane("c1").unwrap());
    rig.between_the_looks(move |w| {
        let end = Instant::now() + Duration::from_secs(10);
        while !std::fs::read(root.join("box")).unwrap().is_empty() {
            assert!(Instant::now() < end, "not erased");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(prompt_is(&pane, "first"));
        w.with("c1", |s| s.turn.as_mut().unwrap().dialog = true);
    });
    rig.start("second").await;
    rig.until("not sent", |rig| rig.sent() == ["first", "second"])
        .await;
}

// Prevents: the next message typed into a dialog that gets the keys back once
// what was put back over it is erased, or gone when the person answers it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_put_back_over_a_dialog_goes_and_the_next_waits_for_the_answer() {
    let mut rig = Rig::new();
    rig.sent_and_over("first").await;
    rig.ask();
    let pane = rig.w.pane("c1").unwrap();
    rig.until("not asked", |_| pane.screen().contains("tab to amend"))
        .await;
    rig.start("second").await;
    rig.put_back_over_the_dialog().await;
}

// Prevents: their words sent by the message behind one that was kept from them,
// queued or sent into the turn with it, which waited for no dialog itself, or
// typed by a worker that started again; or one kept from what they write later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_behind_one_kept_from_their_words_is_kept_too() {
    let mut rig = Rig::new();
    rig.send("first").await;
    rig.w.end_turn("c1", "completed", json!({}), false).await;
    let pane = rig.w.pane("c1").unwrap();
    rig.ask();
    rig.until("not asked", |_| pane.screen().contains("tab to amend"))
        .await;
    rig.start("second").await;
    sleep_ms(1_000).await;
    std::fs::write(rig.root.join("type"), "and th").unwrap();
    rig.stopped().await;
    rig.until("not on the disk", |rig| {
        let state = std::fs::read(rig.w.config.state_file()).unwrap();
        let state: Value = serde_json::from_slice(&state).unwrap();
        state["sessions"][0]["kept"] == true
    })
    .await;
    // The end of its turn starts the next one in the queue.
    rig.start("third").await;
    rig.stopped().await;
    assert_eq!((rig.read("box").as_str(), rig.sent().len()), ("and th", 1));
    let again = worker(&rig.root);
    again.load_state().await;
    pane.close();
    rig.w = again;
    rig.start("third").await;
    rig.stopped().await;
    assert_eq!((rig.read("box").as_str(), rig.sent().len()), ("and th", 1));
    let pane = rig.w.pane("c1").unwrap();

    // Gone, they are forgotten, and the next message goes as any other.
    rig.answered();
    pane.write(&[0x7f; 6]).unwrap();
    rig.until("not cleared", |_| {
        pane.draft().is_some_and(|d| d.is_empty())
    })
    .await;
    // No save is due by then, as when they clear them much later.
    rig.w.flush_state().await;
    rig.w.terminal_tick().await;
    // On the disk too: a worker that starts again would keep the next one.
    rig.until("still on the disk", |rig| {
        let state = std::fs::read(rig.w.config.state_file()).unwrap();
        let state: Value = serde_json::from_slice(&state).unwrap();
        state["sessions"][0]["kept"].is_null()
    })
    .await;
    std::fs::write(rig.root.join("type"), "mine: ").unwrap();
    rig.until("not written", |rig| rig.read("box") == "mine: ")
        .await;
    rig.send("fourth").await;
    assert_eq!(rig.sent(), ["first", "mine: fourth"]);

    // Two sent into its turn, and they clear the first before its Enter.
    crate::cli::worker::tests_support::record_calls(&rig.w);
    rig.w.mark_resumed();
    rig.w
        .with("c1", |s| s.turn.as_mut().unwrap().prompt_seen = true);
    for (entry, message) in [("e8", long()), ("e9", "last".into())] {
        let sent = json!({
            "session_id": "c1", "turn_id": "t5", "user_entry_id": entry,
            "message": { "role": "user", "content": message },
        });
        assert_eq!(rig.w.on_steer(sent).await["accepted"], true);
    }
    rig.until("not pasted", |rig| rig.read("box").ends_with("lines]"))
        .await;
    rig.ask();
    pane.write(b"\x7f").unwrap();
    rig.until("not asked", |_| pane.screen().contains("tab to amend"))
        .await;
    sleep_ms(2_000).await;
    std::fs::write(rig.root.join("type"), "and th").unwrap();
    let typing = rig.w.with("c1", |s| s.typing.clone()).unwrap();
    typing.push(Box::pin(async {})).await.unwrap();
    sleep_ms(500).await;
    assert_eq!((rig.read("box").as_str(), rig.sent().len()), ("and th", 2));
    let said = crate::cli::worker::tests_support::notices(&rig.w);
    assert_eq!(said, [crate::cli::turns::THEIR_WORDS]);
    assert_eq!(rig.read("answered"), "");
}

// Prevents: "did not reach it; send it again" said of a message that Claude
// Code took while its Enter waited for a dialog to go.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_taken_under_a_dialog_is_not_said_lost() {
    let mut rig = Rig::new();
    rig.send("first").await;
    rig.w.mark_resumed();
    rig.w
        .with("c1", |s| s.turn.as_mut().unwrap().prompt_seen = true);
    let long = "a line of it\n".repeat(1700);
    let sent = json!({
        "session_id": "c1", "turn_id": "t1", "user_entry_id": "e2",
        "message": { "role": "user", "content": long },
    });
    assert_eq!(rig.w.on_steer(sent).await["accepted"], true);
    rig.until("not pasted", |rig| rig.read("box").ends_with("lines]"))
        .await;
    rig.ask();
    rig.w.pane("c1").unwrap().write(b"\r").unwrap();
    sleep_ms(2_000).await;
    let taken = json!({ "type": "queued_command", "prompt": long });
    rig.w.on_queued_command("c1", &taken);
    assert_eq!(rig.w.with("c1", |s| s.steers.len()), Some(0));
    // What is typed next comes after it.
    let typing = rig.w.with("c1", |s| s.typing.clone()).unwrap();
    typing.push(Box::pin(async {})).await.unwrap();
    assert_eq!(rig.read("answered"), "");
    let said = crate::cli::worker::tests_support::notices(&rig.w);
    let lost = crate::cli::steer::LOST;
    assert!(!said.iter().any(|said| said == lost), "{said:?}");
}

// Prevents: a long paste of the person's, in the place of the Chat's message,
// erased for having as many lines.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paste_of_the_persons_stays() {
    let mut rig = Rig::new();
    let long = &long();
    for (theirs, known, left) in [
        (false, true, ""),
        (true, true, "[Pasted text #5 +4 lines]"),
        // Whose it is cannot be told.
        (false, false, "[Pasted text #7 +4 lines]"),
    ] {
        rig.send(long).await;
        rig.w.with("c1", |s| s.pasted = s.pasted.filter(|_| known));
        let pane = rig.w.pane("c1").unwrap();
        pane.write(b"\x1b").unwrap();
        rig.until("not back", |rig| rig.read("box").ends_with("lines]"))
            .await;
        if theirs {
            pane.write(b"\x7f\x1b[200~1\n2\n3\n4\n5\x1b[201~").unwrap();
            rig.until("not pasted", |rig| rig.read("box") == left).await;
        }
        rig.w.end_turn("c1", "completed", json!({}), false).await;
        rig.send("next").await;
        assert_eq!(rig.sent().last().unwrap(), &format!("{left}next"));
        rig.w.end_turn("c1", "completed", json!({}), false).await;
    }
}

// Prevents: what erases a message stopped before its Enter going to the next
// one, or the next one not known when it is back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_stopped_before_its_enter_leaves_the_next_alone() {
    let mut rig = Rig::new();
    rig.send("first").await;
    rig.w.end_turn("c1", "completed", json!({}), false).await;
    // Its Enter is more than a second away.
    let long = "a line of it\n".repeat(1700);
    rig.start(&long).await;
    rig.until("not pasted", |rig| rig.read("box").ends_with("lines]"))
        .await;
    let pane = rig.w.pane("c1").unwrap();
    assert!(!pane.erase(|| Some(1)).unwrap());
    rig.stop().await;
    rig.send("second").await;
    sleep_ms(1_500).await;
    assert_eq!(rig.sent(), ["first", "second"]);
    let typed = |rig: &Rig| rig.w.with("c1", |s| s.typed.clone()).flatten();
    assert_eq!(typed(&rig).unwrap().texts, ["second"]);
    rig.w.end_turn("c1", "completed", json!({}), false).await;

    // Nor does the next one wait for it to be back.
    rig.start(&long).await;
    rig.until("not pasted", |rig| rig.read("box").ends_with("lines]"))
        .await;
    rig.stop().await;
    rig.until("waited for", |rig| {
        typed(rig).is_none() && rig.read("box").is_empty()
    })
    .await;
    assert_eq!(rig.sent().len(), 2);
    // Nor a worker that starts again.
    rig.until("on the disk", |rig| {
        let state = std::fs::read(rig.w.config.state_file()).unwrap();
        let state: Value = serde_json::from_slice(&state).unwrap();
        state["sessions"][0]["typed"].is_null()
    })
    .await;

    // Nor is the next one, when it is known already, forgotten with it.
    rig.start(&long).await;
    rig.until("not pasted", |rig| rig.read("box").ends_with("lines]"))
        .await;
    rig.w.with("c1", |s| s.typed = Some(Typed::new("third")));
    rig.stop().await;
    rig.until("not erased", |rig| rig.read("box").is_empty())
        .await;
    sleep_ms(300).await;
    assert_eq!(typed(&rig).unwrap().texts, ["third"]);
}

// Prevents: a message typed while an older one was looked for erased in its
// place, with the same words; or one forgotten that was not erased.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_message_looked_for_is_erased() {
    let mut rig = Rig::new();
    rig.send("first").await;
    let pane = rig.w.pane("c1").unwrap();
    pane.write(b"\x1b").unwrap();
    rig.until("not back", |rig| rig.read("box") == "first")
        .await;
    let again = async {
        sleep_ms(LINE_MS / 2).await;
        rig.w.with("c1", |s| s.typed = Some(Typed::new("first")));
    };
    let (erased, ()) = tokio::join!(rig.w.take_back("c1", &pane, false), again);
    assert!(!erased);
    assert_eq!(rig.read("box"), "first");

    let typed = rig.w.with("c1", |s| s.typed.clone()).flatten();
    pane.break_writer();
    assert!(!rig.w.take_back("c1", &pane, false).await);
    assert_eq!(rig.w.with("c1", |s| s.typed.clone()).flatten(), typed);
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

impl Rig {
    /// Whether the end of the last turn, once stopped, says that Claude never
    /// got its message.
    async fn undelivered(&self) -> bool {
        self.stop().await;
        self.stopped().await;
        let turn = format!("t{}", self.turns);
        let report = || {
            let calls = crate::cli::worker::tests_support::calls(&self.w);
            let mut reports = calls.into_iter().map(|(_, payload)| payload);
            reports.find(|p| p["turn_id"] == turn.as_str() && p["kind"] == "completed")
        };
        self.until("no end", |_| report().is_some()).await;
        let report = report().unwrap();
        assert_eq!(report["status"], "cancelled");
        report["undelivered"] == true
    }

    /// The person's Resume, as the harness hands it over: `entry`'s message
    /// again when its turn's end said that Claude never got it.
    async fn resume(&mut self, again: Option<(&str, &str)>) {
        let before = self.sent().len();
        self.turns += 1;
        let mut payload = json!({
            "session_id": "c1", "turn_id": format!("t{}", self.turns), "harness": "claude-code",
            "cwd": self.root,
        });
        match again {
            Some((entry, message)) => {
                payload["message"] = json!({ "role": "user", "content": message });
                payload["user_entry_id"] = json!(entry);
            }
            None => payload["retry"] = json!(true),
        }
        assert_eq!(self.w.on_turn(payload).await["accepted"], true);
        self.until("not sent", |rig| rig.sent().len() > before)
            .await;
    }
}

// Prevents: Resume after a Stop that came before Claude answered anything telling
// Claude to go on with a message it doesn't have, which the Chat shows as sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_claude_never_had_is_handed_over_again() {
    let mut rig = Rig::new();
    crate::cli::worker::tests_support::record_calls(&rig.w);
    for message in ["first", "/plain a", &long()] {
        rig.send(message).await;
        let entry = format!("e{}", rig.turns);
        assert!(rig.undelivered().await, "{message}");
        rig.resume(Some((&entry, message))).await;
        let sent = rig.sent();
        let twice = &sent[sent.len() - 2..];
        let lines = message.contains('\n');
        assert!(lines || twice == [message; 2], "{twice:?}");
        assert!(!lines || twice.iter().all(|t| t.ends_with(" +4 lines]")));
        // Nor was it dropped by being stopped once more.
        assert!(rig.undelivered().await, "{message}");
    }
    // The next message goes alone, and a retry has nothing of the stopped ones.
    rig.send("next").await;
    rig.w.end_turn("c1", "failed", json!({}), false).await;
    rig.resume(None).await;
    let sent = rig.sent();
    assert_eq!(sent[sent.len() - 2..], ["next", "continue"]);
}

// Prevents: a command that ran for a while run a second time by Resume; or a
// message handed over again that Claude Code kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_ran_or_was_kept_is_not_handed_over_again() {
    let mut rig = Rig::new();
    crate::cli::worker::tests_support::record_calls(&rig.w);
    rig.send("!sleep 30").await;
    assert!(!rig.undelivered().await);
    rig.until("left there", |rig| rig.read("box").is_empty())
        .await;
    rig.resume(None).await;
    assert_eq!(rig.sent(), ["!sleep 30", "continue"]);
    rig.w.end_turn("c1", "completed", json!({}), false).await;

    std::fs::write(rig.root.join("keeps"), "").unwrap();
    rig.send("first").await;
    rig.transcript(&[
        line("user", "first"),
        line("user", "[Request interrupted by user]"),
    ]);
    assert!(!rig.undelivered().await);
}

/// Where the message stands when the retry comes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Late {
    /// Erased, its turn over before.
    Erased,
    /// Erased, and the worker started again.
    Saved,
    /// Still in the prompt, for a worker that started again.
    InThePrompt,
    /// Nowhere: Claude Code started again too.
    Gone,
}

// Prevents: the same loss where no turn's end can say it: the message was back
// after its turn was over, or the worker or Claude Code started again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_types_the_message_that_was_back_too_late() {
    use Late::*;
    for (late, then, sent) in [
        (Erased, None, "first"),
        (Saved, None, "first"),
        (InThePrompt, None, "first"),
        (Gone, None, "first"),
        // The person's own word, and not the worker's.
        (InThePrompt, Some("continue"), "continue"),
        (Saved, Some("second"), "second"),
    ] {
        let mut rig = Rig::new();
        rig.send("first").await;
        rig.w.end_turn("c1", "cancelled", json!({}), false).await;
        let pane = rig.w.pane("c1").unwrap();
        pane.write(b"\x1b").unwrap();
        rig.w.with("c1", stopped);
        rig.until("not back", |rig| rig.read("box") == "first")
            .await;
        if matches!(late, Erased | Saved) {
            // Drawn a moment after it is on the disk.
            let end = Instant::now() + Duration::from_secs(20);
            while !rig.w.take_back("c1", &pane, true).await {
                assert!(Instant::now() < end, "{late:?}: not taken back");
                sleep_ms(20).await;
            }
            rig.until("left there", |rig| rig.read("box").is_empty())
                .await;
        }
        if late != Erased {
            rig.w.save_now().await.unwrap();
            let again = worker(&rig.root);
            again.load_state().await;
            pane.close();
            if late == Gone {
                std::fs::write(rig.root.join("box"), "").unwrap();
                std::fs::write(rig.root.join("gone"), "").unwrap();
            }
            rig.w = again;
        }
        match then {
            None => rig.resume(None).await,
            Some(message) => rig.send(message).await,
        }
        assert_eq!(rig.sent(), ["first", sent], "{late:?} {then:?}");
        rig.until("still kept", |rig| {
            rig.w.with("c1", |s| s.put_aside.clone()) == Some(None)
        })
        .await;
    }
}

// Prevents: a Stop that runs on for seconds, because the look at the terminal, once a
// second, erased the message first: words, a command, or what was sent into the turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_is_over_whoever_erases_the_message() {
    for (message, sent_into_it) in [("first", false), ("!sleep 30", false), ("first", true)] {
        let mut rig = Rig::new();
        rig.send(message).await;
        // The Stop itself never finds it.
        std::fs::write(rig.root.join("keeps"), "").unwrap();
        rig.stop().await;
        rig.w.with("c1", |s| {
            let mut typed = s.typed.take().unwrap();
            typed.entry.take_if(|_| sent_into_it);
            give_back(s, typed);
        });
        let erased = Instant::now();
        rig.stopped().await;
        // The Stop waits a second in tests.
        let took = erased.elapsed();
        assert!(took < Duration::from_millis(700), "{message}: {took:?}");
    }
}

// Prevents: a new session that hears what came before it twice, in the message that is
// typed again after a Stop and in front of it; or never, because Claude Code started
// again without it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_came_before_goes_once_with_the_message_typed_again() {
    for starts_again in [false, true] {
        let mut rig = first_of_a_session().await;
        rig.w.end_turn("c1", "cancelled", json!({}), false).await;
        let pane = rig.w.pane("c1").unwrap();
        pane.write(b"\x1b").unwrap();
        rig.w.with("c1", stopped);
        rig.until("not back", |rig| rig.read("box").ends_with(" lines]"))
            .await;
        let end = Instant::now() + Duration::from_secs(20);
        while !rig.w.take_back("c1", &pane, true).await {
            assert!(Instant::now() < end, "not taken back");
            sleep_ms(20).await;
        }
        assert_eq!(rig.earlier().map(|owed| owed.sent), Some(false));
        if starts_again {
            rig.w.save_now().await.unwrap();
            let again = worker(&rig.root);
            again.load_state().await;
            record_calls(&again);
            reply(&again, RENDER_FN, move |_| json!({ "text": EARLIER }));
            pane.close();
            std::fs::write(rig.root.join("box"), "").unwrap();
            std::fs::write(rig.root.join("gone"), "").unwrap();
            rig.w = again;
        }
        rig.resume(None).await;
        // Its five lines, as the first time, and not nine.
        let sent = rig.sent();
        let five = |text: &String| text.ends_with(" +4 lines]");
        assert!(sent.len() == 2 && sent.iter().all(five), "{sent:?}");
        assert_eq!(rig.earlier().map(|owed| owed.sent), Some(true));
    }
}

// Prevents: a file that was named earlier in the chat sent again with a message that is
// typed again, or the person told that it is missing.
#[tokio::test]
async fn a_file_of_what_came_before_is_not_the_messages() {
    let dir = tempfile::tempdir().unwrap();
    let w = worker(dir.path());
    record_calls(&w);
    let token = "@attachment(id=\"a2\")";
    let text = format!("<earlier_conversation>\nSee {token}.\n</earlier_conversation>\n\nGo.");
    let message = crate::cli::turns::user_message(&text);
    assert_eq!(w.prompt_for("c1", &message).await, text);
    assert!(calls(&w).is_empty());
}

// Prevents: a stopped message lost that the harness has no turn for: one that
// waited behind a card, or several sent into a turn, which are back together.
#[tokio::test]
async fn a_message_no_turn_names_is_put_aside() {
    let stopped = |texts: &[&str], entry: Option<&str>| Typed {
        texts: texts.iter().map(|text| text.to_string()).collect(),
        stopped: Some(now_ms()),
        entry: entry.map(str::to_string),
        ..Typed::new("")
    };
    let aside = |typed: Typed, borrowed: bool, untyped: bool| {
        let mut s = Sess::new("s1", "/work");
        let mut turn = crate::cli::sess::Turn::new("t1", 1);
        (turn.entry, turn.borrowed, turn.untyped) = (Some("e1".into()), borrowed, untyped);
        s.turn = Some(turn);
        s.typed_entry = Some("e1".into());
        give_back(&mut s, typed);
        let typed_again = s.typed_entry.is_none();
        (s.put_aside, s.turn.unwrap().untyped, typed_again)
    };
    let own = stopped(&["one"], Some("e1"));
    assert_eq!(aside(own.clone(), false, false), (None, true, true));
    let kept = |text: &str| Some(text.to_string());
    assert_eq!(aside(own, true, false), (kept("one"), false, true));
    let two = stopped(&["one", "two"], None);
    assert_eq!(
        aside(two.clone(), false, false),
        (kept("one\ntwo"), false, false)
    );
    // The next message is on its way: they are dropped.
    assert_eq!(aside(two, false, true), (None, true, false));
    // A command ran, whatever is behind it; and an Escape in the terminal is
    // the person's.
    let ran = stopped(&["!make", "two"], None);
    assert_eq!(aside(ran, false, false), (None, false, false));
    let theirs = Typed::new("one");
    assert_eq!(aside(theirs, false, false), (None, false, false));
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

    // For the Chat the turn still runs: its next message goes into it, and is
    // known by its number when it is back.
    pane.write(b"\x1b").unwrap();
    rig.until("not back", |rig| rig.read("box") == "second")
        .await;
    rig.w.mark_resumed();
    rig.w
        .with("c1", |s| s.turn.as_mut().unwrap().prompt_seen = true);
    let sent = json!({
        "session_id": "c1", "turn_id": "t2", "user_entry_id": "e3",
        "message": { "role": "user", "content": long() },
    });
    assert_eq!(rig.w.on_steer(sent).await["accepted"], true);
    rig.until("not sent", |rig| rig.sent().len() == 3).await;
    assert_eq!(rig.sent()[2], "[Pasted text #1 +4 lines]");
    rig.until("no number", |rig| {
        rig.w.with("c1", |s| s.pasted) == Some(Some(1))
    })
    .await;
}

// Prevents: a worker that started again between the Stop and the next message
// not knowing what stands in the prompt.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_that_started_again_knows_it() {
    let mut rig = Rig::new();
    rig.send("first").await;
    rig.w.with("c1", |s| s.pasted = Some(7));
    rig.w.save_now().await.unwrap();
    // It went away right after the Stop.
    std::fs::write(rig.root.join("box"), "first").unwrap();
    let again = worker(&rig.root);
    again.load_state().await;
    let typed = |w: &Worker| w.with("c1", |s| s.typed.clone()).flatten();
    assert!(typed(&again).is_some());
    assert_eq!(typed(&again), typed(&rig.w));
    assert_eq!(again.with("c1", |s| s.pasted), Some(Some(7)));
    rig.w.pane("c1").unwrap().close();
    rig.w = again;
    rig.send("second").await;
    assert_eq!(rig.sent(), ["first", "second"]);
    rig.w.save_now().await.unwrap();

    // Answered while the worker was away.
    let after = |lines: &[Value]| {
        rig.transcript(lines);
        let again = worker(&rig.root);
        async move {
            again.load_state().await;
            let typed = again.with("c1", |s| s.typed.clone()).flatten();
            typed.map(|typed| typed.texts.concat())
        }
    };
    let reply = line("assistant", "ok");
    let left = after(&[line("user", "third"), reply.clone()]).await;
    assert_eq!(left.as_deref(), Some("second"));
    let second = line("user", "second");
    assert_eq!(after(&[second.clone(), reply.clone()]).await, None);
    // So was one sent into the turn, before the person typed the same.
    rig.w.with("c1", |s| {
        s.steers.push(Steer {
            entry_id: "e3".into(),
            turn_id: "t2".into(),
            text: Some("one".into()),
            typed: Some("one".into()),
            held: false,
        })
    });
    rig.w.save_now().await.unwrap();
    let taken = json!({ "type": "attachment",
        "attachment": { "type": "queued_command", "prompt": "one" } });
    let lines = [second, taken, reply, line("user", "one")];
    assert_eq!(after(&lines).await, None);
}

// Prevents: the `!` command that an older worker left in the prompt run with
// the next message.
#[tokio::test]
async fn a_command_from_an_older_worker_is_known() {
    let mut rig = Rig::new();
    rig.start("first").await;
    rig.w.with("c1", |s| s.typed = None);
    rig.w.save_now().await.unwrap();
    let file = rig.w.config.state_file();
    let mut state: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let saved = state["sessions"].as_array_mut().unwrap();
    saved[0]["shell"] = json!("!sleep 30");
    std::fs::write(&file, state.to_string()).unwrap();
    let again = worker(&rig.root);
    again.load_state().await;
    let typed = again.with("c1", |s| s.typed.clone()).flatten();
    assert_eq!(typed.unwrap().command(), Some("!sleep 30"));
}
