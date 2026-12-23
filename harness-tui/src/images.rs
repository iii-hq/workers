//! Pasted images. The message field holds only text: an attached image is
//! named in it by an `[Image #N]` placeholder, which resolves to the stored
//! picture when the message is sent. Everything that carries a message (the
//! outbox, held messages, retry keys, history) keeps carrying text.
//!
//! The limits mirror the web console's (`ade/web/src/lib/attachments/images.ts`).

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Cursor;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use anyhow::{Context, ensure};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader};
use serde_json::{Value, json};

/// What every placeholder starts with; the image number and `]` follow.
const PLACEHOLDER_PREFIX: &str = "[Image #";

/// The longest placeholder, `[Image #4294967295]`, in characters: how far an
/// edit looks for one around the cursor.
pub const PLACEHOLDER_MAX_CHARS: usize = 19;

/// Images sent with one message: each one costs real tokens on arrival.
pub const MAX_IMAGES_PER_MESSAGE: usize = 8;

/// Longest edge kept when an image is downscaled: past it the models resize
/// server-side anyway, so the extra pixels only cost upload time and tokens.
const MAX_EDGE: u32 = 1568;

/// Bytes above which an image is downscaled: providers cap the encoded
/// payload near five megabytes, and base64 inflates by a third.
const MAX_IMAGE_BYTES: usize = 3 * 1024 * 1024 + 512 * 1024;

/// Source bytes refused outright: decoding more would stall the paste for a
/// picture no model takes at that size.
pub const MAX_SOURCE_BYTES: u64 = 32 * 1024 * 1024;

const JPEG_QUALITY: u8 = 85;

/// The extensions a pasted path must have to be attached as an image.
const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "gif"];

/// The image types asked of a clipboard, in order of preference.
const IMAGE_MIMES: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];

const NOT_AN_IMAGE: &str = "not a PNG, JPEG, WebP or GIF image";

/// Check the encoded length and pixel count before allocating the raster.
pub(crate) fn decode_preview(data: &str) -> anyhow::Result<DynamicImage> {
    ensure!(
        data.len() as u64 <= MAX_SOURCE_BYTES.div_ceil(3) * 4,
        "Image exceeds 32 MiB"
    );
    let bytes = STANDARD.decode(data).context("Invalid base64 image")?;
    ensure!(
        bytes.len() as u64 <= MAX_SOURCE_BYTES,
        "Image exceeds 32 MiB"
    );
    let format = image::guess_format(&bytes).context(NOT_AN_IMAGE)?;
    ensure!(mime_of(format).is_some(), "{NOT_AN_IMAGE}");
    let reader = || ImageReader::with_format(Cursor::new(&bytes), format);
    let (w, h) = reader().into_dimensions().context("Invalid image header")?;
    ensure!(
        w > 0 && h > 0 && u64::from(w) * u64::from(h) <= 32_000_000,
        "Preview requires an image of up to 32 megapixels"
    );
    let mut reader = reader();
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().context("Could not decode image")?;
    Ok(if w.max(h) > MAX_EDGE {
        image.thumbnail(MAX_EDGE, MAX_EDGE)
    } else {
        image
    })
}

/// An attached image as it goes out: re-encoded when the original was over a
/// limit.
#[derive(Debug, Clone, PartialEq)]
pub struct PastedImage {
    /// A type of its own when the image came back from a sent message.
    pub mime: String,
    /// The bytes in base64, without a data-URL prefix: the harness's image
    /// block carries them so.
    pub data: String,
    pub width: u32,
    pub height: u32,
    /// Size of the bytes sent, before base64.
    pub bytes: usize,
    pub resized: bool,
}

// ------------------------------------------------------------ placeholders

pub fn placeholder(n: u32) -> String {
    format!("{PLACEHOLDER_PREFIX}{n}]")
}

