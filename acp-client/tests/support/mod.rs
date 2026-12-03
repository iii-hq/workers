#![allow(dead_code)]

use std::future::Future;
use std::time::{Duration, Instant};

/// Polls `check` every 10 ms for 5 s, then panics with `what`. Copied from
/// `mcp-client/tests/support/mod.rs`.
pub async fn eventually<F, Fut>(what: &str, check: F)
where
    F: Fn() -> Fut,
    Fut: Future<Output = bool>,
{
    let deadline = Instant::now() + Duration::from_secs(5);
    while !check().await {
        assert!(Instant::now() < deadline, "timed out waiting: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The one module that names the fake ACP agent.
#[cfg(feature = "test-fixtures")]
pub mod fake_agent {
    use std::path::PathBuf;

    use serde_json::{Value, json};

    pub const BIN: &str = env!("CARGO_BIN_EXE_fake-acp-agent");

    /// A folder with the agent's script and the log of every frame it received.
    pub struct Scripted {
        pub dir: tempfile::TempDir,
    }

    impl Scripted {
        pub fn new(script: Value) -> Scripted {
            let scripted = Scripted {
                dir: tempfile::tempdir().unwrap(),
            };
            scripted.rewrite(script);
            scripted
        }

        /// Read by the next process the agent starts, never by a running one.
        pub fn rewrite(&self, script: Value) {
            std::fs::write(self.script_path(), script.to_string()).unwrap();
        }

        pub fn script_path(&self) -> PathBuf {
            self.dir.path().join("script.json")
        }

        pub fn log_path(&self) -> PathBuf {
            self.dir.path().join("log.jsonl")
        }

        /// An `agents` configuration entry that runs this script.
        pub fn entry(&self) -> Value {
            json!({
                "name": "Fake",
                "command": BIN,
                "args": [],
                "env": {
                    "FAKE_ACP_SCRIPT": self.script_path().to_str().unwrap(),
                    "FAKE_ACP_LOG": self.log_path().to_str().unwrap(),
                },
            })
        }

        /// Every frame the agent received so far, in order, across its processes.
        pub fn log(&self) -> Vec<Value> {
            let text = std::fs::read_to_string(self.log_path()).unwrap_or_default();
            // A line still being written has no newline yet; the next poll reads it whole.
            let done = &text[..text.rfind('\n').map_or(0, |end| end + 1)];
            done.lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        }
    }
}
