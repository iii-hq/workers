//! Recordings for real: pictures drawn here go through the recorder and the
//! ffmpeg of the machine, and ffprobe measures the video that comes out. No
//! engine and no browser are needed; without ffmpeg each test says so and
//! returns.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use browser::config::WorkerConfig;
use browser::events::{Emitter, EventKind, EventSink};
use browser::recorder::encoder::{Ffmpeg, Format};
use browser::recorder::keep::{Storage, keep};
use browser::recorder::library::{Library, MAX_READ_BYTES, RecordingInfo, RecordingState};
use browser::recorder::{Plan, Recording, check_path};
use browser::session::LatestFrame;
use chromiumoxide::cdp::browser_protocol::page::{EventScreencastFrame, ScreencastFrameMetadata};
use futures::future::BoxFuture;
use iii_sdk::errors::Error;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::watch;
use tokio::time::{Instant, sleep};

#[path = "support/required.rs"]
mod required;

/// A picture's colours: the page, and the bar that moves over it.
const PAGE: [u8; 3] = [51, 102, 204];
const BAR: [u8; 3] = [230, 230, 60];

/// The machine's ffmpeg, or None (said on stderr) to skip the test.
async fn ffmpeg() -> Option<Ffmpeg> {
    let found = required::required(Ffmpeg::find().await.ok(), "`ffmpeg` on PATH");
    if found.is_none() {
        eprintln!("skipping: ffmpeg not available");
    }
    found
}

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let name = format!("browser-recording-{}", uuid::Uuid::new_v4().simple());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Keeps the `change` of every recording event.
#[derive(Default)]
struct Changes(Mutex<Vec<String>>);

#[async_trait]
impl EventSink for Changes {
    fn is_observed(&self, kind: EventKind, _session_id: &str) -> bool {
        kind == EventKind::RecordingChanged
    }

    async fn call(&self, _kind: EventKind, event: Value) {
        let change = event["change"].as_str().unwrap().to_string();
        self.0.lock().unwrap().push(change);
    }
}

fn library_with(dir: &Dir, config: WorkerConfig) -> (Arc<Library>, Arc<Changes>) {
    let changes = Arc::new(Changes::default());
    let emitter = Arc::new(Emitter::new(changes.clone()));
    (
        Library::open(&dir.0, config.into_shared(), emitter),
        changes,
    )
}

fn library(dir: &Dir) -> Arc<Library> {
    library_with(dir, WorkerConfig::default()).0
}

/// The page as the screencast shows it: `css` in CSS pixels, drawn at
/// `density` pixels each, with a bar whose place tells one picture from the
/// next.
fn picture(css: (u32, u32), density: u32, n: u32) -> Vec<u8> {
    let (width, height) = (css.0 * density, css.1 * density);
    let bar = n * 7 % height;
    let image = image::RgbImage::from_fn(width, height, |_, y| {
        image::Rgb(if y.abs_diff(bar) < 6 { BAR } else { PAGE })
    });
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 70)
        .encode_image(&image)
        .unwrap();
    jpeg
}

/// Enough pictures for a page in motion. Drawn before the recording begins:
/// a debug build takes a while over each.
fn motion(css: (u32, u32)) -> Vec<Vec<u8>> {
    let drawing: Vec<_> = (1..=8)
        .map(|n| std::thread::spawn(move || picture(css, 1, n * 9)))
        .collect();
    drawing.into_iter().map(|one| one.join().unwrap()).collect()
}

/// A tab's channel of frames, as `Session` keeps it.
struct Page {
    frames: watch::Sender<Option<LatestFrame>>,
}

impl Page {
    fn new(css: (u32, u32)) -> Self {
        let page = Self {
            frames: watch::channel(None).0,
        };
        page.send(css, &picture(css, 1, 0), 1);
        page
    }

