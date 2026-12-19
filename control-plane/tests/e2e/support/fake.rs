//! The `fake_provider` example of `iii-activity` as a process of its own
//! (`E2E_BIN_DIR/fake_provider`), driven over stdin.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

pub struct FakeProcess {
    child: Child,
    stdin: ChildStdin,
    lines: tokio::io::Lines<BufReader<ChildStdout>>,
    pub instance_id: String,
}

impl FakeProcess {
    /// Starts provider `provider` with `count` running activities and waits
    /// until it says it is registered.
    pub async fn start(bin_dir: &Path, url: &str, provider: &str, count: usize) -> Self {
        let mut child = Command::new(bin_dir.join("fake_provider"))
            .args([
                "--url",
                url,
                "--provider",
                provider,
                "--count",
                &count.to_string(),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("fake_provider starts");
        let stdin = child.stdin.take().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let ready = tokio::time::timeout(Duration::from_secs(60), lines.next_line())
            .await
            .expect("fake_provider registers in time")
            .expect("fake_provider output")
            .expect("fake_provider says ready");
        let instance_id = ready
            .strip_prefix(&format!("ready {provider} "))
            .unwrap_or_else(|| panic!("unexpected first line {ready:?}"))
            .to_owned();
        Self {
            child,
            stdin,
            lines,
            instance_id,
        }
    }

    /// One command line; the one-line reply, split into words.
    pub async fn command(&mut self, line: &str) -> Vec<String> {
        self.stdin
            .write_all(format!("{line}\n").as_bytes())
            .await
            .unwrap();
        let reply = tokio::time::timeout(Duration::from_secs(30), self.lines.next_line())
            .await
            .unwrap_or_else(|_| panic!("fake_provider did not answer {line:?}"))
            .unwrap()
            .unwrap_or_else(|| panic!("fake_provider closed on {line:?}"));
        assert!(!reply.starts_with("error"), "{line:?} -> {reply}");
        reply.split_whitespace().map(str::to_owned).collect()
    }

    /// Touches the activity at position `index`; the id and the stamped instant.
    pub async fn update(&mut self, index: usize) -> (String, i64) {
        let reply = self.command(&format!("update {index}")).await;
        (reply[1].clone(), reply[2].parse().unwrap())
    }

    pub async fn finish(&mut self, external_id: &str) {
        self.command(&format!("finish {external_id}")).await;
    }

    pub async fn add(&mut self, n: usize) -> Vec<String> {
        self.command(&format!("add {n}")).await[1..].to_vec()
    }

    pub async fn ids(&mut self) -> Vec<String> {
        self.command("list").await[1..].to_vec()
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    pub async fn stop(mut self) {
        let _ = self.stdin.write_all(b"quit\n").await;
        let _ = tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await;
    }
}
