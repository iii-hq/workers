//! A worker that is killed runs no clean-up of its own. Its background jobs end
//! all the same, and nothing else does.
//!
//! The real worker runs here against an engine in this test. Every process that is
//! looked at or signalled was started by the test.
#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::collections::HashMap;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use ide::config::ShellConfig;
use iii_processes::{group_members, process_group, start_token};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

const WITHIN: Duration = Duration::from_secs(30);

/// A process that a job started, told from a later one with its number.
struct Seen {
    pid: u32,
    start: u64,
}

impl Seen {
    /// Waits until a job has written its process number to `file`.
    async fn in_file(file: &Path) -> Self {
        let pid = until("a job writes its number", || {
            let written = std::fs::read_to_string(file).ok()?;
            written.strip_suffix('\n')?.parse().ok()
        })
        .await;
        let start = start_token(pid).expect("the process runs");
        Self { pid, start }
    }

    /// One that ended and waits for its parent doesn't run.
    fn runs(&self) -> bool {
        start_token(self.pid) == Some(self.start)
            && process_group(self.pid).is_some_and(|group| group_members(group).contains(&self.pid))
    }
}

impl Drop for Seen {
    fn drop(&mut self) {
        if self.runs() {
            // SAFETY: it is still the process this test had started.
            unsafe { libc::kill(self.pid as libc::pid_t, libc::SIGKILL) };
        }
    }
}

