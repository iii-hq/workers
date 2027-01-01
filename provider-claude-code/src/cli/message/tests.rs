use super::*;
use crate::cli::held::tests::dialog;
use crate::cli::owner::tests::{calls as typed, fake_worker_with};
use crate::cli::sess::Turn;
use crate::cli::worker::tests_support::{calls, reply};
use std::path::Path;

fn sess() -> Sess {
    let mut s = Sess::new("c1", "/w/acme-web");
    s.turn = Some(Turn::new("t1", 1));
    s
}

fn look(s: &mut Sess, shown: Option<&Dialog>) -> Next {
    next(s, shown.cloned(), shown.is_some(), 1, 10)
}

/// `s` with the card of `dialog` open in turn `t1`.
fn open(s: &mut Sess, dialog: &Dialog) -> String {
    look(s, Some(dialog));
    let Next::Open(held) = look(s, Some(dialog)) else {
        panic!("no card");
    };
    let h = s.held.as_mut().unwrap();
    h.phase = Phase::Open;
    h.turn = Some("t1".into());
    h.request = held::card(dialog, &held.sender, None, true, 1, None);
    held.question
}

// Prevents: a card for a dialog caught half drawn, or one closed by a single
// look that missed it.
#[tokio::test]
async fn a_card_follows_its_dialog() {
    let (a, b) = (dialog(&[" one"]), dialog(&[" two"]));
    let mut s = sess();
    assert!(matches!(look(&mut s, None), Next::Pass));
    assert!(matches!(look(&mut s, Some(&a)), Next::Wait));
    // Another text on the second look: the first was not whole.
    assert!(matches!(look(&mut s, Some(&b)), Next::Wait));
    assert!(matches!(look(&mut s, None), Next::Pass));
    let question = open(&mut s, &b);
    assert!(question.starts_with("cc_msg_"));
    assert!(waits(&s));
    assert!(matches!(look(&mut s, Some(&b)), Next::Wait));
    // Unreadable for a moment, or gone for one look.
    assert!(matches!(next(&mut s, None, true, 1, 10), Next::Wait));
    assert!(matches!(look(&mut s, None), Next::Wait));
    assert!(matches!(look(&mut s, Some(&b)), Next::Wait));
    look(&mut s, None);
    let Next::Close(held) = look(&mut s, None) else {
        panic!("still open");
    };
    assert_eq!(held.question, question);
    // Being closed: nothing else is done with it.
    assert!(matches!(look(&mut s, Some(&a)), Next::Wait));
    assert_eq!(s.held.as_ref().unwrap().phase, Phase::Closing);
}

// Prevents: two messages in a row that read the same taken for one.
#[tokio::test]
async fn what_the_transcript_said_closes_a_card_whose_twin_shows() {
    let a = dialog(&[" one"]);
    let mut s = sess();
    let first = open(&mut s, &a);
    s.held.as_mut().unwrap().fate = Some(Fate::Delivered(Release::Person));
    let Next::Close(held) = look(&mut s, Some(&a)) else {
        panic!("still open");
    };
    assert_eq!(held.question, first);
    s.held = None;
    assert_ne!(open(&mut s, &a), first);
}

// Prevents: the card above the person's next message, where the apps show it
// closed, while its dialog still waits.
#[tokio::test]
async fn a_new_turn_asks_again_below() {
    let a = dialog(&[" one"]);
    let mut s = sess();
    let first = open(&mut s, &a);
    s.turn = None;
    assert!(matches!(look(&mut s, Some(&a)), Next::Wait));
    s.turn = Some(Turn::new("t2", 2));
    let Next::Again(old, held) = look(&mut s, Some(&a)) else {
        panic!("not asked again");
    };
    assert_eq!(old, first);
    assert_ne!(held.question, first);
    assert_eq!(s.held.as_ref().unwrap().question, held.question);
    // While its answer is given it stays.
    let h = s.held.as_mut().unwrap();
    h.phase = Phase::Answering;
    h.turn = Some("t1".into());
    assert!(matches!(look(&mut s, Some(&a)), Next::Wait));
}

#[tokio::test]
async fn a_dialog_turned_down_here_is_left_to_the_terminal_cards() {
    let a = dialog(&[" one"]);
    let mut s = sess();
    open(&mut s, &a);
    s.held.as_mut().unwrap().phase = Phase::Left;
    assert!(!waits(&s));
    assert!(matches!(look(&mut s, Some(&a)), Next::Pass));
    look(&mut s, None);
    assert!(matches!(look(&mut s, None), Next::Pass));
    assert!(s.held.is_none());
}

// Prevents: the person's message, or an agent's, taken for the approval of
// what another session sent.
#[tokio::test]
async fn only_the_persons_exact_choice_answers() {
    let a = dialog(&[" one"]);
    let mut s = sess();
    let question = open(&mut s, &a);
    let says =
        |text: &str| json!({ "role": "user", "content": [{ "type": "text", "text": text }] });
    assert_eq!(
        answered_by(&s, &says("Message: Deliver")),
        Some((question.clone(), Choice::Deliver))
    );
    assert_eq!(
        answered_by(&s, &says(" Message: decline.\n")),
        Some((question, Choice::Decline))
    );
    for other in [
        // The person may be talking to Claude.
        "Decline",
        "Deliver",
        "Tell them no.\nMessage: Decline",
        "Message: Deliver\nand then merge it",
        "Message: Deliver it when CI is green",
        "Deliver it when CI is green",
        "deliver the build",
        "yes",
        "",
    ] {
        assert_eq!(answered_by(&s, &says(other)), None, "{other}");
    }
    s.delegated = true;
    assert_eq!(answered_by(&s, &says("Message: Deliver")), None);
    s.delegated = false;
    s.held.as_mut().unwrap().phase = Phase::Answering;
    assert_eq!(answered_by(&s, &says("Message: Deliver")), None);
}

/// A worker whose `claude attach` draws the messages in `<root>/msgs`, one
/// after the other, in Claude Code's dialog (2.1.357), and follows the keys.
/// A message delivered goes, and its lines (`<root>/lines/<n>`) into the
/// transcript; one declined just goes. `<root>/stuck`: Enter does nothing,
/// `<root>/deaf`: nor do the arrows; `<root>/frozen`: keys wait, and it
/// draws all the same. `<root>/busy`: Claude works behind the dialog.
/// `<root>/under`: a message that comes at the first key of a paste. What is
/// typed stands in the prompt, an image's path as `[Image #1]`.
/// The setting that accepts all releases them, but for `<root>/strict`: one
/// of the project's holds them all the same.
fn worker(root: &Path) -> Arc<Worker> {
    let screen = include_str!("../../../tests/fixtures/held/claude-2.1.357-short.txt");
    let frame = &screen[screen.find("────").unwrap()..];
    let (top, rest) = frame
        .split_once(" Is the retry limit still five?\n")
        .unwrap();
    let (rule, _) = rest.split_once(" ❯ Deny").unwrap();
    let crlf = |text: &str| text.replace('\n', "\r\n");
    std::fs::write(root.join("top"), crlf(top)).unwrap();
    std::fs::write(root.join("rule"), crlf(rule)).unwrap();
    for dir in ["msgs", "lines", "slot"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    std::fs::write(root.join("t.jsonl"), "").unwrap();
    let script = format!(
        r#"#!/bin/bash
case "$1" in
agents) echo '[{{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"waiting","waitingFor":"dialog open","state":"blocked"}}]' ;;
attach)
  # What macOS has too: its bash and its tools are old ones. A read waits a
  # tenth of a second.
  stty raw -echo min 0 time 1 2>/dev/null
  key() {{ k=$(dd bs=1 count=1 2>/dev/null; echo "$?."); case "$k" in *0.) k=${{k%0.}};; *) exit 0;; esac; }}
  sel=0; box=
  first() {{ ls '{root}/msgs' | head -1; }}
  tell() {{ sed "s/@TS@/$(date -u +%Y-%m-%dT%H:%M:%S.999Z)/" '{root}/lines/'"$1" >> '{root}/t.jsonl'; }}
  drawn() {{
    m=$1
    printf '\033[2J\033[H'
    if [ -z "$m" ] && [ -e '{root}/busy' ]; then printf '⏺ done\r\n\r\n✻ Working… (12s · esc to interrupt)\r\n\r\n────────────────────────────────────────\r\n❯ \r\n────────────────────────────────────────\r\n'; return; fi
    if [ -z "$m" ]; then printf '⏺ done\r\n────────────────────────────────────────\r\n❯ %s\r\n────────────────────────────────────────\r\n? for shortcuts\r\n' "$box"; return; fi
    printf '⏺ done\r\n'; cat '{root}/top'; awk '{{ printf "%s\r\n", $0 }}' '{root}/msgs/'"$m"; cat '{root}/rule'
    a=' '; b=' '; [ $sel = 0 ] && a='❯' || b='❯'
    printf ' %s Deny — drop it and tell the sender it was declined\r\n %s Deliver this message to Claude\r\n\r\n ctrl+x a to always deliver › · esc to cancel\r\n' "$a" "$b"
  }}
  # In one write, as Claude Code does: no look finds half of it.
  draw() {{ shown=$(first); screen=$(drawn "$shown"; echo .); printf '%s' "${{screen%.}}"; }}
  draw
  while true; do
    while [ -e '{root}/frozen' ]; do printf '\0337\0338'; sleep 0.05; done
    key
    if [ -n "$k" ]; then
      if [ "$k" = $'\033' ]; then
        key; rest=$k; key; rest=$rest$k
        [ -e '{root}/under' ] && mv '{root}/under' '{root}/msgs/1'
        if [ -e '{root}/deaf' ]; then echo arrow >> '{root}/calls'; continue; fi
        case "$rest" in '[B') sel=1;; '[A') sel=0;; '[2') key; key; key;; '') echo escape >> '{root}/calls'; rm -f '{root}/msgs/'"$(first)";; esac
      elif [ "$k" = $'\r' ]; then
        m=$(first)
        if [ -z "$m" ]; then echo 'enter at the prompt' >> '{root}/calls'; box=
        elif [ -e '{root}/stuck' ]; then echo ignored >> '{root}/calls'
        else
          [ $sel = 1 ] && {{ echo "deliver $m" >> '{root}/calls'; tell "$m"; }} || echo "deny $m" >> '{root}/calls'
          rm -f '{root}/msgs/'"$m"; sel=0
        fi
      else
        echo "key $k" >> '{root}/calls'
        [ "$k" = $'\177' ] && box=${{box%?}} || box=$box$k
        case "$box" in *.png) box='[Image #1]';; esac
      fi
      draw
    else
      if [ ! -e '{root}/strict' ] && grep -q '"accept"' '{root}/slot/settings.json' 2>/dev/null; then
        for m in $(ls '{root}/msgs'); do
          line=$(sed 's/you approved it/crossSessionInbound now accepts/' '{root}/lines/'"$m")
          echo "$line" > '{root}/lines/'"$m"; tell "$m"; rm -f '{root}/msgs/'"$m"
        done
      fi
      [ "$(first)" = "$shown" ] || {{ sel=0; draw; }}
    fi
  done
  ;;
