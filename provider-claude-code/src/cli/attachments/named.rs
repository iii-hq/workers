//! A message whose words hold its files (`@attachment(id="…")`, which the
//! apps show as the file's name): Claude Code reads the name there, and the
//! list below the words has the path of each name.

use std::path::PathBuf;
use std::sync::Arc;

use iii_attachment_download::{GET_ATTACHMENT, Limit, NotSaved, TIMEOUT_MS};
use iii_attachment_names::{self as names, Names, Reader};
use serde_json::{Value, json};

use crate::cli::attachments::{Attachment, MessageText, mentioned, missing_name, runs_in_shell};
use crate::cli::worker::Worker;

/// What the shell gets for a file that is not there: no part of its token,
/// and no word that a command would take for a file.
const NOT_DELIVERED: &str = r#"@attachment(id="not-delivered")"#;

/// A file of a message, however many blocks and tokens the message has of it.
#[derive(Default)]
struct File<'a> {
    id: Option<&'a str>,
    name: Option<&'a str>,
    mime: Option<&'a str>,
    /// The bytes of its `image` block, which may be a smaller copy.
    data: Option<&'a str>,
    /// It has a `file` block, or no block at all: the original is stored.
    original: bool,
    /// Only a token names it: a file from earlier in the conversation.
    earlier: bool,
}

fn files_of<'a>(content: &'a [Value], tokens: &'a [String]) -> Vec<File<'a>> {
    let mut files: Vec<File> = Vec::new();
    for block in content {
        let original = block["type"] == "file";
        if !original && block["type"] != "image" {
            continue;
        }
        let text = |key: &str| block[key].as_str().filter(|text| !text.trim().is_empty());
        let id = text("attachment_id");
        let at = files.iter().position(|f| id.is_some() && f.id == id);
        let at = at.unwrap_or_else(|| {
            files.push(File::default());
            files.len() - 1
        });
        let file = &mut files[at];
        file.id = id;
        file.name = file.name.or(text("name"));
        file.mime = file.mime.or(text("mime")).or(text("mime_type"));
        file.data = file.data.or(text("data").filter(|_| !original));
        file.original |= original;
    }
    for token in tokens {
        if !files.iter().any(|f| f.id == Some(token)) {
            files.push(File {
                id: Some(token),
                original: true,
                earlier: true,
                ..File::default()
            });
        }
    }
    files
}

impl Worker {
    /// The message whose text blocks are `words`, its files saved, when they
    /// hold any.
    pub(super) async fn named_text(
        self: &Arc<Self>,
        id: &str,
        content: &[Value],
        words: &[String],
    ) -> Option<MessageText> {
        let tokens = mentioned(words);
        if tokens.is_empty() {
            return None;
        }
        // Claude Code runs what follows a first `!` in the shell, which would
        // read more than a name in some: the path is there instead, of
        // letters, digits, `.`, `_` and `-`, and not listed once more.
        let shell = runs_in_shell(words);
        let mut limit = Limit::new();
        let mut names = Names::new(Reader::Agent);
        let mut sent = Vec::new();
        for file in files_of(content, &tokens) {
            let saved = self.save_file(id, &file, &mut limit).await;
            if file.earlier && !shell && matches!(saved, Err(NotSaved::Unknown)) {
                // No file of this conversation: its token stays as written.
                continue;
            }
            let name = self.name_of(id, &file, &saved, &mut limit).await;
            if let Some(name) = &name {
                names.add(file.id, name);
            }
            sent.push((file, name, saved.map(|(path, _)| path)));
        }
        let (mut files, mut listed, mut missing) = (Vec::new(), Vec::new(), Vec::new());
        for (file, name, saved) in &sent {
            let name = name.as_deref().map(|name| names.listed(file.id, name));
            match saved {
                Ok(path) => {
                    files.push(path.clone());
                    let path = path.display();
                    match name {
                        Some(name) if !shell => listed.push(format!("{name}: {path}")),
                        _ if shell && tokens.iter().any(|t| file.id == Some(t)) => {}
                        _ => listed.push(path.to_string()),
                    }
                }
                Err(why) => {
                    let what = if file.original { "a file" } else { "an image" };
                    missing.push(missing_name(name.unwrap_or(what.to_string()), why));
                }
            }
        }
        let path_of = |id: &str| {
            let file = sent.iter().find(|(file, ..)| file.id == Some(id));
            let path = file.and_then(|(_, _, saved)| saved.as_ref().ok());
            path.map_or(NOT_DELIVERED.to_string(), |path| path.display().to_string())
        };
        let words = words.iter().map(|text| match shell {
            true => names::replace_in_shell(text, path_of),
            false => names.in_text(text),
        });
        let words = words.collect::<Vec<_>>();
        Some(self.delivered(id, &words, files, &listed, &missing).await)
    }

