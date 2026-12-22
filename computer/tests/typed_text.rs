//! What somebody types goes to the desktop and nowhere else. The real
//! `computer` binary runs against a loopback engine that keeps every byte the
//! worker sends it, on every connection (the bus, the telemetry, the streams),
//! its log at debug, and the files it writes. Everything it can tell is
//! observed. After typing secrets in every way it has, none of those bytes may
//! hold one.

#![cfg(unix)]

use std::io::Read;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{Value, json};

#[path = "support/loopback.rs"]
mod loopback;
use loopback::{Engine, FOLDER, desktop};

/// Typed as text, set by `run`, sent as a number, and as single keys. Each is
/// spelled only here.
const TEXT: &str = "hunter2-correct-horse";
const REFUSED: &str = "refuse-battery-staple";
const INPUT: &str = "s3cret-of-the-shelf";
const PIN: u64 = 48_213_377;
const KEY: &str = "Ω";
const SHIFTED: &str = "Ψ";
/// In the address of a desktop.
const PASSWORD: &str = "open-sesame-of-the-desk";
const TOKEN: &str = "tk-0f3a9b-packing";

/// What the worker tells whoever observes it.
const EVENTS: [&str; 5] = [
    "computer::on-session-started",
    "computer::on-session-stopped",
    "computer::on-activity",
    "computer::on-acted",
    "computer::on-session-changed",
];

