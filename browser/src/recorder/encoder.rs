//! ffmpeg, twice. While recording it encodes the pictures into a Matroska
//! file, which can be read up to its last second whatever ends the process.
//! At the stop the finished film is copied, without encoding it again, into
//! the mp4 or webm the caller gets: that is where the length, the index and
//! the mp4's index at the front come from.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};

use super::clock::{Film, RATE, slot_ms};

/// How often a key picture comes at least: how far a player's seek has to
/// decode. Pages compress so well that key pictures are most of the file.
const KEY_EVERY_S: u64 = 5;
/// The longest side a film is given, unless the page itself is larger: a
/// phone's view at three pixels per CSS pixel stays sharp, and any phone
/// decodes it.
const LONG_SIDE: u32 = 1920;
/// ffmpeg is given this long to say which encoders it has.
const PROBE_LIMIT: Duration = Duration::from_secs(10);
/// ffmpeg is given this long to finish once its input ends, plus
/// [`FINISH_PER_PICTURE`] for each picture it still has to encode. It holds
/// far fewer than [`FINISH_PICTURES`]: a pipe that is full takes no more.
const FINISH_BASE: Duration = Duration::from_secs(10);
const FINISH_PER_PICTURE: Duration = Duration::from_millis(250);
const FINISH_PICTURES: u32 = 400;
/// A killed ffmpeg is gone at once, unless the disk it writes to hangs.
const KILL_LIMIT: Duration = Duration::from_secs(5);
/// An ffmpeg that stopped taking pictures is given this long to say why.
const BROKEN_GRACE: Duration = Duration::from_secs(2);
/// The same for the copy into the final file, by its size.
const COPY_BASE: Duration = Duration::from_secs(20);
const COPY_BYTES_PER_S: u64 = 5 * 1024 * 1024;
/// How much of ffmpeg's stderr an error repeats.
const LAST_WORDS: usize = 4;
const LAST_WORDS_CHARS: usize = 600;

/// What a screen or an agent is told when there is no ffmpeg.
pub const MISSING: &str = "ffmpeg was not found on this machine, and a recording needs it";
pub const MISSING_HOW: &str = "install ffmpeg (`apt install ffmpeg`, `brew install ffmpeg`) so \
                               that it is on the browser worker's PATH; the next recording finds \
                               it, no restart needed";

/// The two files a recording can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// H.264 in MP4: plays everywhere, phones included. The default.
    Mp4,
    /// VP9 in WebM. Not every phone plays it.
    Webm,
}

impl Format {
    pub fn as_str(self) -> &'static str {
        match self {
            Format::Mp4 => "mp4",
            Format::Webm => "webm",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Format::Mp4 => "video/mp4",
            Format::Webm => "video/webm",
        }
    }

    /// ffmpeg's encoder for it.
    fn encoder(self) -> &'static str {
        match self {
            Format::Mp4 => "libx264",
            Format::Webm => "libvpx-vp9",
        }
    }

    /// The settings that keep it faster than the page: a recording shares
    /// the machine with the browser it films. Without `realtime`, VP9 falls
    /// behind at once and is still writing long after the stop.
    fn encoder_args(self) -> &'static [&'static str] {
        match self {
            // No B-frames: nothing to reorder, and less held back at the end.
            Format::Mp4 => &["-preset", "veryfast", "-crf", "23", "-bf", "0"],
            Format::Webm => &[
                "-deadline",
                "realtime",
                "-cpu-used",
                "8",
                "-row-mt",
                "1",
                "-b:v",
                "0",
                "-crf",
                "36",
            ],
        }
    }

    /// The format of a call: the one it names, else the one its path ends
    /// in, else mp4. A path that ends in another format is refused, since a
    /// player goes by the name.
    pub fn choose(asked: Option<&str>, path: Option<&Path>) -> Result<Self, String> {
        let named = asked.map(Self::parse).transpose()?;
        let Some(path) = path else {
            return Ok(named.unwrap_or(Format::Mp4));
        };
        let extension = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let by_name = Self::parse(&extension).ok();
        match (named, by_name) {
            (None, Some(format)) => Ok(format),
            (Some(named), Some(format)) if named == format => Ok(format),
            (named, _) => {
                let format = named.unwrap_or(Format::Mp4).as_str();
                let or = by_name.map_or(String::new(), |other| {
                    format!(", or `format: \"{}\"` with this one", other.as_str())
                });
                Err(format!(
                    "the path '{}' does not end in .{format}, the format of this recording; \
                     pass '{}'{or}",
                    path.display(),
                    path.with_extension(format).display()
                ))
            }
        }
    }

    fn parse(name: &str) -> Result<Self, String> {
        match name.to_ascii_lowercase().as_str() {
            "mp4" => Ok(Format::Mp4),
            "webm" => Ok(Format::Webm),
            other => Err(format!("unknown format '{other}' (use mp4 or webm)")),
        }
    }
}

