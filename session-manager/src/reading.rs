//! What an attached file is and how an agent reads it: the kind
//! (`session::read-attachment`, the `@attachment` mention), the character
//! window of a text, the human size, and the recipes (`how_to_read`) for
//! everything that is not read as text.
//!
//! The kind follows the ADE's `classifyAttachment`
//! (`ade/web/src/lib/attachments/`): a PDF, then an office document, then
//! markup (SVG, HTML, XML read as the text they are), then an image, then
//! text; anything else is binary. A text file whose bytes are not UTF-8 is
//! binary too ([`AttachmentKind::of_bytes`]).
//!
//! Every recipe is `fp::pipe` calls that start from `session::get-attachment`,
//! so the bytes travel worker to worker and never through the model: one call
//! for a file one message carries, a series that saves it part by part for a
//! larger one.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::functions::get_attachment::{MAX_LENGTH, MAX_WHOLE_BYTES};

use crate::types::AttachmentMeta;

/// What `session::read-attachment` makes of a stored file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AttachmentKind {
    /// UTF-8 text, returned in character windows.
    Text,
    /// A picture.
    Image,
    /// A PDF, read through `pdf::to-markdown`.
    Pdf,
    /// An office document (Word, Excel, PowerPoint, OpenDocument, RTF, EPUB,
    /// CSV), converted by `document::to-markdown` and returned in character
    /// windows.
    Document,
    /// Anything else: saved in a temporary folder and opened with the agent's
    /// own tools.
    Binary,
}

/// Extensions read as text whatever the declared type (the ADE's
/// `TEXT_EXTENSIONS`).
pub const TEXT_EXTENSIONS: &[&str] = &[
    "txt",
    "md",
    "markdown",
    "mdx",
    "rst",
    "log",
    "json",
    "jsonl",
    "yaml",
    "yml",
    "toml",
    "ini",
    "env",
    "xml",
    "svg",
    "html",
    "htm",
    "css",
    "scss",
    "sql",
    "sh",
    "bash",
    "zsh",
    "fish",
    "ps1",
    "js",
    "jsx",
    "mjs",
    "cjs",
    "ts",
    "tsx",
    "rs",
    "go",
    "py",
    "rb",
    "java",
    "kt",
    "swift",
    "c",
    "h",
    "cc",
    "cpp",
    "hpp",
    "cs",
    "php",
    "lua",
    "r",
    "dockerfile",
    "gitignore",
    "diff",
    "patch",
];

/// Declared types read as text besides `text/*`.
const TEXT_MIMES: &[&str] = &["application/json", "application/xml", "application/x-yaml"];

/// Extensions the `document` worker converts (the ADE's
/// `DOCUMENT_EXTENSIONS`; `pdf` has its own worker).
pub const DOCUMENT_EXTENSIONS: &[&str] = &[
    "doc", "docx", "docm", "ppt", "pps", "pot", "pptx", "pptm", "ppsx", "ppsm", "xls", "xlsx",
    "xlsm", "xlsb", "odt", "ods", "odp", "rtf", "epub", "csv",
];

/// Picture extensions (the ADE's `IMAGE_EXTENSIONS`).
pub const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "heic", "heif", "bmp", "tif", "tiff", "avif",
];

/// Markup a browser may call an image or a document, read as text.
const MARKUP_EXTENSIONS: &[&str] = &["svg", "html", "htm", "xml"];
const MARKUP_MIMES: &[&str] = &["image/svg+xml", "text/html", "application/xml", "text/xml"];

/// Default and ceiling of a text window, in characters.
pub const DEFAULT_MAX_CHARS: u64 = 20_000;
pub const MAX_MAX_CHARS: u64 = 100_000;

/// Characters a recipe's receipt shows (`fp::pipe`'s `preview_chars` cap).
pub const PREVIEW_CHARS: u64 = 8_000;

/// The functions the recipes call, probed on the engine before a recipe is
/// offered.
pub const FP_PIPE: &str = "fp::pipe";
pub const PDF_TO_MARKDOWN: &str = "pdf::to-markdown";
pub const SHELL_EXEC: &str = "shell::exec";

/// What turns an office document into text for `session::read-attachment`.
pub const DOCUMENT_TO_MARKDOWN: &str = "document::to-markdown";