esac
"#,
        root = root.display(),
    );
    let w = fake_worker_with(root, &script);
    w.with("c1", |s| {
        s.cwd = root.join("acme-web").to_string_lossy().into_owned();
        s.file = Some(root.join("t.jsonl"));
        s.offset = 0;
        s.last_ts = None;
        s.turn = Some(Turn::new("t1", now_ms()));
    });
    w.mark_resumed();
    w
}

/// Claude Code holds the message `n`, `text` (one line).
fn hold(root: &Path, n: u32, text: &str) {
    let line = |at: usize| -> Value {
        let lines = include_str!("../../../tests/fixtures/held/claude-2.1.357-peer.jsonl");
        serde_json::from_str(lines.lines().nth(at).unwrap()).unwrap()
    };
    let (mut held, mut released, mut read) = (line(0), line(1), line(3));
    let id = |k: u32| format!("aca79f7f-c40f-4685-9fe0-9e50f0347{k:03}");
    let waiting = 1 + std::fs::read_dir(root.join("msgs")).unwrap().count();
    let content = held["content"].as_str().unwrap();
    held["content"] = json!(
        content
            .replace("3726872", "3767733")
            .replace("«Answers about the open pull requests:» …[6 lines, 346 chars total — expand to review before approving]", &format!("«{text}»"))
            .replace("(1 held)", &format!("({waiting} held)"))
    );
    held["uuid"] = json!(id(n * 10));
    held["timestamp"] = json!(chrono_now());
    released["uuid"] = json!(id(n * 10 + 1));
    released["timestamp"] = json!("@TS@");
    read["uuid"] = json!(id(n * 10 + 2));
    read["timestamp"] = json!("@TS@");
    read["attachment"]["origin"]["body"] = json!(text);
    std::fs::write(
        root.join(format!("lines/{n}")),
        format!("{released}\n{read}\n"),
    )
    .unwrap();
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(root.join("t.jsonl"))
        .unwrap();
    writeln!(file, "{held}").unwrap();
    std::fs::write(root.join(format!("msgs/{n}")), format!(" {text}\n")).unwrap();
}

fn chrono_now() -> String {
    stamp(now_ms())
}

/// `ms` since 1970, as Claude Code writes a time.
fn stamp(ms: u64) -> String {
    let t = time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).unwrap();
    let (month, day) = (u8::from(t.month()), t.day());
    let (h, m, s) = t.to_hms();
    format!(
        "{}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}.{:03}Z",
        t.year(),
        t.millisecond()
    )
}

/// Looks at the terminal, as the worker's tick does, until `done`.
async fn ticks(w: &Arc<Worker>, what: &str, mut done: impl FnMut(&Worker) -> bool) {
    let end = now_ms() + 12_000;
    while !done(w) {
        assert!(
            now_ms() < end,
            "{what}: {:?}\n{:#?}\n{}",
            w.with("c1", |s| s.held.clone()),
            calls(w),
            w.pane("c1").map(|p| p.screen()).unwrap_or_default()
        );
        w.catch_up("c1").await;
        w.terminal_tick().await;
        sleep_ms(60).await;
    }
}

fn calls_to(w: &Worker, function: &str) -> Vec<Value> {
    calls(w)
        .into_iter()
        .filter(|(f, _)| f == function)
        .map(|(_, p)| p)
        .collect()
}

fn opened(w: &Worker) -> Vec<String> {
    calls_to(w, "harness::ask::open")
        .iter()
        .map(|p| p["question_id"].as_str().unwrap().to_string())
        .collect()
}

fn withdrawn(w: &Worker) -> Vec<(Value, Value, Value)> {
    calls_to(w, "harness::ask::withdraw")
        .into_iter()
        .map(|p| {
            (
                p["question_id"].clone(),
                p["reason"].clone(),
                p["detail"].clone(),
            )
        })
        .collect()
}

fn relays(w: &Worker) -> Vec<(Value, Value, Value)> {
    calls_to(w, "harness::ask::relay")
        .into_iter()
        .map(|p| {
            (
                p["question_id"].clone(),
                p["state"].clone(),
                p["detail"].clone(),
            )
        })
        .collect()
}

fn told(w: &Worker) -> Vec<Value> {
    calls_to(w, "session::append")
        .into_iter()
        .filter(|p| !p["origin"]["peer_message"].is_null())
        .collect()
}

fn phase(w: &Worker) -> Option<Phase> {
    w.with("c1", |s| s.held.as_ref().map(|h| h.phase)).unwrap()
}

/// Attaches and waits until the `n`th card is open: its id.
async fn card(w: &Arc<Worker>, n: usize) -> String {
    if w.pane("c1").is_none() {
        w.attach("c1", "ab12cd34").await.unwrap();
    }
    ticks(w, "a card", |w| {
        opened(w).len() == n && phase(w) == Some(Phase::Open)
    })
    .await;
    opened(w).pop().unwrap()
}

fn choose(w: &Arc<Worker>, question: &str, label: &str) -> Value {
    let answer = json!({ "answers": [{ "header": "Message", "choice": label }] });
    w.on_held_answer("c1", question, &answer, Some("chat".into()))
}

#[tokio::test]
async fn deliver_gives_claude_the_message_and_says_so() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    hold(root, 1, "Is the retry limit still five?");
    let question = card(&w, 1).await;
    let request = &calls_to(&w, "harness::ask::open")[0]["request"];
    assert_eq!(
        request["held_message"]["body"],
        "Is the retry limit still five?"
    );
    assert_eq!(request["held_message"]["complete"], true);
    // Its turn goes on: Claude still works.
    assert!(calls_to(&w, "harness::turn::report").is_empty());
    assert_eq!(
        choose(&w, &question, "Deliver"),
        json!({ "delivered": true })
    );
    // Once: a second answer finds it answered.
    assert_eq!(
        choose(&w, &question, "Decline"),
        json!({ "delivered": false })
    );
    ticks(&w, "delivered", |w| {
        relays(w).len() == 2 && told(w).len() == 1
    })
    .await;
    let q = json!(question);
    assert_eq!(
        relays(&w),
        [
            (q.clone(), json!("applying"), Value::Null),
            (q.clone(), json!("applied"), json!("delivered"))
        ]
    );
    assert_eq!(typed(root), ["deliver 1"]);
    let message = &told(&w)[0]["origin"]["peer_message"];
    assert_eq!(
        (&message["how"], &message["question_id"]),
        (&json!("person"), &q)
    );
    ticks(&w, "forgotten", |w| phase(w).is_none()).await;
    assert!(withdrawn(&w).is_empty());
    assert_eq!(opened(&w).len(), 1);
    w.stop();
}

// Prevents: the second of two messages that read the same declined, or
// delivered, by the answer to the first.
#[tokio::test]
async fn two_messages_that_read_the_same_are_answered_one_by_one() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    hold(root, 1, "Is CI green?");
    hold(root, 2, "Is CI green?");
    let first = card(&w, 1).await;
    choose(&w, &first, "Decline");
    let second = card(&w, 2).await;
    assert_ne!(first, second);
    assert_eq!(typed(root), ["deny 1"]);
    assert_eq!(
        relays(&w).last().unwrap(),
        &(json!(first), json!("applied"), json!("declined"))
    );
    choose(&w, &second, "Deliver");
    ticks(&w, "the second", |w| {
        told(w).len() == 1 && phase(w).is_none()
    })
    .await;
    assert_eq!(typed(root), ["deny 1", "deliver 2"]);
    assert_eq!(
        told(&w)[0]["origin"]["peer_message"]["question_id"],
        json!(second)
    );
    w.stop();
}

