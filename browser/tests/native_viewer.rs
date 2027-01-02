//! What a native viewer (the iii app's `RemoteScreen`) needs from the live
//! view, end to end against a real Chromium: named viewers holding the
//! screencast through a lease that lapses when the app vanishes, sharper
//! frames at a viewer's `scale` under `frame_density`, phone emulation the
//! page can actually see (touch, an Android user agent), and horizontal
//! scrolling. Each test boots its own `iii` engine and worker, like
//! `integration.rs`, and self-skips when `iii` or a Chromium is absent. The
//! Chromium is the one the worker itself would launch (`resolve_executable`:
//! a system install, the managed download, or a Playwright/Puppeteer copy).

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use base64::Engine;
use iii_sdk::CallRequest;
use iii_sdk::{IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

#[path = "native_viewer/asking.rs"]
mod asking;
#[path = "native_viewer/holder.rs"]
mod holder;
#[path = "native_viewer/messages.rs"]
mod messages;
#[path = "support/page_ratio.rs"]
mod page_ratio;
#[path = "native_viewer/previews.rs"]
mod previews;
#[path = "support/private_home.rs"]
mod private_home;
#[path = "native_viewer/recording.rs"]
mod recording;
#[path = "support/required.rs"]
mod required;
#[path = "native_viewer/steps.rs"]
mod steps;
#[path = "native_viewer/typing.rs"]
mod typing;
#[path = "native_viewer/windows.rs"]
mod windows;
#[path = "native_viewer/wrong.rs"]
mod wrong;

struct Harness {
    iii: Child,
    worker: Child,
    engine_ws: String,
    config_path: PathBuf,
    data_dir: PathBuf,
}

impl Drop for Harness {
    fn drop(&mut self) {
        // SIGTERM first so the worker closes its Chromium (see
        // integration.rs).
        // SAFETY: plain libc call on the child pid we spawned.
        unsafe {
            libc::kill(self.worker.id() as i32, libc::SIGTERM);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if matches!(self.worker.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.worker.kill();
        let _ = self.worker.wait();
        let _ = self.iii.kill();
        let _ = self.iii.wait();
        let _ = std::fs::remove_file(&self.config_path);
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

/// The worker's own resolver decides, so a machine whose only Chromium is a
/// Playwright or downloaded copy runs these tests too.
fn chromium_present() -> bool {
    required::required(
        browser::chromium::resolve_executable(&browser::config::WorkerConfig::default()),
        "a Chromium",
    )
    .is_some()
}

/// Boot an engine and the worker, the worker seeded with `seed` (YAML
/// under `browser:`). None when `iii` or a Chromium is missing.
async fn boot(seed: &str) -> Option<Harness> {
    boot_with(seed, &[]).await
}

/// For [`boot_with`]. The worker waits twenty times as long for a name, and a click
/// for a picture: what comes of it must not depend on how busy the machine is.
const PATIENT: &[(&str, &str)] = &[("BROWSER_TEST_WAITS_LONGER", "20")];

/// `boot`, with `env` set on the worker process.
async fn boot_with(seed: &str, env: &[(&str, &str)]) -> Option<Harness> {
    let iii_bin = required::required(which::which("iii").ok(), "`iii` on PATH")?;
    if !chromium_present() || !private_home::in_child() {
        return None;
    }
    let port = TcpListener::bind("127.0.0.1:0")
        .ok()?
        .local_addr()
        .ok()?
        .port();
    let engine_ws = format!("ws://127.0.0.1:{port}");
    let config_path = std::env::temp_dir().join(format!(
        "browser-native-viewer-{}.yaml",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::write(
        &config_path,
        format!(
            "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
        ),
    )
    .ok()?;
    let data_dir = std::env::temp_dir().join(format!(
        "browser-native-viewer-data-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&data_dir).ok()?;
    // Written before the engine starts, so failing here leaks no process.
    let seed_path = data_dir.join("browser-seed.yaml");
    std::fs::write(&seed_path, format!("browser:\n{seed}")).ok()?;

    let mut iii = Command::new(&iii_bin)
        .args(["--config", config_path.to_str()?, "--no-update-check"])
        .current_dir(&data_dir)
        // The engine writes an `iii ps` marker under $HOME/.iii/run.
        .env("HOME", &data_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    sleep(Duration::from_millis(800)).await;

    let worker = match worker_cmd(&engine_ws, &data_dir, env).spawn() {
        Ok(worker) => worker,
        Err(_) => {
            let _ = iii.kill();
            let _ = iii.wait();
            let _ = std::fs::remove_file(config_path);
            return None;
        }
    };
    sleep(Duration::from_millis(3000)).await;
    Some(Harness {
        iii,
        worker,
        engine_ws,
        config_path,
        data_dir,
    })
}

fn worker_cmd(engine_ws: &str, data_dir: &std::path::Path, env: &[(&str, &str)]) -> Command {
    let worker_log = std::env::var_os("BROWSER_TEST_WORKER_LOG")
        .and_then(|path| std::fs::File::create(path).ok());
    let mut worker_cmd = Command::new(env!("CARGO_BIN_EXE_browser"));
    worker_cmd
        .arg("--url")
        .arg(engine_ws)
        .arg("--config")
        .arg(data_dir.join("browser-seed.yaml"))
        .env("III_COMPOSE_DIR", data_dir)
        // The worker writes its `iii ps` marker under $HOME/.iii/run.
        .env("HOME", data_dir)
        .envs(env.iter().copied());
    match worker_log {
        Some(file) => {
            let err = file
                .try_clone()
                .ok()
                .map(Stdio::from)
                .unwrap_or(Stdio::null());
            worker_cmd
                .env(
                    "RUST_LOG",
                    std::env::var("BROWSER_TEST_WORKER_RUST_LOG")
                        .unwrap_or_else(|_| "debug".into()),
                )
                .stdout(file)
                .stderr(err)
        }
        None => worker_cmd.stdout(Stdio::null()).stderr(Stdio::null()),
    };
    worker_cmd
}

async fn connect(h: &Harness) -> IIIClient {
    let client = register_worker(&h.engine_ws, InitOptions::default());
    sleep(Duration::from_millis(500)).await;
    client
}

async fn try_call(client: &IIIClient, function_id: &str, payload: Value) -> Result<Value, String> {
    timeout(
        Duration::from_secs(60),
        client.call(CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: None,
            timeout_ms: Some(45_000),
        }),
    )
    .await
    .map_err(|_| format!("{function_id} timed out"))?
    .map_err(|e| format!("{function_id} failed: {e}"))
}

async fn call(client: &IIIClient, function_id: &str, payload: Value) -> Value {
    try_call(client, function_id, payload)
        .await
        .unwrap_or_else(|e| panic!("{e}"))
}

/// A loopback HTTP server answering every request with `html`; lives as
/// long as the test process.
/// Each connection has its own thread: Chromium opens some ahead and sends
/// nothing on them, and the page's request must not wait behind one of those.
fn serve_html(html: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for mut stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                    html.len()
                );
                let _ = stream.write_all(response.as_bytes());
            });
        }
    });
    format!("http://{addr}/")
}

/// Repaints every 50 ms, so the screencast keeps producing frames.
const ANIMATED_PAGE: &str = "<!doctype html><html><head><meta name=viewport \
    content='width=device-width,initial-scale=1'></head><body style='margin:0'>\
    <div id=c style='height:100vh;background:red'></div><script>let n=0;\
    setInterval(()=>{n++;c.style.background=n%2?'red':'blue';c.textContent=n},50)\
    </script></body></html>";

/// Logs the input events it sees into `window.__events`; a fixed red
/// square at the top left is the click target.
const INPUT_PAGE: &str = "<!doctype html><html><head><meta name=viewport \
    content='width=device-width,initial-scale=1'><style>body{margin:0;height:3000px}\
    #t{position:fixed;left:0;top:0;width:200px;height:200px;background:#c33}</style>\
    </head><body><div id=t></div><script>window.__events=[];for(const type of \
    ['touchstart','touchend','pointerdown','pointerup','mousedown','mouseup','click',\
    'dblclick']){document.addEventListener(type,e=>window.__events.push(type+\
    (e.pointerType?':'+e.pointerType:'')),true)}</script></body></html>";

/// A document far larger than any viewport in both directions.
const WIDE_PAGE: &str = "<!doctype html><html><head><style>html{scroll-behavior:auto}\
    body{margin:0;width:4000px;height:4000px;background:linear-gradient(135deg,#fff,#06b)}\
    </style></head><body></body></html>";

/// Nothing on it ever repaints by itself: a tall striped page, no timers.
const STATIC_PAGE: &str = "<!doctype html><html><head><meta name=viewport \
    content='width=device-width'><style>body{margin:0}div{height:300px}</style></head>\
    <body><div style='background:#b91c1c'></div><div style='background:#1d4ed8'></div>\
    <div style='background:#047857'></div><div style='background:#a16207'></div>\
    <div style='background:#6d28d9'></div><div style='background:#0f766e'></div>\
    <div style='background:#be185d'></div><div style='background:#334155'></div>\
    </body></html>";

/// Text, a gradient and a running counter: what a phone shows most, and
/// what a denser frame makes legible.
const TEXT_PAGE: &str = "<!doctype html><html><head><meta name=viewport \
    content='width=device-width,initial-scale=1'><style>body{margin:0;font:16px/1.5 \
    sans-serif;color:#222}header{padding:16px;background:linear-gradient(90deg,#0b6,#06b);\
    color:#fff;font-size:22px}p{margin:12px 16px}</style></head><body><header>iii browser \
    <span id=n>0</span></header><p>Lorem ipsum dolor sit amet, consectetur adipiscing elit, \
    sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim \
    veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo \
    consequat.</p><p>Duis aute irure dolor in reprehenderit in voluptate velit esse cillum \
    dolore eu fugiat nulla pariatur. Excepteur sint occaecat cupidatat non proident, sunt in \
    culpa qui officia deserunt mollit anim id est laborum.</p><p>Sed ut perspiciatis unde \
    omnis iste natus error sit voluptatem accusantium doloremque laudantium, totam rem \
    aperiam, eaque ipsa quae ab illo inventore veritatis et quasi architecto beatae vitae \
    dicta sunt explicabo.</p><p>Nemo enim ipsam voluptatem quia voluptas sit aspernatur aut \
    odit aut fugit, sed quia consequuntur magni dolores eos qui ratione voluptatem sequi \
    nesciunt.</p><script>let k=0;setInterval(()=>{n.textContent=++k},50)</script></body>\
    </html>";

async fn open(client: &IIIClient, url: &str) -> String {
    let started = call(client, "browser::sessions::start", json!({ "url": url })).await;
    started["session_id"]
        .as_str()
        .expect("session_id")
        .to_string()
}

async fn evaluate(client: &IIIClient, session_id: &str, expression: &str) -> Value {
    let out = call(
        client,
        "browser::evaluate",
        json!({ "session_id": session_id, "expression": expression }),
    )
    .await;
    assert_eq!(out["ok"], true, "{expression}: {out}");
    out["value"].clone()
}

async fn screencast_active(client: &IIIClient, session_id: &str) -> bool {
    call(
        client,
        "browser::frame",
        json!({ "session_id": session_id }),
    )
    .await["active"]
        == true
}

/// Pixel size of a base64 JPEG/PNG.
fn image_size(base64: &str) -> (u32, u32) {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(base64)
        .expect("base64 frame");
    image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .expect("image format")
        .into_dimensions()
        .expect("image dimensions")
}

/// A frame newer than `after` whose JPEG is `want` pixels (±1 for the
/// rounding of the cap), within a few seconds. Returns its payload.
async fn frame_sized(client: &IIIClient, session_id: &str, after: u64, want: (u32, u32)) -> Value {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut last = (0, 0);
    loop {
        let frame = call(
            client,
            "browser::frame",
            json!({ "session_id": session_id }),
        )
        .await;
        if let (Some(data), Some(seq)) = (frame["frame"].as_str(), frame["frame_seq"].as_u64())
            && seq > after
        {
            last = image_size(data);
            if last.0.abs_diff(want.0) <= 1 && last.1.abs_diff(want.1) <= 1 {
                return frame;
            }
        }
        assert!(
            Instant::now() < deadline,
            "no {}x{} frame after seq {after}; the newest was {}x{}",
            want.0,
            want.1,
            last.0,
            last.1
        );
        sleep(Duration::from_millis(100)).await;
    }
}

fn frame_seq(frame: &Value) -> u64 {
    frame["frame_seq"].as_u64().expect("frame_seq")
}

/// Repeating a named start only renews it: one stop releases it, however
/// many starts came first. A named viewer and the console's anonymous one
/// hold the screencast independently, and a stop for an id that holds
/// nothing releases nothing.
#[tokio::test]
async fn a_named_viewer_is_idempotent_and_independent_of_anonymous_ones() {
    let Some(h) = boot("  max_sessions: 4\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let url = serve_html(ANIMATED_PAGE);
    let id = open(&client, &url).await;

    let start = |viewer: &str| json!({ "session_id": id, "viewer_id": viewer, "lease_ms": 20_000, "scale": 1.0 });
    for _ in 0..3 {
        let out = call(&client, "browser::screencast::start", start("android-a")).await;
        assert_eq!(out["ok"], true, "{out}");
    }
    assert!(screencast_active(&client, &id).await);
    call(
        &client,
        "browser::screencast::stop",
        json!({ "session_id": id, "viewer_id": "android-a" }),
    )
    .await;
    assert!(
        !screencast_active(&client, &id).await,
        "three starts by one viewer must be released by its one stop"
    );

    // The console (anonymous) and a named viewer together.
    call(
        &client,
        "browser::screencast::start",
        json!({ "session_id": id }),
    )
    .await;
    call(&client, "browser::screencast::start", start("android-b")).await;
    // Unknown id, then a stray anonymous stop: neither may take the named
    // viewer's slot.
    call(
        &client,
        "browser::screencast::stop",
        json!({ "session_id": id, "viewer_id": "nobody" }),
    )
    .await;
    call(
        &client,
        "browser::screencast::stop",
        json!({ "session_id": id }),
    )
    .await;
    call(
        &client,
        "browser::screencast::stop",
        json!({ "session_id": id }),
    )
    .await;
    assert!(
        screencast_active(&client, &id).await,
        "a stray anonymous stop took the named viewer's slot"
    );
    call(
        &client,
        "browser::screencast::stop",
        json!({ "session_id": id, "viewer_id": "android-b" }),
    )
    .await;
    assert!(!screencast_active(&client, &id).await);

    // An unusable id is refused before anything is held.
    let refused = try_call(
        &client,
        "browser::screencast::start",
        json!({ "session_id": id, "viewer_id": "x".repeat(129) }),
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    assert!(!screencast_active(&client, &id).await);

    call(
        &client,
        "browser::sessions::stop",
        json!({ "session_id": id }),
    )
    .await;
    client.shutdown_async().await;
}

/// A viewer that vanishes without a stop (an app killed or sent to the
/// background) holds the tab only until its lease lapses: the reaper drops
/// it within lease + 2 s, the screencast stops, and the tab, unwatched
/// again, goes to sleep on its idle timer. A renewed lease does not lapse.
#[tokio::test]
async fn a_lapsed_lease_stops_pinning_the_tab() {
    let Some(h) = boot("  inactive_after_ms: 2500\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let url = serve_html(ANIMATED_PAGE);
    let id = open(&client, &url).await;
    let lease = json!({ "session_id": id, "viewer_id": "android-gone", "lease_ms": 5_000 });

    // Renewed every 2 s for 8 s (longer than the lease): still held, and the
    // tab never slept although its idle time is 2.5 s.
    for _ in 0..4 {
        call(&client, "browser::screencast::start", lease.clone()).await;
        sleep(Duration::from_millis(2000)).await;
    }
    assert!(
        screencast_active(&client, &id).await,
        "a renewed lease lapsed"
    );

    // The app is gone: no more renewals, no stop.
    call(&client, "browser::screencast::start", lease.clone()).await;
    let renewed = Instant::now();
    let mut released = None;
    while renewed.elapsed() < Duration::from_secs(12) {
        if !screencast_active(&client, &id).await {
            released = Some(renewed.elapsed());
            break;
        }
        sleep(Duration::from_millis(200)).await;
    }
    let released = released.expect("the lapsed viewer still holds the screencast after 12 s");
    assert!(
        released >= Duration::from_millis(4_500),
        "released after {released:?}, before the 5 s lease ran out"
    );
    assert!(
        released <= Duration::from_millis(7_500),
        "released after {released:?}, later than lease + 2 s (+0.5 s slack)"
    );

    // Unwatched now, the tab sleeps on its 2.5 s idle timer.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let listed = call(&client, "browser::sessions::list", json!({})).await;
        let tab = listed["sessions"]
            .as_array()
            .and_then(|tabs| tabs.iter().find(|t| t["session_id"] == id.as_str()))
            .cloned()
            .expect("tab listed");
        if tab["active"] == false {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the tab stayed awake after its viewer lapsed: {tab}"
        );
        sleep(Duration::from_millis(250)).await;
    }

    // A start after the lapse wakes the tab and joins afresh.
    call(&client, "browser::screencast::start", lease.clone()).await;
    assert!(screencast_active(&client, &id).await);
    call(
        &client,
        "browser::screencast::stop",
        json!({ "session_id": id, "viewer_id": "android-gone" }),
    )
    .await;
    // The start did not wait for the page: as it arrives, the worker asks the
    // compositor for its picture, which counts as a viewer for a moment.
    let deadline = Instant::now() + Duration::from_secs(5);
    while screencast_active(&client, &id).await {
        assert!(Instant::now() < deadline, "still watched after its stop");
        sleep(Duration::from_millis(50)).await;
    }
    client.shutdown_async().await;
}

/// With `frame_density: 2`, a named viewer at `scale` 2 gets frames at
/// twice the viewport's CSS pixels while the payload's `width`/`height` stay
/// CSS; the console's anonymous viewer alone gets 1x; when the named viewer
/// leaves, the cast restarts at 1x. Screenshots and `act` coordinates do
/// not move.
#[tokio::test]
async fn a_viewer_scale_sharpens_frames_under_frame_density() {
    let Some(h) = boot("  frame_density: 2\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let url = serve_html(INPUT_PAGE);
    let id = open(&client, &url).await;

    // A screenshot of the fresh 1280x800 tab is 1280x800, not 2560x1600.
    let shot = call(
        &client,
        "browser::screenshot",
        json!({ "session_id": id, "format": "png" }),
    )
    .await;
    let png = shot["content"][0]["data"].as_str().expect("png data");
    assert_eq!(image_size(png), (1280, 800), "screenshot size moved");
    let ratio = evaluate(&client, &id, "window.devicePixelRatio").await;
    assert_eq!(ratio.as_f64(), Some(page_ratio::page_ratio(1.0, 2.0)));
    // A click by coordinates lands where the CSS pixels say.
    call(
        &client,
        "browser::act",
        json!({ "session_id": id, "action": "click", "x": 100, "y": 100 }),
    )
    .await;
    let events = evaluate(&client, &id, "window.__events.join(' ')").await;
    assert!(
        events.as_str().unwrap_or_default().contains("click"),
        "the click missed the target: {events}"
    );

    // The page repaints so frames keep coming.
    evaluate(
        &client,
        &id,
        "setInterval(()=>{document.getElementById('t').style.background=\
         '#'+Math.floor(Math.random()*0xffffff).toString(16).padStart(6,'0')},50); true",
    )
    .await;
    call(
        &client,
        "browser::resize",
        json!({ "session_id": id, "width": 412, "height": 915 }),
    )
    .await;

    // The console alone: 1x.
    call(
        &client,
        "browser::screencast::start",
        json!({ "session_id": id }),
    )
    .await;
    let frame = frame_sized(&client, &id, 0, (412, 915)).await;
    assert_eq!(
        (frame["width"].as_u64(), frame["height"].as_u64()),
        (Some(412), Some(915))
    );

    // A phone at scale 2 joins: 2x, the payload still in CSS pixels.
    call(
        &client,
        "browser::screencast::start",
        json!({ "session_id": id, "viewer_id": "android-hd", "scale": 2.0 }),
    )
    .await;
    let sharp = frame_sized(&client, &id, frame_seq(&frame), (824, 1830)).await;
    assert_eq!(
        (sharp["width"].as_u64(), sharp["height"].as_u64()),
        (Some(412), Some(915)),
        "the frame payload left CSS pixels: {}",
        sharp["width"]
    );

    // A renewal asking for 3 is held to frame_density (2): no change.
    call(
        &client,
        "browser::screencast::start",
        json!({ "session_id": id, "viewer_id": "android-hd", "scale": 3.0 }),
    )
    .await;
    let held = frame_sized(&client, &id, frame_seq(&sharp), (824, 1830)).await;

    // The phone leaves: back to 1x for the console.
    call(
        &client,
        "browser::screencast::stop",
        json!({ "session_id": id, "viewer_id": "android-hd" }),
    )
    .await;
    frame_sized(&client, &id, frame_seq(&held), (412, 915)).await;

    // Still CSS-sized for everything else, at the new viewport.
    let shot = call(
        &client,
        "browser::screenshot",
        json!({ "session_id": id, "format": "png" }),
    )
    .await;
    let png = shot["content"][0]["data"].as_str().expect("png data");
    assert_eq!(image_size(png), (412, 915), "screenshot size moved");

    call(
        &client,
        "browser::screencast::stop",
        json!({ "session_id": id }),
    )
    .await;
    assert!(!screencast_active(&client, &id).await);
    client.shutdown_async().await;
}

/// A page that never repaints still shows its new size after a resize:
/// the viewer gets a frame of the new viewport each time (growing and
/// shrinking), with a newer `frame_seq`, never the old picture again.
#[tokio::test]
async fn a_resize_over_a_static_page_brings_a_frame_of_the_new_size() {
    let Some(h) = boot("  max_sessions: 4\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let url = serve_html(STATIC_PAGE);
    let id = open(&client, &url).await;
    call(
        &client,
        "browser::resize",
        json!({ "session_id": id, "width": 412, "height": 860,
                "device_scale_factor": 2.625, "mobile": true, "fit": true }),
    )
    .await;
    call(
        &client,
        "browser::screencast::start",
        json!({ "session_id": id, "viewer_id": "android-static", "scale": 2.0 }),
    )
    .await;
    // At the default `frame_density` (2), the viewer's scale 2 doubles
    // every frame, Chromium's and the worker's own capture alike.
    let mut frame = frame_sized(&client, &id, 0, (824, 1720)).await;
    evaluate(&client, &id, "scrollTo(0, 1200); true").await;
    for (width, height) in [(412, 600), (412, 860), (800, 700), (419, 337)] {
        let asked = Instant::now();
        call(
            &client,
            "browser::resize",
            json!({ "session_id": id, "width": width, "height": height,
                    "device_scale_factor": 2.625, "mobile": true, "fit": true }),
        )
        .await;
        let next = frame_sized(&client, &id, frame_seq(&frame), (width * 2, height * 2)).await;
        eprintln!(
            "resize to {width}x{height}: a frame of the new size after {} ms",
            asked.elapsed().as_millis()
        );
        assert_eq!(
            (next["width"].as_u64(), next["height"].as_u64()),
            (Some(u64::from(width)), Some(u64::from(height))),
            "the payload must name the new viewport"
        );
        frame = next;
    }
    client.shutdown_async().await;
}

/// A viewer's first start and the phone resize that comes with it, sent at
/// once (the iii app does, 3 ms apart), then the reload for the phone's user
/// agent: the cast must end up running, so a change on the page arrives as
/// a newer frame of the phone's size. At the default `frame_density` (2)
/// the cast is capped, and the worker used to stop and start it again at the
/// reload's commit too; there Chromium could go silent on it for good while
/// the worker counted a viewer, and the page never repainted in the viewer.
/// It takes a release build's timing to show (`cargo test --release`): it
/// failed within ten rounds there, never in a debug build. A Chrome that
/// drops the resize's view size at the reload's commit (159) fails round 0
/// of any build unless the worker sends the size again.
#[tokio::test]
async fn a_start_racing_the_first_resize_leaves_the_cast_running() {
    let Some(h) = boot("  max_sessions: 4\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let url = serve_html(STATIC_PAGE);
    for round in 0..20 {
        let id = open(&client, &url).await;
        // The numbers of the emulator the app test failed on (a folded
        // Fold: 443x795 dp at 2.4375).
        let start = json!({ "session_id": id, "viewer_id": format!("android-race-{round}"),
                            "lease_ms": 20000, "scale": 2.44 });
        let resize = json!({ "session_id": id, "width": 443, "height": 795,
                             "device_scale_factor": 2.4375, "mobile": true, "fit": true });
        let (started, resized) = tokio::join!(
            call(&client, "browser::screencast::start", start),
            call(&client, "browser::resize", resize),
        );
        assert_eq!(started["ok"], true, "{started}");
        assert_eq!(resized["mobile"], true, "{resized}");
        // The app reloads once for the phone's user agent.
        if resized["mode_changed"] == true {
            call(
                &client,
                "browser::history",
                json!({ "session_id": id, "action": "reload" }),
            )
            .await;
        }
        // Let the restarts' own frames (or the worker's captures) settle.
        sleep(Duration::from_millis(1_200)).await;
        let before = frame_seq(&call(&client, "browser::frame", json!({ "session_id": id })).await);
        evaluate(
            &client,
            &id,
            &format!(
                "document.body.style.background = 'rgb({}, 40, 90)'; true",
                10 + round * 9
            ),
        )
        .await;
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let frame = call(&client, "browser::frame", json!({ "session_id": id })).await;
            if frame_seq(&frame) > before {
                let size = image_size(frame["frame"].as_str().expect("frame"));
                assert_eq!(size, (886, 1590), "round {round}: a frame of another size");
                break;
            }
            assert!(
                Instant::now() < deadline,
                "round {round}: the page changed but no frame came after seq {before}: the cast stopped"
            );
            sleep(Duration::from_millis(100)).await;
        }
        call(
            &client,
            "browser::sessions::stop",
            json!({ "session_id": id }),
        )
        .await;
    }
    client.shutdown_async().await;
}

/// At `frame_density` 1 a named viewer's `scale` above 1 cannot sharpen
/// anything: frames stay CSS-sized. Below 1 it shrinks them (less to send),
/// unless the console also watches.
#[tokio::test]
async fn frame_density_one_keeps_css_frames_and_a_small_scale_shrinks_them() {
    let Some(h) = boot("  frame_density: 1\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let url = serve_html(ANIMATED_PAGE);
    let id = open(&client, &url).await;
    call(
        &client,
        "browser::resize",
        json!({ "session_id": id, "width": 400, "height": 800 }),
    )
    .await;
    call(
        &client,
        "browser::screencast::start",
        json!({ "session_id": id, "viewer_id": "android-hd", "scale": 2.5 }),
    )
    .await;
    let frame = frame_sized(&client, &id, 0, (400, 800)).await;
    call(
        &client,
        "browser::screencast::start",
        json!({ "session_id": id, "viewer_id": "android-hd", "scale": 0.5 }),
    )
    .await;
    let small = frame_sized(&client, &id, frame_seq(&frame), (200, 400)).await;
    assert_eq!(small["width"], 400, "{}", small["width"]);
    // The console joins: never below 1x for it.
    call(
        &client,
        "browser::screencast::start",
        json!({ "session_id": id }),
    )
    .await;
    frame_sized(&client, &id, frame_seq(&small), (400, 800)).await;
    client.shutdown_async().await;
}

/// `resize` with `mobile: true` makes the page a phone: touch points,
/// `(pointer: coarse)`, an Android Chrome user agent of this Chromium's
/// major version with client hints, and an `act` click that arrives as a
/// tap (touch events, then the click). `mobile: false` brings back the
/// desktop page it had. A fit under several viewers applies like any resize.
#[tokio::test]
async fn mobile_resize_emulates_a_phone_the_page_can_see() {
    let Some(h) = boot("  max_sessions: 4\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let url = serve_html(INPUT_PAGE);
    let id = open(&client, &url).await;

    let probe = "JSON.stringify({touch: navigator.maxTouchPoints, \
         coarse: matchMedia('(pointer: coarse)').matches, ua: navigator.userAgent, \
         platform: navigator.platform, mobile: navigator.userAgentData ? \
         navigator.userAgentData.mobile : null, uaPlatform: navigator.userAgentData ? \
         navigator.userAgentData.platform : null, brands: navigator.userAgentData ? \
         navigator.userAgentData.brands.map(b => b.brand + '/' + b.version).join(',') : null, \
         width: innerWidth, dpr: devicePixelRatio})";
    let read = |value: Value| -> Value {
        serde_json::from_str(value.as_str().expect("probe string")).expect("probe json")
    };
    let desktop = read(evaluate(&client, &id, probe).await);
    eprintln!("desktop page sees: {desktop}");
    let desktop_ua = desktop["ua"].as_str().expect("ua").to_string();
    let major = desktop_ua
        .split("Chrome/")
        .nth(1)
        .and_then(|v| v.split('.').next())
        .expect("chrome major")
        .to_string();
    assert!(!desktop_ua.contains("Android"), "{desktop_ua}");

    let resized = call(
        &client,
        "browser::resize",
        json!({ "session_id": id, "width": 412, "height": 915,
                "device_scale_factor": 2.625, "mobile": true, "fit": true }),
    )
    .await;
    assert_eq!(resized["mobile"], true, "{resized}");
    assert_eq!(resized["mode_changed"], true, "{resized}");
    let again = call(
        &client,
        "browser::resize",
        json!({ "session_id": id, "width": 412, "height": 915,
                "device_scale_factor": 2.625, "mobile": true, "fit": true }),
    )
    .await;
    assert_eq!(again["mode_changed"], false, "{again}");

    // The user agent reaches the page on its next load.
    call(
        &client,
        "browser::history",
        json!({ "session_id": id, "action": "reload" }),
    )
    .await;
    let phone = read(evaluate(&client, &id, probe).await);
    eprintln!("phone page sees: {phone}");
    assert!(phone["touch"].as_i64().unwrap_or(0) > 0, "{phone}");
    assert_eq!(phone["coarse"], true, "{phone}");
    let ua = phone["ua"].as_str().unwrap_or_default();
    assert!(ua.contains("Android"), "{ua}");
    assert!(ua.contains("Mobile Safari"), "{ua}");
    assert!(
        ua.contains(&format!("Chrome/{major}.")),
        "{ua} vs major {major}"
    );
    assert_eq!(phone["mobile"], true, "{phone}");
    assert_eq!(phone["uaPlatform"], "Android", "{phone}");
    assert_eq!(phone["width"], 412, "{phone}");

    // A click is a tap: touch events first, then the click.
    call(
        &client,
        "browser::act",
        json!({ "session_id": id, "action": "click", "x": 50, "y": 60 }),
    )
    .await;
    let events = evaluate(&client, &id, "window.__events.join(' ')").await;
    let events = events.as_str().unwrap_or_default().to_string();
    eprintln!("phone click events: {events}");
    let at = |name: &str| events.split(' ').position(|e| e.starts_with(name));
    let (Some(start), Some(end), Some(click)) = (at("touchstart"), at("touchend"), at("click"))
    else {
        panic!("a phone click must arrive as touchstart, touchend, click: {events}");
    };
    assert!(start < end && end < click, "{events}");
    // A double click is two taps.
    evaluate(&client, &id, "window.__events = []; true").await;
    call(
        &client,
        "browser::act",
        json!({ "session_id": id, "action": "click", "x": 50, "y": 60, "click_count": 2 }),
    )
    .await;
    let events = evaluate(&client, &id, "window.__events.join(' ')").await;
    let events = events.as_str().unwrap_or_default().to_string();
    eprintln!("phone double click events: {events}");
    assert_eq!(events.matches("touchstart").count(), 2, "{events}");

    // Several viewers: a fit applies like any resize, so it shrinks the
    // viewport too (it used to only grow it while more than one watched).
    for _ in 0..2 {
        call(
            &client,
            "browser::screencast::start",
            json!({ "session_id": id }),
        )
        .await;
    }
    let fitted = call(
        &client,
        "browser::resize",
        json!({ "session_id": id, "width": 390, "height": 844,
                "device_scale_factor": 2.625, "mobile": true, "fit": true }),
    )
    .await;
    assert_eq!(
        (fitted["width"].as_u64(), fitted["mobile"].as_bool()),
        (Some(390), Some(true)),
        "{fitted}"
    );
    assert_eq!(fitted["mode_changed"], false, "{fitted}");
    for _ in 0..2 {
        call(
            &client,
            "browser::screencast::stop",
            json!({ "session_id": id }),
        )
        .await;
    }

    // Back to desktop: the page it had before.
    let back = call(
        &client,
        "browser::resize",
        json!({ "session_id": id, "width": 1280, "height": 800 }),
    )
    .await;
    assert_eq!(back["mobile"], false, "{back}");
    assert_eq!(back["mode_changed"], true, "{back}");
    call(
        &client,
        "browser::history",
        json!({ "session_id": id, "action": "reload" }),
    )
    .await;
    let restored = read(evaluate(&client, &id, probe).await);
    eprintln!("desktop again: {restored}");
    assert_eq!(restored["ua"], desktop["ua"], "{restored}");
    assert_eq!(restored["touch"], desktop["touch"], "{restored}");
    assert_eq!(restored["coarse"], desktop["coarse"], "{restored}");
    assert_eq!(restored["mobile"], desktop["mobile"], "{restored}");
    call(
        &client,
        "browser::act",
        json!({ "session_id": id, "action": "click", "x": 50, "y": 60 }),
    )
    .await;
    let events = evaluate(&client, &id, "window.__events.join(' ')").await;
    let events = events.as_str().unwrap_or_default().to_string();
    eprintln!("desktop click events: {events}");
    assert!(events.contains("mousedown"), "{events}");
    assert!(events.contains("click"), "{events}");
    assert!(!events.contains("touchstart"), "{events}");
    client.shutdown_async().await;
}

/// A tab opened on a url, regular or incognito, or opened blank and then
/// sent somewhere, has no earlier page: Back answers `moved: false` at once
/// instead of showing the `about:blank` the tab started from. Back and
/// Forward between real pages still work.
#[tokio::test]
async fn back_from_the_first_page_never_shows_about_blank() {
    let Some(h) = boot("  max_sessions: 4\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let first = serve_html(STATIC_PAGE);
    let second = serve_html(INPUT_PAGE);
    let history = |id: &str, action: &str| json!({ "session_id": id, "action": action });

    for incognito in [false, true] {
        let started = call(
            &client,
            "browser::sessions::start",
            json!({ "url": first, "incognito": incognito }),
        )
        .await;
        let id = started["session_id"]
            .as_str()
            .expect("session_id")
            .to_string();
        let back = call(&client, "browser::history", history(&id, "back")).await;
        assert_eq!(back["moved"], false, "incognito={incognito}: {back}");
        assert_eq!(back["url"], first.as_str(), "incognito={incognito}: {back}");

        call(
            &client,
            "browser::navigate",
            json!({ "session_id": id, "url": second }),
        )
        .await;
        let back = call(&client, "browser::history", history(&id, "back")).await;
        assert_eq!(
            (back["moved"].as_bool(), back["url"].as_str()),
            (Some(true), Some(first.as_str())),
            "{back}"
        );
        let again = call(&client, "browser::history", history(&id, "back")).await;
        assert_eq!(again["moved"], false, "incognito={incognito}: {again}");
        assert_eq!(
            again["url"],
            first.as_str(),
            "incognito={incognito}: {again}"
        );
        let forward = call(&client, "browser::history", history(&id, "forward")).await;
        assert_eq!(
            (forward["moved"].as_bool(), forward["url"].as_str()),
            (Some(true), Some(second.as_str())),
            "{forward}"
        );
        call(
            &client,
            "browser::sessions::stop",
            json!({ "session_id": id }),
        )
        .await;
    }

    // The app's new tab: opened blank, then sent to a page.
    let started = call(&client, "browser::sessions::start", json!({})).await;
    let id = started["session_id"]
        .as_str()
        .expect("session_id")
        .to_string();
    call(
        &client,
        "browser::navigate",
        json!({ "session_id": id, "url": first }),
    )
    .await;
    let back = call(&client, "browser::history", history(&id, "back")).await;
    assert_eq!(back["moved"], false, "{back}");
    assert_eq!(back["url"], first.as_str(), "{back}");
    client.shutdown_async().await;
}

/// While someone watches, a person's own tap from a viewer
/// (`ghost_cursor: false`) lands, and no action draws a cursor into the page,
/// not even one that asks for it (`ghost_cursor: true`, from an older
/// caller): the worker draws nothing into the page.
#[tokio::test]
async fn a_viewers_own_tap_draws_no_agent_cursor() {
    let Some(h) = boot("  max_sessions: 4\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let url = serve_html(INPUT_PAGE);
    let id = open(&client, &url).await;
    call(
        &client,
        "browser::screencast::start",
        json!({ "session_id": id, "viewer_id": "android-cursor" }),
    )
    .await;
    let cursor = "!!document.getElementById('iii-ghost-cursor')";
    for action in [
        json!({ "session_id": id, "action": "click", "x": 50, "y": 60, "ghost_cursor": false }),
        json!({ "session_id": id, "action": "scroll", "x": 50, "y": 60, "delta_y": 40, "ghost_cursor": false }),
    ] {
        call(&client, "browser::act", action).await;
    }
    let events = evaluate(&client, &id, "window.__events.join(' ')").await;
    assert!(
        events.as_str().unwrap_or_default().contains("click"),
        "the tap did not land: {events}"
    );
    assert_eq!(
        evaluate(&client, &id, cursor).await,
        false,
        "a viewer's tap drew the agent cursor"
    );
    call(
        &client,
        "browser::act",
        json!({ "session_id": id, "action": "click", "x": 50, "y": 60, "ghost_cursor": true }),
    )
    .await;
    assert_eq!(
        evaluate(&client, &id, cursor).await,
        false,
        "a click that asked for the cursor drew one into the page"
    );
    client.shutdown_async().await;
}

/// A request that fails at once (an unsafe port, refused before anything is
/// sent) is still recorded with its method and url, however fast its
/// failure follows its start: rounds of parallel fetches to `:9` and
/// `:6000`, some of them POSTs, every one of them in the network log with
/// its own url. The worker runs on one runtime thread, where tokio runs the
/// task woken last first: with the start and the failure in separate tasks
/// that lost the url of a few dozen failures out of 480, every run.
#[tokio::test]
async fn an_instant_failure_keeps_its_url() {
    let Some(h) = boot_with("  network_buffer: 2000\n", &[("TOKIO_WORKER_THREADS", "1")]).await
    else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let url = serve_html(STATIC_PAGE);
    let id = open(&client, &url).await;
    const ROUNDS: usize = 8;
    const PER_ROUND: usize = 60;
    for round in 0..ROUNDS {
        let fired = evaluate(
            &client,
            &id,
            &format!(
                "Promise.allSettled(Array.from({{length: {PER_ROUND}}}, (_, i) => \
                 fetch(`http://127.0.0.1:${{i % 2 ? 9 : 6000}}/refused?r={round}&i=${{i}}`, \
                 i % 3 ? {{}} : {{method: 'POST', body: 'x'}}))).then(r => r.length)"
            ),
        )
        .await;
        assert_eq!(fired, PER_ROUND as u64, "round {round}");
    }
    // Every failure is in the log, each with its own url and method.
    let want = ROUNDS * PER_ROUND;
    let deadline = Instant::now() + Duration::from_secs(10);
    let entries = loop {
        let read = call(
            &client,
            "browser::network::read",
            json!({ "session_id": id, "failed_only": true, "pattern": "refused", "limit": 2000 }),
        )
        .await;
        let entries = read["entries"].as_array().cloned().unwrap_or_default();
        let unnamed = call(
            &client,
            "browser::network::read",
            json!({ "session_id": id, "failed_only": true, "limit": 2000 }),
        )
        .await["entries"]
            .as_array()
            .map(|all| all.iter().filter(|e| e["url"] == "").count())
            .unwrap_or(0);
        assert_eq!(unnamed, 0, "failures recorded without their url");
        if entries.len() >= want || Instant::now() > deadline {
            break entries;
        }
        sleep(Duration::from_millis(200)).await;
    };
    assert_eq!(entries.len(), want, "not every failure was recorded");
    let mut seen = std::collections::BTreeSet::new();
    for entry in &entries {
        let url = entry["url"].as_str().unwrap_or_default();
        let query = url
            .split_once('?')
            .map(|(_, q)| q.to_string())
            .unwrap_or_default();
        let i: usize = query
            .split('&')
            .find_map(|kv| kv.strip_prefix("i="))
            .and_then(|i| i.parse().ok())
            .unwrap_or_else(|| panic!("no i in {url}"));
        let method = if i.is_multiple_of(3) { "POST" } else { "GET" };
        assert_eq!(entry["method"], method, "{entry}");
        assert_eq!(entry["error"], "net::ERR_UNSAFE_PORT", "{entry}");
        assert!(seen.insert(query.clone()), "recorded twice: {url}");
    }
    client.shutdown_async().await;
}

/// `act scroll` with `delta_x` moves the page sideways (and only sideways
/// when `delta_y` is left out); `delta_y` still scrolls down.
#[tokio::test]
async fn act_scroll_moves_sideways_with_delta_x() {
    let Some(h) = boot("  max_sessions: 4\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let url = serve_html(WIDE_PAGE);
    let id = open(&client, &url).await;

    let scrolled = |client: &IIIClient, id: &str, want: (i64, i64)| {
        let client = client.clone();
        let id = id.to_string();
        async move {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let at = evaluate(&client, &id, "[scrollX, scrollY]").await;
                let at = (
                    at[0].as_f64().unwrap_or(-1.0),
                    at[1].as_f64().unwrap_or(-1.0),
                );
                if (at.0 - want.0 as f64).abs() < 1.0 && (at.1 - want.1 as f64).abs() < 1.0 {
                    return;
                }
                assert!(
                    Instant::now() < deadline,
                    "scrolled to {at:?}, wanted {want:?}"
                );
                sleep(Duration::from_millis(100)).await;
            }
        }
    };

    let out = call(
        &client,
        "browser::act",
        json!({ "session_id": id, "action": "scroll", "x": 400, "y": 400, "delta_x": 300 }),
    )
    .await;
    assert_eq!(out["ok"], true, "{out}");
    scrolled(&client, &id, (300, 0)).await;
    call(
        &client,
        "browser::act",
        json!({ "session_id": id, "action": "scroll", "x": 400, "y": 400,
                "delta_x": -100, "delta_y": 250 }),
    )
    .await;
    scrolled(&client, &id, (200, 250)).await;
    client.shutdown_async().await;
}

/// Forty rows of 100 px, each with a name; three of them are a frame of the
/// page's own site with rows of its own, a frame of another site and a field.
const ROWS_PAGE: &str = "<!doctype html><script>const rows = (doc, name) => doc.write(\
    '<body style=\"margin:0;width:3000px\">' + Array.from({ length: 40 }, (_, i) =>\
    `<div id=${name}${i} style='width:300px;height:100px'>${name}${i}</div>`).join(''));\
    rows(document, 'row'); const size = 'display:block;box-sizing:border-box;border:0;width:300px;height:100px';\
    row12.outerHTML = `<iframe id=own style='${size}'></iframe>`; rows(own.contentDocument, 'in'); own.contentDocument.close();\
    row14.outerHTML = `<iframe id=far src='FAR' style='${size}'></iframe>`;\
    row16.outerHTML = `<input id=field value=typed style='${size}'>`</script>";

/// The element picked is the one under the pointer, and the one the highlight
/// drew, wherever the page is scrolled to and however it is zoomed. Chromium
/// looks it up from the top of the document: it gave the one that far above,
/// or none.
#[tokio::test]
async fn a_pick_takes_what_is_under_the_pointer_on_a_scrolled_page() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let (tx, mut picked) = tokio::sync::mpsc::unbounded_channel::<Value>();
    client.register_function(
        "iii::browser-test::picked",
        iii_sdk::RegisterFunction::new_async(move |event: Value| {
            let _ = tx.send(event["output"]["element"].clone());
            async move { Ok::<_, iii_sdk::errors::Error>(json!({ "ok": true })) }
        }),
    );
    let picks = client.observe(
        iii_sdk::Source::function("browser::on-picked").capture([iii_sdk::Capture::Output]),
        "iii::browser-test::picked",
    );
    timeout(Duration::from_secs(10), picks.ready())
        .await
        .expect("pick observer active in time")
        .expect("pick observer accepted");
    let far = other_site(&serve_html("<!doctype html><p>another site</p>"));
    let page = serve_html(ROWS_PAGE.replace("FAR", &far).leak());
    let id = open(&client, &page).await;
    call(&client, "browser::pick::start", json!({ "session_id": id })).await;

    let at = async |x: f64, y: f64, picked: &mut tokio::sync::mpsc::UnboundedReceiver<Value>| {
        let point = json!({ "session_id": id, "x": x, "y": y });
        let hint = call(&client, "browser::pick::hint", point.clone()).await;
        if let Err(e) = try_call(&client, "browser::pick::resolve", point).await {
            return format!("{e}; the hint: {hint}");
        }
        let element = timeout(Duration::from_secs(10), picked.recv())
            .await
            .expect("a pick in time")
            .expect("a pick");
        let (tag, name) = (&element["tag"], &element["attributes"]["id"]);
        assert_eq!((&hint["tag"], &hint["id"]), (tag, name), "drawn, picked");
        let bounds = &element["bounds"];
        assert_eq!(&hint["bounds"], bounds, "drawn, picked: {name}");
        let edge = |key: &str| bounds[key].as_f64().expect("px");
        let (left, top) = (edge("x"), edge("y"));
        assert!(
            (left..left + edge("width")).contains(&x) && (top..top + edge("height")).contains(&y),
            "{name} is not at {x},{y}: {bounds}"
        );
        format!("{} {}", tag.as_str().unwrap(), name.as_str().unwrap())
    };
    let scroll = async |to: &str| {
        evaluate(&client, &id, &format!("{to}; true")).await;
        sleep(Duration::from_millis(200)).await;
    };

    // Where the page is scrolled to, and what is 250 px down then.
    for (to, there) in [
        ("scrollTo(0, 0)", "div row2"),
        ("scrollTo(0, 200)", "div row4"),
        ("scrollTo(200, 820)", "div row10"),
        (
            "scrollTo(0, 1000); own.contentWindow.scrollTo(0, 1970)",
            "div in20",
        ),
        ("scrollTo(0, 1200)", "iframe far"),
        ("scrollTo(0, 1400)", "input field"),
    ] {
        scroll(to).await;
        assert_eq!(at(50.0, 250.0, &mut picked).await, there, "{to}");
    }
    let zoom = json!({ "session_id": id, "action": "set", "level": 150 });
    call(&client, "browser::zoom", zoom).await;
    scroll("scrollTo(0, 900)").await;
    assert_eq!(at(50.0, 250.0, &mut picked).await, "div row7");
    let zoom = json!({ "session_id": id, "action": "reset" });
    call(&client, "browser::zoom", zoom).await;
    // A phone shows a page not made for one whole, from afar.
    let phone = json!({ "session_id": id, "width": 412, "height": 760, "mobile": true,
        "device_scale_factor": 2.5 });
    call(&client, "browser::resize", phone).await;
    scroll("scrollTo(0, 820)").await;
    assert_eq!(at(50.0, 250.0, &mut picked).await, "div row10");
    client.shutdown_async().await;
}

/// Sixty 300 px sections, each its own color; the title follows the scroll.
const LONG_PAGE: &str = "<!doctype html><html><head><meta name=viewport content='width=device-width'>\
    <title>long</title><style>body{margin:0}div{height:300px}</style></head><body><script>\
    for(let i=0;i<60;i++){const d=document.createElement('div');d.style.background=\
    `hsl(${47*i},70%,38%)`;document.body.appendChild(d)}let t;addEventListener('scroll',()=>\
    {clearTimeout(t);t=setTimeout(()=>{document.title='long y='+scrollY},250)})</script></body></html>";

/// Not a check: how long a scroll takes to show, from the `act` call to the
/// next frame pushed on `browser::on-frame-event`, on a phone view at
/// `frame_density` 2 (the iii app's drag on a folded Fold). Prints P50/P90
/// of 20 scrolls. Run it by name, in a release build, with `--ignored
/// --nocapture` (2026-10-23: P50 9 ms, P90 10 ms, before and after the P33
/// fix alike).
#[tokio::test]
#[ignore]
async fn measure_scroll_to_frame() {
    let Some(h) = boot("  frame_density: 2\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(u64, Instant)>();
    client.register_function(
        "iii::browser-test::measure-frames",
        iii_sdk::RegisterFunction::new_async(move |frame: Value| {
            let tx = tx.clone();
            async move {
                let _ = tx.send((
                    frame["output"]["frame_seq"].as_u64().unwrap_or(0),
                    Instant::now(),
                ));
                Ok::<_, iii_sdk::errors::Error>(json!({ "ok": true }))
            }
        }),
    );
    let url = serve_html(LONG_PAGE);
    let id = open(&client, &url).await;
    let frames = client.observe_with(
        iii_sdk::Source::function("browser::on-frame-event")
            .args(json!({ "session_id": id }))
            .capture([iii_sdk::Capture::Output]),
        "iii::browser-test::measure-frames",
        iii_sdk::ObserverOptions::default().max_in_flight(1),
    );
    timeout(Duration::from_secs(10), frames.ready())
        .await
        .expect("frame observer active in time")
        .expect("frame observer accepted");
    let (_, resized) = tokio::join!(
        call(
            &client,
            "browser::screencast::start",
            json!({ "session_id": id,
            "viewer_id": "android-measure", "lease_ms": 20000, "scale": 2.44 })
        ),
        call(
            &client,
            "browser::resize",
            json!({ "session_id": id, "width": 443, "height": 795,
            "device_scale_factor": 2.4375, "mobile": true, "fit": true })
        ),
    );
    if resized["mode_changed"] == true {
        call(
            &client,
            "browser::history",
            json!({ "session_id": id, "action": "reload" }),
        )
        .await;
    }
    sleep(Duration::from_millis(1_500)).await;
    let mut shown = Vec::new();
    let mut acted = Vec::new();
    for round in 0..20 {
        while rx.try_recv().is_ok() {}
        let before =
            call(&client, "browser::frame", json!({ "session_id": id })).await["frame_seq"]
                .as_u64()
                .unwrap_or(0);
        let t0 = Instant::now();
        call(
            &client,
            "browser::act",
            json!({ "session_id": id, "action": "scroll", "x": 220,
            "y": 400, "delta_y": if round % 10 < 5 { 300 } else { -300 }, "by": "person" }),
        )
        .await;
        acted.push(t0.elapsed().as_millis() as u64);
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match timeout(left, rx.recv()).await {
                Ok(Some((seq, at))) if seq > before => {
                    shown.push(at.duration_since(t0).as_millis() as u64);
                    break;
                }
                Ok(Some(_)) => continue,
                _ => panic!("round {round}: no frame after the scroll in 3 s"),
            }
        }
        sleep(Duration::from_millis(400)).await;
    }
    let pct = |v: &mut Vec<u64>, p: f64| {
        v.sort_unstable();
        v[((v.len() as f64 - 1.0) * p).round() as usize]
    };
    eprintln!(
        "scroll -> on-frame-event ms: P50 {} P90 {} min {} max {} | act returns P50 {} P90 {} | all {:?}",
        pct(&mut shown.clone(), 0.5),
        pct(&mut shown.clone(), 0.9),
        shown.iter().min().unwrap(),
        shown.iter().max().unwrap(),
        pct(&mut acted.clone(), 0.5),
        pct(&mut acted.clone(), 0.9),
        shown
    );
    client.shutdown_async().await;
}

/// Not a check: the cost of sharp frames, for the `frame_density` decision.
/// Streams a text page at 412x915 CSS pixels from a browser launched at
/// density 1 and one at density 2 (a viewer at scale 2), and prints the
/// frame size and the bytes per frame. Run it by name with `--ignored
/// --nocapture`.
#[tokio::test]
#[ignore]
async fn measure_frame_bytes_at_density_one_and_two() {
    for density in [1.0f64, 2.0] {
        let Some(h) = boot(&format!("  frame_density: {density}\n")).await else {
            eprintln!("skipping: `iii` or Chromium not available");
            return;
        };
        let client = connect(&h).await;
        let url = serve_html(TEXT_PAGE);
        let id = open(&client, &url).await;
        call(
            &client,
            "browser::resize",
            json!({ "session_id": id, "width": 412, "height": 915,
                    "device_scale_factor": 2.625, "mobile": true, "fit": true }),
        )
        .await;
        call(
            &client,
            "browser::screencast::start",
            json!({ "session_id": id, "viewer_id": "android-measure", "scale": 2.0 }),
        )
        .await;
        let want = ((412.0 * density) as u32, (915.0 * density) as u32);
        let mut seq = frame_seq(&frame_sized(&client, &id, 0, want).await);
        let mut sizes = Vec::new();
        let began = Instant::now();
        let first_seq = seq;
        while sizes.len() < 40 {
            let frame = frame_sized(&client, &id, seq, want).await;
            seq = frame_seq(&frame);
            let data = frame["frame"].as_str().expect("frame");
            sizes.push(
                base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .expect("base64")
                    .len(),
            );
        }
        let elapsed = began.elapsed().as_secs_f64();
        sizes.sort_unstable();
        let mean = sizes.iter().sum::<usize>() as f64 / sizes.len() as f64;
        eprintln!(
            "frame_density {density}: {}x{} JPEG, {} frames sampled, bytes/frame mean {:.0} \
             median {} min {} max {}, ~{:.1} frames/s pushed",
            want.0,
            want.1,
            sizes.len(),
            mean,
            sizes[sizes.len() / 2],
            sizes[0],
            sizes[sizes.len() - 1],
            (seq - first_seq) as f64 / elapsed
        );
        client.shutdown_async().await;
        drop(h);
    }
}

/// The live view as video, on by default: the worker loads its capture
/// extension into the Chromium it launches, and `browser::stream::*` hands a
/// viewer a video offer with the input data channel, holds it on renewals,
/// and lets it go on stop (twice is fine). An incognito tab, which Chromium
/// cannot capture, is refused so the viewer keeps its screencast.
#[tokio::test]
async fn webrtc_live_view_offers_video_and_input_and_stops_cleanly() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(ANIMATED_PAGE)).await;
    let viewer = json!({ "session_id": id, "viewer_id": "rtc-test", "scale": 2 });

    let offer = call(&client, "browser::stream::start", viewer.clone()).await;
    let sdp = offer["sdp"].as_str().expect("an offer sdp");
    assert!(sdp.starts_with("v=0"), "{sdp}");
    assert!(sdp.contains("m=video"), "no video section: {sdp}");
    assert!(
        sdp.contains("m=application"),
        "no data channel section: {sdp}"
    );
    assert!(
        sdp.contains("H264") || sdp.contains("VP8"),
        "no H264/VP8 codec offered: {sdp}"
    );
    assert!(
        offer["stream_id"].as_str().is_some_and(|s| !s.is_empty()),
        "{offer}"
    );
    assert_eq!(offer["input"], true, "{offer}");
    let (width, height) = (
        offer["width"].as_u64().unwrap(),
        offer["height"].as_u64().unwrap(),
    );
    assert!(width > 0 && height > 0, "{offer}");
    assert!(
        offer["frame_width"].as_u64().unwrap() >= width,
        "frames are at least CSS-sized: {offer}"
    );

    let renewed = call(&client, "browser::stream::renew", viewer.clone()).await;
    assert_eq!(renewed["alive"], true, "{renewed}");

    let stop = json!({ "session_id": id, "viewer_id": "rtc-test" });
    call(&client, "browser::stream::stop", stop.clone()).await;
    call(&client, "browser::stream::stop", stop).await;
    let renewed = call(&client, "browser::stream::renew", viewer).await;
    assert_eq!(
        renewed["alive"], false,
        "a stopped stream renewed: {renewed}"
    );

    let private = call(
        &client,
        "browser::sessions::start",
        json!({ "incognito": true }),
    )
    .await;
    let private_id = private["session_id"].as_str().expect("session_id");
    let refused = try_call(
        &client,
        "browser::stream::start",
        json!({ "session_id": private_id, "viewer_id": "rtc-test" }),
    )
    .await;
    assert!(
        refused.as_ref().is_err_and(|e| e.contains("incognito")),
        "an incognito tab was offered a stream: {refused:?}"
    );
    client.shutdown_async().await;
}

/// A viewer that pulls (`browser::frame` with `viewer_id` and `wait_ms`): each
/// of its calls is answered with a picture it was not given, the newest there
/// is, however long it takes to paint one, and all of them come back when it
/// stops.
#[tokio::test]
async fn a_viewer_that_pulls_gets_each_picture_once_and_never_an_old_one() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(ANIMATED_PAGE)).await;
    let viewer = json!({ "session_id": id, "viewer_id": "puller", "scale": 1 });
    let pull = |since: Option<u64>| {
        let mut args = json!({ "session_id": id, "viewer_id": "puller", "wait_ms": 10_000 });
        if let Some(since) = since {
            args["since_frame"] = json!(since);
        }
        try_call(&client, "browser::frame", args)
    };
    // Its first calls leave with its start, before it holds a lease.
    let (started, first, second) = tokio::join!(
        try_call(&client, "browser::screencast::start", viewer.clone()),
        pull(None),
        pull(None)
    );
    assert!(started.is_ok(), "{started:?}");
    let mut seen: Vec<u64> = Vec::new();
    // While two calls wait, one may come back at once without a picture, to
    // measure the way there and back: again after 30 s, or 1 s when it could
    // not be told.
    let (began, mut without) = (Instant::now(), 0);
    for answer in [first, second] {
        let answer = answer.expect("a first call");
        assert_eq!(answer["active"], true, "{}", answer["active"]);
        match answer["frame"].is_string() {
            true => seen.push(answer["frame_seq"].as_u64().expect("frame_seq")),
            false => without += 1,
        }
    }
    let mut behind = Vec::new();
    while seen.len() < 25 {
        // Two calls wait at a time, and each picture takes long to paint.
        let since = seen.iter().max().copied();
        let (a, b) = tokio::join!(pull(since), async {
            sleep(Duration::from_millis(60)).await;
            pull(since).await
        });
        let newest = call(&client, "browser::frame", json!({ "session_id": id })).await;
        let newest = newest["frame_seq"].as_u64().expect("frame_seq");
        let mut latest = 0;
        for answer in [a, b] {
            let answer = answer.expect("a call");
            if answer["frame"].is_null() {
                without += 1;
                continue;
            }
            let seq = answer["frame_seq"].as_u64().expect("frame_seq");
            assert!(!seen.contains(&seq), "{seq} was handed out twice: {seen:?}");
            assert!(
                since.is_none_or(|since| seq > since),
                "{seq} after {since:?}"
            );
            seen.push(seq);
            latest = latest.max(seq);
        }
        if latest > 0 {
            behind.push(newest.saturating_sub(latest));
        }
        sleep(Duration::from_millis(150)).await;
    }
    assert!(
        without <= 1 + began.elapsed().as_secs(),
        "{without} calls of a page that moves were empty"
    );
    behind.sort_unstable();
    assert!(
        behind[behind.len() / 2] < 2,
        "a slow viewer fell behind the page: {behind:?} pictures"
    );

    // Nothing moves and nobody else comes: a call waits, until its viewer
    // stops.
    call(
        &client,
        "browser::navigate",
        json!({ "session_id": id, "url": serve_html(STATIC_PAGE) }),
    )
    .await;
    let mut since = seen.iter().max().copied();
    loop {
        let mut args = json!({ "session_id": id, "viewer_id": "puller", "wait_ms": 3_000 });
        args["since_frame"] = json!(since);
        let answer = call(&client, "browser::frame", args).await;
        if answer["frame"].is_null() {
            assert_eq!(answer["active"], true);
            assert_eq!(answer["frame_seq"].as_u64(), since, "the caller's own");
            break;
        }
        since = answer["frame_seq"].as_u64();
    }
    let asked = Instant::now();
    let (left, _) = tokio::join!(pull(since), async {
        sleep(Duration::from_millis(500)).await;
        call(
            &client,
            "browser::screencast::stop",
            json!({ "session_id": id, "viewer_id": "puller" }),
        )
        .await
    });
    let left = left.expect("the call that waited");
    assert_eq!(left["active"], false);
    assert!(left["frame"].is_null());
    assert!(
        asked.elapsed() < Duration::from_secs(8),
        "the call waited its time out after its viewer had left"
    );
    client.shutdown_async().await;
}

/// The middle of a base64 JPEG, as red, green and blue.
fn middle(base64: &str) -> [u8; 3] {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(base64)
        .expect("base64 frame");
    let picture = image::load_from_memory(&bytes)
        .expect("a picture")
        .to_rgb8();
    picture
        .get_pixel(picture.width() / 2, picture.height() / 2)
        .0
}

/// Whoever comes to a page nobody watched sees it as it is: neither the first
/// picture a viewer pulls nor a plain read is the last one of before.
#[tokio::test]
async fn whoever_comes_back_never_gets_the_picture_of_before() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(STATIC_PAGE)).await;
    let near = |got: [u8; 3], want: [u8; 3]| {
        got.iter()
            .zip(want)
            .all(|(got, want)| got.abs_diff(want) < 24)
    };
    let viewer = json!({ "session_id": id, "viewer_id": "returning", "scale": 1 });
    let colours = [[200, 20, 20], [20, 160, 20], [20, 20, 200], [220, 220, 20]];
    for (turn, colour) in colours.into_iter().enumerate() {
        let [red, green, blue] = colour;
        evaluate(
            &client,
            &id,
            &format!(
                "document.body.innerHTML = '';\
                 document.documentElement.style.background = 'rgb({red},{green},{blue})'"
            ),
        )
        .await;
        // By then the picture of the turn before is an old one.
        sleep(Duration::from_millis(1200)).await;
        if turn % 2 == 0 {
            let read = json!({ "session_id": id });
            let seed = call(&client, "browser::frame", read.clone()).await;
            assert_eq!(seed["active"], false, "nobody watches");
            let shown = middle(seed["frame"].as_str().expect("a picture of now"));
            assert!(
                near(shown, colour),
                "turn {turn}: read {shown:?}, not {colour:?}"
            );
            // Not a capture for each of those who ask at once.
            let again = call(&client, "browser::frame", read).await;
            assert_eq!(again["frame_seq"], seed["frame_seq"]);
        }
        call(&client, "browser::screencast::start", viewer.clone()).await;
        let mut pull = viewer.clone();
        pull["wait_ms"] = json!(5_000);
        // The first may come back empty, to measure the way.
        let mut picture = Value::Null;
        for _ in 0..3 {
            picture = call(&client, "browser::frame", pull.clone()).await;
            if picture["frame"].is_string() {
                break;
            }
        }
        let shown = middle(picture["frame"].as_str().expect("a first picture"));
        assert!(
            near(shown, colour),
            "turn {turn}: pulled {shown:?}, not {colour:?}"
        );
        call(
            &client,
            "browser::screencast::stop",
            json!({ "session_id": id, "viewer_id": "returning" }),
        )
        .await;
    }
    client.shutdown_async().await;
}

/// The other end of a live view's video, as a page: takes the offer (with one
/// codec only, when given), keeps the `input` channel as `ch`, counts the
/// frames it shows and notes the size of the first and the width of the last.
const VIEWER: &str = r#"(async (sdp, codec) => {
    const pc = (window.pc = new RTCPeerConnection({ bundlePolicy: 'max-bundle' }))
    window.said = []
    window.frames = 0
    pc.ontrack = (event) => {
        const video = document.createElement('video')
        video.muted = video.autoplay = true
        video.srcObject = new MediaStream([event.track])
        document.body.append(video)
        const count = (_, shown) => {
            window.first ??= [shown.width, shown.height]
            window.wide = shown.width
            window.high = shown.height
            window.frames++
            video.requestVideoFrameCallback(count)
        }
        video.requestVideoFrameCallback(count)
    }
    pc.ondatachannel = (event) => {
        window[event.channel.label] = event.channel
        if (event.channel.label !== 'input') return
        window.ch = event.channel
        event.channel.onmessage = (message) => window.said.push(JSON.parse(message.data))
    }
    await pc.setRemoteDescription({ type: 'offer', sdp })
    if (codec) {
        const { codecs } = RTCRtpReceiver.getCapabilities('video')
        pc.getTransceivers()[0].setCodecPreferences(codecs.filter((c) => c.mimeType === codec))
    }
    await pc.setLocalDescription(await pc.createAnswer())
    await new Promise((resolve) => {
        const done = () => pc.iceGatheringState === 'complete' && resolve()
        pc.onicegatheringstatechange = done
        done()
        setTimeout(resolve, 3000)
    })
    return pc.localDescription.sdp
})"#;

/// A picture asked for before a page that turns got there is cut out of the page as
/// it was, at the size of the new one. Where the page's own picture is then lost and
/// the page rests, nothing else would come: it is asked for until it did.
#[tokio::test]
async fn a_page_at_rest_that_turned_is_not_shown_as_it_was() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let watcher = open(&client, &serve_html(STATIC_PAGE)).await;
    let id = open(&client, &serve_html(STATIC_PAGE)).await;
    let resize = |width: u32, height: u32| json!({ "session_id": id, "width": width, "height": height, "fit": true });
    call(&client, "browser::resize", resize(996, 500)).await;
    let viewer = json!({
        "session_id": id, "viewer_id": "v", "scale": 1,
        "screen_width": 1600, "screen_height": 1000,
    });
    let offer = call(&client, "browser::stream::start", viewer).await;
    let sdp = evaluate(&client, &watcher, &format!("{VIEWER}({})", offer["sdp"])).await;
    let answer = json!({ "session_id": id, "viewer_id": "v", "sdp": sdp });
    call(&client, "browser::stream::answer", answer).await;
    wait_for(&client, &watcher, "window.wide === 996").await;

    // The capture gets there first, and what the page paints as it turns is lost: its
    // pictures of the first 200 ms (`more` is the time of one sent again).
    let ahead = "(async () => { const [{ tabId }] = captures.values(), named = trulyNamed;\
        let turned = null;\
        globalThis.trulyNamed = async (frame, ...more) => {\
            if (more.length || frame.codedWidth > frame.codedHeight) return named(frame, ...more);\
            turned ??= performance.now();\
            return performance.now() - turned < 200 ? null : named(frame) };\
        await onTab(tabId, () => resizeCapture(tabId, { width: 376, height: 756 })) })()";
    in_host(&h, ahead).await;
    wait_for(
        &client,
        &watcher,
        "window.wide === 376 && window.high === 756",
    )
    .await;
    call(&client, "browser::resize", resize(376, 756)).await;
    // 400 down is in the second stripe, a blue one, and in the first of the page as it
    // was, a red one: 400 of 756 are 264 of 500.
    let blue = "(async () => {
        const track = pc.getReceivers()[0].track.clone()
        const reader = new MediaStreamTrackProcessor({ track }).readable.getReader()
        const { value: frame } = await reader.read()
        const canvas = new OffscreenCanvas(376, 756).getContext('2d')
        canvas.drawImage(frame, 0, 0)
        frame.close()
        track.stop()
        const [red, , blue] = canvas.getImageData(8, 400, 1, 1).data
        return blue > 150 && red < 90 })()";
    wait_for(&client, &watcher, blue).await;
    client.shutdown_async().await;
}

