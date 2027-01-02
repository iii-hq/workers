//! The screen as text and a tap by ref, over a stand-in SDK: the line that
//! reads runs as it is, and the screens are real ones of Android 17.

#![cfg(unix)]

use std::sync::Arc;

use android::emulators::Emulators;
use android::functions::ObserveOutput;
use iii_device_control::Gesture;
use iii_device_control::ON_THE_SCREEN;
use iii_device_control::android::observe::UNTRUSTED;
use iii_device_control::android::reading::{self, Seen};
use serde_json::json;

#[allow(dead_code)]
#[path = "support/sdk.rs"]
mod sdk;
use sdk::{Sdk, act, until};

const PHONE: &str = "Pixel_7";
const SEARCH: &str =
    include_str!("../../crates/device-control/src/android/observe/tests/android-17/search.xml");
const HOME: &str =
    include_str!("../../crates/device-control/src/android/observe/tests/android-17/home.xml");
/// Words of [`SEARCH`] that nobody but the agent who read it may get.
const WORDS: &str = "Navigate up";

/// What `dumpsys input` says while Android's settings search is in front.
/// `keyboard`: where one takes the touches.
fn windows(keyboard: &str) -> String {
    let window = |i: usize, name: &str, app: &str, touched: &str| {
        format!(
            "{i}: name={name}, id={i}, displayId=0, inputConfig=0x0, alpha=1, \
             frame=[0,0][1080,2400], globalScale=1, applicationInfo.name={app}, \
             applicationInfo.token=0x1, touchableRegion={touched}, ownerPid=1, ownerUid=1\n"
        )
    };
    let app = "ActivityRecord{1 u0 com.android.settings.intelligence/.Search t5}";
    format!(
        "  FocusedWindows:\n    displayId=0, name='a1 Search'\n  FocusRequests: <none>\n\
         \x20 Display: 0\n    logicalSize=1080x2400\n    Windows:\n{}{}\
         \x20 mMaximumObscuringOpacityForTouch: 0.8\n",
        window(0, "b2 InputMethod", "", keyboard),
        window(1, "a1 Search", app, "[0,0][1080,2400]"),
    )
}

fn lock(showing: bool) -> String {
    format!("    showing={showing}\n    screenState=SCREEN_STATE_ON\n")
}

async fn booted() -> Sdk {
    let sdk = Sdk::new();
    sdk.android_comes_up();
    sdk.write("lock", lock(false));
    sdk.write("windows", windows("<empty>"));
    sdk.write("xml", SEARCH);
    let e = &sdk.emulators;
    tokio::spawn(e.clone().watch_loop());
    e.boot(PHONE, true, false, &act(e, PHONE)).await.unwrap();
    sdk
}

async fn observe(e: &Arc<Emulators>, who: &str) -> Result<Arc<Seen>, String> {
    e.observe(PHONE, who, &act(e, PHONE)).await
}

async fn tap(e: &Arc<Emulators>, who: &str, r: &str) -> Result<(), String> {
    e.tap(PHONE, who, r, &act(e, PHONE)).await
}