/// A size in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl Size {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width: width.max(1),
            height: height.max(1),
        }
    }

    /// The film's size, fixed by the first picture: that picture's, brought
    /// down to [`LONG_SIDE`] when it is a sharper picture of a smaller page
    /// (`css`, the page in CSS pixels).
    pub fn of_film(first: Size, css: Size) -> Self {
        let long = first.width.max(first.height);
        let most = LONG_SIDE.max(css.width.max(css.height));
        if long <= most {
            return first;
        }
        let part = f64::from(most) / f64::from(long);
        let scaled = |side: u32| (f64::from(side) * part).round() as u32;
        Size::new(scaled(first.width), scaled(first.height))
    }

    /// H.264 and VP9 store colour for two by two pixels: an odd side gets
    /// one more.
    pub fn even(self) -> Self {
        Self {
            width: self.width.next_multiple_of(2),
            height: self.height.next_multiple_of(2),
        }
    }
}

/// Every picture in the film's size: another density is scaled, another
/// shape (the tab was resized) fits inside with margins. The colours go from
/// JPEG's to the ones players assume for video.
fn filter(size: Size) -> String {
    let even = size.even();
    format!(
        "scale={}:{}:force_original_aspect_ratio=decrease:out_range=tv:out_color_matrix=bt709,\
         pad={}:{}:(ow-iw)/2:(oh-ih)/2,setsar=1,format=yuv420p",
        size.width, size.height, even.width, even.height
    )
}

/// The ffmpeg of this machine.
#[derive(Debug, Clone)]
pub struct Ffmpeg {
    program: PathBuf,
    encoders: String,
    /// `-fps_mode`, or `-vsync` before ffmpeg 5.1.
    fps_mode: &'static str,
}

impl Ffmpeg {
    /// The `ffmpeg` on PATH. The error is [`MISSING`].
    pub async fn find() -> Result<Self, String> {
        Self::at(Path::new("ffmpeg")).await
    }

