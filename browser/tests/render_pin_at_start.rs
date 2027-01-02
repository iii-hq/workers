//! The Chromium for drawing that is named when the worker starts holds for as
//! long as it runs. In a program of its own: what is named holds for all of it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use browser::config::{RenderChromium, WorkerConfig};
use browser::configuration::{PinnedBy, for_drawing, held, pin_at_start, pinned_by};
use browser::html_render::pin_problem;

fn naming(executable: &str) -> WorkerConfig {
    WorkerConfig {
        render_chromium: Some(RenderChromium {
            executable: executable.into(),
            sha256: "b".repeat(64),
        }),
        max_sessions: 7,
        ..WorkerConfig::default()
    }
}

#[tokio::test]
async fn it_wins_over_whatever_the_settings_say_or_dont() {
    // Half of it takes nothing, and leaves the settings to decide.
    let half = pin_at_start(Some("/opt/chrome".into()), None).await;
    assert!(half.is_err());
    assert_eq!(pinned_by(), PinnedBy::Settings);
    assert_eq!(held(naming("/other")), naming("/other"));

    // A program that isn't there doesn't keep the worker from starting.
    let gone = Some("/opt/gone/chrome".to_owned());
    pin_at_start(gone.clone(), Some("a".repeat(64)))
        .await
        .expect("the tabs go on");
    assert_eq!(pinned_by(), PinnedBy::Start);
    // What it says then sends nobody to the settings.
    let pin = |executable: &str, sha256: String| RenderChromium {
        executable: executable.into(),
        sha256,
    };
    for wrong in [
        pin("/opt/gone/chrome", "a".repeat(64)),
        pin("chrome", "a".into()),
    ] {
        let said = pin_problem(&wrong).await.expect("a problem");
        assert!(said.contains("`--render-chromium`"), "{said}");
        assert!(!said.contains("settings"), "{said}");
    }

    let holds = |config: &WorkerConfig| {
        config.render_chromium.as_ref().map(|pin| &pin.executable) == gone.as_ref()
    };

    // No engine answers there: whoever asked the settings would wait for one.
    let iii = iii_sdk::register_worker("ws://127.0.0.1:9", iii_sdk::InitOptions::default());
    let from = Instant::now();
    for known in [naming("/other"), WorkerConfig::default()] {
        for sandboxed in [false, true] {
            let now = for_drawing(&iii, Arc::new(known.clone()), sandboxed).await;
            let now = now.expect("an unread store stops no drawing");
            assert!(holds(&now), "{now:?}");
            assert_eq!(now.max_sessions, known.max_sessions);
        }
        // What a change of the settings, or an emptied store, leaves behind.
        assert!(holds(&held(known)));
    }
    assert!(from.elapsed() < Duration::from_secs(2));
    iii.shutdown_async().await;
}