/// The image number `token` names when it is exactly one placeholder.
pub fn parse_placeholder(token: &str) -> Option<u32> {
    let digits = token.strip_prefix(PLACEHOLDER_PREFIX)?.strip_suffix(']')?;
    // `parse` alone would take a leading `+`.
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Each placeholder in `text`: its byte range and the image number it names.
fn placeholder_spans(text: &str) -> Vec<(Range<usize>, u32)> {
    let mut spans = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(PLACEHOLDER_PREFIX) {
        let start = from + at;
        let digits_at = start + PLACEHOLDER_PREFIX.len();
        let end = digits_at
            + text[digits_at..]
                .bytes()
                .take_while(u8::is_ascii_digit)
                .count();
        from = digits_at;
        if end > digits_at
            && text[end..].starts_with(']')
            && let Ok(n) = text[digits_at..end].parse()
        {
            spans.push((start..end + 1, n));
            from = end + 1;
        }
    }
    spans
}

/// The image numbers the placeholders in `text` name, in order, repeats
/// included.
pub fn placeholder_numbers(text: &str) -> Vec<u32> {
    placeholder_spans(text)
        .into_iter()
        .map(|(_, n)| n)
        .collect()
}

/// Pasted images by placeholder number, kept for the process's life: the
/// field and every message it becomes carry only `[Image #N]`.
#[derive(Debug)]
pub struct ImageStore {
    images: HashMap<u32, Arc<PastedImage>>,
    /// Numbers by a hash of their image's type and bytes, to find an image
    /// the store already holds.
    by_content: HashMap<u64, Vec<u32>>,
    next: u32,
}

impl Default for ImageStore {
    fn default() -> Self {
        Self {
            images: HashMap::new(),
            by_content: HashMap::new(),
            next: 1,
        }
    }
}

/// The lookup key of an image's content; equal keys are confirmed by
/// comparing the content itself.
fn content_key(mime: &str, data: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    mime.hash(&mut hasher);
    data.hash(&mut hasher);
    hasher.finish()
}

impl ImageStore {
    /// Keep `image` under the next number, which is returned: a number is
    /// never reused, so a placeholder always names the image it was given.
    pub fn add(&mut self, image: PastedImage) -> u32 {
        let key = content_key(&image.mime, &image.data);
        self.insert(key, image)
    }

    /// Keep an image taken back from a sent message or a saved draft: when
    /// the store already holds the same picture (type and bytes), its number
    /// is returned instead, so reopening an edit does not copy its images
    /// again. Every number handed out stays valid either way.
    pub fn intern(&mut self, image: PastedImage) -> u32 {
        let key = content_key(&image.mime, &image.data);
        let known = self.by_content.get(&key).and_then(|numbers| {
            numbers.iter().copied().find(|n| {
                self.images
                    .get(n)
                    .is_some_and(|held| held.mime == image.mime && held.data == image.data)
            })
        });
        known.unwrap_or_else(|| self.insert(key, image))
    }

    fn insert(&mut self, key: u64, image: PastedImage) -> u32 {
        let n = self.next;
        self.next = self.next.saturating_add(1);
        self.by_content.entry(key).or_default().push(n);
        self.images.insert(n, Arc::new(image));
        n
    }

    /// Take the next number without an image: a placeholder given it stays
    /// text, and no later paste can claim it.
    pub fn reserve(&mut self) -> u32 {
        let n = self.next;
        self.next = self.next.saturating_add(1);
        n
    }

    pub fn get(&self, n: u32) -> Option<&PastedImage> {
        self.images.get(&n).map(Arc::as_ref)
    }

    pub fn share(&self, n: u32) -> Option<Arc<PastedImage>> {
        self.images.get(&n).cloned()
    }
}

// ------------------------------------------------------- sent messages

/// An image block of a sent message taken back as a pasted image: the bytes
/// as they went, their size read from the header when it can be.
pub fn import(mime: &str, data: &str) -> PastedImage {
    let bytes = STANDARD.decode(data).ok();
    let (width, height) = bytes
        .as_deref()
        .and_then(|bytes| {
            ImageReader::new(Cursor::new(bytes))
                .with_guessed_format()
                .ok()?
                .into_dimensions()
                .ok()
        })
        .unwrap_or((0, 0));
    PastedImage {
        mime: mime.to_string(),
        data: data.to_string(),
        width,
        height,
        bytes: bytes.map_or(0, |bytes| bytes.len()),
        resized: false,
    }
}

/// `text` with its placeholders renumbered to `numbers`, the store numbers
/// a sent message's image blocks were taken back under: the k-th distinct
/// `[Image #N]` names the k-th block, the order `user_message` writes them
/// in; an `[Image #N (not attached)]` reference is no placeholder and stays
/// text. Blocks no placeholder names (a message another client sent) get one
/// appended, so the edit keeps them. A placeholder left without a block gets
/// a `fresh` number that names no image, so it stays text instead of
/// sending a local picture that happens to share its old number.
pub fn renumber(text: &str, numbers: &[u32], mut fresh: impl FnMut() -> u32) -> String {
    let mut mapped: Vec<(u32, u32)> = Vec::new();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (span, old) in placeholder_spans(text) {
        let new = match mapped.iter().find(|(from, _)| *from == old) {
            Some(&(_, new)) => new,
            None => {
                let new = numbers
                    .get(mapped.len())
                    .copied()
                    .unwrap_or_else(&mut fresh);
                mapped.push((old, new));
                new
            }
        };
        out.push_str(&text[copied..span.start]);
        out.push_str(&placeholder(new));
        copied = span.end;
    }
    out.push_str(&text[copied..]);
    let unnamed = numbers.get(mapped.len()..).unwrap_or_default();
    if !unnamed.is_empty() {
        if !out.is_empty() && !out.ends_with(char::is_whitespace) {
            out.push(' ');
        }
        let appended: Vec<String> = unnamed.iter().map(|&n| placeholder(n)).collect();
        out.push_str(&appended.join(" "));
    }
    out
}

/// The text an edit of a sent message starts from: its image `blocks`
/// (mime, base64 data) taken back into `store` (under the number a block
/// already has there, else a fresh one) and its placeholders renumbered to
/// name them, so saving the edit sends those images, never a local picture
/// that happens to share an old number. Any
/// other placeholder, in a message with or without images, gets a number
/// the store keeps empty.
pub fn import_message(store: &mut ImageStore, text: &str, blocks: &[(&str, &str)]) -> String {
    let numbers: Vec<u32> = blocks
        .iter()
        .map(|(mime, data)| store.intern(import(mime, data)))
        .collect();
    renumber(text, &numbers, || store.reserve())
}

// ----------------------------------------------------------------- sending

/// What a message carries out: its text and the images its placeholders
/// attach.
#[derive(Debug)]
pub struct Outgoing {
    /// The text, with each placeholder that attaches nothing marked
    /// `[Image #N (not attached)]`: the `[Image #N]` placeholders of a sent
    /// message then name its image blocks one to one, in order, and an edit
    /// of it binds them back (`renumber`) without mistaking the others.
    pub text: String,
    /// The stored images the placeholders name, in order, each once.
    pub images: Vec<PastedImage>,
    /// Stored images named past [`MAX_IMAGES_PER_MESSAGE`].
    pub left_out: usize,
}

/// A placeholder as it goes out when it attaches nothing.
fn not_attached(n: u32) -> String {
    format!("{PLACEHOLDER_PREFIX}{n} (not attached)]")
}

/// The stored images `text` names, in placeholder order, each once and at
/// most [`MAX_IMAGES_PER_MESSAGE`], and the text that goes out with them. A
/// placeholder with no stored image (typed, or pasted from another process)
/// or past the cap attaches nothing and is marked so in the text.
pub fn attachable(text: &str, store: &ImageStore) -> Outgoing {
    let mut attached: Vec<u32> = Vec::new();
    let mut beyond: Vec<u32> = Vec::new();
    let mut images = Vec::new();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (span, n) in placeholder_spans(text) {
        if attached.contains(&n) {
            continue;
        }
        match store.get(n) {
            Some(image) if images.len() < MAX_IMAGES_PER_MESSAGE => {
                attached.push(n);
                images.push(image.clone());
                continue;
            }
            Some(_) if !beyond.contains(&n) => beyond.push(n),
            _ => {}
        }
        out.push_str(&text[copied..span.start]);
        out.push_str(&not_attached(n));
        copied = span.end;
    }
    out.push_str(&text[copied..]);
    Outgoing {
        text: out,
        images,
        left_out: beyond.len(),
    }
}

/// The `message` of `harness::send` and `harness::edit_queued`: the plain
/// string when nothing goes with the text, as before images; otherwise the
/// structured user message the web console sends (`HarnessUserMessage`): the
/// text first, placeholders kept so the model can tell the pictures apart,
/// then each image, then `extra` blocks. The text is `outgoing`'s, with the
/// placeholders that attach nothing marked.
pub fn user_message(outgoing: &Outgoing, extra: Vec<Value>, timestamp: u64) -> Value {
    let Outgoing { text, images, .. } = outgoing;
    if images.is_empty() && extra.is_empty() {
        return json!(text);
    }
    let mut content = vec![json!({ "type": "text", "text": text })];
    content.extend(
        images
            .iter()
            .map(|image| json!({ "type": "image", "mime": image.mime, "data": image.data })),
    );
    content.extend(extra);
    json!({ "role": "user", "content": content, "timestamp": timestamp })
}

// --------------------------------------------------------------- preparing

fn mime_of(format: ImageFormat) -> Option<&'static str> {
    match format {
        ImageFormat::Png => Some("image/png"),
        ImageFormat::Jpeg => Some("image/jpeg"),
        ImageFormat::WebP => Some("image/webp"),
        ImageFormat::Gif => Some("image/gif"),
        _ => None,
    }
}