#[tokio::test]
async fn an_answer_in_the_terminal_closes_the_card() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    hold(root, 1, "one");
    let first = card(&w, 1).await;
    // Delivered there.
    w.pane("c1").unwrap().write(b"\x1b[B").unwrap();
    sleep_ms(200).await;
    w.pane("c1").unwrap().write(b"\r").unwrap();
    ticks(&w, "the first", |w| withdrawn(w).len() == 1).await;
    // Declined there.
    hold(root, 2, "two");
    let second = card(&w, 2).await;
    w.pane("c1").unwrap().write(b"\r").unwrap();
    ticks(&w, "the second", |w| withdrawn(w).len() == 2).await;
    // Nobody answered in time.
    hold(root, 3, "three");
    let third = card(&w, 3).await;
    let mut dropped: Value = serde_json::from_str(
        include_str!("../../../tests/fixtures/held/claude-2.1.357-peer.jsonl")
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    dropped["content"] = json!(
        "A held message was dropped because nobody answered in time. To wait longer, change \"Dialog expiry\" in /config."
    );
    dropped["uuid"] = json!("aca79f7f-c40f-4685-9fe0-9e50f0347999");
    dropped["timestamp"] = json!(chrono_now());
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(root.join("t.jsonl"))
        .unwrap();
    writeln!(file, "{dropped}").unwrap();
    std::fs::remove_file(root.join("msgs/3")).unwrap();
    ticks(&w, "the third", |w| withdrawn(w).len() == 3).await;
    assert_eq!(
        withdrawn(&w),
        [
            (
                json!(first),
                json!("answered_in_terminal"),
                json!("delivered")
            ),
            (
                json!(second),
                json!("answered_in_terminal"),
                json!("declined")
            ),
            (json!(third), json!("expired"), Value::Null),
        ]
    );
    let told = told(&w);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0]["origin"]["peer_message"]["how"], "person");
    assert_eq!(
        told[0]["origin"]["peer_message"]["question_id"],
        json!(first)
    );
    assert!(relays(&w).is_empty());
    w.stop();
}

#[tokio::test]
async fn every_conversation_lets_all_that_wait_through() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    hold(root, 1, "one");
    hold(root, 2, "two");
    let first = card(&w, 1).await;
    choose(&w, &first, "Always deliver in every conversation");
    ticks(&w, "both", |w| told(w).len() == 2 && phase(w).is_none()).await;
    // Claude Code let go of them: no key.
    assert_eq!(typed(root), [] as [&str; 0]);
    let how: Vec<Value> = told(&w)
        .iter()
        .map(|t| t["origin"]["peer_message"]["how"].clone())
        .collect();
    assert_eq!(how, [json!("person"), json!("setting")]);
    assert_eq!(relays(&w).last().unwrap().2, "delivered");
    assert_eq!(opened(&w).len(), 1);
    w.stop();
}

/// The messages come from the process `pid` from now on.
fn from_process(root: &Path, pid: u32) {
    let top = std::fs::read_to_string(root.join("top")).unwrap();
    let at = top.find("verified pid ").unwrap() + "verified pid ".len();
    let end = at + top[at..].find(']').unwrap();
    std::fs::write(
        root.join("top"),
        format!("{}{pid}{}", &top[..at], &top[end..]),
    )
    .unwrap();
}

/// A session of this computer sends them: this very process.
fn known_sender(root: &Path) {
    let pid = std::process::id();
    let started = crate::cli::peer::started(pid);
    std::fs::create_dir_all(root.join("slot/sessions")).unwrap();
    std::fs::write(
        root.join(format!("slot/sessions/{pid}.json")),
        json!({ "pid": pid, "sessionId": "52cd752c-28a9-4046-a023-4a883b0a6720",
                "cwd": "/w/acme-api", "procStart": started,
                "messagingSocketPath": "/var/tmp/iii-held-msg/run/cc-socks/3767733.sock" })
        .to_string(),
    )
    .unwrap();
    from_process(root, pid);
}

/// The lines of the message `n` name the process `pid`.
fn read_from(root: &Path, n: u32, pid: u32) {
    let file = root.join(format!("lines/{n}"));
    let lines = std::fs::read_to_string(&file).unwrap();
    let named = "\"verifiedPeerPid\":";
    std::fs::write(
        &file,
        lines.replace(&format!("{named}3767733"), &format!("{named}{pid}")),
    )
    .unwrap();
}

// Prevents: a rule of a conversation letting a sender nobody could find
// through; or "Always" that asks again.
#[tokio::test]
async fn the_conversations_rule_delivers_the_next_ones() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    let pid = std::process::id();
    known_sender(root);
    hold(root, 1, "one");
    read_from(root, 1, pid);
    let first = card(&w, 1).await;
    choose(&w, &first, "Always deliver in this conversation");
    ticks(&w, "the first", |w| {
        told(w).len() == 1 && phase(w).is_none()
    })
    .await;
    assert!(w.peers_ruled("c1"));
    hold(root, 2, "two");
    read_from(root, 2, pid);
    ticks(&w, "the second", |w| {
        told(w).len() == 2 && phase(w).is_none()
    })
    .await;
    assert_eq!(opened(&w), [first]);
    let last = &told(&w)[1]["origin"]["peer_message"];
    assert_eq!(last["how"], "rule");
    assert!(last.get("question_id").is_none());
    assert_eq!(last["sender"]["folder_name"], "acme-api");
    // No session file for that process: the sender is not known, so it asks.
    from_process(root, 3767733);
    hold(root, 3, "three");
    let third = card(&w, 2).await;
    choose(&w, &third, "Decline");
    ticks(&w, "the third", |w| phase(w).is_none()).await;
    assert_eq!(typed(root), ["deliver 1", "deliver 2", "deny 3"]);
    w.stop();
}

#[tokio::test]
async fn an_answer_not_taken_can_be_given_again() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    std::fs::write(root.join("stuck"), "").unwrap();
    hold(root, 1, "one");
    let question = card(&w, 1).await;
    choose(&w, &question, "Deliver");
    ticks(&w, "failed", |w| {
        relays(w).last().is_some_and(|r| r.1 == "failed")
    })
    .await;
    assert_eq!(phase(&w), Some(Phase::Failed));
    assert!(waits(w.world().sessions.get("c1").unwrap()));
    std::fs::remove_file(root.join("stuck")).unwrap();
    assert_eq!(w.retry_held("c1", &question).await, Some(true));
    assert_eq!(relays(&w).last().unwrap().1, "applied");
    assert_eq!(typed(root), ["ignored", "deliver 1"]);
    assert_eq!(w.retry_held("c1", &question).await, None);
    w.stop();
}

// Prevents: a Stop, or the answer to a message that went, pressing a key in
// the dialog of another.
#[tokio::test]
async fn no_key_goes_into_another_dialog() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    hold(root, 1, "one");
    let question = card(&w, 1).await;
    let pane = w.pane("c1").unwrap();
    assert!(!pane.escape().unwrap());
    // Another takes its place before the answer is given.
    hold(root, 0, "zero");
    let until = now_ms() + 5_000;
    while !pane.screen().contains(" zero") && now_ms() < until {
        sleep_ms(50).await;
    }
    let pressed = press(
        &pane,
        &dialog(&[" one"]),
        "Deliver this message to Claude",
        false,
        || false,
    )
    .await;
    assert!(matches!(pressed, Pressed::Gone));
    assert_eq!(typed(root), [] as [&str; 0]);
    let _ = question;
    w.stop();
}

// Prevents: after the worker starts again, a card open for a message that
// was answered, or the same message asked about on two cards.
#[tokio::test]
async fn a_card_goes_on_after_a_restart() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    hold(root, 1, "one");
    let question = card(&w, 1).await;
    let saved = serde_json::to_value(w.with("c1", |s| s.held.clone()).unwrap()).unwrap();
    assert_eq!(saved["phase"], "open");
    let entries = |state: &str| json!({ "entries": [{ "question_id": question, "state": state }] });
    let open = entries("open");
    reply(&w, "harness::ask::list", move |_| open.clone());
    w.with("c1", |s| {
        s.held = serde_json::from_value(saved.clone()).unwrap()
    });
    assert!(w.held_resumed("c1").await);
    assert_eq!(phase(&w), Some(Phase::Open));
    ticks(&w, "looks", {
        let mut looks = 0;
        move |_| {
            looks += 1;
            looks > 5
        }
    })
    .await;
    assert_eq!(opened(&w), std::slice::from_ref(&question));
    // Answered while the worker was away: nothing was delivered.
    reply(&w, "harness::ask::list", |_| json!({ "entries": [] }));
    assert!(w.held_resumed("c1").await);
    let again = card(&w, 2).await;
    assert_ne!(again, question);
    // Claude Code went, and the message with it.
    let bg = w.with("c1", |s| s.bg.take()).flatten();
    assert!(bg.is_some());
    w.held_gone("c1", &again);
    ticks(&w, "gone", |w| withdrawn(w).len() == 1).await;
    assert_eq!(withdrawn(&w)[0].1, "hook_gone");
    w.stop();
}

