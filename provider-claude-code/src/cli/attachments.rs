//! Files attached in the Chat: saved where Claude Code reads them without
//! asking, and named in the prompt.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use base64::Engine as _;
use iii_attachment_download::{
    GET_ATTACHMENT, Limit, NotSaved, TIMEOUT_MS, download, original_or_copy, save,
};
use iii_attachment_names as names;
use regex::Regex;
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

use crate::cli::pane;
use crate::cli::util::{now_ms, random_hex};
use crate::cli::worker::{Worker, slug_for};

mod copies;
mod named;
pub use copies::SavedCopy;

/// The extension a saved attachment gets, from its type.
fn extension_for(mime: Option<&str>) -> &'static str {
    match mime.map(|m| m.to_ascii_lowercase()).as_deref() {
        Some("image/png") => ".png",
        Some("image/jpeg") => ".jpg",
        Some("image/webp") => ".webp",
        Some("image/gif") => ".gif",
        Some("application/pdf") => ".pdf",
        Some("text/plain") => ".txt",
        Some("text/markdown") => ".md",
        Some("application/json") => ".json",
        Some("text/csv") => ".csv",
        _ => "",
    }
}

/// The bytes a saved file's name keeps of the one the Chat gave: a disk takes
/// 255, with the time and the number before it.
const NAME_BYTES: usize = 200;

/// A file name the Chat gave, safe for the disk (letters, digits, `.`, `_`, `-`).
/// The prompt that names the file has it as Claude Code writes a prompt: with
/// a letter and its marks as one character (NFC; a Mac names a file with them
/// apart), and without Korean's letters that fill an empty place, which
/// nobody sees (`pane::typed_text`). A long one is cut before its extension,
/// by which Claude Code tells a PDF or a picture from text.
fn safe_name(name: &str) -> String {
    static UNSAFE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:[^\p{L}\p{N}._-]|[\x{115F}\x{1160}\x{3164}\x{FFA0}])+").unwrap()
    });
    let name: String = name.nfc().collect();
    let cleaned = UNSAFE.replace_all(&name, "-");
    let cleaned = cleaned.trim_matches('-');
    if cleaned.len() <= NAME_BYTES {
        return cleaned.to_string();
    }
    let extension = cleaned
        .rfind('.')
        .map(|at| &cleaned[at..])
        .filter(|e| e.len() <= 16)
        .unwrap_or_default();
    let stem = &cleaned[..cleaned.floor_char_boundary(NAME_BYTES - extension.len())];
    format!("{stem}{extension}")
}

/// How an attachment is named in the prompt and in the Chat: its name on one
/// line, else what it is.
fn shown_name(name: Option<&str>, what: &str) -> String {
    let line = name
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if line.is_empty() {
        what.to_string()
    } else {
        line.chars().take(80).collect()
    }
}

/// How an attachment that could not be saved is named: with the reason when
/// the person can do something about it.
fn missing_name(name: String, why: &NotSaved) -> String {
    match why {
        NotSaved::NoSpace => {
            format!("{name} (no free space to save it on the computer Claude Code runs on)")
        }
        NotSaved::Unknown | NotSaved::Failed(_) => name,
    }
}

/// The Chat's notice for attachments that could not be saved.
fn not_delivered_notice(missing: &[String]) -> String {
    let (what, again) = if missing.len() == 1 {
        ("this attachment", "it")
    } else {
        ("these attachments", "them")
    };
    format!(
        "Claude Code could not get {what}: {}. Send {again} again.",
        missing.join(", ")
    )
}

/// What Claude Code does with a message that it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Runs {
    /// `!…`: the shell has every line of it, what follows the words too.
    Shell,
    /// `/name …`: all that follows the name is its arguments, which a command
    /// may count (`$1`), or put in a line for the shell.
    Command,
}

/// What Claude Code runs of a message with these words, if it does.
fn runs(words: &[String]) -> Option<Runs> {
    if words.first()?.starts_with('!') {
        return Some(Runs::Shell);
    }
    let text = pane::seen(&words.join("\n"));
    pane::arguments_at(&text).map(|_| Runs::Command)
}

