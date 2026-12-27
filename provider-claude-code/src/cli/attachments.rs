//! Files attached in the Chat: saved where Claude Code reads them without
//! asking, and named in the prompt.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use base64::Engine as _;
use iii_attachment_download::{GET_ATTACHMENT, NotSaved, TIMEOUT_MS, download, save};
use regex::Regex;
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

use crate::cli::util::{now_ms, random_hex};
use crate::cli::worker::{Worker, slug_for};

mod copies;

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
        NotSaved::Failed(_) => name,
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

/// The text to paste: the words, the paths of the saved attachments, and the
/// attachments that could not be saved, so Claude Code does not answer as if
/// it had read them.
fn prompt_text(words: &[String], files: &[PathBuf], missing: &[String]) -> String {
    let mut text = words.join("\n");
    let mut section = |title: &str, items: Vec<String>| {
        if items.is_empty() {
            return;
        }
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(title);
        for item in items {
            text.push_str("\n- ");
            text.push_str(&item);
        }
    };
    section(
        "Attachments sent from the Chat (open them with Read):",
        files.iter().map(|f| f.display().to_string()).collect(),
    );
    section(
        "Attachments sent from the Chat that could not be delivered (the person was told to send them again):",
        missing.to_vec(),
    );
    text
}

/// A Chat message as text.
pub struct MessageText {
    /// The person's own words: the message's text blocks.
    pub words: String,
    /// What the message attached, as the prompt names it (empty without attachments).
    pub attached: String,
    /// The text to paste: the words, then what was attached.
    pub prompt: String,
}

struct Attachment<'a> {
    data: Option<&'a str>,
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

    /// Saves a file attached in the Chat ([`Self::attachments_dir`]) and
    /// answers its path: an inline image's own bytes, else the stored original.
    async fn save_attachment(&self, id: &str, a: Attachment<'_>) -> Result<PathBuf, NotSaved> {
        let dir = self.attachments_dir(id)?;
        let temp = dir.join(format!(".{}-{}.part", now_ms(), random_hex(8)));
        let inline = a
            .data
            .and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok())
            .filter(|b| !b.is_empty());
        let saved = match (inline, a.attachment_id) {
            (Some(bytes), _) => save(temp, &bytes)?,
            (None, Some(attachment_id)) => {
                let call = |payload| self.call(GET_ATTACHMENT, payload, TIMEOUT_MS);
                download(id, attachment_id, || Ok(temp), call).await?
            }
            (None, None) => return Err(NotSaved::Failed("the message has no bytes of it".into())),
        };
        let stored = |key: &str| saved.attachment[key].as_str().map(str::to_string);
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
        let file = dir.join(format!("{}-{}-{}", now_ms(), random_hex(2), base));
        saved.rename(&file)?;
        Ok(file)
    }

    /// [`Self::save_attachment`], which fetches a stored original once for a
    /// message: `fetched` has what became of the ones before.
    async fn save_once(
        &self,
        id: &str,
        a: Attachment<'_>,
        fetched: &mut HashMap<String, Result<PathBuf, NotSaved>>,
    ) -> Result<PathBuf, NotSaved> {
        let original = a
            .attachment_id
            .filter(|_| a.data.is_none_or(str::is_empty))
            .map(str::to_string);
        if let Some(known) = original.as_ref().and_then(|o| fetched.get(o)) {
            return known.clone();
        }
        let saved = self.save_attachment(id, a).await;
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
        let content: Vec<Value> = match message {
            Value::String(s) => vec![json!({ "type": "text", "text": s })],
            _ => match &message["content"] {
                Value::String(s) => vec![json!({ "type": "text", "text": s })],
                Value::Array(blocks) => blocks.clone(),
                _ => Vec::new(),
            },
        };
        let mut words = Vec::new();
        let mut files = Vec::new();
        let mut missing = Vec::new();
        let mut fetched = HashMap::new();
        for b in &content {
            match b["type"].as_str() {
                Some("text") => {
                    if let Some(t) = b["text"].as_str().filter(|t| !t.is_empty()) {
                        words.push(t.to_string());
                    }
                }
                Some("image") => {
                    let a = Attachment {
                        data: b["data"].as_str(),
                        mime: b["mime"].as_str().or(b["mime_type"].as_str()),
                        attachment_id: b["attachment_id"].as_str(),
                        name: None,
                    };
                    match self.save_once(id, a, &mut fetched).await {
                        Ok(f) => files.push(f),
                        Err(why) => missing.push(missing_name(
                            shown_name(b["name"].as_str(), "an image"),
                            &why,
                        )),
                    }
                }
                Some("file") => {
                    let a = Attachment {
                        data: None,
                        mime: b["mime"].as_str(),
                        attachment_id: b["attachment_id"].as_str(),
                        name: b["name"].as_str(),
                    };
                    match self.save_once(id, a, &mut fetched).await {
                        Ok(f) => files.push(f),
                        Err(why) => missing
                            .push(missing_name(shown_name(b["name"].as_str(), "a file"), &why)),
                    }
                }
                _ => {}
            }
        }
        // After a full disk too: it may make the room the file needs.
        if !(files.is_empty() && missing.is_empty()) {
            self.sweep_copies();
        }
        if !missing.is_empty() {
            tracing::warn!(
                count = missing.len(),
                "attachments not delivered to Claude Code"
            );
            self.notice(id, &not_delivered_notice(&missing)).await;
        }
        MessageText {
            words: words.join("\n"),
            attached: prompt_text(&[], &files, &missing),
            prompt: prompt_text(&words, &files, &missing),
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

    #[test]
    fn the_prompt_names_what_was_saved_and_what_was_not() {
        let words = vec!["Look at these".to_string()];
        let files = vec![PathBuf::from("/tmp/a.png")];
        assert_eq!(
            prompt_text(&words, &files, &[]),
            "Look at these\n\nAttachments sent from the Chat (open them with Read):\n- /tmp/a.png"
        );
        let missing = vec![
            shown_name(Some(" Blood\ntest.pdf "), "a file"),
            shown_name(None, "an image"),
        ];
        assert_eq!(missing, ["Blood test.pdf", "an image"]);
        assert_eq!(
            prompt_text(&words, &files, &missing),
            "Look at these\n\nAttachments sent from the Chat (open them with Read):\n- /tmp/a.png\n\nAttachments sent from the Chat that could not be delivered (the person was told to send them again):\n- Blood test.pdf\n- an image"
        );
        assert_eq!(
            prompt_text(&[], &[], &missing[..1]),
            "Attachments sent from the Chat that could not be delivered (the person was told to send them again):\n- Blood test.pdf"
        );
        assert_eq!(prompt_text(&words, &[], &[]), "Look at these");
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
    use crate::cli::worker::tests_support;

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
}
