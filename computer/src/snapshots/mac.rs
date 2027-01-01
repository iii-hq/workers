//! The Mac's half: look at the modifier keys, and capture the window in front.
//!
//! The keys are looked at 50 times a second instead of listened to: a
//! listener needs the Input Monitoring permission, and this doesn't. It learns
//! which modifiers are down and how many keys were typed, never which.

use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::{Command, Stdio};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use xa11y_core::Rect;
use xcap::Window;

use super::keys::Pair;
use super::list::{Listed, windows_of};
use super::shelf::{Shelf, SnapShot};
use super::window::{Seen, app_of, encode, front, is_excluded};
use crate::config::{SharedConfig, WorkerConfig};
use crate::driver::native::preflight_screen_capture;
use crate::semantic::{platform, window_text};

const LOOK_EVERY: Duration = Duration::from_millis(20);
const LOOK_WHILE_OFF: Duration = Duration::from_secs(1);
/// Looks between two times the shelf is tidied: a minute.
const TIDY_AFTER: u32 = 3_000;
/// The picture waits for the text this long.
const TEXT_WITHIN: Duration = Duration::from_secs(2);
/// To hand over what was read by then.
const TEXT_GRACE: Duration = Duration::from_millis(200);

const NO_WINDOW: &str = "This window can't be captured.";
const NOT_ALLOWED: &str = "macOS doesn't let iii see windows yet. Turn it on in System Settings, \
     Privacy & Security, Screen Recording, then restart the computer worker.";

/// macOS's own sound for a screenshot, and the one for an error.
const TAKEN_SOUND: &str = "/System/Library/Components/CoreAudio.component/Contents/SharedSupport/\
     SystemSounds/system/Screen Capture.aif";
const FAILED_SOUND: &str = "/System/Library/Sounds/Basso.aiff";

/// `kCGEventSourceStateCombinedSessionState`.
const SESSION: i32 = 0;
/// `kCGEventKeyDown`. A modifier is none of these.
const KEY_DOWN: u32 = 10;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceFlagsState(state: i32) -> u64;
    fn CGEventSourceCounterForEventType(state: i32, event: u32) -> u32;
}

unsafe extern "C" {
    /// Of libproc, a part of libSystem.
    fn proc_pidpath(pid: i32, buffer: *mut c_void, size: u32) -> i32;
}

pub fn listen(config: SharedConfig, shelf: Arc<Shelf>, tell: impl Fn(String) + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("snapshots".to_string())
        .spawn(move || watch(&config, &shelf, tell));
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "SnapShots: the shortcut can't be listened for");
    }
}