/// `expression` of a tab until it is true.
async fn wait_for(client: &IIIClient, session_id: &str, expression: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while evaluate(client, session_id, expression).await != true {
        assert!(Instant::now() < deadline, "never true: {expression}");
        sleep(Duration::from_millis(50)).await;
    }
}

/// Fingers sent on the video's data channel (`t`) are touches for the page:
/// the page at rest shows at once, a swipe scrolls it on after the finger
/// left, a tap clicks where the picture was touched whatever the page's zoom,
/// one of two fingers lifts alone (the other touches again when it moves),
/// and a viewer that goes takes its fingers off the page.
#[tokio::test]
async fn a_viewers_fingers_touch_the_page_over_the_video() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(INPUT_PAGE)).await;
    call(
        &client,
        "browser::resize",
        json!({ "session_id": id, "width": 412, "height": 760, "mobile": true, "fit": true }),
    )
    .await;
    let watcher = open(&client, &serve_html(STATIC_PAGE)).await;
    let viewer = json!({ "session_id": id, "viewer_id": "fingers", "scale": 2 });
    let offer = call(&client, "browser::stream::start", viewer).await;
    let answer = evaluate(&client, &watcher, &format!("{VIEWER}({})", offer["sdp"])).await;
    call(
        &client,
        "browser::stream::answer",
        json!({ "session_id": id, "viewer_id": "fingers", "sdp": answer }),
    )
    .await;
    wait_for(&client, &watcher, "window.frames > 0").await;
    wait_for(
        &client,
        &watcher,
        "window.said.some((m) => m.t === 'size' && m.touch === true && m.w === 412)",
    )
    .await;

    let send = async |messages: &str| {
        let script = format!(
            "(async () => {{ const send = (k, p, ts) => ch.send(JSON.stringify({{ t: 't', k, p, ts }}));\
             const wait = (ms) => new Promise((done) => setTimeout(done, ms)); {messages}; return true }})()"
        );
        assert_eq!(evaluate(&client, &watcher, &script).await, true);
    };
    let seen = "window.__events.join(' ')";
    send("send('s', [[7, 100, 100]], 0); await wait(40); send('e', [], 40)").await;
    wait_for(&client, &id, &format!("{seen}.includes('click')")).await;
    let events = evaluate(&client, &id, seen).await;
    let events = events.as_str().expect("events");
    assert!(events.contains("pointerdown:touch"), "{events}");
    assert!(
        events.find("touchstart") < events.find("touchend"),
        "{events}"
    );

    // 300 px in a fifth of a second; the packets come late and together, the
    // times on them are the device's.
    send(
        "send('s', [[7, 200, 650]], 1000); await wait(120);\
         for (let i = 1; i <= 12; i++) send('m', [[7, 200, 650 - i * 25]], 1000 + i * 16);\
         send('e', [], 1000 + 13 * 16)",
    )
    .await;
    wait_for(&client, &id, "window.scrollY > 500").await;

    // A page made for a computer is 980 px wide and shown whole, at 412/980.
    let wide = "<!doctype html><body style='margin:0;height:3000px'><script>\
        addEventListener('click', (e) => { window.__at = [e.clientX, e.clientY] })</script>";
    call(
        &client,
        "browser::navigate",
        json!({ "session_id": id, "url": serve_html(wide) }),
    )
    .await;
    wait_for(
        &client,
        &id,
        "innerWidth === 980 && document.readyState === 'complete'",
    )
    .await;
    sleep(Duration::from_millis(300)).await;
    send("send('s', [[7, 206, 380]], 0); await wait(40); send('e', [], 40)").await;
    wait_for(&client, &id, "!!window.__at").await;
    let at = evaluate(&client, &id, "window.__at").await;
    let near = |value: &Value, to: f64| (value.as_f64().expect("a number") - to).abs() < 3.0;
    assert!(near(&at[0], 490.0) && near(&at[1], 904.0), "{at}");

    evaluate(
        &client,
        &id,
        "window.__fingers = []; for (const type of ['touchstart', 'touchend', 'touchcancel'])\
         document.addEventListener(type, (e) => window.__fingers.push(type.slice(5) + e.touches.length)); true",
    )
    .await;
    send(
        "send('s', [[1, 100, 400]], 0); send('s', [[1, 100, 400], [2, 300, 400]], 10); await wait(30);\
         send('e', [[2, 300, 400]], 40); send('m', [[2, 300, 401]], 50); await wait(100);\
         send('m', [[2, 300, 420]], 150)",
    )
    .await;
    wait_for(
        &client,
        &id,
        "window.__fingers.join() === 'start1,start2,end1,end0,start1'",
    )
    .await;
    call(
        &client,
        "browser::stream::stop",
        json!({ "session_id": id, "viewer_id": "fingers" }),
    )
    .await;
    wait_for(
        &client,
        &id,
        "window.__fingers.join() === 'start1,start2,end1,end0,start1,cancel0'",
    )
    .await;
    client.shutdown_async().await;
}

