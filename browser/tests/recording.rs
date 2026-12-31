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
use browser::field::By;
use browser::recorder::encoder::{Ffmpeg, Format, Size};
use browser::recorder::keep::{Kept, Storage, keep};
use browser::recorder::library::{Library, MAX_READ_BYTES, RecordingInfo, RecordingState};
use browser::recorder::marks::Spot;
use browser::recorder::moments::MomentKind;
use browser::recorder::starter::{StartedBy, Starter, StarterKind};
use browser::recorder::{Plan, Recording, check_path};
use browser::session::LatestFrame;
use browser::steps::{Doing, Element, Steps};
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

impl Changes {
    /// The first `count` changes, once they came: nobody waits for an event.
    async fn first(&self, count: usize) -> Vec<String> {
        wait_until(|| self.0.lock().unwrap().len() >= count).await;
        self.0.lock().unwrap().clone()
    }
}

/// Wait for something that happens by itself, at most 30 s.
async fn wait_until(done: impl Fn() -> bool) {
    let began = Instant::now();
    while !done() && began.elapsed() < Duration::from_secs(30) {
        sleep(Duration::from_millis(50)).await;
    }
}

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
            density: 1.0,
            url: String::new(),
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
        profile: None,
        requested_by: None,
        by: Starter::Person,
        started_by: StartedBy {
            kind: StarterKind::Person,
            conversation: None,
        },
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

/// When each picture shows and for how long, in seconds.
fn shown(path: &str) -> Vec<(f64, f64)> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "packet=pts_time,duration_time",
        ])
        .args(["-of", "json", path])
        .output()
        .expect("ffprobe runs");
    let found: Value = serde_json::from_slice(&output.stdout).unwrap();
    let time = |packet: &Value, name: &str| -> f64 {
        let text = packet[name].as_str();
        text.unwrap_or_else(|| panic!("{path}: a picture with no {name}"))
            .parse()
            .unwrap()
    };
    let packets = found["packets"].as_array().unwrap().iter();
    packets
        .map(|packet| (time(packet, "pts_time"), time(packet, "duration_time")))
        .collect()
}

/// The video is what the worker says it is.
fn assert_true_to(info: &RecordingInfo) -> Probe {
    let probe = probe(&info.path);
    assert_eq!(probe.frames, info.frames, "pictures in the file");
    assert_eq!(probe.size, (info.width, info.height));
    // Not `probe.seconds`: in an mp4 of exactly seven pictures with one left
    // out, ffprobe adds up times ffmpeg had to guess, and says less.
    let shown = shown(&info.path);
    let end = shown.last().map_or(0.0, |(at, long)| at + long);
    assert!(
        (end - info.duration_ms as f64 / 1_000.0).abs() < 0.01,
        "{end} s in the file: {info:?} {shown:?}"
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
    let info = recording.stop(true).await.expect("a whole video");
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

#[cfg(unix)]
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
    let info = recording.stop(true).await.expect("a whole video");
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
        let info = recording.stop(true).await.expect("a whole video");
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

/// The page is pressed there, a quarter of it across and down.
fn press(recording: &Recording, page: (f64, f64)) {
    let marks = recording.marks.upgrade().expect("it is filmed");
    marks.press(By::Agent, Spot::new(0.25, 0.25, page).unwrap());
}

/// Light inside a dark ring, over the page's blue.
const MARK: [u8; 3] = [143, 171, 227];
const RING: [u8; 3] = [28, 40, 66];

#[tokio::test(flavor = "multi_thread")]
async fn a_press_is_in_the_film_where_and_when_it_was() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    for format in [Format::Mp4, Format::Webm] {
        let dir = Dir::new();
        let library = library(&dir);
        let page = Page::new((640, 480));
        let sharper = picture((640, 480), 2, 1);
        let phone = picture((200, 400), 2, 1);
        let recording = start(&library, &ffmpeg, plan(format, None), &page).await;
        assert!(recording.info.taps_drawn);
        let began = Instant::now();
        let mut pressed = Vec::new();
        for (css, jpeg) in [
            ((640, 480), None),
            ((640, 480), Some(&sharper)),
            ((200, 400), Some(&phone)),
        ] {
            if let Some(jpeg) = jpeg {
                page.send(css, jpeg, 2 + pressed.len() as u64);
            }
            sleep(Duration::from_millis(700)).await;
            pressed.push(began.elapsed().as_secs_f64());
            press(&recording, (f64::from(css.0), f64::from(css.1)));
            sleep(Duration::from_millis(1_300)).await;
        }
        let info = recording.stop(true).await.expect("a whole video");
        assert_true_to(&info);
        assert!(info.taps_drawn);
        // 200x400 in 480 of height is 240 wide, from 200 on.
        let places: [(u32, u32, u32); 3] = [(160, 120, 20), (160, 120, 20), (260, 120, 24)];
        for (at, (x, y, radius)) in pressed.into_iter().zip(places) {
            let seen = |at, x, y| colour(&info.path, at, x - 1, y - 1);
            for (at, colours) in [
                (at - 0.2, [PAGE, PAGE]),
                (at + 0.35, [MARK, RING]),
                (at + 1.0, [PAGE, PAGE]),
            ] {
                let ring = y + radius * 9 / 10 + 1;
                for (y, expected) in [(y, colours[0]), (ring, colours[1])] {
                    let found = seen(at, x, y);
                    let near = found.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 24);
                    assert!(
                        near,
                        "{format:?} {at} s, {x} {y}: {found:?}, not {expected:?}"
                    );
                }
                assert!(
                    close(seen(at, x + radius + 8, y), PAGE),
                    "{format:?} {at} s"
                );
            }
        }
        let shown = library.get(&info.recording_id).unwrap();
        assert!(shown.taps_drawn);
    }
}

/// An agent does this on the page now.
fn tell(recording: &Recording, doing: Doing) {
    let film = recording.marks.upgrade().expect("it is filmed");
    let mut steps = Steps::default();
    let (act, step) = steps.begins(doing, &None, 0);
    film.moments.step(&step, Instant::now());
    for step in steps.ends(act, true, 0) {
        film.moments.step(&step, Instant::now());
    }
}