fn watch(config: &SharedConfig, shelf: &Shelf, tell: impl Fn(String)) {
    let mut pair = Pair::default();
    let mut shortcut = None;
    let mut looks = 0u32;
    loop {
        let settings = config.load_full();
        if !settings.snapshots {
            shelf.clear();
            shortcut = None;
            std::thread::sleep(LOOK_WHILE_OFF);
            continue;
        }
        if shortcut.replace(settings.snapshots_shortcut) != Some(settings.snapshots_shortcut) {
            pair = Pair::default();
        }
        // SAFETY: both only read counters of the window server.
        let (down, typed) = unsafe {
            (
                CGEventSourceFlagsState(SESSION),
                CGEventSourceCounterForEventType(SESSION, KEY_DOWN),
            )
        };
        let (left, right) = settings.snapshots_shortcut.bits();
        if pair.pressed(down & left != 0, down & right != 0, typed) {
            // One that goes wrong must not end the shortcut.
            let taken = catch_unwind(AssertUnwindSafe(|| take(&settings)));
            match taken.unwrap_or_else(|_| Err(NO_WINDOW.to_string())) {
                Ok(shot) => {
                    play(TAKEN_SOUND);
                    tell(shelf.add(shot));
                }
                Err(why) => {
                    tracing::info!(why, "no SnapShot was taken");
                    play(FAILED_SOUND);
                    say(&why);
                }
            }
        }
        looks += 1;
        if looks >= TIDY_AFTER {
            looks = 0;
            shelf.tidy();
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

/// The front window of the app in front, or a sentence for the person.
fn take(settings: &WorkerConfig) -> Result<SnapShot, String> {
    // Asks macOS, which shows its question once.
    if settings.screen_capture_preflight && preflight_screen_capture().is_err() {
        return Err(NOT_ALLOWED.to_string());
    }
    let no_window = |e: xcap::XCapError| {
        tracing::warn!(error = %e, "SnapShots: xcap failed");
        NO_WINDOW.to_string()
    };
    let all = Window::all().map_err(no_window)?;
    let in_front = |w: &&Window| w.is_focused().unwrap_or(false);
    let pid = all
        .iter()
        .find(in_front)
        .and_then(|w| w.pid().ok())
        .ok_or_else(|| NO_WINDOW.to_string())?;
    let mut windows = windows_of(pid);
    let seen: Vec<Seen> = windows.iter().map(|w| w.seen.clone()).collect();
    let at = front(&seen)
        .filter(|&at| seen[at].allowed)
        .ok_or_else(|| NO_WINDOW.to_string())?;
    let Listed {
        id,
        app,
        bounds,
        seen: Seen { title, .. },
    } = windows.swap_remove(at);
    let window = all
        .into_iter()
        .find(|w| w.id().is_ok_and(|its| its == id))
        .ok_or_else(|| NO_WINDOW.to_string())?;
    // An app that hides what it is may be one of those never captured.
    let program = program_of(pid).ok_or_else(|| NO_WINDOW.to_string())?;
    if is_excluded(&[&app, app_of(&program)], &settings.snapshots_never) {
        return Err(format!(
            "{app} is on the list of apps that are never captured."
        ));
    }
    let picture = encode(window.capture_image().map_err(no_window)?).map_err(|e| {
        tracing::warn!(error = %e, "SnapShots: no picture");
        NO_WINDOW.to_string()
    })?;
    let text = if settings.snapshots_text {
        text_of(pid, title.clone(), bounds)
    } else {
        None
    };
    Ok(SnapShot {
        app,
        title,
        picture,
        text,
    })
}

/// What the window says, or `None`. An app that hangs keeps its own thread
/// waiting, never the shortcut.
fn text_of(pid: u32, title: String, bounds: Rect) -> Option<String> {
    let (tell, told) = mpsc::channel();
    std::thread::spawn(move || {
        let deadline = Instant::now() + TEXT_WITHIN;
        let _ = tell.send(window_text(
            &platform::factory(),
            pid,
            &title,
            bounds,
            deadline,
        ));
    });
    match told.recv_timeout(TEXT_WITHIN + TEXT_GRACE) {
        Ok(Ok(text)) => text,
        Ok(Err(e)) => {
            tracing::info!(error = %e.into_iii(), "a SnapShot without its text");
            None
        }
        Err(_) => {
            tracing::info!("a SnapShot without its text: the app took too long");
            None
        }
    }
}

/// The path of the program that runs as `pid`.
fn program_of(pid: u32) -> Option<String> {
    // PROC_PIDPATHINFO_MAXSIZE
    let mut path = vec![0u8; 4096];
    // SAFETY: it writes at most `size` bytes, and answers how many.
    let length = unsafe {
        proc_pidpath(
            i32::try_from(pid).ok()?,
            path.as_mut_ptr().cast(),
            path.len() as u32,
        )
    };
    let length = usize::try_from(length).ok().filter(|&n| n > 0)?;
    path.truncate(length);
    String::from_utf8(path).ok()
}

fn play(sound: &str) {
    run("/usr/bin/afplay", &[sound]);
}

/// A notification: the person is in another app, and the console may be closed.
fn say(what: &str) {
    run(
        "/usr/bin/osascript",
        &[
            "-e",
            "on run argv",
            "-e",
            "display notification (item 1 of argv) with title \"SnapShot\"",
            "-e",
            "end run",
            what,
        ],
    );
}

/// Without waiting for it, on a thread that collects it when it ended.
fn run(program: &'static str, args: &[&str]) {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    std::thread::spawn(move || {
        let _ = command.status();
    });
}