fn turn(turn: &str, text: &str) -> Value {
    json!({
        "session_id": "c1", "turn_id": turn, "user_entry_id": format!("e_{turn}"),
        "message": { "role": "user", "content": [{ "type": "text", "text": text }] },
    })
}

// Prevents: a message the person sends while the card waits typed into the
// dialog; or their choice, sent as a message by an app that has no card,
// typed to Claude.
#[tokio::test]
async fn a_message_waits_behind_the_card_unless_it_chooses() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    hold(root, 1, "one");
    let first = card(&w, 1).await;
    w.with("c1", |s| s.turn = None);
    w.on_turn(turn("t2", "Deliver it when CI is green")).await;
    let behind = |w: &Worker| w.with("c1", |s| s.behind.len()).unwrap();
    assert_eq!(behind(&w), 1);
    // The card goes on below it, and that turn ends with it.
    let second = card(&w, 2).await;
    assert_eq!(withdrawn(&w)[0].0, json!(first));
    assert_eq!(calls_to(&w, "harness::ask::open")[1]["turn_id"], "t2");
    ticks(&w, "the turn", |w| {
        w.with("c1", |s| s.turn.is_none()).unwrap()
    })
    .await;
    assert_eq!(behind(&w), 1);
    assert_eq!(typed(root), [] as [&str; 0]);
    // An app that answers with a message.
    reply(
        &w,
        "harness::ask::answer",
        |_| json!({ "outcome": "not_delivered" }),
    );
    w.on_turn(turn("t3", "Message: Decline")).await;
    ticks(&w, "declined", |w| {
        relays(w).last().is_some_and(|r| r.1 == "applied")
    })
    .await;
    assert_eq!(
        relays(&w).last().unwrap(),
        &(json!(second), json!("applied"), json!("declined"))
    );
    assert_eq!(typed(root)[0], "deny 1");
    w.stop();
}

// Prevents: Stop declining what another session sent; or doing nothing while
// Claude goes on.
#[tokio::test]
async fn a_stop_leaves_the_message_and_stops_claude_at_its_next_call() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    hold(root, 1, "one");
    let question = card(&w, 1).await;
    let call = json!({ "session_id": "u1", "tool_name": "Bash", "tool_input": { "command": "ls" }, "cwd": "/w" });
    assert_eq!(w.gate("c1", &call), None);
    let stopped = w
        .on_cancel(json!({ "session_id": "c1", "turn_id": "t1" }))
        .await;
    assert_eq!(stopped, json!({ "cancelling": true }));
    // Neither this call nor the turn goes on.
    let gate = w.gate("c1", &call).unwrap();
    assert_eq!(gate["continue"], false);
    assert_eq!(gate["hookSpecificOutput"]["permissionDecision"], "deny");
    ticks(&w, "looks", {
        let mut looks = 0;
        move |_| {
            looks += 1;
            looks > 5
        }
    })
    .await;
    assert_eq!(typed(root), [] as [&str; 0]);
    assert_eq!(phase(&w), Some(Phase::Open));
    assert!(withdrawn(&w).is_empty());
    // Its card is still the person's to answer; the Escape owed is not
    // pressed in a Claude Code that stopped by then.
    choose(&w, &question, "Deliver");
    ticks(&w, "delivered", |w| {
        phase(w).is_none() && w.gate("c1", &call).is_none()
    })
    .await;
    assert_eq!(typed(root), ["deliver 1"]);
    w.stop();
}

#[tokio::test]
async fn the_rule_is_listed_and_goes_at_once() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    w.record_peers_rule("c1", Some("chat"), "cc_msg_1").unwrap();
    // Said twice, it is one rule.
    w.record_peers_rule("c1", Some("chat"), "cc_msg_2").unwrap();
    let listed = w.permissions_list("c1").unwrap();
    let rules = listed["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["where"] == "session")
        .unwrap()["rules"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(rules.len(), 1, "{rules:?}");
    assert_eq!(rules[0]["kind"], "peer_messages");
    assert_eq!(rules[0]["text"], "Messages from other conversations");
    let id = rules[0]["id"].as_str().unwrap();
    let removed = w.permissions_remove("c1", id).await.unwrap();
    assert_eq!(removed, json!({ "removed": true, "state": "removed" }));
    assert!(!w.peers_ruled("c1"));
}

// Prevents: "Delivered" on a message Claude Code dropped as it was let
// through (2.1.357: it reads as the sender's one before it), or on one
// nothing says Claude gets.
#[tokio::test]
async fn a_message_claude_code_dropped_is_not_said_delivered() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    hold(root, 1, "one");
    let lines = std::fs::read_to_string(root.join("lines/1")).unwrap();
    let mut said: Value = serde_json::from_str(lines.lines().next().unwrap()).unwrap();
    said["content"] = json!(
        "That held message was NOT delivered: this session's inbox guard (per-sender rate limit or queue capacity) had no room for it when you approved, so it was dropped."
    );
    std::fs::write(root.join("lines/1"), format!("{said}\n")).unwrap();
    let first = card(&w, 1).await;
    choose(&w, &first, "Deliver");
    ticks(&w, "dropped", |w| {
        phase(w).is_none() && relays(w).len() == 2
    })
    .await;
    assert_eq!(
        relays(&w)[1],
        (json!(first), json!("applied"), json!("dropped"))
    );
    // Nothing said at all.
    hold(root, 2, "two");
    std::fs::write(root.join("lines/2"), "").unwrap();
    let second = card(&w, 2).await;
    choose(&w, &second, "Deliver");
    ticks(&w, "gone", |w| phase(w).is_none() && relays(w).len() == 4).await;
    assert_eq!(
        relays(&w)[3],
        (json!(second), json!("applied"), json!("closed_in_terminal"))
    );
    assert!(told(&w).is_empty());
    w.stop();
}

// Prevents: a key pressed again into a Claude Code that is slow to take it:
// both move the selection later, and the Enter for "Deliver" declines.
#[tokio::test]
async fn a_key_is_not_pressed_again_before_it_is_taken() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    std::fs::write(root.join("deaf"), "").unwrap();
    hold(root, 1, "one");
    let question = card(&w, 1).await;
    choose(&w, &question, "Deliver");
    ticks(&w, "failed", |w| {
        relays(w).last().is_some_and(|r| r.1 == "failed")
    })
    .await;
    assert_eq!(
        relays(&w).last().unwrap().2,
        "Claude Code did not take the key"
    );
    assert_eq!(typed(root), ["arrow"]);
    w.stop();
}

// Prevents: an Enter pressed twice into a Claude Code that hangs, the second
// of which answers a message the person has not seen.
#[tokio::test]
async fn an_answer_given_again_presses_enter_once() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    hold(root, 1, "one");
    hold(root, 2, "two");
    let first = card(&w, 1).await;
    std::fs::write(root.join("frozen"), "").unwrap();
    // Past the key it may be waiting for.
    sleep_ms(300).await;
    choose(&w, &first, "Decline");
    let failed =
        |n: usize| move |w: &Worker| relays(w).iter().filter(|r| r.1 == "failed").count() == n;
    ticks(&w, "failed", failed(1)).await;
    assert_eq!(w.retry_held("c1", &first).await, Some(false));
    assert_eq!(
        relays(&w).last().unwrap().2,
        "Claude Code did not take the key"
    );
    std::fs::remove_file(root.join("frozen")).unwrap();
    let second = card(&w, 2).await;
    assert_ne!(first, second);
    assert_eq!(typed(root), ["deny 1"]);
    assert_eq!(
        relays(&w).last().unwrap(),
        &(json!(first), json!("applied"), json!("declined"))
    );
    w.stop();
}

/// [`hold`], of a message its dialog does not draw as it is: `rows`.
fn hold_cut(root: &Path, n: u32, text: &str, rows: &[&str]) {
    hold(root, n, text);
    let (lines, chars) = (text.split('\n').count(), text.encode_utf16().count());
    let file = root.join("t.jsonl");
    let said = std::fs::read_to_string(&file).unwrap();
    let mut held: Value = serde_json::from_str(said.lines().last().unwrap()).unwrap();
    let (first, whole) = (rows[0], format!("«{text}»"));
    held["content"] = json!(held["content"].as_str().unwrap().replace(
        &whole,
        &format!(
            "«{first}» …[{lines} line, {chars} chars total — expand to review before approving]"
        ),
    ));
    let kept: Vec<&str> = said.lines().take(said.lines().count() - 1).collect();
    std::fs::write(
        &file,
        format!(
            "{}{held}\n",
            kept.iter().map(|l| format!("{l}\n")).collect::<String>()
        ),
    )
    .unwrap();
    let drawn: String = rows.iter().map(|row| format!(" │ {row}\n")).collect();
    std::fs::write(
        root.join(format!("msgs/{n}")),
        format!("{drawn} │ …[{lines} line, {chars} chars total — full body will be delivered on approve]\n"),
    )
    .unwrap();
}