    fn send(&self, css: (u32, u32), jpeg: &[u8], seq: u64) {
        let frame = EventScreencastFrame {
            data: STANDARD.encode(jpeg).into(),
            metadata: ScreencastFrameMetadata {
                offset_top: 0.0,
                page_scale_factor: 1.0,
                device_width: f64::from(css.0),
                device_height: f64::from(css.1),
                scroll_offset_x: 0.0,
                scroll_offset_y: 0.0,
                timestamp: None,
            },
            session_id: 0,
        };
        self.frames.send_replace(Some(LatestFrame {
            frame: Arc::new(frame),
            seq,
            timestamp: 0,
        }));
    }

    /// Show `pictures` 30 times a second for `long`, as a page that scrolls
    /// does.
    async fn scroll(&self, css: (u32, u32), pictures: &[Vec<u8>], long: Duration) {
        let began = Instant::now();
        let mut ticks = tokio::time::interval(Duration::from_millis(33));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        for (seq, jpeg) in (2..).zip(pictures.iter().cycle()) {
            ticks.tick().await;
            if began.elapsed() >= long {
                return;
            }
            self.send(css, jpeg, seq);
        }
    }
}

fn plan(format: Format, path: Option<PathBuf>) -> Plan {
    Plan {
        session_id: "b1".to_string(),
        format,
        path,
        title: "Orders".to_string(),
        url: "http://localhost:3000/orders".to_string(),
        incognito: false,
        requested_by: None,
    }
}

async fn start(library: &Arc<Library>, ffmpeg: &Ffmpeg, plan: Plan, page: &Page) -> Recording {
    Recording::start(
        library.clone(),
        ffmpeg.clone(),
        plan,
        page.frames.subscribe(),
        Box::pin(async {}),
    )
    .await
    .expect("the recording starts")
}

/// What ffprobe finds in a file.
#[derive(Debug)]
struct Probe {
    size: (u32, u32),
    frames: u64,
    seconds: f64,
}

fn probe(path: &str) -> Probe {
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-count_frames", "-show_entries"])
        .args(["stream=width,height,nb_read_frames:format=duration"])
        .args(["-of", "json", path])
        .output()
        .expect("ffprobe runs");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success() && said.is_empty(), "{path}: {said}");
    let found: Value = serde_json::from_slice(&output.stdout).unwrap();
    let stream = &found["streams"][0];
    let side = |name: &str| stream[name].as_u64().unwrap() as u32;
    Probe {
        size: (side("width"), side("height")),
        frames: stream["nb_read_frames"].as_str().unwrap().parse().unwrap(),
        seconds: found["format"]["duration"]
            .as_str()
            .unwrap_or_else(|| panic!("{path} has no length"))
            .parse()
            .unwrap(),
    }
}

/// The video is what the worker says it is.
fn assert_true_to(info: &RecordingInfo) -> Probe {
    let probe = probe(&info.path);
    assert_eq!(probe.frames, info.frames, "pictures in the file");
    assert_eq!(probe.size, (info.width, info.height));
    assert!(
        (probe.seconds - info.duration_ms as f64 / 1_000.0).abs() < 0.01,
        "{} s in the file, {} ms told",
        probe.seconds,
        info.duration_ms
    );
    let on_disk = std::fs::metadata(&info.path).unwrap().len();
    assert_eq!(on_disk, info.size_bytes);
    probe
}

/// As long as it really took, whatever the machine was doing.
fn assert_lasts(probe: &Probe, took: Duration) {
    let off = probe.seconds - took.as_secs_f64();
    assert!(off.abs() <= 0.5, "{took:?} became {probe:?}");
}

/// The colour at `(x, y)`, `at` seconds into the video.
fn colour(path: &str, at: f64, x: u32, y: u32) -> [u8; 3] {
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-ss", &at.to_string(), "-i", path])
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24"])
        .args(["-vf", &format!("crop=2:2:{x}:{y}"), "-"])
        .output()
        .unwrap();
    output.stdout[..3].try_into().expect("a pixel")
}

fn close(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 12)
}