fn format_label(mime: &str) -> &'static str {
    match mime {
        "image/png" => "PNG",
        "image/jpeg" => "JPEG",
        "image/webp" => "WebP",
        "image/gif" => "GIF",
        _ => "Image",
    }
}

/// A byte count, compact: 412 KB, 3.4 MB.
pub fn human_size(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if bytes < MIB {
        format!("{} KB", bytes.div_ceil(1024))
    } else {
        format!("{:.1} MB", bytes as f64 / MIB as f64)
    }
}

/// How a notice names an attached image:
/// `[Image #N] · PNG 1568×980 · 412 KB`, with ` · resized` when it was.
pub fn describe(n: u32, image: &PastedImage) -> String {
    let resized = if image.resized { " · resized" } else { "" };
    format!(
        "{} · {} {}×{} · {}{resized}",
        placeholder(n),
        format_label(&image.mime),
        image.width,
        image.height,
        human_size(image.bytes as u64),
    )
}

/// Whether an image is re-encoded before it goes out. Neither ceiling
/// implies the other: a photograph busts the byte limit at a sane size, and a
/// flat screenshot 8000 px wide compresses under it yet costs tokens for
/// detail no model uses.
pub fn needs_resize(bytes: usize, width: u32, height: u32) -> bool {
    bytes > MAX_IMAGE_BYTES || width.max(height) > MAX_EDGE
}

/// The size an image is downscaled to: the same aspect ratio, the longest
/// edge at `edge`. One already inside keeps its size: upscaling adds bytes
/// and no detail.
pub fn fit_within(width: u32, height: u32, edge: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest <= edge {
        return (width, height);
    }
    let scale = |side: u32| {
        let scaled =
            (u64::from(side) * u64::from(edge) + u64::from(longest) / 2) / u64::from(longest);
        u32::try_from(scaled).unwrap_or(edge).max(1)
    };
    (scale(width), scale(height))
}