/// Tells the top page what it hears: the event, whom it was for, where in this
/// frame, and an exclamation mark when a script made it up.
const TELLS: &str = "<script>for (const type of ['touchstart', 'pointerdown', 'mousedown', 'click'])\
    addEventListener(type, (e) => { const at = e.changedTouches?.[0] ?? e; top.postMessage(\
    [type, e.target.id, Math.round(at.clientX), Math.round(at.clientY)].join(' ') + (e.isTrusted ? '' : '!'), '*') }, true);\
    addEventListener('scroll', () => top.postMessage('at ' + Math.round(scrollY), '*'))</script>";

/// What a page writes down for the tests of fingers over frames: what its
/// frames tell, its own touches and clicks, and every place it scrolls to.
const HEARS: &str = "<script>window.heard = []; window.ys = []; window.inner = 0;\
    addEventListener('message', ({ data }) => { if (data.startsWith('at ')) inner = +data.slice(3); else heard.push(data) });\
    for (const type of ['touchstart', 'touchend', 'touchcancel', 'click'])\
    addEventListener(type, (e) => heard.push('page ' + type), true);\
    addEventListener('scroll', () => ys.push(Math.round(scrollY)))</script>";

/// The same address, which makes it another site than `127.0.0.1`.
fn other_site(url: &str) -> String {
    url.replace("127.0.0.1", "localhost")
}

