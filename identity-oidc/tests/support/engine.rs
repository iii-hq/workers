//! Programs on an engine that a test starts itself, and the workers it plays.
use std::path::Path;
use std::process::{Child, Command};

use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, IIIClient, InitOptions, WorkerIdentityMode, register_worker};
use serde_json::Value;

/// Free again when this returns: the engine takes it.
pub fn free_port() -> u16 {
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    free.local_addr().unwrap().port()
}

/// Starts a program in `folder`, which is also its HOME and has its log.
pub fn start(folder: &Path, name: &str, binary: &Path, args: &[&str]) -> Child {
    let log = std::fs::File::create(folder.join(format!("{name}.log"))).unwrap();
    let child = Command::new(binary)
        .args(args)
        .current_dir(folder)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", folder)
        .env("III_TELEMETRY_ENABLED", "false")
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn();
    child.unwrap_or_else(|error| panic!("{name}: {error}"))
}

pub fn client(url: &str, name: &str) -> IIIClient {
    client_in(url, name, None)
}

pub fn client_in(url: &str, name: &str, namespace: Option<&str>) -> IIIClient {
    register_worker(
        url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.to_owned(),
                // The engine lists only workers that told one.
                pid: Some(std::process::id()),
                ..WorkerMetadata::default()
            }),
            identity: WorkerIdentityMode::Explicit,
            namespace: namespace.map(str::to_owned),
            ..InitOptions::default()
        },
    )
}

pub async fn call(iii: &IIIClient, id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: id.to_owned(),
        payload,
        action: None,
        timeout_ms: Some(20_000),
    })
    .await
}

#[track_caller]
pub fn code(answer: Result<Value, Error>) -> String {
    match answer {
        Err(Error::Remote { code, .. }) => code,
        other => panic!("not refused with a code: {other:?}"),
    }
}
