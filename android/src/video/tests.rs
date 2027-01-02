//! The worker over the stand-in SDK. All video and touches here are made up.

use super::*;
use bytes::Bytes;
use futures_util::StreamExt;
use iii_device_control::android::scrcpy::VERSION;
use iii_device_control::avc::{self, DELTA, DESCRIPTION, KEY, META};
use iii_device_control::{Caller, Doing};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::functions::{PRIVATE, PictureSize, TouchInput};

#[allow(dead_code)]
#[path = "../../tests/support/sdk.rs"]
mod sdk;
use sdk::{Sdk, act, until};

const PHONE: &str = "Pixel_7";
// SHA-256 of "test-only". Never download a server for these tests.
const SUM: &str = "bb310ae75eb4a77421ea0d52b9db9a10d93be149185126cbfdada35d55c970e9";
const WAIT: Duration = Duration::from_secs(8);

fn person(e: &Emulators) -> Act {
    let caller = Caller {
        chat: None,
        holder: Some("viewer"),
    };
    e.controls
        .begin(&Emulators::key(PHONE), caller, Doing::Looking)
        .unwrap()
}

fn enable(e: &Emulators) {
    let mut cfg = (*e.config.load_full()).clone();
    cfg.live_view = LiveView::Video;
    e.config.store(Arc::new(cfg));
}

fn cache() -> String {
    format!("data/scrcpy-server-v{VERSION}")
}

async fn boot() -> (Sdk, TcpListener) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let sdk = Sdk::with_server(Some(listener.local_addr().unwrap().port()));
    let e = sdk.emulators.clone();
    sdk.android_comes_up();
    tokio::spawn(e.clone().watch_loop());
    let doing = act(&e, PHONE);
    let booted = e.boot(PHONE, true, false, &doing);
    tokio::pin!(booted);
    // Asked before the emulator runs, the worker tells adb's server of it. That
    // must not wait here as the first connection of a video.
    loop {
        tokio::select! {
            up = &mut booted => { up.unwrap(); break }
            told = listener.accept() => {
                let words = request(&mut told.unwrap().0).await;
                assert!(words.starts_with("host:emulator:"), "{words}");
            }
        }
    }
    sdk.write(&cache(), "test-only");
    sdk.write("sum", SUM);
    sdk.write(
        "lock",
        "    showing=false\n    screenState=SCREEN_STATE_ON\n",
    );
    (sdk, listener)
}

async fn request(socket: &mut TcpStream) -> String {
    let mut head = [0; 4];
    socket.read_exact(&mut head).await.unwrap();
    let len = usize::from_str_radix(std::str::from_utf8(&head).unwrap(), 16).unwrap();
    let mut words = vec![0; len];
    socket.read_exact(&mut words).await.unwrap();
    String::from_utf8(words).unwrap()
}

async fn streams(sdk: &Sdk, adb: &TcpListener) -> (TcpStream, TcpStream) {
    let (_, port) = sdk.emulators.reach(PHONE).unwrap();
    until("server", || sdk.read("adb-calls").contains("scid=")).await;
    let calls = sdk.read("adb-calls");
    let mark = calls
        .split_once("scid=")
        .unwrap()
        .1
        .split_whitespace()
        .next()
        .unwrap();
    let mut sockets = Vec::new();
    for attempt in 0..3 {
        let mut socket = loop {
            let (mut socket, _) = adb.accept().await.unwrap();
            let words = request(&mut socket).await;
            if !words.starts_with("host:emulator:") {
                assert_eq!(words, format!("host:transport:emulator-{port}"));
                break socket;
            }
        };
        socket.write_all(b"OKAY").await.unwrap();
        assert_eq!(
            request(&mut socket).await,
            format!("localabstract:scrcpy_{mark}")
        );
        if attempt == 0 {
            socket.write_all(b"FAIL0004wait").await.unwrap();
        } else {
            socket.write_all(b"OKAY").await.unwrap();
            sockets.push(socket);
        }
    }
    let mut video = sockets.remove(0);
    video.write_all(b"\0h264").await.unwrap();
    video.write_u64((1 << 63) | 720).await.unwrap();
    video.write_u32(1600).await.unwrap();
    for (flags, data) in [
        (
            1u64 << 62,
            &[0, 0, 1, 0x67, 0x42, 0xc0, 0x1f, 0, 0, 1, 0x68, 0xce][..],
        ),
        (1 << 61, &[0, 0, 1, 0x65, 9]),
        (0, &[0, 0, 1, 0x41, 8]),
    ] {
        video.write_u64(flags).await.unwrap();
        video.write_u32(data.len() as u32).await.unwrap();
        video.write_all(data).await.unwrap();
    }
    (video, sockets.remove(0))
}