/// Sends fingers from a watcher's page: `send(kind, points, ts)`.
async fn move_fingers(client: &IIIClient, watcher: &str, messages: &str) {
    let script = format!(
        "(async () => {{ const send = (k, p, ts) => ch.send(JSON.stringify({{ t: 't', k, p, ts }}));\
         const wait = (ms) => new Promise((done) => setTimeout(done, ms)); {messages}; return true }})()"
    );
    assert_eq!(evaluate(client, watcher, &script).await, true);
}

/// A phone's tab on `url` and a page that watches it by video.
async fn phone_by_video(client: &IIIClient, url: &str) -> (String, String) {
    let id = open(client, url).await;
    let size =
        json!({ "session_id": id, "width": 412, "height": 760, "mobile": true, "fit": true });
    call(client, "browser::resize", size).await;
    let watcher = open(client, &serve_html(STATIC_PAGE)).await;
    let viewer = json!({ "session_id": id, "viewer_id": "phone", "scale": 1 });
    watch(client, &watcher, &viewer).await;
    wait_for(client, &watcher, "window.ch?.readyState === 'open'").await;
    (id, watcher)
}

/// A page with a frame of another site (300x300 at 30,200) that has one of a
/// third (100x100 in its middle). Each has a square in its far corner, and
/// tells the page that asks (`sizes()`) how large it takes itself to be.
fn page_of_three_sites() -> String {
    let corner = |size: u32, colour: &str| {
        format!(
            "<!doctype html><body style='margin:0;background:#fff'><b id=corner style='position:absolute;\
             right:0;bottom:0;width:{size}px;height:{size}px;background:{colour}'></b>"
        )
    };
    let says = |name: &str| {
        format!(
            "<script>addEventListener('message', () => \
             top.postMessage(['{name}', innerWidth, innerHeight].join(' '), '*'))</script>"
        )
    };
    let inner = serve_html(format!("{}{}", corner(30, "#0f0"), says("inner")).leak());
    let inner = inner.replace("127.0.0.1", "third.localhost");
    let frame = format!(
        "{}<iframe src='{inner}' width=100 height=100 style='position:absolute;left:100px;top:100px;border:0'>\
         </iframe>{}{TELLS}",
        corner(60, "#f00"),
        says("frame")
    );
    let frame = other_site(&serve_html(frame.leak()));
    let page = format!(
        "<!doctype html><meta name=viewport content='width=device-width'><body style='margin:0;background:#fff'>\
         <iframe id=frame src='{frame}' width=300 height=300 style='display:block;border:0;margin:200px 0 0 30px'>\
         </iframe><div style='height:1500px'></div>{HEARS}<script>window.sizes = async () => {{\
         const told = {{}}; const hear = ({{ data }}) => {{ const [name, ...size] = data.split(' ');\
         told[name] = size.join('x') }}; addEventListener('message', hear);\
         while (!told.frame || !told.inner) {{ frames[0].postMessage('size', '*');\
         frames[0][0]?.postMessage('size', '*'); await new Promise((r) => setTimeout(r, 30)) }}\
         removeEventListener('message', hear); return told.frame + ' ' + told.inner }}</script>"
    );
    serve_html(page.leak())
}

/// Both frames take themselves for what they are, once laid out.
async fn assert_frames_sized(client: &IIIClient, id: &str, what: &str) {
    let mut sizes = Value::Null;
    for _ in 0..30 {
        sizes = evaluate(client, id, "sizes()").await;
        if sizes == "300x300 100x100" {
            return;
        }
        sleep(Duration::from_millis(100)).await;
    }
    panic!("{what}: the frames say {sizes}");
}

/// What is wrong with a picture of that page, `scale` pixels to a CSS pixel,
/// that should have both frames whole.
fn frames_cut(picture: &str, scale: f64) -> Option<String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(picture)
        .expect("base64 picture");
    let picture = image::load_from_memory(&bytes)
        .expect("a picture")
        .to_rgb8();
    // The middle of each corner, and beside the frame.
    for (x, y, colour) in [
        (300.0, 470.0, [255, 0, 0]),
        (215.0, 385.0, [0, 255, 0]),
        (315.0, 515.0, [255, 255, 255]),
    ] {
        let at = |css: f64| (css * scale) as u32;
        let shown = picture.get_pixel(at(x), at(y)).0;
        if (0..3).any(|i| shown[i].abs_diff(colour[i]) > 40) {
            return Some(format!("{shown:?} at {x},{y}"));
        }
    }
    None
}

/// A frame of another site is as large as the page made it, whatever the
/// browser paints at and the tab was given, on a phone too, and so is a frame
/// in it. Chrome 159 lays one out in the browser's pixels when its page has
/// another ratio: 300 px were 600, and the pictures had its top left quarter.
/// Pictures keep their sizes, and clicks and highlights their places.
#[tokio::test]
async fn frames_of_other_sites_are_whole_at_every_density() {
    for density in [1.0, 2.0, 3.0] {
        let Some(h) = boot(&format!("  frame_density: {density}\n")).await else {
            eprintln!("skipping: `iii` or Chromium not available");
            return;
        };
        let client = connect(&h).await;
        let id = open(&client, &page_of_three_sites()).await;
        // The page repaints so frames keep coming.
        evaluate(
            &client,
            &id,
            "const dot = document.body.appendChild(document.createElement('i'));\
             dot.style.cssText = 'position:fixed;left:0;top:0;width:9px;height:9px';\
             setInterval(() => { dot.style.background =\
             '#' + Math.floor(Math.random() * 0xffffff).toString(16).padStart(6, '0') }, 50); true",
        )
        .await;
        let phone = json!({ "session_id": id, "width": 412, "height": 760, "mobile": true });
        let sharp = json!({ "session_id": id, "width": 412, "height": 760, "mobile": true,
            "device_scale_factor": 2.625, "fit": true });
        let pane = json!({ "session_id": id, "width": 1000, "height": 700,
            "device_scale_factor": 1, "fit": true });
        let mut seq = 0;
        for (resize, given) in [
            (None, 1.0),
            (Some(phone), 1.0),
            (Some(sharp), 2.625),
            (Some(pane), 1.0),
        ] {
            let what = format!("density {density}, {resize:?}");
            let watched = json!({ "session_id": id, "viewer_id": "phone", "scale": density });
            call(&client, "browser::screencast::start", watched).await;
            let (mut width, mut height) = (1280, 800);
            if let Some(resize) = resize {
                let out = call(&client, "browser::resize", resize).await;
                width = out["width"].as_u64().expect("width") as u32;
                height = out["height"].as_u64().expect("height") as u32;
            }
            assert_frames_sized(&client, &id, &what).await;
            let read = evaluate(&client, &id, "[innerWidth, devicePixelRatio]").await;
            assert_eq!(read[0], width, "{what}");
            let ratio = read[1].as_f64().expect("a ratio");
            assert!(
                (ratio - page_ratio::page_ratio(given, density)).abs() < 0.001,
                "{what}: {ratio}"
            );

            let want = |css: u32| (f64::from(css) * density).ceil() as u32;
            let deadline = Instant::now() + Duration::from_secs(8);
            seq = loop {
                let live = frame_sized(&client, &id, seq, (want(width), want(height))).await;
                // The first one can be from before the frames painted.
                match frames_cut(live["frame"].as_str().expect("jpeg"), density) {
                    None => break frame_seq(&live),
                    Some(cut) => assert!(Instant::now() < deadline, "live, {what}: {cut}"),
                }
                sleep(Duration::from_millis(50)).await;
            };

            evaluate(&client, &id, "window.heard = []; true").await;
            let click = json!({ "session_id": id, "action": "click", "x": 300, "y": 470 });
            call(&client, "browser::act", click).await;
            wait_for(&client, &id, "heard.includes('click corner 270 270')").await;
            let hint = json!({ "session_id": id, "x": 300, "y": 470 });
            let hint = call(&client, "browser::pick::hint", hint).await;
            assert_eq!(hint["id"], "frame", "{what}: {hint}");
            let bounds = json!({ "x": 30.0, "y": 200.0, "width": 300.0, "height": 300.0 });
            assert_eq!(hint["bounds"], bounds, "{what}");

            let shot = json!({ "session_id": id, "format": "png" });
            let shot = call(&client, "browser::screenshot", shot).await;
            let shot = shot["content"][0]["data"].as_str().expect("png");
            let side = |css: u32| (f64::from(css) * given).round() as u32;
            assert_eq!(image_size(shot), (side(width), side(height)), "{what}");
            assert_eq!(frames_cut(shot, given), None, "screenshot, {what}");

            let whole = json!({ "session_id": id, "format": "png", "full_page": true });
            let whole = call(&client, "browser::screenshot", whole).await;
            let whole = whole["content"][0]["data"].as_str().expect("png");
            assert_eq!(image_size(whole), (width, 2000), "{what}");
            assert_eq!(frames_cut(whole, 1.0), None, "whole page, {what}");
        }
        // The next document is laid out as the last one was.
        let reload = json!({ "session_id": id, "action": "reload" });
        call(&client, "browser::history", reload).await;
        assert_frames_sized(&client, &id, &format!("density {density}, loaded again")).await;
        client.shutdown_async().await;
    }
}

/// A picture and a click over the frame of `page_of_three_sites`: one right
/// after the other as a rule, and now and then a few ms into each other.
async fn picture_and_click(
    turn: u64,
    picture: impl Future<Output = Value>,
    click: impl Future<Output = Value>,
) {
    let later = Duration::from_millis(turn);
    match turn % 6 {
        3 | 5 => {
            tokio::join!(picture, async {
                sleep(later).await;
                click.await
            });
        }
        4 => {
            tokio::join!(click, async {
                sleep(later).await;
                picture.await
            });
        }
        _ => {
            picture.await;
            click.await;
        }
    }
}

/// The click was where it was put, in the corner of that frame.
async fn assert_clicked(client: &IIIClient, id: &str, what: &str) {
    let clicked = "heard.find((h) => h.includes('click'))";
    wait_for(client, id, &format!("!!{clicked}")).await;
    let clicked = evaluate(client, id, clicked).await;
    assert_eq!(clicked, "click corner 270 270", "{what}");
}

/// A picture can have the page at another scale or size, for a moment more than
/// the call. A click meanwhile, on a frame of another site, went to the page
/// behind or nowhere (two in three on Chromium 151). Where a screenshot is scaled
/// back, the live view also showed the smaller page, for as long as a still one
/// doesn't repaint.
#[tokio::test]
async fn a_picture_leaves_clicks_and_the_live_view_alone() {
    let Some(h) = boot_with("  frame_density: 2\n", PATIENT).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &page_of_three_sites()).await;
    assert_frames_sized(&client, &id, "before any").await;
    // From the browser's ratio (`chromium::oopif`): only there is a frame of the
    // smaller page told from the tab's.
    let scaled_back = page_ratio::page_ratio(1.0, 2.0) != 1.0;
    let session = json!({ "session_id": id });
    let whole = json!({ "session_id": id, "full_page": true });
    for (function, picture, watched) in [
        // Of a page that nobody watches, for a first look at it.
        ("browser::frame", &session, false),
        ("browser::screenshot", &session, false),
        ("browser::screenshot", &whole, false),
        ("browser::screenshot", &session, true),
        ("browser::screenshot", &whole, true),
    ] {
        if watched {
            let viewer = json!({ "session_id": id, "viewer_id": "phone", "scale": 2 });
            call(&client, "browser::screencast::start", viewer).await;
            // Not after watched screenshots: the newest frame can be a smaller
            // one then, for as long as a still page doesn't repaint.
            if picture == &session {
                frame_sized(&client, &id, 0, (2560, 1600)).await;
            }
        }
        let look = function == "browser::frame";
        for turn in 0..if look { 12 } else { 24 } {
            let what = format!("turn {turn}, {function} {picture}, watched: {watched}");
            if look {
                // The last one is as good as new for a second.
                sleep(Duration::from_millis(1_050)).await;
            }
            evaluate(&client, &id, "window.heard = []; true").await;
            let click = json!({ "session_id": id, "action": "click", "x": 300, "y": 470 });
            let click = call(&client, "browser::act", click);
            let picture = call(&client, function, picture.clone());
            picture_and_click(turn, picture, click).await;
            assert_clicked(&client, &id, &what).await;
            if scaled_back {
                let shown = call(&client, "browser::frame", session.clone()).await;
                let shown = (shown["width"].clone(), shown["height"].clone());
                assert_eq!(shown, (json!(1280), json!(800)), "{what}");
            }
        }
    }
    // Shown at twice its size, the page is painted so already, and a picture
    // at a density of 1 changes that all the same.
    let zoom = "document.querySelector('meta').content = 'width=device-width,minimum-scale=2'";
    evaluate(&client, &id, zoom).await;
    let size = json!({ "session_id": id, "width": 1280, "height": 1000, "mobile": true });
    call(&client, "browser::resize", size).await;
    wait_for(&client, &id, "visualViewport.scale === 2").await;
    let viewer = json!({ "session_id": id, "viewer_id": "phone" });
    call(&client, "browser::screencast::stop", viewer).await;
    for turn in 0..24 {
        sleep(Duration::from_millis(1_050)).await;
        evaluate(&client, &id, "window.heard = []; true").await;
        call(&client, "browser::frame", session.clone()).await;
        let click = json!({ "session_id": id, "action": "click", "x": 300, "y": 470 });
        call(&client, "browser::act", click).await;
        assert_clicked(&client, &id, &format!("turn {turn}, zoomed")).await;
    }
    client.shutdown_async().await;
}

/// A click that scrolls the page, and a picture asked for meanwhile: it waits
/// for the click, and shows where the page is then.
#[tokio::test]
async fn a_picture_that_waits_for_a_click_shows_what_the_click_did() {
    let Some(h) = boot_with("  frame_density: 2\n", PATIENT).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    // Busy with the mouse first, for the picture to be asked for by then.
    let page = "<!doctype html><body style='margin:0;height:4000px;\
        background:linear-gradient(#c81414 0 1500px, #1414c8 1500px)'><script>\
        addEventListener('mousemove', () => {\
            const from = performance.now(); while (performance.now() - from < 300); });\
        addEventListener('mousedown', () => scrollTo(0, 2000));\
        </script>";
    let id = open(&client, &serve_html(page)).await;
    for turn in 0..3 {
        evaluate(&client, &id, "scrollTo(0, 0); true").await;
        // The last one is as good as new for a second.
        sleep(Duration::from_millis(1_100)).await;
        let click = json!({ "session_id": id, "action": "click", "x": 300, "y": 300 });
        let picture = async {
            sleep(Duration::from_millis(100)).await;
            call(&client, "browser::frame", json!({ "session_id": id })).await
        };
        let (_, picture) = tokio::join!(call(&client, "browser::act", click), picture);
        assert_eq!(evaluate(&client, &id, "scrollY").await, 2000);
        let [red, _, blue] = middle(picture["frame"].as_str().expect("a picture"));
        assert!(
            blue > 150 && red < 60,
            "turn {turn}: red {red}, blue {blue}"
        );
    }
    client.shutdown_async().await;
}

