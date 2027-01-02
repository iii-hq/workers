//! `browser::render-html` — a picture of an HTML document the caller hands
//! over as text, in a page nobody shares and with no way out.
//!
//! The rules here are pure so they are tested without a browser; the Chromium
//! side is `crate::html_render`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Largest document, in bytes.
pub const MAX_HTML_BYTES: usize = 16 * 1024 * 1024;
/// Largest `measure` script, in bytes.
pub const MAX_MEASURE_BYTES: usize = 1024 * 1024;
/// Most that what an app is told of its call may take as JSON, in bytes.
pub const MAX_APP_BYTES: usize = 4 * 1024 * 1024;
/// Most that what `measure` found may take as JSON, in bytes.
pub const MAX_MEASURED_BYTES: usize = 1024 * 1024;
/// Most pixels in one picture.
pub const MAX_PIXELS: u64 = 40_000_000;
/// The picture's base64 crosses the bus in one JSON message of at most 64 MiB.
pub const MAX_DATA_BYTES: usize = 60 * 1024 * 1024;
/// How long one page gets, in milliseconds, and the least a caller can ask for.
pub const MAX_TIMEOUT_MS: u64 = 30_000;
pub const MIN_TIMEOUT_MS: u64 = 100;
/// Most page errors told, and the most characters of each.
pub const MAX_ERRORS: usize = 50;
pub const MAX_ERROR_CHARS: usize = 300;
/// JPEG and WebP quality: small enough for a list, with clean edges on text.
pub const QUALITY: u32 = 85;

const MIN_SIDE: u32 = 200;
const MAX_SIDE: u32 = 3_840;
const MIN_SCALE: f64 = 0.25;
const MAX_SCALE: f64 = 3.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PictureFormat {
    #[default]
    Png,
    Jpeg,
    Webp,
}

impl PictureFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Webp => "webp",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
        }
    }

    /// Most pixels the format holds along one side.
    fn max_side(self) -> u32 {
        match self {
            Self::Webp => 16_383,
            Self::Png | Self::Jpeg => 65_500,
        }
    }
}

/// A piece of the page, in CSS pixels from its top left.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, JsonSchema)]
pub struct ClipInput {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RenderHtmlInput {
    /// The whole document. Nothing is fetched for it: its pictures and fonts
    /// are inside it as `data:` addresses, its styles in `<style>` or `style`
    /// attributes and its scripts in `<script>`. At most 16 MiB; one that
    /// takes over 2 GiB to lay out, such as a single word that long, ends in
    /// `too_much_memory`.
    pub html: String,
    /// Width of the window the page is laid out in, in CSS pixels.
    #[schemars(range(min = 200, max = 3840))]
    pub width: u32,
    /// Height of that window, in CSS pixels.
    #[schemars(range(min = 200, max = 3840))]
    pub height: u32,
    /// Picture pixels per CSS pixel. Default 1.
    #[serde(default)]
    #[schemars(range(min = 0.25, max = 3))]
    pub scale: Option<f64>,
    /// Draw the document's whole height, not only the window's. A document
    /// too tall for one picture (40 megapixels) is cut at the bottom; `page`
    /// says how tall it is. With `clip`, that piece is drawn and this does
    /// nothing.
    #[serde(default)]
    pub full_page: Option<bool>,
    /// `png` (default, lossless), `jpeg` or `webp`.
    #[serde(default)]
    pub format: Option<PictureFormat>,
    /// Milliseconds more to wait once the page is ready, for one that draws
    /// itself with a script. It counts in `timeout_ms`.
    #[serde(default)]
    pub wait_ms: Option<u64>,
    /// A script run right before the picture, away from the page's own: they
    /// share the document and nothing else. The JSON of its last value (a
    /// promise is awaited) comes back in `measured`, at most 1 MiB.
    #[serde(default)]
    pub measure: Option<String>,
    /// Draw only this piece of the page, which may be below the window. What
    /// goes past the page is cut. It wins over `full_page`.
    #[serde(default)]
    pub clip: Option<ClipInput>,
    /// Draw the page as in a dark theme (`prefers-color-scheme: dark`).
    #[serde(default)]
    pub dark: Option<bool>,
    /// Most time for the page, in milliseconds, from when its turn comes.
    /// Default and most: 30000.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// The page is an MCP App's view: tell it the call it shows, as the chat
    /// around it would, and draw it once it has. With this, `sandboxed` holds.
    #[serde(default)]
    pub app: Option<AppCallInput>,
    /// Draw only in a Chromium that runs in its sandbox, which is looked at
    /// while it draws. Where none on the machine does, the answer is
    /// `no_sandbox`. For a page of somebody the caller doesn't know.
    #[serde(default)]
    pub sandboxed: Option<bool>,
}

/// The call an MCP App shows. The app gets this and nothing else: it can call
/// no tool, open no link and send no message.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppCallInput {
    /// The tool's arguments. Without them the app is told `{}`.
    #[serde(default)]
    pub arguments: Option<serde_json::Map<String, serde_json::Value>>,
    /// The tool's result, as MCP has it: `content`, `structuredContent`,
    /// `isError`, `_meta`.
    pub result: serde_json::Map<String, serde_json::Value>,
}

