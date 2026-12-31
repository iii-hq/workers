//! Live checks of how the worker's functions meet observers, on a real
//! engine (worker manager only):
//!
//! - `browser::on-frame-event` registered in-process with the worker's own
//!   `register_event_functions`, so the SDK runs its real key match: an
//!   observer with `{ session_id }` receives that tab's frames only, one
//!   without args every tab's, and `is_observed_for` is false for a tab
//!   nobody watches.
//! - An agent's observer is refused the live picture, the picks and the field
//!   that has the focus; a viewer's own target gets them.
//! - The functions of [`CLOSED`], registered by the worker binary, refuse every
//!   observer (`NOT_OBSERVABLE`).
//!
//! Self-skips when `iii` is not on PATH. Needs no Chromium. Scratch files
//! live under cargo's per-target tmp dir; `BROWSER_OBSERVE_LIVE_KEEP=1` keeps
//! them (and the engine/worker logs) for inspection.

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use browser::events::{Emitter, EventKind, FrameEventPayload, ON_FRAME_EVENT_FN};
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    CallRequest, Capture, IIIClient, InitOptions, ObserverHandle, RegisterFunction, Source,
    register_worker,
};
use serde_json::{Value, json};
use tokio::time::{Instant, sleep, timeout};

#[path = "support/required.rs"]
mod required;

/// What carries credentials, what is typed in a page or read from it, or
/// somebody's documents.
const CLOSED: [&str; 29] = [
    "browser::act",
    "browser::ask::answer",
    "browser::ask::file",
    "browser::ask::get",
    "browser::auto-fetch",
    "browser::cookies::list",
    "browser::cookies::set",
    "browser::crawl",
    "browser::dom::read",
    "browser::dynamic-fetch",
    "browser::elements",
    "browser::fetch",
    "browser::field::edit",
    "browser::field::get",
    "browser::field::step",
    "browser::find-in-page",
    "browser::frame",
    "browser::profiles::create",
    "browser::profiles::list",
    "browser::profiles::remove",
    "browser::profiles::rename",
    "browser::profiles::set-agents",
    "browser::render-html",
    "browser::run",
    "browser::screenshot-url",
    "browser::session-fetch",
    "browser::session-open",
    "browser::snapshot",
    "browser::stealthy-fetch",
];
/// Neither a cookie's value nor what is typed is in these.
const OPEN: [&str; 3] = [
    "browser::cookies::clear",
    "browser::crawl::items",
    "browser::map",
];

/// An engine with only the worker manager, and the worker binary when a test
/// starts it.
struct Live {
    iii: Child,
    worker: Option<Child>,
    engine_ws: String,
    dir: PathBuf,
}

impl Drop for Live {
    fn drop(&mut self) {
        if let Some(worker) = &mut self.worker {
            // SAFETY: plain libc call on the child pid we spawned.
            unsafe {
                libc::kill(worker.id() as i32, libc::SIGTERM);
            }
            std::thread::sleep(Duration::from_millis(500));
            let _ = worker.kill();
            let _ = worker.wait();
        }
        let _ = self.iii.kill();
        let _ = self.iii.wait();
        if std::env::var_os("BROWSER_OBSERVE_LIVE_KEEP").is_none() {
            let _ = std::fs::remove_dir_all(&self.dir);
        } else {
            eprintln!("kept observe live scratch dir: {}", self.dir.display());
        }
    }
}

impl Live {
    async fn boot() -> Option<Live> {
        let iii_bin = required::required(which::which("iii").ok(), "`iii` on PATH")?;
        let port = TcpListener::bind("127.0.0.1:0")
            .ok()?
            .local_addr()
            .ok()?
            .port();
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "browser-observe-live-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).ok()?;
        let config_path = dir.join("engine.yaml");
        std::fs::write(
            &config_path,
            format!(
                "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      \
                 port: {port}\n"
            ),
        )
        .ok()?;
        let engine_log = std::fs::File::create(dir.join("engine.log")).ok()?;
        let iii = Command::new(&iii_bin)
            .args(["--config", config_path.to_str()?, "--no-update-check"])
            .current_dir(&dir)
            .stdout(Stdio::from(engine_log.try_clone().ok()?))
            .stderr(Stdio::from(engine_log))
            .spawn()
            .ok()?;
        sleep(Duration::from_millis(1000)).await;
        Some(Live {
            iii,
            worker: None,
            engine_ws: format!("ws://127.0.0.1:{port}"),
            dir,
        })
    }