/// What `a_picture_leaves_clicks_and_the_live_view_alone` has, for a person's
/// mouse and finger over the video, which don't pass through the worker: nearly
/// every click right after an agent's screenshot went to the page behind.
#[tokio::test]
async fn a_picture_leaves_a_press_over_the_video_alone() {
    let Some(h) = boot("  frame_density: 2\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &page_of_three_sites()).await;
    let watcher = open(&client, &serve_html(STATIC_PAGE)).await;
    let viewer = json!({ "session_id": id, "viewer_id": "desk", "scale": 1 });
    watch(&client, &watcher, &viewer).await;
    wait_for(&client, &watcher, "window.ch?.readyState === 'open'").await;
    assert_frames_sized(&client, &id, "before any").await;
    let mouse = "[{ t: 'd', x: 300, y: 470, b: 1, button: 0, c: 1 },\
        { t: 'u', x: 300, y: 470, b: 0, button: 0, c: 1 }]";
    let finger =
        "[{ t: 't', k: 's', p: [[7, 300, 470]], ts: 0 }, { t: 't', k: 'e', p: [], ts: 30 }]";
    for (press, full_page) in [
        (mouse, false),
        (mouse, true),
        (finger, false),
        (finger, true),
    ] {
        for turn in 0..18 {
            let what = format!("turn {turn}, {press}, full page: {full_page}");
            evaluate(&client, &id, "window.heard = []; true").await;
            let picture = json!({ "session_id": id, "full_page": full_page });
            let picture = call(&client, "browser::screenshot", picture);
            let press = format!(
                "(async () => {{ const [down, up] = {press}; ch.send(JSON.stringify(down));\
                 await new Promise((r) => setTimeout(r, 30)); ch.send(JSON.stringify(up)) }})()"
            );
            let press = evaluate(&client, &watcher, &press);
            picture_and_click(turn, picture, press).await;
            assert_clicked(&client, &id, &what).await;
        }
    }
    client.shutdown_async().await;
}

/// What waits for a picture over the video goes on when that is over, also when
/// the worker says so late, early or never, and not for who may no longer press.
#[tokio::test]
async fn a_picture_over_the_video_holds_nothing_up_once_it_is_over() {
    let Some(h) = boot("  frame_density: 2\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &page_of_three_sites()).await;
    let watcher = open(&client, &serve_html(STATIC_PAGE)).await;
    let viewer = json!({ "session_id": id, "viewer_id": "desk", "scale": 1 });
    watch(&client, &watcher, &viewer).await;
    assert_frames_sized(&client, &id, "before any").await;
    let host = async |script: &str| {
        let script = format!(
            "(async () => {{
                const [stream] = streams.values()
                const pose = (picture) => iiiLive.pose({{ target_id: stream.targetId, picture }})
                const posed = (picture) => iiiLive.posed({{ picture }})
                const be = (fact, what) => {{ if (!fact) throw new Error(what) }}
                {script}
            }})()"
        );
        in_host(&h, &script).await;
    };
    // The worker no longer waited for an answer, and took the second one while
    // the first still counted.
    host(
        "await pose('first')
        const second = pose('second')
        await posed('second')
        await posed('first')
        await second
        be(!posing.size, 'a picture that is over is waited for')",
    )
    .await;
    // Somebody presses for longer than it waits.
    host(
        "stream.held.buttons.add(0)
        await pose('held')
        stream.held.buttons.delete(0)
        be(!posing.size, 'the next press waits as long again')",
    )
    .await;
    // Who may press when the picture begins, and no longer when it is over.
    host(
        "await pose('taken')
        const down = { t: 'd', x: 300, y: 470, b: 1, button: 0, c: 1 }
        stream.control.onmessage({ data: JSON.stringify(down) })
        stream.inputAllowed = false
        await posed('taken')
        be(!stream.held.buttons.size, 'the press went to the page')
        stream.forget()
        stream.inputAllowed = true",
    )
    .await;
    // The page is still busy with a press whose button is up again.
    let busy = "addEventListener('mousedown', () => {\
        const from = performance.now(); while (performance.now() - from < 200); }); true";
    evaluate(&client, &id, busy).await;
    host(
        "const { debugger: page } = chrome
        const { sendCommand } = page
        let answered = 0
        page.sendCommand = async (...command) => {
            const answer = await sendCommand.apply(page, command)
            if (command[2]?.button === 'left') answered++
            return answer
        }
        for (const t of ['d', 'u']) {
            const button = { t, x: 700, y: 60, b: t === 'd' ? 1 : 0, button: 0, c: 1 }
            stream.control.onmessage({ data: JSON.stringify(button) })
        }
        await pose('pressed')
        page.sendCommand = sendCommand
        be(answered === 2, `the page has answered to ${answered} of 2`)
        await posed('pressed')",
    )
    .await;
    // A page that nobody sees paints nothing.
    let hidden = "Object.defineProperty(document, 'hidden', { value: true });\
        window.requestAnimationFrame = () => 0";
    evaluate(&client, &id, hidden).await;
    host(
        "await pose('hidden')
        const late = new Promise((resolve) => setTimeout(resolve, 5000, 'late'))
        be((await Promise.race([posed('hidden'), late])) !== 'late', 'it waits for a paint')",
    )
    .await;
    client.shutdown_async().await;
}

/// A tap in a frame of another site, wherever that frame is, is a click the
/// page trusts, at the place that was touched, over the video as by
/// `browser::act`. It used to click elsewhere in the frame, or nothing. In a
/// frame of the page's own site it stays a touch.
#[tokio::test]
async fn a_tap_in_a_frame_of_another_site_lands_where_it_was_put() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let field = "<!doctype html><body style='margin:0'>\
        <input id=field style='margin:20px;width:100px;height:20px;box-sizing:border-box'>";
    let field = serve_html(format!("{field}{TELLS}").leak());
    let near = serve_html(
        format!(
            "<!doctype html><body style='margin:0'><iframe src='{}'\
             style='border:0;margin:10px' width=240 height=60></iframe>",
            other_site(&field)
        )
        .leak(),
    );
    for viewport in ["<meta name=viewport content='width=device-width'>", ""] {
        let far = other_site(&field);
        let page = format!(
            "<!doctype html>{viewport}<style>iframe{{display:block;border:0;margin:40px 0 0 30px}}</style>\
             <body style='margin:0'><div style='height:200px'></div>\
             <iframe id=plain src='{far}' width=260 height=80></iframe>\
             <iframe id=half src='{far}' width=260 height=80 style='transform:scale(.5);transform-origin:0 0'></iframe>\
             <iframe id=nested src='{near}' width=260 height=80></iframe>\
             <iframe id=same src='{field}' width=260 height=80></iframe>\
             <div style='height:2000px'></div>{HEARS}"
        );
        let (id, watcher) = phone_by_video(&client, &serve_html(page.leak())).await;
        wait_for(&client, &id, "document.readyState === 'complete'").await;
        evaluate(&client, &id, "scrollTo(0, 120); true").await;
        sleep(Duration::from_millis(500)).await;
        for (frame, inset, touch) in [
            ("plain", 0, false),
            ("half", 0, false),
            ("nested", 10, false),
            ("same", 0, true),
        ] {
            // (60, 30) of the innermost frame, in the page's own px.
            let at = format!(
                "(() => {{ const el = document.getElementById('{frame}');\
                 const box = el.getBoundingClientRect(); const k = box.width / 260;\
                 window.heard = []; return [box.x + {x} * k, box.y + {y} * k, visualViewport.scale] }})()",
                x = 60 + inset,
                y = 30 + inset,
            );
            let at = evaluate(&client, &id, &at).await;
            let [x, y, scale] = [0, 1, 2].map(|i| at[i].as_f64().expect("a number"));
            let tap = format!(
                "send('s', [[7, {x}, {y}]], 0); await wait(60); send('e', [], 60)",
                x = x * scale,
                y = y * scale,
            );
            move_fingers(&client, &watcher, &tap).await;
            let clicked = "heard.some((said) => said.startsWith('click field '))";
            wait_for(&client, &id, clicked).await;
            // Nothing that it hears is elsewhere (but for a rounding, on a page
            // that is shown smaller) or made by a script.
            let strays = "heard.filter((said) => { const [, id, x, y] = said.split(' ');\
                return id !== 'field' || Math.abs(x - 60) > 1 || !['29', '30', '31'].includes(y) }).join()";
            let heard = evaluate(&client, &id, "heard.join()").await;
            assert_eq!(evaluate(&client, &id, strays).await, "", "{frame}: {heard}");
            let touched = heard.as_str().expect("events").contains("touchstart");
            assert_eq!(touched, touch, "{frame}: {heard}");

            evaluate(&client, &id, "window.heard = []; true").await;
            let act = json!({ "session_id": id, "action": "click", "x": x, "y": y });
            call(&client, "browser::act", act).await;
            wait_for(&client, &id, clicked).await;
            assert_eq!(evaluate(&client, &id, strays).await, "", "{frame} by act");
        }
        for session in [id, watcher] {
            let stop = json!({ "session_id": session });
            call(&client, "browser::sessions::stop", stop).await;
        }
    }
    client.shutdown_async().await;
}

/// The rest of what a finger does in a frame of another site: held still it
/// holds the button down (not once the app took the gesture back), a drag
/// scrolls the frame and then the page, and no click is left over when the
/// frame goes from under it, nor by two fingers.
#[tokio::test]
async fn a_finger_in_a_frame_of_another_site_holds_and_scrolls() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let long = "<!doctype html><body style='margin:0'><div id=long style='height:400px'></div>";
    let far = other_site(&serve_html(format!("{long}{TELLS}").leak()));
    let page = format!(
        "<!doctype html><meta name=viewport content='width=device-width'><body style='margin:0'>\
         <iframe id=frame src='{far}' width=300 height=300 style='display:block;border:0;margin:200px 0 0 30px'>\
         </iframe><div style='height:3000px'></div>{HEARS}"
    );
    let (id, watcher) = phone_by_video(&client, &serve_html(page.leak())).await;
    wait_for(&client, &id, "document.readyState === 'complete'").await;
    sleep(Duration::from_millis(500)).await;

    move_fingers(&client, &watcher, "send('s', [[7, 100, 300]], 0)").await;
    wait_for(&client, &id, "heard.includes('mousedown long 70 100')").await;
    assert_eq!(
        evaluate(&client, &id, "heard.join().includes('click')").await,
        false
    );
    move_fingers(&client, &watcher, "send('e', [], 900)").await;
    wait_for(&client, &id, "heard.includes('click long 70 100')").await;

    // A second finger, and the first one's leaving, move nothing of what is held.
    evaluate(&client, &id, "window.heard = []; true").await;
    move_fingers(&client, &watcher, "send('s', [[7, 100, 300]], 0)").await;
    wait_for(&client, &id, "heard.includes('mousedown long 70 100')").await;
    move_fingers(
        &client,
        &watcher,
        "send('m', [[7, 110, 300]], 900); send('s', [[7, 110, 300], [8, 210, 320]], 916); await wait(50);\
         send('m', [[7, 110, 300], [8, 230, 320]], 966); send('e', [[8, 230, 320]], 982); await wait(50);\
         send('m', [[8, 235, 320]], 1032); send('m', [[8, 240, 320]], 1048); await wait(50); send('e', [], 1098)",
    )
    .await;
    wait_for(&client, &id, "heard.includes('click long 85 100')").await;

    evaluate(&client, &id, "window.heard = []; true").await;
    move_fingers(
        &client,
        &watcher,
        "send('s', [[7, 100, 300]], 0); await wait(100); send('c', [], 100); await wait(800);\
         send('s', [[7, 100, 300]], 0); await wait(40); send('s', [[7, 100, 300], [8, 160, 300]], 40);\
         await wait(700); send('e', [[7, 100, 300]], 740); send('e', [], 750); await wait(300)",
    )
    .await;
    assert_eq!(evaluate(&client, &id, "heard.join()").await, "");

    // 100 px is all the frame has: the page goes on with the rest, and with
    // the momentum.
    let drag = "send('s', [[7, 100, 480]], 0);\
        for (let i = 1; i <= 25; i++) { await wait(16); send('m', [[7, 100, 480 - i * 10]], i * 16) }";
    move_fingers(&client, &watcher, &format!("{drag}; await wait(300)")).await;
    wait_for(&client, &id, "inner === 100").await;
    let dragged = evaluate(&client, &id, "Math.round(scrollY)").await;
    let dragged = dragged.as_i64().expect("px");
    assert!((100..=150).contains(&dragged), "{dragged}");
    move_fingers(&client, &watcher, "send('e', [], 408)").await;
    // 0.625 px each ms: 203 px, and it fades in a second.
    wait_for(&client, &id, &format!("scrollY > {dragged} + 180")).await;
    sleep(Duration::from_millis(700)).await;
    let end = evaluate(&client, &id, "scrollY")
        .await
        .as_f64()
        .expect("px");
    assert!(end < dragged as f64 + 225.0, "{dragged} -> {end}");

    // A finger that is lifted and put down elsewhere scrolled nothing on its way.
    evaluate(&client, &id, "scrollTo(0, 0); true").await;
    sleep(Duration::from_millis(300)).await;
    let again = "send('s', [[7, 100, 400]], 0); send('s', [[7, 100, 400], [8, 200, 400]], 16);\
        for (let i = 1; i <= 10; i++) { await wait(16);\
          send('m', [[7, 100, 400 - i * 6], [8, 200, 400 - i * 6]], 16 + i * 16) }\
        send('e', [[7, 100, 340]], 200); await wait(50);\
        send('s', [[7, 100, 340], [8, 200, 140]], 250); await wait(16);\
        send('m', [[7, 100, 339], [8, 200, 139]], 266); await wait(400); send('c', [], 700)";
    move_fingers(&client, &watcher, again).await;
    let far = evaluate(&client, &id, "Math.round(scrollY)").await;
    assert!((40..=70).contains(&far.as_i64().expect("px")), "{far}");

    evaluate(&client, &id, "scrollTo(0, 0); window.heard = []; true").await;
    sleep(Duration::from_millis(300)).await;
    move_fingers(
        &client,
        &watcher,
        "send('s', [[7, 100, 300]], 0); await wait(200)",
    )
    .await;
    evaluate(&client, &id, "frame.remove(); true").await;
    sleep(Duration::from_millis(200)).await;
    move_fingers(&client, &watcher, "send('e', [], 400); await wait(300)").await;
    assert_eq!(evaluate(&client, &id, "heard.join()").await, "");
    client.shutdown_async().await;
}

/// What the page has over a frame of another site (a menu, a carousel over a
/// map) takes fingers as touches, as the rest of the page does. A click of the
/// mouse would leave such a carousel dead.
#[tokio::test]
async fn what_lies_over_a_frame_of_another_site_takes_touches() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let long = "<!doctype html><body style='margin:0'><div id=long style='height:300px'></div>";
    let far = other_site(&serve_html(format!("{long}{TELLS}").leak()));
    let page = format!(
        "<!doctype html><meta name=viewport content='width=device-width'><body style='margin:0'>\
         <iframe id=frame src='{far}' width=300 height=300 style='position:absolute;left:30px;top:200px;border:0'>\
         </iframe><div style='position:absolute;left:30px;top:200px;width:300px;height:150px;\
         background:#fc8;touch-action:none'>over it</div>{HEARS}"
    );
    let (id, watcher) = phone_by_video(&client, &serve_html(page.leak())).await;
    wait_for(&client, &id, "document.readyState === 'complete'").await;
    sleep(Duration::from_millis(500)).await;

    let tap = |y: u32| format!("send('s', [[7, 100, {y}]], 0); await wait(60); send('e', [], 60)");
    move_fingers(&client, &watcher, &tap(250)).await;
    wait_for(&client, &id, "heard.includes('page click')").await;
    move_fingers(
        &client,
        &watcher,
        "send('s', [[7, 100, 250]], 0);\
         for (let i = 1; i <= 10; i++) { await wait(16); send('m', [[7, 100 + i * 10, 250]], i * 16) }\
         send('e', [], 176); await wait(300)",
    )
    .await;
    assert_eq!(
        evaluate(&client, &id, "heard.join()").await,
        "page touchstart,page touchend,page click,page touchstart,page touchend"
    );
    move_fingers(&client, &watcher, &tap(400)).await;
    wait_for(&client, &id, "heard.includes('click long 70 200')").await;
    client.shutdown_async().await;
}

/// A finger that scrolls the page and comes over a frame of another site that
/// stays put, or one that appears under it, scrolls on: the page made a jump
/// of the frame's place. The touch is taken back and the wheel goes on from
/// there, with the momentum of the whole way. A tap that slips over the edge
/// of the frame stays a tap of what it began on.
#[tokio::test]
async fn a_finger_that_comes_over_a_frame_of_another_site_scrolls_on() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let far = "<!doctype html><body style='margin:0;background:#eee'>";
    let far = other_site(&serve_html(format!("{far}{TELLS}").leak()));
    let page = format!(
        "<!doctype html><meta name=viewport content='width=device-width'><body style='margin:0'>\
         <div style='height:4000px'></div>{HEARS}<script>window.bar = () => {{\
         const bar = document.createElement('iframe'); bar.src = '{far}'; bar.width = 412; bar.height = 220;\
         bar.style = 'position:fixed;left:0;bottom:0;border:0'; document.body.append(bar);\
         return new Promise((done) => {{ bar.onload = () => done(true) }}) }}</script>"
    );
    let (id, watcher) = phone_by_video(&client, &serve_html(page.leak())).await;
    wait_for(&client, &id, "document.readyState === 'complete'").await;

    for appears in [true, false] {
        evaluate(&client, &id, "scrollTo(0, 1500); true").await;
        sleep(Duration::from_millis(400)).await;
        evaluate(&client, &id, "window.heard = []; window.ys = []; true").await;
        // From 400 to 700; the frame begins at 540.
        let steps = |from: u32, to: u32| {
            format!(
                "for (let i = {from}; i <= {to}; i++) {{ await wait(16); send('m', [[7, 90, 400 + i * 12]], i * 16) }}"
            )
        };
        let begin = format!("send('s', [[7, 90, 400]], 0); {}", steps(1, 18));
        if appears {
            // It is there when the finger is already past 540.
            move_fingers(&client, &watcher, &begin).await;
            evaluate(&client, &id, "bar()").await;
            move_fingers(&client, &watcher, &steps(19, 25)).await;
        } else {
            let whole = format!("{begin}; {}", steps(19, 25));
            move_fingers(&client, &watcher, &whole).await;
        }
        sleep(Duration::from_millis(250)).await;
        let at = evaluate(&client, &id, "scrollY")
            .await
            .as_f64()
            .expect("px");
        // 300 px less what a finger moves before it scrolls.
        assert!((1200.0..=1230.0).contains(&at), "appears {appears}: {at}");
        move_fingers(&client, &watcher, "send('e', [], 408)").await;
        // 0.75 px each ms: 244 px more.
        wait_for(&client, &id, &format!("scrollY < {at} - 215")).await;
        sleep(Duration::from_millis(700)).await;
        let end = evaluate(&client, &id, "scrollY")
            .await
            .as_f64()
            .expect("px");
        assert!(end > at - 265.0, "appears {appears}: {at} -> {end}");
        let heard = evaluate(&client, &id, "heard.join()").await;
        assert_eq!(
            heard, "page touchstart,page touchcancel",
            "appears {appears}"
        );
        let ys = evaluate(&client, &id, "ys").await;
        let ys: Vec<i64> = ys
            .as_array()
            .expect("places")
            .iter()
            .filter_map(Value::as_i64)
            .collect();
        assert!(
            ys.windows(2).all(|two| two[1] <= two[0]),
            "a step back: {ys:?}"
        );
        // It used to jump by the frame's place, 540 px. While the frame's
        // process starts, a slow machine holds the finger for some steps.
        assert!(
            ys.windows(2).all(|two| two[0] - two[1] < 300),
            "a jump: {ys:?}"
        );
    }

    evaluate(&client, &id, "window.heard = []; true").await;
    move_fingers(
        &client,
        &watcher,
        "send('s', [[7, 90, 537]], 0); await wait(30); send('m', [[7, 90, 543]], 30); await wait(30); send('e', [], 60)",
    )
    .await;
    wait_for(
        &client,
        &id,
        "heard.join() === 'page touchstart,page touchend,page click'",
    )
    .await;
    client.shutdown_async().await;
}

/// A frame of another site that comes under a finger that already scrolls the
/// page never has the finger's place read as one in the frame: the page jumped
/// by 540 px, the frame's place, or by one and a half of it. It did when a touch
/// was on its way as the frame came (here the page works for 40 ms then, which
/// forces it), and when the frame showed later than it came, as a bar does that
/// hides until it has loaded. Nor of two fingers that do. A tap that began
/// before it ends where it was put.
#[tokio::test]
async fn a_frame_that_comes_under_a_finger_never_moves_the_page() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let far = other_site(&serve_html("<!doctype html><body style='background:#eee'>"));
    let page = format!(
        "<!doctype html><meta name=viewport content='width=device-width'><body style='margin:0'>\
         <div style='height:4000px'></div>{HEARS}<script>for (const type of ['touchend', 'click']) addEventListener(type,\
         (e) => at.push((e.changedTouches?.[0] ?? e).clientY), true); window.bar = (busy, hides) => {{\
         window.shows = false; window.frame?.remove(); window.frame = document.createElement('iframe');\
         frame.src = '{far}'; frame.width = 412; frame.height = 220;\
         frame.style = 'position:fixed;left:0;bottom:0;border:0'; if (hides) frame.style.display = 'none';\
         frame.onload = () => {{ frame.style.display = ''; shows = true }}; document.body.append(frame);\
         setTimeout(() => {{ const until = performance.now() + busy; while (performance.now() < until); }}) }}</script>"
    );
    let (id, watcher) = phone_by_video(&client, &serve_html(page.leak())).await;
    wait_for(&client, &id, "document.readyState === 'complete'").await;
    let begin = |bar: &str| {
        format!(
            "window.frame?.remove(); scrollTo(0, 1500); window.at = []; window.ys = [];\
             setTimeout(() => bar({bar}), 200); true"
        )
    };

    for (bar, second, times) in [
        ("40, false", "", 6),
        ("0, true", "", 3),
        ("0, false", ", [8, 200, 570 + i * 4]", 2),
    ] {
        for time in 0..times {
            let lease = json!({ "session_id": id, "viewer_id": "phone", "scale": 1 });
            call(&client, "browser::stream::renew", lease).await;
            evaluate(&client, &id, &begin(bar)).await;
            // All of it where the frame will be, which begins at 540.
            let moves = format!(
                "const at = (i) => [[7, 90, 560 + i * 4]{second}]; send('s', at(0), 0);\
                 for (let i = 1; i <= 40; i++) {{ await wait(16); send('m', at(i), i * 16) }}"
            );
            move_fingers(&client, &watcher, &moves).await;
            sleep(Duration::from_millis(250)).await;
            let what = format!("bar({bar}){second}, time {time}");
            let ys = evaluate(&client, &id, "[...ys, scrollY]").await;
            let ys: Vec<f64> = ys
                .as_array()
                .expect("places")
                .iter()
                .filter_map(Value::as_f64)
                .collect();
            // 160 px less what a finger moves before it scrolls.
            let at = ys[ys.len() - 1];
            assert!((1339.0..=1380.0).contains(&at), "{what}: {at}, {ys:?}");
            assert!(
                ys.windows(2).all(|two| two[1] <= two[0] + 1.0),
                "{what}, a step back: {ys:?}"
            );
            // It rested before it left: nothing goes on, and the frame is there.
            move_fingers(&client, &watcher, "send('e', [], 900)").await;
            wait_for(&client, &id, "shows").await;
            sleep(Duration::from_millis(150)).await;
            let end = evaluate(&client, &id, "scrollY")
                .await
                .as_f64()
                .expect("px");
            assert!((end - at).abs() < 2.0, "{what}: {at} -> {end}");
        }
    }

    evaluate(&client, &id, &begin("0, false")).await;
    let tap = "send('s', [[7, 90, 600]], 0); await wait(400); send('e', [], 400)";
    move_fingers(&client, &watcher, tap).await;
    wait_for(&client, &id, "shows && at.length > 0").await;
    sleep(Duration::from_millis(400)).await;
    let at = evaluate(&client, &id, "at.every((y) => y === 600) || at.join()").await;
    assert_eq!(at, true, "the tap was at 600");
    client.shutdown_async().await;
}