/// The document's size, in CSS pixels: never less than the window's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PageSize {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PageErrorKind {
    /// An error of the page's script, or of its workers', that nothing caught.
    Script,
    /// An address the page or its workers asked for, or tried to go to, and
    /// didn't get.
    Refused,
    /// The page was given an `app` call and didn't take it in time: the
    /// picture shows it without.
    App,
}

/// Something that went wrong in the page. The words are the page's own, but
/// for `app`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PageError {
    pub kind: PageErrorKind,
    /// The error's first line, or the address as the page wrote it: only its
    /// scheme (`file`, `data`) where Chromium tells no more. At most 300
    /// characters.
    pub text: String,
    /// Where a script's error is in the document, when it is known. The
    /// first line is 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RenderHtmlOutput {
    /// The picture, base64.
    pub data: String,
    /// `image/png`, `image/jpeg` or `image/webp`.
    pub mime: String,
    /// The picture's size, in pixels.
    pub width: u32,
    pub height: u32,
    pub page: PageSize,
    /// What `measure` answered. Absent when none was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured: Option<serde_json::Value>,
    /// Each once, in the order they came; at most 50.
    pub errors: Vec<PageError>,
}

/// A rectangle of the page, in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A request that passed every check that needs no page.
#[derive(Debug)]
pub struct Job {
    pub html: String,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub full_page: bool,
    pub format: PictureFormat,
    pub wait_ms: u64,
    pub measure: Option<String>,
    pub clip: Option<ClipInput>,
    pub dark: bool,
    pub timeout_ms: u64,
    /// What the app is told, as JSON.
    pub app: Option<String>,
    pub sandboxed: bool,
}

/// What an app hears of the chat and of its call, in the words of the standard
/// (MCP Apps, 2026-01-26).
fn told(app: AppCallInput, dark: bool, width: u32) -> String {
    json!({
        "arguments": app.arguments.unwrap_or_default(),
        "result": app.result,
        "context": {
            "theme": if dark { "dark" } else { "light" },
            "displayMode": "inline",
            "availableDisplayModes": ["inline"],
            "containerDimensions": { "width": width },
            "platform": "web",
            "deviceCapabilities": { "touch": false, "hover": false },
        },
    })
    .to_string()
}

