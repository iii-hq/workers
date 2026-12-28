//! A message that starts with `!`: Claude Code runs it in the shell, with no
//! call of the model's.
//!
//! Its transcript says so once the command is over, in two entries, a moment
//! before Claude's reply: `<bash-input>` with the command as it was typed, then
//! `<bash-stdout>` and `<bash-stderr>` with what it printed (2.1.339 to
//! 2.1.358). A command that worked has both streams in the first, one that
//! failed has both in the second, and no entry has the exit code. One stopped
//! before it was over has neither: Claude Code puts it back in its prompt,
//! still for the shell, where the next message would be typed behind it and run
//! with it ([`Worker::erase_stopped_command`]).
//!
//! The Chat gets what was printed as it gets a `/command`'s: a block of text.
//! It is no tool call there: the person ran it, not Claude.

use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde_json::Value;

use crate::cli::chat::{bounded, user_text, without_styles};
use crate::cli::worker::Worker;

/// What the Chat says of a command that printed nothing.
pub(crate) const NOTHING_PRINTED: &str = "The command printed nothing.";

/// `prompt` as it is typed, when the shell runs it.
pub(crate) fn typed(prompt: &str) -> Option<String> {
    Some(crate::cli::pane::typed_text(prompt)).filter(|typed| typed.starts_with('!'))
}

/// The command of a `<bash-input>` entry.
fn command(text: &str) -> Option<&str> {
    let command = text.strip_prefix("<bash-input>")?;
    Some(command.strip_suffix("</bash-input>")?.trim())
}

/// Whether `command` is the one of the message `typed`.
fn is_of(command: &str, typed: &str) -> bool {
    let typed = typed.strip_prefix('!').unwrap_or(typed);
    typed.split_whitespace().eq(command.split_whitespace())
}

/// What a `<bash-stdout>` entry says the command printed, empty for nothing.
fn printed(text: &str) -> Option<String> {
    static STREAM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"</?bash-std(?:out|err)>").unwrap());
    if !text.starts_with("<bash-std") {
        return None;
    }
    let streams: Vec<String> = STREAM
        .split(text)
        .map(stream)
        .filter(|stream| !stream.trim().is_empty())
        .collect();
    Some(bounded(streams.join("\n")))
}

/// One stream as the command printed it. What was too long for Claude Code is
/// its start, and the file that has it all.
fn stream(text: &str) -> String {
    let text = text.trim_matches(['\n', '\r']);
    let text = text
        .strip_prefix("<persisted-output>")
        .and_then(|saved| saved.strip_suffix("</persisted-output>"))
        .unwrap_or(text);
    if text == "(Bash completed with no output)" {
        return String::new();
    }
    // The last one last: `&amp;lt;` is a `&lt;` the command printed.
    without_styles(text)
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .trim_start_matches('\n')
        .trim_end()
        .to_string()
}

impl Worker {
    /// An entry about a command the person ran in the shell, answered true:
    /// what it printed goes where it ran, once however often the transcript is
    /// read. The command goes too when it was typed in the terminal: the Chat
    /// has its own message, with a file's name where the shell got a path.
    pub(crate) async fn on_shell(&self, id: &str, entry: &Value, text: &str) -> bool {
        // Words somebody sent that look like one.
        if entry["origin"]["kind"] == "human" {
            return false;
        }
        let uuid = entry["uuid"].as_str().unwrap_or_default();
        if let Some(command) = command(text) {
            let ours = self.with(id, |s| {
                let ours = s
                    .shell
                    .as_deref()
                    .is_some_and(|typed| is_of(command, typed));
                if ours {
                    s.shell = None;
                    s.prompt_owed = None;
                    if let Some(turn) = s.turn.as_mut().filter(|t| !t.untyped) {
                        turn.prompt_seen = true;
                    }
                }
                ours
            });
            if ours == Some(false) {
                let line = format!("Command in the terminal: !{command}");
                self.notice_as(id, format!("cc_n_{uuid}"), &line).await;
            }
            return true;
        }
        let Some(printed) = printed(text) else {
            return false;
        };
        if printed.is_empty() {
            self.notice_as(id, format!("cc_n_{uuid}"), NOTHING_PRINTED)
                .await;
        } else {
            // As it was printed, Claude Code's sign-in words too, as in a
            // tool's result: a file with "run /login" in it is that file.
            self.block(id, format!("cc_o_{uuid}"), &printed).await;
        }
        true
    }

