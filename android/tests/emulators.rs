//! The worker over a stand-in SDK: starting, driving and losing emulators.

#![cfg(unix)]

use std::sync::Arc;
use std::time::Duration;

use android::config::WorkerConfig;
use android::emulators::Emulators;
use iii_device_control::android::input;
use iii_device_control::{Caller, Doing, Gesture, room};
use serde_json::json;

#[path = "support/sdk.rs"]
mod sdk;
use sdk::{Sdk, act, act_of, screencap, until};

fn state(emulators: &Emulators, udid: &str) -> String {
    emulators.device(udid).unwrap().state
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_device_starts_runs_and_shuts_down() {
    let sdk = Sdk::new();
    let e = &sdk.emulators;
    tokio::spawn(e.clone().watch_loop());
    assert_eq!(state(e, "Pixel_7"), "Shutdown");
    assert_eq!(e.list().unwrap().len(), 2);
    assert_eq!(sdk.read("adb-calls"), "", "listing starts no program");

    let starting = tokio::spawn({
        let e = e.clone();
        async move {
            let act = act(&e, "Pixel_7");
            e.boot("Pixel_7", true, false, &act).await
        }
    });
    until("the emulator", || state(e, "Pixel_7") == "Booting").await;
    // Android isn't up: nothing can be done there, and it says so.
    let early = e.shell("Pixel_7").await.err().unwrap();
    assert!(early.contains("still starting"), "{early}");
    assert!(!starting.is_finished());
    sdk.android_comes_up();
    let device = starting.await.unwrap().unwrap();
    assert_eq!(
        (device.state.as_str(), device.name.as_str()),
        ("Booted", "Pixel 7")
    );

    // It has no window, brings no old data back, and reports to our adb.
    let started = sdk.read("emulator-calls");
    assert!(
        started.starts_with(&format!("{} 0 -avd Pixel_7 -port 5", sdk.adb_port)),
        "{started}"
    );
    for option in ["-no-window", "-no-snapshot"] {
        assert!(started.contains(option), "{started}");
    }

    // One takes 4 GB: a second one is refused until this one is gone.
    let second = e
        .boot("Tablet", true, false, &act(e, "Tablet"))
        .await
        .unwrap_err();
    assert!(second.contains("max_booted 1"), "{second}");
    // Asking for one that runs starts nothing.
    e.boot("Pixel_7", true, false, &act(e, "Pixel_7"))
        .await
        .unwrap();
    assert_eq!(sdk.read("emulator-calls").lines().count(), 1);

    let device = e.shutdown("Pixel_7", &act(e, "Pixel_7")).await.unwrap();
    assert_eq!(device.state, "Shutdown");
    let gone = e.shell("Pixel_7").await.err().unwrap();
    assert!(gone.contains("shut down"), "{gone}");

    // No call could ever have reached a phone.
    let calls = sdk.read("adb-calls");
    let ours = format!("{} 0 0 0 ", sdk.adb_port);
    for call in calls.lines() {
        let ours = call.strip_prefix(&ours).unwrap_or_else(|| panic!("{call}"));
        let named = ours.starts_with("-s emulator-5");
        assert!(
            named || ["start-server", "devices"].contains(&ours),
            "{call}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_that_fails_says_why_and_leaves_nothing() {
    let sdk = Sdk::new();
    let e = &sdk.emulators;
    sdk.write(
        "fails",
        "INFO         | Android emulator version 36.3.10.0\nERROR        | Not enough space to create userdata partition.\n",
    );
    let error = e
        .boot("Pixel_7", true, false, &act(e, "Pixel_7"))
        .await
        .unwrap_err();
    assert!(error.contains("room on the disk"), "{error}");
    assert_eq!(state(e, "Pixel_7"), "Shutdown");
    until("the note of it to go", || {
        sdk.read("data/running.json") == "{}"
    })
    .await;
    // The next one is not held back by it.
    std::fs::remove_file(sdk.dir.path().join("fails")).unwrap();
    sdk.android_comes_up();
    tokio::spawn(e.clone().watch_loop());
    e.boot("Pixel_7", true, false, &act(e, "Pixel_7"))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_missing_is_named() {
    let sdk = Sdk::new();
    let e = &sdk.emulators;
    let image = sdk.dir.path().join("sdk/system-images");
    std::fs::remove_dir_all(image).unwrap();
    let error = e
        .boot("Pixel_7", true, false, &act(e, "Pixel_7"))
        .await
        .unwrap_err();
    assert!(error.contains("SDK Manager"), "{error}");
    assert_eq!(sdk.read("emulator-calls"), "");
    std::fs::remove_dir_all(sdk.dir.path().join("sdk")).unwrap();
    std::fs::remove_dir_all(sdk.dir.path().join("avd")).unwrap();
    let error = e.list().unwrap_err();
    assert!(error.contains("no Android tools found"), "{error}");
}

async fn booted() -> Sdk {
    let sdk = Sdk::new();
    sdk.android_comes_up();
    let e = &sdk.emulators;
    tokio::spawn(e.clone().watch_loop());
    e.boot("Pixel_7", true, false, &act(e, "Pixel_7"))
        .await
        .unwrap();
    sdk
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn touches_and_text_reach_the_shell_in_order() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    let shell = e.shell("Pixel_7").await.unwrap();
    let act = act(e, "Pixel_7");
    let tap = Gesture {
        kind: "tap",
        at: (540.0, 1200.0),
        ..Gesture::default()
    };
    shell.play(tap.steps(40).unwrap(), &act).await.unwrap();
    let text = input::text("Hi there\n").unwrap();
    let text = text.into_iter().map(|c| (c, 0)).collect();
    shell.play(text, &act).await.unwrap();
    let back = json!({ "op": "button", "button": "back", "phase": "down" });
    shell.call(back, 0).await.unwrap();
    assert_eq!(
        sdk.typed(),
        [
            "input motionevent DOWN 540 1200",
            "input motionevent UP 540 1200",
            "input text 'Hi%sthere'",
            "input keyevent 66",
            "input keyevent 4",
        ]
    );
    // The same shell for all of it.
    let shells = sdk.read("adb-calls");
    assert_eq!(shells.matches("shell -T").count(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_person_who_takes_control_stops_the_agent_and_lifts_its_finger() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    let swiping = tokio::spawn({
        let (e, act) = (e.clone(), act(e, "Pixel_7"));
        async move {
            let swipe = Gesture {
                kind: "swipe",
                at: (500.0, 2000.0),
                to: Some((500.0, 200.0)),
                duration_ms: Some(20_000),
                ..Gesture::default()
            };
            let shell = e.shell("Pixel_7").await.unwrap();
            shell.play(swipe.steps(40).unwrap(), &act).await
        }
    });
    until("the finger to move", || sdk.typed().len() > 3).await;
    let asked = e.control("Pixel_7", "window", 30, false).await.unwrap();
    assert!(asked.control.unwrap().yours);
    let stopped = swiping.await.unwrap().unwrap_err();
    assert!(stopped.contains("took control"), "{stopped}");
    until("the finger to be lifted", || {
        sdk.typed().last().is_some_and(|l| l.contains(" UP 500 "))
    })
    .await;
    // Where it was, not where the swipe would have ended.
    let last = sdk.typed().pop().unwrap();
    let y: i64 = last.rsplit(' ').next().unwrap().parse().unwrap();
    assert!(y > 1000, "{last}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pictures_are_saved_and_shown_live() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    sdk.write("screen", screencap(108, 240, 90));
    let shot = e
        .screenshot("Pixel_7", true, &act(e, "Pixel_7"))
        .await
        .unwrap();
    assert_eq!((shot.width, shot.height), (108, 240));
    assert_eq!(shot.preview.unwrap().1, 240);
    assert_eq!(e.media().list(Some("Pixel_7"))[0].name, shot.media.name);

    let first = e.watch("Pixel_7", false).await.unwrap();
    assert_eq!(first.screen, (108, 240));
    // The same screen is no new picture, another one is.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let screen = e.screen("Pixel_7").unwrap();
    assert_eq!(screen.latest().unwrap().seq, first.seq);
    sdk.write("screen", screencap(240, 108, 200));
    until("the turned screen", || {
        screen.latest().is_some_and(|f| f.screen == (240, 108))
    })
    .await;
    // An emulator that is gone ends the live view, with a word.
    e.shutdown("Pixel_7", &act(e, "Pixel_7")).await.unwrap();
    assert!(
        e.watch("Pixel_7", false)
            .await
            .unwrap_err()
            .contains("shut down")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_screen_that_forbids_pictures_says_so() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    sdk.write("screen", "");
    let act = act(e, "Pixel_7");
    let error = e.screenshot("Pixel_7", true, &act).await.err().unwrap();
    assert!(error.contains("forbids pictures"), "{error}");
    let error = e.watch("Pixel_7", false).await.unwrap_err();
    assert!(error.contains("forbids pictures"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recording_is_on_the_list_when_it_is_whole() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    let act = act(e, "Pixel_7");
    assert!(e.recording_stop("Pixel_7").await.unwrap().is_none());
    let name = e.recording_start("Pixel_7", &act).await.unwrap();
    assert!(e.recordings.devices().contains("Pixel_7"));
    let calls = sdk.read("adb-calls");
    assert!(
        calls.contains("emu screenrecord start --time-limit 600 /"),
        "{calls}"
    );
    // Half a film is neither shown nor deleted, and there is one at a time.
    assert!(e.media_list(None).is_empty());
    assert!(e.media_delete(&name).await.is_err());
    let second = e.recording_start("Pixel_7", &act).await.unwrap_err();
    assert!(second.contains("already"), "{second}");

    let (media, _) = e.recording_stop("Pixel_7").await.unwrap().unwrap();
    assert_eq!((media.name.as_str(), media.bytes), (name.as_str(), 10));
    assert_eq!(media.mime, "video/webm");
    assert_eq!(e.media_list(Some("Pixel_7"))[0].name, name);
    assert!(e.recordings.devices().is_empty());
    assert!(e.media_delete(&name).await.unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_console_refuses_is_no_recording() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    // Somebody records by hand.
    sdk.write("recording", "");
    let act = act(e, "Pixel_7");
    let error = e.recording_start("Pixel_7", &act).await.unwrap_err();
    assert!(error.contains("Recording has already started"), "{error}");
    assert!(e.recordings.devices().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recording_ends_when_a_person_takes_control_or_the_device_goes() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    let name = e
        .recording_start("Pixel_7", &act(e, "Pixel_7"))
        .await
        .unwrap();
    e.control("Pixel_7", "window", 30, false).await.unwrap();
    assert!(e.recordings.devices().is_empty(), "an agent sees no more");
    until("the film to be whole", || {
        let film = sdk.dir.path().join("data/media").join(&name);
        std::fs::read(film).is_ok_and(|film| film == b"webm whole")
    })
    .await;

    // What a person records goes on, until the emulator ends.
    let person = Caller {
        chat: None,
        holder: Some("window"),
    };
    let key = Emulators::key("Pixel_7");
    let begin = || e.controls.begin(&key, person, Doing::Using).unwrap();
    let name = e.recording_start("Pixel_7", &begin()).await.unwrap();
    e.control("Pixel_7", "window", 0, false).await.unwrap();
    e.control("Pixel_7", "another", 30, false).await.unwrap();
    assert!(e.recordings.devices().contains("Pixel_7"));
    e.control("Pixel_7", "another", 0, false).await.unwrap();
    e.shutdown("Pixel_7", &begin()).await.unwrap();
    let films = e.media_list(None);
    let film = films.iter().find(|m| m.name == name).unwrap();
    assert_eq!(film.bytes, 10, "ended before the emulator was");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_film_is_waited_for_by_everybody_who_ends_it() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    let act = act(e, "Pixel_7");
    let name = e.recording_start("Pixel_7", &act).await.unwrap();
    // The emulator takes a second to end it.
    sdk.write("slow-stop", "");
    let stopping = tokio::spawn({
        let e = e.clone();
        async move { e.recording_stop("Pixel_7").await }
    });
    until("the stop to be asked for", || {
        sdk.read("adb-calls").contains("emu screenrecord stop")
    })
    .await;
    // Until then it is no film, and a shutdown doesn't cut it off.
    assert!(e.media_list(None).is_empty());
    assert!(e.media_delete(&name).await.is_err());
    e.shutdown("Pixel_7", &act).await.unwrap();
    let (media, _) = stopping.await.unwrap().unwrap().unwrap();
    assert_eq!((media.name, media.bytes), (name, 10));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recording_ends_at_its_own_limit_and_keeps_the_device_on() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    let config = e.config.load_full();
    e.config.store(Arc::new(WorkerConfig {
        max_recording_seconds: 3,
        ..(*config).clone()
    }));
    let name = e
        .recording_start("Pixel_7", &act(e, "Pixel_7"))
        .await
        .unwrap();
    // A longer limit, and another folder, are for the next one.
    e.config.store(Arc::new(WorkerConfig {
        data_dir: sdk.dir.path().join("other").to_string_lossy().into_owned(),
        ..(*config).clone()
    }));
    tokio::time::sleep(Duration::from_millis(500)).await;
    e.give_up_unused(Duration::from_secs(20));
    assert_eq!(state(e, "Pixel_7"), "Booted");
    until("the limit", || e.recordings.devices().is_empty()).await;
    let film = sdk.dir.path().join("data/media").join(name);
    assert_eq!(std::fs::read(film).unwrap(), b"webm whole");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recording_survives_the_end_of_its_emulator_and_of_the_worker() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    e.recording_start("Pixel_7", &act(e, "Pixel_7"))
        .await
        .unwrap();
    let pid: i32 = sdk.read("pid").trim().parse().unwrap();
    // SAFETY: plain kill(2) on the stand-in this test started.
    unsafe { libc::kill(pid, libc::SIGKILL) };
    until("what there is of the film", || {
        e.media_list(None).len() == 1 && state(e, "Pixel_7") == "Shutdown"
    })
    .await;

    let sdk = booted().await;
    let e = &sdk.emulators;
    e.recording_start("Pixel_7", &act(e, "Pixel_7"))
        .await
        .unwrap();
    e.leave().await;
    assert_eq!(e.media_list(None)[0].bytes, 10);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recording_needs_room() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    let config = e.config.load_full();
    e.config.store(Arc::new(WorkerConfig {
        min_free_disk_gb: 1024,
        max_media_gb: 0,
        ..(*config).clone()
    }));
    if room::free_disk(sdk.dir.path()).is_some_and(|free| free < 1024 * room::GB) {
        let act = act(e, "Pixel_7");
        let error = e.recording_start("Pixel_7", &act).await.unwrap_err();
        assert!(error.contains("disk"), "{error}");
    }
    assert!(!sdk.read("adb-calls").contains("screenrecord start"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_fingers_go_through_the_console_and_are_lifted_when_stopped() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    let pinch = |ms: u64| Gesture {
        kind: "pinch",
        at: (540.0, 1200.0),
        distances: Some((216.0, 648.0)),
        duration_ms: Some(ms),
        ..Gesture::default()
    };
    let shell = e.shell("Pixel_7").await.unwrap();
    let steps = pinch(200).steps(40).unwrap();
    shell.play(steps, &act(e, "Pixel_7")).await.unwrap();
    let up = "SLOT:0 EV_ABS:ABS_MT_TRACKING_ID:-1 EV_ABS:ABS_MT_SLOT:1 EV_ABS:ABS_MT_TRACKING_ID:-1 EV_SYN:0:0";
    let fingers = sdk.read("fingers");
    let lines: Vec<&str> = fingers.lines().collect();
    assert!(lines[0].contains("TRACKING_ID:2"), "{fingers}");
    assert!(lines.last().unwrap().ends_with(up), "{fingers}");
    assert!(sdk.typed().is_empty(), "none of it by `input`");

    let pinching = tokio::spawn({
        let (e, act) = (e.clone(), act(e, "Pixel_7"));
        let steps = pinch(20_000).steps(40).unwrap();
        async move { e.shell("Pixel_7").await.unwrap().play(steps, &act).await }
    });
    let before = lines.len();
    until("the fingers to move", || {
        sdk.read("fingers").lines().count() > before + 3
    })
    .await;
    e.control("Pixel_7", "window", 30, false).await.unwrap();
    assert!(pinching.await.unwrap().is_err());
    until("both to be lifted", || {
        sdk.read("fingers").trim_end().ends_with(up)
    })
    .await;
    e.control("Pixel_7", "window", 0, false).await.unwrap();

    // Pressed by hand, nobody plays on: control itself has to lift them, and a
    // move that comes late presses nothing.
    sdk.write("turned", "90");
    let by_hand = |phase: &str| json!({ "op": "touch", "phase": phase, "x": 960, "y": 810, "x2": 1440, "y2": 270 });
    shell.call(by_hand("down"), 0).await.unwrap();
    let down = sdk.read("fingers");
    let down = down.lines().last().unwrap();
    assert!(
        down.contains("POSITION_X:8192 EV_ABS:ABS_MT_POSITION_Y:13107"),
        "{down}"
    );
    e.control("Pixel_7", "window", 30, false).await.unwrap();
    assert!(sdk.read("fingers").trim_end().ends_with(up));
    let lifted = sdk.read("fingers");
    shell.call(by_hand("move"), 0).await.unwrap();
    assert_eq!(sdk.read("fingers"), lifted);

    // One finger is `input`'s again.
    let tap = Gesture {
        kind: "tap",
        at: (1.0, 2.0),
        ..Gesture::default()
    };
    e.control("Pixel_7", "window", 0, false).await.unwrap();
    let act = act(e, "Pixel_7");
    shell.play(tap.steps(40).unwrap(), &act).await.unwrap();
    assert_eq!(sdk.typed()[0], "input motionevent DOWN 1 2");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_emulator_is_found_again_after_a_restart() {
    let sdk = booted().await;
    let again = sdk.restarted();
    again.adopt().await;
    tokio::spawn(again.clone().watch_loop());
    until("the emulator of before", || {
        state(&again, "Pixel_7") == "Booted"
    })
    .await;
    assert_eq!(sdk.read("emulator-calls").lines().count(), 1);

    // Another device answers at that port: it is not taken for ours.
    sdk.write("avd-name", "Something_else\r\n");
    let stranger = sdk.restarted();
    stranger.adopt().await;
    assert_eq!(state(&stranger, "Pixel_7"), "Shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_emulator_that_ends_by_itself_is_noticed() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    let pid: i32 = sdk.read("pid").trim().parse().unwrap();
    // SAFETY: plain kill(2) on the stand-in emulator.
    unsafe { libc::kill(pid, libc::SIGKILL) };
    until("its end", || state(e, "Pixel_7") == "Shutdown").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_emulator_our_adb_server_forgot_is_made_known_again() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    sdk.write("screen", screencap(10, 20, 0));
    let forget = || std::fs::remove_file(sdk.dir.path().join("server-knows")).unwrap();
    // `killall adb`, say.
    forget();
    let act = act(e, "Pixel_7");
    e.screenshot("Pixel_7", false, &act).await.unwrap();
    forget();
    let shell = e.shell("Pixel_7").await.unwrap();
    shell
        .call(input::chord(&["enter".into()]).unwrap(), 0)
        .await
        .unwrap();
    assert_eq!(sdk.typed(), ["input keyevent 66"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_program_on_the_device_complains_of_is_told() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    sdk.write(
        "shell-fails",
        "Starting: Intent { act=android.intent.action.VIEW dat=x: }\nError: Activity not started, unable to resolve Intent\n",
    );
    let error = e.run("Pixel_7", "am start x", &act(e, "Pixel_7")).await;
    assert!(error.unwrap_err().contains("unable to resolve"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_android_that_takes_no_touches_is_refused() {
    let sdk = Sdk::new();
    let e = &sdk.emulators;
    let image = "system-images/android-28/default/x86_64/";
    std::fs::create_dir_all(sdk.dir.path().join("sdk").join(image)).unwrap();
    sdk.write(
        "avd/Tablet.avd/config.ini",
        format!("image.sysdir.1={image}\n"),
    );
    let error = e
        .boot("Tablet", true, false, &act(e, "Tablet"))
        .await
        .unwrap_err();
    assert!(error.contains("older than 10"), "{error}");
    assert_eq!(sdk.read("emulator-calls"), "");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_device_an_agent_started_and_nobody_uses_is_shut_down() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    e.give_up_unused(Duration::from_secs(3_600));
    assert_eq!(state(e, "Pixel_7"), "Booted");
    // A restart of the worker doesn't make it a person's.
    let again = sdk.restarted();
    again.adopt().await;
    tokio::spawn(again.clone().watch_loop());
    until("the emulator of before", || {
        state(&again, "Pixel_7") == "Booted"
    })
    .await;
    again.give_up_unused(Duration::ZERO);
    until("its end", || state(&again, "Pixel_7") == "Shutdown").await;
    let key = Emulators::key("Pixel_7");
    until("the note", || again.controls.given_up(&key).is_some()).await;
    let told = again.shell("Pixel_7").await.err().unwrap();
    assert!(told.contains("nobody used it"), "{told}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_device_a_person_started_is_never_shut_down_for_them() {
    let sdk = Sdk::new();
    sdk.android_comes_up();
    let e = &sdk.emulators;
    tokio::spawn(e.clone().watch_loop());
    let person = Caller {
        chat: None,
        holder: None,
    };
    let key = Emulators::key("Pixel_7");
    let act = e.controls.begin(&key, person, Doing::Using).unwrap();
    e.boot("Pixel_7", true, false, &act).await.unwrap();
    drop(act);
    assert!(e.controls.unused(Duration::ZERO).is_empty());
    assert_eq!(state(e, "Pixel_7"), "Booted");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_chat_waits_and_learns_whose_device_it_is() {
    let sdk = booted().await;
    let e = &sdk.emulators;
    assert!(act(e, "Pixel_7").did());
    let error = act_of("2", e, "Pixel_7").err().unwrap();
    assert!(error.contains("the chat 'Chat 1'"), "{error}");
    assert!(act_of("2", e, "Tablet").is_ok());
    // Shut down, it is nobody's.
    e.shutdown("Pixel_7", &act(e, "Pixel_7")).await.unwrap();
    until("the act to end", || act_of("2", e, "Pixel_7").is_ok()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_without_room_is_refused_but_for_a_person_who_insists() {
    let sdk = Sdk::new();
    sdk.android_comes_up();
    let e = &sdk.emulators;
    tokio::spawn(e.clone().watch_loop());
    let config = WorkerConfig {
        // More than any machine has.
        min_free_disk_gb: 1_000_000,
        ..(*e.config.load_full()).clone()
    };
    e.config.store(Arc::new(config));
    for anyway in [false, true] {
        let agent = act(e, "Pixel_7");
        let error = e.boot("Pixel_7", true, anyway, &agent).await.unwrap_err();
        assert!(error.starts_with(room::NO_ROOM), "{error}");
    }
    assert_eq!(sdk.read("emulator-calls"), "");
    let person = Caller {
        chat: None,
        holder: None,
    };
    let key = Emulators::key("Pixel_7");
    let act = e.controls.begin(&key, person, Doing::Using).unwrap();
    e.boot("Pixel_7", true, true, &act).await.unwrap();
}

#[tokio::test]
async fn what_devices_that_are_gone_left_is_told_and_deleted() {
    let sdk = Sdk::new();
    let e = &sdk.emulators;
    let media = e.media().root;
    for (device, file, size) in [
        ("Pixel_7", "screenshot-1.png", 5),
        ("Gone", "screenshot-2.png", 7),
        ("Gone", "recording-3.webm", 11),
        // Nothing this worker made: never told, never deleted.
        ("Gone", "notes.txt", 100),
    ] {
        std::fs::create_dir_all(media.join(device)).unwrap();
        std::fs::write(media.join(device).join(file), vec![0; size]).unwrap();
    }
    let told = e.storage().await.unwrap().left_over;
    assert_eq!((told.count, told.bytes), (2, 18));
    assert_eq!(e.delete_left_over().await.unwrap(), told);
    assert_eq!(e.storage().await.unwrap().left_over.count, 0);
    assert_eq!(e.media_list(None).len(), 1);
    assert!(media.join("Gone/notes.txt").exists());
}

#[tokio::test]
async fn what_the_devices_take_is_told() {
    let sdk = Sdk::new();
    sdk.write("avd/Pixel_7.avd/userdata.img", vec![1; 200_000]);
    let storage = sdk.emulators.storage().await.unwrap();
    let phone = storage.devices.iter().find(|d| d.udid == "Pixel_7");
    assert!(phone.unwrap().bytes >= 200_000);
    assert!(!phone.unwrap().ours);
    assert!(storage.free_bytes.unwrap() > 0);
}
