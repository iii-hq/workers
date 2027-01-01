//! A person can leave one change with ADE until the affected chats finish.
mod plan;
mod queue;
#[cfg(test)]
mod schemas;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::{compose_request, daemon_namespace, read_compose_file};
use plan::{File, Plan, Request};
use queue::{Backend, Preview, Queue, Status};

const CHANGED: &str = "ade::compose::when-done::on-changed";
const RECHECK: &str = "ade::compose::when-done::recheck";

struct Project {
    iii: Arc<IIIClient>,
}

#[async_trait]
impl Backend for Project {
    async fn file(&self) -> Result<File, String> {
        let (path, source) = read_compose_file(&self.iii, None)
            .await
            .map_err(|_| "Couldn't read this project's compose file.")?;
        Ok(File { path, source })
    }

    async fn preview(&self, input: &Value) -> Result<Preview, String> {
        let answer = self
            .iii
            .call(CallRequest {
                function_id: "harness::restart::preview".into(),
                payload: input.clone(),
                action: None,
                timeout_ms: Some(5_000),
            })
            .await
            .map_err(|e| e.to_string())?;
        serde_json::from_value(answer).map_err(|e| e.to_string())
    }

    fn changed(&self) {
        if !self.iii.is_observed(CHANGED) {
            return;
        }
        let iii = self.iii.clone();
        tokio::spawn(async move {
            let _ = iii
                .call(CallRequest {
                    function_id: CHANGED.into(),
                    payload: json!({}),
                    action: Some(CallAction::Void),
                    timeout_ms: None,
                })
                .await;
        });
    }
    async fn compose(
        &self,
        function: &'static str,
        payload: Value,
        timeout: u64,
    ) -> Result<Value, String> {
        self.iii
            .call(compose_request(CallRequest {
                function_id: function.into(),
                payload,
                action: None,
                timeout_ms: Some(timeout),
            }))
            .await
            .map_err(|_| "Compose didn't confirm the change. Check the workers.".into())
    }
}

async fn run(backend: &dyn Backend, plan: &Plan, progress: &Notify) -> Result<(), String> {
    let accepted = backend
        .compose(plan.function, plan.payload.clone(), 600_000)
        .await?;
    let Some(id) = accepted["operation_id"]
        .as_str()
        .filter(|_| accepted["status"] == "accepted")
    else {
        return outcome(&accepted);
    };
    // Only read progress from here on. Compose owns the whole batch even
    // when it replaces ADE and this task disappears.
    let mut missed = 0;
    loop {
        // A slow answer while Compose installs isn't a failed change.
        match backend
            .compose("compose::operation", json!({"operation_id": id}), 10_000)
            .await
        {
            Ok(result) if result["status"] != "running" => return outcome(&result),
            Ok(_) => missed = 0,
            Err(error) if missed == 2 => return Err(error),
            Err(_) => missed += 1,
        }
        tokio::select! {
            _ = progress.notified() => {},
            _ = tokio::time::sleep(Duration::from_secs(30)) => {},
        }
    }
}

fn outcome(answer: &Value) -> Result<(), String> {
    match answer["status"].as_str() {
        Some("ok" | "succeeded") => Ok(()),
        Some("cancelled") => Err("Compose cancelled the change.".into()),
        Some("failed") => Err("Compose couldn't make the change. Check the workers.".into()),
        _ => Err("Compose didn't confirm the change. Check the workers.".into()),
    }
}

fn person(metadata: Option<Value>) -> Result<(), Error> {
    if metadata.is_some_and(|m| m.get("__harness_session").is_some()) {
        return Err(Error::Handler(
            "FORBIDDEN: Only a person can manage a waiting change.".into(),
        ));
    }
    Ok(())
}

fn check_caller() -> Result<(), Error> {
    person(iii_sdk::current_invocation().and_then(|call| call.metadata))
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct Empty {}

#[derive(Deserialize, JsonSchema)]
struct Control {
    /// The request on this device. Reject a click on a replaced request.
    id: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct Current {
    current: Option<Status>,
}

pub(super) fn register(iii: &Arc<IIIClient>) -> impl FnOnce() + use<> {
    let queue = Queue::new(Arc::new(Project { iii: iii.clone() }));
    let internal = json!({"internal":true});
    iii.register_function(
        CHANGED,
        RegisterFunction::new(|_: Empty| Ok::<_, Error>(Empty {}))
            .description("Internal: read the waiting change again.")
            .metadata(internal.clone())
            .private(),
    );
    let watch = queue.clone();
    iii.register_function(
        RECHECK,
        RegisterFunction::new(move |_: Empty| {
            watch.recheck();
            Ok::<_, Error>(Empty {})
        })
        .description("Internal: check the waiting change after a chat or Compose event.")
        .metadata(internal.clone())
        .observable(false),
    );
    for source in ["harness::on-turn-completed", "harness::on-needs-you"] {
        iii.observe(source, RECHECK);
    }
    let mut progress = Source::function("compose::on-operation-progress")
        .filters(json!({"input.terminal": {"$eq": true}}));
    if let Some(namespace) = daemon_namespace() {
        progress = progress.namespace(namespace);
    }
    iii.observe(progress, RECHECK);

    let start = queue.clone();
    iii.register_function(
        "ade::compose::when-done::start",
        RegisterFunction::new_async(move |request: Request| {
            let queue = start.clone();
            async move {
                check_caller()?;
                queue.start(request).await.map_err(Error::Handler)
            }
        })
        .description("Internal: wait until no chat would be interrupted by a restart, stop or exact package update.")
        .metadata(internal.clone())
        .observable(false),
    );
    let read = queue.clone();
    iii.register_function(
        "ade::compose::when-done::get",
        RegisterFunction::new(move |_: Empty| {
            check_caller()?;
            Ok::<_, Error>(Current {
                current: read.get(),
            })
        })
        .description("Internal: read the waiting change and what holds it up.")
        .metadata(internal.clone())
        .observable(false),
    );
    for (id, now, description) in [
        (
            "ade::compose::when-done::now",
            true,
            "Internal: run the waiting change now.",
        ),
        (
            "ade::compose::when-done::cancel",
            false,
            "Internal: forget the waiting change.",
        ),
    ] {
        let control = queue.clone();
        iii.register_function(
            id,
            RegisterFunction::new(move |input: Control| {
                check_caller()?;
                control
                    .control(input.id.as_deref(), now)
                    .map_err(Error::Handler)?;
                Ok::<_, Error>(Current {
                    current: control.get(),
                })
            })
            .description(description)
            .metadata(internal.clone())
            .observable(false),
        );
    }
    move || queue.shutdown()
}