    /// The original, or the picture the message carries when it can't be had.
    async fn save_file(
        self: &Arc<Self>,
        id: &str,
        file: &File<'_>,
        limit: &mut Limit,
    ) -> Result<(PathBuf, Value), NotSaved> {
        let with = |data| Attachment {
            data,
            mime: file.mime,
            attachment_id: file.id,
            name: file.name,
        };
        let inline = file.data.filter(|_| !file.original);
        let mut saved = self.save_attachment(id, with(inline), limit).await;
        if saved.is_err() && file.original && file.data.is_some() {
            saved = self.save_attachment(id, with(file.data), limit).await;
        }
        if let Err(error) = &saved {
            tracing::warn!(%error, "saving an attachment failed");
        }
        saved
    }

    /// What the person knows the file by: its name in the message, else in
    /// session-manager, else on the disk. None for one that has no id.
    async fn name_of(
        &self,
        session: &str,
        file: &File<'_>,
        saved: &Result<(PathBuf, Value), NotSaved>,
        limit: &mut Limit,
    ) -> Option<String> {
        let named = |attachment: &Value| {
            let name = attachment["name"].as_str();
            name.filter(|n| !n.trim().is_empty()).map(str::to_string)
        };
        let known = match saved {
            Ok((_, attachment)) => named(attachment),
            Err(_) => None,
        };
        if let Some(name) = file.name.map(str::to_string).or(known) {
            return Some(name);
        }
        let payload =
            json!({ "session_id": session, "attachment_id": file.id?, "include_data": false });
        let asked = limit.within(self.call(GET_ATTACHMENT, payload, TIMEOUT_MS));
        let stored = asked.await.and_then(Result::ok);
        stored
            .and_then(|answer| named(&answer["attachment"]))
            .or_else(|| {
                let (path, _) = saved.as_ref().ok()?;
                Some(path.file_name()?.to_string_lossy().into_owned())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::pane::typed_text;
    use crate::cli::sess::{Pending, Sess, Steer};
    use crate::cli::steer::{restored, take_matching};
    use crate::cli::worker::tests_support;
    use base64::Engine as _;

    /// A worker whose session-manager has `stored`: an id, a name and the
    /// bytes, none when it can't give them.
    fn worker(dir: &std::path::Path, stored: &'static [(&str, &str, Option<&str>)]) -> Arc<Worker> {
        let w = tests_support::worker(dir);
        tests_support::record_calls(&w);
        tests_support::reply(&w, "session::get-attachment", |payload| {
            let known = |(id, ..): &&(&str, &str, Option<&str>)| payload["attachment_id"] == *id;
            let Some((_, name, bytes)) = stored.iter().find(known) else {
                return Value::Null;
            };
            let mut answer = json!({ "attachment": { "name": name } });
            if payload["include_data"] == false {
                return answer;
            }
            let Some(bytes) = bytes else {
                return json!({ "__error": "the store is gone" });
            };
            answer["data"] = json!(base64::engine::general_purpose::STANDARD.encode(bytes));
            answer
        });
        w
    }

    fn text(text: &str) -> Value {
        json!({ "type": "text", "text": text })
    }

    fn file(id: &str, name: &str) -> Value {
        json!({ "type": "file", "attachment_id": id, "name": name })
    }

    fn picture(id: &str) -> Value {
        json!({ "type": "image", "attachment_id": id, "mime": "image/png", "data": "c21hbGw=" })
    }

    fn token(id: &str) -> String {
        format!("@attachment(id=\"{id}\")")
    }

    /// The prompt for `content`, each path in it as `<bytes of the file>`,
    /// and how many files there are.
    async fn prompt(w: &Arc<Worker>, content: &[Value]) -> (String, usize) {
        let prompt = w.prompt_for("s1", &json!({ "content": content })).await;
        let folder = w.attachments_dir("s1").unwrap();
        let mut files = 0;
        let mut shown = prompt;
        for file in std::fs::read_dir(folder).unwrap() {
            let path = file.unwrap().path();
            let bytes = std::fs::read_to_string(&path).unwrap();
            shown = shown.replace(path.to_str().unwrap(), &format!("<{bytes}>"));
            files += 1;
        }
        (shown, files)
    }

    const LISTED: &str = "Attachments sent from the Chat (open them with Read):";
    const MISSING: &str = "Attachments sent from the Chat that could not be delivered (the person was told to send them again):";

    #[tokio::test]
    async fn the_sentence_has_the_names_and_the_list_their_paths() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(
            dir.path(),
            &[
                ("a1", "before.png", Some("one")),
                ("a2", "after.png", Some("two")),
                ("a3", "report.pdf", Some("pdf")),
            ],
        );
        let (a1, a2, a3) = (token("a1"), token("a2"), token("a3"));
        let content = [
            text(&format!("Why is {a2} not {a1}? See {a3}, not `{a3}`.")),
            file("a1", "before.png"),
            picture("a1"),
            file("a3", "report.pdf"),
            file("a2", "after.png"),
            picture("a2"),
        ];
        let expected = format!(
            "Why is after.png not before.png? See report.pdf, not `{a3}`.\n\n\
             {LISTED}\n- before.png: <one>\n- report.pdf: <pdf>\n- after.png: <two>"
        );
        assert_eq!(prompt(&w, &content).await, (expected, 3));
    }

    // Prevents: another prompt for the messages that hold no token.
    #[tokio::test]
    async fn a_message_without_tokens_is_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &[("a1", "before.png", Some("one"))]);
        let content = [
            text("Look: `@attachment(id=\"a1\")`"),
            text("@kanban(id=\"1\")"),
            file("a1", "before.png"),
            picture("a1"),
            file("gone", " my\nnotes.txt"),
        ];
        let expected = format!(
            "Look: `@attachment(id=\"a1\")`\n@kanban(id=\"1\")\n\n\
             {LISTED}\n- <one>\n- <small>\n\n{MISSING}\n- my notes.txt"
        );
        assert_eq!(prompt(&w, &content).await, (expected, 2));
    }

