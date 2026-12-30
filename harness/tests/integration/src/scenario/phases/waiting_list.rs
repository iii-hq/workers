//! The probe action of INT-089 ([`crate::fixtures::WAITING_LIST_ACTION`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::ensure;
use iii_sdk::protocol::CallRequestWithMetadata;
use iii_sdk::{CallRequest, Capture, RegisterFunction, Source};
use serde_json::{Value, json};

use crate::deadline::Deadline;
use crate::discovery;
use crate::runtime::{RunError, RunErrorKind, RunPhase};
use crate::services::RunServices;

const RANG: &str = "probe::waiting-rang";
const POLL: Duration = Duration::from_millis(50);

pub(super) async fn run(
    services: &RunServices,
    session_id: &str,
    deadline: Deadline,
) -> Result<(), RunError> {
    let chat = Chat {
        services,
        session_id,
        deadline,
        rings: Arc::default(),
    };
    chat.commands().await.map_err(|error| {
        RunError::with_source(
            RunPhase::Await,
            RunErrorKind::Contract,
            "what the chat waits for, with the real shell",
            error,
        )
    })
}

/// A client that shows the list: it reads once, and again only when it rings.
struct Chat<'a> {
    services: &'a RunServices,
    session_id: &'a str,
    deadline: Deadline,
    rings: Arc<AtomicUsize>,
}

impl Chat<'_> {
    async fn commands(&self) -> anyhow::Result<()> {
        let functions = [
            "shell::exec_bg",
            "shell::status",
            "shell::background::list",
            "shell::servers::list",
            "harness::waiting::list",
            "harness::waiting::stop",
        ];
        discovery::wait_for_functions(self.services.client(), &functions, self.deadline).await?;
        // The harness hears of the shell a moment after the engine does.
        self.deadline
            .poll_until("a list with nothing unread", POLL, || async {
                let list = self.list().await?;
                Ok::<_, anyhow::Error>(list["unknown"].is_null().then_some(()))
            })
            .await?;
        self.hear().await?;

        // Each goes on until its file is there, so the first state is always seen.
        let signals = tempfile::tempdir()?;
        let runner = std::env::current_exe()?;
        let runner = runner.to_string_lossy();
        let ends = signals.path().join("ends");
        self.start("ends", &runner, &["wait-for", &ends.to_string_lossy()])
            .await?;
        ensure!(self.names().await? == ["command:ends command running"]);
        std::fs::write(&ends, "")?;
        self.reads_until(&[]).await?;

        self.start("stopped", "sleep", &["300"]).await?;
        ensure!(self.names().await? == ["command:stopped command running"]);
        self.stop("command:stopped").await?;
        self.reads_until(&[]).await?;
        let status = self
            .call("shell::status", json!({ "job_id": "stopped" }))
            .await?;
        ensure!(
            status["job"]["status"] == "killed" && status["job"]["stopped_by"] == "user",
            "the job doesn't say that a person stopped it: {status}"
        );

        let listens = signals.path().join("listens");
        let args = ["wait-for", "--listen", &*listens.to_string_lossy()];
        self.start("web", &runner, &args).await?;
        ensure!(self.names().await? == ["command:web command running"]);
        std::fs::write(&listens, "")?;
        self.reads_until(&["command:web server running"]).await?;
        self.stop("command:web").await?;
        self.reads_until(&[]).await
    }

    async fn call(&self, function: &str, payload: Value) -> anyhow::Result<Value> {
        let client = self.services.client();
        client
            .call_until_deadline(function, payload, self.deadline)
            .await
            .map_err(anyhow::Error::msg)
    }

    /// Counts the rings for the chat from now on.
    async fn hear(&self) -> anyhow::Result<()> {
        let iii = self.services.client().inner();
        let rings = self.rings.clone();
        iii.register_function(
            RANG,
            RegisterFunction::new(move |_: Value| {
                rings.fetch_add(1, Ordering::SeqCst);
                Ok::<_, iii_sdk::Error>(json!({}))
            }),
        );
        let source = Source::function("harness::on-waiting-changed")
            .filters(json!({ "input.session_id": { "$eq": self.session_id } }))
            .capture([Capture::Input]);
        let observer = iii.observe(source, RANG);
        self.deadline
            .timeout("the list's ring is observed", observer.ready())
            .await??;
        Ok(())
    }

    /// As the harness does for the chat's agent.
    async fn start(&self, job_id: &str, command: &str, args: &[&str]) -> anyhow::Result<()> {
        let job = json!({ "job_id": job_id, "command": command, "args": args,
            "session_id": self.session_id });
        let call = CallRequest::new("shell::exec_bg", job);
        // Only what the harness says of a job shows in its chat.
        let call = CallRequestWithMetadata::from(call)
            .metadata(json!({ "__harness_session": self.session_id }));
        self.services.client().inner().call(call).await?;
        Ok(())
    }

    /// `name` as [`Self::names`] says it.
    async fn stop(&self, name: &str) -> anyhow::Result<()> {
        let list = self.list().await?;
        let ids = list["items"].as_array().into_iter().flatten();
        let mut ids = ids.filter_map(|entry| entry["id"].as_str());
        let Some(id) = ids.find(|id| without_start(id) == name) else {
            anyhow::bail!("{name} is not in the list: {list}");
        };
        let entry = json!({ "session_id": self.session_id, "id": id });
        let answer = self.call("harness::waiting::stop", entry).await?;
        ensure!(answer["stopped"] == true, "{id} was not stopped: {answer}");
        Ok(())
    }

    async fn list(&self) -> anyhow::Result<Value> {
        let chat = json!({ "session_id": self.session_id });
        self.call("harness::waiting::list", chat).await
    }

    /// Each entry's id, kind and state. A command's id goes without when it started.
    async fn names(&self) -> anyhow::Result<Vec<String>> {
        let list = self.list().await?;
        ensure!(
            list["unknown"].is_null(),
            "something could not be read: {list}"
        );
        let text = |entry: &Value, key: &str| entry[key].as_str().unwrap_or_default().to_string();
        let items = list["items"].as_array().into_iter().flatten();
        Ok(items
            .map(|entry| {
                let [id, kind, state] = ["id", "kind", "state"].map(|key| text(entry, key));
                format!("{} {kind} {state}", without_start(&id))
            })
            .collect())
    }

    /// Reads after each ring until the list says `wanted`.
    async fn reads_until(&self, wanted: &[&str]) -> anyhow::Result<()> {
        loop {
            let what = format!("a ring for {wanted:?}");
            self.deadline
                .poll_until(&what, POLL, || async {
                    let rang = self.rings.swap(0, Ordering::SeqCst) > 0;
                    Ok::<_, anyhow::Error>(rang.then_some(()))
                })
                .await?;
            if self.names().await? == wanted {
                return Ok(());
            }
        }
    }
}

fn without_start(id: &str) -> &str {
    id.rsplit_once('@').map_or(id, |(id, _)| id)
}
