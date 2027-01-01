//! What comes from a repository goes to who asked and nowhere else. The real
//! `github` binary runs over a fake `gh` against a loopback engine that keeps
//! every byte the worker sends it, on every connection (the bus, the
//! telemetry), and its log at debug. The words of a pull request, its code and
//! its artifacts may be only in the answers.

#![cfg(unix)]

use serde_json::{Value, json};

#[path = "support/loopback.rs"]
mod loopback;
use loopback::{Engine, worker};

fn holds(bytes: &[u8], words: &str) -> bool {
    bytes.windows(words.len()).any(|w| w == words.as_bytes())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_a_repository_holds_is_in_the_answers_and_nowhere_else() {
    let engine = Engine::start().await;
    let folder = tempfile::tempdir().unwrap();
    let path = |name: &str| folder.path().join(name);
    // Asked to keep payloads and to log more: neither may bring them back.
    let env = [("III_DISABLE_TRACE_PAYLOADS", "0"), ("RUST_LOG", "debug")];
    let mut worker = worker(&engine, folder.path(), json!({}), &env);

    let shop = |more: Value| {
        let mut data = json!({ "repo": "acme/shop", "number": 482 });
        data.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        data
    };
    const COMMENT: &str = "The page does not wait for it";
    const CODE: &str = "if (n === pauses.length) break";
    const REPORT: &str = "Recorded on staging";
    const LOG: &str = "the warehouse answered 504 five times";
    const MINE: &str = "Seen, and only by the two of us.";
    for (function, data, words) in [
        ("github::item", shop(json!({})), COMMENT),
        ("github::pr::files", shop(json!({ "patches": true })), CODE),
        (
            "github::pr::artifact",
            shop(json!({ "artifact": 1 })),
            REPORT,
        ),
        (
            "github::items::report",
            json!({ "id": "pull_request:github.com/acme/shop#482", "report": "1" }),
            REPORT,
        ),
        (
            "github::run::failed-log",
            json!({ "repo": "acme/shop", "run_id": 482001 }),
            LOG,
        ),
        // What a person writes.
        ("github::issue::comment", shop(json!({ "body": MINE })), ""),
        ("github::item", shop(json!({ "fresh": true })), MINE),
    ] {
        let answer = engine.call(function, data).await.to_string();
        assert!(answer.contains(words), "{function}: {answer}");
    }

    worker.stop().await;
    let wire = std::mem::take(&mut *engine.wire.lock().unwrap());
    for function in ["github::item", "github::pr::files"] {
        let span = format!("execute {function}");
        assert!(
            wire.iter()
                .any(|(path, bytes)| path == "/otel" && holds(bytes, &span)),
            "the trace of {function} never arrived: nothing was checked"
        );
    }
    let logged = std::fs::read(path("log")).unwrap();
    assert!(
        holds(&logged, "github worker ready"),
        "the log was not kept"
    );
    for words in [COMMENT, CODE, REPORT, LOG, MINE] {
        for (path, bytes) in &wire {
            assert!(
                !holds(bytes, words),
                "{words:?} went to {path}: {}",
                String::from_utf8_lossy(bytes)
            );
        }
        assert!(!holds(&logged, words), "{words:?} is in the log");
    }
}