    /// Start the worker binary against this engine.
    fn spawn_worker(&mut self) -> Option<()> {
        let worker_log = std::fs::File::create(self.dir.join("worker.log")).ok()?;
        let worker = Command::new(env!("CARGO_BIN_EXE_browser"))
            .arg("--url")
            .arg(&self.engine_ws)
            .env("III_COMPOSE_DIR", &self.dir)
            .env("RUST_LOG", "info")
            .stdout(Stdio::from(worker_log.try_clone().ok()?))
            .stderr(Stdio::from(worker_log))
            .spawn()
            .ok()?;
        self.worker = Some(worker);
        Some(())
    }
}

/// A client of this test process under its own worker name: the engine
/// holds one connection per name, and the default name is per process.
fn connect(engine_ws: &str, name: &str) -> IIIClient {
    register_worker(
        engine_ws,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.to_string(),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    )
}

/// Waits until `check` holds, for at most 10 s.
async fn eventually(what: &str, check: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        sleep(Duration::from_millis(25)).await;
    }
}

async fn await_active(observer: &ObserverHandle) {
    timeout(Duration::from_secs(10), observer.ready())
        .await
        .expect("observer active in time")
        .expect("observer accepted");
}

/// A target that records `<session_id>:<frame_seq>` for every frame.
fn frame_recorder(client: &IIIClient, function_id: &str) -> Arc<Mutex<Vec<String>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    client.register_function(
        function_id,
        RegisterFunction::new(move |envelope: Value| {
            let frame = &envelope["output"];
            sink.lock().unwrap().push(format!(
                "{}:{}",
                frame["session_id"].as_str().unwrap_or("?"),
                frame["frame_seq"]
            ));
            Ok::<_, iii_sdk::errors::Error>(json!({ "ok": true }))
        }),
    );
    seen
}

fn frame(session_id: &str, frame_seq: u64) -> FrameEventPayload {
    FrameEventPayload {
        session_id: session_id.to_string(),
        frame: String::new(),
        width: 1,
        height: 1,
        frame_seq,
        timestamp: 0,
    }
}

fn sorted(seen: &Mutex<Vec<String>>) -> Vec<String> {
    let mut seen = seen.lock().unwrap().clone();
    seen.sort();
    seen
}

#[tokio::test]
async fn frame_observers_receive_their_tab_or_every_tab() {
    let Some(live) = Live::boot().await else {
        eprintln!("skipping: `iii` not available");
        return;
    };
    // The worker's side: its event functions, registered the way main.rs
    // does, and the emitter the frame pump uses.
    let provider = Arc::new(connect(&live.engine_ws, "frametest-provider"));
    browser::events::register_event_functions(&provider);
    let emitter = Emitter::for_iii(provider.clone());
    let watched = |session_id: &str| emitter.is_observed(EventKind::FrameEvent, session_id);

    let consumer = connect(&live.engine_ws, "frametest-consumer");
    let tab_a = frame_recorder(&consumer, "frametest::tab-a");
    let every_tab = frame_recorder(&consumer, "frametest::every-tab");

    // 1. An observer of tab A only.
    let a_observer = consumer.observe(
        Source::function(ON_FRAME_EVENT_FN)
            .args(json!({ "session_id": "A" }))
            .capture([Capture::Output]),
        "frametest::tab-a",
    );
    await_active(&a_observer).await;
    eventually("tab A is observed", || watched("A")).await;
    assert!(
        !watched("B"),
        "is_observed_for is false for a tab nobody watches"
    );

    emitter
        .emit(EventKind::FrameEvent, "A", &frame("A", 1))
        .await;
    emitter
        .emit(EventKind::FrameEvent, "B", &frame("B", 1))
        .await;
    eventually("A's frame arrived", || !tab_a.lock().unwrap().is_empty()).await;
    sleep(Duration::from_millis(300)).await;
    assert_eq!(sorted(&tab_a), ["A:1"], "B's frame stays out");

    // 2. An observer without args: every tab.
    let all_observer = consumer.observe(
        Source::function(ON_FRAME_EVENT_FN).capture([Capture::Output]),
        "frametest::every-tab",
    );
    await_active(&all_observer).await;
    eventually("tab B is observed", || watched("B")).await;

    emitter
        .emit(EventKind::FrameEvent, "A", &frame("A", 2))
        .await;
    emitter
        .emit(EventKind::FrameEvent, "B", &frame("B", 2))
        .await;
    eventually("both observers got their frames", || {
        tab_a.lock().unwrap().len() == 2 && every_tab.lock().unwrap().len() == 2
    })
    .await;
    sleep(Duration::from_millis(300)).await;
    assert_eq!(sorted(&tab_a), ["A:1", "A:2"], "still tab A only");
    assert_eq!(sorted(&every_tab), ["A:2", "B:2"], "every tab");

    // 3. Disposed: nothing is watched any more.
    a_observer.dispose().await.expect("dispose tab A observer");
    all_observer
        .dispose()
        .await
        .expect("dispose every-tab observer");
    eventually("no tab is observed", || !watched("A") && !watched("B")).await;

    consumer.shutdown_async().await;
    provider.shutdown_async().await;
}

