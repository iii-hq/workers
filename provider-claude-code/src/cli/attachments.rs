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

/// An attachment's name on one line, else what it is.
fn one_line(name: Option<&str>, what: &str) -> String {
    let line = name
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if line.is_empty() {
        what.to_string()
    } else {
        line
    }
}

/// How an attachment that could not be saved is named in the Chat.
fn shown_name(name: Option<&str>, what: &str) -> String {
    one_line(name, what).chars().take(80).collect()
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
fn prompt_text(words: &str, files: &[String], missing: &[String]) -> String {
    let mut text = words.to_string();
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
        files.to_vec(),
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
    /// The words with each attachment named where it stands, when one does.
    pub placed: Option<String>,
    /// What the message attached, as the prompt names it (empty without attachments).
    pub attached: String,
    /// The text to paste: the words, then what was attached.
    pub prompt: String,
}

/// `name` when no attachment before it has it, else `name-2`, `name-3`…, the
/// number before the extension. The app does the same when a file is attached;
/// this is for one that does not. Without brackets, which end a label.
fn own_name(name: &str, before: &[Attachment]) -> String {
    static PARTS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)^(.+?)((?:\.tar)?\.[^\s./\\]{1,12})$").unwrap());
    let name = name.replace(['[', ']'], "");
    let (stem, extension) = PARTS
        .captures(&name)
        .and_then(|parts| Some((parts.get(1)?.as_str(), parts.get(2)?.as_str())))
        .unwrap_or((name.as_str(), ""));
    let key = |name: &str| -> String { name.to_lowercase().nfc().collect() };
    let taken = |name: &str| before.iter().any(|a| key(&a.label) == key(name));
    let mut own = name.clone();
    let mut n = 2;
    while taken(&own) {
        own = format!("{stem}-{n}{extension}");
        n += 1;
    }
    own
}

#[derive(Default)]
struct Attachment<'a> {
    /// What the sentence and the list call it: its name, which no other
    /// attachment of the message has.
    label: String,
    is_picture: bool,
    /// A picture's inline bytes and their type.
    picture: Option<(&'a str, Option<&'a str>)>,
    /// The type of the stored original.
    mime: Option<&'a str>,
    attachment_id: Option<&'a str>,
    name: Option<&'a str>,
}

/// The message's attachments, each once, and which of them stands at a block.
/// The apps send a picture as a `file` block and an `image` twin with the same
/// `attachment_id`; the same picture may stand at several places.
fn attached(content: &[Value]) -> (Vec<Attachment<'_>>, Vec<Option<usize>>) {
    let mut found: Vec<Attachment> = Vec::new();
    let mut at = Vec::new();
    for block in content {
        let image = match block["type"].as_str() {
            Some("file") => false,
            Some("image") => true,
            _ => {
                at.push(None);
                continue;
            }
        };
        let id = block["attachment_id"].as_str().filter(|id| !id.is_empty());
        let mime = block["mime"].as_str().or(block["mime_type"].as_str());
        let name = block["name"].as_str();
        let known = found
            .iter()
            .position(|a| id.is_some() && a.attachment_id == id);
        // A picture stands where its reference does, wherever its bytes come.
        let twin = image && known.is_some();
        let index = known.unwrap_or_else(|| {
            found.push(Attachment {
                attachment_id: id,
                ..Attachment::default()
            });
            found.len() - 1
        });
        let a = &mut found[index];
        a.name = a.name.or(name);
        a.is_picture |= image;
        if image {
            let data = block["data"].as_str().filter(|data| !data.is_empty());
            a.picture = a.picture.or(data.map(|data| (data, mime)));
        } else {
            a.mime = a.mime.or(mime);
        }
        at.push((!twin).then_some(index));
    }
    for index in 0..found.len() {
        let a = &found[index];
        let name = one_line(a.name, if a.is_picture { "image" } else { "file" });
        found[index].label = own_name(&name, &found[..index]);
    }
    (found, at)
}