async fn start(sdk: &Sdk, adb: &TcpListener) -> (InputStream, TcpStream, TcpStream) {
    let e = &sdk.emulators;
    enable(e);
    let (picture, (video, hand)) = timeout(WAIT, async {
        tokio::join!(e.view(PHONE, person(e), SUM), streams(sdk, adb))
    })
    .await
    .unwrap();
    (picture.unwrap(), video, hand)
}

async fn frame(stream: &mut InputStream) -> Bytes {
    timeout(WAIT, stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}

async fn clean(sdk: &Sdk) {
    until("the server to end", || {
        !sdk.emulators.videos.lock().sessions.contains_key(PHONE)
    })
    .await;
    let calls = sdk.read("adb-calls");
    // The start line itself says `tunnel_forward=true`; adb is never asked for one.
    assert!(
        !calls.contains(" forward ") && !calls.contains(" reverse ") && !calls.contains("tcp:")
    );
    assert!(calls.contains("rm -f /data/local/tmp/iii-screen-"));
    assert!(
        !std::fs::read_dir(sdk.dir.path())
            .unwrap()
            .flatten()
            .any(|f| f.path().extension().is_some_and(|e| e == "jar"))
    );
}

#[tokio::test]
async fn pictures_and_agents_start_nothing() {
    let (sdk, _adb) = boot().await;
    let e = &sdk.emulators;
    let before = sdk.read("adb-calls");
    let refused = e.video(PHONE, person(e)).await.unwrap_err();
    assert!(refused.contains("pictures"));
    enable(e);
    let refused = e.video(PHONE, act(e, PHONE)).await.unwrap_err();
    assert!(refused.contains("not for a chat"));
    assert!(e.videos.rotate(PHONE, &act(e, PHONE)).await.is_err());
    assert_eq!(sdk.read("adb-calls"), before);
    assert_eq!(sdk.read(&cache()), "test-only");
    assert!(PRIVATE.contains(&"android::video"));
}

#[tokio::test]
async fn a_wrong_sum_deletes_the_file_and_never_starts_it() {
    let (sdk, _adb) = boot().await;
    let e = &sdk.emulators;
    enable(e);
    let refused = e.video(PHONE, person(e)).await.unwrap_err();
    assert!(refused.contains("SHA-256"));
    assert!(!sdk.dir.path().join(cache()).exists());
    assert!(!sdk.read("adb-calls").contains("push "));
    until("failed start", || {
        !e.videos.lock().sessions.contains_key(PHONE)
    })
    .await;
    sdk.write(&cache(), "test-only");
    sdk.write("sum", "wrong");
    let refused = e.view(PHONE, person(e), SUM).await.unwrap_err();
    assert!(refused.contains("SHA-256") && refused.contains("emulator"));
    clean(&sdk).await;
    assert!(!sdk.read("adb-calls").contains("app_process"));
}

#[tokio::test]
async fn a_second_viewer_gets_a_whole_picture_and_the_changes_since() {
    let (sdk, adb) = boot().await;
    let (mut one, _video, mut hand) = start(&sdk, &adb).await;
    let first = frame(&mut one).await;
    let delta = frame(&mut one).await;
    let meta = avc::meta(720, 1600);
    assert_eq!(first[4], META);
    assert!(first.starts_with(&meta));
    assert_eq!(first[meta.len() + 4], DESCRIPTION);
    assert!(first.ends_with(&avc::frame(KEY, &[0, 0, 0, 2, 0x65, 9])));
    assert_eq!(delta[4], DELTA);
    let e = &sdk.emulators;
    let mut two = e.view(PHONE, person(e), SUM).await.unwrap();
    assert_eq!(frame(&mut two).await, first);
    assert_eq!(frame(&mut two).await, delta);
    assert_eq!(sdk.read("adb-calls").matches("app_process").count(), 1);
    assert!(
        timeout(Duration::from_millis(20), adb.accept())
            .await
            .is_err()
    );
    drop(one);
    assert!(
        e.videos
            .rotate(PHONE, &act(e, PHONE))
            .await
            .unwrap_err()
            .contains("person")
    );
    e.videos.rotate(PHONE, &person(e)).await.unwrap();
    assert_eq!(timeout(WAIT, hand.read_u8()).await.unwrap().unwrap(), 11);
    drop(two);
    clean(&sdk).await;
    assert_eq!(hand.read(&mut [0]).await.unwrap(), 0);
}

fn touch() -> TouchInput {
    TouchInput {
        udid: PHONE.into(),
        tenant: None,
        holder: Some("viewer".into()),
        phase: "down".into(),
        x: 360.0,
        y: 800.0,
        x2: None,
        y2: None,
        picture: Some(PictureSize {
            width: 720,
            height: 1600,
        }),
    }
}

#[tokio::test]
async fn a_finger_stops_a_tap_by_ref_and_a_takeover_lifts_it() {
    let (sdk, adb) = boot().await;
    let e = &sdk.emulators;
    e.control(PHONE, "viewer", 60, false).await.unwrap();
    let (mut picture, _video, mut hand) = start(&sdk, &adb).await;
    sdk.write(
        "lock",
        "    showing=false\n    screenState=SCREEN_STATE_ON\n",
    );
    sdk.write("windows", "");
    sdk.write(
        "xml",
        include_str!(
            "../../../crates/device-control/src/android/observe/tests/android-17/search.xml"
        ),
    );
    let seen = e.observe(PHONE, "one", &person(e)).await.unwrap();
    let text = seen.observed.text();
    let reference = text
        .split_once("[ref=")
        .unwrap()
        .1
        .split_once(']')
        .unwrap()
        .0;
    e.touch(&touch(), &person(e)).await.unwrap();
    let why = e
        .tap(PHONE, "one", reference, &person(e))
        .await
        .unwrap_err();
    assert!(why.contains("something else is being done"));
    assert!(sdk.typed().is_empty());
    e.control(PHONE, "another", 60, false).await.unwrap();
    // Whoever watches hears that it was on purpose, and nothing after it.
    assert_eq!(frame(&mut picture).await, avc::frame(7, AGAIN.as_bytes()));
    assert!(picture.next().await.is_none());
    let mut actions = Vec::new();
    hand.read_to_end(&mut actions).await.unwrap();
    assert_eq!(actions.len(), 64);
    assert_eq!(actions[..2], [2, 0]);
    assert_eq!(actions[32..34], [2, 1]);
    clean(&sdk).await;
}

#[tokio::test]
async fn an_old_release_and_late_cleanup_leave_the_next_video_finger_down() {
    let (sdk, adb) = boot().await;
    let e = &sdk.emulators;
    e.control(PHONE, "viewer", 60, false).await.unwrap();
    let old = person(e);
    let key = Emulators::key(PHONE);
    let ended = e.controls.ask(&key, "viewer", 0, false);
    // The same window takes control again before the old cleanup runs.
    let next = e.controls.ask(&key, "viewer", 60, false);
    e.videos.ready(PHONE, next.over + 1);
    let (_picture, _video, mut hand) = start(&sdk, &adb).await;
    let mut req = touch();
    e.touch(&req, &person(e)).await.unwrap();
    e.videos.stop(PHONE, ended.over, AGAIN).await;
    assert!(e.videos.showing(PHONE));
    req.phase = "up".into();
    assert!(e.touch(&req, &old).await.is_err());
    req.phase = "move".into();
    e.touch(&req, &person(e)).await.unwrap();
    req.phase = "up".into();
    e.touch(&req, &person(e)).await.unwrap();
    e.leave().await;
    let mut actions = Vec::new();
    hand.read_to_end(&mut actions).await.unwrap();
    assert_eq!(actions.len(), 96);
    assert_eq!([actions[1], actions[33], actions[65]], [0, 2, 1]);
}

#[tokio::test]
async fn the_hand_gets_the_picture_that_was_touched_even_after_a_turn() {
    let (sdk, adb) = boot().await;
    let e = &sdk.emulators;
    e.control(PHONE, "viewer", 60, false).await.unwrap();
    let (mut picture, _video, mut hand) = start(&sdk, &adb).await;
    let mut req = touch();
    req.picture = Some(PictureSize {
        width: 1600,
        height: 720,
    });
    req.y = 500.0;
    req.x2 = Some(-1.0);
    req.y2 = Some(20.0);
    assert!(e.touch(&req, &person(e)).await.is_err());
    req.x2 = Some(1600.0);
    assert!(e.touch(&req, &person(e)).await.is_err());
    req.x2 = Some(99.0);
    e.touch(&req, &person(e)).await.unwrap();
    e.leave().await;
    assert!(picture.next().await.is_none());
    let mut actions = Vec::new();
    hand.read_to_end(&mut actions).await.unwrap();
    assert_eq!(actions.len(), 128);
    assert_eq!(actions[10..22], [0, 0, 1, 104, 0, 0, 1, 244, 6, 64, 2, 208]);
    assert_eq!(actions[32 + 18..32 + 22], [6, 64, 2, 208]);
    assert_eq!(actions[64 + 18..64 + 22], [2, 208, 6, 64]);
    clean(&sdk).await;
}

#[tokio::test]
async fn without_video_scale_only_when_the_picture_and_the_screen_lie_the_same_way() {
    let (sdk, _adb) = boot().await;
    let e = &sdk.emulators;
    e.control(PHONE, "viewer", 60, false).await.unwrap();
    let mut req = touch();
    req.x = 720.0;
    assert!(
        e.touch(&req, &person(e))
            .await
            .unwrap_err()
            .contains("outside")
    );
    req.x = 360.0;
    sdk.write("turned", "90");
    assert!(
        e.touch(&req, &person(e))
            .await
            .unwrap_err()
            .contains("turned")
    );
    assert!(sdk.typed().is_empty());
    sdk.write("turned", "0");
    e.touch(&req, &person(e)).await.unwrap();
    // Cleanup from the previous turn leaves this drag in the shell.
    let turn = person(e).turn();
    e.videos.stop(PHONE, turn - 1, AGAIN).await;
    assert_eq!(e.videos.lock().in_shell.get(PHONE), Some(&turn));
    req.phase = "up".into();
    e.touch(&req, &person(e)).await.unwrap();
    assert!(!e.videos.lock().in_shell.contains_key(PHONE));
    req.picture = None;
    req.phase = "down".into();
    e.touch(&req, &person(e)).await.unwrap();
    assert_eq!(
        sdk.typed(),
        [
            "input motionevent DOWN 540 1200",
            "input motionevent UP 540 1200",
            "input motionevent DOWN 360 800"
        ]
    );
    e.leave().await;
}

#[tokio::test]
async fn the_device_goes_while_a_person_is_watching() {
    let (sdk, adb) = boot().await;
    let e = &sdk.emulators;
    e.control(PHONE, "viewer", 60, false).await.unwrap();
    let (mut picture, _video, mut hand) = start(&sdk, &adb).await;
    let (adb, port) = e.reach(PHONE).unwrap();
    adb.kill_emulator(port).await.unwrap();
    until("device gone", || {
        e.device(PHONE).unwrap().state == "Shutdown"
    })
    .await;
    until("video ended", || !e.videos.showing(PHONE)).await;
    assert!(picture.next().await.is_none());
    assert_eq!(
        timeout(WAIT, hand.read(&mut [0])).await.unwrap().unwrap(),
        0
    );
}

#[tokio::test]
async fn taking_control_interrupts_startup_before_the_sockets_open() {
    let (sdk, _adb) = boot().await;
    let e = &sdk.emulators;
    enable(e);
    let take = async {
        until("the server to start", || {
            sdk.read("adb-calls").contains("scid=")
        })
        .await;
        e.control(PHONE, "window", 60, false).await.unwrap()
    };
    let (picture, control) = timeout(WAIT, async {
        tokio::join!(e.view(PHONE, person(e), SUM), take)
    })
    .await
    .unwrap();
    assert!(control.changed);
    assert_eq!(picture.unwrap_err(), AGAIN);
    clean(&sdk).await;
}

#[path = "security_tests.rs"]
mod security;
