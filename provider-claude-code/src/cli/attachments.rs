//! Files attached in the Chat: saved where Claude Code reads them without
//! asking, and named in the prompt.

use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use base64::Engine as _;
use regex::Regex;
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

use crate::cli::util::{now_ms, random_hex};
use crate::cli::worker::{Worker, slug_for};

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
        // SAFETY: getuid has no preconditions and cannot fail.
        let uid = unsafe { libc::getuid() };
        Some(
            PathBuf::from(format!("/tmp/claude-{uid}"))
                .join(slug_for(&cwd))
                .join(claude?)
                .join("scratchpad"),
        )
    }

    /// Saves a file attached in the Chat where `claude` reads it without
    /// asking (the scratchpad, else the worker's state folder) and answers its
    /// path: an inline image's own bytes, else the stored original
    /// (`session::get-attachment`).
    async fn save_attachment(&self, id: &str, a: Attachment<'_>) -> Option<PathBuf> {
        let mut bytes = a
            .data
            .and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok())
            .filter(|b| !b.is_empty());
        let mut stored: Option<Value> = None;
        if bytes.is_none() {
            let attachment_id = a.attachment_id?;
            let answer = self
                .call(
                    "session::get-attachment",
                    json!({ "session_id": id, "attachment_id": attachment_id }),
                    30_000,
                )
                .await
                .map_err(|error| tracing::warn!(%error, "fetching an attachment failed"))
                .ok()?;
            bytes = answer["data"]
                .as_str()
                .and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok())
                .filter(|b| !b.is_empty());
            stored = Some(answer["attachment"].clone());
        }
        let bytes = bytes?;
        let mime = a.mime.map(str::to_string).or_else(|| {
            stored
                .as_ref()
                .and_then(|s| s["mime"].as_str().map(str::to_string))
        });
        let given = a
            .name
            .map(str::to_string)
            .or_else(|| {
                stored
                    .as_ref()
                    .and_then(|s| s["name"].as_str().map(str::to_string))
            })
            .map(|n| safe_name(&n))
            .unwrap_or_default();
        let base = if given.is_empty() {
            format!("attachment{}", extension_for(mime.as_deref()))
        } else {
            given
        };
        let mut dir = self.scratchpad_dir(id).map(|d| d.join("chat-attachments"));
        if let Some(d) = &dir
            && create_private_dir(d).is_err()
        {
            dir = None;
        }
        let dir = match dir {
            Some(d) => d,
            None => {
                let safe: String = id
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                    .collect();
                let d = self.config.attach_dir().join(safe);
                create_private_dir(&d).ok()?;
                d
            }
        };
        let file = dir.join(format!("{}-{}-{}", now_ms(), random_hex(2), base));
        crate::cli::hooks::write_private(&file, &bytes)
            .map_err(|error| tracing::warn!(%error, "saving an attachment failed"))
            .ok()?;
        Some(file)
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
                    match self.save_attachment(id, a).await {
                        Some(f) => files.push(f),
                        None => missing.push(shown_name(b["name"].as_str(), "an image")),
                    }
                }
                Some("file") => {
                    let a = Attachment {
                        data: None,
                        mime: b["mime"].as_str(),
                        attachment_id: b["attachment_id"].as_str(),
                        name: b["name"].as_str(),
                    };
                    match self.save_attachment(id, a).await {
                        Some(f) => files.push(f),
                        None => missing.push(shown_name(b["name"].as_str(), "a file")),
                    }
                }
                _ => {}
            }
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