/// `text` with the name of each attachment it points at with an
/// `@attachment(id="…")` token, which is how the iii app marks its place, and
/// those attachments. A token in code, or for a file the message does not
/// carry, stays as written.
fn with_names(text: &str, found: &[Attachment]) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(text.len());
    let mut stand = Vec::new();
    let mut at = 0;
    for (range, token) in mention_contract::parse_prose_mention_spans(text) {
        let index = found
            .iter()
            .position(|a| token.name == "attachment" && a.attachment_id == Some(token.id.as_str()));
        if let Some(index) = index {
            out.push_str(&text[at..range.start]);
            out.push_str(&format!("[{}]", found[index].label));
            stand.push(index);
            at = range.end;
        }
    }
    out.push_str(&text[at..]);
    (out, stand)
}

/// The words with each attachment named where it stands, as in `make
/// [image.png] look like [image-2.png]`: at its token in the text, else
/// where its block is. `None` when all come after the words: they are only
/// listed.
fn words_in_place(content: &[Value], found: &[Attachment], at: &[Option<usize>]) -> Option<String> {
    let mut marked = Vec::new();
    let texts: Vec<Option<String>> = content
        .iter()
        .map(|block| {
            let text = block["text"]
                .as_str()
                .filter(|text| block["type"] == "text" && !text.is_empty())?;
            let (text, stand) = with_names(text, found);
            marked.extend(stand);
            Some(text)
        })
        .collect();
    let first = texts.iter().position(Option::is_some)?;
    let last = texts.iter().rposition(Option::is_some)?;
    let stands = |index: &Option<usize>| index.filter(|index| !marked.contains(index));
    let mut named = !marked.is_empty();
    if !named && at[..last].iter().all(Option::is_none) {
        return None;
    }
    // A command is one only at the very start.
    let command = texts[first].as_deref().is_some_and(|t| t.starts_with('/'));
    let mut words = String::new();
    let mut after_file = false;
    for (text, index) in texts.iter().zip(at) {
        if let Some(index) = stands(index) {
            if words.is_empty() && command {
                continue;
            }
            if words.ends_with(|c: char| !c.is_whitespace()) {
                words.push(' ');
            }
            words.push_str(&format!("[{}]", found[index].label));
            after_file = true;
            named = true;
        } else if let Some(text) = text {
            // What the app adds to the words (`<attached-file …>`) starts a line.
            if !words.is_empty() && (!after_file || text.starts_with('<')) {
                words.push('\n');
            } else if after_file && text.starts_with(char::is_alphanumeric) {
                words.push(' ');
            }
            words.push_str(text);
            after_file = false;
        }
    }
    named.then_some(words)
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
    /// path: the stored original (`session::get-attachment`), else a picture's
    /// inline bytes. Those come first when Claude Code could not open the
    /// original, a HEIC photo say, which the apps convert.
    async fn save_attachment(&self, id: &str, a: &Attachment<'_>) -> Option<PathBuf> {
        let picture = a.picture.and_then(|(data, mime)| {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data)
                .ok()?;
            (!bytes.is_empty()).then_some((bytes, mime))
        });
        let opens = a
            .mime
            .is_some_and(|mime| !extension_for(Some(mime)).is_empty());
        let mut stored: Option<Value> = None;
        let mut bytes = None;
        if let Some(attachment_id) = a.attachment_id
            && (opens || picture.is_none())
        {
            let answer = self
                .call(
                    "session::get-attachment",
                    json!({ "session_id": id, "attachment_id": attachment_id }),
                    30_000,
                )
                .await
                .map_err(|error| tracing::warn!(%error, "fetching an attachment failed"))
                .ok();
            bytes = answer
                .as_ref()
                .and_then(|answer| answer["data"].as_str())
                .and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok())
                .filter(|b| !b.is_empty());
            stored = answer.map(|answer| answer["attachment"].clone());
        }
        let inline = bytes.is_none();
        let (bytes, mime) = match (bytes, picture) {
            (Some(bytes), _) => (Some(bytes), a.mime),
            (None, Some((bytes, mime))) => (Some(bytes), mime),
            (None, None) => (None, None),
        };
        let bytes = bytes?;
        let mime = mime.map(str::to_string).or_else(|| {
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
        let extension = extension_for(mime.as_deref());
        let base = if given.is_empty() {
            format!("attachment{extension}")
        } else if inline && a.mime != mime.as_deref() {
            // The original's name, but not its type: Read goes by the extension.
            let stem = given
                .rsplit_once('.')
                .map_or(given.as_str(), |(stem, _)| stem);
            format!("{stem}{extension}")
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
        let words = content
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str().filter(|t| !t.is_empty()))
            .collect::<Vec<_>>()
            .join("\n");
        let (found, at) = attached(&content);
        let placed = words_in_place(&content, &found, &at);
        let named = placed.is_some();
        let mut files = Vec::new();
        let mut missing = Vec::new();
        for a in &found {
            let what = if a.is_picture { "an image" } else { "a file" };
            match self.save_attachment(id, a).await {
                Some(file) if named => {
                    files.push(format!("{}: {}", a.label, file.display()));
                }
                Some(file) => files.push(file.display().to_string()),
                None if named => missing.push(a.label.clone()),
                None => missing.push(shown_name(a.name, what)),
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
            attached: prompt_text("", &files, &missing),
            prompt: prompt_text(placed.as_deref().unwrap_or(&words), &files, &missing),
            words,
            placed,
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

    fn picture(id: &str, name: &str, mime: &str) -> [Value; 2] {
        [
            json!({ "type": "file", "attachment_id": id, "name": name, "mime": mime, "size": 1 }),
            json!({ "type": "image", "attachment_id": id, "mime": "image/jpeg", "data": "aW5saW5l" }),
        ]
    }

    /// The words of the prompt, then its listed files as `label: name = bytes`.
    async fn sent(content: Vec<Value>) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let w = tests_support::worker(dir.path());
        tests_support::record_calls(&w);
        tests_support::reply(
            &w,
            "session::get-attachment",
            |_| json!({ "data": "c3RvcmVk", "attachment": {} }),
        );
        let message = json!({ "role": "user", "content": content });
        let prompt = w.prompt_for("s1", &message).await;
        let (words, listed) = prompt
            .split_once("\n\nAttachments sent from the Chat (open them with Read):")
            .unwrap();
        std::iter::once(words.to_string())
            .chain(listed.split("\n- ").skip(1).map(|line| {
                let (label, path) = line.split_once(": ").unwrap_or(("", line));
                let file = path.rsplit('/').next().unwrap();
                let name = file.splitn(3, '-').nth(2).unwrap();
                let bytes = std::fs::read_to_string(path).unwrap();
                format!("{label}: {name} = {bytes}")
            }))
            .collect()
    }

    #[tokio::test]
    async fn pictures_in_the_sentence_are_named_there_and_saved_once() {
        let text = |t: &str| vec![json!({ "type": "text", "text": t })];
        let [a, a_picture] = picture("a", "image.png", "image/png");
        let b = picture("b", "IMG_1.HEIC", "image/heic");
        let notes = |id: &str| json!({ "type": "file", "attachment_id": id, "name": "notes.txt", "mime": "text/plain" });
        let content = [
            text("make "),
            vec![a.clone(), a_picture],
            text(" look like "),
            b.to_vec(),
            text(", see "),
            vec![notes("c")],
            text(" and "),
            vec![notes("d")],
            text(" about "),
            vec![a],
        ]
        .concat();
        assert_eq!(
            sent(content).await,
            [
                "make [image.png] look like [IMG_1.HEIC], see [notes.txt] and [notes-2.txt] about [image.png]",
                "image.png: image.png = stored",
                // Claude Code can't open HEIC: the picture the app converted.
                "IMG_1.HEIC: IMG_1.jpg = inline",
                "notes.txt: notes.txt = stored",
                "notes-2.txt: notes.txt = stored",
            ]
        );
    }

    #[tokio::test]
    async fn the_first_and_the_last_are_named_and_a_command_stays_one() {
        let text = |t: &str| json!({ "type": "text", "text": t });
        let a = || picture("a", "image.png", "image/png").to_vec();
        let b = || picture("b", "image.png", "image/png").to_vec();
        let around = |t: &str| [a(), vec![text(t)], b(), vec![text("<attached-file x>")]].concat();
        assert_eq!(
            sent(around("should look like")).await[0],
            "[image.png] should look like [image-2.png]\n<attached-file x>"
        );
        assert_eq!(
            sent(around("/review")).await[0],
            "/review [image-2.png]\n<attached-file x>"
        );
    }

    // An app that sends the pictures after everything names each once too.
    #[tokio::test]
    async fn a_picture_stands_where_its_reference_does() {
        let text = |t: &str| json!({ "type": "text", "text": t });
        let [a, a_picture] = picture("a", "image.png", "image/png");
        let [b, b_picture] = picture("b", "image.png", "image/png");
        let content = vec![
            text("make "),
            a,
            text(" look like"),
            b,
            b_picture,
            a_picture,
        ];
        assert_eq!(
            sent(content).await[0],
            "make [image.png] look like [image-2.png]"
        );
    }

    // The iii app marks the place in the text and sends the files after it.
    #[tokio::test]
    async fn a_file_stands_where_its_token_does() {
        let text = |t: &str| vec![json!({ "type": "text", "text": t })];
        let content = [
            text(
                "make @attachment(id=\"a\") look like @attachment(id=\"b\"), not @attachment(id=\"gone\") or `@attachment(id=\"a\")`",
            ),
            picture("a", "image.png", "image/png").to_vec(),
            picture("b", "image-2.png", "image/png").to_vec(),
        ]
        .concat();
        assert_eq!(
            sent(content).await,
            [
                "make [image.png] look like [image-2.png], not @attachment(id=\"gone\") or `@attachment(id=\"a\")`",
                "image.png: image.png = stored",
                "image-2.png: image-2.png = stored",
            ]
        );
    }

    #[test]
    fn a_taken_name_gets_a_number_before_its_extension() {
        let own = |names: &[&str]| -> Vec<String> {
            let blocks: Vec<Value> = names
                .iter()
                .map(|name| json!({ "type": "file", "name": name }))
                .collect();
            let (found, _) = attached(&blocks);
            found.into_iter().map(|a| a.label).collect()
        };
        assert_eq!(
            own(&["a] [b.txt", "x.tar.gz", "X.tar.gz", ".env", ".env", "", ""]),
            [
                "a b.txt",
                "x.tar.gz",
                "X-2.tar.gz",
                ".env",
                ".env-2",
                "file",
                "file-2"
            ]
        );
        // As long as the chip shows it, with its ending.
        let long = format!("{}.png", "i".repeat(100));
        assert_eq!(own(&[&long]), [long.as_str()]);
        assert_eq!(
            own(&["i.png", "i-2.png", "i.png"]),
            ["i.png", "i-2.png", "i-3.png"]
        );
    }

    #[tokio::test]
    async fn one_picture_after_the_words_is_only_listed() {
        let [file, image] = picture("a", "image.png", "image/png");
        let words = json!({ "type": "text", "text": "What is this?" });
        assert_eq!(
            sent(vec![words, file, image]).await,
            ["What is this?", ": image.png = stored"]
        );
    }

    #[test]
    fn the_prompt_names_what_was_saved_and_what_was_not() {
        let words = "Look at these";
        let files = vec!["/tmp/a.png".to_string()];
        assert_eq!(
            prompt_text(words, &files, &[]),
            "Look at these\n\nAttachments sent from the Chat (open them with Read):\n- /tmp/a.png"
        );
        let missing = vec![
            shown_name(Some(" Blood\ntest.pdf "), "a file"),
            shown_name(None, "an image"),
        ];
        assert_eq!(missing, ["Blood test.pdf", "an image"]);
        assert_eq!(
            prompt_text(words, &files, &missing),
            "Look at these\n\nAttachments sent from the Chat (open them with Read):\n- /tmp/a.png\n\nAttachments sent from the Chat that could not be delivered (the person was told to send them again):\n- Blood test.pdf\n- an image"
        );
        assert_eq!(
            prompt_text("", &[], &missing[..1]),
            "Attachments sent from the Chat that could not be delivered (the person was told to send them again):\n- Blood test.pdf"
        );
        assert_eq!(prompt_text(words, &[], &[]), "Look at these");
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