/// Not even while nobody has the page: a hold ends by itself, and a PIN is typed on.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_person_presses_is_not_in_the_film_of_an_agent() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = library(&dir);
    let page = Page::new((640, 480));
    let of_agent = Plan {
        by: Starter::Agent(None),
        ..plan(Format::Mp4, None)
    };
    let recording = start(&library, &ffmpeg, of_agent, &page).await;
    sleep(Duration::from_millis(500)).await;
    let film = recording.marks.upgrade().unwrap();
    film.press(By::Person, Spot::new(0.25, 0.25, (640.0, 480.0)).unwrap());
    drop(film);
    sleep(Duration::from_millis(700)).await;
    let info = recording.stop(true).await.expect("a whole video");
    assert!(close(colour(&info.path, 0.8, 159, 119), PAGE));
    assert_eq!(library.moments(&info.recording_id), []);
}

/// They are on disk while it is filmed, for a worker that ends then, and in the
/// record of the video, which another worker reads.
#[tokio::test(flavor = "multi_thread")]
async fn what_was_done_on_the_page_is_kept_with_its_film() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let first = library(&dir);
    let page = Page::new((640, 480));
    let recording = start(&first, &ffmpeg, plan(Format::Mp4, None), &page).await;
    let id = recording.info.recording_id.clone();
    let on_disk = || std::fs::read_to_string(first.dir().join(format!("{id}.json"))).unwrap();
    sleep(Duration::from_secs(1)).await;
    tell(
        &recording,
        Doing::Click(Element::of("button", "Place order")),
    );
    sleep(Duration::from_secs(1)).await;
    let film = recording.marks.upgrade().unwrap();
    let spot = Spot::new(0.5, 0.5, (640.0, 480.0)).unwrap();
    film.press(By::Person, spot);
    assert_eq!(first.moments(&id).len(), 2, "at once");
    let is_saved = || on_disk().contains("Pressed “Place order”");
    wait_until(is_saved).await;
    assert!(is_saved(), "while it is filmed");
    let info = recording.stop(true).await.expect("a whole video");
    film.press(By::Person, spot);
    assert_eq!(film.moments.all().len(), 2, "it was stopped");

    let (next, _) = library_with(&dir, WorkerConfig::default());
    let moments = next.moments(&id);
    assert_eq!(moments, first.moments(&id));
    let told: Vec<_> = moments
        .iter()
        .map(|one| (one.kind, one.text.as_str()))
        .collect();
    let expected = [
        (MomentKind::Click, "Pressed “Place order”"),
        (MomentKind::Tap, "Pressed"),
    ];
    assert_eq!(told, expected);
    // A later worker's, which this one can't tell, costs it no recording.
    let record = first.dir().join(format!("{id}.json"));
    let later = on_disk().replace("\"tap\"", "\"stare\"");
    let later = later.replace("\"at_ms\"", "\"with\": 1, \"at_ms\"");
    std::fs::write(record, later).unwrap();
    let (next, _) = library_with(&dir, WorkerConfig::default());
    assert!(next.get(&id).is_ok());
    assert_eq!(next.moments(&id), moments[..1]);
    for (moment, at) in moments.iter().zip([1_000, 2_000]) {
        assert!((at - 100..at + 400).contains(&moment.at_ms), "{moment:?}");
    }
    assert!(info.duration_ms > 5_000);
}

/// The film goes on without marks, and says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_film_whose_marks_cannot_be_drawn_does_not_promise_them() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = library(&dir);
    let page = Page::new((640, 480));
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    let id = recording.info.recording_id.clone();
    let began = Instant::now();
    sleep(Duration::from_millis(500)).await;
    // ffmpeg leaves out what is no picture.
    page.send((640, 480), b"no picture", 2);
    press(&recording, (640.0, 480.0));
    wait_until(|| !library.get(&id).unwrap().taps_drawn).await;
    page.send((640, 480), &picture((640, 480), 1, 1), 3);
    sleep(Duration::from_millis(300)).await;
    press(&recording, (640.0, 480.0));
    sleep(Duration::from_millis(1_000)).await;
    let took = began.elapsed();
    let info = recording.stop(true).await.expect("a whole video");
    assert!(!info.taps_drawn);
    assert_lasts(&assert_true_to(&info), took);
    let found = colour(&info.path, took.as_secs_f64() - 0.7, 159, 119);
    assert!(close(found, PAGE), "{found:?}");
    let on_disk = std::fs::read_to_string(library.dir().join(format!("{id}.json"))).unwrap();
    assert!(on_disk.contains("\"taps_drawn\": false"), "{on_disk}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_mp4_starts_with_its_index() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = library(&dir);
    let page = Page::new((390, 844));
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    sleep(Duration::from_millis(500)).await;
    let info = recording.stop(true).await.unwrap();
    let bytes = std::fs::read(&info.path).unwrap();
    let find = |name: &[u8]| bytes.windows(4).position(|w| w == name).unwrap();
    assert!(find(b"moov") < find(b"mdat"));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_killed_ffmpeg_is_an_error_and_what_it_wrote_is_kept() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let (library, changes) = library_with(&dir, WorkerConfig::default());
    let page = Page::new((640, 480));
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    let id = recording.info.recording_id.clone();
    let took = film_something(&library, &recording).await;
    // It ends by itself: nobody has to stop it for the tab to be let go.
    kill_ffmpeg(&recording).await;
    assert!(recording.over());
    let error = recording.stop(true).await.unwrap_err();
    assert!(error.contains("ffmpeg failed (signal: 9"), "{error}");
    assert!(error.contains(&id), "{error}");
    let info = library.get(&id).unwrap();
    assert_eq!(info.state, RecordingState::Recovered);
    let probe = assert_true_to(&info);
    assert!((0.3..=took + 0.5).contains(&probe.seconds), "{probe:?}");
    assert_eq!(changes.first(2).await, ["started", "finished"]);
}