/// The text to paste: the words, the saved attachments as listed, and the
/// attachments that could not be saved, so Claude Code does not answer as if
/// it had read them.
///
/// A message that Claude Code `runs` has nothing there that would run, or
/// count as more than a file: only paths and, as a name is whatever the file
/// was called, how many files are missing. The shell has them in comments, a
/// command as its last arguments.
fn prompt_text(
    words: &[String],
    files: &[String],
    missing: &[String],
    runs: Option<Runs>,
) -> String {
    let text = words.join("\n");
    let (count, them) = match missing.len() {
        1 => ("1 file".to_string(), "it"),
        many => (format!("{many} files"), "them"),
    };
    let lost = format!("{count} sent from the Chat could not be delivered");
    let mut parts = Vec::new();
    match runs {
        None => {
            let mut section = |title: &str, items: &[String]| {
                if !items.is_empty() {
                    parts.push(format!("{title}\n- {}", items.join("\n- ")));
                }
            };
            section(
                "Attachments sent from the Chat (open them with Read):",
                files,
            );
            section(
                "Attachments sent from the Chat that could not be delivered (the person was told to send them again):",
                missing,
            );
        }
        Some(Runs::Shell) => {
            if !files.is_empty() {
                let files = files.join(", ");
                parts.push(format!("# {files} (sent from the Chat: open with Read)"));
            }
            if !missing.is_empty() {
                parts.push(format!(
                    "# {lost} (the person was told to send {them} again)."
                ));
            }
        }
        Some(Runs::Command) => {
            parts.extend(files.iter().cloned());
            if !missing.is_empty() {
                parts.push(format!("— {lost}"));
            }
        }
    }
    let (between, before) = match runs {
        None => ("\n\n", "\n\n"),
        Some(Runs::Shell) => ("\n", "\n\n"),
        Some(Runs::Command) if text.ends_with(char::is_whitespace) => (" ", ""),
        Some(Runs::Command) if text.contains('\n') => (" ", "\n"),
        Some(Runs::Command) => (" ", " "),
    };
    let attached = parts.join(between);
    match text.is_empty() || attached.is_empty() {
        true => text + &attached,
        false => format!("{text}{before}{attached}"),
    }
}

/// A Chat message as text.
pub struct MessageText {
    /// The person's own words: the message's text blocks, with the name of
    /// each file they hold.
    pub words: String,
    /// What the message attached, as the prompt names it (empty without attachments).
    pub attached: String,
    /// The text to paste: the words, then what was attached.
    pub prompt: String,
}

/// The blocks of a Chat message, whichever way it is written.
fn blocks(message: &Value) -> Vec<Value> {
    match message.get("content").unwrap_or(message) {
        Value::String(text) => vec![json!({ "type": "text", "text": text })],
        Value::Array(blocks) => blocks.clone(),
        _ => Vec::new(),
    }
}

/// How a client begins what a file says, and a skill, beside the person's words.
const FILE_TEXT: &str = "<attached-file ";
const SKILL_TEXT: &str = "<skill ";

/// `text` up to the first line that begins what a client added: a file's text,
/// and in a shell message a skill too.
fn typed_part(text: &str, runs: Runs) -> &str {
    let added = |line: &str| {
        line.starts_with(FILE_TEXT) || (runs == Runs::Shell && line.starts_with(SKILL_TEXT))
    };
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if added(line) {
            return text[..at].trim_end_matches('\n');
        }
        at += line.len();
    }
    text
}

/// The text blocks of `content`. Of a message that Claude Code `runs` only the
/// person's words; it has the file's path.
fn words_of(content: &[Value]) -> Vec<String> {
    let texts = content.iter().filter(|b| b["type"] == "text");
    let words: Vec<String> = texts
        .filter_map(|b| b["text"].as_str().filter(|t| !t.is_empty()))
        .map(str::to_string)
        .collect();
    let Some(runs) = runs(&words) else {
        return words;
    };
    let typed = words.iter().map(|text| typed_part(text, runs));
    typed
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .collect()
}

/// The attachments a message's words hold.
fn mentioned(words: &[String]) -> Vec<String> {
    let shell = runs(words) == Some(Runs::Shell);
    let mut ids = Vec::new();
    for text in words {
        match shell {
            true => ids.extend(names::mentioned_in_shell(text)),
            false => ids.extend(names::mentioned(text)),
        }
    }
    ids
}

/// Whether a Chat message has files to save.
pub(crate) fn attaches(message: &Value) -> bool {
    let content = blocks(message);
    let file = |b: &Value| b["type"] == "image" || b["type"] == "file";
    content.iter().any(file) || !mentioned(&words_of(&content)).is_empty()
}