/// The sender's `SendMessage` of `text`, `ago` milliseconds before now, and
/// its answer.
fn sent(root: &Path, id: &str, text: &str, ago: u64) {
    use std::io::Write;
    let at = |ago: u64| stamp(now_ms() - ago);
    let dir = root.join("slot/projects/-w-acme-api");
    std::fs::create_dir_all(&dir).unwrap();
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(dir.join("52cd752c-28a9-4046-a023-4a883b0a6720.jsonl"))
        .unwrap();
    let call = json!({ "type": "assistant", "timestamp": at(ago), "message": { "role": "assistant", "content": [
        { "type": "tool_use", "id": id, "name": "SendMessage",
          "input": { "to": "Webhook retries", "summary": "x", "message": text } } ] } });
    let answer = json!({ "type": "user", "timestamp": at(ago.saturating_sub(20)), "message": { "role": "user", "content": [
        { "type": "tool_result", "tool_use_id": id, "content": [{ "type": "text", "text": "{\"success\":true}" }] } ] } });
    writeln!(file, "{call}\n{answer}").unwrap();
}

fn held_message(w: &Worker, n: usize) -> Value {
    calls_to(w, "harness::ask::open")[n - 1]["request"]["held_message"].clone()
}

// Prevents: a text the sender sent before, of the same shape, shown as the
// one Claude gets.
#[tokio::test]
async fn only_a_text_sent_just_now_is_the_messages() {
    let start = "Merge the retry work once CI is green, then tell me how the release goes";
    let (old, new) = (format!("{start}: ship it."), format!("{start}: drop it."));
    for (sent_now, body) in [(false, format!("{start}…")), (true, new.clone())] {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        known_sender(root);
        sent(root, "t1", &old, 600_000);
        if sent_now {
            sent(root, "t2", &new, 20);
        }
        hold_cut(root, 1, &new, &[start]);
        card(&w, 1).await;
        let shown = held_message(&w, 1);
        assert_eq!(
            (&shown["complete"], &shown["body"]),
            (&json!(sent_now), &json!(body))
        );
        assert_eq!(shown["sender"]["where"], "this_computer");
        w.stop();
    }
}

// Prevents: characters nobody sees left out of the card, or of what the
// conversation says Claude read.
#[tokio::test]
async fn hidden_characters_are_said_before_and_after() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    known_sender(root);
    let text = "Check the build.\u{e0069}\u{e0067}\u{e006e}";
    let marked = "Check the build.⟦3 hidden characters⟧";
    sent(root, "t1", text, 20);
    hold_cut(root, 1, text, &["Check the build."]);
    read_from(root, 1, std::process::id());
    let question = card(&w, 1).await;
    let shown = held_message(&w, 1);
    assert_eq!(
        (&shown["body"], &shown["hidden_chars"], &shown["complete"]),
        (&json!(marked), &json!(3), &json!(true))
    );
    choose(&w, &question, "Deliver");
    ticks(&w, "delivered", |w| {
        told(w).len() == 1 && phase(w).is_none()
    })
    .await;
    let entry = &told(&w)[0];
    assert_eq!(
        entry["message"]["content"][0]["text"],
        format!("[notification] Message from Release checklist\n\n{marked}")
    );
    assert_eq!(entry["origin"]["peer_message"]["hidden_chars"], 3);
    // The number the card said, not the marked text's.
    assert_eq!(shown["chars_total"], 22);
    assert_eq!(entry["origin"]["peer_message"]["chars_total"], 22);
    assert_eq!(
        entry["origin"]["peer_message"]["question_id"],
        json!(question)
    );
    w.stop();
}

/// Claude Code reads the prompt `turn`, now.
fn reads_prompt(root: &Path, turn: &str) {
    use std::io::Write;
    let line = json!({
        "type": "user", "uuid": uuid::Uuid::new_v4().to_string(), "timestamp": chrono_now(),
        "promptId": turn, "turnPromptId": turn, "isMeta": true,
        "message": { "role": "user", "content": "Another Claude session sent a message" },
    });
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(root.join("t.jsonl"))
        .unwrap();
    writeln!(file, "{line}").unwrap();
}

// Prevents: the turn that comes after a Stop, or the one the delivered
// message starts, refused a call or interrupted for it.
#[tokio::test]
async fn a_stop_is_only_for_the_turn_it_stopped() {
    let call = json!({ "session_id": "u1", "tool_name": "Bash", "tool_input": { "command": "ls" }, "cwd": "/w" });
    let looks = async |w: &Arc<Worker>| {
        let mut looks = 0;
        ticks(w, "looks", move |_| {
            looks += 1;
            looks > 8
        })
        .await
    };
    for goes_on in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        reads_prompt(root, "p1");
        hold(root, 1, "one");
        card(&w, 1).await;
        std::fs::write(root.join("busy"), "").unwrap();
        w.on_cancel(json!({ "session_id": "c1", "turn_id": "t1" }))
            .await;
        assert!(w.gate("c1", &call).is_some());
        // The turn's end here is not Claude Code's: it still has to stop.
        w.with("c1", |s| s.turn = None);
        assert!(w.gate("c1", &call).is_some());
        if goes_on {
            reads_prompt(root, "p2");
        }
        // Answered in the terminal.
        std::fs::remove_file(root.join("msgs/1")).unwrap();
        ticks(&w, "closed", |w| phase(w).is_none()).await;
        looks(&w).await;
        assert_eq!(w.gate("c1", &call), None);
        let pressed = if goes_on { vec![] } else { vec!["escape"] };
        assert_eq!(typed(root), pressed, "{goes_on}");
        w.stop();
    }
}

// Prevents: a message let through after a Stop read in the turn that was
// stopped, where the first call it asks for is refused. Escape ends that
// turn, and Claude Code reads what waits in one of its own (measured).
#[tokio::test]
async fn what_is_delivered_after_a_stop_is_not_stopped() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    reads_prompt(root, "p1");
    hold(root, 1, "one");
    // Let go of at once, and read once the call that runs ends.
    let lines = std::fs::read_to_string(root.join("lines/1")).unwrap();
    let released = lines.lines().next().unwrap();
    std::fs::write(root.join("lines/1"), format!("{released}\n")).unwrap();
    let question = card(&w, 1).await;
    std::fs::write(root.join("busy"), "").unwrap();
    w.on_cancel(json!({ "session_id": "c1", "turn_id": "t1" }))
        .await;
    choose(&w, &question, "Deliver");
    ticks(&w, "stopped", |_| typed(root).len() == 2).await;
    assert_eq!(typed(root), ["deliver 1", "escape"]);
    assert_eq!(w.with("c1", |s| s.stop_owed.is_some()), Some(false));
    w.stop();
}

// Prevents: "Declined" said of a message still up, another that reads the
// same waiting behind it, because Claude Code drew something.
#[tokio::test]
async fn declined_is_said_only_once_the_key_was_taken() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    hold(root, 1, "Is CI green?");
    hold(root, 2, "Is CI green?");
    let first = card(&w, 1).await;
    std::fs::write(root.join("frozen"), "").unwrap();
    sleep_ms(300).await;
    choose(&w, &first, "Decline");
    ticks(&w, "said", |w| relays(w).len() == 2).await;
    assert_eq!(relays(&w)[1].1, "failed", "{:?}", relays(&w));
    std::fs::remove_file(root.join("frozen")).unwrap();
    sleep_ms(500).await;
    assert_eq!(typed(root), ["deny 1"]);
    // Given again: the first is gone, and the second is asked about.
    assert_eq!(w.retry_held("c1", &first).await, Some(true));
    let second = card(&w, 2).await;
    assert_ne!(first, second);
    w.stop();
}

