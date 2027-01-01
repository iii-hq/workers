//! The first picture after a rest must show what changed during it.
#![cfg(unix)]

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use browser::events::EventKind;
use browser::recorder::starter::Starter;
use browser::session::Session;
use chromiumoxide::cdp::browser_protocol::browser::{GetWindowForTargetParams, WindowState};
use chromiumoxide::page::ScreenshotParams;
use tokio::time::{advance, pause, resume, sleep, timeout};

#[path = "support/private_home.rs"]
mod private_home;
#[path = "support/profile_worker.rs"]
mod profile_worker;
#[path = "support/profile_world.rs"]
mod profile_world;
#[path = "support/required.rs"]
mod required;

use profile_worker::{open, title, worker};
use profile_world::{Scratch, serve_site};

// Only the worker's clock moves. Chromium's timers and frames run in real time.
async fn two_minutes() {
    // Let the timer see the last caller leave before moving past its deadline.
    sleep(Duration::from_millis(20)).await;
    pause();
    advance(Duration::from_secs(121)).await;
    resume();
}

async fn minimized(tab: &Session) -> bool {
    tab.page
        .execute(GetWindowForTargetParams::default())
        .await
        .unwrap()
        .bounds
        .window_state
        == Some(WindowState::Minimized)
}

async fn rest(tab: &Session) {
    two_minutes().await;
    timeout(Duration::from_secs(5), async {
        while !minimized(tab).await {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the window was minimized");
    assert!(tab.latest_frame.lock().unwrap().is_none(), "no stale seed");
}

async fn visible(tab: &Session) {
    let (hidden, changes) = tab
        .page
        .evaluate_expression("[document.hidden, changes]")
        .await
        .unwrap()
        .into_value::<(bool, u64)>()
        .unwrap();
    assert!(!hidden);
    assert_eq!(changes, 0, "no visibilitychange for a rest");
}

async fn change_during_rest(tab: &Session, color: &str) {
    rest(tab).await;
    visible(tab).await;
    // Only an animation frame can draw the color the timer chooses.
    let ticks = tab
        .page
        .evaluate_expression(format!(
            "new Promise(resolve => {{
            const start = ticks;
            setTimeout(() => {{ next = '{color}'; resolve(ticks - start) }}, 250)
        }})"
        ))
        .await
        .unwrap()
        .into_value::<u64>()
        .unwrap();
    assert!(ticks > 0, "the interval kept running");
}

fn pixel(bytes: &[u8]) -> [u8; 3] {
    image::load_from_memory(bytes)
        .unwrap()
        .to_rgb8()
        .get_pixel(10, 10)
        .0
}