struct Attachment<'a> {
    data: Option<&'a str>,
    /// The picture that the message carries of the stored original.
    copy: Option<&'a str>,
    mime: Option<&'a str>,
    attachment_id: Option<&'a str>,
    name: Option<&'a str>,
}

impl Worker {
    /// The session's scratchpad, the folder Claude Code reads and writes
    /// without asking (`/tmp/claude-<uid>/<folder>/<session>/scratchpad`). A
    /// folder outside the project would make it ask for permission.
    fn scratchpad_dir(&self, id: &str) -> Option<PathBuf> {
        let (cwd, claude) = self.with(id, |s| (s.cwd.clone(), s.claude_session_id.clone()))?;
        Some(
            self.config
                .claude_tmp()
                .join(slug_for(&cwd))
                .join(claude?)
                .join("scratchpad"),
        )
    }

    /// The scratchpad's folder for the files attached in the Chat.
    fn chat_attachments_dir(&self, id: &str) -> Option<PathBuf> {
        Some(self.scratchpad_dir(id)?.join("chat-attachments"))
    }

    /// Where `claude` reads a file attached in the Chat without asking: the
    /// scratchpad, else the worker's state folder.
    fn attachments_dir(&self, id: &str) -> std::io::Result<PathBuf> {
        if let Some(dir) = self.chat_attachments_dir(id)
            && create_private_dir(&dir).is_ok()
        {
            return Ok(dir);
        }
        let safe: String = id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        let dir = self.config.attach_dir().join(safe);
        create_private_dir(&dir)?;
        Ok(dir)
    }