// Prevents: a turn stopped while its message waits under a held message's
// dialog going on waiting for ever; or its text left in the prompt, for the
// next message to be typed after.
#[tokio::test]
async fn a_stop_ends_what_waits_under_the_dialog() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    w.attach("c1", "ab12cd34").await.unwrap();
    let pane = w.pane("c1").unwrap();
    let until = async |text: &str| {
        let end = now_ms() + 5_000;
        while !pane.screen().contains(text) && now_ms() < end {
            sleep_ms(20).await;
        }
    };
    until("shortcuts").await;
    // Between its paste and its Enter.
    std::fs::write(root.join("under"), " one\n").unwrap();
    let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let typing = tokio::spawn({
        let (pane, stopped) = (pane.clone(), stopped.clone());
        async move {
            pane.paste_and_enter("hello", || {
                stopped.load(std::sync::atomic::Ordering::SeqCst)
            })
            .await
        }
    });
    until("esc to cancel").await;
    sleep_ms(500).await;
    assert!(!typing.is_finished());
    stopped.store(true, std::sync::atomic::Ordering::SeqCst);
    let done = tokio::time::timeout(std::time::Duration::from_secs(2), typing).await;
    assert!(!done.expect("still waits").unwrap().unwrap());
    let erased = |root: &Path| typed(root).iter().filter(|k| *k == "key \u{7f}").count();
    let entered = |root: &Path| {
        typed(root)
            .iter()
            .filter(|k| k.starts_with("deny") || k.starts_with("enter"))
            .count()
    };
    assert_eq!((erased(root), entered(root)), (0, 0));
    std::fs::remove_file(root.join("msgs/1")).unwrap();
    ticks(&w, "erased", |_| erased(root) == 6).await;
    assert_eq!(entered(root), 0);
    // Stopped before any of it was pasted: nothing is.
    hold(root, 2, "two");
    until("esc to cancel").await;
    // Every key of before taken.
    sleep_ms(1_000).await;
    let before = typed(root).len();
    assert!(!pane.paste_and_enter("hello", || true).await.unwrap());
    assert_eq!(typed(root).len(), before);
    // Stopped after it, and the next message typed before any look: the
    // draft goes first, also when that one waits for the dialog to go.
    std::fs::remove_file(root.join("msgs/2")).unwrap();
    for (n, waits) in [(3, false), (4, true)] {
        until("shortcuts").await;
        let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let typing = tokio::spawn({
            let (pane, stopped) = (pane.clone(), stopped.clone());
            async move {
                pane.paste_and_enter("bye", || stopped.load(std::sync::atomic::Ordering::SeqCst))
                    .await
            }
        });
        sleep_ms(60).await;
        hold(root, n, "three");
        until("esc to cancel").await;
        sleep_ms(1_000).await;
        stopped.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(!typing.await.unwrap().unwrap());
        let (before, sent) = (typed(root).len(), entered(root));
        let goes = async {
            sleep_ms(300).await;
            std::fs::remove_file(root.join(format!("msgs/{n}"))).unwrap();
            until("shortcuts").await;
        };
        let next = pane.paste_and_enter("ok", || false);
        let next = if waits {
            tokio::join!(next, goes).0
        } else {
            goes.await;
            next.await
        };
        assert!(next.unwrap());
        let end = now_ms() + 5_000;
        while entered(root) == sent && now_ms() < end {
            sleep_ms(20).await;
        }
        let keys = typed(root)[before..].to_vec();
        assert_eq!(keys[..4], ["key \u{7f}"; 4], "{keys:?}");
        assert_eq!(keys.last().unwrap(), "enter at the prompt");
    }
    // With the person's words behind it, it stays.
    std::fs::write(root.join("under"), " five\n").unwrap();
    assert!(!pane.paste_and_enter("mind", || true).await.unwrap());
    std::fs::remove_file(root.join("msgs/1")).unwrap();
    until("❯ mind").await;
    pane.write(b" me").unwrap();
    until("❯ mind me").await;
    let before = erased(root);
    pane.erase_left().unwrap();
    sleep_ms(500).await;
    assert_eq!(erased(root), before);
    // Nor is the next one typed behind them, once it waited for a dialog.
    hold(root, 5, "five");
    until("esc to cancel").await;
    let before = typed(root).len();
    let goes = async {
        sleep_ms(300).await;
        std::fs::remove_file(root.join("msgs/5")).unwrap();
    };
    let (sent, ()) = tokio::join!(pane.paste_and_enter("ok", || false), goes);
    assert!(!sent.unwrap());
    sleep_ms(500).await;
    assert_eq!(typed(root).len(), before, "{:?}", typed(root));
    w.stop();
}

// Prevents: an image left in the prompt without its Enter, once the person
// answered the dialog that came over it: Claude Code draws it as `[Image #1]`
// (2.1.358).
#[tokio::test]
async fn an_image_under_the_dialog_is_sent_after_it() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    w.attach("c1", "ab12cd34").await.unwrap();
    let pane = w.pane("c1").unwrap();
    let until = async |what: &str, done: &dyn Fn() -> bool| {
        let end = now_ms() + 10_000;
        while !done() {
            assert!(now_ms() < end, "{what}: {:?}", typed(root));
            sleep_ms(20).await;
        }
    };
    until("no prompt", &|| pane.screen().contains("shortcuts")).await;
    std::fs::write(root.join("under"), " one\n").unwrap();
    let typing = tokio::spawn({
        let pane = pane.clone();
        async move { pane.paste_and_enter("/tmp/a.png", || false).await }
    });
    until("not pasted", &|| typed(root).iter().any(|k| k == "key g")).await;
    until("no dialog", &|| pane.screen().contains("esc to cancel")).await;
    sleep_ms(500).await;
    assert!(!typing.is_finished());
    std::fs::remove_file(root.join("msgs/1")).unwrap();
    assert!(typing.await.unwrap().unwrap());
    until("not sent", &|| {
        typed(root).iter().any(|k| k == "enter at the prompt")
    })
    .await;
    w.stop();
}

// Prevents: the first call of the next turn refused, its prompt's line not
// read yet when it asks.
#[tokio::test]
async fn another_turns_first_call_is_not_refused() {
    use crate::cli::hooks::{Abort, GATE};
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    w.with("c1", |s| s.claude_session_id = Some("u1".into()));
    reads_prompt(root, "p1");
    w.catch_up("c1").await;
    let hook = async |event: Value| {
        let mut event = event;
        event["session_id"] = json!("u1");
        event["cwd"] = json!(root.join("acme-web"));
        w.on_hook(event, Abort::default()).await
    };
    let call = json!({ "hook_event_name": "PreToolUse", GATE: true, "tool_name": "Bash",
                       "tool_input": { "command": "ls" } });
    let owe = || {
        w.with("c1", |s| s.stop_owed = Some(Owed::now(s)));
    };
    owe();
    assert!(hook(call.clone()).await.is_some());
    // The same turn takes a message in: still the one that was stopped.
    let submit = |turn: &str| json!({ "hook_event_name": "UserPromptSubmit", "prompt": "hi", "prompt_id": turn });
    hook(submit("p1")).await;
    assert!(hook(call.clone()).await.is_some());
    hook(submit("p2")).await;
    assert_eq!(hook(call.clone()).await, None);
    // By its line alone, where no hook says it.
    owe();
    sleep_ms(5).await;
    reads_prompt(root, "p3");
    assert_eq!(hook(call.clone()).await, None);
    // A line from before the Stop, read after it.
    reads_prompt(root, "p4");
    sleep_ms(5).await;
    owe();
    assert!(hook(call).await.is_some());
    w.stop();
}

/// The next worker on the same state, after this one's last save, its calls
/// recorded; the session's terminal and transcript as they are.
async fn restarted(w: &Arc<Worker>, root: &Path) -> Arc<Worker> {
    w.save_now().await.unwrap();
    w.stop();
    let script = std::fs::read_to_string(root.join("claude")).unwrap();
    let next = fake_worker_with(root, &script);
    next.world().sessions.clear();
    // Where Claude Code has it.
    let slug = crate::cli::worker::slug_for(&root.join("acme-web").to_string_lossy());
    let project = root.join("slot/projects").join(slug);
    std::fs::create_dir_all(&project).unwrap();
    let _ = std::os::unix::fs::symlink(root.join("t.jsonl"), project.join("u1.jsonl"));
    next.load_state().await;
    next.mark_resumed();
    next
}

fn accepts(root: &Path) -> bool {
    crate::cli::inbox::accepts(&root.join("slot"))
}

const HERE: &str = "Always deliver in this conversation";
const EVERYWHERE: &str = "Always deliver in every conversation";

/// A card whose answer, one that keeps something for later messages, was
/// kept and could not be given.
async fn kept_not_given(root: &Path, everywhere: bool) -> (Arc<Worker>, String) {
    let w = worker(root);
    for flag in ["strict", "stuck"] {
        std::fs::write(root.join(flag), "").unwrap();
    }
    hold(root, 1, "one");
    let question = card(&w, 1).await;
    w.with("c1", |s| {
        let h = s.held.as_mut().unwrap();
        h.request = held::card(&h.dialog, &h.sender, None, true, 1, None);
        let options = h.request["questions"][0]["options"].as_array_mut().unwrap();
        options.push(json!({ "label": HERE }));
    });
    let label = if everywhere { EVERYWHERE } else { HERE };
    assert_eq!(choose(&w, &question, label)["delivered"], true);
    ticks(&w, "failed", |w| phase(w) == Some(Phase::Failed)).await;
    // Kept for later messages, this one not given yet.
    assert_eq!(
        (accepts(root), w.peers_ruled("c1")),
        (everywhere, !everywhere)
    );
    (w, question)
}

/// What the harness was last told about a card: its state, its choice and
/// how it went.
fn last_told(w: &Worker) -> [Value; 3] {
    let relay = calls_to(w, "harness::ask::relay").pop().unwrap();
    ["state", "choice", "detail"].map(|key| relay[key].clone())
}