#[tokio::test]
async fn first_screenshot_and_first_live_frame_show_the_timer_change() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, told) = worker(&scratch, |cfg| cfg.inactive_after_ms = 0);
    let tab = open(&sessions, None, serve_site()).await;
    assert_eq!(title(&tab).await, "nobody");
    tab.page
        .evaluate_expression(
            r#"(() => {
                window.changes = window.ticks = 0;
                window.next = 'red';
                document.addEventListener('visibilitychange', () => changes++);
                setInterval(() => ticks++, 50);
                function draw() {
                    document.body.style.background = next;
                    requestAnimationFrame(draw);
                }
                draw();
            })()"#,
        )
        .await
        .unwrap();

    change_during_rest(&tab, "lime").await;
    let work = sessions.begin_call(&tab.id).await.unwrap();
    let shot = work
        .page
        .screenshot(ScreenshotParams::default())
        .await
        .unwrap();
    assert_eq!(pixel(&shot), [0, 255, 0]);
    visible(&tab).await;
    drop(work);

    change_during_rest(&tab, "blue").await;
    sessions.join_anonymous_viewer(&tab, false).await.unwrap();
    let first = timeout(Duration::from_secs(2), async {
        loop {
            if let Some(frame) = told
                .0
                .lock()
                .unwrap()
                .iter()
                .find(|(kind, _)| *kind == EventKind::FrameEvent)
                .map(|(_, event)| event["frame"].as_str().unwrap().to_owned())
            {
                break frame;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a frame for the new viewer");
    let [r, g, b] = pixel(&STANDARD.decode(first).unwrap());
    assert!(r < 10 && g < 10 && b > 245, "the first JPEG is blue");
    two_minutes().await;
    assert!(!minimized(&tab).await, "a viewer keeps drawing");
    visible(&tab).await;
    sessions.leave_anonymous_viewer(&tab, false).await;
    rest(&tab).await;
    sessions.stop_all().await;
}

#[tokio::test]
async fn a_long_call_and_a_download_each_prevent_rest_and_sleep() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |_| {});
    let site = serve_site();
    let tab = open(&sessions, None, site.clone()).await;
    let call = sessions.begin_call(&tab.id).await.unwrap();
    let (send, receive) = tokio::sync::oneshot::channel::<()>();
    let waiting = tokio::spawn(async move {
        receive.await.unwrap();
        drop(call);
    });
    two_minutes().await;
    sessions.sleep(&tab.id, "idle").await;
    assert!(sessions.get(&tab.id).is_some());
    assert!(!minimized(&tab).await, "still in the call");
    send.send(()).unwrap();
    waiting.await.unwrap();

    tab.tab.download_begin("file", "example", &site);
    two_minutes().await;
    sessions.sleep(&tab.id, "idle").await;
    assert!(sessions.get(&tab.id).is_some());
    assert!(!minimized(&tab).await, "still downloading");
    tab.tab.download_progress("file", 10, 10, "completed");
    rest(&tab).await;
    sessions.stop_all().await;
}

#[tokio::test]
async fn the_idle_timer_can_ask_a_resting_tab_without_using_it() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |cfg| cfg.inactive_after_ms = 0);
    let tab = open(&sessions, None, serve_site()).await;
    tab.page.evaluate_expression(
        "window.asked = false; onbeforeunload = () => { window.asked = true; return 'draft'; }; true"
    ).await.unwrap();
    let last = tab.last_used_ms();
    rest(&tab).await;
    let mut config = (*sessions.config.load_full()).clone();
    config.inactive_after_ms = 250;
    sessions.config.store(Arc::new(config));
    sessions.config_changed();
    timeout(Duration::from_secs(10), async {
        while !tab
            .page
            .evaluate_expression("window.asked")
            .await
            .unwrap()
            .into_value::<bool>()
            .unwrap()
        {
            sleep(Duration::from_millis(20)).await;
        }
        assert!(minimized(&tab).await, "the veto left it resting");
        assert_eq!(tab.last_used_ms(), last);
        tab.page
            .evaluate_expression("onbeforeunload = null")
            .await
            .unwrap();
        while sessions.get(&tab.id).is_some() {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the idle timer asked again and closed the page");
    sessions.stop_all().await;
}

#[tokio::test]
async fn a_recording_restores_a_resting_page_and_keeps_it_drawing() {
    if required::required(which::which("ffmpeg").ok(), "`ffmpeg` on PATH").is_none()
        || !private_home::in_child()
    {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |_| {});
    let tab = open(&sessions, None, serve_site()).await;
    rest(&tab).await;
    sessions
        .start_recording(&tab, Some("webm"), None, None, &Starter::Person)
        .await
        .unwrap();
    assert!(tab.watched());
    // The recorder skips missed ticks. Even across a long gap its next
    // picture must still come from a window that draws.
    two_minutes().await;
    assert!(!minimized(&tab).await);
    sessions.sleep(&tab.id, "idle").await;
    assert!(sessions.get(&tab.id).is_some());
    let film = sessions
        .stop_recording(&tab.id, &Starter::Person)
        .await
        .unwrap()
        .unwrap();
    assert!(film.frames > 0);
    rest(&tab).await;
    sessions.stop_all().await;
}

#[tokio::test]
async fn a_page_stuck_in_a_script_still_takes_calls_after_a_rest() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _told) = worker(&scratch, |cfg| cfg.inactive_after_ms = 0);
    let tab = open(&sessions, None, serve_site()).await;
    rest(&tab).await;
    tab.page
        .evaluate_expression(
            "void setTimeout(() => { const end = Date.now() + 15000; while (Date.now() < end); }, 0)",
        )
        .await
        .unwrap();
    sleep(Duration::from_millis(200)).await;
    let call = timeout(Duration::from_secs(8), sessions.begin_call(&tab.id))
        .await
        .expect("the page's script doesn't hold up the call");
    assert!(call.is_ok(), "a stuck page can still be called");
    assert!(!minimized(&tab).await, "and its window is back");
    drop(call);
    sessions.stop_all().await;
}

#[tokio::test]
async fn a_pulling_viewer_keeps_the_tab_drawing_until_it_leaves() {
    use browser::functions::frame::ViewerLease;
    use browser::pull::Answer;

    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |cfg| cfg.inactive_after_ms = 0);
    let tab = open(&sessions, None, serve_site()).await;
    let lease = ViewerLease {
        viewer_id: "phone".into(),
        scale: 1.0,
        lease_ms: 120_000,
    };
    sessions.join_viewer(&tab, &lease, false).await.unwrap();
    let pull = tab
        .pulls
        .pull("phone", None, tab.latest_seq(), Duration::from_secs(3));
    assert!(!matches!(pull.await, Answer::Gone));
    two_minutes().await;
    assert!(tab.watched());
    assert!(!minimized(&tab).await);
    assert!(sessions.leave_viewer(&tab, "phone").await);
    assert!(!tab.watched());
    rest(&tab).await;
    sessions.stop_all().await;
}

#[tokio::test]
async fn a_thumbnail_leaves_a_resting_window_minimized_and_lets_the_tab_sleep() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |cfg| cfg.inactive_after_ms = 0);
    let tab = open(&sessions, None, serve_site()).await;
    rest(&tab).await;
    let lease = browser::functions::frame::ViewerLease {
        viewer_id: "grid".to_string(),
        lease_ms: 20_000,
        scale: 1.0,
    };
    let wish = browser::preview::Wish {
        max_width: 340,
        every: Duration::from_secs(1),
    };
    sessions
        .previews
        .join(&sessions.config.load(), &tab.tab, true, &lease, wish);
    let _ = sessions
        .previews
        .pull(&tab.tab, "grid", None, Duration::from_millis(300))
        .await;
    assert!(minimized(&tab).await);
    assert!(!sessions.previews.casting(&tab.id));
    sessions.sleep(&tab.id, "idle").await;
    assert!(sessions.get(&tab.id).is_none());
    assert!(sessions.tab(&tab.id).is_some());
    sessions.stop_all().await;
}
