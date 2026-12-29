//! The first picture after a rest must show what changed during it.
#![cfg(unix)]

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use browser::events::EventKind;
use browser::session::Session;
use chromiumoxide::page::ScreenshotParams;
use tokio::time::{advance, pause, resume, sleep, timeout};

#[path = "support/private_home.rs"]
mod private_home;
#[path = "support/profile_worker.rs"]
mod profile_worker;
#[path = "support/profile_world.rs"]
mod profile_world;

use profile_worker::{open, title, worker};
use profile_world::{Scratch, serve_site};

// Only the worker's clock moves. Chromium's timers and frames run in real time.
async fn two_minutes() {
    tokio::task::yield_now().await;
    pause();
    advance(Duration::from_secs(121)).await;
    resume();
}

async fn counters(tab: &Session) -> (bool, u64, u64) {
    tab.page
        .evaluate_expression("[document.hidden, draws, ticks]")
        .await
        .unwrap()
        .into_value()
        .unwrap()
}

async fn rest(tab: &Session) {
    two_minutes().await;
    timeout(Duration::from_secs(5), async {
        while !counters(tab).await.0 {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the page went into the background");
    let (_, frames, ticks) = counters(tab).await;
    sleep(Duration::from_millis(350)).await;
    let (hidden, after, now) = counters(tab).await;
    assert!(hidden);
    assert_eq!(frames, after, "animation stopped");
    assert!(now > ticks, "the timer kept running");
    assert!(tab.latest_frame.lock().unwrap().is_none(), "no stale seed");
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
                window.draws = window.ticks = 0;
                let next = 'red', rests = 0;
                document.addEventListener('visibilitychange', () => {
                    if (document.hidden) rests++;
                });
                setInterval(() => {
                    ticks++;
                    if (document.hidden) next = rests === 1 ? 'lime' : 'blue';
                }, 50);
                function draw() {
                    draws++;
                    document.body.style.background = next;
                    requestAnimationFrame(draw);
                }
                draw();
            })()"#,
        )
        .await
        .unwrap();

    rest(&tab).await;
    let work = sessions.begin_call(&tab.id).await.unwrap();
    let shot = work
        .page
        .screenshot(ScreenshotParams::default())
        .await
        .unwrap();
    assert_eq!(pixel(&shot), [0, 255, 0]);
    two_minutes().await;
    assert!(!counters(&tab).await.0, "an ongoing call keeps drawing");
    drop(work);

    rest(&tab).await;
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
    assert!(!counters(&tab).await.0, "a viewer keeps drawing");
    sessions.leave_anonymous_viewer(&tab, false).await;
    sessions.stop_all().await;
}