// Prevents: "Always" written again after the person took it back, by the
// Try again of the card it was chosen on; or that card saying "From now on,
// every conversation gets messages without asking" of a message delivered
// and no more.
#[tokio::test]
async fn what_was_taken_back_stays_so_when_the_answer_is_given_again() {
    enum Back {
        No,
        Off,
        ByHand,
        /// While the worker was down, in the middle of keeping it.
        Midway,
    }
    for (everywhere, back) in [
        (true, Back::Off),
        (true, Back::ByHand),
        (true, Back::Midway),
        (true, Back::No),
        (false, Back::Off),
        (false, Back::Midway),
        (false, Back::No),
    ] {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let (w, question) = kept_not_given(root, everywhere).await;
        let settings = root.join("slot/settings.json");
        let stays = matches!(back, Back::No);
        let midway = matches!(back, Back::Midway);
        match back {
            Back::No => {}
            Back::Off if everywhere => drop(w.inbox_set(false).await.unwrap()),
            _ if everywhere => std::fs::write(&settings, "{}").unwrap(),
            _ => {
                let listed = w.permissions_list("c1").unwrap();
                let groups = listed["groups"].as_array().unwrap();
                let rule = groups.iter().find(|g| g["where"] == "session").unwrap();
                let rule = rule["rules"][0]["id"].as_str().unwrap().to_string();
                w.permissions_remove("c1", &rule).await.unwrap();
            }
        }
        if midway {
            let over = [(settings, Value::Null)].into_iter().filter(|_| everywhere);
            let writing = Grant::Writing(over.collect());
            w.with("c1", |s| s.held.as_mut().unwrap().grant = writing);
        }
        std::fs::remove_file(root.join("stuck")).unwrap();
        // Over a restart too.
        let w = restarted(&w, root).await;
        w.attach("c1", "ab12cd34").await.unwrap();
        if midway {
            assert_eq!(w.retry_held("c1", &question).await, Some(false));
            let [state, _, why] = last_told(&w);
            assert_eq!(state, "failed");
            assert!(why.as_str().unwrap().contains("delivers only this one"));
        }
        assert_eq!(w.retry_held("c1", &question).await, Some(true));
        assert_eq!(typed(root).last().unwrap(), "deliver 1");
        assert_eq!(
            (accepts(root), w.peers_ruled("c1")),
            (stays && everywhere, stays && !everywhere)
        );
        let said = match (stays, everywhere) {
            (false, _) => "Deliver",
            (true, true) => EVERYWHERE,
            (true, false) => HERE,
        };
        assert_eq!(last_told(&w), ["applied", said, "delivered"]);
        w.stop();
    }
}

// Prevents: the same words on a card that failed, once its dialog was
// answered in the terminal.
#[tokio::test]
async fn a_card_closed_in_the_terminal_says_always_only_where_it_stands() {
    for off in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let (w, _) = kept_not_given(root, true).await;
        if off {
            w.inbox_set(false).await.unwrap();
        }
        std::fs::remove_file(root.join("msgs/1")).unwrap();
        ticks(&w, "closed", |w| {
            phase(w).is_none() && last_told(w)[0] == "applied"
        })
        .await;
        let said = if off { "Deliver" } else { EVERYWHERE };
        assert_eq!(last_told(&w), ["applied", said, "declined"]);
        w.stop();
    }
}

// Prevents: what a message was delivered with told otherwise, because the
// person took it back before the harness could be told.
#[tokio::test]
async fn what_is_taken_back_after_the_delivery_is_told_as_it_was() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    std::fs::write(root.join("strict"), "").unwrap();
    reply(&w, "harness::ask::relay", |p| {
        match p["state"] == "applied" {
            true => json!({ "__error": "timeout" }),
            false => json!({}),
        }
    });
    hold(root, 1, "one");
    let question = card(&w, 1).await;
    choose(&w, &question, EVERYWHERE);
    ticks(&w, "given", |w| phase(w).is_none()).await;
    w.inbox_set(false).await.unwrap();
    assert!(!accepts(root));
    let w = restarted(&w, root).await;
    assert_eq!(w.retry_held("c1", &question).await, Some(true));
    assert_eq!(last_told(&w), ["applied", EVERYWHERE, "delivered"]);
    w.stop();
}

// Prevents: "every conversation" said off for good while an answer given
// before, still on disk, turns it on again after a restart.
#[tokio::test]
async fn off_says_when_an_earlier_answer_may_turn_it_on_again() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    std::fs::write(root.join("strict"), "").unwrap();
    hold(root, 1, "one");
    let question = card(&w, 1).await;
    let settings = root.join("slot/settings.json");
    std::fs::write(&settings, "not json").unwrap();
    choose(&w, &question, EVERYWHERE);
    ticks(&w, "failed", |w| phase(w) == Some(Phase::Failed)).await;
    w.save_now().await.unwrap();
    let on_disk = || {
        let saved = std::fs::read(root.join("state/sessions.json")).unwrap();
        let saved: Value = serde_json::from_slice(&saved).unwrap();
        saved["sessions"][0]["held"]["grant"].clone()
    };
    assert_eq!(on_disk(), "due");
    // Nothing can be saved now.
    let blocked = root.join("state/sessions.json.tmp");
    std::fs::create_dir_all(&blocked).unwrap();
    // The second time too, with nothing new to save.
    for _ in 0..2 {
        std::fs::write(&settings, r#"{"crossSessionInbound":"accept"}"#).unwrap();
        let why = w.inbox_set(false).await.unwrap_err().to_string();
        assert!(why.contains("may turn it on again"), "{why}");
        assert_eq!((accepts(root), on_disk()), (false, json!("due")));
    }
    std::fs::remove_dir(&blocked).unwrap();
    w.inbox_set(false).await.unwrap();
    assert_eq!(on_disk(), "done");
    w.stop();
}

// Prevents: a worker that starts again in the middle of that answer writing
// the setting anew where the person turned it off meanwhile, or leaving it
// on for some conversations; or one that never wrote it forgetting it.
#[tokio::test]
async fn a_restart_in_the_middle_never_writes_the_setting_again() {
    enum Then {
        Whole,
        Part,
        TakenBack,
        NotBegun,
        OffFirst,
    }
    for then in [
        Then::Whole,
        Then::Part,
        Then::TakenBack,
        Then::NotBegun,
        Then::OffFirst,
    ] {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let w = worker(root);
        std::fs::write(root.join("strict"), "").unwrap();
        hold(root, 1, "one");
        let question = card(&w, 1).await;
        let (main, studio) = (root.join("slot"), root.join("studio"));
        std::fs::create_dir_all(&studio).unwrap();
        let files = [main.join("settings.json"), studio.join("settings.json")];
        let on = "{\n  \"crossSessionInbound\": \"accept\"\n}\n";
        let written: &[usize] = match then {
            Then::Whole => &[0, 1],
            Then::Part => &[0],
            _ => &[],
        };
        for at in written {
            std::fs::write(&files[*at], on).unwrap();
        }
        w.with("c1", |s| {
            let h = s.held.as_mut().unwrap();
            h.phase = Phase::Answering;
            h.choice = Some(Choice::AlwaysEverywhere);
            if !matches!(then, Then::NotBegun | Then::OffFirst) {
                let over = files.iter().map(|f| (f.clone(), Value::Null));
                h.grant = Grant::Writing(over.collect());
            }
        });
        let w = restarted(&w, root).await;
        if matches!(then, Then::OffFirst) {
            w.inbox_set(false).await.unwrap();
        }
        assert!(w.held_resumed("c1").await);
        ticks(&w, "said", |w| relays(w).len() == 2).await;
        let (_, state, detail) = relays(&w)[1].clone();
        let on = [&main, &studio].map(|dir| crate::cli::inbox::accepts(dir));
        match then {
            Then::Whole => assert_eq!((state, on), (json!("applied"), [true, true])),
            // The worker knows one folder.
            Then::NotBegun => assert_eq!((state, on), (json!("applied"), [true, false])),
            Then::OffFirst => assert_eq!((state, on), (json!("applied"), [false, false])),
            Then::Part | Then::TakenBack => {
                assert_eq!((state, on), (json!("failed"), [false, false]));
                assert!(detail.as_str().unwrap().contains("delivers only this one"));
                assert_eq!(typed(root), [] as [&str; 0]);
                assert_eq!(w.retry_held("c1", &question).await, Some(true));
                assert!(!accepts(root));
            }
        }
        assert_eq!(typed(root), ["deliver 1"]);
        let said = match then {
            Then::Whole | Then::NotBegun => EVERYWHERE,
            _ => "Deliver",
        };
        assert_eq!(last_told(&w), ["applied", said, "delivered"]);
        w.stop();
    }
}

// Prevents: the setting written with nothing on disk that says so, which a
// worker that starts again would write a second time.
#[tokio::test]
async fn a_choice_that_cannot_be_saved_is_not_kept() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    hold(root, 1, "one");
    let question = card(&w, 1).await;
    // Its file cannot be written.
    std::fs::create_dir_all(root.join("state/sessions.json.tmp")).unwrap();
    choose(&w, &question, "Always deliver in every conversation");
    ticks(&w, "failed", |w| phase(w) == Some(Phase::Failed)).await;
    assert!(!accepts(root));
    std::fs::remove_dir(root.join("state/sessions.json.tmp")).unwrap();
    let retry = tokio::spawn({
        let (w, question) = (w.clone(), question.clone());
        async move { w.retry_held("c1", &question).await }
    });
    let end = now_ms() + 5_000;
    while !accepts(root) && now_ms() < end {
        sleep_ms(1).await;
    }
    // Written, and what is on disk says so already.
    let saved = std::fs::read(root.join("state/sessions.json")).unwrap();
    let saved: Value = serde_json::from_slice(&saved).unwrap();
    let grant = &saved["sessions"][0]["held"]["grant"];
    assert!(*grant == "done" || grant["writing"].is_array(), "{grant}");
    assert_eq!(retry.await.unwrap(), Some(true));
    assert!(accepts(root));
    w.stop();
}