    pub async fn at(program: &Path) -> Result<Self, String> {
        // Its banner, with the version, goes to stderr.
        let asked = Command::new(program)
            .arg("-encoders")
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output();
        let output = tokio::time::timeout(PROBE_LIMIT, asked)
            .await
            .map_err(|_| {
                format!(
                    "ffmpeg is on PATH and did not answer in {} s",
                    PROBE_LIMIT.as_secs()
                )
            })?
            .map_err(|_| MISSING.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "ffmpeg is on PATH and does not run ({})",
                output.status
            ));
        }
        Ok(Self {
            program: program.to_path_buf(),
            encoders: String::from_utf8_lossy(&output.stdout).into_owned(),
            fps_mode: fps_mode_option(&String::from_utf8_lossy(&output.stderr)),
        })
    }

    /// Whether this build can make `format`, with what to do when it can't:
    /// some distributions ship an ffmpeg without H.264.
    pub fn check(&self, format: Format) -> Result<(), String> {
        let encoder = format.encoder();
        if self.encoders.split_whitespace().any(|word| word == encoder) {
            return Ok(());
        }
        Err(format!(
            "the ffmpeg on this machine cannot make a {} (it was built without {encoder}); \
             install a full build of ffmpeg",
            format.as_str()
        ))
    }

    fn encode_args(&self, format: Format, size: Size, output: &Path) -> Vec<String> {
        let mut args: Vec<String> = words(
            "-y -hide_banner -loglevel error -nostats -progress pipe:1 \
             -threads 4 -f matroska -i pipe:0",
        );
        args.extend(["-vf".into(), filter(size), "-c:v".into()]);
        args.push(format.encoder().into());
        args.extend(format.encoder_args().iter().map(|arg| arg.to_string()));
        args.extend(["-g".into(), (KEY_EVERY_S * RATE).to_string()]);
        // Four: enough for 15 pictures a second, and each one more holds
        // another picture back.
        args.extend(words(
            "-threads 4 -color_range tv -colorspace bt709 -color_primaries bt709 -color_trc bt709",
        ));
        // Each picture keeps the time it was filmed at. The time base is
        // named because ffmpeg would guess it from the first pictures.
        args.extend([self.fps_mode.into(), "vfr".into()]);
        args.extend(["-enc_time_base".into(), format!("1:{RATE}")]);
        // On disk at least once a second.
        args.extend(words(
            "-f matroska -cluster_time_limit 1000 -flush_packets 1",
        ));
        args.push(file_arg(output));
        args
    }

    /// Start encoding pictures into `output`. `encoded` counts the ones
    /// done, for whoever shows the recording while it runs.
    pub fn encode(
        &self,
        format: Format,
        size: Size,
        output: &Path,
        encoded: Arc<AtomicU64>,
    ) -> Result<(Encoding, Feed), String> {
        let args = self.encode_args(format, size, output);
        let mut running = self.run(args, Stdio::piped(), move |line| {
            if let Some(pictures) = progress_pictures(line) {
                encoded.store(pictures, Ordering::Relaxed);
            }
        })?;
        let stdin = running
            .child
            .stdin
            .take()
            .ok_or("ffmpeg started without an input")?;
        Ok((
            Encoding(running),
            Feed {
                stdin,
                head: Some(matroska::head(size)),
            },
        ))
    }

    /// Copy the film in `input` into a `format` file at `output`, by way of
    /// `partial`, which is beside it and nobody else's: what is at `output`
    /// is touched only once the copy is whole, and only if `replace`. The
    /// copy is then open to the same people as what it replaces.
    pub async fn copy(
        &self,
        input: &Path,
        format: Format,
        partial: &Path,
        output: &Path,
        replace: bool,
    ) -> Result<Filmed, String> {
        let bytes = std::fs::metadata(input)
            .map_err(|_| "ffmpeg wrote nothing".to_string())?
            .len();
        let mut args = words("-y -hide_banner -loglevel error -nostats -i");
        args.push(file_arg(input));
        args.extend(words("-map 0:v:0 -c copy"));
        if format == Format::Mp4 {
            // The index first: a player starts before the whole file came.
            args.extend(words("-movflags +faststart"));
        }
        args.extend(["-f".into(), format.as_str().into(), file_arg(partial)]);
        if output.exists() {
            only_ours(partial)
                .map_err(|e| format!("cannot write next to {}: {e}", output.display()))?;
        }
        // The same pictures once more, counted: what the video holds is not
        // assumed.
        let (content, ended) = self.count(args, bytes).await;
        let copied = ended.map_err(|failure| failure.why).and_then(|()| {
            let written = std::fs::metadata(partial)
                .ok()
                .filter(|file| file.len() > 0 && content.pictures > 0)
                .ok_or("ffmpeg left a file with no picture in it")?;
            put_in_place(partial, output, replace)?;
            Ok(content.filmed(&written))
        });
        if copied.is_err() {
            let _ = std::fs::remove_file(partial);
        }
        copied
    }

    /// What can be played of `file`; None when there is nothing. An error
    /// when ffmpeg did not get to say.
    pub async fn look(&self, file: &Path) -> Result<Option<Filmed>, String> {
        let found = match std::fs::metadata(file) {
            Ok(found) if found.len() > 0 => found,
            Ok(_) => return Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("cannot read {}: {e}", file.display())),
        };
        let mut args = words("-hide_banner -loglevel error -nostats -i");
        args.push(file_arg(file));
        let (content, ended) = self.count(args, found.len()).await;
        match ended {
            // A film that was cut may end in an error, after its pictures.
            _ if content.pictures > 0 => Ok(Some(content.filmed(&found))),
            Err(failure) if !failure.answered => Err(failure.why),
            _ => Ok(None),
        }
    }

    /// Run `args`, which name an input of `bytes`, and count its pictures.
    async fn count(&self, mut args: Vec<String>, bytes: u64) -> (Content, Result<(), Failure>) {
        // One line for each.
        args.extend(words("-map 0:v:0 -c copy -f framecrc pipe:1"));
        let budget = COPY_BASE + Duration::from_secs(bytes / COPY_BYTES_PER_S);
        let content = Arc::new(Mutex::new(Content::default()));
        let note = content.clone();
        let take = move |line: &str| {
            note.lock().unwrap_or_else(|p| p.into_inner()).note(line);
        };
        let ended = match self.run(args, Stdio::null(), take) {
            Ok(running) => running.finish(budget).await,
            Err(why) => Err(Failure {
                why,
                answered: false,
            }),
        };
        let content = *content.lock().unwrap_or_else(|p| p.into_inner());
        (content, ended)
    }

    /// Start ffmpeg; `take` gets each line of its stdout.
    fn run(
        &self,
        args: Vec<String>,
        stdin: Stdio,
        take: impl FnMut(&str) + Send + 'static,
    ) -> Result<Running, String> {
        let mut command = Command::new(&self.program);
        command
            .args(args)
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // A Ctrl+C in the worker's terminal is the worker's to handle: it
        // stops its recordings itself. When the worker dies instead, the end
        // of its input ends ffmpeg.
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command
            .spawn()
            .map_err(|e| format!("cannot start ffmpeg: {e}"))?;
        let last_words = Arc::new(Mutex::new(VecDeque::new()));
        let mut readers = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            readers.push(read_lines(stdout, take));
        }
        if let Some(stderr) = child.stderr.take() {
            let last_words = last_words.clone();
            readers.push(read_lines(stderr, move |line| {
                let line = line.trim();
                if line.is_empty() {
                    return;
                }
                let mut kept = last_words.lock().unwrap_or_else(|p| p.into_inner());
                if kept.len() == LAST_WORDS {
                    kept.pop_front();
                }
                kept.push_back(line.to_string());
            }));
        }
        Ok(Running {
            child,
            last_words,
            readers,
        })
    }
}