    /// Takes a command that the Stop of `turn` ended before it was over out of
    /// Claude Code's prompt. Where the prompt is empty (the command was over
    /// after all), the keys do nothing. What cannot be erased now, with no
    /// terminal or under a dialog, goes before the next message is typed.
    pub(crate) fn erase_stopped_command(self: &Arc<Self>, id: &str, turn: &str) {
        let command = self.with(id, |s| {
            s.shell
                .clone()
                .filter(|_| s.turn_id().as_deref() == Some(turn))
        });
        let (Some(command), Some(pane)) = (command.flatten(), self.pane(id)) else {
            return;
        };
        if crate::cli::pane::open_dialog(&pane.screen()).is_some() {
            return;
        }
        pane.leave(command);
        if pane.erase_left().is_ok() {
            self.with(id, |s| s.shell = None);
            self.save_state();
        }
    }

    /// At the start, before the transcript is skipped to its end: a command
    /// that was over while the worker was away is not waited for any more.
    pub(crate) fn shell_over_while_away(&self, id: &str, end: u64) {
        let waits = self.with(id, |s| Some((s.offset, s.shell.clone()?)));
        let Some((offset, typed)) = waits.flatten() else {
            return;
        };
        let Some(file) = self.jsonl_path(id).filter(|_| end > offset) else {
            return;
        };
        let Ok(lines) = crate::cli::mirror::read_at(&file, offset, end - offset) else {
            return;
        };
        let over = String::from_utf8_lossy(&lines).lines().any(|line| {
            let entry: Value = serde_json::from_str(line).unwrap_or_default();
            let text = user_text(&entry["message"]["content"]);
            entry["type"] == "user" && command(text.trim()).is_some_and(|c| is_of(c, &typed))
        });
        if over {
            self.with(id, |s| s.shell = None);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::cli::sess::{Sess, Turn};
    use crate::cli::worker::tests_support::{calls, notices, record_calls, worker};

    fn user(uuid: &str, text: &str) -> Value {
        json!({ "type": "user", "uuid": uuid, "message": { "role": "user", "content": text } })
    }

    /// A conversation whose turn typed `message`, or with no turn.
    fn conversation(dir: &std::path::Path, message: Option<&str>) -> Arc<Worker> {
        let w = worker(dir);
        record_calls(&w);
        let mut s = Sess::new("s1", "/work");
        s.shell = message.and_then(typed);
        s.turn = message.map(|_| Turn::new("t1", 1));
        w.world().sessions.insert("s1".into(), s);
        w
    }

    /// The messages the Chat got, with their entries.
    fn said(w: &Worker) -> Vec<(String, Value)> {
        let appended = calls(w).into_iter().filter(|(function, payload)| {
            function == "session::append" && payload["message"].is_object()
        });
        appended
            .map(|(_, payload)| {
                let entry = payload["entry_id"].as_str().unwrap().to_string();
                (entry, payload["message"].clone())
            })
            .collect()
    }

    fn seen(w: &Worker) -> bool {
        w.with("s1", |s| s.turn.as_ref().is_some_and(|t| t.prompt_seen))
            .unwrap()
    }

    // Prevents: a `!` message answered by Claude alone, with nothing of what
    // the command printed; that output shown as a tool call of Claude's, which
    // the harness counts and hands to another agent as one; or the command
    // said again, with the path the shell got where the person wrote a file.
    #[tokio::test]
    async fn the_chat_shows_what_its_command_printed() {
        let dir = tempfile::tempdir().unwrap();
        let message = "!wc -l notes.md\n\n# /tmp/x/1-notes.md (sent from the Chat: open with Read)";
        let w = conversation(dir.path(), Some(message));
        let input = format!("<bash-input>{}</bash-input>", &message[1..]);
        w.on_user("s1", &user("u1", &input)).await;
        assert!(seen(&w));
        assert_eq!(w.with("s1", |s| s.shell.clone()), Some(None));
        let output = "<bash-stdout>  12 notes.md</bash-stdout><bash-stderr></bash-stderr>";
        w.on_user("s1", &user("u2", output)).await;

        let said = said(&w);
        assert_eq!(said.len(), 1, "{said:?}");
        let (entry, message) = &said[0];
        assert_eq!(entry, "cc_o_u2");
        assert_eq!(message["role"], "assistant");
        assert_eq!(
            message["content"],
            json!([{ "type": "text", "text": "```\n  12 notes.md\n```" }])
        );
        assert_eq!(notices(&w), Vec::<String>::new());
        // Claude's reply to it is still to come: the turn goes on.
        assert!(w.with("s1", |s| s.turn.is_some()).unwrap());
    }

    // Prevents: what a command run in the terminal printed with no word of
    // which one, or one of another's shown as the Chat's own.
    #[tokio::test]
    async fn a_command_of_the_terminal_is_named() {
        for message in [None, Some("look at the tests"), Some("!cargo test")] {
            let dir = tempfile::tempdir().unwrap();
            let w = conversation(dir.path(), message);
            w.on_user("s1", &user("u1", "<bash-input>ls -a</bash-input>"))
                .await;
            assert!(!seen(&w), "{message:?}");
            let output = "<bash-stdout>.\n..</bash-stdout><bash-stderr></bash-stderr>";
            w.on_user("s1", &user("u2", output)).await;
            assert_eq!(notices(&w), ["Command in the terminal: !ls -a"]);
            assert_eq!(said(&w).len(), 1);
            // Never a message of the person's: the harness would run it.
            assert!(calls(&w).iter().all(|(f, _)| f != "harness::send"));
        }
    }

    // Prevents: a transcript read twice saying everything twice.
    #[tokio::test]
    async fn read_again_it_is_the_same_entries() {
        let entries = async || {
            let dir = tempfile::tempdir().unwrap();
            let w = conversation(dir.path(), None);
            for (uuid, text) in [
                ("u1", "<bash-input>ls</bash-input>"),
                (
                    "u2",
                    "<bash-stdout>a</bash-stdout><bash-stderr></bash-stderr>",
                ),
                (
                    "u3",
                    "<bash-stdout></bash-stdout><bash-stderr></bash-stderr>",
                ),
            ] {
                w.on_user("s1", &user(uuid, text)).await;
            }
            let entries = calls(&w).into_iter();
            entries
                .map(|(_, payload)| payload["entry_id"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(entries().await, ["cc_n_u1", "cc_o_u2", "cc_n_u3"]);
        assert_eq!(entries().await, entries().await);
    }

    // Prevents: a message with these very words taken for a command that ran.
    #[tokio::test]
    async fn words_that_look_like_one_are_words() {
        let dir = tempfile::tempdir().unwrap();
        let w = conversation(dir.path(), None);
        for text in ["<bash-input>ls</bash-input> what is this?", "<bash-input>"] {
            assert!(!w.on_shell("s1", &user("u1", text), text).await, "{text}");
        }
        let text = "<bash-input>ls</bash-input>";
        let mut entry = user("u1", text);
        entry["origin"] = json!({ "kind": "human" });
        assert!(!w.on_shell("s1", &entry, text).await);
        assert_eq!(calls(&w).len(), 0);
    }

    /// A worker whose `claude attach` keeps what is typed into it in `typed`.
    fn typing(root: &std::path::Path) -> Arc<Worker> {
        let script = format!(
            r#"#!/bin/sh
PATH=/usr/bin:/bin
case "$1" in
--bg) echo 'backgrounded · ab12cd34' ;;
agents) echo '[{{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"idle"}}]' ;;
attach) stty raw -echo; printf '\033[?2004h\342\235\257 \r\n? for shortcuts\r\n'; exec cat >> '{}' ;;
esac
"#,
            root.join("typed").display()
        );
        let w = crate::cli::owner::tests::fake_worker_with(root, &script);
        w.with("c1", |s| s.cwd = root.display().to_string());
        w
    }

    /// Types `message` as the turn `turn`, and answers what was typed for it.
    async fn send(w: &Arc<Worker>, root: &std::path::Path, turn: &str, message: &str) -> String {
        let _ = std::fs::write(root.join("typed"), "");
        let payload = json!({
            "session_id": "c1", "turn_id": turn, "harness": "claude-code", "cwd": root,
            "message": { "role": "user", "content": message }, "user_entry_id": format!("e_{turn}"),
        });
        assert_eq!(w.on_turn(payload).await["accepted"], true);
        eventually(root, |typed| typed.ends_with('\r')).await
    }

    async fn eventually(root: &std::path::Path, done: impl Fn(&str) -> bool) -> String {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            let typed = std::fs::read_to_string(root.join("typed")).unwrap_or_default();
            if done(&typed) {
                return typed;
            }
            assert!(std::time::Instant::now() < deadline, "typed: {typed:?}");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    // Prevents: the command of a `!` message taken for one of the terminal's
    // when it is over, also after a restart of the worker while it ran.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_the_shell_runs_is_known_until_it_is_over() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = typing(&root);
        let typed = send(&w, &root, "t1", "!git status").await;
        assert_eq!(typed, "\u{1b}[200~!git status\u{1b}[201~\r");
        let shell = |w: &Worker| w.with("c1", |s| s.shell.clone()).flatten();
        assert_eq!(shell(&w).as_deref(), Some("!git status"));
        w.save_now().await.unwrap();
        let again = crate::cli::owner::tests::fake_worker_with(&root, "#!/bin/sh\n");
        again.load_state().await;
        assert_eq!(shell(&again).as_deref(), Some("!git status"));
        w.end_turn("c1", "completed", json!({}), false).await;
        send(&w, &root, "t2", "and now?").await;
        assert_eq!(shell(&w), None);

        // Over while the worker was away: the next message erases nothing.
        let folder = root.join("slot/projects/-home-dev-app");
        std::fs::create_dir_all(&folder).unwrap();
        for (command, left) in [("git log", Some("!git status")), ("git status", None)] {
            let input = user("u1", &format!("<bash-input>{command}</bash-input>"));
            let before = "x".repeat(119);
            std::fs::write(folder.join("u1.jsonl"), format!("{before}\n{input}\n")).unwrap();
            let again = crate::cli::owner::tests::fake_worker_with(&root, "#!/bin/sh\n");
            again.load_state().await;
            assert_eq!(shell(&again).as_deref(), left, "{command}");
        }
    }

    // Prevents: the message after a stopped `!` run by the shell, behind the
    // command that Claude Code put back in its prompt.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stopped_command_is_not_left_in_the_prompt() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = typing(&root);
        let stop = async |turn: &str| {
            let payload = json!({ "session_id": "c1", "turn_id": turn });
            assert_eq!(w.on_cancel(payload).await["cancelling"], true);
            while w.with("c1", |s| s.turn.is_some()).unwrap() {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        let erased = "\u{7f}".repeat("!sleep 30".len());
        let command = "\u{1b}[200~!sleep 30\u{1b}[201~\r";
        assert_eq!(send(&w, &root, "t1", "!sleep 30").await, command);
        stop("t1").await;
        let typed = eventually(&root, |typed| typed.ends_with('\u{7f}')).await;
        assert_eq!(typed, format!("{command}\u{1b}{erased}"));
        // Nor on the disk: a worker that starts next would erase it again.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::fs::read_to_string(w.config.state_file())
            .unwrap()
            .contains("!sleep 30")
        {
            assert!(std::time::Instant::now() < deadline, "still saved");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let next = "\u{1b}[200~and now?\u{1b}[201~\r";
        assert_eq!(send(&w, &root, "t2", "and now?").await, next);
        w.end_turn("c1", "completed", json!({}), false).await;

        // Its turn over before the Stop's wait: the next message erases it.
        send(&w, &root, "t3", "!sleep 30").await;
        w.end_turn("c1", "cancelled", json!({}), false).await;
        let typed = send(&w, &root, "t4", "and now?").await;
        assert_eq!(typed, format!("{erased}{next}"));
        w.end_turn("c1", "completed", json!({}), false).await;

        // Over before the Stop, and a message that is words: nothing to erase.
        send(&w, &root, "t5", "!sleep 30").await;
        let over = "<bash-input>sleep 30</bash-input>";
        w.on_user("c1", &user("u1", over)).await;
        stop("t5").await;
        send(&w, &root, "t6", "and now?").await;
        stop("t6").await;
        let typed = std::fs::read_to_string(root.join("typed")).unwrap();
        assert_eq!(typed, format!("{next}\u{1b}"));
    }

    #[test]
    fn what_a_command_printed() {
        let both = |stdout: &str, stderr: &str| {
            printed(&format!(
                "<bash-stdout>{stdout}</bash-stdout><bash-stderr>{stderr}</bash-stderr>"
            ))
            .unwrap()
        };
        // Worked, failed, and both streams apart.
        assert_eq!(both("one\ntwo", ""), "one\ntwo");
        assert_eq!(both("", "ls: no such file"), "ls: no such file");
        assert_eq!(both("one", "two"), "one\ntwo");
        // As it was printed: `<b> & &lt;`, in green, its first line indented.
        assert_eq!(
            both(
                "\n  \u{1b}[32m&lt;b&gt;\u{1b}[0m &amp; &amp;lt;\r\nnext\n\n",
                ""
            ),
            "  <b> & &lt;\nnext"
        );
        // Not read for what it says of a sign-in.
        assert_eq!(both("then run /login", ""), "then run /login");
        // Nothing.
        assert_eq!(both("(Bash completed with no output)", ""), "");
        assert_eq!(both("", ""), "");
        assert_eq!(both(" \n", ""), "");
        // Too long for Claude Code: its words on that, without the tags. One
        // the command printed stays.
        assert_eq!(
            both(
                "<persisted-output>\nOutput too large (106.3KB). Full output saved to: /t/x.txt\n\nPreview (first 2KB):\n&lt;persisted-output&gt;\n...\n</persisted-output>",
                ""
            ),
            "Output too large (106.3KB). Full output saved to: /t/x.txt\n\nPreview (first 2KB):\n<persisted-output>\n..."
        );
        // Too long for the Chat.
        let long = both("", &"é".repeat(crate::cli::chat::MAX_RESULT_CHARS));
        assert!(long.len() < crate::cli::chat::MAX_RESULT_CHARS + 20);
        assert!(long.ends_with("é\n… [truncated]"));
        assert_eq!(printed("see <bash-stdout>a</bash-stdout>"), None);
    }

    // Prevents: a message Claude Code reads as words taken for one it runs.
    #[test]
    fn a_message_the_shell_runs() {
        assert_eq!(typed("!git status").as_deref(), Some("!git status"));
        for words in ["git status", " !git status", "!", "\u{200b}!ls", "/run !ls"] {
            assert_eq!(typed(words), None, "{words:?}");
        }
    }
}