fn ref_of(seen: &Seen, words: &str) -> String {
    let line = seen.observed.text().lines().find(|l| l.contains(words));
    let (_, rest) = line.unwrap().split_once("[ref=").unwrap();
    rest.split_once(']').unwrap().0.to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ref_is_tapped_for_whoever_read_the_screen() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    let seen = observe(e, "chat 1").await.unwrap();
    assert_eq!(seen.size, (1080, 2400));
    let output = ObserveOutput::from(seen.as_ref());
    assert_eq!(
        output.content[0],
        json!({"type": "text", "text": ON_THE_SCREEN})
    );
    assert_eq!(output.content[1]["text"], seen.observed.text());
    assert_eq!(seen.observed.text().lines().next(), Some(UNTRUSTED));
    let up = ref_of(&seen, WORDS);
    tap(e, "chat 1", &up).await.unwrap();
    let typed = sdk.typed();
    let [tapped] = typed.as_slice() else {
        panic!("{typed:?}")
    };
    let mut at = tapped.strip_prefix("input tap ").unwrap().split(' ');
    let mut next = || at.next().unwrap().parse::<u32>().unwrap();
    assert!(next() < 200 && next() < 300, "{tapped}");

    let never = tap(e, "chat 2", &up).await.unwrap_err();
    assert!(never.contains("you have no reading"), "{never}");
    observe(e, "chat 2").await.unwrap();
    let not_theirs = tap(e, "chat 2", &up).await.unwrap_err();
    assert!(not_theirs.contains("isn't from the last"), "{not_theirs}");
    // The device's end is the end of its screens.
    e.shutdown(PHONE, &act(e, PHONE)).await.unwrap();
    e.boot(PHONE, true, false, &act(e, PHONE)).await.unwrap();
    assert!(tap(e, "chat 1", &up).await.is_err());
    assert_eq!(sdk.typed().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_tapped_where_something_changed_or_lies_over_it() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    let up = ref_of(&observe(e, "chat 1").await.unwrap(), WORDS);
    let over = "[0,0][1080,400]";
    for (file, now, why) in [
        ("xml", HOME.to_string(), "has changed"),
        ("windows", windows(over), "lies over this element"),
        ("windows", String::new(), "doesn't say what lies over"),
        ("turned", "90".into(), "doesn't say what lies over"),
        ("lock", lock(true), "is locked"),
        ("lock", String::new(), "doesn't say whether"),
    ] {
        let before = std::fs::read(sdk.dir.path().join(file)).ok();
        sdk.write(file, now);
        let error = tap(e, "chat 1", &up).await.unwrap_err();
        assert!(error.starts_with("nothing was tapped: "), "{error}");
        assert!(error.contains(why), "{file}: {error}");
        match before {
            Some(before) => sdk.write(file, before),
            None => std::fs::remove_file(sdk.dir.path().join(file)).unwrap(),
        }
    }
    assert_eq!(sdk.typed(), [""; 0]);
    tap(e, "chat 1", &up).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_locked_device_is_not_read_and_no_error_repeats_the_screen() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    // Locked in the seconds the reading took.
    sdk.write("lock-later", lock(true));
    let _ = std::fs::remove_file(sdk.dir.path().join("asked"));
    let error = observe(e, "chat 1").await.err().unwrap();
    assert!(error.contains("is locked"), "{error}");
    std::fs::remove_file(sdk.dir.path().join("lock-later")).unwrap();
    sdk.write(
        "lock",
        "    showing=false\n    screenState=SCREEN_STATE_OFF\n",
    );
    let error = observe(e, "chat 1").await.err().unwrap();
    assert!(error.contains("screen is off"), "{error}");
    sdk.write("lock", lock(false));

    // adb ends badly after it gave a part of the screen.
    sdk.write("cut-off", "");
    let error = observe(e, "chat 1").await.err().unwrap();
    assert!(!error.contains(WORDS) && !error.contains('<'), "{error}");
    std::fs::remove_file(sdk.dir.path().join("cut-off")).unwrap();

    std::fs::remove_file(sdk.dir.path().join("xml")).unwrap();
    sdk.write("says", "ERROR: could not get idle state.\n");
    let error = observe(e, "chat 1").await.err().unwrap();
    assert!(error.contains("keeps moving"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whoever_comes_between_the_reading_and_the_tap_stops_it() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    let up = ref_of(&observe(e, "chat 1").await.unwrap(), WORDS);
    let slow = || sdk.write("slow", "");
    let go_on = || std::fs::remove_file(sdk.dir.path().join("slow")).unwrap();
    let begun = || sdk.dir.path().join("reading").exists();
    let tapping = || {
        let (e, up) = (e.clone(), up.clone());
        tokio::spawn(async move { tap(&e, "chat 1", &up).await })
    };

    slow();
    let tapped = tapping();
    until("the reading", begun).await;
    // A whole gesture of the same chat, over before the reading is.
    swipe(e, 100).await.unwrap();
    go_on();
    let error = tapped.await.unwrap().unwrap_err();
    assert!(error.contains("something else was done"), "{error}");

    std::fs::remove_file(sdk.dir.path().join("reading")).unwrap();
    slow();
    let tapped = tapping();
    until("the reading", begun).await;
    let key = Emulators::key(PHONE);
    assert!(e.controls.ask(&key, "window", 60, false).changed);
    assert!(e.controls.ask(&key, "window", 0, false).changed);
    go_on();
    assert!(tapped.await.unwrap().unwrap_err().contains("took control"));
    assert!(!sdk.read("typed").contains("input tap"));
}

async fn swipe(e: &Arc<Emulators>, duration_ms: u64) -> Result<(), String> {
    let swipe = Gesture {
        kind: "swipe",
        at: (500.0, 1500.0),
        to: Some((500.0, 500.0)),
        duration_ms: Some(duration_ms),
        ..Gesture::default()
    };
    let shell = e.shell(PHONE).await?;
    shell.play(swipe.steps(40)?, &act(e, PHONE)).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_already_runs_when_the_tap_begins_stops_it_too() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    let up = ref_of(&observe(e, "chat 1").await.unwrap(), WORDS);
    let swiping = tokio::spawn({
        let e = e.clone();
        async move { swipe(&e, 60_000).await }
    });
    until("the finger", || sdk.read("typed").contains("DOWN")).await;
    let error = tap(e, "chat 1", &up).await.unwrap_err();
    assert!(error.contains("right now"), "{error}");
    assert!(!swiping.is_finished());

    // Broken off by a person, it is over.
    let key = Emulators::key(PHONE);
    e.control(PHONE, "window", 60, false).await.unwrap();
    assert!(swiping.await.unwrap().is_err());
    e.control(PHONE, "window", 0, false).await.unwrap();
    assert!(e.controls.told(&key, None).is_none());
    tap(e, "chat 1", &up).await.unwrap();

    // A finger that is down between two calls of the live view.
    let shell = e.shell(PHONE).await.unwrap();
    let touch = |phase: &str| json!({ "op": "touch", "phase": phase, "x": 5, "y": 5 });
    let turn = act(e, PHONE).turn();
    shell.call(touch("down"), turn).await.unwrap();
    // A late release from the old turn cannot make the device look idle.
    shell.call(touch("up"), turn - 1).await.unwrap();
    let error = tap(e, "chat 1", &up).await.unwrap_err();
    assert!(error.contains("right now"), "{error}");
    shell.call(touch("up"), turn).await.unwrap();
    // A button is let go at once, whatever its phase is called.
    let back = json!({ "op": "button", "button": "volume_up", "phase": "down" });
    shell.call(back, turn).await.unwrap();
    tap(e, "chat 1", &up).await.unwrap();
    assert_eq!(sdk.read("typed").matches("input tap").count(), 2);

    // Whatever a broken reading left there goes with the device.
    e.shutdown(PHONE, &act(e, PHONE)).await.unwrap();
    assert!(sdk.read("adb-calls").contains(reading::FORGET));
}
