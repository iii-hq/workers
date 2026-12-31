//! SnapShots on a real Mac: the keys are pressed over a window, and what comes
//! is fetched as a console page fetches it. Opt-in and never silently skipped:
//!
//! ```sh
//! cargo test --locked --test snapshots_live -- --ignored
//! ```
//!
//! It opens TextEdit and Calculator and presses both Shift keys. The terminal
//! that runs it needs Accessibility and Screen Recording; GitHub's Macs have
//! both.
#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use computer::config::WorkerConfig;
use computer::functions::snapshots::{self, ClaimInput, Claimed, DoneInput, ReadInput};
use computer::snapshots::listen;
use computer::snapshots::shelf::Shelf;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

const LEFT_SHIFT: u16 = 56;
const RIGHT_SHIFT: u16 = 60;
/// `kCGEventFlagMaskShift`, and the bits of the left and the right one.
const SHIFT: u64 = 0x2_0000;
const LEFT: u64 = 0x2;
const RIGHT: u64 = 0x4;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceCreate(state: i32) -> *mut c_void;
    fn CGEventCreateKeyboardEvent(source: *mut c_void, key: u16, down: bool) -> *mut c_void;
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventPost(tap: u32, event: *mut c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(what: *mut c_void);
}

fn key(code: u16, down: bool, flags: u64) {
    // SAFETY: both are created here, checked, and released once.
    unsafe {
        let source = CGEventSourceCreate(1); // kCGEventSourceStateHIDSystemState
        let event = CGEventCreateKeyboardEvent(source, code, down);
        assert!(!event.is_null(), "macOS makes no key event");
        CGEventSetFlags(event, flags);
        CGEventPost(0, event); // kCGHIDEventTap
        CFRelease(event);
        if !source.is_null() {
            CFRelease(source);
        }
    }
    std::thread::sleep(Duration::from_millis(120));
}

fn both_shift_keys() {
    key(LEFT_SHIFT, true, SHIFT | LEFT);
    key(RIGHT_SHIFT, true, SHIFT | LEFT | RIGHT);
    key(RIGHT_SHIFT, false, SHIFT | LEFT);
    key(LEFT_SHIFT, false, 0);
}

/// "A" and "S", typed with one Shift after the other.
fn two_capitals() {
    key(LEFT_SHIFT, true, SHIFT | LEFT);
    key(0, true, SHIFT | LEFT);
    key(0, false, SHIFT | LEFT);
    key(RIGHT_SHIFT, true, SHIFT | LEFT | RIGHT);
    key(LEFT_SHIFT, false, SHIFT | RIGHT);
    key(1, true, SHIFT | RIGHT);
    key(1, false, SHIFT | RIGHT);
    key(RIGHT_SHIFT, false, 0);
}

/// Longer than anything here takes, also on a slow computer.
const PATIENCE: Duration = Duration::from_secs(90);

/// Open this, and wait until a window of that app and title is in front.
fn open(args: &[&str], app: &str, title: &str) {
    let opened = Command::new("/usr/bin/open").args(args).status().unwrap();
    assert!(opened.success(), "open {args:?}");
    let began = Instant::now();
    let is_there = |window: &xcap::Window| {
        window.is_focused().unwrap_or(false)
            && window.app_name().is_ok_and(|name| name == app)
            && window.title().is_ok_and(|text| text.contains(title))
    };
    while !xcap::Window::all().is_ok_and(|all| all.iter().any(is_there)) {
        assert!(began.elapsed() < PATIENCE, "{app} never showed '{title}'");
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The next one that was taken. They come in the order of the keys: one thread
/// looks at them and takes each before it looks again.
async fn next(taken: &mut UnboundedReceiver<String>, shelf: &Shelf) -> (String, Claimed) {
    let id = tokio::time::timeout(PATIENCE, taken.recv()).await;
    let id = id.expect("nothing was taken").unwrap();
    let asked = ClaimInput {
        id: id.clone(),
        used_ms_ago: Some(5),
    };
    let claimed = snapshots::claim(shelf, asked).await.unwrap().snapshot;
    (id, claimed.expect("the page gets it"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "presses keys on this Mac's own desktop"]
async fn both_shift_keys_take_the_front_window_and_nothing_else_does() {
    let folder = std::env::temp_dir().join(format!("snapshots-live-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = |name: &str, text: &str| {
        let file = folder.join(name);
        std::fs::write(&file, text).unwrap();
        file.to_str().unwrap().to_string()
    };
    let typed = file("Typed.txt", "Only typed in\n");
    let shopping = file("Shopping.txt", "Bread and butter\n");
    let last = file("Last.txt", "The end\n");
    let config = WorkerConfig {
        snapshots: true,
        snapshots_text: true,
        snapshots_never: vec!["Calculator".to_string()],
        ..WorkerConfig::default()
    };
    let shelf = Arc::new(Shelf::default());
    let (tell, mut taken) = unbounded_channel();
    let tell = move |id| {
        let _ = tell.send(id);
    };
    listen(config.into_shared(), shelf.clone(), tell);

    // Had typing taken one, it would come before that of the next window.
    open(&["-a", "TextEdit", &typed], "TextEdit", "Typed");
    two_capitals();
    open(&["-a", "TextEdit", &shopping], "TextEdit", "Shopping");
    let mut text = None;
    for _ in 0..3 {
        both_shift_keys();
        let (id, one) = next(&mut taken, &shelf).await;
        assert_eq!(one.app, "TextEdit");
        assert!(one.title.contains("Shopping"), "{}", one.title);
        let mut picture = Vec::new();
        while (picture.len() as u64) < one.size {
            let next = ReadInput {
                id: id.clone(),
                claim: one.claim,
                offset: Some(picture.len() as u64),
            };
            let part = snapshots::read(&shelf, next).unwrap().data;
            let part = base64::engine::general_purpose::STANDARD.decode(part);
            picture.extend(part.unwrap());
        }
        let picture = image::load_from_memory(&picture).expect("a whole picture");
        assert!(picture.width() > 100 && picture.height() > 100);
        let done = snapshots::done(&shelf, DoneInput { id }).unwrap();
        assert!(done.forgotten);
        // On a busy Mac the text can come too late for its picture.
        text = one.text;
        if text.is_some() {
            break;
        }
    }
    let text = text.expect("the text came with none of three");
    assert!(text.contains("Bread and butter"), "{text}");

    // Nor does an app on the list give one: the next is of the window after it.
    open(&["-a", "Calculator"], "Calculator", "");
    both_shift_keys();
    open(&["-a", "TextEdit", &last], "TextEdit", "Last");
    both_shift_keys();
    let (_, one) = next(&mut taken, &shelf).await;
    assert!(one.title.contains("Last"), "{} {}", one.app, one.title);
    assert!(taken.try_recv().is_err(), "one press is one SnapShot");
    let _ = std::fs::remove_dir_all(&folder);
}