    /// Saves a file attached in the Chat ([`Self::attachments_dir`]): an
    /// inline image's own bytes, else the stored original or the message's
    /// copy of it, as [`original_or_copy`] picks. Answers its path, and what
    /// session-manager says of a stored one.
    async fn save_attachment(
        self: &Arc<Self>,
        id: &str,
        a: Attachment<'_>,
        limit: &mut Limit,
    ) -> Result<(PathBuf, Value), NotSaved> {
        let dir = self.attachments_dir(id)?;
        let temp = || Ok(dir.join(format!(".{}-{}.part", now_ms(), random_hex(8))));
        let inline = a
            .data
            .and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok())
            .filter(|b| !b.is_empty());
        let mut saved = match (inline, a.attachment_id) {
            (Some(bytes), _) => save(temp()?, bytes).await,
            (None, Some(attachment_id)) => {
                let call = |payload| self.call(GET_ATTACHMENT, payload, TIMEOUT_MS);
                download(id, attachment_id, temp, limit, call).await
            }
            (None, None) => Err(NotSaved::Failed("the message has no bytes of it".into())),
        };
        if let Some(copy) = a.copy {
            saved = original_or_copy(saved, a.name, a.mime, copy, temp).await;
        }
        let mut saved = saved?;
        let attachment = std::mem::take(&mut saved.attachment);
        let stored = |key: &str| attachment[key].as_str().map(str::to_string);
        let mime = a.mime.map(str::to_string).or_else(|| stored("mime"));
        let given = a
            .name
            .map(str::to_string)
            .or_else(|| stored("name"))
            .map(|n| safe_name(&n))
            .unwrap_or_default();
        let base = if given.is_empty() {
            format!("attachment{}", extension_for(mime.as_deref()))
        } else {
            given
        };
        let base = saved.name_for(&base);
        let file = dir.join(format!("{}-{}-{}", now_ms(), random_hex(2), base));
        saved.rename(&file)?;
        self.record_copy(id, &file);
        Ok((file, attachment))
    }

    /// [`Self::save_attachment`], which fetches a stored original once for a
    /// message: `fetched` has what became of the ones before.
    async fn save_once(
        self: &Arc<Self>,
        id: &str,
        a: Attachment<'_>,
        fetched: &mut HashMap<String, Result<PathBuf, NotSaved>>,
        limit: &mut Limit,
    ) -> Result<PathBuf, NotSaved> {
        let original = a
            .attachment_id
            .filter(|_| a.data.is_none_or(str::is_empty))
            .map(str::to_string);
        if let Some(known) = original.as_ref().and_then(|o| fetched.get(o)) {
            return known.clone();
        }
        let saved = self.save_attachment(id, a, limit).await;
        let saved = saved.map(|(file, _)| file);
        if let Err(error) = &saved {
            tracing::warn!(%error, "saving an attachment failed");
        }
        if let Some(original) = original {
            fetched.insert(original, saved.clone());
        }
        saved
    }

    /// The text to paste for a Chat message: its words, then the paths of what it attached.
    pub async fn prompt_for(self: &Arc<Self>, id: &str, message: &Value) -> String {
        self.message_text(id, message).await.prompt
    }

    /// A Chat message as text, its attachments saved (and the person told
    /// about the ones that could not be).
    pub async fn message_text(self: &Arc<Self>, id: &str, message: &Value) -> MessageText {
        let content = blocks(message);
        let words = words_of(&content);
        if let Some(text) = self.named_text(id, &content, &words).await {
            return text;
        }
        let mut files = Vec::new();
        let mut missing = Vec::new();
        let mut fetched = HashMap::new();
        let mut limit = Limit::new();
        for b in &content {
            match b["type"].as_str() {
                Some("image") => {
                    let a = Attachment {
                        data: b["data"].as_str(),
                        copy: None,
                        mime: b["mime"].as_str().or(b["mime_type"].as_str()),
                        attachment_id: b["attachment_id"].as_str(),
                        name: None,
                    };
                    match self.save_once(id, a, &mut fetched, &mut limit).await {
                        Ok(f) => files.push(f),
                        Err(why) => missing.push(missing_name(
                            shown_name(b["name"].as_str(), "an image"),
                            &why,
                        )),
                    }
                }
                Some("file") => {
                    let copy = content.iter().find(|image| {
                        image["type"] == "image"
                            && image["data"].as_str().is_some_and(|data| !data.is_empty())
                            && b["attachment_id"].as_str().is_some_and(|id| !id.is_empty())
                            && image["attachment_id"] == b["attachment_id"]
                    });
                    let a = Attachment {
                        data: None,
                        copy: copy.and_then(|image| image["data"].as_str()),
                        mime: b["mime"].as_str(),
                        attachment_id: b["attachment_id"].as_str(),
                        name: b["name"].as_str(),
                    };
                    match self.save_once(id, a, &mut fetched, &mut limit).await {
                        Ok(f) => files.push(f),
                        Err(why) => missing
                            .push(missing_name(shown_name(b["name"].as_str(), "a file"), &why)),
                    }
                }
                _ => {}
            }
        }
        let listed: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
        self.delivered(id, &words, files, &listed, &missing).await
    }

    /// The message once `files` are saved and `missing` could not be, which
    /// the person is told; `listed` is how the prompt has the files.
    async fn delivered(
        self: &Arc<Self>,
        id: &str,
        words: &[String],
        files: Vec<PathBuf>,
        listed: &[String],
        missing: &[String],
    ) -> MessageText {
        // After a full disk too: it may make the room the file needs.
        if !(files.is_empty() && missing.is_empty()) {
            self.sweep_copies(files);
        }
        if !missing.is_empty() {
            tracing::warn!(
                count = missing.len(),
                "attachments not delivered to Claude Code"
            );
            self.notice(id, &not_delivered_notice(missing)).await;
        }
        let runs = runs(words);
        MessageText {
            words: words.join("\n"),
            attached: prompt_text(&[], listed, missing, runs),
            prompt: prompt_text(words, listed, missing, runs),
        }
    }
}