    #[tokio::test]
    async fn a_file_from_earlier_is_fetched_and_listed() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &[("a1", "plan.md", Some("plan"))]);
        let (a1, gone) = (token("a1"), token("gone"));
        let content = [text(&format!("Follow {a1}, {a1} and {gone}"))];
        // The person may write of the token itself: nothing is missing then.
        let expected = format!("Follow plan.md, plan.md and {gone}\n\n{LISTED}\n- plan.md: <plan>");
        assert_eq!(prompt(&w, &content).await, (expected, 1));
        assert!(tests_support::notices(&w).is_empty());
        let only = json!({ "content": content });
        assert!(crate::cli::attachments::attaches(&only));
        let none = json!({ "content": [text(&format!("`{a1}`"))] });
        assert!(!crate::cli::attachments::attaches(&none));
    }

    #[tokio::test]
    async fn a_file_that_could_not_be_saved_has_its_name_too() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(
            dir.path(),
            &[
                ("a1", "my plan.md", None),
                ("a2", "login.png", None),
                ("a3", "", Some("nameless")),
            ],
        );
        tokio::time::pause();
        let (a1, a2, a3) = (token("a1"), token("a2"), token("a3"));
        let content = [
            text(&format!("{a1} {a2} {a3}")),
            file("a2", "login.png"),
            picture("a2"),
        ];
        let (prompt, files) = prompt(&w, &content).await;
        // The picture the message carries, and a name for the one without.
        let disk = std::fs::read_dir(w.attachments_dir("s1").unwrap()).unwrap();
        let mut disk = disk.map(|f| f.unwrap().file_name().into_string().unwrap());
        let nameless = disk.find(|f| f.ends_with("-attachment")).unwrap();
        assert_eq!(
            prompt,
            format!(
                "\"my plan.md\" login.png \"{nameless}\"\n\n\
                 {LISTED}\n- login.png: <small>\n- \"{nameless}\": <nameless>\n\n\
                 {MISSING}\n- \"my plan.md\""
            )
        );
        assert_eq!(files, 2);
        assert_eq!(
            tests_support::notices(&w),
            ["Claude Code could not get this attachment: \"my plan.md\". Send it again."]
        );
    }

    #[tokio::test]
    async fn two_files_of_one_name_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(
            dir.path(),
            &[
                ("a1", "image.png", Some("one")),
                ("a2", "image.png", Some("two")),
            ],
        );
        let content = [
            text(&format!("{} or {}?", token("a2"), token("a1"))),
            file("a1", "image.png"),
        ];
        let expected = format!(
            "image.png (a2) or image.png (a1)?\n\n\
             {LISTED}\n- image.png (a1): <one>\n- image.png (a2): <two>"
        );
        assert_eq!(prompt(&w, &content).await, (expected, 2));
    }

    // Prevents: a name that Claude Code runs, opens or closes on, or that a
    // message on its way is no longer known by in the transcript.
    #[tokio::test]
    async fn an_odd_name_is_only_a_name_and_the_transcript_still_matches() {
        let names = [
            "!ls",
            "/clear",
            "#note",
            "exit",
            "@~/.ssh/id_rsa",
            "a @b.txt",
            "a\r\n!ls\n/exit.md",
            "\u{202e}!fdp.sh",
            "\u{200b}/x",
            "</pasted_content>`ls`.md",
            "relato\u{301}rio [Image #1] \"x\".pdf",
            "👩‍🚀 ❤️.png",
            "a\\",
        ];
        for name in names {
            let dir = tempfile::tempdir().unwrap();
            let w = worker(dir.path(), &[("a1", "plan.md", Some("plan"))]);
            let content = json!({ "content": [text(&token("a1")), file("a1", name)] });
            let prompt = w.prompt_for("s1", &content).await;
            let typed = typed_text(&prompt);
            assert_eq!(typed, prompt, "typed as it is");
            let (sentence, list) = typed.split_once("\n\n").unwrap();
            assert!(sentence.starts_with('"') && sentence.lines().count() == 1);
            let entry = list.strip_prefix(LISTED).unwrap().strip_prefix("\n- ");
            let path = entry.unwrap().strip_prefix(sentence).unwrap();
            assert_eq!(std::fs::read(&path[2..]).unwrap(), b"plan", "{path}");
            assert!(!typed.contains(['<', '`', '\u{202e}', '@']), "{typed}");
            // As Claude Code writes what was pasted.
            let written =
                format!("<pasted_content id=\"0a1b\">\n{typed}\n</pasted_content id=\"0a1b\">");
            let mut steers = vec![restored(Steer {
                entry_id: "e1".into(),
                turn_id: "t1".into(),
                text: Some(typed.clone()),
                held: false,
            })];
            let (taken, rest) = take_matching(&mut steers, &written);
            assert_eq!((taken.len(), rest.as_str()), (1, ""), "{name:?}");
        }
    }

    // Prevents: a file's name that runs in the shell.
    #[tokio::test]
    async fn a_shell_command_has_the_path_and_no_list() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &[("a1", "$(touch x);'\".csv", Some("rows"))]);
        let command = format!("!wc -l \"{0}\" `ls {0}`", token("a1"));
        let (prompt_text, _) = prompt(&w, &[text(&command)]).await;
        assert_eq!(prompt_text, "!wc -l \"<rows>\" `ls <rows>`");
        let code = json!({ "content": [text(&format!("!`{}`", token("a1")))] });
        assert!(crate::cli::attachments::attaches(&code));
    }

    const ONE_LOST: &str = "# 1 file sent from the Chat could not be delivered (the person was told to send it again).";

    // Prevents: a file that could not be saved, whose name, id or type runs
    // in the shell, or what went wrong with it.
    #[tokio::test]
    async fn the_shell_gets_nothing_of_a_file_that_could_not_be_saved() {
        tokio::time::pause();
        for odd in [
            "$(touch x).txt",
            "a;b.txt",
            "`touch x`.txt",
            "a\n!touch x\ntouch x.txt",
            "a\u{2028}touch x.txt",
            "'\"; touch x #.txt",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let w = worker(dir.path(), &[]);
            let why = json!({ "__error": odd });
            tests_support::reply(&w, "session::get-attachment", move |_| why.clone());
            let lost = json!({ "type": "file", "attachment_id": odd, "name": odd, "mime": odd });
            let image = json!({ "type": "image", "attachment_id": odd, "name": odd, "mime": odd });
            let token = format!("@attachment(id={})", Value::from(odd));
            let both = "# 2 files sent from the Chat could not be delivered (the person was told to send them again).";
            for (words, files, pasted) in [
                ("!ls".to_string(), vec![&lost], format!("!ls\n\n{ONE_LOST}")),
                (
                    "!ls".to_string(),
                    vec![&lost, &image],
                    format!("!ls\n\n{both}"),
                ),
                (
                    format!("!cat {token} | wc"),
                    vec![&lost],
                    format!("!cat {NOT_DELIVERED} | wc\n\n{ONE_LOST}"),
                ),
                // Of an earlier message.
                (
                    format!("!cat {token}"),
                    vec![],
                    format!("!cat {NOT_DELIVERED}\n\n{ONE_LOST}"),
                ),
            ] {
                let mut content = vec![text(&words)];
                content.extend(files.into_iter().cloned());
                let content = json!({ "content": content });
                assert_eq!(typed_text(&w.prompt_for("s1", &content).await), pasted);
                // A card's answer has no more of it.
                let said = w.message_text("s1", &content).await;
                assert!(pasted.ends_with(&said.attached) && pasted.starts_with(&said.words));
            }
            // The person reads which one it was.
            let told = tests_support::notices(&w);
            let line = odd.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(told[0].contains(&line), "{told:?}");
        }
    }

    // The list of what was saved is as it was.
    #[tokio::test]
    async fn a_shell_command_with_a_saved_file_and_a_lost_one() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &[("a1", "plan.md", Some("plan"))]);
        let mut content = vec![text("!ls"), file("a1", "plan.md")];
        let saved = format!("!ls\n\n{LISTED}\n- <plan>");
        assert_eq!(prompt(&w, &content).await, (saved.clone(), 1));
        content.push(file("gone", "$(touch x).txt"));
        let (both, _) = prompt(&w, &content[..]).await;
        assert!(both.ends_with(&format!("\n\n{ONE_LOST}")) && !both.contains('$'));
        // No file of this conversation: the command has nothing to read.
        let content = [text(&format!("!cat {}", token("gone")))];
        let expected = format!("!cat {NOT_DELIVERED}\n\n{ONE_LOST}");
        assert_eq!(prompt(&w, &content).await.0, expected);
    }

    // Claude Code runs only a message that begins with the `!`: any other is
    // read, and says which files it lacks.
    #[tokio::test]
    async fn a_message_that_only_holds_an_exclamation_mark_has_the_names() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &[]);
        for words in [
            " !ls",
            "\n!ls",
            "\u{200b}!ls",
            "see\n!ls",
            "# !ls",
            "/run !ls",
        ] {
            let content = json!({ "content": [text(words), file("gone", "a\n!b.txt")] });
            let typed = typed_text(&w.prompt_for("s1", &content).await);
            assert!(!typed.starts_with('!'), "{typed:?}");
            assert!(
                typed.ends_with(&format!("{MISSING}\n- a !b.txt")),
                "{typed:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_slash_command_is_still_one() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &[("a1", "plan.md", Some("plan"))]);
        let content = [
            text(&format!("/review {}", token("a1"))),
            file("a1", "plan.md"),
        ];
        let expected = format!("/review plan.md\n\n{LISTED}\n- plan.md: <plan>");
        assert_eq!(prompt(&w, &content).await, (expected, 1));
    }

    #[tokio::test]
    async fn a_cards_answer_has_the_names() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &[("a1", "plan.md", Some("plan"))]);
        let mut s = Sess::new("s1", "/work");
        let request = json!({ "questions": [{ "header": "Plan", "options": [] }] });
        s.asks.push(("q1".into(), Pending { request, tx: None }));
        w.world().sessions.insert("s1".into(), s);
        let content = json!({ "content": [text(&format!("As in {}", token("a1")))] });
        w.answer_by_message("s1", &content).await;
        let calls = tests_support::calls(&w);
        let answer = calls.iter().find(|(f, _)| f == "harness::ask::answer");
        let said = answer.unwrap().1["answers"][0]["other"].as_str().unwrap();
        let start = format!("As in plan.md\n\n{LISTED}\n- plan.md: /");
        assert!(said.starts_with(&start), "{said}");
    }
}
