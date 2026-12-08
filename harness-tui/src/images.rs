//! Pasted images. The message field holds only text: an attached image is
//! named in it by an `[Image #N]` placeholder, which resolves to the stored
//! picture when the message is sent. Everything that carries a message (the
//! outbox, held messages, retry keys, history) keeps carrying text.
//!
//! The limits mirror the web console's (`ade/web/src/lib/attachments/images.ts`).

use std::collections::HashMap;
use std::io::Cursor;
use std::process::Stdio;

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

/// The image types asked of a clipboard, in order of preference.
const IMAGE_MIMES: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];

const NOT_AN_IMAGE: &str = "not a PNG, JPEG, WebP or GIF image";

/// An attached image as it goes out: re-encoded when the original was over a
/// limit.
#[derive(Debug, Clone, PartialEq)]
pub struct PastedImage {
    pub mime: &'static str,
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

/// The image numbers the placeholders in `text` name, in order, repeats
/// included.
pub fn placeholder_numbers(text: &str) -> Vec<u32> {
    let mut numbers = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(PLACEHOLDER_PREFIX) {
        rest = &rest[at + PLACEHOLDER_PREFIX.len()..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0
            && rest[digits..].starts_with(']')
            && let Ok(n) = rest[..digits].parse()
        {
            numbers.push(n);
        }
    }
    numbers
}

// ----------------------------------------------------------------- sending

/// The stored images `text` names, in placeholder order, each once and at
/// most [`MAX_IMAGES_PER_MESSAGE`]; and how many more it names, which stay
/// text. A number with no stored image is plain text too: it was typed, or
/// pasted from another process.
pub fn attachable(text: &str, store: &HashMap<u32, PastedImage>) -> (Vec<PastedImage>, usize) {
    let mut seen = Vec::new();
    let mut images = Vec::new();
    let mut left_out = 0;
    for n in placeholder_numbers(text) {
        if seen.contains(&n) {
            continue;
        }
        let Some(image) = store.get(&n) else {
            continue;
        };
        seen.push(n);
        if images.len() < MAX_IMAGES_PER_MESSAGE {
            images.push(image.clone());
        } else {
            left_out += 1;
        }
    }
    (images, left_out)
}

/// The `message` of `harness::send` and `harness::edit_queued`: the plain
/// string when nothing goes with the text, as before images; otherwise the
/// structured user message the web console sends (`HarnessUserMessage`): the
/// text first, placeholders kept so the model can tell the pictures apart,
/// then each image, then `extra` blocks.
pub fn user_message(
    text: &str,
    images: &[PastedImage],
    extra: Vec<Value>,
    timestamp: u64,
) -> Value {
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
        format_label(image.mime),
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
    let size = source.len() as u64;
    if size > MAX_SOURCE_BYTES {
        return Err(format!(
            "{} is over the {} limit for a pasted image",
            human_size(size),
            human_size(MAX_SOURCE_BYTES)
        ));
    }
    let format = image::guess_format(source).map_err(|_| NOT_AN_IMAGE.to_string())?;
    let mime = mime_of(format).ok_or_else(|| NOT_AN_IMAGE.to_string())?;
    let (width, height) = ImageReader::with_format(Cursor::new(source), format)
        .into_dimensions()
        .map_err(|e| format!("the image could not be read: {e}"))?;
    if !needs_resize(source.len(), width, height) {
        return Ok(PastedImage {
            mime,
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
        mime,
        data: STANDARD.encode(&bytes),
        width,
        height,
        bytes: bytes.len(),
        resized: true,
    })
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

    fn stored(n: usize) -> PastedImage {
        PastedImage {
            mime: "image/png",
            data: format!("data{n}"),
            width: 1,
            height: 1,
            bytes: 1,
            resized: false,
        }
    }

    fn store(numbers: &[u32]) -> HashMap<u32, PastedImage> {
        numbers.iter().map(|&n| (n, stored(n as usize))).collect()
    }

    fn message(text: &str, store: &HashMap<u32, PastedImage>) -> (Value, usize) {
        let (images, left_out) = attachable(text, store);
        (user_message(text, &images, Vec::new(), 7), left_out)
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
            (json!("see [Image #9]"), 0)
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
    fn extra_blocks_follow_the_images() {
        let skill = json!({ "type": "text", "text": "<skill>" });
        let sent = user_message("[Image #1]", &[stored(1)], vec![skill.clone()], 7);
        assert_eq!(sent["content"][2], skill);
    }

    #[test]
    fn describe_names_format_size_and_resize() {
        let image = PastedImage {
            mime: "image/png",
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
                image.mime,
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
            (image.mime, image.width, image.height, image.resized),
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

    #[test]
    fn prepare_refuses_what_is_not_an_image() {
        assert_eq!(prepare(b"hello"), Err(NOT_AN_IMAGE.to_string()));
    }
}
