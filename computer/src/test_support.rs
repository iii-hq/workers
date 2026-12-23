//! Shared test doubles: a fake desktop that counts what it was asked to do,
//! and `Session` builders for handler and lifecycle tests.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use async_trait::async_trait;

use crate::clock::now_ms;
use crate::desktop::Desktop;
use crate::driver::{Driver, Screen, Shot};
use crate::frames::FrameNotifier;
use crate::journal::Journal;
use crate::semantic::SemanticSession;
use crate::session::Session;

/// Every screenshot is a distinct ~64 KB JPEG-looking buffer (the same one
/// while `still` is set: a desktop where nothing moves); `fail` makes
/// captures error; `inputs` counts every pointer/keyboard call on entry;
/// `hold` keeps each input call pending until cleared; `fail_input` makes
/// every input fail after it was counted.
#[derive(Default)]
pub(crate) struct FakeDesktop {
    pub shots: AtomicU64,
    pub still: AtomicBool,
    pub fail: AtomicBool,
    pub inputs: AtomicU64,
    pub hold: AtomicBool,
    pub fail_input: AtomicBool,
    /// Where the pointer was put last.
    pub place: std::sync::Mutex<Option<(i64, i64)>>,
    /// What the screen shows, when a test looks at it.
    pub screen: std::sync::Mutex<Option<Shot>>,
    /// Something at (400, 300) never rests: no two of 280 screenshots are alike
    /// there, however slow the machine, and after eight all of it was shown.
    pub film: AtomicBool,
    /// How long a screenshot takes (ms).
    pub look_ms: AtomicU64,
    /// It takes another size, and each one it was given.
    pub resizable: AtomicBool,
    pub sizes: std::sync::Mutex<Vec<(u32, u32)>>,
    /// It fails to, after it was asked.
    pub fail_resize: AtomicBool,
}

/// A picture of a 1280 × 800 screen: white, with a box at each `(x, y, width,
/// height)`, each lighter than the one it lies on.
pub(crate) fn painted(boxes: &[(u32, u32, u32, u32)]) -> Shot {
    painted_at((1280, 800), boxes)
}

/// The same on a screen of another size.
pub(crate) fn painted_at((width, height): (u32, u32), boxes: &[(u32, u32, u32, u32)]) -> Shot {
    let picture = image::RgbImage::from_fn(width, height, |x, y| {
        let here = |&(left, top, width, height): &(u32, u32, u32, u32)| {
            (left..left + width).contains(&x) && (top..top + height).contains(&y)
        };
        let shade = boxes
            .iter()
            .rposition(here)
            .map_or(250, |n| 30 + 70 * (n % 4) as u8);
        image::Rgb([shade; 3])
    });
    Shot::new(crate::driver::encode_jpeg(picture.into(), width, height, 70).unwrap())
}

/// A screen of one colour.
pub(crate) fn plain((width, height): (u32, u32), colour: [u8; 3]) -> Shot {
    let picture = image::RgbImage::from_pixel(width, height, image::Rgb(colour));
    Shot::new(crate::driver::encode_jpeg(picture.into(), width, height, 70).unwrap())
}

impl FakeDesktop {
    pub fn last(&self) -> Option<(i64, i64)> {
        *self.place.lock().unwrap()
    }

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
        let look_ms = self.look_ms.load(Ordering::SeqCst);
        if look_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(look_ms)).await;
        }
        if self.film.load(Ordering::SeqCst) {
            // Three bars, each with steps of its own to its round, on a small
            // screen: it takes no time to draw.
            let at = |steps: u64| 3 * (n % steps) as u32;
            return Ok(painted_at(
                (480, 360),
                &[
                    (388 + at(8), 288, 3, 24),
                    (388, 288 + at(7), 24, 3),
                    (388 + at(5), 288, 3, 24),
                ],
            ));
        }
        if let Some(shot) = self.screen.lock().unwrap().clone() {
            return Ok(shot);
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
        *self.place.lock().unwrap() = Some((x, y));
        self.input().await
    }
    async fn right_click(&self, x: i64, y: i64) -> Result<(), String> {
        *self.place.lock().unwrap() = Some((x, y));
        self.input().await
    }
    async fn double_click(&self, x: i64, y: i64) -> Result<(), String> {
        *self.place.lock().unwrap() = Some((x, y));
        self.input().await
    }
    async fn move_cursor(&self, x: i64, y: i64) -> Result<(), String> {
        *self.place.lock().unwrap() = Some((x, y));
        self.input().await
    }
    async fn scroll(&self, _: i64, _: i64, _: i64, _: i64) -> Result<(), String> {
        self.input().await
    }
    async fn drag(&self, _: (i64, i64), _: (i64, i64), _: &str) -> Result<(), String> {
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
    async fn resize(&self, to: Screen) -> Result<(), String> {
        self.sizes.lock().unwrap().push((to.width, to.height));
        if self.fail_resize.load(Ordering::SeqCst) {
            return Err("it stayed as it was".to_string());
        }
        Ok(())
    }
}

