//! Shared test doubles: a fake desktop that counts what it was asked to do,
//! and `Session` builders for handler and lifecycle tests.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use async_trait::async_trait;

use crate::driver::{Driver, Screen, Shot};
use crate::frames::FrameNotifier;
use crate::semantic::SemanticSession;
use crate::session::{Session, now_ms};

/// Every screenshot is a distinct ~64 KB JPEG-looking buffer (the same one
/// while `still` is set: a desktop where nothing moves); `fail` makes
/// captures error; `inputs` counts every pointer/keyboard call on entry;
/// `hold` keeps each input call pending until cleared; `fail_input` makes
/// every input fail after it was counted.
pub(crate) struct FakeDesktop {
    pub shots: AtomicU64,
    pub still: AtomicBool,
    pub fail: AtomicBool,
    pub inputs: AtomicU64,
    pub hold: AtomicBool,
    pub fail_input: AtomicBool,
    /// Whether it takes another size; `sizes` records the ones asked for.
    pub resizable: AtomicBool,
    pub sizes: std::sync::Mutex<Vec<(u32, u32)>>,
    /// Keeps each capture pending until cleared.
    pub hold_shot: AtomicBool,
    /// Where each click and drag end landed.
    pub points: std::sync::Mutex<Vec<(i64, i64)>>,
    /// The notches of each scroll.
    pub scrolls: std::sync::Mutex<Vec<(i64, i64)>>,
}

impl FakeDesktop {
    async fn input(&self) -> Result<(), String> {
        self.inputs.fetch_add(1, Ordering::SeqCst);
        while self.hold.load(Ordering::SeqCst) {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        if self.fail_input.load(Ordering::SeqCst) {
            return Err("input failed".to_string());
        }
        Ok(())
    }
}

#[async_trait]
impl Driver for FakeDesktop {
    async fn screen_size(&self) -> Result<Screen, String> {
        Ok(Screen {
            width: 1280,
            height: 800,
        })
    }
    async fn screenshot(&self) -> Result<Shot, String> {
        if self.fail.load(Ordering::SeqCst) {
            return Err("display went away".to_string());
        }
        let n = self.shots.fetch_add(1, Ordering::SeqCst);
        while self.hold_shot.load(Ordering::SeqCst) {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let n = if self.still.load(Ordering::SeqCst) {
            0
        } else {
            n
        };
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE0];
        bytes.extend(std::iter::repeat_n((n % 251) as u8, 64 * 1024));
        Ok(Shot::new(bytes))
    }
    async fn left_click(&self, x: i64, y: i64) -> Result<(), String> {
        self.points.lock().unwrap().push((x, y));
        self.input().await
    }
    async fn right_click(&self, _: i64, _: i64) -> Result<(), String> {
        self.input().await
    }
    async fn double_click(&self, _: i64, _: i64) -> Result<(), String> {
        self.input().await
    }
    async fn move_cursor(&self, _: i64, _: i64) -> Result<(), String> {
        self.input().await
    }
    async fn scroll(&self, _: i64, _: i64, sx: i64, sy: i64) -> Result<(), String> {
        self.scrolls.lock().unwrap().push((sx, sy));
        self.input().await
    }
    async fn drag(&self, from: (i64, i64), to: (i64, i64), _: &str) -> Result<(), String> {
        self.points.lock().unwrap().extend([from, to]);
        self.input().await
    }
    async fn type_text(&self, _: &str) -> Result<(), String> {
        self.input().await
    }
    async fn keypress(&self, _: &[String]) -> Result<(), String> {
        self.input().await
    }
    async fn close(&self) -> Result<(), String> {
        Ok(())
    }
    fn resizable(&self) -> bool {
        self.resizable.load(Ordering::SeqCst)
    }
    async fn resize(&self, screen: Screen) -> Result<(), String> {
        self.sizes
            .lock()
            .unwrap()
            .push((screen.width, screen.height));
        Ok(())
    }
}

/// The events a session's lease emitted, every function observed.
#[derive(Default)]
pub(crate) struct Events(pub std::sync::Mutex<Vec<(String, serde_json::Value)>>);

#[async_trait]
impl crate::events::EventSink for Events {
    fn observed(&self, _: &str) -> bool {
        true
    }
    async fn call(&self, function_id: &str, payload: serde_json::Value) {
        self.0
            .lock()
            .unwrap()
            .push((function_id.to_string(), payload));
    }
}

impl Events {
    /// The `controlled` of each control change, in order.
    pub fn controlled(&self) -> Vec<bool> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(f, _)| f == crate::events::ON_CONTROL_CHANGED_FN)
            .map(|(_, p)| p["controlled"].as_bool().unwrap())
            .collect()
    }
}