/// A page that brings frames of another site: `bring(name, hides)`. `came` has
/// the names of those that loaded.
fn page_that_brings_frames() -> &'static str {
    let far = other_site(&serve_html("<!doctype html><body style='background:#eee'>"));
    let page = format!(
        "<!doctype html><meta name=viewport content='width=device-width'><body style='margin:0'>\
         <div style='height:4000px'></div><script>window.came = []; window.bring = (name, hides) => {{\
         const frame = document.createElement('iframe'); frame.hidden = hides; frame.src = '{far}';\
         frame.onload = () => came.push(name); document.body.append(frame); return true }}</script>"
    );
    page.leak()
}

/// Whether the frame `name` of such a page has loaded.
fn came(name: &str) -> String {
    format!("came.includes('{name}')")
}

/// A finger that begins to scroll, and stays.
const FINGER_DOWN: &str = "send('s', [[7, 90, 500]], 0);\
    for (let i = 1; i <= 10; i++) { await wait(16); send('m', [[7, 90, 500 - i * 5]], i * 16) }";

/// A frame of another site waits for the live view only while a finger is on
/// the page: not under one that has gone, nor before the first. A second
/// viewer's finger, which the page does not get, changes nothing of that. What
/// waited comes in with the last finger, and the page's workers never wait.
#[tokio::test]
async fn frames_wait_only_while_a_finger_is_on_the_page() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let (id, watcher) = phone_by_video(&client, &serve_html(page_that_brings_frames())).await;
    let second = open(&client, &serve_html(STATIC_PAGE)).await;
    let viewer = json!({ "session_id": id, "viewer_id": "second", "scale": 1 });
    watch(&client, &second, &viewer).await;
    wait_for(&client, &second, "window.ch?.readyState === 'open'").await;

    evaluate(&client, &id, "bring('before', true)").await;
    wait_for(&client, &id, &came("before")).await;
    for time in 0..2 {
        let (under, after) = (format!("under {time}"), format!("after {time}"));
        move_fingers(&client, &watcher, FINGER_DOWN).await;
        evaluate(&client, &id, &format!("bring('{under}', true)")).await;
        let works = "(async () => { const own = URL.createObjectURL(new Blob(['postMessage(1)']));\
            await new Promise((done) => { new Worker(own).onmessage = done });\
            await new OfflineAudioContext(1, 128, 44100).audioWorklet.addModule('data:text/javascript,1');\
            return true })()";
        assert_eq!(evaluate(&client, &id, works).await, true);
        let other = format!("{FINGER_DOWN}; send('e', [], 400)");
        move_fingers(&client, &second, &other).await;
        // Longer than frames wait after a finger that leaves.
        sleep(Duration::from_millis(900)).await;
        assert_eq!(evaluate(&client, &id, &came(&under)).await, false);

        move_fingers(&client, &watcher, "send('e', [], 2000)").await;
        wait_for(&client, &id, &came(&under)).await;
        sleep(Duration::from_millis(900)).await;
        evaluate(&client, &id, &format!("bring('{after}', true)")).await;
        wait_for(&client, &id, &came(&after)).await;
    }
    client.shutdown_async().await;
}

/// The live view's host goes while a finger is on the page, and a frame of
/// another site waits for it. The extension keeps the tab's debugger then, and
/// with it that frame and each to come (a payment, a login) stayed blank, for
/// the agent as well; and the next viewer had no input. All come in, and the
/// next viewer has the page.
#[tokio::test]
async fn frames_come_in_when_the_live_view_host_goes() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    for how in ["Page.close", "Page.reload", "Page.crash"] {
        let (id, watcher) = phone_by_video(&client, &serve_html(page_that_brings_frames())).await;
        move_fingers(&client, &watcher, FINGER_DOWN).await;
        evaluate(&client, &id, "bring('waits', true)").await;
        sleep(Duration::from_millis(300)).await;
        assert_eq!(evaluate(&client, &id, &came("waits")).await, false);
        ask_host(&h, how, json!({})).await;

        evaluate(&client, &id, "bring('agent', false)").await;
        let both = format!("{} && {}", came("waits"), came("agent"));
        wait_for(&client, &id, &both).await;

        let next = open(&client, &serve_html(STATIC_PAGE)).await;
        let viewer = json!({ "session_id": id, "viewer_id": "next", "scale": 1 });
        watch(&client, &next, &viewer).await;
        wait_for(&client, &next, "window.ch?.readyState === 'open'").await;
        evaluate(&client, &id, "scrollTo(0, 0); bring('viewer', false)").await;
        wait_for(&client, &id, &came("viewer")).await;
        move_fingers(&client, &next, FINGER_DOWN).await;
        wait_for(&client, &id, "scrollY > 0").await;
        evaluate(&client, &id, "bring('finger', false)").await;
        move_fingers(&client, &next, "send('e', [], 900)").await;
        wait_for(&client, &id, &came("finger")).await;
        call(&client, "browser::stream::stop", viewer).await;
    }
    client.shutdown_async().await;
}

/// A viewer that goes with a finger on the page and is back at once: what the
/// old one's finger left to do half a second later (2.5 s here, for the new
/// finger to be there by then) does not reach the new one's, and a frame that
/// comes under that waits.
#[tokio::test]
async fn frames_wait_under_the_finger_of_a_stream_that_starts_over() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let (id, watcher) = phone_by_video(&client, &serve_html(page_that_brings_frames())).await;
    let later = "{ const real = setTimeout; globalThis.setTimeout = (then, ms, ...args) =>\
        real(then, ms === HELD_AFTER_MS ? 2500 : ms, ...args) }";
    in_host(&h, later).await;
    move_fingers(&client, &watcher, FINGER_DOWN).await;
    let viewer = json!({ "session_id": id, "viewer_id": "phone", "scale": 1 });
    call(&client, "browser::stream::stop", viewer.clone()).await;
    let gone = Instant::now();
    evaluate(&client, &watcher, "pc.close(); true").await;
    watch(&client, &watcher, &viewer).await;
    wait_for(&client, &watcher, "window.ch?.readyState === 'open'").await;
    move_fingers(&client, &watcher, FINGER_DOWN).await;
    sleep(Duration::from_millis(2900).saturating_sub(gone.elapsed())).await;

    evaluate(&client, &id, "bring('under', true)").await;
    sleep(Duration::from_millis(500)).await;
    assert_eq!(evaluate(&client, &id, &came("under")).await, false);
    move_fingers(&client, &watcher, "send('e', [], 4000)").await;
    wait_for(&client, &id, &came("under")).await;
    client.shutdown_async().await;
}

/// A frame that comes from another site again under a new finger (it was on the
/// page's own meanwhile) waits like a new one, though it is one of those the
/// host was about to be told of again as the last finger left (`known`, which
/// the answer kept back here leaves there): it comes in with the finger down.
#[tokio::test]
async fn a_frame_that_comes_again_under_a_finger_comes_in() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let (id, watcher) = phone_by_video(&client, &serve_html(page_that_brings_frames())).await;
    evaluate(&client, &id, "bring('goes', false)").await;
    wait_for(&client, &id, &came("goes")).await;
    let kept = "{ const real = chrome.debugger.sendCommand; let offs = 0
        chrome.debugger.sendCommand = async (target, method, params) => {
            const answer = await real.call(chrome.debugger, target, method, params)
            if (params?.autoAttach === false) await new Promise(() => offs++)
            return answer
        }
        globalThis.offs = () => offs }";
    in_host(&h, kept).await;
    move_fingers(&client, &watcher, FINGER_DOWN).await;
    move_fingers(&client, &watcher, "send('e', [], 900)").await;
    let off =
        "(async () => { while (!offs()) await new Promise((done) => setTimeout(done, 20)) })()";
    in_host(&h, off).await;

    move_fingers(&client, &watcher, FINGER_DOWN).await;
    let goes = "{ const frame = document.querySelector('iframe'); const far = frame.src;\
        frame.onload = () => { came = []; frame.onload = () => came.push('goes'); frame.src = far };\
        came = []; frame.src = '/' } true";
    evaluate(&client, &id, goes).await;
    wait_for(&client, &id, &came("goes")).await;
    client.shutdown_async().await;
}

/// A host that hangs with two viewers and answers again is kept, and still
/// looked after: when it hangs once more under the same finger, what waits
/// for it comes in.
#[tokio::test]
async fn a_host_that_hangs_again_under_a_finger_is_replaced() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let (id, watcher) = phone_by_video(&client, &serve_html(page_that_brings_frames())).await;
    let second = open(&client, &serve_html(STATIC_PAGE)).await;
    let viewer = json!({ "session_id": id, "viewer_id": "second", "scale": 1 });
    watch(&client, &second, &viewer).await;
    move_fingers(&client, &watcher, FINGER_DOWN).await;
    evaluate(&client, &id, "bring('waits', true)").await;
    let hosts = live_hosts(&h).await;
    let hangs = |ms: u32| {
        format!(
            "setTimeout(() => {{ const end = performance.now() + {ms}; while (performance.now() < end); }}, 50)"
        )
    };
    // Given up on after 4 to 5 s, and asked once more for 2.
    in_host(&h, &hangs(5200)).await;
    sleep(Duration::from_millis(6500)).await;
    assert_eq!(live_hosts(&h).await, hosts, "another host");
    assert_eq!(evaluate(&client, &id, &came("waits")).await, false);
    in_host(&h, &hangs(600_000)).await;
    wait_for(&client, &id, &came("waits")).await;
    client.shutdown_async().await;
}

/// Two frames of other sites that come one over the other while a finger rests,
/// which may still be a tap, wait both: neither is in the page before the
/// finger lifts or moves on. A tap presses nothing elsewhere on the page then,
/// and a finger that moves on scrolls from where it was.
#[tokio::test]
async fn frames_that_come_stacked_under_a_resting_finger_both_wait() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let (id, watcher) = phone_by_video(&client, &serve_html(page_that_brings_frames())).await;
    // Both have the lower 220 px, from 540 on.
    let stacked = "came = []; for (const name of ['first', 'second']) bring(name, false);\
        for (const frame of document.querySelectorAll('iframe')) frame.style =\
        'position:fixed;left:0;bottom:0;border:0;width:412px;height:220px'; true";
    let begin = "document.querySelectorAll('iframe').forEach((frame) => frame.remove());\
        scrollTo(0, 1500); window.ys = []; onscroll = () => ys.push(scrollY);\
        window.at = []; onclick = (e) => at.push(e.clientY); true";
    let moves = "for (let i = 1; i <= 40; i++) { await wait(16);\
        send('m', [[7, 90, 600 - i * 4]], 700 + i * 16) }";
    for (goes_on, end) in [("send('e', [], 700)", 1500.0), (moves, 1660.0)] {
        for time in 0..3 {
            evaluate(&client, &id, begin).await;
            move_fingers(&client, &watcher, "send('s', [[7, 90, 600]], 0)").await;
            evaluate(&client, &id, stacked).await;
            sleep(Duration::from_millis(600)).await;
            let early = evaluate(&client, &id, "came.join()").await;
            assert_eq!(early, "", "{end}, time {time}: under the finger");

            move_fingers(&client, &watcher, goes_on).await;
            let both = format!("{} && {}", came("first"), came("second"));
            wait_for(&client, &id, &both).await;
            sleep(Duration::from_millis(250)).await;
            let ys = evaluate(&client, &id, "[...ys, scrollY]").await;
            let ys: Vec<f64> = ys
                .as_array()
                .expect("places")
                .iter()
                .filter_map(Value::as_f64)
                .collect();
            // Less what a finger moves before it scrolls.
            let at = ys[ys.len() - 1];
            assert!(
                (end - 40.0..=end).contains(&at),
                "{end}, time {time}: {ys:?}"
            );
            assert!(
                ys.windows(2).all(|two| two[1] >= two[0] - 1.0),
                "{end}, time {time}, a step back: {ys:?}"
            );
            let at = evaluate(&client, &id, "at.every((y) => y === 600) || at.join()").await;
            assert_eq!(at, true, "{end}, time {time}: pressed elsewhere");
            move_fingers(&client, &watcher, "send('e', [], 2400)").await;
        }
    }
    client.shutdown_async().await;
}

/// A page without frames of other sites gets the fingers as they come: at
/// once, as touches, with nothing asked of the page. Chromium is told that a
/// frame to come waits, once, and half a second after the last finger that
/// none does.
#[tokio::test]
async fn a_page_without_frames_of_another_site_gets_only_touches() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let own = "<!doctype html><meta name=viewport content='width=device-width'>\
        <iframe width=400 height=400 srcdoc='a frame of its own'></iframe><div style='height:3000px'></div>";
    let _watched = phone_by_video(&client, &serve_html(own)).await;
    let touches = "(async () => {
        const [stream] = streams.values(); const real = chrome.debugger.sendCommand
        const sent = []
        chrome.debugger.sendCommand = (target, method, params) => {
            sent.push(method === 'Input.dispatchTouchEvent'
                ? [params.type, ...params.touchPoints.flatMap(({ id, x, y }) => [id, x, y])].join(' ') : method)
            return real.call(chrome.debugger, target, method, params)
        }
        const touch = (k, p, ts) => stream.control.onmessage({ data: JSON.stringify({ t: 't', k, p, ts }) })
        const is = (what) => { if (sent.splice(0).join() !== what) throw new Error(what) }
        touch('s', [[1, 60, 100]], 0); is('Target.setAutoAttach,touchStart 1 60 100')
        for (const y of [90, 60, 20]) { touch('m', [[1, 60, y]], 100 - y); is('touchMove 1 60 ' + y) }
        touch('s', [[1, 60, 20], [2, 90, 20]], 90); is('touchStart 1 60 20 2 90 20')
        touch('m', [[1, 60, 20], [2, 95, 20]], 95); is('touchMove 1 60 20 2 95 20')
        touch('e', [[2, 95, 20]], 99); is('')
        touch('m', [[2, 95, 40]], 110); is('touchEnd,touchStart 2 95 20,touchMove 2 95 40')
        touch('e', [], 120); is('touchEnd')
        touch('s', [[1, 60, 100]], 200); touch('c', [], 210); is('touchStart 1 60 100,touchCancel')
        await new Promise((done) => setTimeout(done, 700)); is('Target.setAutoAttach,Target.setAutoAttach')
        chrome.debugger.sendCommand = real
    })()";
    in_host(&h, touches).await;
    client.shutdown_async().await;
}

/// `watcher`, a page of its own, watches a tab by video: `viewer` starts and
/// its answer goes back.
async fn watch(client: &IIIClient, watcher: &str, viewer: &Value) {
    let offer = call(client, "browser::stream::start", viewer.clone()).await;
    let sdp = evaluate(client, watcher, &format!("{VIEWER}({})", offer["sdp"])).await;
    let mut answer = viewer.clone();
    answer["sdp"] = sdp;
    call(client, "browser::stream::answer", answer).await;
    wait_for(client, watcher, "window.frames > 0").await;
}

/// A mouse button and keys a viewer holds are let go when it goes, whether it
/// says so (`stop`) or its connection just ends.
#[tokio::test]
async fn what_a_viewer_held_is_let_go_when_it_goes() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let page = "<!doctype html><body style='margin:0;height:900px'><script>window.__held = [];\
        for (const type of ['mousedown', 'mouseup', 'keydown', 'keyup'])\
        addEventListener(type, (e) => __held.push(type + (e.key ?? e.buttons)))</script>";
    let id = open(&client, &serve_html(page)).await;
    let watcher = open(&client, &serve_html(STATIC_PAGE)).await;
    for (name, goes) in [("stops", ""), ("lost", "pc.close(); true")] {
        evaluate(&client, &id, "window.__held = []; true").await;
        let viewer = json!({ "session_id": id, "viewer_id": name });
        watch(&client, &watcher, &viewer).await;
        wait_for(&client, &watcher, "window.ch?.readyState === 'open'").await;
        let press = "for (const message of [\
            { t: 'd', x: 50, y: 60, b: 1, button: 0, c: 1 },\
            { t: 'k', type: 'down', key: 'Shift', code: 'ShiftLeft', kc: 16, loc: 1 },\
            { t: 'k', type: 'down', key: 'A', code: 'KeyA', kc: 65, text: 'A', m: 8 },\
            ]) ch.send(JSON.stringify(message)); true";
        evaluate(&client, &watcher, press).await;
        let held = "__held.join() === 'mousedown1,keydownShift,keydownA'";
        wait_for(&client, &id, held).await;
        if goes.is_empty() {
            call(&client, "browser::stream::stop", viewer.clone()).await;
        } else {
            evaluate(&client, &watcher, goes).await;
        }
        let gone = "__held.slice(3).join() === 'mouseup0,keyupA,keyupShift'";
        wait_for(&client, &id, gone).await;
        call(&client, "browser::stream::stop", viewer).await;
        evaluate(&client, &watcher, "window.frames = 0; pc.close(); true").await;
    }
    client.shutdown_async().await;
}

/// The pages a harness's Chromium has open, by its own debugging port.
async fn open_pages(h: &Harness) -> Vec<Value> {
    let port_file = h.data_dir.join("data/browser/profile/DevToolsActivePort");
    let port = std::fs::read_to_string(&port_file).expect("DevToolsActivePort");
    let port = port.lines().next().expect("a port").to_string();
    let targets = reqwest::get(format!("http://127.0.0.1:{port}/json/list"))
        .await
        .expect("the targets")
        .text()
        .await
        .expect("a body");
    let mut targets: Vec<Value> = serde_json::from_str(&targets).expect("a list");
    targets.retain(|target| target["type"] == "page");
    targets
}

fn is_live_host(page: &Value) -> bool {
    page["url"]
        .as_str()
        .is_some_and(|url| url.contains("/host.html"))
}

/// Runs a script in the live view's host page, over its own debugger.
async fn in_host(h: &Harness, expression: &str) {
    let params = json!({ "expression": expression, "awaitPromise": true });
    let answer = ask_host(h, "Runtime.evaluate", params).await;
    let answer = answer.expect("an answer");
    assert!(!answer.contains("exceptionDetails"), "{answer}");
}

/// A command to the live view's host page. None when it goes instead of
/// answering.
async fn ask_host(h: &Harness, method: &str, params: Value) -> Option<String> {
    let pages = open_pages(h).await;
    let host = pages.iter().find(|page| is_live_host(page));
    let url = host.expect("a host")["webSocketDebuggerUrl"].as_str();
    let (mut debugger, _) = tokio_tungstenite::connect_async(url.expect("a debugger"))
        .await
        .expect("a debugger");
    let call = json!({ "id": 1, "method": method, "params": params });
    futures::SinkExt::send(&mut debugger, call.to_string().into())
        .await
        .expect("sent");
    let answer = futures::StreamExt::next(&mut debugger).await?.ok()?;
    Some(answer.to_string())
}

/// A viewer sends its size and starts its stream at once, also over a tab
/// that sleeps: one of the two loads the page again, the other neither loads
/// it twice nor waits for a load that never comes (a url with a fragment). A
/// call that acts on the page finds it loaded, whichever came first.
#[tokio::test]
async fn calls_at_once_over_a_tab_asleep_load_its_page_once() {
    let Some(h) = boot("  max_sessions: 2\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &format!("{}#there", serve_html(ANIMATED_PAGE))).await;
    let phone =
        json!({ "session_id": id, "width": 412, "height": 760, "mobile": true, "fit": true });
    let viewer = json!({ "session_id": id, "viewer_id": "phone", "scale": 2 });
    let place = json!({ "session_id": id, "expression": "location.hash" });
    for _ in 0..3 {
        // The two pages the worker keeps open: the tab goes to sleep.
        let others = [STATIC_PAGE, STATIC_PAGE].map(serve_html);
        let others = [
            open(&client, &others[0]).await,
            open(&client, &others[1]).await,
        ];
        sleep(Duration::from_millis(500)).await;
        let listed = call(&client, "browser::sessions::list", json!({})).await;
        assert_eq!(listed["sessions"][0]["active"], false, "{listed}");
        let began = Instant::now();
        let (_, offer, one, two) = tokio::join!(
            call(&client, "browser::resize", phone.clone()),
            call(&client, "browser::stream::start", viewer.clone()),
            call(&client, "browser::evaluate", place.clone()),
            call(&client, "browser::evaluate", place.clone()),
        );
        let took = began.elapsed();
        assert!(offer["sdp"].is_string(), "{offer}");
        assert!(took < Duration::from_secs(10), "it took {took:?}");
        assert_eq!(
            (&one["value"], &two["value"]),
            (&json!("#there"), &json!("#there"))
        );
        call(&client, "browser::stream::stop", viewer.clone()).await;
        for other in others {
            let stop = json!({ "session_id": other });
            call(&client, "browser::sessions::stop", stop).await;
        }
    }
    client.shutdown_async().await;
}

/// A server that answers `/` at once with a page whose picture never comes.
async fn serve_endless() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await;
    let listener = listener.expect("a port");
    let url = format!("http://{}/", listener.local_addr().expect("an address"));
    tokio::spawn(async move {
        let mut open = Vec::new();
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut request = [0; 2048];
            let read = tokio::io::AsyncReadExt::read(&mut socket, &mut request).await;
            if request[..read.unwrap_or(0)].starts_with(b"GET / ") {
                let page = "<!doctype html><meta name=viewport content='width=device-width'>\
                    <h1>here</h1><img src=/never>";
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{page}",
                    page.len()
                );
                let _ = tokio::io::AsyncWriteExt::write_all(&mut socket, answer.as_bytes()).await;
            }
            open.push(socket);
        }
    });
    url
}