/// The lowercase extension after the last dot; empty for none, a leading
/// dot only (`.env`) or a trailing dot (the ADE's `extensionOf`).
pub fn extension_of(name: &str) -> String {
    match name.rfind('.') {
        Some(dot) if dot > 0 && dot + 1 < name.len() => name[dot + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// The declared type without parameters, lowercase (`text/plain; charset=utf-8`
/// → `text/plain`).
fn bare_mime(mime: &str) -> String {
    mime.split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

impl AttachmentKind {
    /// The kind by name and declared type alone: what a mention shows without
    /// reading the bytes.
    pub fn of(name: &str, mime: &str) -> Self {
        let ext = extension_of(name);
        let ext = ext.as_str();
        let mime = bare_mime(mime);
        let mime = mime.as_str();
        if mime == "application/pdf" || ext == "pdf" {
            AttachmentKind::Pdf
        } else if DOCUMENT_EXTENSIONS.contains(&ext) {
            AttachmentKind::Document
        } else if MARKUP_EXTENSIONS.contains(&ext) || MARKUP_MIMES.contains(&mime) {
            AttachmentKind::Text
        } else if mime.starts_with("image/") || IMAGE_EXTENSIONS.contains(&ext) {
            AttachmentKind::Image
        } else if TEXT_EXTENSIONS.contains(&ext)
            || mime.starts_with("text/")
            || TEXT_MIMES.contains(&mime)
        {
            AttachmentKind::Text
        } else {
            AttachmentKind::Binary
        }
    }

    /// The kind `session::read-attachment` answers: [`AttachmentKind::of`],
    /// with a text file whose bytes are not UTF-8 demoted to binary.
    pub fn of_bytes(name: &str, mime: &str, bytes: &[u8]) -> Self {
        match Self::of(name, mime) {
            AttachmentKind::Text if std::str::from_utf8(bytes).is_err() => AttachmentKind::Binary,
            kind => kind,
        }
    }

    /// The word a mention's description uses (`PDF · 1.2 MB`).
    pub fn label(self) -> &'static str {
        match self {
            AttachmentKind::Text => "Text",
            AttachmentKind::Image => "Image",
            AttachmentKind::Pdf => "PDF",
            AttachmentKind::Document => "Document",
            AttachmentKind::Binary => "File",
        }
    }
}

/// A size for people: `512 B`, `1.2 MB`, `338 KB`, `11 MB` (1024-based, one
/// decimal below 10).
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if value < 10.0 {
        let rounded = format!("{value:.1}");
        let trimmed = rounded.strip_suffix(".0").unwrap_or(&rounded);
        format!("{trimmed} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// One window of a text, in characters (Unicode scalar values).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextWindow {
    pub text: String,
    /// Where the window starts (the requested offset, at most the length).
    pub offset: u64,
    /// Where the next window starts; `None` at the end.
    pub next_offset: Option<u64>,
    pub total_chars: u64,
    /// Text remains after this window.
    pub truncated: bool,
}

/// The window `[offset, offset + max_chars)` of `text`; `max_chars` is
/// clamped to `1..=MAX_MAX_CHARS` and defaults to `DEFAULT_MAX_CHARS`.
pub fn text_window(text: &str, offset: Option<u64>, max_chars: Option<u64>) -> TextWindow {
    let mut scan = WindowScan::new(offset, max_chars);
    scan.read(text);
    scan.window()
}

/// [`text_window`] of a file read piece by piece, holding no more of it than
/// the window. Every piece is read: the window's place is in characters, and
/// a file is text only when all of it is UTF-8.
pub struct WindowScan {
    offset: u64,
    max_chars: u64,
    text: String,
    /// Characters read so far.
    chars: u64,
    /// The bytes of a character cut by the end of the last piece.
    cut: Vec<u8>,
}

impl WindowScan {
    pub fn new(offset: Option<u64>, max_chars: Option<u64>) -> Self {
        Self {
            offset: offset.unwrap_or(0),
            max_chars: max_chars
                .unwrap_or(DEFAULT_MAX_CHARS)
                .clamp(1, MAX_MAX_CHARS),
            text: String::new(),
            chars: 0,
            cut: Vec::new(),
        }
    }

    /// Read the file's next bytes; `false` when they are not UTF-8.
    #[must_use]
    pub fn push(&mut self, piece: &[u8]) -> bool {
        let joined;
        let bytes = if self.cut.is_empty() {
            piece
        } else {
            joined = [&std::mem::take(&mut self.cut), piece].concat();
            &joined
        };
        let whole = match std::str::from_utf8(bytes) {
            Ok(_) => bytes.len(),
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => return false,
        };
        self.cut = bytes[whole..].to_vec();
        self.read(std::str::from_utf8(&bytes[..whole]).expect("checked above"));
        true
    }

    fn read(&mut self, text: &str) {
        let count = text.chars().count() as u64;
        let end = self.offset.saturating_add(self.max_chars);
        let from = self.offset.saturating_sub(self.chars);
        let to = end.saturating_sub(self.chars).min(count);
        if from < to {
            self.text
                .extend(text.chars().skip(from as usize).take((to - from) as usize));
        }
        self.chars += count;
    }

    /// The window, once the whole file was read; `None` when it ends inside
    /// a character, so it is not UTF-8.
    pub fn finish(self) -> Option<TextWindow> {
        self.cut.is_empty().then(|| self.window())
    }

    fn window(self) -> TextWindow {
        let total = self.chars;
        let start = self.offset.min(total);
        let end = start.saturating_add(self.max_chars).min(total);
        let next_offset = (end < total).then_some(end);
        TextWindow {
            text: self.text,
            offset: start,
            next_offset,
            total_chars: total,
            truncated: next_offset.is_some(),
        }
    }
}

/// Which of the recipes' functions the engine has right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecipeFunctions {
    pub fp_pipe: bool,
    pub pdf_to_markdown: bool,
    pub shell_exec: bool,
}

impl RecipeFunctions {
    pub const ALL: RecipeFunctions = RecipeFunctions {
        fp_pipe: true,
        pdf_to_markdown: true,
        shell_exec: true,
    };
}

fn quoted(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

/// The name a saved copy gets: the attachment's name with path separators and
/// control characters replaced, never empty, `.` or `..`.
pub fn saved_file_name(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    match cleaned.as_str() {
        "" | "." | ".." => "attachment".to_string(),
        _ => cleaned,
    }
}

/// The two steps every recipe starts with: the stored bytes, then their
/// base64 alone.
fn fetch_steps(meta: &AttachmentMeta) -> String {
    format!(
        r#"{{"function":"session::get-attachment","payload":{{"session_id":{},"attachment_id":{}}}}},{{"function":"fp::get","payload":{{"path":"/data"}}}}"#,
        quoted(&meta.session_id),
        quoted(&meta.attachment_id),
    )
}

/// `fp::pipe` that converts a PDF with `pdf::to-markdown` and leaves the
/// markdown as the receipt's preview.
pub fn markdown_call(meta: &AttachmentMeta) -> String {
    format!(
        r#"fp::pipe {{"through":[{},{{"function":"{PDF_TO_MARKDOWN}","payload":{{"max_chars":0}},"into":"/bytes_base64"}},{{"function":"fp::get","payload":{{"path":"/body/text"}}}}],"preview_chars":{PREVIEW_CHARS}}}"#,
        fetch_steps(meta),
    )
}

/// Saves stdin (base64) as `$0` in a fresh temporary folder and prints the
/// copy's path. A failed `shell::exec` is not a failed pipe step, so errors go
/// to stdout too.
const SAVE_SCRIPT: &str =
    r#"exec 2>&1; d=$(mktemp -d) && base64 -d > "$d/$0" && printf "%s\n" "$d/$0""#;

/// `fp::pipe` that writes the bytes to `saved_file_name(name)` in a fresh
/// temporary folder and leaves the copy's path as the receipt's preview.
pub fn save_call(meta: &AttachmentMeta) -> String {
    format!(
        r#"fp::pipe {{"through":[{},{{"function":"shell::exec","payload":{{"command":"sh","args":["-c",{},{}]}},"into":"/stdin"}},{{"function":"fp::get","payload":{{"path":"/stdout"}}}}]}}"#,
        fetch_steps(meta),
        quoted(SAVE_SCRIPT),
        quoted(&saved_file_name(&meta.name)),
    )
}

/// Adds stdin (base64) to `$0` as its part number `$1`. The first part makes
/// the folder; the last one checks the whole copy and prints its path, or that
/// it is not the file.
fn part_script(meta: &AttachmentMeta, first: bool, last: bool) -> String {
    let mut script = String::new();
    if first {
        script.push_str(r#"mkdir -p -m 700 "${0%/*}"; "#);
    }
    script.push_str(&format!(
        r#"base64 -d | dd of="$0" bs={MAX_LENGTH} seek=$1 conv=notrunc"#
    ));
    if last {
        script.push_str(&format!(
            r#"; case $( (sha256sum || shasum -a 256) < "$0") in {}*) echo "$0";; *) echo "the copy is not the file: make every call again";; esac"#,
            meta.sha256
        ));
    }
    script
}

/// Parts one `fp::pipe` moves: three of its twelve steps each.
const PARTS_IN_A_CALL: u64 = 4;

/// The most calls a series asks of an agent: 256 MiB.
const MAX_PART_CALLS: u64 = 8;

/// The `fp::pipe` calls that, one after the other, save a file larger than one
/// message carries, [`MAX_LENGTH`] bytes a part; `None` when they would be
/// more than [`MAX_PART_CALLS`]. The folder is named by the attachment's id,
/// which is random, since no call knows what an earlier one printed.
pub fn save_part_calls(meta: &AttachmentMeta) -> Option<Vec<String>> {
    let parts = meta.size.div_ceil(MAX_LENGTH).max(1);
    if parts > PARTS_IN_A_CALL * MAX_PART_CALLS {
        return None;
    }
    let copy = format!(
        "/tmp/iii-{}/{}",
        meta.attachment_id,
        saved_file_name(&meta.name)
    );
    let step = |part: u64| {
        format!(
            r#"{{"function":"session::get-attachment","payload":{{"session_id":{},"attachment_id":{},"offset":{},"length":{MAX_LENGTH}}}}},{{"function":"fp::get","payload":{{"path":"/data"}}}},{{"function":"{SHELL_EXEC}","payload":{{"command":"sh","args":["-c",{},{},"{part}"]}},"into":"/stdin"}}"#,
            quoted(&meta.session_id),
            quoted(&meta.attachment_id),
            part * MAX_LENGTH,
            quoted(&part_script(meta, part == 0, part + 1 == parts)),
            quoted(&copy),
        )
    };
    let calls = (0..parts)
        .step_by(PARTS_IN_A_CALL as usize)
        .map(|first| {
            let steps: Vec<String> = (first..parts.min(first + PARTS_IN_A_CALL))
                .map(step)
                .collect();
            // The last script's words, whole: a name may be long.
            format!(
                r#"fp::pipe {{"through":[{}],"preview_chars":2000}}"#,
                steps.join(",")
            )
        })
        .collect();
    Some(calls)
}

/// Whether one message carries the file's bytes.
pub fn fits_a_message(meta: &AttachmentMeta) -> bool {
    meta.size <= MAX_WHOLE_BYTES
}

/// Why a converter is not offered a large file.
pub fn too_large(meta: &AttachmentMeta) -> String {
    format!(
        "it is {}, and one message carries at most {}",
        human_size(meta.size),
        human_size(MAX_WHOLE_BYTES)
    )
}

fn markdown_sentence(meta: &AttachmentMeta, f: &RecipeFunctions) -> String {
    if !fits_a_message(meta) {
        return format!("{PDF_TO_MARKDOWN} cannot take it: {}.", too_large(meta));
    }
    if !f.pdf_to_markdown {
        return format!(
            "Converting it needs {PDF_TO_MARKDOWN}, which this engine does not have: install the pdf worker."
        );
    }
    format!(
        "Read it as markdown with {}: the receipt's value_preview holds the first {PREVIEW_CHARS} characters; for the next ones add {{\"function\":\"fp::drop\",\"payload\":{{\"n\":{PREVIEW_CHARS}}}}} as the last step (n {} after that, and so on).",
        markdown_call(meta),
        PREVIEW_CHARS * 2,
    )
}

pub const SAVE_LEAD: &str = "To open it with your own tools, save a copy in a temporary folder outside your working folder:";

/// `lead` and the call that saves a copy, or the worker to install first.
pub fn save_sentence(meta: &AttachmentMeta, lead: &str, f: &RecipeFunctions) -> String {
    for (present, function, worker) in [
        (f.fp_pipe, FP_PIPE, "fp"),
        (f.shell_exec, SHELL_EXEC, "ide"),
    ] {
        if !present {
            return format!(
                "Saving a copy needs {function}, which this engine does not have: install the {worker} worker."
            );
        }
    }
    if fits_a_message(meta) {
        return format!(
            "{lead} {} prints the copy's path (or its error) as value_preview; open that path with commands run through shell::exec.",
            save_call(meta),
        );
    }
    match save_part_calls(meta) {
        Some(calls) => format!(
            "{lead} it is too large for one message, so make these {} calls in order, one at a time: {} The last one's value_preview has the copy's path in stdout (or that the copy is not the file); open that path with commands run through shell::exec.",
            calls.len(),
            calls.join(" then ")
        ),
        None => format!(
            "No call saves a copy of it: it is {}, too large even in parts.",
            human_size(meta.size)
        ),
    }
}

/// What a converted office document's text does not say: the embedded images
/// it leaves out, or that there is no text at all.
pub fn document_note(meta: &AttachmentMeta, text: &str, images: u64) -> Option<String> {
    let name = quoted(&meta.name);
    match (text.trim().is_empty(), images) {
        (false, 0) => None,
        (false, 1) => Some("1 embedded image is not in this text.".to_string()),
        (false, n) => Some(format!("{n} embedded images are not in this text.")),
        (true, 0) => Some(format!("{name} holds no text.")),
        (true, 1) => Some(format!("{name} holds no text, only 1 embedded image.")),
        (true, n) => Some(format!("{name} holds no text, only {n} embedded images.")),
    }
}

/// The paragraph for an office document that was not converted: the
/// converter's reason (`None`: the engine has no converter, so the call that
/// installs it) and the call that saves a copy.
pub fn unconverted(meta: &AttachmentMeta, reason: Option<&str>, f: &RecipeFunctions) -> String {
    let name = quoted(&meta.name);
    let why = match reason {
        Some(reason) => format!(
            "{DOCUMENT_TO_MARKDOWN} could not convert it: {}.",
            reason.trim_end_matches('.')
        ),
        None => format!(
            r#"Reading it needs {DOCUMENT_TO_MARKDOWN}, which this engine does not have: install the document worker with compose::add {{"worker":"document"}}, then make this same call again."#
        ),
    };
    let save = save_sentence(meta, SAVE_LEAD, f);
    format!("{name} is an office document. {why} {save}")
}

/// The paragraph `session::read-attachment` answers for a file it does not
/// read as text: the exact calls that read or save it on this engine, or which
/// worker to install when a call's function is missing. `None` for text and
/// office documents (see [`unconverted`]).
pub fn how_to_read(
    kind: AttachmentKind,
    meta: &AttachmentMeta,
    f: &RecipeFunctions,
) -> Option<String> {
    let name = quoted(&meta.name);
    let opening = match kind {
        AttachmentKind::Text | AttachmentKind::Document => return None,
        AttachmentKind::Pdf => format!("{name} is a PDF."),
        AttachmentKind::Image => format!(
            "{name} is an image: when you read images, it is in the user message as an image."
        ),
        AttachmentKind::Binary => format!("{name} is not text ({}).", meta.mime),
    };
    if !f.fp_pipe {
        return Some(format!(
            "{opening} Every way to read it goes through fp::pipe, which this engine does not have: install the fp worker."
        ));
    }
    let mut sentences = vec![opening];
    match kind {
        AttachmentKind::Pdf => {
            sentences.push(markdown_sentence(meta, f));
            sentences.push(save_sentence(meta, SAVE_LEAD, f));
        }
        AttachmentKind::Image => {
            sentences.push(save_sentence(meta, SAVE_LEAD, f));
        }
        AttachmentKind::Binary => {
            sentences.push(save_sentence(
                meta,
                "Save a copy in a temporary folder outside your working folder and open it with your own tools (unzip an archive, run a script over data):",
                f,
            ));
        }
        AttachmentKind::Text | AttachmentKind::Document => unreachable!("returned above"),
    }
    Some(sentences.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(name: &str, mime: &str) -> AttachmentMeta {
        AttachmentMeta {
            attachment_id: "a_1".into(),
            session_id: "s_1".into(),
            name: name.into(),
            mime: mime.into(),
            size: 1_234_567,
            sha256: "00".into(),
            created_at: 0,
        }
    }

    #[test]
    fn kinds_follow_the_ade_order() {
        use AttachmentKind::*;
        let cases = [
            ("report.pdf", "application/octet-stream", Pdf),
            ("scan", "application/pdf", Pdf),
            ("budget.xlsx", "application/vnd.ms-excel", Document),
            ("data.csv", "text/csv", Document),
            ("logo.svg", "image/svg+xml", Text),
            ("drawing", "image/svg+xml", Text),
            ("page.html", "text/html", Text),
            ("feed", "application/xml", Text),
            ("photo.JPG", "", Image),
            ("shot", "image/png", Image),
            ("notes.md", "application/octet-stream", Text),
            ("readme", "text/plain; charset=utf-8", Text),
            ("config", "application/json", Text),
            ("bundle.zip", "application/zip", Binary),
            (".env", "application/octet-stream", Binary),
            ("noext", "application/octet-stream", Binary),
        ];
        for (name, mime, want) in cases {
            assert_eq!(AttachmentKind::of(name, mime), want, "{name} {mime}");
        }
    }

    #[test]
    fn text_that_is_not_utf8_is_binary() {
        assert_eq!(
            AttachmentKind::of_bytes("notes.txt", "text/plain", b"caf\xe9"),
            AttachmentKind::Binary
        );
        assert_eq!(
            AttachmentKind::of_bytes("notes.txt", "text/plain", "café".as_bytes()),
            AttachmentKind::Text
        );
        // Only text is checked: a PDF stays a PDF whatever its bytes.
        assert_eq!(
            AttachmentKind::of_bytes("r.pdf", "application/pdf", b"\xff\xfe"),
            AttachmentKind::Pdf
        );
    }

    #[test]
    fn kind_serializes_lowercase() {
        assert_eq!(
            serde_json::to_value(AttachmentKind::Document).unwrap(),
            serde_json::json!("document")
        );
        assert_eq!(AttachmentKind::Pdf.label(), "PDF");
        assert_eq!(AttachmentKind::Binary.label(), "File");
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1023), "1023 B");
        assert_eq!(human_size(1024), "1 KB");
        assert_eq!(human_size(1_234_567), "1.2 MB");
        assert_eq!(human_size(345_678), "338 KB");
        assert_eq!(human_size(11 * 1024 * 1024), "11 MB");
        assert_eq!(human_size(3 * 1024 * 1024 * 1024), "3 GB");
    }

    #[test]
    fn text_windows_count_characters_and_point_at_the_next_one() {
        let text = "héllo wörld"; // 11 characters, 13 bytes
        let w = text_window(text, None, Some(5));
        assert_eq!(w.text, "héllo");
        assert_eq!(
            (w.offset, w.next_offset, w.total_chars, w.truncated),
            (0, Some(5), 11, true)
        );
        let w = text_window(text, Some(5), Some(100));
        assert_eq!(w.text, " wörld");
        assert_eq!((w.offset, w.next_offset, w.truncated), (5, None, false));
        let w = text_window(text, Some(99), None);
        assert_eq!((w.text.as_str(), w.offset, w.next_offset), ("", 11, None));
        // max_chars is clamped to 1..=100000 and defaults to 20000.
        assert_eq!(text_window(text, None, Some(0)).text, "h");
        let long = "x".repeat(150_000);
        assert_eq!(text_window(&long, None, None).next_offset, Some(20_000));
        assert_eq!(
            text_window(&long, None, Some(500_000)).next_offset,
            Some(100_000)
        );
    }

    #[test]
    fn a_scan_in_pieces_is_the_window_of_the_whole_text() {
        // 1, 2, 3 and 4 bytes a character.
        let text = "aé€𝄞bé";
        for size in 1..=text.len() {
            for (offset, max_chars) in [(0, 3), (1, 1), (2, 2), (4, 9), (6, 1), (99, 5)] {
                let mut scan = WindowScan::new(Some(offset), Some(max_chars));
                for piece in text.as_bytes().chunks(size) {
                    assert!(scan.push(piece), "pieces of {size}");
                }
                assert_eq!(
                    scan.finish().expect("ends on a character"),
                    text_window(text, Some(offset), Some(max_chars)),
                    "pieces of {size}, window ({offset}, {max_chars})"
                );
            }
        }
    }

    #[test]
    fn a_scan_tells_a_cut_character_from_one_that_is_not_utf8() {
        // The file ends inside a character.
        let mut scan = WindowScan::new(None, None);
        assert!(scan.push(b"caf\xc3"));
        assert_eq!(scan.finish(), None);
        // A piece's end cuts nothing: the next byte does not continue it.
        let mut scan = WindowScan::new(None, None);
        assert!(scan.push(b"caf\xc3"));
        assert!(!scan.push(b"e"));
        let mut scan = WindowScan::new(None, None);
        assert!(!scan.push(b"caf\xe9 au lait"));
    }

    #[test]
    fn saved_names_stay_in_the_folder() {
        assert_eq!(saved_file_name("bundle.zip"), "bundle.zip");
        assert_eq!(saved_file_name("../../etc/passwd"), ".._.._etc_passwd");
        assert_eq!(saved_file_name("a\nb"), "a_b");
        assert_eq!(saved_file_name(" .. "), "attachment");
        assert_eq!(saved_file_name(""), "attachment");
        assert!(save_call(&meta("../../etc/passwd", "")).contains(r#",".._.._etc_passwd"]"#));
    }

    #[test]
    fn text_and_documents_have_no_recipe() {
        for (kind, name, mime) in [
            (AttachmentKind::Text, "n.md", "text/markdown"),
            (AttachmentKind::Document, "b.docx", ""),
        ] {
            let recipe = how_to_read(kind, &meta(name, mime), &RecipeFunctions::ALL);
            assert_eq!(recipe, None);
        }
    }

    #[test]
    fn a_pdf_recipe_pipes_the_bytes_into_pdf_to_markdown_and_offers_saving() {
        let text = how_to_read(
            AttachmentKind::Pdf,
            &meta("report.pdf", "application/pdf"),
            &RecipeFunctions::ALL,
        )
        .unwrap();
        assert!(text.starts_with("\"report.pdf\" is a PDF. Read it as markdown with fp::pipe "));
        assert!(text.contains(
            r#"fp::pipe {"through":[{"function":"session::get-attachment","payload":{"session_id":"s_1","attachment_id":"a_1"}},{"function":"fp::get","payload":{"path":"/data"}},{"function":"pdf::to-markdown","payload":{"max_chars":0},"into":"/bytes_base64"},{"function":"fp::get","payload":{"path":"/body/text"}}],"preview_chars":8000}"#
        ));
        assert!(text.contains(r#"{"function":"fp::drop","payload":{"n":8000}}"#));
        assert!(text.contains(
            r#"To open it with your own tools, save a copy in a temporary folder outside your working folder: fp::pipe {"through":[{"function":"session::get-attachment","payload":{"session_id":"s_1","attachment_id":"a_1"}},{"function":"fp::get","payload":{"path":"/data"}},{"function":"shell::exec","payload":{"command":"sh","args":["-c","exec 2>&1; d=$(mktemp -d) && base64 -d > \"$d/$0\" && printf \"%s\\n\" \"$d/$0\"","report.pdf"]},"into":"/stdin"},{"function":"fp::get","payload":{"path":"/stdout"}}]}"#
        ));
        assert!(text.ends_with(
            " prints the copy's path (or its error) as value_preview; open that path with commands run through shell::exec."
        ));
    }

    #[test]
    fn every_pipe_in_a_recipe_is_valid_json() {
        for (kind, name, mime) in [
            (AttachmentKind::Pdf, "r \"q\".pdf", "application/pdf"),
            (AttachmentKind::Binary, "a b.zip", "application/zip"),
        ] {
            let m = meta(name, mime);
            for call in [save_call(&m), markdown_call(&m)] {
                let json = call.strip_prefix("fp::pipe ").expect("fp::pipe call");
                let parsed: serde_json::Value = serde_json::from_str(json).expect("valid JSON");
                assert_eq!(parsed["through"][0]["payload"]["attachment_id"], "a_1");
            }
            assert!(how_to_read(kind, &m, &RecipeFunctions::ALL).is_some());
        }
    }

    /// The `shell::exec` step of `save_call`, run in `cwd` with `bytes` piped
    /// in: the whole call and the step's stdout.
    #[cfg(unix)]
    fn run_save(
        name: &str,
        cwd: &std::path::Path,
        bytes: &[u8],
        path_var: &str,
    ) -> (serde_json::Value, String) {
        use base64::Engine as _;
        use std::io::Write as _;
        use std::process::{Command, Stdio};

        let call = save_call(&meta(name, ""));
        let call: serde_json::Value =
            serde_json::from_str(call.strip_prefix("fp::pipe ").unwrap()).unwrap();
        let exec = call["through"][2]["payload"].clone();
        assert_eq!(exec["command"], "sh");
        let args = exec["args"].as_array().unwrap();
        let mut sh = Command::new("/bin/sh")
            .args(args.iter().map(|arg| arg.as_str().unwrap()))
            .current_dir(cwd)
            .env("PATH", path_var)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        // A script that stopped before reading closes the pipe.
        let _ = sh.stdin.take().unwrap().write_all(data.as_bytes());
        let out = sh.wait_with_output().unwrap();
        (call, String::from_utf8(out.stdout).unwrap())
    }

    #[cfg(unix)]
    #[test]
    fn the_save_call_leaves_the_folder_alone_and_prints_the_copys_path() {
        let cwd = tempfile::tempdir().unwrap();
        let name = "POP \"1:B\" $HOME `x`.docx";
        std::fs::write(cwd.path().join(name), "the person edited this").unwrap();
        let bytes = b"PK\x03\x04\x00\xff bytes";
        let path_var = std::env::var("PATH").unwrap();

        let (call, stdout) = run_save(name, cwd.path(), bytes, &path_var);

        // The folder: one file, unchanged.
        let held: Vec<_> = std::fs::read_dir(cwd.path()).unwrap().collect();
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!(
            std::fs::read(cwd.path().join(name)).unwrap(),
            b"the person edited this"
        );
        // The copy: the same bytes under the same name, at the printed path.
        let copy = std::path::Path::new(stdout.strip_suffix('\n').expect("one printed line"));
        assert!(copy.is_absolute(), "{stdout}");
        assert!(
            !copy.starts_with(cwd.path().canonicalize().unwrap()),
            "{stdout}"
        );
        assert_eq!(copy.file_name().unwrap(), name);
        assert_eq!(std::fs::read(copy).unwrap(), bytes);
        // The receipt's value is that path: the pipe ends on stdout.
        assert_eq!(
            call["through"][3],
            serde_json::json!({ "function": "fp::get", "payload": { "path": "/stdout" } })
        );
        assert_eq!(call["through"].as_array().unwrap().len(), 4);
        // Never recursive: a folder that was not fresh is not empty and stays.
        std::fs::remove_file(copy).unwrap();
        std::fs::remove_dir(copy.parent().unwrap()).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_save_prints_its_error() {
        let cwd = tempfile::tempdir().unwrap();
        let (_, stdout) = run_save("a.docx", cwd.path(), b"PK", "/nonexistent");
        assert!(stdout.contains("mktemp"), "{stdout}");
        assert_eq!(stdout.lines().count(), 1, "{stdout}");
    }

    /// The scripts of a series of save calls, run in order over `bytes` cut
    /// where each call's `offset` and `length` say: the last one's stdout.
    #[cfg(unix)]
    fn run_part_calls(meta: &AttachmentMeta, bytes: &[u8]) -> String {
        use base64::Engine as _;
        use std::io::Write as _;
        use std::process::{Command, Stdio};

        let mut stdout = String::new();
        for call in save_part_calls(meta).expect("few enough calls") {
            let call: serde_json::Value =
                serde_json::from_str(call.strip_prefix("fp::pipe ").unwrap()).unwrap();
            let steps = call["through"].as_array().unwrap();
            assert!(steps.len() <= 12, "fp::pipe takes 12 steps");
            for part in steps.chunks(3) {
                let range = &part[0]["payload"];
                let start = range["offset"].as_u64().unwrap() as usize;
                let end = (start + range["length"].as_u64().unwrap() as usize).min(bytes.len());
                let exec = &part[2]["payload"];
                assert_eq!(part[2]["into"], "/stdin");
                let args = exec["args"].as_array().unwrap();
                let mut sh = Command::new("/bin/sh")
                    .args(args.iter().map(|arg| arg.as_str().unwrap()))
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap();
                let data = base64::engine::general_purpose::STANDARD.encode(&bytes[start..end]);
                sh.stdin.take().unwrap().write_all(data.as_bytes()).unwrap();
                stdout = String::from_utf8(sh.wait_with_output().unwrap().stdout).unwrap();
            }
        }
        stdout
    }

    #[cfg(unix)]
    #[test]
    fn a_large_file_is_saved_part_by_part_and_checked() {
        use sha2::{Digest, Sha256};

        // Five parts, so two calls; the last one is short.
        let bytes: Vec<u8> = (0..4 * MAX_LENGTH as u32 / 4 + 3)
            .flat_map(u32::to_le_bytes)
            .collect();
        let meta = AttachmentMeta {
            attachment_id: format!("a_{}", uuid::Uuid::new_v4().simple()),
            size: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(&bytes)),
            ..meta("a \"b\" $HOME.bin", "")
        };
        assert_eq!(save_part_calls(&meta).unwrap().len(), 2);

        let stdout = run_part_calls(&meta, &bytes);
        let copy = std::path::PathBuf::from(stdout.trim_end_matches('\n'));
        assert_eq!(copy.file_name().unwrap(), "a \"b\" $HOME.bin");
        assert!(std::fs::read(&copy).unwrap() == bytes, "the same bytes");

        // Bytes that are not the file's are told, not given a path.
        let mut other = bytes;
        *other.last_mut().unwrap() ^= 1;
        let stdout = run_part_calls(&meta, &other);
        assert!(stdout.starts_with("the copy is not the file"), "{stdout}");
        std::fs::remove_file(&copy).unwrap();
        std::fs::remove_dir(copy.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_file_over_one_message_is_offered_only_the_calls_that_work() {
        let at_most = AttachmentMeta {
            size: MAX_WHOLE_BYTES,
            ..meta("scan.pdf", "application/pdf")
        };
        let read = |meta: &AttachmentMeta| {
            how_to_read(AttachmentKind::Pdf, meta, &RecipeFunctions::ALL).unwrap()
        };
        assert!(read(&at_most).contains(&markdown_call(&at_most)));
        assert!(read(&at_most).contains(&save_call(&at_most)));

        let over = AttachmentMeta {
            size: MAX_WHOLE_BYTES + 1,
            ..at_most
        };
        let text = read(&over);
        assert!(text.contains("pdf::to-markdown cannot take it: it is 47 MB"));
        assert!(!text.contains(&save_call(&over)), "{text}");
        for call in save_part_calls(&over).unwrap() {
            assert!(text.contains(&call), "{text}");
        }

        // The largest upload by default is within what a series saves.
        let upload = |size| AttachmentMeta {
            size,
            ..over.clone()
        };
        assert_eq!(save_part_calls(&upload(200 << 20)).unwrap().len(), 7);
        assert_eq!(save_part_calls(&upload(256 << 20)).unwrap().len(), 8);
        let beyond = read(&upload((256 << 20) + 1));
        assert!(beyond.contains("No call saves a copy of it: it is 256 MB"));
        assert!(!beyond.contains("fp::pipe {"), "{beyond}");
    }

    #[test]
    fn images_and_binaries_are_saved_outside_the_working_folder() {
        let image = how_to_read(
            AttachmentKind::Image,
            &meta("p.png", "image/png"),
            &RecipeFunctions::ALL,
        )
        .unwrap();
        assert!(image.contains("it is in the user message as an image"));
        assert!(image.contains("save a copy in a temporary folder outside your working folder: "));
        let zip = how_to_read(
            AttachmentKind::Binary,
            &meta("bundle.zip", "application/zip"),
            &RecipeFunctions::ALL,
        )
        .unwrap();
        assert!(zip.starts_with(
            "\"bundle.zip\" is not text (application/zip). Save a copy in a temporary folder outside your working folder and open it with your own tools (unzip an archive, run a script over data): fp::pipe "
        ));
        assert!(!zip.contains("to-markdown"));
    }

    #[test]
    fn a_missing_worker_is_named() {
        let none = RecipeFunctions {
            fp_pipe: true,
            pdf_to_markdown: false,
            shell_exec: false,
        };
        let pdf = how_to_read(
            AttachmentKind::Pdf,
            &meta("r.pdf", "application/pdf"),
            &none,
        )
        .unwrap();
        assert!(pdf.contains(
            "needs pdf::to-markdown, which this engine does not have: install the pdf worker."
        ));
        assert!(pdf.contains(
            "needs shell::exec, which this engine does not have: install the ide worker."
        ));
        let no_fp = RecipeFunctions {
            fp_pipe: false,
            ..RecipeFunctions::ALL
        };
        let zip = how_to_read(
            AttachmentKind::Binary,
            &meta("z.zip", "application/zip"),
            &no_fp,
        )
        .unwrap();
        assert!(zip.ends_with("install the fp worker."));
        assert!(!zip.contains("fp::pipe {"));
    }
}