/// Pasted bytes as the image that goes out. Refused over
/// [`MAX_SOURCE_BYTES`] or in a format no model reads; past a limit
/// (`needs_resize`) downscaled to the longest-edge ceiling and re-encoded as
/// PNG, or as JPEG when that PNG is still over the byte ceiling; otherwise
/// sent as is. CPU-bound: run it off the UI thread. The error is a notice.
pub fn prepare(source: &[u8]) -> Result<PastedImage, String> {
    check_source_size(source.len() as u64)?;
    let format = image::guess_format(source).map_err(|_| NOT_AN_IMAGE.to_string())?;
    let mime = mime_of(format).ok_or_else(|| NOT_AN_IMAGE.to_string())?;
    let (width, height) = ImageReader::with_format(Cursor::new(source), format)
        .into_dimensions()
        .map_err(|e| format!("the image could not be read: {e}"))?;
    if !needs_resize(source.len(), width, height) {
        return Ok(PastedImage {
            mime: mime.to_string(),
            data: STANDARD.encode(source),
            width,
            height,
            bytes: source.len(),
            resized: false,
        });
    }
    let decoded = image::load_from_memory_with_format(source, format)
        .map_err(|e| format!("the image could not be decoded: {e}"))?;
    shrink(decoded)
}

/// Refuse a source over [`MAX_SOURCE_BYTES`]; a file is checked before it
/// is read.
pub fn check_source_size(size: u64) -> Result<(), String> {
    if size > MAX_SOURCE_BYTES {
        return Err(format!(
            "{} is over the {} limit for a pasted image",
            human_size(size),
            human_size(MAX_SOURCE_BYTES)
        ));
    }
    Ok(())
}

/// Downscale to the longest-edge ceiling and re-encode.
fn shrink(image: DynamicImage) -> Result<PastedImage, String> {
    let (width, height) = fit_within(image.width(), image.height(), MAX_EDGE);
    let image = if (width, height) == (image.width(), image.height()) {
        image
    } else {
        image.resize_exact(width, height, FilterType::CatmullRom)
    };
    let encode_error = |e: image::ImageError| format!("the image could not be re-encoded: {e}");
    let mut png = Vec::new();
    image
        .write_to(Cursor::new(&mut png), ImageFormat::Png)
        .map_err(encode_error)?;
    let (mime, bytes) = if png.len() <= MAX_IMAGE_BYTES {
        ("image/png", png)
    } else {
        // A photograph re-encoded as PNG is often larger than the original.
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
            .encode_image(&image.to_rgb8())
            .map_err(encode_error)?;
        ("image/jpeg", jpeg)
    };
    Ok(PastedImage {
        mime: mime.to_string(),
        data: STANDARD.encode(&bytes),
        width,
        height,
        bytes: bytes.len(),
        resized: true,
    })
}

// ----------------------------------------------------------- pasted paths

/// Split a paste into the words a shell would see, as terminals quote a
/// dropped file: blanks separate; single quotes are literal; double quotes
/// keep blanks and take `\"` and `\\`; a backslash outside quotes escapes the
/// next character (`my\ shot.png`). None when a quote is left open: that is
/// prose, not paths.
pub fn split_words(text: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => {
                            let next = chars.next()?;
                            if !matches!(next, '"' | '\\' | '$' | '`') {
                                word.push('\\');
                            }
                            word.push(next);
                        }
                        c => word.push(c),
                    }
                }
            }
            '\\' => {
                in_word = true;
                if let Some(next) = chars.next() {
                    word.push(next);
                }
            }
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Some(words)
}

/// `%XX` escapes decoded, as in a `file://` URL. None on a broken escape or
/// bytes that are not UTF-8.
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        if byte == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(byte);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Where a pasted word points: a `file://` URL's path (what GNOME and KDE
/// terminals paste for a dropped file), `~/` under the home directory, a
/// relative path under the session's folder (`--cwd`). None for a URL of
/// another host or a broken one.
pub fn resolve_path(word: &str, cwd: &Path, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(rest) = word.strip_prefix("file://") {
        let path = rest.strip_prefix("localhost").unwrap_or(rest);
        if !path.starts_with('/') {
            return None;
        }
        return percent_decode(path).map(PathBuf::from);
    }
    if let Some(rest) = word.strip_prefix("~/") {
        return home.map(|home| home.join(rest));
    }
    let path = Path::new(word);
    Some(if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    })
}

fn has_image_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            IMAGE_EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

