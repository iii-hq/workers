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
use std::time::Duration;

use base64::Engine as _;
use computer::config::WorkerConfig;
use computer::functions::snapshots::{self, ClaimInput, DoneInput, ReadInput};
use computer::snapshots::listen;
use computer::snapshots::shelf::Shelf;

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

/// Bring an app to the front, and give it time to be there.
fn open(args: &[&str]) {
    let opened = Command::new("/usr/bin/open").args(args).status().unwrap();
    assert!(opened.success(), "open {args:?}");
    std::thread::sleep(Duration::from_secs(8));
}

/// Those waiting once there was time to take one.
async fn waiting(shelf: &Shelf) -> Vec<String> {
    tokio::time::sleep(Duration::from_secs(5)).await;
    snapshots::waiting(shelf).unwrap().ids
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "presses keys on this Mac's own desktop"]
async fn both_shift_keys_take_the_front_window_and_nothing_else_does() {
    let folder = std::env::temp_dir().join(format!("snapshots-live-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("Shopping.txt");
    std::fs::write(&file, "Bread and butter\n").unwrap();
    let config = WorkerConfig {
        snapshots: true,
        snapshots_text: true,
        snapshots_never: vec!["Calculator".to_string()],
        ..WorkerConfig::default()
    };
    let shelf = Arc::new(Shelf::default());
    listen(config.into_shared(), shelf.clone(), |_| {});

    open(&["-a", "TextEdit", file.to_str().unwrap()]);
    two_capitals();
    assert!(waiting(&shelf).await.is_empty(), "typing takes none");

    both_shift_keys();
    let ids = waiting(&shelf).await;
    assert_eq!(ids.len(), 1, "one press is one SnapShot");
    let id = ids[0].clone();
    let asked = ClaimInput {
        id: id.clone(),
        used_ms_ago: Some(5),
    };
    let taken = snapshots::claim(&shelf, asked).await.unwrap().snapshot;
    let taken = taken.expect("the page gets it");
    assert_eq!(taken.app, "TextEdit");
    assert!(taken.title.contains("Shopping"), "{}", taken.title);
    let text = taken.text.unwrap_or_default();
    assert!(text.contains("Bread and butter"), "{text}");

    let mut picture = Vec::new();
    while (picture.len() as u64) < taken.size {
        let next = ReadInput {
            id: id.clone(),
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

    open(&["-a", "Calculator"]);
    both_shift_keys();
    let ids = waiting(&shelf).await;
    assert!(ids.is_empty(), "an app on the list is never captured");
    let _ = std::fs::remove_dir_all(&folder);
}