async fn until<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let found = tokio::time::timeout(WITHIN, async {
        loop {
            if let Some(found) = look() {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    found
        .await
        .unwrap_or_else(|_| panic!("not in time: {what}"))
}

type Answers = Arc<Mutex<HashMap<String, oneshot::Sender<Value>>>>;

/// A real worker, in a folder of its own.
struct Worker {
    process: Child,
    dir: tempfile::TempDir,
    calls: mpsc::UnboundedSender<Value>,
    answers: Answers,
}

impl Worker {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (calls, to_worker) = mpsc::unbounded_channel();
        let (ready, mut is_ready) = watch::channel(false);
        let answers = Answers::default();
        tokio::spawn(engine(listener, to_worker, ready, answers.clone()));

        let dir = tempfile::tempdir().unwrap();
        let process = Command::new(env!("CARGO_BIN_EXE_ide"))
            .args(["--url", &url])
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env_remove("III_COMPOSE_DIR")
            .stdout(std::fs::File::create(dir.path().join("log")).unwrap())
            .stderr(std::fs::File::create(dir.path().join("errors")).unwrap())
            // As Compose starts it.
            .process_group(0)
            .spawn()
            .expect("start the worker");
        let worker = Self {
            process,
            dir,
            calls,
            answers,
        };
        let started = tokio::time::timeout(WITHIN, is_ready.wait_for(|ready| *ready)).await;
        assert!(
            matches!(started, Ok(Ok(_))),
            "the worker doesn't register its functions: {}",
            std::fs::read_to_string(worker.file("log")).unwrap_or_default()
        );
        worker
    }

    async fn call(&self, function_id: &str, data: Value) -> Value {
        let id = uuid::Uuid::new_v4().to_string();
        let (answer, answered) = oneshot::channel();
        self.answers.lock().unwrap().insert(id.clone(), answer);
        let call = json!({
            "type": "invokefunction",
            "invocation_id": id,
            "function_id": function_id,
            "data": data,
        });
        self.calls.send(call).unwrap();
        let answer = tokio::time::timeout(WITHIN, answered).await;
        let answer = answer.expect("the worker answers").unwrap();
        assert!(answer["error"].is_null(), "{function_id}: {answer}");
        answer["result"].clone()
    }

    /// Starts `script` as a background job, with the worker's folder as `$1`.
    async fn job(&self, script: &str) -> String {
        self.job_of(None, script).await
    }

    /// [`Self::job`], owned by a harness session.
    async fn job_of(&self, session: Option<&str>, script: &str) -> String {
        let args = json!(["-c", script, "sh", self.dir.path()]);
        let job = json!({ "command": "sh", "args": args, "session_id": session });
        let started = self.call("shell::exec_bg", job).await;
        started["job_id"].as_str().unwrap().to_string()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// SIGKILL to its whole group, as Compose does it in the end.
    fn kill(&mut self) {
        // SAFETY: the worker is this test's own child and not waited for yet.
        unsafe { libc::kill(-(self.process.id() as libc::pid_t), libc::SIGKILL) };
        self.process.wait().unwrap();
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Ok(None) = self.process.try_wait() {
            self.kill();
        }
    }
}

/// As much of an engine as the worker needs: it has the worker's settings, and
/// passes the test's calls on.
async fn engine(
    listener: tokio::net::TcpListener,
    mut to_worker: mpsc::UnboundedReceiver<Value>,
    ready: watch::Sender<bool>,
    answers: Answers,
) {
    // The worker opens three: one only to look whether anybody listens, one for its
    // telemetry, and its own.
    let mut socket = loop {
        let (stream, _) = listener.accept().await.unwrap();
        let mut path = String::new();
        #[allow(clippy::result_large_err)]
        let look = |request: &Request, response: Response| {
            path = request.uri().path().to_string();
            Ok(response)
        };
        let Ok(mut socket) = tokio_tungstenite::accept_hdr_async(stream, look).await else {
            continue;
        };
        if path != "/otel" {
            break socket;
        }
        tokio::spawn(async move { while let Some(Ok(_)) = socket.next().await {} });
    };
    let text = |frame: Value| Message::Text(frame.to_string().into());
    let hello = json!({
        "type": "workerregistered",
        "worker_id": "test",
        "features": ["observe.v1", "observe.v2"],
    });
    socket.send(text(hello)).await.unwrap();
    loop {
        let message = tokio::select! {
            Some(call) = to_worker.recv() => {
                socket.send(text(call)).await.unwrap();
                continue;
            }
            message = socket.next() => message,
        };
        // The worker was killed.
        let Some(Ok(message)) = message else { return };
        let Message::Text(frame) = message else {
            continue;
        };
        let frame: Value = serde_json::from_str(&frame).unwrap();
        match frame["type"].as_str() {
            // Registered after `shell::exec_bg`: jobs can start.
            Some("registerfunction") if frame["id"] == "shell::on-job-finished" => {
                ready.send_replace(true);
            }
            Some("invocationresult") => {
                let id = frame["invocation_id"].as_str().unwrap_or_default();
                if let Some(answer) = answers.lock().unwrap().remove(id) {
                    let _ = answer.send(frame);
                }
            }
            Some("invokefunction") if frame["invocation_id"].is_string() => {
                let result = match frame["function_id"].as_str() {
                    Some("configuration::get") if frame["data"]["id"] == "ide" => {
                        json!({ "value": ShellConfig::seed_default().to_json() })
                    }
                    Some("configuration::get") => json!({ "value": null }),
                    _ => json!({}),
                };
                let answer = json!({
                    "type": "invocationresult",
                    "invocation_id": frame["invocation_id"],
                    "function_id": frame["function_id"],
                    "result": result,
                });
                socket.send(text(answer)).await.unwrap();
            }
            _ => {}
        }
    }
}

/// A shell that waits for what it started, as `sh -c 'build && serve'` does.
const RUNNING: &str = r#"sleep 300 & echo $! >"$1/member"; echo $$ >"$1/leader"; wait"#;
/// The command ends, and leaves a server behind.
const LEFT: &str = r#"sleep 300 >/dev/null 2>&1 & echo $! >"$1/left""#;
/// The same for an agent, whose job's command the worker then keeps un-reaped.
const LEFT_BY_AN_AGENT: &str = r#"sleep 300 >/dev/null 2>&1 & echo $! >"$1/agents""#;

#[tokio::test(flavor = "multi_thread")]
async fn a_killed_workers_jobs_end_and_nothing_else_does() {
    let (mut killed, other) = tokio::join!(Worker::start(), Worker::start());
    killed.job(RUNNING).await;
    other.job(RUNNING).await;
    let over = [
        killed.job(LEFT).await,
        killed.job_of(Some("a"), LEFT_BY_AN_AGENT).await,
    ];
    let leader = Seen::in_file(&killed.file("leader")).await;
    let member = Seen::in_file(&killed.file("member")).await;
    let left = Seen::in_file(&killed.file("left")).await;
    let agents = Seen::in_file(&killed.file("agents")).await;
    let others = Seen::in_file(&other.file("leader")).await;
    let others_member = Seen::in_file(&other.file("member")).await;
    tokio::time::timeout(WITHIN, async {
        for over in over {
            while killed
                .call("shell::status", json!({ "job_id": over }))
                .await["job"]["status"]
                != "finished"
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    })
    .await
    .expect("the jobs that left a server are over");
    assert!(leader.runs() && member.runs());

    killed.kill();

    until(
        "the killed worker's job ends, with all of its group",
        || (!leader.runs() && !member.runs()).then_some(()),
    )
    .await;
    // Whoever ended the job had its time.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        left.runs() && agents.runs(),
        "a server whose job was over is nobody's to end"
    );
    assert!(
        others.runs() && others_member.runs(),
        "another worker's job"
    );
    let said = until("the job it ended is named", || {
        let said = std::fs::read_to_string(killed.file("errors")).ok()?;
        (said.contains("ide job-guard:") && said.ends_with('\n')).then_some(said)
    })
    .await;
    assert_eq!(said.matches("ide job-guard:").count(), 1, "{said}");
    assert!(said.contains(&format!("process {} ", leader.pid)), "{said}");
}