/// A viewer over a tab that sleeps has its size and its stream while the page
/// still loads, whichever of the two calls wakes the tab.
#[tokio::test]
async fn a_viewer_of_a_tab_asleep_does_not_wait_for_its_load() {
    let Some(h) = boot("  max_sessions: 2\n  default_timeout_ms: 1000\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let started = json!({ "url": serve_endless().await, "timeout_ms": 1000 });
    let started = call(&client, "browser::sessions::start", started).await;
    let id = started["session_id"]
        .as_str()
        .expect("a session")
        .to_string();
    let phone =
        json!({ "session_id": id, "width": 412, "height": 760, "mobile": true, "fit": true });
    let viewer = json!({ "session_id": id, "viewer_id": "phone", "scale": 2 });
    for resize_first in [true, false] {
        for _ in 0..2 {
            open(&client, &serve_html(STATIC_PAGE)).await;
        }
        sleep(Duration::from_millis(500)).await;
        let listed = call(&client, "browser::sessions::list", json!({})).await;
        assert_eq!(listed["sessions"][0]["active"], false, "{listed}");
        let began = Instant::now();
        let after = Duration::from_millis(50);
        tokio::join!(
            async {
                sleep(if resize_first { Duration::ZERO } else { after }).await;
                call(&client, "browser::resize", phone.clone()).await;
                assert!(
                    began.elapsed() < Duration::from_secs(4),
                    "the size took {:?}",
                    began.elapsed()
                );
            },
            async {
                sleep(if resize_first { after } else { Duration::ZERO }).await;
                call(&client, "browser::stream::start", viewer.clone()).await;
                assert!(
                    began.elapsed() < Duration::from_secs(4),
                    "the stream took {:?}",
                    began.elapsed()
                );
            },
        );
        let there = json!({
            "session_id": id,
            "expression": "innerWidth === 412 && document.querySelector('h1')?.textContent === 'here'",
        });
        // An error while the page is between two documents.
        while !try_call(&client, "browser::evaluate", there.clone())
            .await
            .is_ok_and(|there| there["value"] == true)
        {
            assert!(
                began.elapsed() < Duration::from_secs(15),
                "the page never came"
            );
            sleep(Duration::from_millis(50)).await;
        }
        call(&client, "browser::stream::stop", viewer.clone()).await;
    }
    client.shutdown_async().await;
}

/// A server whose page takes `takes` to load, over a script in its middle.
async fn serve_slowly(takes: Duration) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await;
    let listener = listener.expect("a port");
    let url = format!("http://{}/", listener.local_addr().expect("an address"));
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut request = [0; 2048];
                let read = tokio::io::AsyncReadExt::read(&mut socket, &mut request).await;
                let page = request[..read.unwrap_or(0)].starts_with(b"GET / ");
                let (kind, body) = match page {
                    true => (
                        "html",
                        "<h1>here</h1><script src=/slow></script><p id=end>end",
                    ),
                    false => ("javascript", ""),
                };
                if !page {
                    sleep(takes).await;
                }
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/{kind}\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = tokio::io::AsyncWriteExt::write_all(&mut socket, answer.as_bytes()).await;
            });
        }
    });
    url
}

/// Whoever acts on the page of a tab that slept finds it loaded, also when it
/// was a viewer who woke the tab, and had it at once. A person's own tap does
/// not wait: they act on what they see.
#[tokio::test]
async fn an_act_waits_for_the_page_a_viewer_woke() {
    let Some(h) = boot("  max_sessions: 2\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let takes = Duration::from_millis(2500);
    let id = open(&client, &serve_slowly(takes).await).await;
    for _ in 0..2 {
        open(&client, &serve_html(STATIC_PAGE)).await;
    }
    sleep(Duration::from_millis(500)).await;
    let listed = call(&client, "browser::sessions::list", json!({})).await;
    assert_eq!(listed["sessions"][0]["active"], false, "{listed}");
    let began = Instant::now();
    let viewer = json!({ "session_id": id, "viewer_id": "phone" });
    call(&client, "browser::screencast::start", viewer).await;
    let tap = json!({ "session_id": id, "action": "click", "x": 50, "y": 60, "by": "person" });
    call(&client, "browser::act", tap).await;
    assert!(
        began.elapsed() < takes,
        "the viewer waited {:?}",
        began.elapsed()
    );
    let end = evaluate(&client, &id, "document.getElementById('end')?.textContent").await;
    assert_eq!(end, "end", "after {:?}", began.elapsed());
    client.shutdown_async().await;
}

/// Four pure colours, each a quarter of the page.
const COLOUR_PAGE: &str = "<!doctype html><html><head><meta name=viewport \
content='width=device-width'><style>body{margin:0;height:100vh;background:\
conic-gradient(#0000ff 25%,#c83c28 0 50%,#ff0000 0 75%,#00ff00 0)}</style></head>\
<body></body></html>";

/// A video shows the page's own colours, whatever the machine converts them
/// with: Chromium's software compositor says BT.709 of a picture in BT.601,
/// and a pure green came as (0, 216, 0), with either codec.
#[tokio::test]
async fn a_video_has_the_colours_of_its_page() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(COLOUR_PAGE)).await;
    for codec in ["video/H264", "video/VP8"] {
        let watcher = open(&client, &serve_html(STATIC_PAGE)).await;
        let viewer = json!({ "session_id": id, "viewer_id": codec, "scale": 1 });
        let offer = call(&client, "browser::stream::start", viewer).await;
        let answer = format!("{VIEWER}({}, '{codec}')", offer["sdp"]);
        let sdp = evaluate(&client, &watcher, &answer).await;
        let answer = json!({ "session_id": id, "viewer_id": codec, "sdp": sdp });
        call(&client, "browser::stream::answer", answer).await;
        wait_for(&client, &watcher, "window.frames > 0").await;
        let shown = evaluate(
            &client,
            &watcher,
            "(async () => {
                const video = document.querySelector('video')
                await video.play()
                const { videoWidth: w, videoHeight: h } = video
                const picture = new OffscreenCanvas(w, h).getContext('2d')
                picture.drawImage(video, 0, 0)
                const at = (x, y) => [...picture.getImageData(w * x, h * y, 1, 1).data].slice(0, 3)
                return [at(0.25, 0.25), at(0.75, 0.25), at(0.25, 0.75), at(0.75, 0.75)]
            })()",
        )
        .await;
        let page = [[0, 255, 0], [0, 0, 255], [255, 0, 0], [200, 60, 40]];
        for (colour, shown) in page.iter().zip(shown.as_array().expect("four")) {
            let shown: Vec<i64> = serde_json::from_value(shown.clone()).expect("a colour");
            let off = colour.iter().zip(&shown).map(|(a, b)| (a - b).abs()).max();
            assert!(off <= Some(8), "{codec}: {colour:?} is shown as {shown:?}");
        }
    }
    client.shutdown_async().await;
}

/// The live view's host pages, by id: another one means that the extension
/// was loaded again, or its host replaced.
async fn live_hosts(h: &Harness) -> Vec<Value> {
    let pages = open_pages(h).await;
    let hosts = pages.iter().filter(|page| is_live_host(page));
    hosts.map(|page| page["id"].clone()).collect()
}

/// A page that is loaded again as a stream starts (a phone's first look: its
/// size changes the page's mode, and it reloads) keeps its capture: one that
/// began as the old document went away was lost, and Chromium refused the tab
/// every other from there on.
#[tokio::test]
async fn a_stream_starts_while_its_page_is_loaded_again() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    // The browser would close with its last tab.
    open(&client, &serve_html(STATIC_PAGE)).await;
    let mut hosts = Vec::new();
    for round in 0..16 {
        let id = open(&client, &serve_html(STATIC_PAGE)).await;
        let viewer = json!({ "session_id": id, "viewer_id": "phone", "scale": 1 });
        let reload = json!({ "session_id": id, "action": "reload" });
        tokio::join!(call(&client, "browser::history", reload), async {
            sleep(Duration::from_millis(round * 3)).await;
            call(&client, "browser::stream::start", viewer).await;
        },);
        if hosts.is_empty() {
            hosts = live_hosts(&h).await;
        }
        assert_eq!(
            live_hosts(&h).await,
            hosts,
            "round {round} lost its capture"
        );
        call(
            &client,
            "browser::sessions::stop",
            json!({ "session_id": id }),
        )
        .await;
    }
    client.shutdown_async().await;
}

/// A tab that Chromium holds for a capture that was lost is freed: the
/// extension loads again, and the stream starts. That ends every stream of the
/// browser, so while another tab is watched the viewer is refused first (it
/// has pictures, and asks again).
#[tokio::test]
async fn a_tab_held_by_a_lost_capture_is_freed() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(ANIMATED_PAGE)).await;
    let other = open(&client, &serve_html(STATIC_PAGE)).await;
    let elsewhere = json!({ "session_id": other, "viewer_id": "elsewhere", "scale": 1 });
    call(&client, "browser::stream::start", elsewhere.clone()).await;
    let url = evaluate(&client, &id, "location.href").await;
    // The permit of a capture that another one overtook.
    let lose = format!(
        "(async () => {{
            const {{ tabId }} = (await getTargets()).find((target) => target.url === {url})
            const permit = await chrome.tabCapture.getMediaStreamId({{
                targetTabId: tabId,
                consumerTabId: (await chrome.tabs.getCurrent()).id,
            }})
            const media = await captureOnce(tabId, {{ width: 400, height: 400 }}, 30)
            media.getTracks().forEach((track) => track.stop())
            await new Promise((resolve) => setTimeout(resolve, 300))
            const mandatory = {{ chromeMediaSource: 'tab', chromeMediaSourceId: permit }}
            const lost = navigator.mediaDevices.getUserMedia({{ audio: false, video: {{ mandatory }} }})
            await lost.then(() => Promise.reject(new Error('it was granted')), () => {{}})
            const again = await captureOnce(tabId, {{ width: 400, height: 400 }}, 30).then(
                () => 'captured',
                (error) => error.message,
            )
            if (!again.includes('active stream')) throw new Error(again)
        }})()"
    );
    in_host(&h, &lose).await;
    let hosts = live_hosts(&h).await;
    let viewer = json!({ "session_id": id, "viewer_id": "held", "scale": 1 });
    let refused = try_call(&client, "browser::stream::start", viewer.clone()).await;
    let refused = refused.expect_err("another tab is watched");
    assert!(refused.contains("the tab is held"), "{refused}");
    let renewed = call(&client, "browser::stream::renew", elsewhere.clone()).await;
    assert_eq!(renewed["alive"], true);
    assert_eq!(live_hosts(&h).await, hosts);
    call(&client, "browser::stream::stop", elsewhere).await;
    let offer = call(&client, "browser::stream::start", viewer.clone()).await;
    assert!(offer["sdp"].is_string(), "{offer}");
    let fresh = live_hosts(&h).await;
    assert!(fresh.len() == 1 && fresh != hosts, "{hosts:?} {fresh:?}");
    let renewed = call(&client, "browser::stream::renew", viewer).await;
    assert_eq!(renewed["alive"], true);
    client.shutdown_async().await;
}

/// A capture that Chromium grants after its start gave up is the next
/// start's, and nobody's once that one stops: it does not stay with the tab.
#[tokio::test]
async fn a_capture_granted_late_is_shared_and_then_let_go() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(ANIMATED_PAGE)).await;
    let other = open(&client, &serve_html(STATIC_PAGE)).await;
    let warm = json!({ "session_id": other, "viewer_id": "warm", "scale": 1 });
    call(&client, "browser::stream::start", warm.clone()).await;
    call(&client, "browser::stream::stop", warm).await;
    in_host(
        &h,
        "(() => {
            const media = navigator.mediaDevices
            const grant = media.getUserMedia.bind(media)
            window.asked = window.most = 0
            let slow = 4000
            media.getUserMedia = async (wish) => {
                most = Math.max(most, ++asked)
                await new Promise((resolve) => setTimeout(resolve, slow))
                slow = 0
                return grant(wish).finally(() => asked--)
            }
        })()",
    )
    .await;
    let viewer = |name: &str| json!({ "session_id": id, "viewer_id": name, "scale": 1 });
    let late = try_call(&client, "browser::stream::start", viewer("first")).await;
    let late = late.expect_err("granted in time");
    assert!(late.contains("in time"), "{late}");
    let offer = call(&client, "browser::stream::start", viewer("second")).await;
    assert!(offer["sdp"].is_string(), "{offer}");
    let state = |captures: u32| {
        format!(
            "if (most !== 1 || captures.size !== {captures} || capturing.size)\
             throw new Error([most, captures.size, capturing.size].join())"
        )
    };
    in_host(&h, &state(1)).await;
    call(&client, "browser::stream::stop", viewer("second")).await;
    sleep(Duration::from_millis(200)).await;
    in_host(&h, &state(0)).await;
    let offer = call(&client, "browser::stream::start", viewer("third")).await;
    assert!(offer["sdp"].is_string(), "{offer}");
    client.shutdown_async().await;
}

/// While one viewer's stream opens, which takes seconds on a loaded machine,
/// another of the same tab renews, resizes and stops its own as ever. One that
/// is stopped before it is there does not stay.
#[tokio::test]
async fn a_viewer_does_not_wait_for_anothers_stream_to_open() {
    let Some(h) = boot("  frame_density: 2\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(ANIMATED_PAGE)).await;
    let viewer = |name: &str, scale: u32| {
        json!({
            "session_id": id, "viewer_id": name, "scale": scale,
            "screen_width": 412, "screen_height": 760,
        })
    };
    let size = json!({ "session_id": id, "width": 412, "height": 760, "fit": true });
    call(&client, "browser::resize", size.clone()).await;
    let offer = call(&client, "browser::stream::start", viewer("first", 1)).await;
    assert_eq!(offer["frame_width"], 412, "{offer}");
    in_host(
        &h,
        "(() => { const open = iiiLive.open; window.wait = 2500; iiiLive.open = async (wish) => {
            await new Promise((resolve) => setTimeout(resolve, wait)); return open(wish) } })()",
    )
    .await;

    let began = Instant::now();
    let second = async {
        let offer = call(&client, "browser::stream::start", viewer("second", 2)).await;
        (offer, began.elapsed())
    };
    let first = async {
        sleep(Duration::from_millis(300)).await;
        let asked = Instant::now();
        let renewed = call(&client, "browser::stream::renew", viewer("first", 1)).await;
        assert_eq!(renewed["alive"], true, "{renewed}");
        call(&client, "browser::resize", size.clone()).await;
        let stopped = call(&client, "browser::stream::stop", viewer("first", 1)).await;
        assert_eq!(stopped["ok"], true, "{stopped}");
        asked.elapsed()
    };
    let ((offer, opened), waited) = tokio::join!(second, first);
    assert!(opened > Duration::from_millis(2400), "nothing to wait for");
    assert!(waited < Duration::from_millis(1500), "waited {waited:?}");
    // A sharper viewer has a capture of its own density from the start.
    assert_eq!(offer["frame_width"], 824, "{offer}");

    let third = try_call(&client, "browser::stream::start", viewer("third", 1));
    let stop = async {
        sleep(Duration::from_millis(300)).await;
        call(&client, "browser::stream::stop", viewer("third", 1)).await
    };
    let (third, stopped) = tokio::join!(third, stop);
    assert_eq!(stopped["ok"], true, "{stopped}");
    assert!(third.expect_err("it was stopped").contains("stopped"));
    in_host(
        &h,
        "if (streams.size !== 1 || captures.size !== 1) throw new Error('one stays')",
    )
    .await;
    client.shutdown_async().await;
}

/// A host that says nothing for a while, on a machine that is busy, keeps the
/// streams it has.
#[tokio::test]
async fn a_host_that_falls_behind_keeps_its_streams() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let seen = open(&client, &serve_html(ANIMATED_PAGE)).await;
    let other = open(&client, &serve_html(STATIC_PAGE)).await;
    let watcher = open(&client, &serve_html(STATIC_PAGE)).await;
    let viewer = |id: &str| json!({ "session_id": id, "viewer_id": "v", "scale": 1 });
    watch(&client, &watcher, &viewer(&seen)).await;
    let hosts = live_hosts(&h).await;
    let busy = "setTimeout(() => { const end = performance.now() + 3200\n\
        while (performance.now() < end); }, 50)";
    in_host(&h, busy).await;
    sleep(Duration::from_millis(100)).await;
    let offer = call(&client, "browser::stream::start", viewer(&other)).await;
    assert!(offer["sdp"].is_string(), "{offer}");
    assert_eq!(live_hosts(&h).await, hosts, "another host");
    evaluate(&client, &watcher, "window.frames = 0; true").await;
    wait_for(&client, &watcher, "window.frames > 5").await;
    client.shutdown_async().await;
}

/// The value of a password field never leaves the page, not even selected;
/// a connection that blinks does not end a drag; and what is no message at
/// all is nothing.
#[tokio::test]
async fn a_viewer_gets_no_password_and_keeps_a_drag_through_a_blink() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let page = "<!doctype html><body style='margin:0;height:900px'>\
        <input id=name value=somebody><input id=word type=password value=opensesame>\
        <script>window.ups = 0; addEventListener('mouseup', () => ups++)\n\
        const pick = (el) => { el.focus(); el.select(); return true }</script>";
    let id = open(&client, &serve_html(page)).await;
    let watcher = open(&client, &serve_html(STATIC_PAGE)).await;
    let viewer = json!({ "session_id": id, "viewer_id": "v", "scale": 1 });
    watch(&client, &watcher, &viewer).await;
    wait_for(&client, &watcher, "window.ch?.readyState === 'open'").await;
    let selected = "said.findLast((m) => m.t === 'selection')?.text";
    evaluate(&client, &id, "pick(document.getElementById('name'))").await;
    wait_for(&client, &watcher, &format!("{selected} === 'somebody'")).await;
    evaluate(&client, &id, "pick(document.getElementById('word'))").await;
    wait_for(&client, &watcher, &format!("{selected} === ''")).await;
    // Shown for a look, as many forms offer.
    let show = "(() => { const el = document.getElementById('word'); el.type = 'text'; el.blur(); return pick(el) })()";
    evaluate(&client, &id, show).await;
    sleep(Duration::from_millis(300)).await;
    let told = evaluate(&client, &watcher, "JSON.stringify(said)").await;
    assert!(!told.to_string().contains("opensesame"), "{told}");

    let press = "for (const message of ['null', '7', '[]', '{\"t\":\"d\",\"x\":50,\"y\":90,\"b\":1,\"button\":0}'])\
        ch.send(message); true";
    evaluate(&client, &watcher, press).await;
    let state = |state: &str| {
        format!(
            "(() => {{ const [{{ pc }}] = streams.values()\n\
             Object.defineProperty(pc, 'connectionState', {{ value: '{state}', configurable: true }})\n\
             pc.onconnectionstatechange() }})()"
        )
    };
    sleep(Duration::from_millis(200)).await;
    in_host(&h, &state("disconnected")).await;
    sleep(Duration::from_millis(1500)).await;
    in_host(&h, &state("connected")).await;
    sleep(Duration::from_millis(1500)).await;
    assert_eq!(evaluate(&client, &id, "ups").await, 0, "let go in a blink");
    in_host(&h, &state("disconnected")).await;
    wait_for(&client, &id, "ups === 1").await;
    client.shutdown_async().await;
}

/// What one viewer lets go of stays down while another holds it, and is not
/// told as if nobody else held anything. Moves of a finger wait for a page that
/// is slow, at most as many as are on their way go to it, and none after the
/// hand left.
#[tokio::test]
async fn a_viewer_that_goes_leaves_the_others_hands_alone() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let page = "<!doctype html><body style='margin:0;height:900px'><script>window.heard = [];\
        for (const type of ['mouseup', 'keyup'])\
        addEventListener(type, (e) => heard.push(type + (e.key ?? e.button + '/' + e.buttons)))</script>";
    let id = open(&client, &serve_html(page)).await;
    let viewer = |name: &str| json!({ "session_id": id, "viewer_id": name, "scale": 1 });
    let mut watchers = Vec::new();
    for (name, button) in [("one", 0), ("two", 2)] {
        let watcher = open(&client, &serve_html(STATIC_PAGE)).await;
        watch(&client, &watcher, &viewer(name)).await;
        wait_for(&client, &watcher, "window.ch?.readyState === 'open'").await;
        let hold = format!(
            "for (const message of [\
             {{ t: 'k', type: 'down', key: 'Shift', code: 'ShiftLeft', kc: 16, loc: 1 }},\
             {{ t: 'd', x: 50, y: 60, b: {}, button: {button}, c: 1 }}])\
             ch.send(JSON.stringify(message)); true",
            [1, 0, 2][button]
        );
        evaluate(&client, &watcher, &hold).await;
        watchers.push(watcher);
    }
    sleep(Duration::from_millis(300)).await;
    call(&client, "browser::stream::stop", viewer("one")).await;
    wait_for(&client, &id, "heard.join() === 'mouseup0/2'").await;
    call(&client, "browser::stream::stop", viewer("two")).await;
    let all = "heard.join() === 'mouseup0/2,mouseup2/0,keyupShift'";
    wait_for(&client, &id, all).await;

    watch(&client, &watchers[0], &viewer("one")).await;
    let touches = "(async () => {
        const [stream] = streams.values(); const real = chrome.debugger.sendCommand
        const sent = []; const answers = []
        chrome.debugger.sendCommand = (_, method, params) => {
            if (method !== 'Input.dispatchTouchEvent') return Promise.resolve()
            sent.push(params.type)
            return params.type === 'touchMove' ? new Promise((done) => answers.push(done)) : Promise.resolve()
        }
        const touch = (k, x) => stream.control.onmessage({ data: JSON.stringify({ t: 't', k, p: [[1, x, 60]], ts: x }) })
        const turn = () => new Promise((done) => setTimeout(done, 20))
        const is = (what, count) => { if (count !== what) throw new Error(sent.length + ' ' + count + ' ' + what) }
        const moves = () => sent.filter((type) => type === 'touchMove').length
        touch('s', 50)
        for (let i = 1; i <= 40; i++) touch('m', 50 + i)
        is(TOUCH_IN_FLIGHT, moves())
        answers.shift()(); await turn()
        is(TOUCH_IN_FLIGHT + 1, moves())
        stream.control.onclose()
        is('touchCancel', sent.at(-1))
        touch('s', 50)
        const before = sent.length
        for (const answer of answers.splice(0)) answer()
        await turn()
        is(before, sent.length)
        chrome.debugger.sendCommand = real
    })()";
    in_host(&h, touches).await;
    client.shutdown_async().await;
}