impl Job {
    /// Refuses, before anything is drawn, what can't be.
    pub fn check(input: RenderHtmlInput) -> Result<Self, String> {
        if input.html.len() > MAX_HTML_BYTES {
            return Err(format!(
                "too_big: the document takes {} bytes, and at most {MAX_HTML_BYTES} are drawn",
                input.html.len()
            ));
        }
        for (name, side) in [("width", input.width), ("height", input.height)] {
            if !(MIN_SIDE..=MAX_SIDE).contains(&side) {
                return Err(format!(
                    "bad_request: {name} is {side}, and goes from {MIN_SIDE} to {MAX_SIDE}"
                ));
            }
        }
        let scale = input.scale.unwrap_or(1.0);
        if !(MIN_SCALE..=MAX_SCALE).contains(&scale) {
            return Err(format!(
                "bad_request: scale is {scale}, and goes from {MIN_SCALE} to {MAX_SCALE}"
            ));
        }
        if let Some(measure) = &input.measure
            && measure.len() > MAX_MEASURE_BYTES
        {
            return Err(format!(
                "too_big: measure takes {} bytes, and may take {MAX_MEASURE_BYTES}",
                measure.len()
            ));
        }
        let dark = input.dark.unwrap_or(false);
        let sandboxed = input.app.is_some() || input.sandboxed.unwrap_or(false);
        let app = input.app.map(|app| told(app, dark, input.width));
        if let Some(app) = &app
            && app.len() > MAX_APP_BYTES
        {
            return Err(format!(
                "too_big: the app's call takes {} bytes, and may take {MAX_APP_BYTES}",
                app.len()
            ));
        }
        let job = Self {
            html: input.html,
            width: input.width,
            height: input.height,
            scale,
            full_page: input.full_page.unwrap_or(false),
            format: input.format.unwrap_or_default(),
            wait_ms: input.wait_ms.unwrap_or(0),
            measure: input.measure,
            clip: input.clip,
            dark,
            timeout_ms: input
                .timeout_ms
                .unwrap_or(MAX_TIMEOUT_MS)
                .clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
            app,
            sandboxed,
        };
        if job.wait_ms >= job.timeout_ms {
            return Err(format!(
                "bad_request: wait_ms is {}, and the page has {} ms for everything",
                job.wait_ms, job.timeout_ms
            ));
        }
        match job.clip {
            Some(clip) => {
                let sides = [clip.x, clip.y, clip.w, clip.h];
                if !sides.iter().all(|side| side.is_finite()) || clip.w <= 0.0 || clip.h <= 0.0 {
                    return Err("bad_request: clip needs a width and a height above 0".into());
                }
                job.fits(clip.w, clip.h)?;
            }
            // How tall the whole page is shows once it is laid out: `area` cuts it.
            None => job.fits(f64::from(job.width), f64::from(job.height))?,
        }
        Ok(job)
    }

    /// `width` x `height` CSS pixels at this job's scale, in picture pixels.
    fn pixels(&self, width: f64, height: f64) -> (f64, f64) {
        ((width * self.scale).round(), (height * self.scale).round())
    }

    fn fits(&self, width: f64, height: f64) -> Result<(), String> {
        let (across, down) = self.pixels(width, height);
        if across * down > MAX_PIXELS as f64 {
            return Err(format!(
                "too_big: a picture of {across} x {down} pixels is over {} megapixels; ask for a \
                 smaller scale",
                MAX_PIXELS / 1_000_000
            ));
        }
        let most = self.format.max_side();
        if across.max(down) > f64::from(most) {
            return Err(format!(
                "too_big: a {} picture has at most {most} pixels a side, and this one is {across} \
                 x {down}",
                self.format.as_str()
            ));
        }
        Ok(())
    }

    /// What is drawn of a page of this size.
    pub fn area(&self, page: PageSize) -> Result<Area, String> {
        let (width, height) = (f64::from(page.width), f64::from(page.height));
        if let Some(clip) = self.clip {
            let (left, top) = (clip.x.max(0.0), clip.y.max(0.0));
            let (right, bottom) = ((clip.x + clip.w).min(width), (clip.y + clip.h).min(height));
            // Less than half a pixel would be a picture of nothing.
            let (across, down) = self.pixels(right - left, bottom - top);
            if across < 1.0 || down < 1.0 {
                return Err(format!(
                    "bad_request: clip is outside the page, which is {} x {}",
                    page.width, page.height
                ));
            }
            return Ok(Area {
                x: left,
                y: top,
                width: right - left,
                height: bottom - top,
            });
        }
        let across = f64::from(self.width);
        let height = if self.full_page {
            // Whole pixels: a part of one would be rounded up to over the most.
            let by_pixels = (MAX_PIXELS as f64 / (across * self.scale).round()).floor();
            let tallest = by_pixels.min(f64::from(self.format.max_side())) / self.scale;
            height.min(tallest.floor())
        } else {
            f64::from(self.height)
        };
        Ok(Area {
            x: 0.0,
            y: 0.0,
            width: across,
            height,
        })
    }
}

/// The page's errors as they come: each once, short, and no more than
/// [`MAX_ERRORS`].
#[derive(Debug, Default)]
pub struct PageErrors(Vec<PageError>);

impl PageErrors {
    pub fn add(&mut self, kind: PageErrorKind, text: &str, line: Option<u32>) {
        if self.0.len() >= MAX_ERRORS {
            return;
        }
        let first = text.lines().next().unwrap_or_default().trim();
        if first.is_empty() {
            return;
        }
        let mut short: String = first.chars().take(MAX_ERROR_CHARS).collect();
        if short.len() < first.len() {
            short.pop();
            short.push('…');
        }
        let error = PageError {
            kind,
            text: short,
            line,
        };
        if !self.0.contains(&error) {
            self.0.push(error);
        }
    }