/// What a finished file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Filmed {
    pub frames: u64,
    pub duration_ms: u64,
    pub size_bytes: u64,
    /// When the file was written, as the file says.
    pub modified_ms: Option<i64>,
}

/// When a file was last written.
pub fn modified_ms(file: &std::fs::Metadata) -> Option<i64> {
    let since = file.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH);
    i64::try_from(since.ok()?.as_millis()).ok()
}

/// Create `file` with nobody else allowed to open it.
fn only_ours(file: &Path) -> std::io::Result<()> {
    let _ = std::fs::remove_file(file);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(file).map(drop)
}

/// Give the whole file at `partial` the name `output`. Unless `replace`, a
/// file that is there stays, also one that came a moment ago.
fn put_in_place(partial: &Path, output: &Path, replace: bool) -> Result<(), String> {
    let mut held = false;
    if !replace {
        let taken = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output);
        match taken {
            Ok(_) => held = true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(format!(
                    "{} was there before, and only a whole video replaces it, at its stop",
                    output.display()
                ));
            }
            Err(e) => return Err(format!("cannot write {}: {e}", output.display())),
        }
    } else if let Ok(old) = std::fs::metadata(output) {
        std::fs::set_permissions(partial, old.permissions())
            .map_err(|e| format!("cannot write {}: {e}", output.display()))?;
    }
    std::fs::rename(partial, output).map_err(|e| {
        if held {
            let _ = std::fs::remove_file(output);
        }
        format!("cannot write {}: {e}", output.display())
    })
}

