//! A message whose words hold its files (`@attachment(id="…")`, which the
//! apps show as the file's name): Claude Code reads the name there, and the
//! list below the words has the path of each name.

use std::path::PathBuf;
use std::sync::Arc;

use iii_attachment_download::{GET_ATTACHMENT, Limit, NotSaved, TIMEOUT_MS};
use iii_attachment_names::{self as names, Names, Reader};
use serde_json::{Value, json};

use crate::cli::attachments::{Attachment, MessageText, Runs, mentioned, missing_name, runs};
use crate::cli::worker::Worker;

/// What a message that Claude Code runs has for a file that is not there: no
/// part of its token, and no word that a command would take for a file.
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
        // Of the original, when the message has it: the picture may show a
        // file of another type.
        let mime = text("mime").or(text("mime_type"));
        file.mime = match (original, file.original) {
            (true, false) => mime,
            (false, true) => file.mime,
            _ => file.mime.or(mime),
        };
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
    /// hold any, or are what Claude Code runs.
    pub(super) async fn named_text(
        self: &Arc<Self>,
        id: &str,
        content: &[Value],
        words: &[String],
    ) -> Option<MessageText> {
        let tokens = mentioned(words);
        // The shell, or a command, would read more than a name in some, and
        // looks for a file: the path is there instead, of letters, digits,
        // `.`, `_` and `-`, and not given once more.
        let runs = runs(words);
        if tokens.is_empty() && runs.is_none() {
            return None;
        }
        let mut limit = Limit::new();
        let mut names = Names::new(Reader::Agent);
        let mut sent = Vec::new();
        for file in files_of(content, &tokens) {
            let saved = self.save_file(id, &file, &mut limit).await;
            if file.earlier && runs.is_none() && matches!(saved, Err(NotSaved::Unknown)) {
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
                        Some(name) if runs.is_none() => listed.push(format!("{name}: {path}")),
                        _ if runs.is_some() && tokens.iter().any(|t| file.id == Some(t)) => {}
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
        let words = words.iter().map(|text| match runs {
            None => names.in_text(text),
            Some(Runs::Shell) => names::replace_in_shell(text, path_of),
            Some(Runs::Command) => {
                names::replace(text, Reader::Agent, |token, _| Some(path_of(&token.id)))
            }
        });
        let words = words.collect::<Vec<_>>();
        Some(self.delivered(id, &words, files, &listed, &missing).await)
    }

    /// The original, or the picture the message carries when the original can't
    /// be had, or not be opened.
    async fn save_file(
        self: &Arc<Self>,
        id: &str,
        file: &File<'_>,
        limit: &mut Limit,
    ) -> Result<(PathBuf, Value), NotSaved> {
        let a = Attachment {
            data: file.data.filter(|_| !file.original),
            copy: file.data.filter(|_| file.original),
            mime: file.mime,
            attachment_id: file.id,
            name: file.name,
        };
        let saved = self.save_attachment(id, a, limit).await;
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

    // Prevents: a phone's photo that Claude Code can't open, though the app
    // sent a picture of it that it could.
    #[tokio::test]
    async fn a_photo_claude_code_cannot_open_is_the_picture_the_app_made() {
        const HEIC: &str = "\0\0\0\x18ftypheic";
        let made = base64::engine::general_purpose::STANDARD.encode("GIF89a made");
        for (sentence, name, listed) in [
            (token("a1"), "IMG_1.HEIC", "IMG_1.HEIC: <GIF89a made>"),
            ("Look".to_string(), "Look", "<GIF89a made>"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let w = worker(dir.path(), &[("a1", "IMG_1.HEIC", Some(HEIC))]);
            let photo = json!({ "type": "image", "attachment_id": "a1", "mime": "image/gif", "data": made });
            let content = [text(&sentence), file("a1", "IMG_1.HEIC"), photo];
            let (prompt, _) = prompt(&w, &content).await;
            let start = format!("{name}\n\n{LISTED}\n- {listed}");
            assert!(prompt.starts_with(&start), "{prompt}");
            assert!(!prompt.contains(HEIC), "{prompt}");
            let disk = std::fs::read_dir(w.attachments_dir("s1").unwrap()).unwrap();
            let mut disk = disk.map(|f| f.unwrap().file_name().into_string().unwrap());
            assert!(disk.any(|f| f.ends_with("-IMG_1.gif")));
        }
    }

    // Prevents: a document lost to a picture of it.
    #[tokio::test]
    async fn a_document_stays_one_beside_a_picture_of_it() {
        let made = base64::engine::general_purpose::STANDARD.encode("GIF89a made");
        let shown =
            json!({ "type": "image", "attachment_id": "a1", "mime": "image/gif", "data": made });
        for turned in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let w = worker(dir.path(), &[("a1", "report.pdf", Some("%PDF"))]);
            let mut content = [text(&token("a1")), file("a1", "report.pdf"), shown.clone()];
            if turned {
                content.swap(1, 2);
            }
            let expected = format!("report.pdf\n\n{LISTED}\n- report.pdf: <%PDF>");
            assert_eq!(prompt(&w, &content).await, (expected, 1));
        }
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
                typed: None,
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

    const LOST: &str = "1 file sent from the Chat could not be delivered";

    // Prevents: a file that could not be saved, whose name, id or type runs
    // in the shell, or what went wrong with it.
    #[tokio::test]
    async fn what_runs_has_nothing_of_a_file_that_could_not_be_saved() {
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
            let other = json!({ "type": "file", "attachment_id": "a2", "name": odd });
            let token = format!("@attachment(id={})", Value::from(odd));
            let one = format!("# {LOST} (the person was told to send it again).");
            let two = "# 2 files sent from the Chat could not be delivered (the person was told to send them again).";
            for (words, files, pasted) in [
                ("!ls".to_string(), vec![&lost], format!("!ls\n\n{one}")),
                (
                    "!ls".to_string(),
                    vec![&lost, &other],
                    format!("!ls\n\n{two}"),
                ),
                (
                    format!("!cat {token} | wc"),
                    vec![&lost],
                    format!("!cat {NOT_DELIVERED} | wc\n\n{one}"),
                ),
                // Of an earlier message.
                (
                    format!("!cat {token}"),
                    vec![],
                    format!("!cat {NOT_DELIVERED}\n\n{one}"),
                ),
                (
                    "/run src".to_string(),
                    vec![&lost],
                    format!("/run src — {LOST}"),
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
            let name = names::written(odd, true, Reader::Agent);
            assert!(told[0].contains(&name), "{told:?}");
        }
    }

    // Prevents: a line of the list that the shell runs.
    #[tokio::test]
    async fn a_shell_command_has_its_other_files_in_a_comment() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(
            dir.path(),
            &[("a1", "a b.png", Some("one")), ("a2", "b.md", Some("two"))],
        );
        let mut content = vec![text("!ls"), file("a1", "a b.png"), picture("a1")];
        let saved = "!ls\n\n# <one> (sent from the Chat: open with Read)";
        assert_eq!(prompt(&w, &content).await, (saved.to_string(), 1));
        content.extend([file("a2", "b.md"), file("gone", "$(touch x).txt")]);
        let expected = format!(
            "!ls\n\n# <one>, <two> (sent from the Chat: open with Read)\n\
             # {LOST} (the person was told to send it again)."
        );
        assert_eq!(prompt(&w, &content).await.0, expected);
        // No file of this conversation: the command has nothing to read.
        let content = [text(&format!("!cat {}", token("gone")))];
        let expected =
            format!("!cat {NOT_DELIVERED}\n\n# {LOST} (the person was told to send it again).");
        assert_eq!(prompt(&w, &content).await.0, expected);
    }

    // Claude Code runs only a message that begins with the `!`, or with a
    // command: any other is read, and says which files it lacks.
    #[tokio::test]
    async fn a_message_that_is_only_read_has_the_names() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &[]);
        for words in [
            " !ls",
            "\n!ls",
            "\u{200b}!ls",
            "see\n!ls",
            "# !ls",
            "see /run",
            "/var/log/x.log is full",
            "/ run",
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

    // Prevents: a command that gets a list's words for its arguments.
    #[tokio::test]
    async fn a_slash_command_has_the_paths_as_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(
            dir.path(),
            &[
                ("a1", "$(x) y.png", Some("one")),
                ("a2", "b.md", Some("two")),
            ],
        );
        let (a1, a2, gone) = (token("a1"), token("a2"), token("gone"));
        let picture = [file("a1", "$(x) y.png"), picture("a1")];
        let both = [&picture[..], &[file("a2", "b.md")]].concat();
        for (words, files, expected) in [
            ("/run".to_string(), &picture[..], "/run <one>".to_string()),
            (
                "/run src ".to_string(),
                &both,
                "/run src <one> <two>".to_string(),
            ),
            (
                "\u{200b} /run src".to_string(),
                &both,
                "\u{200b} /run src <one> <two>".to_string(),
            ),
            (
                "/run a\nb".to_string(),
                &both,
                "/run a\nb\n<one> <two>".to_string(),
            ),
            (
                format!("/run {a1} not {a2}, {a1}"),
                &both,
                "/run <one> not <two>, <one>".to_string(),
            ),
            (
                format!("/run {a2}"),
                &picture,
                "/run <two> <one>".to_string(),
            ),
            (
                format!("/run `{a2}` {a2}"),
                &[],
                format!("/run `{a2}` <two>"),
            ),
            (
                format!("/run {gone} now"),
                &[],
                format!("/run {NOT_DELIVERED} now — {LOST}"),
            ),
            (
                "/run".to_string(),
                &[file("a2", "b.md"), file("gone", "c.md")],
                format!("/run <two> — {LOST}"),
            ),
        ] {
            let dir = w.attachments_dir("s1").unwrap();
            std::fs::remove_dir_all(dir).unwrap();
            let content = [&[text(&words)], files].concat();
            assert_eq!(prompt(&w, &content).await.0, expected);
        }
    }

    // Prevents: a command that Claude Code takes for words, as it does one
    // paste of many lines or characters: with files, and with a long text.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_command_is_typed_apart_from_its_arguments() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let typed = root.join("typed");
        let script = format!(
            r#"#!/bin/sh
PATH=/usr/bin:/bin
case "$1" in
--bg) echo 'backgrounded · ab12cd34' ;;
agents) echo '[{{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"idle"}}]' ;;
attach) stty raw -echo; printf '\033[?2004h\342\235\257 \r\n? for shortcuts\r\n'; exec cat >> '{}' ;;
esac
"#,
            typed.display()
        );
        let w = crate::cli::owner::tests::fake_worker_with(&root, &script);
        w.with("c1", |s| s.cwd = root.display().to_string());
        tests_support::reply(
            &w,
            "session::get-attachment",
            |_| json!({ "attachment": { "name": "a.md" }, "data": "YQ==" }),
        );
        for (n, (words, files)) in [
            ("/run one\ntwo\nthree\nfour\nfive", true),
            ("/run one\ntwo\nthree\nfour\nfive", false),
            ("/run one", false),
            ("/run", false),
            ("see one", true),
            ("one\ntwo\nthree\nfour\n/run five", false),
        ]
        .into_iter()
        .enumerate()
        {
            let _ = std::fs::write(&typed, "");
            let mut content = vec![text(words)];
            content.extend(files.then(|| file("a1", "a.md")));
            let turn = json!({
                "session_id": "c1", "turn_id": format!("t{n}"), "harness": "claude-code",
                "cwd": root, "message": { "role": "user", "content": content },
                "user_entry_id": format!("e{n}"),
            });
            assert_eq!(w.on_turn(turn).await["accepted"], true);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
            let text = loop {
                let text = std::fs::read_to_string(&typed).unwrap_or_default();
                if text.ends_with('\r') {
                    break text;
                }
                assert!(std::time::Instant::now() < deadline, "typed {n}: {text:?}");
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            };
            let folder = w.attachments_dir("c1").unwrap();
            let folder = folder.to_str().unwrap();
            match n {
                0 => {
                    let start = format!(
                        "\u{1b}[200~/run \u{1b}[201~\u{1b}[200~one\ntwo\nthree\nfour\nfive\n{folder}/"
                    );
                    assert!(text.starts_with(&start), "{text:?}");
                    assert!(text.ends_with("-a.md\u{1b}[201~\r"), "{text:?}");
                }
                1 => assert_eq!(
                    text,
                    "\u{1b}[200~/run \u{1b}[201~\u{1b}[200~one\ntwo\nthree\nfour\nfive\u{1b}[201~\r"
                ),
                2 => assert_eq!(
                    text,
                    "\u{1b}[200~/run \u{1b}[201~\u{1b}[200~one\u{1b}[201~\r"
                ),
                3 => assert_eq!(text, "\u{1b}[200~/run\n\u{1b}[201~\r"),
                _ => assert_eq!(text.matches("\u{1b}[200~").count(), 1),
            }
            w.end_turn("c1", "completed", json!({}), false).await;
        }
    }

    #[tokio::test]
    async fn a_cards_answer_has_the_names() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &[("a1", "plan.md", Some("plan"))]);
        let mut s = Sess::new("s1", "/work");
        let request = json!({ "questions": [{ "header": "Plan", "options": [] }] });
        s.asks.push((
            "q1".into(),
            Pending {
                request,
                tx: None,
                by_sub_agent: false,
            },
        ));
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
