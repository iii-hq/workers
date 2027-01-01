use std::path::Path;
use std::process::Command;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::Value;

use crate::isolated::{Process, Project, listener};

// Drop the engine before removing its files, including on a failed assertion.
pub struct Engine {
    _process: Process,
    pub project: Project,
}

impl Engine {
    pub fn start(binary: &Path) -> Self {
        let socket = listener();
        let port = socket.local_addr().unwrap().port();
        let project = Project::new(port);
        let config = project.folder.join("engine.yaml");
        std::fs::write(
            &config,
            format!(
                "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
            ),
        )
        .unwrap();
        drop(socket);
        let process = project.spawn(
            "engine",
            Command::new(binary)
                .args(["--no-update-check", "--config"])
                .arg(config),
            &[],
        );
        Self {
            _process: process,
            project,
        }
    }
}

pub async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        timeout_ms: Some(30_000),
        ..CallRequest::new(function_id, payload)
    })
    .await
}