async fn lasts_five_seconds(format: Format, moving: bool) {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = library(&dir);
    let css = (1280, 800);
    let page = Page::new(css);
    let pictures = motion(css);
    let recording = start(&library, &ffmpeg, plan(format, None), &page).await;
    let began = Instant::now();
    if moving {
        page.scroll(css, &pictures, Duration::from_secs(5)).await;
    } else {
        sleep(Duration::from_secs(5)).await;
    }
    let took = began.elapsed();
    let info = recording.stop().await.expect("a whole video");
    assert_eq!(info.state, RecordingState::Ready);
    let probe = assert_true_to(&info);
    assert_lasts(&probe, took);
    // On an idle machine 76; a busy one may leave repeated ones out.
    assert!(probe.frames > 20, "{probe:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moving_page_lasts_as_long_as_it_did_in_mp4() {
    lasts_five_seconds(Format::Mp4, true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moving_page_lasts_as_long_as_it_did_in_webm() {
    lasts_five_seconds(Format::Webm, true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_still_page_lasts_as_long_as_it_did_in_mp4() {
    lasts_five_seconds(Format::Mp4, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_still_page_lasts_as_long_as_it_did_in_webm() {
    lasts_five_seconds(Format::Webm, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_encoder_that_stands_still_costs_pictures_and_no_time() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = library(&dir);
    let css = (1280, 800);
    let page = Page::new(css);
    let pictures = motion(css);
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    let began = Instant::now();
    let pid = recording.ffmpeg_pid.expect("a process") as i32;
    let stall = async {
        sleep(Duration::from_millis(1_000)).await;
        // SAFETY: plain libc calls on the pid of the ffmpeg started above,
        // which is running.
        unsafe { libc::kill(pid, libc::SIGSTOP) };
        sleep(Duration::from_millis(3_000)).await;
        unsafe { libc::kill(pid, libc::SIGCONT) };
    };
    tokio::join!(stall, page.scroll(css, &pictures, Duration::from_secs(6)));
    let took = began.elapsed();
    let info = recording.stop().await.expect("a whole video");
    let probe = assert_true_to(&info);
    assert_lasts(&probe, took);
    assert!(probe.frames < 80, "nothing was left out: {probe:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resized_or_sharper_page_fits_into_the_first_size() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    for format in [Format::Mp4, Format::Webm] {
        let dir = Dir::new();
        let library = library(&dir);
        // Odd sides: H.264 takes even ones only.
        let page = Page::new((1281, 801));
        let sharper = picture((1281, 801), 2, 1);
        let phone = picture((390, 844), 2, 2);
        let recording = start(&library, &ffmpeg, plan(format, None), &page).await;
        let began = Instant::now();
        sleep(Duration::from_millis(1_500)).await;
        // The same page at twice the density: a phone began to watch.
        page.send((1281, 801), &sharper, 2);
        sleep(Duration::from_millis(1_500)).await;
        // The phone gave the tab its own shape.
        page.send((390, 844), &phone, 3);
        sleep(Duration::from_millis(1_500)).await;
        let took = began.elapsed();
        let info = recording.stop().await.expect("a whole video");
        let probe = assert_true_to(&info);
        assert_eq!(probe.size, (1282, 802), "{format:?}");
        assert_lasts(&probe, took);
        for at in [0.5, 2.2] {
            for x in [4, 640, 1_270] {
                let found = colour(&info.path, at, x, 400);
                assert!(close(found, PAGE), "{format:?} {at} s, x {x}: {found:?}");
            }
        }
        // 390x844 in 801 of height is 370 wide, in the middle.
        for (x, expected) in [
            (200, [0, 0, 0]),
            (440, [0, 0, 0]),
            (470, PAGE),
            (640, PAGE),
            (810, PAGE),
            (840, [0, 0, 0]),
        ] {
            let found = colour(&info.path, 4.0, x, 400);
            assert!(close(found, expected), "{format:?} x {x}: {found:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_mp4_starts_with_its_index() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = library(&dir);
    let page = Page::new((390, 844));
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    sleep(Duration::from_millis(500)).await;
    let info = recording.stop().await.unwrap();
    let bytes = std::fs::read(&info.path).unwrap();
    let find = |name: &[u8]| bytes.windows(4).position(|w| w == name).unwrap();
    assert!(find(b"moov") < find(b"mdat"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_killed_ffmpeg_is_an_error_and_what_it_wrote_is_kept() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let (library, changes) = library_with(&dir, WorkerConfig::default());
    let page = Page::new((640, 480));
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    let id = recording.info.recording_id.clone();
    sleep(Duration::from_secs(4)).await;
    let pid = recording.ffmpeg_pid.expect("a process") as i32;
    // SAFETY: a plain libc call on the pid of the ffmpeg started above.
    unsafe { libc::kill(pid, libc::SIGKILL) };
    // It ends by itself: nobody has to stop it for the tab to be let go.
    let mut waited = 0;
    while !recording.over() && waited < 100 {
        sleep(Duration::from_millis(100)).await;
        waited += 1;
    }
    assert!(recording.over());
    let error = recording.stop().await.unwrap_err();
    assert!(error.contains("ffmpeg failed (signal: 9"), "{error}");
    assert!(error.contains(&id), "{error}");
    let info = library.get(&id).unwrap();
    assert_eq!(info.state, RecordingState::Recovered);
    let probe = assert_true_to(&info);
    assert!((1.0..=4.5).contains(&probe.seconds), "{probe:?}");
    assert_eq!(*changes.0.lock().unwrap(), ["started", "finished"]);
}

/// An `ffmpeg` that names the encoders and then does what `script` says.
#[cfg(unix)]
async fn false_ffmpeg(dir: &Dir, script: &str) -> Ffmpeg {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.0.join("ffmpeg");
    let mut file = std::fs::File::create(&path).unwrap();
    write!(
        file,
        "#!/bin/sh\nif [ \"$1\" = -encoders ]; then echo libx264 libvpx-vp9; exit 0; fi\n{script}\n"
    )
    .unwrap();
    drop(file);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    Ffmpeg::at(&path).await.expect("the script runs")
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_error_repeats_ffmpegs_last_words() {
    let dir = Dir::new();
    let ffmpeg = false_ffmpeg(
        &dir,
        "head -c 2000 >/dev/null; echo 'av_interleaved_write_frame(): No space left on device' >&2; exit 228",
    )
    .await;
    let (library, changes) = library_with(&dir, WorkerConfig::default());
    let page = Page::new((640, 480));
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    sleep(Duration::from_millis(500)).await;
    let error = recording.stop().await.unwrap_err();
    assert!(error.contains("No space left on device"), "{error}");
    assert!(error.contains("nothing was kept"), "{error}");
    assert!(library.list(None).is_empty());
    let left: Vec<_> = std::fs::read_dir(library.dir()).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(*changes.0.lock().unwrap(), ["started", "failed"]);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_ffmpeg_that_makes_no_file_is_an_error() {
    let dir = Dir::new();
    let ffmpeg = false_ffmpeg(&dir, "cat >/dev/null; exit 0").await;
    let library = library(&dir);
    let page = Page::new((640, 480));
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    let error = recording.stop().await.unwrap_err();
    assert!(error.contains("ffmpeg wrote nothing"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_callers_own_path_gets_the_video_and_only_the_record_is_ours() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = library(&dir);
    let page = Page::new((640, 480));
    let path = dir.0.join("mine.webm");
    std::fs::write(&path, "an older take").unwrap();
    let recording = start(
        &library,
        &ffmpeg,
        plan(Format::Webm, Some(path.clone())),
        &page,
    )
    .await;
    sleep(Duration::from_millis(500)).await;
    let id = recording.info.recording_id.clone();
    assert_eq!(std::fs::read(&path).unwrap(), b"an older take");
    let info = recording.stop().await.unwrap();
    assert_eq!(info.path, path.display().to_string());
    assert!(!info.in_worker);
    assert!(info.expires_ms.is_none());
    assert_true_to(&info);
    assert!(!library.own_path(&id, Format::Webm).exists());

    // Something else at that path is not the recording.
    let video = std::fs::read(&path).unwrap();
    std::fs::write(&path, "a secret").unwrap();
    assert!(library.get(&id).unwrap().missing);
    let error = library.read(&id, 0, 100).unwrap_err();
    assert!(error.contains("no longer at"), "{error}");
    std::fs::write(&path, &video).unwrap();
    #[cfg(unix)]
    {
        let moved = dir.0.join("moved.webm");
        std::fs::rename(&path, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &path).unwrap();
        assert!(library.read(&id, 0, 100).is_err(), "a link is not followed");
        std::fs::remove_file(&path).unwrap();
        std::fs::rename(&moved, &path).unwrap();
    }

    assert!(!library.delete(&id).await.unwrap(), "the video stays");
    assert_eq!(std::fs::read(&path).unwrap(), video);
    assert!(library.list(None).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_video_that_cannot_go_where_it_was_asked_stays_in_the_worker() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = library(&dir);
    let page = Page::new((640, 480));
    let folder = dir.0.join("gone");
    std::fs::create_dir(&folder).unwrap();
    let asked = plan(Format::Mp4, Some(folder.join("take.mp4")));
    let recording = start(&library, &ffmpeg, asked, &page).await;
    sleep(Duration::from_millis(500)).await;
    std::fs::remove_dir(&folder).unwrap();
    let error = recording.stop().await.unwrap_err();
    assert!(error.contains("No such file or directory"), "{error}");
    let info = library.list(None).remove(0);
    assert!(info.in_worker);
    assert_eq!(info.state, RecordingState::Recovered);
    assert_true_to(&info);
}

#[test]
fn a_wrong_path_is_refused_before_anything_is_recorded() {
    let dir = Dir::new();
    let library = library(&dir);
    library.create_dir().unwrap();
    let refused = |path: PathBuf| check_path(&path.display().to_string(), &library).unwrap_err();
    assert!(refused("rel.mp4".into()).contains("not absolute"));
    let nowhere = refused(dir.0.join("nowhere/a.mp4"));
    assert!(nowhere.contains("cannot be used"), "{nowhere}");
    assert!(refused(dir.0.clone()).contains("is a folder"));
    for ours in ["recordings/a.mp4", "recordings/../recordings/a.mp4"] {
        assert!(refused(dir.0.join(ours)).contains("keeps its own"));
    }
    let good = dir.0.join("a.mp4");
    let checked = check_path(&good.display().to_string(), &library);
    assert_eq!(checked, Ok(good));
    let left: Vec<_> = std::fs::read_dir(&dir.0).unwrap().collect();
    assert_eq!(left.len(), 1, "the check leaves nothing behind: {left:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_library_lists_reads_and_deletes_by_id() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let (library, changes) = library_with(&dir, WorkerConfig::default());
    let page = Page::new((640, 480));
    let mut asked = plan(Format::Mp4, None);
    asked.requested_by = Some("Studio".to_string());
    let recording = start(&library, &ffmpeg, asked, &page).await;
    let id = recording.info.recording_id.clone();
    sleep(Duration::from_millis(1_500)).await;

    let now = library.list(Some("b1")).remove(0);
    assert_eq!(now.state, RecordingState::Recording);
    assert!((1_400..4_000).contains(&now.duration_ms), "{now:?}");
    assert!(library.list(Some("b2")).is_empty());
    for error in [
        library.read(&id, 0, 1).unwrap_err(),
        library.delete(&id).await.unwrap_err(),
    ] {
        assert!(error.contains("still being recorded"), "{error}");
    }

    let info = recording.stop().await.unwrap();
    let shown = library.get(&id).unwrap();
    assert_eq!(shown.title.as_deref(), Some("Orders"));
    assert_eq!(shown.url.as_deref(), Some("http://localhost:3000/orders"));
    assert_eq!(shown.requested_by.as_deref(), Some("Studio"));
    let week = 7 * 24 * 60 * 60 * 1_000;
    assert_eq!(shown.expires_ms, Some(shown.ended_ms.unwrap() + week));
    assert!(Path::new(&info.path).starts_with(library.dir()));

    // The player's way through a file, in ranges.
    let whole = std::fs::read(&info.path).unwrap();
    let mut read = Vec::new();
    while (read.len() as u64) < info.size_bytes {
        let part = library.read(&id, read.len() as u64, 1_000).unwrap();
        assert!((1..=1_000).contains(&part.len()));
        read.extend(part);
    }
    assert_eq!(read, whole);
    assert!(library.read(&id, info.size_bytes, 10).unwrap().is_empty());
    assert!(library.read(&id, u64::MAX >> 1, 10).unwrap().is_empty());
    let most = library.read(&id, 0, u64::MAX).unwrap();
    assert_eq!(most.len() as u64, MAX_READ_BYTES.min(info.size_bytes));
    let still = image::load_from_memory(&library.poster(&id).unwrap()).unwrap();
    assert_eq!((still.width(), still.height()), (640, 480));

    // An id is a name, never a way to a file.
    for name in ["../tabs", "/etc/hostname", "", "."] {
        assert!(library.get(name).unwrap_err().contains("no recording"));
        assert!(library.delete(name).await.is_err());
    }

    // Another worker over the same folder finds it whole.
    let again = Library::open(
        &dir.0,
        WorkerConfig::default().into_shared(),
        Arc::new(Emitter::new(Arc::new(Changes::default()))),
    );
    assert_eq!(again.get(&id).unwrap(), shown);

    assert!(library.delete(&id).await.unwrap());
    let left: Vec<_> = std::fs::read_dir(library.dir()).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(
        *changes.0.lock().unwrap(),
        ["started", "finished", "deleted"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_incognito_tab_leaves_the_video_and_nothing_about_the_page() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = library(&dir);
    let page = Page::new((640, 480));
    let asked = Plan {
        incognito: true,
        ..plan(Format::Mp4, None)
    };
    let recording = start(&library, &ffmpeg, asked, &page).await;
    sleep(Duration::from_millis(700)).await;
    let info = recording.stop().await.unwrap();
    assert!(info.incognito && info.title.is_none() && info.url.is_none());
    assert!(!info.has_poster);
    let mut names: Vec<String> = std::fs::read_dir(library.dir())
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let id = &info.recording_id;
    assert_eq!(names, [format!("{id}.json"), format!("{id}.mp4")]);
    let record = std::fs::read_to_string(library.dir().join(&names[0])).unwrap();
    assert!(!record.contains("Orders") && !record.contains("localhost"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_film_a_crash_cut_is_finished_at_the_next_start() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let first = library(&dir);
    let page = Page::new((640, 480));
    let recording = start(&first, &ffmpeg, plan(Format::Mp4, None), &page).await;
    let id = recording.info.recording_id.clone();
    sleep(Duration::from_secs(4)).await;

    // What a crash leaves at this moment, in the folder of a new worker.
    let after = Dir::new();
    let (next, changes) = {
        let folder = after.0.join("recordings");
        std::fs::create_dir(&folder).unwrap();
        for file in std::fs::read_dir(first.dir()).unwrap() {
            let from = file.unwrap().path();
            std::fs::copy(&from, folder.join(from.file_name().unwrap())).unwrap();
        }
        let record = folder.join(format!("{id}.json"));
        // And one that had written nothing a player can use.
        let hopeless = std::fs::read_to_string(&record)
            .unwrap()
            .replace(&id, "rec-hopeless");
        std::fs::write(folder.join("rec-hopeless.json"), hopeless).unwrap();
        std::fs::write(folder.join("rec-hopeless.part.mkv"), b"\x1a\x45\xdf\xa3").unwrap();
        library_with(&after, WorkerConfig::default())
    };
    assert!(next.list(None).is_empty(), "not shown before it is whole");
    assert!(next.get(&id).is_err());
    next.spawn_keeper();
    let mut waited = 0;
    while changes.0.lock().unwrap().len() < 2 && waited < 300 {
        sleep(Duration::from_millis(100)).await;
        waited += 1;
    }
    let list = next.list(None);
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(list[0].recording_id, id);
    assert_eq!(list[0].state, RecordingState::Recovered);
    assert!(list[0].note.as_ref().unwrap().contains("worker ended"));
    let probe = assert_true_to(&list[0]);
    assert!((1.0..=4.5).contains(&probe.seconds), "{probe:?}");
    let left = std::fs::read_dir(next.dir()).unwrap().count();
    assert_eq!(left, 3, "the video, its record and its still");

    recording
        .stop()
        .await
        .expect("the first one was never hurt");
}

/// A finished recording made by hand.
fn planted(dir: &Dir, id: &str, age_days: i64, bytes: usize) {
    let folder = dir.0.join("recordings");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{id}.mp4"));
    std::fs::write(&path, vec![0; bytes]).unwrap();
    let ended = browser::session::now_ms() - age_days * 24 * 60 * 60 * 1_000;
    let record = json!({
        "recording_id": id, "session_id": "b1", "state": "ready", "format": "mp4",
        "path": path, "in_worker": true, "width": 2, "height": 2,
        "started_ms": ended, "ended_ms": ended, "duration_ms": 0, "frames": 1,
        "size_bytes": bytes, "has_poster": false,
    });
    std::fs::write(folder.join(format!("{id}.json")), record.to_string()).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_limits_delete_what_is_old_and_then_what_is_too_much() {
    let dir = Dir::new();
    const MB: usize = 1024 * 1024;
    planted(&dir, "rec-old", 8, 10);
    planted(&dir, "rec-3", 3, MB);
    planted(&dir, "rec-2", 2, MB);
    planted(&dir, "rec-1", 1, MB);
    let config = WorkerConfig {
        recordings_max_mb: 2,
        ..WorkerConfig::default()
    };
    let (library, changes) = library_with(&dir, config);
    library.spawn_keeper();
    let mut waited = 0;
    while changes.0.lock().unwrap().len() < 2 && waited < 100 {
        sleep(Duration::from_millis(50)).await;
        waited += 1;
    }
    let ids: Vec<String> = library
        .list(None)
        .into_iter()
        .map(|info| info.recording_id)
        .collect();
    assert_eq!(ids, ["rec-1", "rec-2"]);
    assert_eq!(std::fs::read_dir(library.dir()).unwrap().count(), 4);
}

/// A storage worker with one bucket, holding what it is sent.
#[derive(Default)]
struct Shelf {
    absent: bool,
    refuses_at: Option<u64>,
    calls: Mutex<Vec<String>>,
    started: Mutex<Value>,
    bytes: Mutex<Vec<u8>>,
}

impl Storage for Shelf {
    fn call<'a>(&'a self, function: &'a str, input: Value) -> BoxFuture<'a, Result<Value, Error>> {
        let remote = |code: &str, message: &str| {
            Err(Error::Remote {
                code: code.to_string(),
                message: message.to_string(),
                stacktrace: None,
            })
        };
        self.calls.lock().unwrap().push(function.to_string());
        let answer = if self.absent {
            remote("function_not_found", "Function not found")
        } else {
            match function {
                "storage::listBuckets" => {
                    Ok(json!({ "buckets": [{ "name": "studio", "read_only": false }] }))
                }
                "storage::uploadStart" => {
                    *self.started.lock().unwrap() = input;
                    Ok(json!({ "upload_id": "u1", "chunk_bytes": 1_000 }))
                }
                "storage::uploadChunk" => {
                    let mut bytes = self.bytes.lock().unwrap();
                    let offset = input["offset"].as_u64().unwrap();
                    assert_eq!(offset, bytes.len() as u64);
                    if self.refuses_at.is_some_and(|at| offset >= at) {
                        remote("UPLOAD_ABORTED", "the bucket was removed")
                    } else {
                        let body = input["body_base64"].as_str().unwrap();
                        bytes.extend(STANDARD.decode(body).unwrap());
                        Ok(json!({ "received": bytes.len() }))
                    }
                }
                "storage::uploadFinish" => {
                    let hash = Sha256::digest(&*self.bytes.lock().unwrap());
                    assert_eq!(input["sha256"], STANDARD.encode(hash));
                    Ok(json!({ "uri": "iii://storage/studio/demo/x.mp4", "size": 1 }))
                }
                "storage::uploadAbort" => Ok(json!({})),
                other => panic!("unexpected call of {other}"),
            }
        };
        Box::pin(async move { answer })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recording_is_kept_in_storage_whole() {
    let dir = Dir::new();
    planted(&dir, "rec-1", 1, 0);
    planted(&dir, "rec-2", 1, 0);
    // Bytes that tell where they are, and a last chunk that is not full.
    let bytes: Vec<u8> = (0..4_321_u32).map(|n| (n % 251) as u8).collect();
    let folder = dir.0.join("recordings");
    for id in ["rec-1", "rec-2"] {
        std::fs::write(folder.join(format!("{id}.mp4")), &bytes).unwrap();
        let record = folder.join(format!("{id}.json"));
        let json = std::fs::read_to_string(&record).unwrap();
        let json = json.replace("\"size_bytes\":0", "\"size_bytes\":4321");
        std::fs::write(&record, json).unwrap();
    }
    let (library, changes) = library_with(&dir, WorkerConfig::default());

    let shelf = Shelf::default();
    let info = keep(&shelf, &library, "rec-1", None, Some("/demo/"))
        .await
        .unwrap();
    let kept = info.kept.unwrap();
    assert_eq!((&*kept.bucket, &*kept.key), ("studio", "demo/rec-1.mp4"));
    assert_eq!(kept.uri.as_deref(), Some("iii://storage/studio/demo/x.mp4"));
    assert_eq!(*shelf.bytes.lock().unwrap(), bytes);
    let started = shelf.started.lock().unwrap().clone();
    assert_eq!(started["content_type"], "video/mp4");
    assert_eq!(started["size"], 4_321);
    assert_eq!(library.get("rec-1").unwrap().kept.unwrap().bucket, "studio");
    assert_eq!(*changes.0.lock().unwrap(), ["kept"]);

    // A bucket that is named is not looked for.
    let shelf = Shelf::default();
    let named = keep(&shelf, &library, "rec-2", Some("client"), None).await;
    assert_eq!(named.unwrap().kept.unwrap().key, "recordings/rec-2.mp4");
    assert!(
        !shelf
            .calls
            .lock()
            .unwrap()
            .contains(&"storage::listBuckets".into())
    );

    // Half an upload is given up, and the recording stays as it was.
    let shelf = Shelf {
        refuses_at: Some(2_000),
        ..Shelf::default()
    };
    let error = keep(&shelf, &library, "rec-1", None, None)
        .await
        .unwrap_err();
    assert!(error.contains("the bucket was removed"), "{error}");
    let calls = shelf.calls.lock().unwrap().clone();
    assert_eq!(calls.last().unwrap(), "storage::uploadAbort");

    let shelf = Shelf {
        absent: true,
        ..Shelf::default()
    };
    let error = keep(&shelf, &library, "rec-1", None, None)
        .await
        .unwrap_err();
    assert!(error.contains("no storage worker"), "{error}");
    let error = keep(&shelf, &library, "rec-1", None, Some("../x")).await;
    assert!(error.unwrap_err().contains("not a folder"));
}