fn create_private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::worker::tests_support;

    #[test]
    fn names_are_made_safe() {
        assert_eq!(safe_name("Blood test (1).pdf"), "Blood-test-1-.pdf");
        assert_eq!(safe_name("../../etc/passwd"), "..-..-etc-passwd");
        // Prevents: a path in the prompt that is not the file's.
        assert_eq!(safe_name("a\u{3164}b\u{ffa0}.txt"), "a-b-.txt");
        assert_eq!(extension_for(Some("IMAGE/PNG")), ".png");
    }

    // Prevents: a file with a long name that the disk refuses (255 bytes,
    // three for a letter in Korean or Japanese), or a PDF that Read shows as
    // its raw source, its extension cut off.
    #[test]
    fn a_long_name_fits_the_disk_and_keeps_its_extension() {
        let long = "a".repeat(200);
        assert_eq!(safe_name(&long), long);
        assert_eq!(
            safe_name(&format!("{long}.pdf")),
            format!("{}.pdf", "a".repeat(196))
        );
        // Whole letters, of three bytes each.
        assert_eq!(
            safe_name(&format!("{}.pdf", "한".repeat(90))),
            format!("{}.pdf", "한".repeat(65))
        );
        // What follows its last dot is a sentence, not an extension.
        assert_eq!(safe_name(&format!("v1.{long}")).len(), NAME_BYTES);
    }

    // Prevents: an attachment Read can't open: Claude Code writes the prompt
    // in NFC, the path in it too, and the file kept the name it was sent with.
    #[tokio::test]
    async fn a_saved_file_opens_by_the_path_claude_code_has() {
        let dir = tempfile::tempdir().unwrap();
        let w = tests_support::worker(dir.path());
        tests_support::record_calls(&w);
        tests_support::reply(
            &w,
            "session::get-attachment",
            |_| json!({ "data": "aGVsbG8=", "attachment": {} }),
        );
        for name in [
            "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af}.txt",
            "\u{95c}\u{93e}.txt",
            "\u{212b}.txt",
            "\u{f900}.txt",
            "cafe\u{301}.txt",
            "a\u{1100}\u{1160}b.txt",
            "report (1).txt",
            &format!("{}.pdf", "\u{1112}\u{1161}\u{11ab}".repeat(90)),
            &"\u{65e5}".repeat(300),
        ] {
            let message = json!({ "role": "user", "content": [
                { "type": "file", "attachment_id": "a1", "name": name }] });
            let typed = crate::cli::pane::typed_text(&w.prompt_for("s1", &message).await);
            let written: String = typed.nfc().collect();
            let path = written.trim_end().rsplit("\n- ").next().unwrap();
            assert_eq!(
                std::fs::read(path).ok().as_deref(),
                Some(&b"hello"[..]),
                "{path}"
            );
        }
    }

    /// A message with a text file, as the console sends it: the words, what the
    /// file says, and the stored file.
    fn with_a_text_file(words: &str, says: &str) -> Value {
        json!({ "role": "user", "content": [
            { "type": "text", "text": words },
            { "type": "text", "text": format!("<attached-file path=\"notes.txt\" size=\"9\">\n{says}\n</attached-file>") },
            { "type": "file", "attachment_id": "a1", "name": "notes.txt" }] })
    }

    fn with_a_store(root: &std::path::Path) -> Arc<Worker> {
        let w = tests_support::worker(root);
        tests_support::record_calls(&w);
        tests_support::reply(
            &w,
            "session::get-attachment",
            |_| json!({ "data": "aGVsbG8=", "attachment": {} }),
        );
        w
    }

    #[tokio::test]
    async fn a_shell_message_has_the_path_of_a_file_and_not_its_text() {
        let dir = tempfile::tempdir().unwrap();
        let w = with_a_store(dir.path());
        for words in ["!ls", "!cat @attachment(id=\"a1\")"] {
            let message = with_a_text_file(words, "one\ntwo");
            let typed = crate::cli::pane::typed_text(&w.prompt_for("s1", &message).await);
            assert!(typed.starts_with(&words[..3]), "{typed:?}");
            assert!(typed.contains("notes.txt"), "{typed:?}");
            assert!(!typed.contains("two"), "{typed:?}");
        }
    }

    #[tokio::test]
    async fn a_command_has_the_path_of_a_file_and_not_its_text() {
        let dir = tempfile::tempdir().unwrap();
        let w = with_a_store(dir.path());
        let prompt = |words, says| {
            let (w, message) = (w.clone(), with_a_text_file(words, says));
            async move { w.prompt_for("s1", &message).await }
        };
        let typed = prompt("/review this", "one\ntwo").await;
        assert!(typed.starts_with("/review this /"), "{typed:?}");
        assert!(typed.ends_with("notes.txt"), "{typed:?}");
        assert!(!typed.contains("two"), "{typed:?}");
        // A message the model reads keeps it.
        let read = prompt("What is in it?", "one\ntwo").await;
        assert!(read.contains("one\ntwo\n</attached-file>"), "{read:?}");
        let path = prompt("/var/log/x.log is full", "one\ntwo").await;
        assert!(path.contains("one\ntwo"), "{path:?}");
    }

    #[test]
    fn what_a_client_adds_ends_the_words() {
        let typed = |text| typed_part(text, Runs::Shell);
        let file = "!ls\n\n<attached-file a>\nx\n</attached-file>";
        assert_eq!(typed(file), "!ls");
        assert_eq!(typed("!echo '<attached-file '"), "!echo '<attached-file '");
        assert_eq!(typed("!ls\n"), "!ls\n");
        let skill = "<skill id=\"a\">\nx\n</skill>";
        assert_eq!(typed(skill), "");
        assert_eq!(typed_part(skill, Runs::Command), skill);
    }

    #[test]
    fn the_prompt_names_what_was_saved_and_what_was_not() {
        let words = vec!["Look at these".to_string()];
        let files = vec!["/tmp/a.png".to_string()];
        assert_eq!(
            prompt_text(&words, &files, &[], None),
            "Look at these\n\nAttachments sent from the Chat (open them with Read):\n- /tmp/a.png"
        );
        let missing = vec![
            shown_name(Some(" Blood\ntest.pdf "), "a file"),
            shown_name(None, "an image"),
        ];
        assert_eq!(missing, ["Blood test.pdf", "an image"]);
        assert_eq!(
            prompt_text(&words, &files, &missing, None),
            "Look at these\n\nAttachments sent from the Chat (open them with Read):\n- /tmp/a.png\n\nAttachments sent from the Chat that could not be delivered (the person was told to send them again):\n- Blood test.pdf\n- an image"
        );
        assert_eq!(
            prompt_text(&[], &[], &missing[..1], None),
            "Attachments sent from the Chat that could not be delivered (the person was told to send them again):\n- Blood test.pdf"
        );
        assert_eq!(prompt_text(&words, &[], &[], None), "Look at these");
        assert_eq!(
            not_delivered_notice(&missing),
            "Claude Code could not get these attachments: Blood test.pdf, an image. Send them again."
        );
        assert_eq!(
            not_delivered_notice(&missing[..1]),
            "Claude Code could not get this attachment: Blood test.pdf. Send it again."
        );
    }
}