/// `text` as arguments.
fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

/// A path ffmpeg reads as a file whatever is in it (`a:b.mp4` is not a
/// protocol, `-x.mp4` is not an option).
fn file_arg(path: &Path) -> String {
    format!("file:{}", path.display())
}

/// `-fps_mode` came with ffmpeg 5.1, which began to refuse `-vsync` later.
/// A build with no version number is a recent one.
fn fps_mode_option(banner: &str) -> &'static str {
    let version = banner
        .split_whitespace()
        .skip_while(|word| *word != "version")
        .nth(1)
        .unwrap_or_default()
        .trim_start_matches('n');
    let mut numbers = version.split(|c: char| !c.is_ascii_digit());
    let mut next = || numbers.next().and_then(|n| n.parse::<u32>().ok());
    match (next(), next()) {
        (Some(major), minor) if (major, minor.unwrap_or(0)) < (5, 1) => "-vsync",
        _ => "-fps_mode",
    }
}

fn read_lines(
    stream: impl AsyncRead + Unpin + Send + 'static,
    mut take: impl FnMut(&str) + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut lines = BufReader::new(stream).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            take(&line);
        }
    })
}

/// The pictures encoded so far, from a line of `-progress` (twice a second
/// and once at the end).
fn progress_pictures(line: &str) -> Option<u64> {
    let (key, value) = line.split_once('=')?;
    (key.trim() == "frame")
        .then(|| value.trim().parse().ok())
        .flatten()
}

/// What a file holds, from the lines of the `framecrc` format:
/// `stream, dts, pts, duration, bytes, checksum` in units of `#tb`.
#[derive(Debug, Clone, Copy, Default)]
struct Content {
    pictures: u64,
    /// Where the last picture ends.
    end: u64,
    /// One unit of time, in seconds.
    unit: Option<(u64, u64)>,
}

impl Content {
    fn note(&mut self, line: &str) {
        if let Some(unit) = line.strip_prefix("#tb 0:") {
            self.unit = unit
                .trim()
                .split_once('/')
                .and_then(|(num, den)| Some((num.parse().ok()?, den.parse().ok()?)));
            return;
        }
        let mut fields = line.split(',').map(str::trim);
        if fields.next() != Some("0") {
            return;
        }
        let mut number = || fields.next().and_then(|field| field.parse::<u64>().ok());
        if let (Some(_), Some(at), Some(long)) = (number(), number(), number()) {
            self.pictures += 1;
            self.end = self.end.max(at + long);
        }
    }

    fn filmed(&self, file: &std::fs::Metadata) -> Filmed {
        Filmed {
            frames: self.pictures,
            duration_ms: self.length_ms(),
            size_bytes: file.len(),
            modified_ms: modified_ms(file),
        }
    }

    fn length_ms(&self) -> u64 {
        match self.unit {
            Some((num, den)) if den > 0 => self.end * num * 1_000 / den,
            _ => 0,
        }
    }
}

/// Why an ffmpeg did not end well.
struct Failure {
    why: String,
    /// It ended by itself, with a code: that is its answer about the file.
    /// Not when it was ended, by us or by the machine.
    answered: bool,
}

/// An ffmpeg process and what it says.
struct Running {
    child: Child,
    last_words: Arc<Mutex<VecDeque<String>>>,
    readers: Vec<tokio::task::JoinHandle<()>>,
}