/// An `ffmpeg` that names the encoders and then does what `script` says;
/// `exec ffmpeg "$@"` in it is the real one.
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
    let error = recording.stop(true).await.unwrap_err();
    assert!(error.contains("No space left on device"), "{error}");
    assert!(error.contains("nothing was kept"), "{error}");
    assert!(library.list(None).is_empty());
    let left: Vec<_> = std::fs::read_dir(library.dir()).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(changes.first(2).await, ["started", "failed"]);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_ffmpeg_that_makes_no_file_is_an_error() {
    let dir = Dir::new();
    let ffmpeg = false_ffmpeg(&dir, "cat >/dev/null; exit 0").await;
    let library = library(&dir);
    let page = Page::new((640, 480));
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    let error = recording.stop(true).await.unwrap_err();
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
    let info = recording.stop(true).await.unwrap();
    assert_eq!(info.path, path.display().to_string());
    assert!(!info.in_worker);
    assert!(info.expires_ms.is_none());
    assert_true_to(&info);
    assert!(!library.own_path(&id, Format::Webm).exists());

    // Something else at that path is not the recording, not even when it is
    // as long, and not for a worker that starts later either.
    let video = std::fs::read(&path).unwrap();
    let moved = dir.0.join("moved.webm");
    std::fs::rename(&path, &moved).unwrap();
    let next = library_with(&dir, WorkerConfig::default()).0;
    for other in [b"a secret".to_vec(), vec![7; video.len()]] {
        std::fs::write(&path, other).unwrap();
        for library in [&library, &next] {
            assert!(library.get(&id).unwrap().missing);
            let error = library.read(&id, 0, 100).unwrap_err();
            assert!(error.contains("no longer at"), "{error}");
        }
    }
    std::fs::remove_file(&path).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&moved, &path).unwrap();
        assert!(library.read(&id, 0, 100).is_err(), "a link is not followed");
        std::fs::remove_file(&path).unwrap();
    }
    std::fs::rename(&moved, &path).unwrap();
    for library in [&library, &next] {
        assert_eq!(library.read(&id, 0, 100).unwrap(), video[..100]);
    }

    assert!(!library.delete(&id).unwrap(), "the video stays");
    assert_eq!(std::fs::read(&path).unwrap(), video);
    assert!(library.list(None).is_empty());
}

/// The real ffmpeg, but no video can be written while `full` is there, as on
/// a full disk.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_video_is_open_to_whom_the_file_it_replaces_was() {
    use std::os::unix::fs::PermissionsExt;
    if ffmpeg().await.is_none() {
        return;
    }
    let dir = Dir::new();
    let library = library(&dir);
    let page = Page::new((640, 480));
    let seen = dir.0.join("seen");
    // Says who may open the copy while it is being written.
    let script = format!(
        "ffmpeg \"$@\"; end=$?; ls -ln '{}'/.rec-*.partial >> '{}' 2>/dev/null; exit $end",
        dir.0.display(),
        seen.display()
    );
    let ffmpeg = false_ffmpeg(&dir, &script).await;
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let usual = dir.0.join("usual");
    std::fs::write(&usual, "").unwrap();
    for (before, after, during) in [
        (Some(0o600), 0o600, "-rw------- "),
        (Some(0o640), 0o640, "-rw------- "),
        (None, mode(&usual), "-rw"),
    ] {
        let path = dir.0.join(format!("{after:o}.mp4"));
        if let Some(before) = before {
            std::fs::write(&path, "an older take").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(before)).unwrap();
        }
        let _ = std::fs::remove_file(&seen);
        let asked = plan(Format::Mp4, Some(path.clone()));
        let recording = start(&library, &ffmpeg, asked, &page).await;
        sleep(Duration::from_millis(500)).await;
        assert_true_to(&recording.stop(true).await.expect("a whole video"));
        assert_eq!(mode(&path), after, "{before:?}");
        let seen = std::fs::read_to_string(&seen).unwrap();
        assert!(seen.starts_with(during), "{seen}");
    }
}

/// ffmpeg is gone as the recording ends: how long the film is, nobody knows.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn moments_of_a_film_that_could_not_be_read_wait_for_its_video() {
    if ffmpeg().await.is_none() {
        return;
    }
    let dir = Dir::new();
    let ffmpeg = false_ffmpeg(&dir, "exec ffmpeg \"$@\"").await;
    let library = library(&dir);
    let page = Page::new((640, 480));
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    let id = recording.info.recording_id.clone();
    sleep(Duration::from_millis(500)).await;
    tell(
        &recording,
        Doing::Click(Element::of("button", "Place order")),
    );
    sleep(Duration::from_millis(500)).await;
    let moments = library.moments(&id);
    std::fs::remove_file(dir.0.join("ffmpeg")).unwrap();
    recording.stop(true).await.unwrap_err();
    let info = library.get(&id).unwrap();
    assert_eq!(info.state, RecordingState::Unfinished);
    assert_eq!((info.duration_ms, moments.len()), (0, 1));
    assert_eq!(library.moments(&id), moments);

    library.spawn_keeper();
    wait_until(|| library.get(&id).unwrap().state == RecordingState::Ready).await;
    assert!(library.get(&id).unwrap().duration_ms > 900);
    assert_eq!(library.moments(&id), moments);
}