#[cfg(test)]
mod stored_tests {
    use super::*;
    use crate::cli::sess::Turn;
    use crate::cli::worker::tests_support;
    use std::time::Duration;

    /// `w`'s session-manager has the attachments `bytes_of` knows, and answers
    /// their pieces.
    fn stores(w: &Worker, bytes_of: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static) {
        tests_support::record_calls(w);
        tests_support::reply(w, "session::get-attachment", move |payload| {
            let bytes = bytes_of(payload["attachment_id"].as_str().unwrap());
            let offset = payload["offset"].as_u64().unwrap() as usize;
            let length = payload["length"].as_u64().unwrap() as usize;
            let end = bytes.len().min(offset + length);
            json!({
                "attachment": { "name": "clip.mp4", "size": bytes.len() },
                "data": base64::engine::general_purpose::STANDARD.encode(&bytes[offset..end]),
                "offset": offset,
            })
        });
    }

    fn sent(id: &str) -> Value {
        json!({ "type": "file", "attachment_id": id, "name": "clip.mp4" })
    }

    /// The paths a prompt lists.
    fn listed(prompt: &str) -> Vec<PathBuf> {
        let lines = prompt.lines().filter_map(|line| line.strip_prefix("- /"));
        lines
            .map(|path| std::path::Path::new("/").join(path))
            .collect()
    }

    #[tokio::test]
    async fn a_large_file_comes_in_pieces_and_once_however_often_it_is_mentioned() {
        const PIECE: usize = iii_attachment_download::PIECE as usize;
        let dir = tempfile::tempdir().unwrap();
        let w = tests_support::worker(dir.path());
        let clip = |id: &str| vec![id.as_bytes()[1]; PIECE + 1];
        stores(&w, clip);
        let content = json!({ "content": [sent("a1"), sent("a2"), sent("a1")] });
        let files = listed(&w.prompt_for("s1", &content).await);
        assert_eq!(files.len(), 3);
        // Two files with one name: both are there.
        assert!(files[0] != files[1] && files[0] == files[2]);
        assert!(std::fs::read(&files[0]).unwrap() == clip("a1"));
        assert!(std::fs::read(&files[1]).unwrap() == clip("a2"));
        for file in &files {
            assert!(file.to_str().unwrap().ends_with("-clip.mp4"));
            let meta = std::fs::metadata(file).unwrap();
            let mode = std::os::unix::fs::PermissionsExt::mode(&meta.permissions());
            assert_eq!(mode & 0o777, 0o600);
        }
        let folder = std::fs::read_dir(files[0].parent().unwrap()).unwrap();
        assert_eq!(folder.count(), 2);
        let asked: Vec<Value> = tests_support::calls(&w)
            .into_iter()
            .map(|(_, payload)| json!([payload["attachment_id"], payload["offset"]]))
            .collect();
        assert_eq!(
            json!(asked),
            json!([["a1", 0], ["a1", PIECE], ["a2", 0], ["a2", PIECE]])
        );
    }