/// The image files a paste names when that is ALL it is: one path, or
/// several split as a shell would, each with an image extension and a file
/// for `is_file`. None for anything else, which is pasted as text. The whole
/// paste is tried as one path first, for a terminal that drops a path with
/// blanks unquoted.
pub fn pasted_image_paths(
    text: &str,
    cwd: &Path,
    home: Option<&Path>,
    is_file: impl Fn(&Path) -> bool,
) -> Option<Vec<PathBuf>> {
    // Extensions first: a paragraph of prose costs no file-system call.
    let usable = |path: &PathBuf| has_image_extension(path) && is_file(path);
    let whole = text.trim();
    if !whole.contains('\n')
        && let Some(path) = resolve_path(whole, cwd, home)
        && usable(&path)
    {
        return Some(vec![path]);
    }
    let paths = split_words(text)?
        .iter()
        .map(|word| resolve_path(word, cwd, home))
        .collect::<Option<Vec<_>>>()?;
    if paths.is_empty() || !paths.iter().all(|path| has_image_extension(path)) {
        return None;
    }
    paths.iter().all(usable).then_some(paths)
}

// --------------------------------------------------------------- clipboard

/// What reading the clipboard of the machine the TUI runs on found. Over SSH
/// that is the remote host's, unless a bridge such as cc-clip provides
/// `xclip` there.
#[derive(Debug, PartialEq, Eq)]
pub enum Clipboard {
    Image(Vec<u8>),
    /// A tool answered, with no image on offer.
    NoImage,
    /// Every installed tool failed: the first reason.
    Failed(String),
    /// None of the tools is installed.
    NoTool,
}

/// The image type to read from a clipboard offering `types` (an
/// `xclip -t TARGETS` or `wl-paste --list-types` answer, one per line): the
/// first of PNG, JPEG, WebP and GIF on offer.
pub fn pick_mime(types: &str) -> Option<&'static str> {
    IMAGE_MIMES.into_iter().find(|mime| {
        types
            .lines()
            .any(|line| line.trim().eq_ignore_ascii_case(mime))
    })
}

/// The outcome when no tool found an image: no image as soon as one tool
/// answered, else the first failure, else no tool at all.
fn verdict(probes: Vec<Clipboard>) -> Clipboard {
    if probes.contains(&Clipboard::NoImage) {
        return Clipboard::NoImage;
    }
    probes
        .into_iter()
        .find(|probe| matches!(probe, Clipboard::Failed(_)))
        .unwrap_or(Clipboard::NoTool)
}

/// Read an image off the clipboard: the first tool that is installed and
/// yields one wins. The caller bounds the whole read with a timeout; the
/// tools die with it.
pub async fn read_clipboard() -> Clipboard {
    let tools: &[Tool] = if cfg!(target_os = "macos") {
        &[Tool::Xclip, Tool::WlPaste, Tool::Pngpaste]
    } else {
        &[Tool::Xclip, Tool::WlPaste]
    };
    let mut probes = Vec::new();
    for tool in tools {
        let probe = tool.read().await;
        if matches!(probe, Clipboard::Image(_)) {
            return probe;
        }
        probes.push(probe);
    }
    verdict(probes)
}

#[derive(Debug, Clone, Copy)]
enum Tool {
    Xclip,
    WlPaste,
    Pngpaste,
}

impl Tool {
    async fn read(self) -> Clipboard {
        match self {
            Tool::Xclip => {
                listed(
                    "xclip",
                    &["-selection", "clipboard", "-t", "TARGETS", "-o"],
                    |mime| vec!["-selection", "clipboard", "-t", mime, "-o"],
                )
                .await
            }
            Tool::WlPaste => {
                listed("wl-paste", &["--list-types"], |mime| {
                    vec!["--no-newline", "--type", mime]
                })
                .await
            }
            // pngpaste fails when the clipboard holds no image.
            Tool::Pngpaste => match run("pngpaste", &["-"]).await {
                Ok(bytes) if !bytes.is_empty() => Clipboard::Image(bytes),
                Err(Clipboard::NoTool) => Clipboard::NoTool,
                _ => Clipboard::NoImage,
            },
        }
    }
}