#[cfg(unix)]
async fn ffmpeg_on_a_full_disk(dir: &Dir) -> Ffmpeg {
    std::fs::write(dir.0.join("full"), "").unwrap();
    let full = dir.0.join("full").display().to_string();
    false_ffmpeg(
        dir,
        &format!(
            "case \"$*\" in *.partial*) if [ -e '{full}' ]; then \
             echo 'No space left on device' >&2; exit 1; fi;; esac\nexec ffmpeg \"$@\""
        ),
    )
    .await
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_film_that_no_video_can_be_made_of_is_kept_and_finished_later() {
    if ffmpeg().await.is_none() {
        return;
    }
    let dir = Dir::new();
    let ffmpeg = ffmpeg_on_a_full_disk(&dir).await;
    planted(&dir, "rec-other", 1, 10);
    let (library, changes) = library_with(&dir, WorkerConfig::default());
    library.spawn_keeper();
    let page = Page::new((640, 480));
    let mine = dir.0.join("mine.mp4");
    let asked = plan(Format::Mp4, Some(mine.clone()));
    let recording = start(&library, &ffmpeg, asked, &page).await;
    let id = recording.info.recording_id.clone();
    sleep(Duration::from_secs(2)).await;
    let error = recording.stop(true).await.unwrap_err();
    let film = library.film_path(&id);
    assert!(error.contains("No space left on device"), "{error}");
    assert!(error.contains(&film.display().to_string()), "{error}");
    assert!(film.exists() && !mine.exists());

    let info = library.get(&id).unwrap();
    assert_eq!(info.state, RecordingState::Unfinished);
    assert!(info.in_worker && !info.missing);
    assert_eq!(library.list(None)[0], info);
    assert!((1_500..=2_600).contains(&info.duration_ms), "{info:?}");
    assert_true_to(&info);
    for error in [
        library.read(&id, 0, 10).unwrap_err(),
        library.finished(&id).unwrap_err(),
    ] {
        assert!(error.contains("is not lost"), "{error}");
    }

    // Another worker over the same folder still knows it, clears what the
    // last one left half done, and puts the video where it was asked for.
    let after = Dir::new();
    let copy = after.0.join("recordings");
    std::fs::create_dir(&copy).unwrap();
    for name in [format!("{id}.json"), format!("{id}.part.mkv")] {
        std::fs::copy(library.dir().join(&name), copy.join(&name)).unwrap();
    }
    let half = format!(".{id}.partial");
    std::fs::write(copy.join(&half), "half a copy").unwrap();
    std::fs::write(copy.join(format!(".{id}.json.partial")), "half").unwrap();
    std::fs::write(dir.0.join(&half), "half a copy").unwrap();
    let (next, _) = library_with(&after, WorkerConfig::default());
    assert_eq!(next.get(&id).unwrap().state, RecordingState::Unfinished);
    next.spawn_keeper();
    wait_until(|| next.get(&id).unwrap().state != RecordingState::Unfinished).await;
    let info = next.get(&id).unwrap();
    assert_eq!(info.path, mine.display().to_string());
    assert_eq!((info.state, &info.note), (RecordingState::Ready, &None));
    assert_true_to(&info);
    wait_until(|| !next.film_path(&id).exists()).await;
    let left: Vec<_> = std::fs::read_dir(&copy).unwrap().flatten().collect();
    assert_eq!(left.len(), 1, "its record: {left:?}");
    assert!(!dir.0.join(&half).exists());

    // This one tries as soon as something else is deleted, and leaves the
    // file alone that came there meanwhile.
    let video = std::fs::read(&mine).unwrap();
    assert!(library.delete("rec-other").unwrap());
    wait_until(|| library.get(&id).unwrap().state != RecordingState::Unfinished).await;
    let info = library.get(&id).unwrap();
    assert_eq!(info.state, RecordingState::Recovered);
    let note = info.note.as_ref().unwrap();
    assert!(note.contains("was there before"), "{note}");
    assert!(!note.contains("No space left"), "{note}");
    assert_eq!(std::fs::read(&mine).unwrap(), video);
    assert_eq!(
        info.path,
        library.own_path(&id, Format::Mp4).display().to_string()
    );
    assert_true_to(&info);
    assert!(!film.exists());
    assert_eq!(
        changes.first(4).await,
        ["started", "finished", "deleted", "finished"]
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_unfinished_film_can_be_deleted() {
    if ffmpeg().await.is_none() {
        return;
    }
    let dir = Dir::new();
    let ffmpeg = ffmpeg_on_a_full_disk(&dir).await;
    let library = library(&dir);
    let page = Page::new((640, 480));
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    let id = recording.info.recording_id.clone();
    sleep(Duration::from_millis(700)).await;
    assert!(recording.stop(true).await.is_err());
    // What a worker that ended during another try leaves.
    for half in [format!(".{id}.partial"), format!(".{id}.json.partial")] {
        std::fs::write(library.dir().join(half), "half").unwrap();
    }
    assert_eq!(library.delete(&id), Ok(true));
    let left: Vec<_> = std::fs::read_dir(library.dir()).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn why_a_film_was_cut_outlasts_why_it_could_not_be_finished() {
    if ffmpeg().await.is_none() {
        return;
    }
    let dir = Dir::new();
    let ffmpeg = ffmpeg_on_a_full_disk(&dir).await;
    let library = library(&dir);
    let page = Page::new((640, 480));
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    let id = recording.info.recording_id.clone();
    film_something(&library, &recording).await;
    kill_ffmpeg(&recording).await;
    let error = recording.stop(true).await.unwrap_err();
    assert!(error.contains("signal: 9"), "{error}");
    assert!(error.contains("No space left on device"), "{error}");

    let (next, _) = library_with(&dir, WorkerConfig::default());
    next.spawn_keeper();
    wait_until(|| next.get(&id).unwrap().state != RecordingState::Unfinished).await;
    let info = next.get(&id).unwrap();
    assert_eq!(info.state, RecordingState::Recovered);
    let note = info.note.as_ref().unwrap();
    assert!(note.contains("signal: 9"), "{note}");
    assert!(!note.contains("No space left"), "{note}");
    assert_true_to(&info);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recorder_that_breaks_down_is_over_and_its_film_is_finished() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = library(&dir);
    library.spawn_keeper();
    let page = Page::new((640, 480));
    let asked = || plan(Format::Mp4, Some(dir.0.join("take.mp4")));
    let recording = Recording::start(
        library.clone(),
        ffmpeg.clone(),
        asked(),
        page.frames.subscribe(),
        Box::pin(async { panic!("on purpose") }),
    )
    .await
    .expect("the recording starts");
    let id = recording.info.recording_id.clone();
    film_something(&library, &recording).await;
    let error = recording.stop(true).await.unwrap_err();
    assert!(error.contains("broke down"), "{error}");
    let finished = || library.get(&id).is_ok_and(|info| info.ended_ms.is_some());
    wait_until(finished).await;
    let info = library.get(&id).unwrap();
    assert_eq!(info.state, RecordingState::Recovered);
    assert_eq!(info.note.as_deref(), Some("the recorder broke down"));
    assert_true_to(&info);
    // Its place is free.
    let recording = start(&library, &ffmpeg, asked(), &page).await;
    sleep(Duration::from_millis(300)).await;
    recording.stop(true).await.expect("a whole video");
}

/// Record for 3 s, and longer on a machine so busy that nothing is on disk
/// yet: a film that is cut before that has nothing to play. In seconds, how
/// long it took.
async fn film_something(library: &Library, recording: &Recording) -> f64 {
    let began = Instant::now();
    sleep(Duration::from_secs(3)).await;
    let id = &recording.info.recording_id;
    wait_until(|| library.get(id).is_ok_and(|info| info.size_bytes > 2_000)).await;
    began.elapsed().as_secs_f64()
}

/// Kill the ffmpeg of `recording` and wait for the recorder to notice.
#[cfg(unix)]
async fn kill_ffmpeg(recording: &Recording) {
    let pid = recording.ffmpeg_pid.expect("a process") as i32;
    // SAFETY: a plain libc call on the pid of an ffmpeg this test started.
    unsafe { libc::kill(pid, libc::SIGKILL) };
    wait_until(|| recording.over()).await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn only_a_whole_video_replaces_a_file_that_was_there() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = library(&dir);
    let page = Page::new((640, 480));
    let path = dir.0.join("take.mp4");
    std::fs::write(&path, "an older take").unwrap();
    let asked = || plan(Format::Mp4, Some(path.clone()));

    let recording = start(&library, &ffmpeg, asked(), &page).await;
    film_something(&library, &recording).await;
    kill_ffmpeg(&recording).await;
    let error = recording.stop(true).await.unwrap_err();
    assert!(error.contains("signal: 9"), "{error}");
    assert!(error.contains("was there before"), "{error}");
    assert_eq!(std::fs::read(&path).unwrap(), b"an older take");
    let info = library.list(None).remove(0);
    assert!(info.in_worker && info.state == RecordingState::Recovered);
    assert_true_to(&info);

    // With nothing there, what is left of a recording does go there.
    std::fs::remove_file(&path).unwrap();
    let recording = start(&library, &ffmpeg, asked(), &page).await;
    let id = recording.info.recording_id.clone();
    film_something(&library, &recording).await;
    kill_ffmpeg(&recording).await;
    assert!(recording.stop(true).await.is_err());
    let info = library.get(&id).unwrap();
    assert_eq!(info.path, path.display().to_string());
    assert_true_to(&info);

    let recording = start(&library, &ffmpeg, asked(), &page).await;
    sleep(Duration::from_millis(500)).await;
    assert_true_to(&recording.stop(true).await.expect("a whole video"));
}

#[tokio::test(flavor = "multi_thread")]
async fn two_recordings_never_share_a_path_nor_touch_other_files() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = library(&dir);
    let page = Page::new((640, 480));
    let path = dir.0.join("take.mp4");
    // Names a worker might have used for its own, and did not make.
    let others = [".take.mp4.partial", ".take.mp4.probe"].map(|name| dir.0.join(name));
    for other in &others {
        std::fs::write(other, "somebody's").unwrap();
    }
    let checked = |path: &Path| check_path(&path.display().to_string(), &library);
    checked(&path).unwrap();
    let recording = start(
        &library,
        &ffmpeg,
        plan(Format::Mp4, Some(path.clone())),
        &page,
    )
    .await;
    let first = recording.info.recording_id.clone();

    // The same file by another way, and what is the same file where small
    // and capital letters are.
    std::fs::create_dir(dir.0.join("sub")).unwrap();
    for other in ["sub/../take.mp4", "TAKE.mp4"] {
        let again = checked(&dir.0.join(other)).unwrap();
        let mut rival = plan(Format::Mp4, Some(again));
        rival.session_id = "b2".to_string();
        let refused = Recording::start(
            library.clone(),
            ffmpeg.clone(),
            rival,
            page.frames.subscribe(),
            Box::pin(async {}),
        )
        .await
        .err()
        .expect("refused");
        assert!(refused.contains(&first), "{refused}");
    }
    assert_eq!(library.list(None).len(), 1, "nothing is left of it");
    assert!(library.untold_outcome("b2", |_| false).is_none());

    sleep(Duration::from_millis(500)).await;
    assert_true_to(&recording.stop(true).await.expect("the first one is whole"));
    for other in &others {
        assert_eq!(std::fs::read(other).unwrap(), b"somebody's");
    }
    // The place is free again.
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, Some(path)), &page).await;
    sleep(Duration::from_millis(300)).await;
    recording.stop(true).await.expect("a whole video");
}

/// A bus that never answers.
struct Silence;

#[async_trait]
impl EventSink for Silence {
    fn is_observed(&self, _kind: EventKind, _session_id: &str) -> bool {
        true
    }

    async fn call(&self, _kind: EventKind, _event: Value) {
        std::future::pending::<()>().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bus_that_does_not_answer_holds_no_start_and_no_stop() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = Library::open(
        &dir.0,
        WorkerConfig::default().into_shared(),
        Arc::new(Emitter::new(Arc::new(Silence))),
    );
    let page = Page::new((640, 480));
    let whole = async {
        let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
        sleep(Duration::from_millis(500)).await;
        let info = recording.stop(true).await.expect("a whole video");
        library.delete(&info.recording_id).unwrap()
    };
    let done = tokio::time::timeout(Duration::from_secs(20), whole).await;
    assert_eq!(done, Ok(true));
}

/// The clock is paused: the limits pass at once.
#[cfg(unix)]
#[tokio::test(start_paused = true)]
async fn an_ffmpeg_that_hangs_is_given_up_and_ended() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::new();
    let path = dir.0.join("ffmpeg");
    let pid = dir.0.join("pid");
    let script = format!(
        "#!/bin/sh\necho $$ > '{0}.new'; mv '{0}.new' '{0}'\nexec sleep 600\n",
        pid.display()
    );
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let probe = tokio::spawn(async move { Ffmpeg::at(&path).await });
    // Real time, for the script to begin before the limit is let to pass.
    for _ in 0..500 {
        if pid.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        tokio::task::yield_now().await;
    }
    let error = probe.await.unwrap().unwrap_err();
    assert!(error.contains("did not answer in 10 s"), "{error}");
    let pid: i32 = std::fs::read_to_string(&pid)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // SAFETY: signal 0 only asks whether the script started above is there.
    let there = || unsafe { libc::kill(pid, 0) } == 0;
    for _ in 0..500 {
        if !there() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert!(!there(), "it was left behind");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_encoder_nobody_waits_for_any_more_is_ended() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let (encoding, feed) = ffmpeg
        .encode(
            Format::Mp4,
            Size::new(640, 480),
            &dir.0.join("film.mkv"),
            Arc::default(),
        )
        .unwrap();
    let pid = encoding.pid().unwrap() as i32;
    // SAFETY: signal 0 only asks whether the ffmpeg started above is there.
    let there = || unsafe { libc::kill(pid, 0) } == 0;
    assert!(there());
    drop(encoding);
    let began = Instant::now();
    while there() && began.elapsed() < Duration::from_secs(5) {
        sleep(Duration::from_millis(50)).await;
    }
    assert!(!there(), "it goes on waiting for pictures");
    // Its input was open all along: that did not end it.
    drop(feed);
}

/// Record for a moment with a disk that no longer takes the record once the
/// film began: a folder is where it is written first. The second path is that
/// folder.
async fn record_unwritten(
    library: &Arc<Library>,
    ffmpeg: &Ffmpeg,
    path: Option<PathBuf>,
) -> (RecordingInfo, PathBuf) {
    let page = Page::new((640, 480));
    let recording = start(library, ffmpeg, plan(Format::Mp4, path), &page).await;
    let id = recording.info.recording_id.clone();
    // The still is noted in the record too, whenever it is ready.
    wait_until(|| library.get(&id).unwrap().has_poster).await;
    let refused = library.dir().join(format!(".{id}.json.partial"));
    std::fs::create_dir(&refused).unwrap();
    sleep(Duration::from_millis(500)).await;
    (recording.stop(true).await.unwrap(), refused)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_video_whose_record_was_not_written_is_found_at_the_next_start() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let first = library(&dir);
    let path = dir.0.join("take.mp4");
    let (ours, refused) = record_unwritten(&first, &ffmpeg, None).await;
    std::fs::remove_dir(refused).unwrap();
    let (theirs, refused) = record_unwritten(&first, &ffmpeg, Some(path.clone())).await;
    std::fs::remove_dir(refused).unwrap();
    assert!(!first.film_path(&ours.recording_id).exists(), "made room");
    // The path is free again, and the next video there is another one.
    let page = Page::new((320, 240));
    let asked = plan(Format::Mp4, Some(path.clone()));
    let recording = start(&first, &ffmpeg, asked, &page).await;
    sleep(Duration::from_millis(500)).await;
    let later = recording.stop(true).await.unwrap();
    assert!(first.get(&theirs.recording_id).unwrap().missing);

    let (next, changes) = library_with(&dir, WorkerConfig::default());
    assert_eq!(next.list(None).len(), 1);
    next.spawn_keeper();
    changes.first(2).await;
    for info in [&ours, &theirs] {
        let found = next.get(&info.recording_id).unwrap();
        assert_eq!(found.state, RecordingState::Recovered);
        assert!(found.in_worker);
        assert_eq!(assert_true_to(&found).size, (640, 480));
    }
    let found = next.get(&later.recording_id).unwrap();
    assert!(!found.missing);
    assert_eq!(assert_true_to(&found).size, (320, 240));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_record_that_was_not_written_is_written_when_there_is_room() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    planted(&dir, "rec-other", 1, 10);
    let library = library(&dir);
    library.spawn_keeper();
    let path = dir.0.join("take.mp4");
    let (info, refused) = record_unwritten(&library, &ffmpeg, Some(path.clone())).await;
    let film = library.film_path(&info.recording_id);
    assert!(film.exists(), "nothing else says which video it was");
    std::fs::remove_dir(refused).unwrap();
    library.delete("rec-other").unwrap();
    wait_until(|| !film.exists()).await;
    assert!(!film.exists());
    let (next, _) = library_with(&dir, WorkerConfig::default());
    assert_eq!(next.get(&info.recording_id), Ok(info));

    // One that is deleted before that leaves nothing in the worker.
    std::fs::remove_file(&path).unwrap();
    let (info, refused) = record_unwritten(&library, &ffmpeg, Some(path.clone())).await;
    std::fs::remove_dir(refused).unwrap();
    library.delete(&info.recording_id).unwrap();
    assert!(!library.film_path(&info.recording_id).exists());
    assert!(path.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recording_its_tab_ended_is_told_to_the_next_stop() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = library(&dir);
    let page = Page::new((640, 480));
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    sleep(Duration::from_millis(500)).await;
    let info = recording.close().await.unwrap();
    let told = library.untold_outcome("b1", |_| false).expect("an outcome");
    assert_eq!(*told.borrow(), Some(Ok(info.clone())));
    assert!(library.untold_outcome("b1", |_| false).is_none(), "once");
    // Whoever began it can still ask.
    let told = library.own_outcome("b1", |by| *by == Starter::Person, None);
    assert_eq!(*told.expect("theirs").borrow(), Some(Ok(info)));
    assert!(library.own_outcome("b1", |_| true, None).is_none(), "once");

    // One that was stopped has told already.
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    sleep(Duration::from_millis(300)).await;
    recording.stop(true).await.unwrap();
    assert!(library.untold_outcome("b1", |_| false).is_none());
    assert!(library.own_outcome("b1", |_| true, None).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recording_somebody_else_stopped_waits_for_who_began_it() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = library(&dir);
    let page = Page::new((640, 480));
    let agent = Starter::Agent(Some("s_1".to_string()));
    let of_agent = || Plan {
        by: agent.clone(),
        ..plan(Format::Mp4, None)
    };
    let recording = start(&library, &ffmpeg, of_agent(), &page).await;
    sleep(Duration::from_millis(300)).await;
    let first = recording.stop(false).await.unwrap();
    assert!(
        library.untold_outcome("b1", |_| false).is_none(),
        "they were told"
    );

    // The person begins one of their own meanwhile.
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    let now = recording.info.recording_id.clone();
    let of_person = |by: &Starter| *by == Starter::Person;
    let own = library.own_outcome("b1", of_person, Some(&now));
    assert!(own.is_none(), "it still runs");
    let own = library.own_outcome("b1", |by| *by == agent, Some(&now));
    assert_eq!(*own.expect("the agent's").borrow(), Some(Ok(first)));
    recording.stop(true).await.unwrap();

    // Another one of theirs takes its place: nobody asks for the first any more.
    let recording = start(&library, &ffmpeg, of_agent(), &page).await;
    recording.stop(false).await.unwrap();
    let recording = start(&library, &ffmpeg, of_agent(), &page).await;
    recording.stop(true).await.unwrap();
    assert!(library.own_outcome("b1", |_| true, None).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_recording_makes_room_for_itself() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    planted(&dir, "rec-big", 1, 1024 * 1024);
    let config = WorkerConfig {
        recordings_max_mb: 1,
        ..WorkerConfig::default()
    };
    let (library, changes) = library_with(&dir, config);
    library.spawn_keeper();
    let page = Page::new((640, 480));
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    sleep(Duration::from_millis(500)).await;
    let id = recording.stop(true).await.unwrap().recording_id;
    changes.first(3).await;
    let ids: Vec<String> = library
        .list(None)
        .into_iter()
        .map(|i| i.recording_id)
        .collect();
    assert_eq!(ids, [id]);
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
    let error = recording.stop(true).await.unwrap_err();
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
    let relative = refused("rel.mp4".into());
    assert!(relative.contains("not absolute"), "{relative}");
    let whole = std::env::current_dir().unwrap().join("rel.mp4");
    assert!(
        relative.contains(&whole.display().to_string()),
        "{relative}"
    );
    let nowhere = refused(dir.0.join("nowhere/a.mp4"));
    assert!(nowhere.contains("cannot be used"), "{nowhere}");
    assert!(refused(dir.0.clone()).contains("is a folder"));
    for ours in ["recordings/a.mp4", "recordings/../recordings/a.mp4"] {
        assert!(refused(dir.0.join(ours)).contains("keeps its own"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let there = dir.0.join("there.mp4");
        std::fs::write(&there, "protected").unwrap();
        std::fs::set_permissions(&there, std::fs::Permissions::from_mode(0o444)).unwrap();
        // The superuser may write to anything.
        if std::fs::File::options().append(true).open(&there).is_err() {
            assert!(refused(there.clone()).contains("cannot replace"));
        }
        std::fs::set_permissions(&there, std::fs::Permissions::from_mode(0o644)).unwrap();
        let link = dir.0.join("link.mp4");
        symlink(&there, &link).unwrap();
        // What a link leads to is what gets replaced.
        let led = check_path(&link.display().to_string(), &library).unwrap();
        assert_eq!(led, there.canonicalize().unwrap());
        assert_eq!(std::fs::read(&there).unwrap(), b"protected");
        std::fs::remove_file(&there).unwrap();
        assert!(refused(link.clone()).contains("leads nowhere"));
        std::fs::remove_file(&link).unwrap();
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
        library.delete(&id).unwrap_err(),
    ] {
        assert!(error.contains("still being recorded"), "{error}");
    }

    let info = recording.stop(true).await.unwrap();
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
        assert!(library.delete(name).is_err());
    }

    // Another worker over the same folder finds it whole.
    let again = Library::open(
        &dir.0,
        WorkerConfig::default().into_shared(),
        Arc::new(Emitter::new(Arc::new(Changes::default()))),
    );
    assert_eq!(again.get(&id).unwrap(), shown);

    assert!(library.delete(&id).unwrap());
    let left: Vec<_> = std::fs::read_dir(library.dir()).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(changes.first(3).await, ["started", "finished", "deleted"]);
}

/// From 161 on, unless its field trials are off, Chromium writes a picture of a
/// quality below 90 with a scan for each of its colours. Read up to the first of
/// them, it is a green one.
#[tokio::test(flavor = "multi_thread")]
async fn a_picture_with_a_scan_for_each_colour_keeps_them_all() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let library = library(&dir);
    let css = (120, 88);
    let page = Page::new(css);
    page.send(css, include_bytes!("support/chromium-161.jpg"), 2);
    let recording = start(&library, &ffmpeg, plan(Format::Mp4, None), &page).await;
    let id = recording.info.recording_id.clone();
    wait_until(|| library.get(&id).unwrap().has_poster).await;
    sleep(Duration::from_millis(500)).await;
    let info = recording.stop(true).await.unwrap();

    let still = image::load_from_memory(&library.poster(&id).unwrap()).unwrap();
    let still = still.into_rgb8();
    for (across, down, painted) in [
        (1, 1, [224, 32, 32]),
        (3, 1, [32, 160, 64]),
        (1, 3, [32, 80, 208]),
        (3, 3, [240, 192, 32]),
    ] {
        let at = (still.width() * across / 4, still.height() * down / 4);
        let kept = still.get_pixel(at.0, at.1).0;
        assert!(close(kept, painted), "still: {kept:?}, not {painted:?}");
        let filmed = colour(&info.path, 0.0, css.0 * across / 4, css.1 * down / 4);
        assert!(close(filmed, painted), "video: {filmed:?}, not {painted:?}");
    }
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
    tell(&recording, Doing::Click(Element::of("button", "Orders")));
    sleep(Duration::from_millis(700)).await;
    let info = recording.stop(true).await.unwrap();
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
    assert_eq!(library.moments(id)[0].text, "Pressed on the page");
    let saved: Value = serde_json::from_str(&record).unwrap();
    assert!(saved.get("moments").is_none() && saved.get("started_by").is_none());
    let (again, _) = library_with(&dir, WorkerConfig::default());
    assert!(again.moments(id).is_empty());
    assert!(again.get(id).unwrap().started_by.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_film_a_crash_cut_is_finished_at_the_next_start() {
    let Some(ffmpeg) = ffmpeg().await else { return };
    let dir = Dir::new();
    let first = library(&dir);
    let page = Page::new((640, 480));
    let recording = start(&first, &ffmpeg, plan(Format::Mp4, None), &page).await;
    let id = recording.info.recording_id.clone();
    let took = film_something(&first, &recording).await;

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
    changes.first(2).await;
    let list = next.list(None);
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(list[0].recording_id, id);
    assert_eq!(list[0].state, RecordingState::Recovered);
    assert!(list[0].note.as_ref().unwrap().contains("worker ended"));
    let probe = assert_true_to(&list[0]);
    assert!((0.3..=took + 0.5).contains(&probe.seconds), "{probe:?}");
    let left = std::fs::read_dir(next.dir()).unwrap().count();
    assert_eq!(left, 3, "the video, its record and its still");

    recording
        .stop(true)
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
    changes.first(2).await;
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
    /// Bytes it takes at a time; 64 KiB when 0.
    chunk_bytes: u64,
    /// Whose recording is deleted while the last chunk is on its way.
    loses: Option<(Arc<Library>, String)>,
    /// Held: the chunks wait for a permit.
    gate: Option<tokio::sync::Semaphore>,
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
                    let chunk_bytes = match self.chunk_bytes {
                        0 => 64 * 1024,
                        bytes => bytes,
                    };
                    Ok(json!({ "upload_id": "u1", "chunk_bytes": chunk_bytes }))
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
                    if let Some((library, id)) = &self.loses {
                        library.delete(id).unwrap();
                    }
                    let hash = Sha256::digest(&*self.bytes.lock().unwrap());
                    assert_eq!(input["sha256"], STANDARD.encode(hash));
                    Ok(json!({ "uri": "iii://storage/studio/demo/x.mp4", "size": 1 }))
                }
                "storage::uploadAbort" => Ok(json!({})),
                other => panic!("unexpected call of {other}"),
            }
        };
        Box::pin(async move {
            if let (Some(gate), "storage::uploadChunk") = (&self.gate, function) {
                gate.acquire().await.unwrap().forget();
            }
            answer
        })
    }
}

/// `keep` with nothing named.
async fn keep_in(shelf: Arc<Shelf>, library: &Arc<Library>, id: &str) -> Result<Kept, String> {
    keep(shelf, library.clone(), id.to_string(), None, None).await
}

/// Recordings of 150,000 bytes that tell where they are: two whole chunks of
/// the shelf and one that is not.
fn library_to_keep(dir: &Dir, ids: &[&str]) -> (Arc<Library>, Arc<Changes>, Vec<u8>) {
    let bytes: Vec<u8> = (0..150_000_u32).map(|n| (n % 251) as u8).collect();
    for id in ids {
        planted(dir, id, 1, bytes.len());
        let video = dir.0.join("recordings").join(format!("{id}.mp4"));
        std::fs::write(video, &bytes).unwrap();
    }
    let (library, changes) = library_with(dir, WorkerConfig::default());
    (library, changes, bytes)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recording_is_kept_in_storage_whole() {
    let dir = Dir::new();
    let (library, changes, bytes) = library_to_keep(&dir, &["rec-1", "rec-2"]);

    let shelf = Arc::new(Shelf::default());
    let folder = Some("/demo/".to_string());
    let kept = keep(shelf.clone(), library.clone(), "rec-1".into(), None, folder)
        .await
        .unwrap();
    let copy = kept.copy;
    assert_eq!((&*copy.bucket, &*copy.key), ("studio", "demo/rec-1.mp4"));
    assert_eq!(copy.uri.as_deref(), Some("iii://storage/studio/demo/x.mp4"));
    assert_eq!(kept.size_bytes, 150_000);
    assert_eq!(*shelf.bytes.lock().unwrap(), bytes);
    let started = shelf.started.lock().unwrap().clone();
    assert_eq!(started["content_type"], "video/mp4");
    assert_eq!(started["size"], 150_000);
    let sent = shelf.calls.lock().unwrap().clone();
    let chunks = sent.iter().filter(|c| *c == "storage::uploadChunk").count();
    assert_eq!(chunks, 3);
    assert_eq!(library.get("rec-1").unwrap().kept.unwrap().bucket, "studio");
    assert_eq!(changes.first(1).await, ["kept"]);

    // A bucket that is named is not looked for.
    let shelf = Arc::new(Shelf::default());
    let bucket = Some("client".to_string());
    let named = keep(shelf.clone(), library.clone(), "rec-2".into(), bucket, None).await;
    assert_eq!(named.unwrap().copy.key, "recordings/rec-2.mp4");
    assert!(
        !shelf
            .calls
            .lock()
            .unwrap()
            .contains(&"storage::listBuckets".into())
    );

    let shelf = Arc::new(Shelf {
        absent: true,
        ..Shelf::default()
    });
    let error = keep_in(shelf.clone(), &library, "rec-1").await.unwrap_err();
    assert!(error.contains("no storage worker"), "{error}");
    let folder = Some("../x".to_string());
    let error = keep(shelf, library.clone(), "rec-1".into(), None, folder).await;
    assert!(error.unwrap_err().contains("not a folder"));
}

#[tokio::test(flavor = "multi_thread")]
async fn half_an_upload_is_given_up() {
    let dir = Dir::new();
    let (library, _, _) = library_to_keep(&dir, &["rec-1"]);
    for (shelf, words) in [
        (
            Shelf {
                refuses_at: Some(65_536),
                ..Shelf::default()
            },
            "the bucket was removed",
        ),
        // Pieces of a byte would be 150,000 calls.
        (
            Shelf {
                chunk_bytes: 1,
                ..Shelf::default()
            },
            "only 1 bytes at a time",
        ),
    ] {
        let shelf = Arc::new(shelf);
        let error = keep_in(shelf.clone(), &library, "rec-1").await.unwrap_err();
        assert!(error.contains(words), "{error}");
        let calls = shelf.calls.lock().unwrap().clone();
        assert_eq!(calls.last().unwrap(), "storage::uploadAbort");
        assert!(calls.len() < 6, "{calls:?}");
        assert!(library.get("rec-1").unwrap().kept.is_none());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_caller_who_leaves_does_not_break_an_upload_off() {
    let dir = Dir::new();
    let (library, changes, bytes) = library_to_keep(&dir, &["rec-1"]);
    let shelf = Arc::new(Shelf {
        gate: Some(tokio::sync::Semaphore::new(1)),
        ..Shelf::default()
    });
    let call = {
        let (shelf, library) = (shelf.clone(), library.clone());
        tokio::spawn(async move { keep_in(shelf, &library, "rec-1").await })
    };
    wait_until(|| shelf.calls.lock().unwrap().len() >= 4).await;
    call.abort();
    assert!(call.await.unwrap_err().is_cancelled());
    shelf.gate.as_ref().unwrap().add_permits(10);
    assert_eq!(changes.first(1).await, ["kept"]);
    assert_eq!(*shelf.bytes.lock().unwrap(), bytes);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_that_closes_during_an_upload_stops_the_copy() {
    let dir = Dir::new();
    let (library, _, _) = library_to_keep(&dir, &["rec-1"]);
    let shelf = Arc::new(Shelf::default());
    let sent = shelf.clone();
    let result = browser::recorder::keep::keep_if(
        shelf.clone(),
        library.clone(),
        "rec-1".into(),
        None,
        None,
        move |_| sent.bytes.lock().unwrap().is_empty(),
    )
    .await;
    assert!(result.unwrap_err().contains("no recording"));
    assert_eq!(shelf.bytes.lock().unwrap().len(), 64 * 1024);
    let calls = shelf.calls.lock().unwrap();
    assert_eq!(calls.last().unwrap(), "storage::uploadAbort");
    assert!(!calls.iter().any(|call| call == "storage::uploadFinish"));
    assert!(library.get("rec-1").unwrap().kept.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recording_deleted_while_it_is_sent_is_still_kept() {
    let dir = Dir::new();
    let (library, _, bytes) = library_to_keep(&dir, &["rec-1"]);
    let shelf = Arc::new(Shelf {
        loses: Some((library.clone(), "rec-1".to_string())),
        ..Shelf::default()
    });
    let kept = keep_in(shelf.clone(), &library, "rec-1").await.unwrap();
    assert_eq!(kept.copy.key, "recordings/rec-1.mp4");
    assert_eq!(*shelf.bytes.lock().unwrap(), bytes);
    assert!(library.get("rec-1").is_err());
}