/// A new capture whose turn was over does not end the one of the next turn.
#[tokio::test]
async fn a_capture_made_late_leaves_the_next_one_alone() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(ANIMATED_PAGE)).await;
    let watcher = open(&client, &serve_html(STATIC_PAGE)).await;
    let viewer = json!({ "session_id": id, "viewer_id": "v", "scale": 1 });
    watch(&client, &watcher, &viewer).await;
    let late = "(async () => {
        const back = unpad
        let waits = 1500
        unpad = async () => { const ms = waits; waits = 0; await new Promise((done) => setTimeout(done, ms)) }
        const [{ tabId }] = streams.values()
        const { size } = captures.get(tabId)
        const late = regrowCapture(tabId, size)
        await regrowCapture(tabId, size)
        const next = captures.get(tabId)
        await late
        unpad = back
        if (captures.get(tabId) !== next || next.track.readyState !== 'live') throw new Error('ended')
    })()";
    in_host(&h, late).await;
    evaluate(&client, &watcher, "window.frames = 0; true").await;
    wait_for(&client, &watcher, "window.frames > 5").await;
    client.shutdown_async().await;
}

/// A stream that ends before its viewer has the offer is none: the viewer
/// hears so, and the tab counts nobody.
#[tokio::test]
async fn a_stream_that_ends_while_it_opens_is_refused() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(STATIC_PAGE)).await;
    let viewer = json!({ "session_id": id, "viewer_id": "v", "scale": 1 });
    call(&client, "browser::stream::start", viewer.clone()).await;
    let ends = "(() => { const open = iiiLive.open; iiiLive.open = async (wish) => {
        iiiLive.open = open
        const offer = await open(wish)
        closeStream(wish.stream_id, 'staged')
        await new Promise((done) => setTimeout(done, 300))
        return offer } })()";
    in_host(&h, ends).await;
    let refused = try_call(&client, "browser::stream::start", viewer.clone()).await;
    assert!(refused.expect_err("it ended").contains("ended while"));
    let renewed = call(&client, "browser::stream::renew", viewer.clone()).await;
    assert_eq!(renewed["alive"], false, "{renewed}");
    let offer = call(&client, "browser::stream::start", viewer).await;
    assert!(offer["sdp"].is_string(), "{offer}");
    client.shutdown_async().await;
}

/// A page watched on the phone and on the computer: both have video, of one
/// capture, whenever the second comes (at the same moment, or as the capture
/// is changed for a larger one) and however often it leaves and comes back.
/// The page has the size that was asked for last, and a change of it brings
/// both the density of the sharper one.
#[tokio::test]
async fn two_viewers_of_a_tab_both_have_video() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(ANIMATED_PAGE)).await;
    let phone = open(&client, &serve_html(STATIC_PAGE)).await;
    let computer = open(&client, &serve_html(STATIC_PAGE)).await;
    let on_phone = json!({ "session_id": id, "viewer_id": "phone", "scale": 2 });
    let on_computer = json!({ "session_id": id, "viewer_id": "computer", "scale": 1 });
    let size = async |width: u32, height: u32, mobile: bool| {
        let size = json!({
            "session_id": id, "width": width, "height": height, "mobile": mobile, "fit": true
        });
        call(&client, "browser::resize", size).await
    };
    let moves = async |watcher: &str| {
        evaluate(&client, watcher, "window.frames = 0; true").await;
        wait_for(&client, watcher, "window.frames > 3").await;
    };
    size(412, 760, true).await;

    // At the same moment.
    tokio::join!(
        watch(&client, &phone, &on_phone),
        watch(&client, &computer, &on_computer),
    );
    tokio::join!(moves(&phone), moves(&computer));

    // One stops and starts again at once, while the other goes on.
    for wait in [0, 20, 45] {
        call(&client, "browser::stream::stop", on_computer.clone()).await;
        sleep(Duration::from_millis(wait)).await;
        evaluate(&client, &computer, "pc.close(); window.frames = 0; true").await;
        watch(&client, &computer, &on_computer).await;
        moves(&phone).await;
    }

    // One starts while the capture is changed for one that has the other's
    // new size.
    call(&client, "browser::stream::stop", on_computer.clone()).await;
    evaluate(&client, &computer, "pc.close(); window.frames = 0; true").await;
    tokio::join!(
        size(1500, 1100, false),
        watch(&client, &computer, &on_computer),
    );
    tokio::join!(moves(&phone), moves(&computer));
    for watcher in [&phone, &computer] {
        wait_for(&client, watcher, "window.wide === 3000").await;
    }

    // The phone is used again: the page is its size, for both.
    size(412, 760, true).await;
    for watcher in [&phone, &computer] {
        wait_for(&client, watcher, "window.wide === 824").await;
    }
    client.shutdown_async().await;
}

/// A viewer sends its size and starts its stream at once, and a phone unfolds
/// in the middle of a video: what `stream::start` answers, the `size` message
/// and the frames all say the size the page has then, whether it moves or
/// rests. Viewers refuse frames of another shape.
#[tokio::test]
async fn a_video_has_the_size_of_its_page_whenever_that_changes() {
    let Some(h) = boot("  max_sessions: 2\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let watcher = open(&client, &serve_html(STATIC_PAGE)).await;
    const PHONE: (u32, u32) = (376, 755);
    const OPEN: (u32, u32) = (996, 700);
    let size = async |id: &str, (width, height): (u32, u32)| {
        let size = json!({ "session_id": id, "width": width, "height": height, "fit": true });
        call(&client, "browser::resize", size).await
    };
    let start = async |id: &str| {
        let viewer = json!({
            "session_id": id, "viewer_id": "v", "scale": 1,
            "screen_width": 1600, "screen_height": 1000,
        });
        call(&client, "browser::stream::start", viewer).await
    };
    let shown = async |(width, height): (u32, u32)| {
        // Sides of a frame are even.
        let (wide, high) = (width.div_ceil(2) * 2, height.div_ceil(2) * 2);
        let told = format!(
            "said.findLast((m) => m.t === 'size')?.w === {width} && window.wide === {wide} && window.high === {high}"
        );
        // Well under the time after which a stream looks after its shape.
        let deadline = Instant::now() + Duration::from_secs(3);
        while evaluate(&client, &watcher, &told).await != true {
            let now = evaluate(
                &client,
                &watcher,
                "JSON.stringify([said.filter((m) => m.t === 'size'), window.wide, window.high])",
            )
            .await;
            assert!(Instant::now() < deadline, "not {width}x{height}: {now}");
            sleep(Duration::from_millis(50)).await;
        }
    };
    let see = async |id: &str, offer: &Value, (width, height): (u32, u32)| {
        let says = [&offer["width"], &offer["height"]].map(|side| side.as_u64().unwrap() as u32);
        assert_eq!(says, [width, height], "the answer of start");
        let frames = [&offer["frame_width"], &offer["frame_height"]];
        let frames = frames.map(|side| side.as_u64().unwrap() as u32);
        let even = [width.div_ceil(2) * 2, height.div_ceil(2) * 2];
        assert_eq!(frames, even, "the answer of start");
        let sdp = evaluate(&client, &watcher, &format!("{VIEWER}({})", offer["sdp"])).await;
        let answer = json!({ "session_id": id, "viewer_id": "v", "sdp": sdp });
        call(&client, "browser::stream::answer", answer).await;
        shown((width, height)).await;
    };
    let stop = async |id: &str| {
        let viewer = json!({ "session_id": id, "viewer_id": "v" });
        call(&client, "browser::stream::stop", viewer).await;
        evaluate(&client, &watcher, "pc.close(); wide = high = 0; true").await;
    };

    for page in [ANIMATED_PAGE, STATIC_PAGE] {
        let url = serve_html(page);
        let id = open(&client, &url).await;
        size(&id, PHONE).await;
        // At once, the resize first and then the start.
        for to in [OPEN, PHONE] {
            let (_, offer) = tokio::join!(size(&id, to), start(&id));
            see(&id, &offer, to).await;
            stop(&id).await;
        }
        for to in [OPEN, PHONE] {
            let (offer, _) = tokio::join!(start(&id), async {
                sleep(Duration::from_millis(15)).await;
                size(&id, to).await
            });
            // The resize may land once the start has answered.
            let says = offer["width"].as_u64().unwrap() as u32;
            assert!([PHONE.0, OPEN.0].contains(&says), "{says}");
            let sdp = evaluate(&client, &watcher, &format!("{VIEWER}({})", offer["sdp"])).await;
            let answer = json!({ "session_id": id, "viewer_id": "v", "sdp": sdp });
            call(&client, "browser::stream::answer", answer).await;
            shown(to).await;
            stop(&id).await;
        }

        // During a stream: both ways, and several in a row.
        let offer = start(&id).await;
        see(&id, &offer, PHONE).await;
        for to in [OPEN, PHONE, OPEN] {
            size(&id, to).await;
            shown(to).await;
        }
        for to in [(700, 700), PHONE, (820, 640), OPEN, PHONE] {
            size(&id, to).await;
        }
        shown(PHONE).await;
        // Whatever cuts its frames, a stream finds out and has them whole. That may be a
        // moment later, before anybody saw them: it has its turn once the viewer did (a
        // tab with a job isn't looked after). A picture asked for right after another
        // isn't made, so until one was.
        let cut = "(async () => { const [{ tabId, track }] = captures.values();\
            await onTab(tabId, async () => {\
                await track.applyConstraints({ width: 300, height: 700 });\
                while (!(await askFrame(track)));\
                tabJobs.set(tabId, new Promise((seen) => {\
                    globalThis.goOn = () => { tabJobs.delete(tabId); seen() } })) }) })()";
        in_host(&h, cut).await;
        wait_for(&client, &watcher, "window.wide === 300").await;
        in_host(&h, "goOn()").await;
        shown(PHONE).await;
        // And over another page.
        call(
            &client,
            "browser::navigate",
            json!({ "session_id": id, "url": serve_html(page) }),
        )
        .await;
        size(&id, OPEN).await;
        shown(OPEN).await;
        stop(&id).await;

        // Asleep: a third tab takes its place for a moment.
        evaluate(&client, &watcher, "true").await;
        let third = open(&client, &serve_html(STATIC_PAGE)).await;
        call(
            &client,
            "browser::sessions::stop",
            json!({ "session_id": third }),
        )
        .await;
        let (_, offer) = tokio::join!(size(&id, PHONE), start(&id));
        see(&id, &offer, PHONE).await;
        stop(&id).await;
        call(
            &client,
            "browser::sessions::stop",
            json!({ "session_id": id }),
        )
        .await;
    }
    client.shutdown_async().await;
}

/// A capture whose frames never have the shape of their page is made anew
/// three times, later each time, and then left alone until the page has
/// another size: each time stops the picture for a moment.
#[tokio::test]
async fn a_capture_that_never_fits_is_not_made_again_for_ever() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(ANIMATED_PAGE)).await;
    let watcher = open(&client, &serve_html(STATIC_PAGE)).await;
    let viewer = json!({ "session_id": id, "viewer_id": "v", "scale": 1 });
    watch(&client, &watcher, &viewer).await;
    let stage = "(() => {
        const clock = performance.now.bind(performance)
        const regrow = regrowCapture
        window.ahead = window.made = 0
        performance.now = () => clock() + ahead
        regrowCapture = (...args) => (made++, regrow(...args))
        sameShape = () => false
    })()";
    in_host(&h, stage).await;
    let made = async |times: u32, after: Duration| {
        sleep(after).await;
        in_host(&h, &format!("if (made !== {times}) throw new Error(made)")).await;
        let renewed = call(&client, "browser::stream::renew", viewer.clone()).await;
        assert_eq!(renewed["alive"], true);
    };
    made(1, Duration::from_millis(4500)).await;
    made(1, Duration::from_millis(3500)).await;
    for (ahead, times) in [(10_000, 2), (60_000, 3), (600_000, 3), (600_000, 3)] {
        in_host(&h, &format!("ahead += {ahead}")).await;
        made(times, Duration::from_millis(2500)).await;
    }
    let size = json!({ "session_id": id, "width": 700, "height": 500 });
    call(&client, "browser::resize", size).await;
    made(4, Duration::from_millis(4500)).await;
    client.shutdown_async().await;
}

/// Chromium captures a tab once at a time and lets go of a capture a moment
/// after its end: a stream started in that moment waits for it.
#[tokio::test]
async fn a_stream_waits_for_the_tabs_last_capture_to_let_go() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(ANIMATED_PAGE)).await;
    let other = open(&client, &serve_html(STATIC_PAGE)).await;
    // Starts the browser's host page, over another tab.
    let viewer = json!({ "session_id": other, "viewer_id": "first", "scale": 1 });
    call(&client, "browser::stream::start", viewer).await;
    let url = evaluate(&client, &id, "location.href").await;
    let hold = format!(
        "(async () => {{
            const targets = await chrome.debugger.getTargets()
            const {{ tabId }} = targets.find((target) => target.url === {url})
            const media = await captureOnce(tabId, {{ width: 400, height: 400 }}, 30)
            setTimeout(() => media.getTracks().forEach((track) => track.stop()), 700)
        }})()"
    );
    in_host(&h, &hold).await;
    let viewer = json!({ "session_id": id, "viewer_id": "second", "scale": 1 });
    let offer = call(&client, "browser::stream::start", viewer).await;
    assert!(offer["sdp"].is_string(), "{offer}");
    client.shutdown_async().await;
}

/// A viewer without H.264 answers with VP8 alone, which has no line of
/// parameters in the answer: its first picture is the page at its full size
/// all the same, not the 300 kbit/s WebRTC starts from.
#[tokio::test]
async fn a_viewer_of_vp8_alone_starts_with_the_whole_picture() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(TEXT_PAGE)).await;
    call(
        &client,
        "browser::resize",
        json!({ "session_id": id, "width": 412, "height": 760, "mobile": true, "fit": true }),
    )
    .await;
    let watcher = open(&client, &serve_html(STATIC_PAGE)).await;
    let viewer = json!({ "session_id": id, "viewer_id": "vp8", "scale": 2 });
    let offer = call(&client, "browser::stream::start", viewer).await;
    let answer = format!("{VIEWER}({}, 'video/VP8')", offer["sdp"]);
    let answer = evaluate(&client, &watcher, &answer).await;
    assert!(!answer.to_string().contains("H264"), "{answer}");
    call(
        &client,
        "browser::stream::answer",
        json!({ "session_id": id, "viewer_id": "vp8", "sdp": answer }),
    )
    .await;
    wait_for(&client, &watcher, "window.frames > 0").await;
    assert_eq!(
        evaluate(&client, &watcher, "window.first").await,
        json!([824, 1520])
    );
    client.shutdown_async().await;
}

/// What cannot answer does not hold a stream back: neither a page whose
/// script never ends for a while, nor a host that hangs, which is replaced
/// (and the streams it sent are told as gone).
#[tokio::test]
async fn a_stream_starts_over_a_page_or_a_host_that_hangs() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(ANIMATED_PAGE)).await;
    let viewer = |viewer: &str| json!({ "session_id": id, "viewer_id": viewer, "scale": 1 });
    // The browser's host page is there from here on.
    call(&client, "browser::stream::start", viewer("first")).await;
    let renewed = call(&client, "browser::stream::renew", viewer("first")).await;
    assert_eq!(renewed["alive"], true);

    let busy = "setTimeout(() => { const t = Date.now(); while (Date.now() - t < 8000); }, 0)";
    evaluate(&client, &id, busy).await;
    sleep(Duration::from_millis(200)).await;
    let began = Instant::now();
    call(&client, "browser::stream::start", viewer("second")).await;
    let took = began.elapsed();
    assert!(took < Duration::from_secs(4), "the page held it {took:?}");

    let hung = open_pages(&h).await;
    let hung = hung.iter().find(|page| is_live_host(page)).expect("a host");
    let url = hung["webSocketDebuggerUrl"].as_str().expect("a debugger");
    let (mut debugger, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("a debugger");
    let forever = json!({
        "id": 1, "method": "Runtime.evaluate", "params": { "expression": "for (;;) {}" }
    });
    futures::SinkExt::send(&mut debugger, forever.to_string().into())
        .await
        .expect("sent");
    let began = Instant::now();
    let offer = call(&client, "browser::stream::start", viewer("third")).await;
    let took = began.elapsed();
    assert!(
        offer["sdp"]
            .as_str()
            .is_some_and(|sdp| sdp.starts_with("v=0"))
    );
    assert!(took < Duration::from_secs(8), "the host held it {took:?}");
    let renewed = call(&client, "browser::stream::renew", viewer("first")).await;
    assert_eq!(renewed["alive"], false, "its host is gone");
    let renewed = call(&client, "browser::stream::renew", viewer("third")).await;
    assert_eq!(renewed["alive"], true);
    let hosts = open_pages(&h).await;
    let hosts: Vec<_> = hosts.iter().filter(|page| is_live_host(page)).collect();
    assert_eq!(hosts.len(), 1, "{hosts:?}");
    assert_ne!(hosts[0]["id"], hung["id"]);
    client.shutdown_async().await;
}

/// A recording has the density its page is watched at when it begins, by video
/// as by pictures, and keeps it to the end: neither a viewer that leaves nor
/// one whose network only takes light pictures makes it small or blurred.
#[tokio::test]
async fn a_recording_stays_sharp_whoever_leaves_and_however_slow_they_are() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    if required::required(which::which("ffmpeg").ok(), "ffmpeg").is_none() {
        eprintln!("skipping: no ffmpeg");
        return;
    }
    let client = connect(&h).await;
    let id = open(&client, &serve_html(TEXT_PAGE)).await;
    call(
        &client,
        "browser::resize",
        json!({ "session_id": id, "width": 412, "height": 760, "mobile": true, "fit": true }),
    )
    .await;
    let session = json!({ "session_id": id });
    let viewer = |name: &str| json!({ "session_id": id, "viewer_id": name, "scale": 2 });
    let shown = async || {
        // Nothing to read in the moment a screencast starts.
        loop {
            let frame = call(&client, "browser::frame", session.clone()).await;
            if let Some(picture) = frame["frame"].as_str() {
                return image_size(picture);
            }
            sleep(Duration::from_millis(50)).await;
        }
    };
    let record = async || {
        let info = call(&client, "browser::recording::start", session.clone()).await;
        (info["width"].clone(), info["height"].clone())
    };
    let sharp = (json!(824), json!(1520));
    // A picture is always on its way, also when the density changes.
    evaluate(
        &client,
        &id,
        "(function f() { n.textContent = performance.now(); requestAnimationFrame(f) })()",
    )
    .await;

    call(&client, "browser::stream::start", viewer("video")).await;
    assert_eq!(record().await, sharp, "watched by video");
    call(&client, "browser::stream::stop", viewer("video")).await;
    sleep(Duration::from_millis(1000)).await;
    assert_eq!(shown().await, (824, 1520), "its viewer left");
    call(&client, "browser::recording::stop", session.clone()).await;

    // A viewer whose pictures come through one at a time, slowly, gets light
    // ones.
    call(&client, "browser::screencast::start", viewer("slow")).await;
    let link = tokio::sync::Mutex::new(());
    let puller = async || {
        let mut pull = viewer("slow");
        pull["wait_ms"] = json!(2_000);
        loop {
            let picture = call(&client, "browser::frame", pull.clone()).await;
            if picture["frame"].is_string() {
                let _through = link.lock().await;
                pull["since_frame"] = picture["frame_seq"].clone();
                sleep(Duration::from_millis(150)).await;
            }
            call(&client, "browser::screencast::start", viewer("slow")).await;
        }
    };
    let recorded = async {
        for _ in 0..3 {
            let deadline = Instant::now() + Duration::from_secs(20);
            while shown().await != (412, 760) {
                assert!(Instant::now() < deadline, "its pictures never went light");
                sleep(Duration::from_millis(100)).await;
            }
            assert_eq!(record().await, sharp, "watched over a slow network");
            for _ in 0..10 {
                assert_eq!(shown().await, (824, 1520), "the recording's own density");
                sleep(Duration::from_millis(100)).await;
            }
            call(&client, "browser::recording::stop", session.clone()).await;
        }
    };
    tokio::select! {
        () = puller() => {}
        () = puller() => {}
        () = recorded => {}
    }
    call(&client, "browser::screencast::stop", viewer("slow")).await;

    // Nobody: the page's own size, as ever.
    assert_eq!(record().await, (json!(412), json!(760)));
    call(&client, "browser::recording::stop", session.clone()).await;
    client.shutdown_async().await;
}

/// A Chromium that closed with a window open (the live view's host is always
/// one) does not open it again at its next launch, next to the worker's own.
#[tokio::test]
async fn a_browser_does_not_reopen_the_windows_of_its_last_run() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let mut counts = Vec::new();
    for launch in 0..3 {
        let id = open(&client, &serve_html(ANIMATED_PAGE)).await;
        let viewer = json!({ "session_id": id, "viewer_id": "windows" });
        call(&client, "browser::stream::start", viewer).await;
        sleep(Duration::from_millis(1500)).await;
        let pages = open_pages(&h).await;
        assert!(pages.iter().any(is_live_host), "launch {launch}: {pages:?}");
        counts.push(pages.len());
        // The last tab: the browser closes with it.
        call(
            &client,
            "browser::sessions::stop",
            json!({ "session_id": id }),
        )
        .await;
        sleep(Duration::from_millis(1500)).await;
    }
    assert!(
        counts.iter().all(|count| *count == counts[0]),
        "windows of earlier runs came back: {counts:?}"
    );
    client.shutdown_async().await;
}