// Prevents: a card that stays "applying", or a Try again that finds nothing,
// when the harness was away as its answer was given; or a second key for it.
#[tokio::test]
async fn how_a_card_went_is_told_until_the_harness_has_it() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    let down = |w: &Worker| {
        reply(w, "harness::ask::relay", |p| {
            match p["state"] == "applied" {
                true => json!({ "__error": "timeout" }),
                false => json!({}),
            }
        })
    };
    let due = |w: &Worker| w.with("c1", |s| s.due.len()).unwrap();
    down(&w);
    hold(root, 1, "one");
    let first = card(&w, 1).await;
    choose(&w, &first, "Deliver");
    ticks(&w, "given", |w| phase(w).is_none()).await;
    assert_eq!(due(&w), 1);
    // Try again says how it is: not there yet.
    assert_eq!(w.retry_held("c1", &first).await, Some(false));
    let w = restarted(&w, root).await;
    let said = (json!(first), json!("applied"), json!("delivered"));
    assert_eq!(due(&w), 1);
    assert_eq!(w.retry_held("c1", &first).await, Some(true));
    assert_eq!(relays(&w), [said]);
    assert_eq!(w.retry_held("c1", &first).await, None);
    assert_eq!(typed(root), ["deliver 1"]);

    // One that failed, then closed in the terminal; the tick tells it.
    down(&w);
    w.with("c1", |s| s.turn = Some(Turn::new("t2", now_ms())));
    std::fs::write(root.join("stuck"), "").unwrap();
    hold(root, 2, "two");
    let second = card(&w, 1).await;
    choose(&w, &second, "Deliver");
    ticks(&w, "failed", |w| phase(w) == Some(Phase::Failed)).await;
    std::fs::remove_file(root.join("msgs/2")).unwrap();
    ticks(&w, "closed", |w| phase(w).is_none() && due(w) == 1).await;
    reply(&w, "harness::ask::relay", |_| json!({}));
    ticks(&w, "told", |w| due(w) == 0).await;
    let (question, state, _) = relays(&w).pop().unwrap();
    assert_eq!((question, state), (json!(second), json!("applied")));
    w.stop();
}

// Prevents: the conversation left running by a message that only chose on a
// card, when the choice could not be given.
#[tokio::test]
async fn an_answer_by_message_that_fails_ends_its_turn() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    std::fs::write(root.join("stuck"), "").unwrap();
    hold(root, 1, "one");
    let question = card(&w, 1).await;
    w.with("c1", |s| s.turn = None);
    reply(
        &w,
        "harness::ask::answer",
        |_| json!({ "outcome": "not_delivered" }),
    );
    w.on_turn(turn("t2", "Message: Deliver")).await;
    ticks(&w, "ended", |w| w.with("c1", |s| s.turn.is_none()).unwrap()).await;
    assert_eq!(phase(&w), Some(Phase::Failed));
    let ends = crate::cli::worker::tests_support::turn_reports(&w);
    assert_eq!(ends.last().unwrap(), &("t2".into(), "completed".into()));
    std::fs::remove_file(root.join("stuck")).unwrap();
    assert_eq!(w.retry_held("c1", &question).await, Some(true));
    w.stop();
}

// Prevents: a Stop that is for the turn before the one that ran, whose line
// was read late; or one dropped for a line of long ago.
#[tokio::test]
async fn a_stop_is_for_the_turn_that_ran_as_it_came() {
    let mut s = Sess::new("c1", "/w/acme-web");
    prompt_began(&mut s, "p1", 100);
    let owed = Owed::now(&s);
    let at = owed.at;
    s.stop_owed = Some(owed);
    let calls = |s: &Sess, prompt: &str| {
        let owed = s.stop_owed.as_ref()?;
        owed.is_for(&json!({ "prompt_id": prompt }))
    };
    assert_eq!(calls(&s, "p1"), Some(true));
    prompt_began(&mut s, "p2", at - 5);
    assert_eq!(
        (calls(&s, "p1"), calls(&s, "p2")),
        (Some(false), Some(true))
    );
    prompt_began(&mut s, "p1", 100);
    assert_eq!(calls(&s, "p2"), Some(true));
    prompt_began(&mut s, "p3", at + 5);
    assert!(s.stop_owed.is_none());
}

/// The gate's answer to a call of the turn `prompt`, as its hook gets it.
async fn gate(w: &Arc<Worker>, root: &Path, prompt: Option<&str>) -> Option<Value> {
    use crate::cli::hooks::{Abort, GATE};
    let mut call = json!({ "hook_event_name": "PreToolUse", GATE: true, "session_id": "u1",
                           "cwd": root.join("acme-web"), "tool_name": "Bash",
                           "tool_input": { "command": "ls" } });
    if let Some(prompt) = prompt {
        call["prompt_id"] = json!(prompt);
    }
    w.on_hook(call, Abort::default()).await
}

// Prevents: a Stop forgotten as the worker starts again, or as another
// message's dialog comes up just before Escape is pressed; or one given with
// no terminal here.
#[tokio::test]
async fn a_stop_is_owed_until_it_is_pressed() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    reads_prompt(root, "p1");
    hold(root, 1, "one");
    card(&w, 1).await;
    let stop = json!({ "session_id": "c1", "turn_id": "t1" });
    let owed = |w: &Worker| w.with("c1", |s| s.stop_owed.is_some()).unwrap();
    // The dialog shows again after the look that did not find it.
    w.on_cancel(stop.clone()).await;
    let pane = w.pane("c1").unwrap();
    let busy = "✻ Working… (12s · esc to interrupt)\n────\n❯ \n────\n";
    for _ in 0..4 {
        w.stop_owed("c1", &pane, busy, false).await;
    }
    assert!(owed(&w));
    assert_eq!(typed(root), [] as [&str; 0]);

    let w = restarted(&w, root).await;
    assert!(gate(&w, root, Some("p1")).await.is_some());
    // No terminal is attached yet, and the turn runs again.
    w.with("c1", |s| {
        s.stop_owed = None;
        s.turn = Some(Turn::new("t1", now_ms()));
    });
    assert!(w.pane("c1").is_none());
    w.on_cancel(stop.clone()).await;
    assert!(gate(&w, root, Some("p1")).await.is_some());
    // Nor does another Stop, once the card closed, forget it.
    let held = w.with("c1", |s| s.held.take()).unwrap();
    w.on_cancel(stop).await;
    assert!(owed(&w));
    w.with("c1", |s| s.held = held);

    // The next prompt came while the worker was away.
    sleep_ms(5).await;
    reads_prompt(root, "p2");
    let w = restarted(&w, root).await;
    assert!(!owed(&w));
    w.stop();
}

// Prevents: the card of a message still held taken away by the harness, which
// ends the stopped turn itself when a worker that started again does not; or
// a later turn ended for that Stop.
#[tokio::test]
async fn a_stopped_turn_ends_after_a_restart_and_its_card_stays() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    reads_prompt(root, "p1");
    hold(root, 1, "one");
    let question = card(&w, 1).await;
    w.on_cancel(json!({ "session_id": "c1", "turn_id": "t1" }))
        .await;
    let resumed = async |w: &Arc<Worker>, turn: &'static str| {
        let w = restarted(w, root).await;
        let open = json!({ "entries": [{ "question_id": question, "state": "open" }] });
        reply(&w, "harness::ask::list", move |_| open.clone());
        reply(
            &w,
            "harness::status",
            move |_| json!({ "turn_id": turn, "status": "running" }),
        );
        w.resume_turns().await;
        w
    };
    let w = resumed(&w, "t2").await;
    assert_eq!(w.with("c1", |s| s.turn_id()).unwrap().unwrap(), "t2");
    let w = resumed(&w, "t1").await;
    assert!(w.with("c1", |s| s.turn.is_none()).unwrap());
    let ends = crate::cli::worker::tests_support::turn_reports(&w);
    assert_eq!(ends, [("t1".into(), "cancelled".into())]);
    assert!(w.with("c1", |s| s.stop_owed.is_some()).unwrap());
    assert_eq!(phase(&w), Some(Phase::Open));
    assert!(calls_to(&w, "harness::ask::withdraw").is_empty());
    w.stop();
}

// Prevents: the Stop missed because the Chat takes long to answer, past the
// time the gate has; or another turn's call refused for it, whatever of that
// turn was not heard.
#[tokio::test]
async fn the_gate_knows_the_stopped_turn_by_its_prompt() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = worker(root);
    reads_prompt(root, "p1");
    w.catch_up("c1").await;
    w.with("c1", |s| s.stop_owed = Some(Owed::now(s)));
    // A reply on its way to a Chat that is slow.
    reply(&w, "session::append", |_| json!({ "__wait_ms": 3_000 }));
    let reply_line = json!({
        "type": "assistant", "uuid": uuid::Uuid::new_v4().to_string(), "timestamp": chrono_now(),
        "message": { "id": "msg_1", "role": "assistant", "model": "claude-opus-5-6",
                     "content": [{ "type": "text", "text": "On it." }] },
    });
    let transcript = std::fs::read_to_string(root.join("t.jsonl")).unwrap();
    let whole = format!("{transcript}{reply_line}\n");
    std::fs::write(root.join("t.jsonl"), whole).unwrap();
    // The hook has 300 ms here.
    let at = std::time::Instant::now();
    assert!(gate(&w, root, Some("p1")).await.is_some());
    assert!(gate(&w, root, None).await.is_some());
    assert_eq!(gate(&w, root, Some("p2")).await, None);
    assert!(at.elapsed().as_millis() < 600, "{:?}", at.elapsed());
    w.stop();
}