    #[tokio::test]
    async fn a_file_that_fails_leaves_nothing_and_the_others_are_delivered() {
        let dir = tempfile::tempdir().unwrap();
        let w = tests_support::worker(dir.path());
        tests_support::record_calls(&w);
        tests_support::reply(&w, "session::get-attachment", |payload| {
            let mut answer = json!({
                "attachment": { "name": "notes.txt", "size": 5 }, "data": "bm90ZXM=", "offset": 0,
            });
            if payload["attachment_id"] == "a1" {
                answer["attachment"]["sha256"] = json!("of another file");
            }
            answer
        });
        let content = json!({ "content": [sent("a1"), sent("a2")] });
        let prompt = w.prompt_for("s1", &content).await;
        let files = listed(&prompt);
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), b"notes");
        assert!(
            prompt.ends_with("send them again):\n- clip.mp4"),
            "{prompt}"
        );
        let folder = std::fs::read_dir(files[0].parent().unwrap()).unwrap();
        assert_eq!(folder.count(), 1);
        assert_eq!(
            tests_support::notices(&w),
            ["Claude Code could not get this attachment: clip.mp4. Send it again."]
        );
    }

    #[test]
    fn a_full_disk_is_the_reason_the_person_gets() {
        let full = NotSaved::from(std::io::Error::from(std::io::ErrorKind::StorageFull));
        assert_eq!(
            missing_name("clip.mp4".into(), &full),
            "clip.mp4 (no free space to save it on the computer Claude Code runs on)"
        );
        let other = NotSaved::Failed("it is away".into());
        assert_eq!(missing_name("clip.mp4".into(), &other), "clip.mp4");
    }

    /// `c1`, with Claude Code at its prompt and a turn `t1`, whose file comes
    /// from a session-manager that answers its first piece only.
    fn hanging(root: &std::path::Path) -> Arc<Worker> {
        let w = crate::cli::owner::tests::fake_worker_with(
            root,
            r#"#!/bin/sh
case "$1" in
agents) echo '[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1","status":"idle"}]' ;;
attach) printf '\342\235\257 \n'; sleep 30 ;;
esac
"#,
        );
        tests_support::reply(&w, "session::get-attachment", |payload| {
            if payload["offset"] != 0 {
                return json!({ "__wait_ms": 600_000 });
            }
            let first = vec![7; iii_attachment_download::PIECE as usize];
            json!({
                "attachment": { "name": "clip.mp4", "size": first.len() + 1 },
                "data": base64::engine::general_purpose::STANDARD.encode(first),
                "offset": 0,
            })
        });
        w.with("c1", |s| {
            s.turn = Some(Turn::new("t1", now_ms()));
            // As it runs, so the turn does not start it again.
            let launch = json!({
                "version": crate::cli::sess::LAUNCH_VERSION, "hooks": false, "stream": false,
                "own_settings": true,
            });
            s.launch = Some(serde_json::from_value(launch).unwrap());
        });
        w
    }

    fn left(w: &Worker) -> Vec<String> {
        let folder = w.attachments_dir("c1").unwrap();
        let files = std::fs::read_dir(folder).unwrap().flatten();
        files
            .map(|f| f.file_name().into_string().unwrap())
            .collect()
    }

    /// The person stops `t1` while `work` waits for the rest of the first of
    /// two files: it ends, and nothing of them is left, asked for or said.
    /// `gone`: the turn ended before `work` looks again.
    async fn stopped_halfway(
        w: &Arc<Worker>,
        gone: bool,
        work: impl Future<Output = ()> + Send + 'static,
    ) {
        let asked = || {
            let calls = tests_support::calls(w).into_iter();
            calls
                .filter(|(function, _)| function == "session::get-attachment")
                .count()
        };
        let work = tokio::spawn(work);
        for _ in 0..1000 {
            if asked() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!((asked(), left(w).len()), (2, 1));
        let stop = json!({ "session_id": "c1", "turn_id": "t1" });
        assert_eq!(w.on_cancel(stop).await, json!({ "cancelling": true }));
        if gone {
            w.with("c1", |s| s.turn = None);
        }
        let ended = tokio::time::timeout(Duration::from_secs(5), work).await;
        ended.expect("the download goes on").unwrap();
        assert_eq!((asked(), left(w)), (2, Vec::new()));
    }

    #[tokio::test]
    async fn a_stop_ends_the_download_of_the_turns_files() {
        let dir = tempfile::tempdir().unwrap();
        let w = hanging(dir.path());
        let message = json!({ "content": [sent("a1"), sent("a2")] });
        let me = w.clone();
        let run = async move {
            me.run_turn("c1", "t1", &message, None, Default::default(), None)
                .await;
        };
        stopped_halfway(&w, false, run).await;
        assert!(tests_support::notices(&w).is_empty());
        w.stop();
    }

    #[tokio::test]
    async fn a_stop_ends_the_download_of_a_message_sent_into_the_turn() {
        let dir = tempfile::tempdir().unwrap();
        let w = hanging(dir.path());
        w.with("c1", |s| {
            s.steers.push(crate::cli::sess::Steer {
                entry_id: "e2".into(),
                turn_id: "t1".into(),
                text: None,
                typed: None,
                held: false,
            })
        });
        let message = json!({ "content": [sent("a1"), sent("a2")] });
        let me = w.clone();
        let steer = async move { me.type_steer("c1", "e2", &message, |_| true, false).await };
        stopped_halfway(&w, false, steer).await;
        // The Chat shows the message, and Claude Code never gets it.
        assert_eq!(tests_support::notices(&w), [crate::cli::behind::STOPPED]);
        assert_eq!(w.with("c1", |s| s.steers.len()), Some(0));
    }

    // Prevents: the Chat saying that a message was stopped when nobody stopped
    // it, or when its words could still be typed.
    #[tokio::test]
    async fn only_a_stop_drops_a_message_and_only_one_with_files() {
        let words = json!({ "type": "text", "text": "go on" });
        let mut stopping = Turn::new("t1", now_ms());
        stopping.stopping = true;
        // Typed, but for the terminal, which there is not.
        let typed = crate::cli::steer::LOST;
        for (block, turn, said) in [
            (words, Some(stopping.clone()), typed),
            // Its turn ended for a card.
            (sent("a1"), None, typed),
            (sent("a1"), Some(stopping), crate::cli::behind::STOPPED),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let w = tests_support::worker(dir.path());
            tests_support::record_calls(&w);
            tests_support::reply(
                &w,
                "session::get-attachment",
                |_| json!({ "attachment": { "size": 5 }, "data": "bm90ZXM=", "offset": 0 }),
            );
            let mut s = crate::cli::sess::Sess::new("s1", "/work");
            s.turn = turn;
            s.steers.push(crate::cli::sess::Steer {
                entry_id: "e2".into(),
                turn_id: "t1".into(),
                text: None,
                typed: None,
                held: false,
            });
            w.world().sessions.insert("s1".into(), s);
            let message = json!({ "content": [block] });
            w.type_steer("s1", "e2", &message, |_| true, false).await;
            assert_eq!(tests_support::notices(&w), [said]);
        }
    }

    #[tokio::test]
    async fn a_stop_ends_the_download_of_a_cards_answer() {
        let dir = tempfile::tempdir().unwrap();
        let w = hanging(dir.path());
        w.with("c1", |s| {
            let card = crate::cli::sess::Pending {
                request: json!({ "questions": [{ "header": "Color", "options": [] }] }),
                tx: None,
            };
            s.asks.push(("q1".into(), card));
        });
        let message = json!({ "content": [sent("a1"), sent("a2")] });
        let me = w.clone();
        let answer = async move { me.answer_by_message("c1", &message).await };
        stopped_halfway(&w, true, answer).await;
        assert!(tests_support::notices(&w).is_empty());
        let calls = tests_support::calls(&w);
        assert!(calls.iter().all(|(f, _)| f != "harness::ask::answer"));
    }

    // Prevents: a session-manager that hangs holding a turn up for minutes a
    // file.
    #[tokio::test]
    async fn the_files_of_a_message_share_one_wait() {
        let dir = tempfile::tempdir().unwrap();
        let w = tests_support::worker(dir.path());
        tests_support::record_calls(&w);
        tests_support::reply(
            &w,
            "session::get-attachment",
            |_| json!({ "__wait_ms": 6_000_000 }),
        );
        let content = json!({ "content": [sent("a1"), sent("a2"), sent("a3"), sent("a4")] });
        tokio::time::pause();
        let began = tokio::time::Instant::now();
        let prompt = w.prompt_for("s1", &content).await;
        assert_eq!(prompt.matches("clip.mp4").count(), 4);
        assert!(began.elapsed() < Duration::from_secs(90));
    }
}