fn holds(bytes: &[u8], secret: &str) -> bool {
    // As JSON writes a character outside ASCII, too.
    let escaped: String = secret
        .chars()
        .map(|c| {
            if c.is_ascii() {
                c.to_string()
            } else {
                format!("\\u{:04x}", c as u32)
            }
        })
        .collect();
    [secret, escaped.as_str()]
        .iter()
        .any(|s| bytes.windows(s.len()).any(|w| w == s.as_bytes()))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn typed_text_reaches_the_desktop_and_nothing_else() {
    let engine = Engine::start().await;
    let (port, asked) = desktop().await;
    let log = tempfile("log");
    let project = tempfile("project");
    let mut worker = engine.worker(&log, &project).await;
    for (n, id) in EVENTS.iter().enumerate() {
        engine
            .to_worker
            .send(json!({
                "type": "observeradded",
                "function_id": id,
                "revision": 1,
                "observer": {
                    "id": format!("ear-{n}"),
                    "args": {},
                    "filters": {},
                    "target": "test::ear",
                },
            }))
            .unwrap();
    }

    let started = engine
        .call(
            "computer::sessions::start",
            json!({ "endpoint": format!("ws://127.0.0.1:{port}") }),
        )
        .await;
    let remote = started["result"]["session_id"]
        .as_str()
        .unwrap()
        .to_string();
    let started = engine
        .call("computer::sessions::start", json!({ "image": "desktop" }))
        .await;
    let sandbox = started["result"]["session_id"]
        .as_str()
        .unwrap()
        .to_string();

    for session in [&remote, &sandbox] {
        let act = |fields: Value| {
            let mut data = json!({ "session_id": session });
            data.as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            engine.call("computer::act", data)
        };
        let answer = act(json!({ "action": "type", "text": TEXT })).await;
        assert_eq!(
            answer["result"],
            json!({ "ok": true, "detail": format!("type {} chars", TEXT.len()) }),
            "{answer}"
        );
        let answer = act(json!({ "action": "press", "keys": [KEY] })).await;
        assert_eq!(answer["result"]["detail"], "press 1 character", "{answer}");
        let answer = act(json!({ "action": "press", "keys": ["shift", SHIFTED] })).await;
        assert_eq!(answer["result"]["detail"], "press 1 character", "{answer}");
        let answer = act(json!({ "action": "hotkey", "keys": ["ctrl", "c"] })).await;
        assert_eq!(answer["result"]["detail"], "press ctrl+c", "{answer}");
        // A desktop with no accessibility layer refuses these, and says so
        // without the text.
        let answer = act(json!({ "action": "set_value", "ref": "e1", "text": TEXT })).await;
        assert!(answer["error"]["message"].is_string(), "{answer}");
        let answer = act(json!({ "action": "type", "text": PIN })).await;
        assert!(
            answer["error"]["message"]
                .as_str()
                .unwrap()
                .contains("`text` must be a string"),
            "{answer}"
        );
        let answer = act(json!({ "action": "press", "keys": TEXT })).await;
        assert!(answer["error"]["message"].is_string(), "{answer}");
        for inputs in [json!({ "Shelf": INPUT }), json!({ "Shelf": PIN })] {
            let answer = engine
                .call(
                    "computer::run",
                    json!({
                        "session_id": session, "app_name": "Tally",
                        "goal": "the delivery is on the sheet", "inputs": inputs,
                    }),
                )
                .await;
            assert!(answer["error"]["message"].is_string(), "{answer}");
        }
    }
    let refused = engine
        .call(
            "computer::act",
            json!({ "session_id": remote, "action": "type", "text": REFUSED }),
        )
        .await;
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("the desktop refused it"),
        "{refused}"
    );

    // A guest that can't type is left without the text.
    engine.cannot_type.store(true, Ordering::SeqCst);
    let failed = engine
        .call(
            "computer::act",
            json!({ "session_id": sandbox, "action": "type", "text": TEXT }),
        )
        .await;
    assert!(failed["error"]["message"].is_string(), "{failed}");
    let removed = engine.wire.lock().unwrap().iter().any(|(_, bytes)| {
        serde_json::from_slice::<Value>(bytes).is_ok_and(|frame| {
            frame["function_id"] == "sandbox::exec"
                && frame["data"]["cmd"] == "rm"
                && frame["data"]["args"] == json!(["-rf", FOLDER])
        })
    });
    assert!(removed, "the file with the text stayed in the guest");
    engine
        .call("computer::sessions::stop", json!({ "session_id": sandbox }))
        .await;

    // An address with a password and a token: one that answers, one that not.
    let with = |port: u16| format!("ws://mira:{PASSWORD}@127.0.0.1:{port}/ws?token={TOKEN}");
    let started = engine
        .call(
            "computer::sessions::start",
            json!({ "endpoint": with(port) }),
        )
        .await;
    let behind = started["result"]["session_id"].clone();
    assert!(behind.is_string(), "{started}");
    let answer = engine
        .call(
            "computer::act",
            json!({ "session_id": behind, "action": "click", "x": 5, "y": 5 }),
        )
        .await;
    assert_eq!(answer["result"]["ok"], true, "{answer}");
    engine.call("computer::sessions::list", json!({})).await;
    let shut = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    engine
        .call("computer::sessions::stop", json!({ "session_id": behind }))
        .await;
    let refused = engine
        .call(
            "computer::sessions::start",
            json!({ "endpoint": with(shut) }),
        )
        .await;
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains(&format!("127.0.0.1:{shut}")),
        "{refused}"
    );

    // What a person asks of it, and what it answers.
    for (function_id, data) in [
        ("computer::journal::keep", json!({ "picture_days": 3 })),
        (
            "computer::sessions::rename",
            json!({ "session_id": remote, "name": "packing-desk" }),
        ),
        (
            "computer::sessions::hold",
            json!({ "session_id": remote, "seconds": 30, "holder": "phone" }),
        ),
        ("computer::sessions::list", json!({})),
        ("computer::run::status", json!({ "session_id": remote })),
        (
            "computer::act",
            json!({ "session_id": remote, "action": "type", "text": TEXT, "holder": "phone" }),
        ),
    ] {
        let answer = engine.call(function_id, data).await;
        assert!(answer["error"].is_null(), "{function_id}: {answer}");
    }
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    let journal = engine.call("computer::journal::list", json!({})).await;
    let acts = journal["result"]["acts"].as_array().unwrap();
    assert_eq!(acts[0]["action"], "type", "{journal}");
    assert_eq!(acts[0]["characters"], TEXT.len(), "{journal}");
    assert!(acts[0]["changed"] == false, "a still screen: {journal}");
    let picture = engine
        .call(
            "computer::journal::picture",
            json!({ "id": acts[0]["after"]["id"], "offset": 0, "length": 64 }),
        )
        .await;
    assert_eq!(picture["result"]["mime"], "image/jpeg", "{picture}");

    // The test can see: the desktop got the text, the sandbox's stream too.
    assert!(
        asked
            .lock()
            .unwrap()
            .iter()
            .any(|r| r["params"]["text"] == TEXT)
    );
    let stopped = Command::new("kill")
        .args(["-TERM", &worker.0.id().to_string()])
        .status()
        .unwrap();
    assert!(stopped.success());
    tokio::task::spawn_blocking(move || worker.0.wait())
        .await
        .unwrap()
        .unwrap();
    let wire = std::mem::take(&mut *engine.wire.lock().unwrap());
    let streamed: Vec<u8> = wire
        .iter()
        .filter(|(path, _)| path.starts_with("/ws/channels/"))
        .flat_map(|(_, bytes)| bytes.clone())
        .collect();
    for secret in [TEXT, KEY, SHIFTED] {
        assert!(holds(&streamed, secret), "{secret} never reached the guest");
    }
    for id in EVENTS.iter().filter(|id| !id.ends_with("-stopped")) {
        let called = format!("\"function_id\":\"{id}\"");
        assert!(
            wire.iter()
                .any(|(_, bytes)| holds(bytes, "invokefunction") && holds(bytes, &called)),
            "{id} was never called: nothing was checked"
        );
    }
    let spans = wire
        .iter()
        .filter(|(path, bytes)| path == "/otel" && holds(bytes, "execute computer::act"))
        .count();
    assert!(spans > 0, "the trace never arrived: nothing was checked");

    let mut logged = Vec::new();
    std::fs::File::open(&log)
        .unwrap()
        .read_to_end(&mut logged)
        .unwrap();
    std::fs::remove_file(&log).unwrap();
    assert!(holds(&logged, "computer ready"), "the log was not kept");

    let mut written = Vec::new();
    let mut folders = vec![project.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            if entry.path().is_dir() {
                folders.push(entry.path());
            } else {
                written.push((entry.path(), std::fs::read(entry.path()).unwrap()));
            }
        }
    }
    std::fs::remove_dir_all(&project).unwrap();
    let names: Vec<String> = written
        .iter()
        .map(|(p, _)| p.display().to_string())
        .collect();
    assert!(names.iter().any(|n| n.ends_with("acts.jsonl")), "{names:?}");
    assert!(names.iter().any(|n| n.ends_with(".img")), "{names:?}");

    let pin = PIN.to_string();
    for secret in [TEXT, REFUSED, INPUT, &pin, KEY, SHIFTED, PASSWORD, TOKEN] {
        for (path, bytes) in wire
            .iter()
            .filter(|(path, _)| !path.starts_with("/ws/channels/"))
        {
            assert!(
                !holds(bytes, secret),
                "{secret} went to {path}: {}",
                String::from_utf8_lossy(bytes)
            );
        }
        assert!(!holds(&logged, secret), "{secret} is in the log");
        for (path, bytes) in &written {
            assert!(!holds(bytes, secret), "{secret} is in {}", path.display());
        }
    }
}

fn tempfile(what: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("typed-text-{}.{what}", std::process::id()))
}