    pub fn into_vec(self) -> Vec<PageError> {
        self.0
    }
}

/// The size a picture says it has. The caller is told what was drawn, not
/// what was asked for.
pub fn picture_size(format: PictureFormat, bytes: &[u8]) -> Option<(u32, u32)> {
    let be16 = |at: usize| {
        Some(u32::from(u16::from_be_bytes(
            bytes.get(at..at + 2)?.try_into().ok()?,
        )))
    };
    let le = |at: usize, count: usize| {
        Some(
            bytes
                .get(at..at + count)?
                .iter()
                .rev()
                .fold(0u32, |all, byte| all << 8 | u32::from(*byte)),
        )
    };
    let size = match format {
        PictureFormat::Png => {
            bytes.starts_with(b"\x89PNG\r\n\x1a\n").then_some(())?;
            let be32 =
                |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
            (be32(16)?, be32(20)?)
        }
        PictureFormat::Jpeg => {
            bytes.starts_with(&[0xff, 0xd8]).then_some(())?;
            let mut at = 2;
            loop {
                let marker = *bytes.get(at + 1)?;
                // A start of frame, but for the three markers in its range that are none.
                if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
                    break (be16(at + 7)?, be16(at + 5)?);
                }
                at += 2 + be16(at + 2)? as usize;
            }
        }
        PictureFormat::Webp => {
            (bytes.get(..4)? == b"RIFF" && bytes.get(8..12)? == b"WEBP").then_some(())?;
            match bytes.get(12..16)? {
                b"VP8 " => (le(26, 2)? & 0x3fff, le(28, 2)? & 0x3fff),
                b"VP8L" => {
                    let bits = le(21, 4)?;
                    ((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1)
                }
                b"VP8X" => (le(24, 3)? + 1, le(27, 3)? + 1),
                _ => return None,
            }
        }
    };
    (size.0 > 0 && size.1 > 0).then_some(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(more: serde_json::Value) -> RenderHtmlInput {
        let mut all = json!({ "html": "<p>Hi", "width": 390, "height": 844 });
        for (key, value) in more.as_object().unwrap() {
            all[key] = value.clone();
        }
        serde_json::from_value(all).expect("a valid shape")
    }

    fn refused(more: serde_json::Value) -> String {
        Job::check(input(more)).expect_err("refused")
    }

    #[test]
    fn what_was_not_asked_has_a_default() {
        let job = Job::check(input(json!({}))).unwrap();
        assert_eq!((job.scale, job.format), (1.0, PictureFormat::Png));
        assert_eq!((job.wait_ms, job.timeout_ms), (0, MAX_TIMEOUT_MS));
        assert!(!job.full_page && !job.dark && job.measure.is_none() && job.clip.is_none());
    }

    #[test]
    fn an_app_is_told_its_call_and_is_always_sandboxed() {
        let call = json!({ "arguments": { "bed": 3 }, "result": { "content": [] } });
        // It can't ask for less than the sandbox.
        let job = Job::check(input(
            json!({ "app": call, "dark": true, "sandboxed": false }),
        ))
        .unwrap();
        assert!(job.sandboxed);
        let told: serde_json::Value = serde_json::from_str(job.app.as_deref().unwrap()).unwrap();
        assert_eq!(told["arguments"], json!({ "bed": 3 }));
        assert_eq!(told["result"], json!({ "content": [] }));
        assert_eq!(told["context"]["theme"], "dark");
        assert_eq!(told["context"]["containerDimensions"]["width"], 390);

        // A misspelled field is told, or the picture would hide that it's gone.
        let mut misspelled = json!({ "html": "<p>Hi", "width": 390, "height": 844 });
        misspelled["app"] = json!({ "result": {}, "argument": { "bed": 3 } });
        let error = serde_json::from_value::<RenderHtmlInput>(misspelled).unwrap_err();
        assert!(error.to_string().contains("`argument`"), "{error}");

        let without = json!({ "app": { "result": {} } });
        let told = Job::check(input(without)).unwrap().app.unwrap();
        assert!(told.contains(r#""arguments":{}"#), "{told}");

        let plain = Job::check(input(json!({}))).unwrap();
        assert!(!plain.sandboxed && plain.app.is_none());
        assert!(
            Job::check(input(json!({ "sandboxed": true })))
                .unwrap()
                .sandboxed
        );

        let long = "x".repeat(MAX_APP_BYTES);
        let error = refused(json!({ "app": { "result": { "text": long } } }));
        assert!(error.starts_with("too_big:"), "{error}");
    }

    #[test]
    fn sides_and_scale_have_bounds() {
        for side in ["width", "height"] {
            for wrong in [0, 199, 3841, 100_000] {
                let error = refused(json!({ side: wrong }));
                assert!(
                    error.starts_with("bad_request:") && error.contains(side),
                    "{error}"
                );
            }
            assert!(Job::check(input(json!({ side: 200 }))).is_ok());
            assert!(Job::check(input(json!({ side: 3840 }))).is_ok());
        }
        for wrong in [0.0, -1.0, 0.24, 3.01, 1e300] {
            assert!(refused(json!({ "scale": wrong })).starts_with("bad_request:"));
        }
    }

    #[test]
    fn a_picture_over_forty_megapixels_is_refused_with_its_code() {
        let error = refused(json!({ "width": 3840, "height": 3840, "scale": 2 }));
        assert!(
            error.starts_with("too_big:") && error.contains("7680 x 7680"),
            "{error}"
        );
        assert!(Job::check(input(json!({ "width": 3840, "height": 2600, "scale": 2 }))).is_ok());
        // A clip counts for itself, not for the window it is in.
        let clip = json!({ "x": 0, "y": 0, "w": 100, "h": 100 });
        let small = json!({ "width": 3840, "height": 3840, "scale": 3, "clip": clip });
        assert!(Job::check(input(small)).is_ok());
        let clip = json!({ "x": 0, "y": 0, "w": 1e9, "h": 1e9 });
        assert!(refused(json!({ "clip": clip })).starts_with("too_big:"));
    }

    #[test]
    fn a_clip_of_nothing_is_refused() {
        for clip in [
            json!({ "x": 0, "y": 0, "w": 0, "h": 10 }),
            json!({ "x": 0, "y": 0, "w": 10, "h": -10 }),
        ] {
            assert!(refused(json!({ "clip": clip })).starts_with("bad_request:"));
        }
    }

    #[test]
    fn a_document_or_a_script_too_long_is_refused() {
        let long = "x".repeat(MAX_HTML_BYTES + 1);
        assert!(refused(json!({ "html": long })).starts_with("too_big:"));
        let long = " ".repeat(MAX_MEASURE_BYTES + 1);
        assert!(refused(json!({ "measure": long })).starts_with("too_big:"));
    }

    #[test]
    fn the_time_is_at_most_thirty_seconds_and_the_wait_is_inside_it() {
        let asked = |ms: u64| Job::check(input(json!({ "timeout_ms": ms }))).unwrap();
        assert_eq!(asked(2_000).timeout_ms, 2_000);
        assert_eq!(asked(600_000).timeout_ms, MAX_TIMEOUT_MS);
        assert_eq!(asked(0).timeout_ms, MIN_TIMEOUT_MS);
        assert!(refused(json!({ "wait_ms": 30_000 })).starts_with("bad_request:"));
        assert!(refused(json!({ "wait_ms": 900, "timeout_ms": 800 })).contains("wait_ms"));
    }

    fn area(more: serde_json::Value, width: u32, height: u32) -> Result<Area, String> {
        Job::check(input(more))
            .unwrap()
            .area(PageSize { width, height })
    }

    #[test]
    fn the_window_is_drawn_or_the_whole_height() {
        let window = area(json!({}), 390, 5000).unwrap();
        assert_eq!((window.width, window.height), (390.0, 844.0));
        let whole = area(json!({ "full_page": true }), 390, 5000).unwrap();
        assert_eq!((whole.width, whole.height), (390.0, 5000.0));
    }

    #[test]
    fn a_page_too_tall_is_cut_at_the_bound() {
        for (more, most) in [
            (
                json!({ "full_page": true }),
                u64::from(PictureFormat::Png.max_side()),
            ),
            (json!({ "full_page": true, "scale": 2 }), MAX_PIXELS / 780),
            (
                json!({ "full_page": true, "scale": 2, "format": "webp" }),
                16_383,
            ),
            (
                json!({ "full_page": true, "width": 3840 }),
                MAX_PIXELS / 3840,
            ),
            // Its height would be 61443.5: one pixel more is over the most.
            (
                json!({ "full_page": true, "width": 217, "scale": 2.999 }),
                MAX_PIXELS / 651,
            ),
        ] {
            let scale = more["scale"].as_f64().unwrap_or(1.0);
            let cut = area(more, 390, 4_000_000).unwrap();
            let down = cut.height * scale;
            assert!(
                down <= most as f64 && down > most as f64 - 2.0 * scale,
                "{down} of {most}"
            );
            assert!((cut.width * scale).round() * down.round() <= MAX_PIXELS as f64);
        }
    }

    #[test]
    fn a_clip_is_cut_at_the_pages_edges() {
        let clip = |x: f64, y: f64, w: f64, h: f64| {
            area(
                json!({ "clip": { "x": x, "y": y, "w": w, "h": h } }),
                390,
                2000,
            )
        };
        let inside = clip(10.0, 1500.0, 100.0, 50.0).unwrap();
        assert_eq!(
            (inside.x, inside.y, inside.width, inside.height),
            (10.0, 1500.0, 100.0, 50.0)
        );
        let over = clip(-20.0, 1980.0, 100.0, 50.0).unwrap();
        assert_eq!(
            (over.x, over.y, over.width, over.height),
            (0.0, 1980.0, 80.0, 20.0)
        );
        for outside in [
            clip(400.0, 0.0, 10.0, 10.0),
            clip(0.0, 2000.0, 10.0, 10.0),
            clip(-10.0, 0.0, 10.0, 10.0),
        ] {
            assert!(outside.unwrap_err().starts_with("bad_request:"));
        }
    }

    #[test]
    fn errors_come_once_short_and_not_past_fifty() {
        let mut errors = PageErrors::default();
        errors.add(
            PageErrorKind::Script,
            "Error: one\n    at <anonymous>:3:9",
            Some(3),
        );
        errors.add(PageErrorKind::Script, "Error: one", Some(3));
        errors.add(PageErrorKind::Refused, "Error: one", Some(3));
        errors.add(PageErrorKind::Script, "  \n", None);
        errors.add(PageErrorKind::Script, &"é".repeat(5000), None);
        for n in 0..1000 {
            errors.add(
                PageErrorKind::Refused,
                &format!("https://acme.test/{n}"),
                None,
            );
        }
        let errors = errors.into_vec();
        assert_eq!(errors.len(), MAX_ERRORS);
        assert_eq!(
            (errors[0].text.as_str(), errors[0].line),
            ("Error: one", Some(3))
        );
        assert_eq!(errors[1].kind, PageErrorKind::Refused);
        assert_eq!(errors[2].text.chars().count(), MAX_ERROR_CHARS);
        assert!(errors[2].text.ends_with('…'));
    }

    #[test]
    fn a_picture_says_its_size() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend([0, 0, 1, 64, 0, 0, 2, 180]);
        assert_eq!(picture_size(PictureFormat::Png, &png), Some((320, 692)));
        let jpeg = [
            0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 1, 0xff, 0xc4, 0, 3, 0, 0xff, 0xc0, 0, 17, 8, 2, 180,
            1, 64,
        ];
        assert_eq!(picture_size(PictureFormat::Jpeg, &jpeg), Some((320, 692)));
        let webp = |kind: &[u8], rest: &[u8]| {
            [b"RIFF\0\0\0\0WEBP".as_slice(), kind, b"\0\0\0\0", rest].concat()
        };
        let lossy = webp(b"VP8 ", &[0, 0, 0, 0x9d, 1, 0x2a, 64, 1, 180, 2]);
        assert_eq!(picture_size(PictureFormat::Webp, &lossy), Some((320, 692)));
        let bits = (319u32 | 691 << 14).to_le_bytes();
        let lossless = webp(b"VP8L", &[&[0x2f], bits.as_slice()].concat());
        assert_eq!(
            picture_size(PictureFormat::Webp, &lossless),
            Some((320, 692))
        );
        let wide = webp(b"VP8X", &[0, 0, 0, 0, 63, 1, 0, 179, 2, 0]);
        assert_eq!(picture_size(PictureFormat::Webp, &wide), Some((320, 692)));
        for format in [PictureFormat::Png, PictureFormat::Jpeg, PictureFormat::Webp] {
            for cut in [
                &b""[..],
                &png[..18],
                &jpeg[..10],
                &lossy[..20],
                b"not a picture at all",
            ] {
                assert_eq!(picture_size(format, cut), None, "{format:?} {cut:?}");
            }
        }
    }
}