pub(crate) fn recording_emitter() -> (Arc<crate::events::Emitter>, Arc<Events>) {
    let events = Arc::new(Events::default());
    (
        Arc::new(crate::events::Emitter::new(events.clone())),
        events,
    )
}

pub(crate) fn session_on(
    notifier: &Arc<FrameNotifier>,
    id: &str,
    semantic: Option<SemanticSession>,
) -> (Arc<Session>, Arc<FakeDesktop>) {
    session_built(
        notifier,
        id,
        Arc::new(tokio::sync::Mutex::new(())),
        semantic,
    )
}

/// A session on a desktop shared with others: the same `act_lock` (build
/// `semantic` on the same invalidation counter to share refs' fate too).
pub(crate) fn session_sharing(
    id: &str,
    act_lock: Arc<tokio::sync::Mutex<()>>,
    semantic: Option<SemanticSession>,
) -> (Arc<Session>, Arc<FakeDesktop>) {
    session_built(&FrameNotifier::detached(), id, act_lock, semantic)
}

fn session_built(
    notifier: &Arc<FrameNotifier>,
    id: &str,
    act_lock: Arc<tokio::sync::Mutex<()>>,
    semantic: Option<SemanticSession>,
) -> (Arc<Session>, Arc<FakeDesktop>) {
    let desktop = Arc::new(FakeDesktop {
        shots: AtomicU64::new(0),
        still: AtomicBool::new(false),
        fail: AtomicBool::new(false),
        inputs: AtomicU64::new(0),
        hold: AtomicBool::new(false),
        fail_input: AtomicBool::new(false),
        resizable: AtomicBool::new(false),
        sizes: Default::default(),
        hold_shot: AtomicBool::new(false),
        points: Default::default(),
        scrolls: Default::default(),
    });
    let cfg = crate::config::WorkerConfig {
        screencast_fps: 200, // 5 ms frames keep the tests fast
        ..Default::default()
    };
    let session = Session::new(
        id.to_string(),
        "fake".to_string(),
        "linux".to_string(),
        Screen {
            width: 1280,
            height: 800,
        },
        now_ms(),
        desktop.clone(),
        cfg.into_shared(),
        notifier.clone(),
        act_lock,
        semantic,
    );
    (session, desktop)
}

pub(crate) fn session_with(semantic: Option<SemanticSession>) -> (Arc<Session>, Arc<FakeDesktop>) {
    session_on(&FrameNotifier::detached(), "c1", semantic)
}

/// The wire code of a semantic refusal, or "handler: …" for any other error.
pub(crate) fn code(e: iii_sdk::errors::Error) -> String {
    match e {
        iii_sdk::errors::Error::Remote { code, .. } => code,
        other => format!("handler: {other}"),
    }
}

/// A session on any driver (no fake-desktop counters), id `c1`.
pub(crate) fn session_driving(
    driver: Arc<dyn Driver>,
    semantic: Option<SemanticSession>,
) -> Arc<Session> {
    Session::new(
        "c1".to_string(),
        "native".to_string(),
        "linux".to_string(),
        Screen {
            width: 0,
            height: 0,
        },
        now_ms(),
        driver,
        crate::config::WorkerConfig::default().into_shared(),
        FrameNotifier::detached(),
        Arc::new(tokio::sync::Mutex::new(())),
        semantic,
    )
}