/// A tool that lists the types on offer, then reads the one chosen.
async fn listed(
    program: &str,
    list: &[&str],
    read: impl Fn(&'static str) -> Vec<&'static str>,
) -> Clipboard {
    let types = match run(program, list).await {
        Ok(types) => types,
        Err(probe) => return probe,
    };
    let Some(mime) = pick_mime(&String::from_utf8_lossy(&types)) else {
        return Clipboard::NoImage;
    };
    match run(program, &read(mime)).await {
        Ok(bytes) if !bytes.is_empty() => Clipboard::Image(bytes),
        Ok(_) => Clipboard::NoImage,
        Err(probe) => probe,
    }
}

/// A clipboard tool's stdout. `NoTool` when it is not installed, `Failed`
/// with the first line of its stderr when it exits with an error. Killed
/// when the read is abandoned.
async fn run(program: &str, args: &[&str]) -> Result<Vec<u8>, Clipboard> {
    let output = tokio::process::Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Clipboard::NoTool
            } else {
                Clipboard::Failed(format!("{program}: {e}"))
            }
        })?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let reason = stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map_or_else(|| output.status.to_string(), str::to_string);
    Err(Clipboard::Failed(format!("{program}: {reason}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_checks_encoded_data_and_preserves_alpha() {
        let rgba = image::RgbaImage::from_pixel(3, 2, image::Rgba([1, 20, 203, 81]));
        let mut png = Vec::new();
        DynamicImage::from(rgba)
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let image = decode_preview(&STANDARD.encode(png)).unwrap();
        assert_eq!(image.to_rgba8().get_pixel(2, 1).0, [1, 20, 203, 81]);
        assert!(decode_preview("bad base64!").is_err());
        assert!(decode_preview(&STANDARD.encode(b"truncated")).is_err());
    }

    fn stored(n: usize) -> PastedImage {
        PastedImage {
            mime: "image/png".to_string(),
            data: format!("data{n}"),
            width: 1,
            height: 1,
            bytes: 1,
            resized: false,
        }
    }

    fn store(numbers: &[u32]) -> ImageStore {
        let mut store = ImageStore::default();
        for &n in numbers {
            let image = stored(n as usize);
            let key = content_key(&image.mime, &image.data);
            store.by_content.entry(key).or_default().push(n);
            store.images.insert(n, Arc::new(image));
        }
        store.next = numbers.iter().max().map_or(1, |n| n + 1);
        store
    }

    #[test]
    fn reopening_a_queued_edit_does_not_copy_its_images_again() {
        let mut store = store(&[1]);
        let blocks = [("image/png", "QUEUED")];
        let first = import_message(&mut store, "see [Image #1]", &blocks);
        let next = store.next;
        let again = import_message(&mut store, "see [Image #1]", &blocks);
        assert_eq!(
            (first.as_str(), again.as_str(), store.next),
            ("see [Image #2]", "see [Image #2]", next)
        );
    }

    #[test]
    fn an_image_the_store_holds_keeps_its_number() {
        // #1 was pasted here and went out; the queued copy comes back.
        let mut store = store(&[1]);
        assert_eq!((store.intern(stored(1)), store.next), (1, 2));
    }

    #[test]
    fn the_same_bytes_under_another_type_are_another_image() {
        let mut store = store(&[1]);
        let mut jpeg = stored(1);
        jpeg.mime = "image/jpeg".to_string();
        assert_eq!(store.intern(jpeg), 2);
    }

    fn message(text: &str, store: &ImageStore) -> (Value, usize) {
        let outgoing = attachable(text, store);
        (user_message(&outgoing, Vec::new(), 7), outgoing.left_out)
    }

    fn image_data(message: &Value) -> Vec<String> {
        message["content"]
            .as_array()
            .map(|content| {
                content
                    .iter()
                    .filter(|block| block["type"] == "image")
                    .map(|block| block["data"].as_str().unwrap_or_default().to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn encoded(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Vec::new();
        image.write_to(Cursor::new(&mut bytes), format).unwrap();
        bytes
    }

    #[test]
    fn parse_placeholder_reads_the_image_number() {
        assert_eq!(parse_placeholder("[Image #12]"), Some(12));
    }

    #[test]
    fn parse_placeholder_refuses_anything_else() {
        let refused: Vec<Option<u32>> = ["[Image #]", "[Image #+1]", "[Image #1] ", "[image #1]"]
            .iter()
            .map(|token| parse_placeholder(token))
            .collect();
        assert_eq!(refused, vec![None; 4]);
    }

    #[test]
    fn the_longest_placeholder_fits_the_search_window() {
        assert_eq!(placeholder(u32::MAX).chars().count(), PLACEHOLDER_MAX_CHARS);
    }

    #[test]
    fn placeholder_numbers_are_read_in_order() {
        assert_eq!(
            placeholder_numbers("[Image #2] then [Image #x] [Image #10] and [Image #2]"),
            vec![2, 10, 2]
        );
    }

    #[test]
    fn pick_mime_prefers_png_and_ignores_text_types() {
        assert_eq!(
            pick_mime("TARGETS\nUTF8_STRING\nimage/jpeg\nimage/png\n"),
            Some("image/png")
        );
    }

    #[test]
    fn pick_mime_finds_no_image_among_text_types() {
        assert_eq!(pick_mime("text/plain\ntext/html\nimage/svg+xml"), None);
    }

    #[test]
    fn pick_mime_reads_a_wl_paste_list() {
        assert_eq!(pick_mime("image/webp\r\nimage/gif\r\n"), Some("image/webp"));
    }

    #[test]
    fn verdict_prefers_no_image_over_a_failure() {
        let probes = vec![
            Clipboard::Failed("xclip: Can't open display".to_string()),
            Clipboard::NoImage,
        ];
        assert_eq!(verdict(probes), Clipboard::NoImage);
    }

    #[test]
    fn verdict_without_any_tool_says_so() {
        assert_eq!(
            verdict(vec![Clipboard::NoTool, Clipboard::NoTool]),
            Clipboard::NoTool
        );
    }

    #[test]
    fn a_message_without_placeholders_stays_a_string() {
        assert_eq!(message("just text", &store(&[1])), (json!("just text"), 0));
    }

    #[test]
    fn a_message_with_placeholders_is_structured() {
        let (sent, _) = message("look [Image #1]", &store(&[1]));
        assert_eq!(
            sent,
            json!({
                "role": "user",
                "content": [
                    { "type": "text", "text": "look [Image #1]" },
                    { "type": "image", "mime": "image/png", "data": "data1" },
                ],
                "timestamp": 7,
            })
        );
    }

    #[test]
    fn images_go_in_placeholder_order_each_once() {
        let (sent, _) = message("[Image #3] [Image #1] [Image #3]", &store(&[1, 3]));
        assert_eq!(image_data(&sent), vec!["data3", "data1"]);
    }

    #[test]
    fn an_unknown_image_number_stays_text() {
        assert_eq!(
            message("see [Image #9]", &store(&[1])),
            (json!("see [Image #9 (not attached)]"), 0)
        );
    }

    #[test]
    fn at_most_eight_images_go_with_a_message() {
        let numbers: Vec<u32> = (1..=10).collect();
        let text: String = numbers.iter().map(|&n| placeholder(n)).collect();
        let (sent, left_out) = message(&text, &store(&numbers));
        assert_eq!((image_data(&sent).len(), left_out), (8, 2));
    }

    #[test]
    fn an_edited_queued_message_sends_its_own_images_not_a_local_one() {
        // A local paste took #1; the queued message was sent with its own #1.
        let mut store = store(&[1]);
        let text = import_message(&mut store, "see [Image #1]", &[("image/png", "QUEUED")]);
        let (sent, _) = message(&text, &store);
        assert_eq!(
            (text.as_str(), image_data(&sent)),
            ("see [Image #2]", vec!["QUEUED".to_string()])
        );
    }

    #[test]
    fn queued_images_map_to_distinct_placeholders_in_order() {
        assert_eq!(
            renumber("[Image #5] a [Image #3] b [Image #5]", &[11, 12], || 99),
            "[Image #11] a [Image #12] b [Image #11]"
        );
    }

    #[test]
    fn image_blocks_without_a_placeholder_get_one_appended() {
        assert_eq!(
            renumber("from the console", &[7, 8], || 99),
            "from the console [Image #7] [Image #8]"
        );
    }

    #[test]
    fn a_placeholder_without_a_block_gets_a_number_with_no_image() {
        assert_eq!(
            renumber("[Image #1] [Image #2] [Image #2]", &[9], || 20),
            "[Image #9] [Image #20] [Image #20]"
        );
    }

    #[test]
    fn a_plain_queued_message_never_sends_a_local_image() {
        // A local paste took #1; the queued text names #1 but carries no image.
        let mut store = store(&[1]);
        let text = import_message(&mut store, "just [Image #1] text", &[]);
        let (sent, _) = message(&text, &store);
        assert_eq!(
            (text.as_str(), image_data(&sent).len()),
            ("just [Image #2] text", 0)
        );
    }

    #[test]
    fn an_imported_block_keeps_its_bytes_and_reads_its_size() {
        let source = encoded(&DynamicImage::new_rgb8(5, 2), ImageFormat::Png);
        let data = STANDARD.encode(&source);
        let image = import("image/png", &data);
        assert_eq!(
            (image.data == data, image.width, image.height, image.bytes),
            (true, 5, 2, source.len())
        );
    }

    #[test]
    fn only_attached_references_bind_to_image_blocks() {
        let mut store = store(&[1]);
        let (sent, _) = message("ignore [Image #999]; inspect [Image #1]", &store);
        let text = sent["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        // The engine's queue gives the message back; the edit reopens it.
        let reopened = import_message(&mut store, &text, &[("image/png", "data1")]);
        let (resent, _) = message(&reopened, &store);
        assert_eq!(
            (
                text.as_str(),
                reopened.as_str(),
                resent["content"][0]["text"].as_str(),
                image_data(&resent)
            ),
            (
                "ignore [Image #999 (not attached)]; inspect [Image #1]",
                "ignore [Image #999 (not attached)]; inspect [Image #1]",
                Some("ignore [Image #999 (not attached)]; inspect [Image #1]"),
                vec!["data1".to_string()]
            )
        );
    }

    #[test]
    fn placeholders_past_the_cap_go_out_marked() {
        let numbers: Vec<u32> = (1..=9).collect();
        let text: String = numbers.iter().map(|&n| placeholder(n)).collect();
        let outgoing = attachable(&text, &store(&numbers));
        assert!(
            outgoing
                .text
                .ends_with("[Image #8][Image #9 (not attached)]")
        );
    }

    #[test]
    fn a_repeated_attached_placeholder_stays_as_it_is() {
        let outgoing = attachable("[Image #1] and [Image #1]", &store(&[1]));
        assert_eq!(
            (outgoing.text.as_str(), outgoing.images.len()),
            ("[Image #1] and [Image #1]", 1)
        );
    }

    #[test]
    fn extra_blocks_follow_the_images() {
        let skill = json!({ "type": "text", "text": "<skill>" });
        let sent = user_message(
            &attachable("[Image #1]", &store(&[1])),
            vec![skill.clone()],
            7,
        );
        assert_eq!(sent["content"][2], skill);
    }

    #[test]
    fn describe_names_format_size_and_resize() {
        let image = PastedImage {
            mime: "image/png".to_string(),
            data: String::new(),
            width: 1568,
            height: 980,
            bytes: 412 * 1024,
            resized: true,
        };
        assert_eq!(
            describe(4, &image),
            "[Image #4] · PNG 1568×980 · 412 KB · resized"
        );
    }

    #[test]
    fn a_small_image_is_not_resized() {
        assert!(!needs_resize(400 * 1024, 1568, 900));
    }

    #[test]
    fn a_long_edge_over_the_ceiling_is_resized() {
        assert!(needs_resize(100 * 1024, 900, 1569));
    }

    #[test]
    fn bytes_over_the_ceiling_are_resized() {
        assert!(needs_resize(MAX_IMAGE_BYTES + 1, 800, 600));
    }

    #[test]
    fn fit_within_keeps_the_aspect_ratio() {
        assert_eq!(fit_within(4000, 3000, 1568), (1568, 1176));
    }

    #[test]
    fn fit_within_never_upscales() {
        assert_eq!(fit_within(640, 480, 1568), (640, 480));
    }

    #[test]
    fn prepare_sends_a_small_png_as_is() {
        let source = encoded(&DynamicImage::new_rgb8(4, 3), ImageFormat::Png);
        let image = prepare(&source).unwrap();
        assert_eq!(
            (
                image.mime.as_str(),
                image.width,
                image.height,
                image.resized,
                image.data
            ),
            ("image/png", 4, 3, false, STANDARD.encode(&source))
        );
    }

    #[test]
    fn prepare_downscales_a_wide_image() {
        let source = encoded(&DynamicImage::new_rgb8(3136, 20), ImageFormat::Png);
        let image = prepare(&source).unwrap();
        assert_eq!(
            (
                image.mime.as_str(),
                image.width,
                image.height,
                image.resized
            ),
            ("image/png", 1568, 10, true)
        );
    }

    #[test]
    fn the_resized_image_decodes_at_its_new_size() {
        let source = encoded(&DynamicImage::new_rgba8(2000, 1000), ImageFormat::Png);
        let image = prepare(&source).unwrap();
        let bytes = STANDARD.decode(&image.data).unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (1568, 784));
    }

    fn words(text: &str) -> Option<Vec<String>> {
        split_words(text)
    }

    fn found(text: &str, files: &[&str]) -> Option<Vec<PathBuf>> {
        pasted_image_paths(
            text,
            Path::new("/work"),
            Some(Path::new("/home/u")),
            |path| files.iter().any(|file| Path::new(file) == path),
        )
    }

    #[test]
    fn split_words_unquotes_and_unescapes() {
        assert_eq!(
            words(r#"'/a b/x.png' "/c d/\"y\".png" /e\ f/z.png"#),
            Some(vec![
                "/a b/x.png".to_string(),
                "/c d/\"y\".png".to_string(),
                "/e f/z.png".to_string()
            ])
        );
    }

    #[test]
    fn split_words_splits_on_newlines() {
        assert_eq!(
            words("/a.png\n/b.png\n"),
            Some(vec!["/a.png".to_string(), "/b.png".to_string()])
        );
    }

    #[test]
    fn an_open_quote_is_not_a_path() {
        assert_eq!(words("it's /a.png"), None);
    }

    #[test]
    fn a_file_url_is_percent_decoded() {
        assert_eq!(
            resolve_path("file:///home/u/My%20Shot.png", Path::new("/w"), None),
            Some(PathBuf::from("/home/u/My Shot.png"))
        );
    }

    #[test]
    fn a_file_url_of_another_host_is_refused() {
        assert_eq!(
            resolve_path("file://server/x.png", Path::new("/w"), None),
            None
        );
    }

    #[test]
    fn home_and_relative_paths_resolve() {
        let home = Some(Path::new("/home/u"));
        assert_eq!(
            (
                resolve_path("~/a.png", Path::new("/w"), home),
                resolve_path("img/b.png", Path::new("/w"), home)
            ),
            (
                Some(PathBuf::from("/home/u/a.png")),
                Some(PathBuf::from("/w/img/b.png"))
            )
        );
    }

    #[test]
    fn pasted_paths_to_existing_images_are_found() {
        assert_eq!(
            found("'/tmp/a b.PNG' ~/c.jpg", &["/tmp/a b.PNG", "/home/u/c.jpg"]),
            Some(vec![
                PathBuf::from("/tmp/a b.PNG"),
                PathBuf::from("/home/u/c.jpg")
            ])
        );
    }

    #[test]
    fn an_unquoted_path_with_blanks_is_found_whole() {
        assert_eq!(
            found("/tmp/My Shot.png\n", &["/tmp/My Shot.png"]),
            Some(vec![PathBuf::from("/tmp/My Shot.png")])
        );
    }

    #[test]
    fn a_missing_file_makes_the_paste_text() {
        assert_eq!(found("/tmp/a.png /tmp/gone.png", &["/tmp/a.png"]), None);
    }

    #[test]
    fn prose_or_another_file_type_is_text() {
        assert_eq!(
            (
                found("see /tmp/a.png", &["/tmp/a.png"]),
                found("/tmp/notes.txt", &["/tmp/notes.txt"])
            ),
            (None, None)
        );
    }

    #[test]
    fn prepare_refuses_what_is_not_an_image() {
        assert_eq!(prepare(b"hello"), Err(NOT_AN_IMAGE.to_string()));
    }
}