#[tokio::test]
async fn agents_are_refused_the_live_picture_the_picks_and_the_field() {
    let Some(live) = Live::boot().await else {
        eprintln!("skipping: `iii` not available");
        return;
    };
    let provider = Arc::new(connect(&live.engine_ws, "agentstest-provider"));
    browser::events::register_event_functions(&provider);
    let emitter = Emitter::for_iii(provider.clone());
    let consumer = connect(&live.engine_ws, "agentstest-consumer");
    // Every observer an agent sets up delivers there.
    let agents = "harness::observer::deliver";
    consumer.register_function(
        agents,
        RegisterFunction::new(|_: Value| Ok::<_, iii_sdk::errors::Error>(json!({ "ok": true }))),
    );
    // A page's own target, which nobody observes.
    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let sink = seen.clone();
    consumer.register_function(
        "agentstest::viewer",
        RegisterFunction::new(move |envelope: Value| {
            sink.lock().unwrap().push(envelope["output"].clone());
            Ok::<_, iii_sdk::errors::Error>(json!({ "ok": true }))
        })
        .observable(false),
    );

    let watched = [
        (EventKind::FrameEvent, "browser::on-frame-event"),
        (EventKind::Picked, "browser::on-picked"),
        (EventKind::FieldEvent, "browser::on-field-event"),
    ];
    for (kind, id) in watched {
        let refused = consumer.observe(Source::function(id), agents);
        let err = timeout(Duration::from_secs(10), refused.ready())
            .await
            .expect("refusal in time")
            .expect_err("it refuses an agent's observer");
        assert!(format!("{err}").contains("NOT_FOR_AGENTS"), "{id}: {err}");
        let _ = refused.dispose().await;

        let viewer = consumer.observe(
            Source::function(id).capture([Capture::Output]),
            "agentstest::viewer",
        );
        await_active(&viewer).await;
        eventually(id, || emitter.is_observed(kind, "A")).await;
        let event = json!({ "session_id": "A", "of": id });
        emitter.emit(kind, "A", &event).await;
        eventually(id, || seen.lock().unwrap().contains(&event)).await;
        viewer.dispose().await.expect("dispose");
    }
    // The events that agents react to stay theirs.
    let navigated = consumer.observe(Source::function("browser::on-navigated"), agents);
    await_active(&navigated).await;

    consumer.shutdown_async().await;
    provider.shutdown_async().await;
}

#[tokio::test]
async fn functions_with_secrets_or_documents_refuse_observers() {
    let Some(mut live) = Live::boot().await else {
        eprintln!("skipping: `iii` not available");
        return;
    };
    live.spawn_worker().expect("worker started");
    let client = register_worker(&live.engine_ws, InitOptions::default());

    // Wait for the worker's registrations.
    let deadline = Instant::now() + Duration::from_secs(30);
    let functions = loop {
        let listed = timeout(
            Duration::from_secs(10),
            client.call(CallRequest {
                function_id: "engine::functions::list".into(),
                payload: json!({ "include_internal": true }),
                action: None,
                timeout_ms: Some(10_000),
            }),
        )
        .await
        .expect("functions list in time")
        .expect("functions list");
        let functions = listed["functions"].as_array().cloned().unwrap_or_default();
        let there = |id: &&str| functions.iter().any(|f| f["function_id"] == **id);
        if CLOSED.iter().all(there) {
            break functions;
        }
        assert!(Instant::now() < deadline, "the worker registered nothing");
        sleep(Duration::from_millis(250)).await;
    };
    let entry = |id: &str| {
        functions
            .iter()
            .find(|f| f["function_id"] == id)
            .unwrap_or_else(|| panic!("{id} is registered"))
            .clone()
    };
    for id in CLOSED {
        assert_eq!(entry(id)["observable"], false, "{id}: {}", entry(id));
    }
    for id in OPEN {
        assert_ne!(entry(id)["observable"], false, "{id}: {}", entry(id));
    }

    client.register_function(
        "cookietest::sink",
        RegisterFunction::new(|_: Value| Ok::<_, iii_sdk::errors::Error>(json!({ "ok": true }))),
    );
    for id in CLOSED {
        let observer = client.observe(Source::function(id), "cookietest::sink");
        let err = timeout(Duration::from_secs(10), observer.ready())
            .await
            .expect("refusal in time")
            .expect_err("it refuses observers");
        assert!(format!("{err}").contains("NOT_OBSERVABLE"), "{id}: {err}");
        let _ = observer.dispose().await;
    }
    for id in OPEN {
        let observer = client.observe(Source::function(id), "cookietest::sink");
        await_active(&observer).await;
        observer.dispose().await.expect("dispose");
    }

    client.shutdown_async().await;
}
