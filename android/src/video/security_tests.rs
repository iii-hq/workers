//! Only the stand-in SDK sees these requests.

use super::*;
use iii_device_control::android::scrcpy::Start;
use tokio::time::Instant;

const SHUT: &str = "    showing=true\n    screenState=SCREEN_STATE_ON\n";

async fn ended(picture: &mut InputStream) {
    let last = frame(picture).await;
    assert_eq!(last[4], 7);
    assert!(last[5..].starts_with(b"locked:"));
    assert!(picture.next().await.is_none());
}

#[tokio::test]
async fn an_agent_cannot_touch_through_the_hand_or_claim_the_persons_word() {
    let (sdk, adb) = boot().await;
    let e = &sdk.emulators;
    let (_picture, _video, mut hand) = start(&sdk, &adb).await;
    let req = touch();
    let refused = e.touch(&req, &act(e, PHONE)).await.unwrap_err();
    assert!(refused.contains("person"));
    let refused = e.touch(&req, &person(e)).await.unwrap_err();
    assert!(refused.contains("take control"));
    // The agent's ordinary gesture still goes through the shell.
    let shell = e.shell(PHONE).await.unwrap();
    let tap = iii_device_control::Gesture {
        kind: "tap",
        at: (10.0, 20.0),
        to: None,
        distances: None,
        duration_ms: None,
    };
    shell
        .play(tap.steps(40).unwrap(), &act(e, PHONE))
        .await
        .unwrap();
    assert!(!sdk.typed().is_empty());
    e.leave().await;
    assert_eq!(hand.read(&mut [0]).await.unwrap(), 0);
}

#[tokio::test]
async fn a_locked_screen_refuses_a_start_and_stops_a_touch_before_it_is_sent() {
    let (sdk, adb) = boot().await;
    let e = &sdk.emulators;
    enable(e);
    sdk.write("lock", SHUT);
    assert!(
        e.video(PHONE, person(e))
            .await
            .unwrap_err()
            .starts_with("locked:")
    );
    assert!(!sdk.read("adb-calls").contains("push "));
    sdk.write(
        "lock",
        "    showing=false\n    screenState=SCREEN_STATE_ON\n",
    );
    e.control(PHONE, "viewer", 60, false).await.unwrap();
    let (mut picture, _video, mut hand) = start(&sdk, &adb).await;
    sdk.write("lock", SHUT);
    assert!(
        e.touch(&touch(), &person(e))
            .await
            .unwrap_err()
            .starts_with("locked:")
    );
    ended(&mut picture).await;
    clean(&sdk).await;
    assert_eq!(hand.read(&mut [0]).await.unwrap(), 0);
}

#[tokio::test]
async fn the_full_check_ends_a_video_even_when_no_event_arrives() {
    let (sdk, adb) = boot().await;
    let (mut picture, _video, _hand) = start(&sdk, &adb).await;
    let began = Instant::now();
    sdk.write("lock", SHUT);
    until("lock", || !sdk.emulators.videos.showing(PHONE)).await;
    assert!(began.elapsed() < Duration::from_secs(2));
    ended(&mut picture).await;
    clean(&sdk).await;
}

#[tokio::test]
async fn an_event_or_the_loss_of_the_listener_ends_even_an_open_screen() {
    for event in ["I wm_set_keyguard_shown: [0,1,0,1]\n", ""] {
        let (sdk, adb) = boot().await;
        let (mut picture, _video, _hand) = start(&sdk, &adb).await;
        sdk.write("event", event);
        until("end", || !sdk.emulators.videos.showing(PHONE)).await;
        ended(&mut picture).await;
        clean(&sdk).await;
    }
}

#[tokio::test]
async fn losing_either_connection_ends_the_server() {
    for video_first in [true, false] {
        let (sdk, adb) = boot().await;
        let (mut picture, video, hand) = start(&sdk, &adb).await;
        let other = if video_first {
            drop(video);
            hand
        } else {
            drop(hand);
            video
        };
        clean(&sdk).await;
        assert!(picture.next().await.is_none());
        drop(other);
    }
}

#[tokio::test]
async fn the_start_line_found_another_file_and_refused_it() {
    let (sdk, _adb) = boot().await;
    let e = &sdk.emulators;
    enable(e);
    sdk.write("swapped", "");
    let why = e.view(PHONE, person(e), SUM).await.unwrap_err();
    assert!(why.contains("SHA-256"));
    clean(&sdk).await;
}

#[tokio::test]
async fn two_seconds_for_both_connections() {
    let (sdk, _adb) = boot().await;
    let e = &sdk.emulators;
    enable(e);
    let why = e.view(PHONE, person(e), SUM).await.unwrap_err();
    assert!(why.contains("two seconds"), "{why}");
    clean(&sdk).await;
}

#[tokio::test]
async fn after_a_kill_the_next_worker_recovers_only_its_own_start() {
    let (sdk, listener) = boot().await;
    let (adb, port) = sdk.emulators.reach(PHONE).unwrap();
    let root = sdk.emulators.config.load().data_root();
    let note = recovery::note(&root, PHONE);
    let mut server = Server::new(adb, port).unwrap();
    let (hand, (_picture, _control)) = timeout(WAIT, async {
        tokio::join!(server.open(&root, PHONE, SUM), streams(&sdk, &listener))
    })
    .await
    .unwrap();
    // Drop the worker's connections without running its cleanup.
    drop(hand.unwrap());
    drop(server);
    let mark = std::fs::read_to_string(&note).unwrap();
    let id = u32::from_str_radix(mark.strip_prefix("scid=").unwrap(), 16).unwrap();
    let ours = Start::new(id);
    let theirs = Start::new(id ^ 1);
    let name = |start: &Start| start.file().rsplit('/').next().unwrap().to_owned();
    assert_eq!(sdk.read(&name(&ours)), "test-only");
    sdk.write(&name(&theirs), "theirs");
    // Both arguments have to agree, even if another process uses the same scid.
    for (pid, start, file) in [
        (101, &ours, &ours),
        (102, &theirs, &ours),
        (103, &ours, &theirs),
    ] {
        let dir = format!("processes/{pid}");
        std::fs::create_dir_all(sdk.dir.path().join(&dir)).unwrap();
        sdk.write(
            &format!("{dir}/cmdline"),
            format!(
                "app_process\0/\0com.genymobile.scrcpy.Server\x005.2\0{}\0",
                start.mark()
            ),
        );
        sdk.write(
            &format!("{dir}/environ"),
            format!("CLASSPATH={}\0", file.file()),
        );
    }
    let restarted = sdk.restarted();
    restarted.adopt().await;
    tokio::spawn(restarted.clone().watch_loop());
    until("recovery", || !note.exists()).await;
    assert_eq!(sdk.read("ended").trim(), "101");
    assert!(!sdk.dir.path().join(name(&ours)).exists());
    assert_eq!(sdk.read(&name(&theirs)), "theirs");
    restarted.leave().await;
}