impl Running {
    /// Wait for it to end by itself, at most `budget`; then it is killed.
    /// Anything but a clean end is an error with ffmpeg's last words.
    async fn finish(mut self, budget: Duration) -> Result<(), Failure> {
        let mut answered = false;
        let ended = match tokio::time::timeout(budget, self.child.wait()).await {
            Ok(Ok(status)) if status.success() => None,
            Ok(Ok(status)) => {
                answered = status.code().is_some();
                Some(format!("ffmpeg failed ({status})"))
            }
            Ok(Err(e)) => Some(format!("ffmpeg was lost: {e}")),
            Err(_) => {
                let _ = tokio::time::timeout(KILL_LIMIT, self.child.kill()).await;
                Some(format!(
                    "ffmpeg did not finish in {} s and was ended",
                    budget.as_secs()
                ))
            }
        };
        // Its pipes are closed: the readers end with what is left in them.
        for reader in self.readers {
            let _ = tokio::time::timeout(Duration::from_secs(2), reader).await;
        }
        let Some(mut why) = ended else {
            return Ok(());
        };
        let said = self
            .last_words
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join("; ");
        if !said.is_empty() {
            let from = said.chars().count().saturating_sub(LAST_WORDS_CHARS);
            why.push_str(": ");
            why.extend(said.chars().skip(from));
        }
        Err(Failure { why, answered })
    }
}

/// The ffmpeg a recording feeds.
pub struct Encoding(Running);

impl Encoding {
    pub fn pid(&self) -> Option<u32> {
        self.0.child.id()
    }

    /// Its input ended: let it encode what it still holds.
    pub async fn finish(self, budget: Duration) -> Result<(), String> {
        self.0.finish(budget).await.map_err(|failure| failure.why)
    }

    /// It stopped taking pictures before the recording was over: why.
    pub async fn broken(self) -> String {
        match self.0.finish(BROKEN_GRACE).await {
            Err(failure) => failure.why,
            Ok(()) => "ffmpeg ended before the recording did".to_string(),
        }
    }
}

/// How long ffmpeg may take to finish with `left` pictures to encode.
pub fn finish_budget(left: u64) -> Duration {
    let left = u32::try_from(left).unwrap_or(FINISH_PICTURES);
    FINISH_BASE + FINISH_PER_PICTURE * left.min(FINISH_PICTURES)
}

/// The input of an encoding ffmpeg. Dropping it ends the film.
pub struct Feed {
    stdin: ChildStdin,
    head: Option<Vec<u8>>,
}

impl Film for Feed {
    async fn put(&mut self, slot: u64, picture: &[u8]) -> std::io::Result<()> {
        if let Some(head) = self.head.take() {
            self.stdin.write_all(&head).await?;
        }
        self.stdin
            .write_all(&matroska::before_picture(slot_ms(slot), picture.len()))
            .await?;
        self.stdin.write_all(picture).await
    }
}

/// The least Matroska that carries JPEGs with their times. A pipe of bare
/// JPEGs, which ffmpeg also reads, has no times: each would last one slot,
/// and a slot left out would shorten the film.
mod matroska {
    use super::{RATE, Size};

    /// A length in as many bytes as it needs.
    fn length(n: usize) -> Vec<u8> {
        let n = n as u64;
        let bytes = (1..=8)
            .find(|bytes| n < (1 << (7 * bytes)) - 1)
            .unwrap_or(8);
        let marked = n | 1 << (7 * bytes);
        marked.to_be_bytes()[8 - bytes..].to_vec()
    }

    fn element(id: &[u8], body: &[u8]) -> Vec<u8> {
        [id, &length(body.len()), body].concat()
    }

    fn number(id: &[u8], n: u64) -> Vec<u8> {
        let used = (8 - n.leading_zeros() as usize / 8).max(1);
        element(id, &n.to_be_bytes()[8 - used..])
    }