pub(crate) fn session_on(
    notifier: &Arc<FrameNotifier>,
    id: &str,
    semantic: Option<SemanticSession>,
) -> (Arc<Session>, Arc<FakeDesktop>) {
    session_built(notifier, id, Arc::default(), semantic)
}

/// A session on a desktop shared with others (build `semantic` on the same
/// invalidation counter to share refs' fate too).
pub(crate) fn session_sharing(
    id: &str,
    desktop: &Arc<Desktop>,
    semantic: Option<SemanticSession>,
) -> (Arc<Session>, Arc<FakeDesktop>) {
    session_built(&FrameNotifier::detached(), id, desktop.clone(), semantic)
}

fn session_built(
    notifier: &Arc<FrameNotifier>,
    id: &str,
    shared: Arc<Desktop>,
    semantic: Option<SemanticSession>,
) -> (Arc<Session>, Arc<FakeDesktop>) {
    let desktop = Arc::new(FakeDesktop::default());
    let cfg = crate::config::WorkerConfig {
        screencast_fps: 200, // 5 ms frames keep the tests fast
        // It takes pictures of its own, and these tests count them.
        journal: false,
        ..Default::default()
    }
    .into_shared();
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
        cfg.clone(),
        notifier.clone(),
        Journal::detached(cfg),
        shared,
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
    let cfg = crate::config::WorkerConfig::default().into_shared();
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
        cfg.clone(),
        FrameNotifier::detached(),
        Journal::detached(cfg),
        Arc::default(),
        semantic,
    )
}

/// Every event told, in order.
#[derive(Default)]
pub(crate) struct Told(pub std::sync::Mutex<Vec<(String, serde_json::Value)>>);

#[async_trait]
impl crate::events::EventSink for Told {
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

/// A session with a journal that keeps, in `dir` when there is one.
pub(crate) fn session_kept(
    cfg: crate::config::WorkerConfig,
    dir: Option<std::path::PathBuf>,
    semantic: Option<SemanticSession>,
) -> (Arc<Session>, Arc<FakeDesktop>, Arc<Told>) {
    let told = Arc::new(Told::default());
    let cfg = cfg.into_shared();
    let journal = Journal::new(
        cfg.clone(),
        Arc::new(crate::events::Emitter::new(told.clone())),
        dir,
    );
    let desktop = Arc::new(FakeDesktop::default());
    let session = Session::new(
        "c1".to_string(),
        "fake".to_string(),
        "linux".to_string(),
        Screen {
            width: 1280,
            height: 800,
        },
        now_ms(),
        desktop.clone(),
        cfg,
        FrameNotifier::detached(),
        journal,
        Arc::default(),
        semantic,
    );
    (session, desktop, told)
}

/// Run `f` as a call a conversation made: its turn's baggage around it.
pub(crate) async fn as_conversation<F: std::future::Future>(id: &str, f: F) -> F::Output {
    use opentelemetry::baggage::BaggageExt;
    let context = opentelemetry::Context::current_with_baggage(vec![
        opentelemetry::KeyValue::new("iii.session.id", id.to_string()),
        opentelemetry::KeyValue::new("iii.session.name", "Missing deliveries"),
    ]);
    let _guard = context.attach();
    f.await
}