    /// Everything before the first picture: one track of JPEGs, times in
    /// milliseconds, in a segment with no announced end.
    pub fn head(size: Size) -> Vec<u8> {
        let ebml = [
            number(&[0x42, 0x86], 1),
            number(&[0x42, 0xF7], 1),
            number(&[0x42, 0xF2], 4),
            number(&[0x42, 0xF3], 8),
            element(&[0x42, 0x82], b"matroska"),
            number(&[0x42, 0x87], 2),
            number(&[0x42, 0x85], 2),
        ]
        .concat();
        let info = [
            number(&[0x2A, 0xD7, 0xB1], 1_000_000),
            element(&[0x4D, 0x80], b"iii browser"),
            element(&[0x57, 0x41], b"iii browser"),
        ]
        .concat();
        let video = [
            number(&[0xB0], size.width.into()),
            number(&[0xBA], size.height.into()),
        ]
        .concat();
        let track = [
            number(&[0xD7], 1),
            number(&[0x73, 0xC5], 1),
            number(&[0x83], 1),
            number(&[0x9C], 0),
            element(&[0x86], b"V_MJPEG"),
            number(&[0x23, 0xE3, 0x83], 1_000_000_000_u64.div_ceil(RATE)),
            element(&[0xE0], &video),
        ]
        .concat();
        [
            element(&[0x1A, 0x45, 0xDF, 0xA3], &ebml),
            vec![0x18, 0x53, 0x80, 0x67],
            vec![0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
            element(&[0x15, 0x49, 0xA9, 0x66], &info),
            element(&[0x16, 0x54, 0xAE, 0x6B], &element(&[0xAE], &track)),
        ]
        .concat()
    }

    /// What precedes a picture's own bytes: a cluster of its own, at its
    /// time.
    pub fn before_picture(at_ms: u64, bytes: usize) -> Vec<u8> {
        // Track 1, no offset from the cluster's time, a key picture.
        const BLOCK: [u8; 4] = [0x81, 0x00, 0x00, 0x80];
        let time = number(&[0xE7], at_ms);
        let block = [&[0xA3][..], &length(BLOCK.len() + bytes), &BLOCK].concat();
        [
            &[0x1F, 0x43, 0xB6, 0x75][..],
            &length(time.len() + block.len() + bytes),
            &time,
            &block,
        ]
        .concat()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn lengths_take_the_bytes_they_need() {
            assert_eq!(length(0), [0x80]);
            assert_eq!(length(126), [0xFE]);
            // 127 in one byte would read as "no announced end".
            assert_eq!(length(127), [0x40, 0x7F]);
            assert_eq!(length(16_382), [0x7F, 0xFE]);
            assert_eq!(length(16_383), [0x20, 0x3F, 0xFF]);
        }

        #[test]
        fn a_picture_sits_whole_in_its_cluster() {
            let before = before_picture(133, 300);
            assert_eq!(before[..4], [0x1F, 0x43, 0xB6, 0x75]);
            // Two bytes of length: everything after them is the cluster.
            let announced = (usize::from(before[4] & 0x3F) << 8) | usize::from(before[5]);
            assert_eq!(announced, before.len() - 6 + 300);
            assert_eq!(before[6..9], [0xE7, 0x81, 133]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_format_is_the_one_named_else_the_paths_else_mp4() {
        let choose = |asked, path: Option<&str>| Format::choose(asked, path.map(Path::new));
        assert_eq!(choose(None, None), Ok(Format::Mp4));
        assert_eq!(choose(Some("WebM"), None), Ok(Format::Webm));
        assert_eq!(choose(None, Some("/tmp/a.webm")), Ok(Format::Webm));
        assert_eq!(choose(None, Some("/tmp/a.MP4")), Ok(Format::Mp4));
        assert_eq!(choose(Some("mp4"), Some("/tmp/a.mp4")), Ok(Format::Mp4));
        assert!(choose(Some("gif"), None).unwrap_err().contains("gif"));
        // What to pass instead is in the error, and is right.
        for (asked, path, instead, other) in [
            (Some("mp4"), "/tmp/a.webm", "/tmp/a.mp4", Some("webm")),
            (Some("webm"), "/tmp/a.mp4", "/tmp/a.webm", Some("mp4")),
            (Some("mp4"), "/tmp/a", "/tmp/a.mp4", None),
            (None, "/tmp/a.gif", "/tmp/a.mp4", None),
        ] {
            let error = choose(asked, Some(path)).unwrap_err();
            assert!(error.contains("does not end in"), "{error}");
            assert!(error.contains(&format!("pass '{instead}'")), "{error}");
            assert!(choose(asked, Some(instead)).is_ok());
            assert_eq!(error.contains("`format: "), other.is_some(), "{error}");
            if let Some(other) = other {
                assert!(error.contains(&format!("\"{other}\"")), "{error}");
                assert!(choose(Some(other), Some(path)).is_ok());
            }
        }
    }

    #[test]
    fn a_film_has_the_first_pictures_size_and_even_sides() {
        let of = |first: (u32, u32), css: (u32, u32)| {
            let film = Size::of_film(Size::new(first.0, first.1), Size::new(css.0, css.1));
            (film.width, film.height)
        };
        assert_eq!(of((390, 844), (390, 844)), (390, 844));
        assert_eq!(of((780, 1688), (390, 844)), (780, 1688));
        assert_eq!(of((1170, 2532), (390, 844)), (887, 1920));
        assert_eq!(of((2560, 1600), (1280, 800)), (1920, 1200));
        // A page larger than the limit keeps its own size.
        assert_eq!(of((2560, 1440), (2560, 1440)), (2560, 1440));
        assert_eq!(Size::new(1281, 801).even(), Size::new(1282, 802));
        assert_eq!(Size::new(1280, 800).even(), Size::new(1280, 800));
    }

    #[test]
    fn the_wait_grows_with_what_is_left() {
        assert_eq!(finish_budget(0), Duration::from_secs(10));
        assert_eq!(finish_budget(40), Duration::from_secs(20));
        assert_eq!(finish_budget(u64::MAX), Duration::from_secs(110));
    }

    #[test]
    fn the_fps_mode_option_follows_the_version() {
        let option = |version: &str| {
            fps_mode_option(&format!("ffmpeg version {version} Copyright (c) 2000-2025"))
        };
        assert_eq!(option("4.4.2-0ubuntu0.22.04.1"), "-vsync");
        assert_eq!(option("5.0"), "-vsync");
        assert_eq!(option("5.1.6-0+deb12u1"), "-fps_mode");
        assert_eq!(option("8.0.1-3ubuntu2"), "-fps_mode");
        assert_eq!(option("n7.1"), "-fps_mode");
        assert_eq!(option("N-118000-gabcdef"), "-fps_mode");
        assert_eq!(fps_mode_option(""), "-fps_mode");
    }

    #[test]
    fn a_path_is_always_a_file_to_ffmpeg() {
        assert_eq!(file_arg(Path::new("/tmp/-a:b.mp4")), "file:/tmp/-a:b.mp4");
    }

    #[test]
    fn ffmpegs_count_is_read_from_its_progress() {
        assert_eq!(progress_pictures("frame=42"), Some(42));
        assert_eq!(progress_pictures("frame=   7 "), Some(7));
        assert_eq!(progress_pictures("out_time_us=2799000"), None);
        assert_eq!(progress_pictures("progress=end"), None);
    }

    #[test]
    fn a_files_content_is_read_from_its_packets() {
        let mut content = Content::default();
        for line in [
            "#extradata 0:       50, 0x5ef30f43",
            "#tb 0: 1/1000",
            "#codec_id 0: h264",
            "0,          0,          0,       66,     1248, 0x5b90bc7a",
            "0,       4933,       4933,       66,       42, 0x9c920553, F=0x0",
        ] {
            content.note(line);
        }
        assert_eq!((content.pictures, content.length_ms()), (2, 4_999));
        assert_eq!(Content::default().length_ms(), 0);
    }
}
