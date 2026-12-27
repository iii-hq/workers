//! Which processes are iii's: the workers connected to this worker's
//! engine, and the engine itself, for `system::on-workers`.
//!
//! - `engine::workers::list` names every connected worker (without its pid);
//!   `engine::workers::info` gives a worker's `pid`, which the SDKs report
//!   when they register (the Rust SDK sends `std::process::id()`). Info is
//!   asked once per worker connection (its id), then remembered.
//! - The engine's in-process workers (`runtime: "engine"`) are the engine's
//!   own process; workers isolated in a VM or a container (`isolation`)
//!   report a pid of their guest, not of this machine, and are left out
//!   (a libkrun VM's cost shows in the `sandbox-libkrun` worker's tree).
//! - The engine's pid comes from its marker, `~/.iii/run/engine-<pid>-<port>.json`,
//!   which iii engines write for `iii ps`: the one whose port is the port
//!   this worker connected to.
//!
//! The streams then keep a pid only if a process with it runs here and
//! started before the worker connected.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use iii_sdk::{CallRequest, IIIClient};
use serde::Deserialize;
use serde_json::{Value, json};

const CALL_TIMEOUT_MS: u64 = 2_000;
/// How long the engine's marker is trusted before it is looked up again.
const ENGINE_EVERY: Duration = Duration::from_secs(60);

/// A process of iii's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub pid: u32,
    pub engine: bool,
    /// When it connected, ms since the epoch (0 when unknown): its process
    /// must have started before.
    pub since_ms: u64,
}

#[derive(Debug, Deserialize)]
struct Summary {
    id: String,
    name: Option<String>,
    #[serde(default)]
    namespace: Option<String>,
    #[serde(default)]
    runtime: Option<String>,
    #[serde(default)]
    isolation: Option<String>,
    #[serde(default)]
    connected_at_ms: u64,
}

#[derive(Debug, Deserialize)]
struct List {
    workers: Vec<Summary>,
}

/// What `engine::workers::list` says, as `(id, name, namespace,
/// connected_at_ms)` of the workers that may run here.
pub fn local_workers(list: &Value) -> Vec<(String, String, Option<String>, u64)> {
    let Ok(list) = serde_json::from_value::<List>(list.clone()) else {
        return Vec::new();
    };
    list.workers
        .into_iter()
        .filter(|w| w.runtime.as_deref() != Some("engine"))
        .filter(|w| w.isolation.as_deref().is_none_or(str::is_empty))
        .filter_map(|w| Some((w.id, w.name?, w.namespace, w.connected_at_ms)))
        .collect()
}

/// The pid `engine::workers::info` gives, unless the worker is one of the
/// engine's own.
pub fn info_pid(info: &Value) -> Option<u32> {
    let worker = &info["worker"];
    if worker["internal"].as_bool() == Some(true) {
        return None;
    }
    worker["pid"].as_u64().and_then(|p| u32::try_from(p).ok())
}

/// The port of a `ws://host:port` address.
pub fn url_port(url: &str) -> Option<u16> {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let host = rest.split('/').next()?;
    host.rsplit_once(':')?.1.parse().ok()
}

/// The engine's pid from the markers in `dir`: `engine-<pid>-<port>.json`
/// of `port` whose process is alive (`alive`).
pub fn engine_from_markers(
    dir: &std::path::Path,
    port: u16,
    alive: impl Fn(u32) -> bool,
) -> Option<u32> {
    let suffix = format!("-{port}.json");
    let mut found: Vec<u32> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_prefix("engine-")?
                .strip_suffix(&suffix)?
                .parse()
                .ok()
        })
        .filter(|pid| alive(*pid))
        .collect();
    // Two live ones would be a stale marker of a pid reused since: the
    // newest pid is likelier to be the live engine.
    found.sort();
    found.pop()
}

/// The workers' pids as last asked, and the engine's.
#[derive(Debug, Default)]
pub struct Roster {
    port: Option<u16>,
    markers: Option<PathBuf>,
    /// Worker id → `(name, pid)` (`None`: no pid of this machine's).
    known: HashMap<String, Option<(String, u32)>>,
    engine: Option<(Instant, Option<u32>)>,
    /// Workers in `known` without a pid because the engine did not answer.
    unanswered: Vec<String>,
}

impl Roster {
    /// For a worker connected to `url`; markers under `$HOME/.iii/run`.
    pub fn new(url: &str) -> Self {
        Self {
            port: url_port(url),
            markers: std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".iii").join("run")),
            ..Self::default()
        }
    }

    /// Forgets every worker (the stream stopped).
    pub fn reset(&mut self) {
        self.known.clear();
        self.unanswered.clear();
        self.engine = None;
    }

    /// Asks again for the workers the engine gave no answer for.
    pub fn retry_unanswered(&mut self) {
        for id in std::mem::take(&mut self.unanswered) {
            self.known.remove(&id);
        }
    }

    /// Whether some worker's process may be missing for want of an answer.
    pub fn incomplete(&self) -> bool {
        !self.unanswered.is_empty()
    }

    /// The engine's pid, from its marker (looked up once a minute).
    pub fn engine_pid(&mut self, alive: impl Fn(u32) -> bool) -> Option<u32> {
        if let Some((at, pid)) = self.engine
            && at.elapsed() < ENGINE_EVERY
            && pid.is_none_or(&alive)
        {
            return pid;
        }
        let pid = match (&self.markers, self.port) {
            (Some(dir), Some(port)) => engine_from_markers(dir, port, &alive),
            _ => None,
        };
        self.engine = Some((Instant::now(), pid));
        pid
    }

    /// Every worker of the engine with a pid of this machine's, and the
    /// engine; `None` when the engine does not answer.
    pub async fn members(
        &mut self,
        iii: &IIIClient,
        alive: impl Fn(u32) -> bool,
    ) -> Option<Vec<Member>> {
        let list = call(iii, "engine::workers::list", json!({})).await?;
        let workers = local_workers(&list);
        self.known
            .retain(|id, _| workers.iter().any(|(w, _, _, _)| w == id));
        let mut members = Vec::new();
        for (id, name, namespace, since_ms) in workers {
            if !self.known.contains_key(&id) {
                let mut ask = json!({ "name": name });
                if let Some(ns) = &namespace {
                    ask["namespace"] = json!(ns);
                }
                let answer = call(iii, "engine::workers::info", ask).await;
                if answer.is_none() {
                    self.unanswered.push(id.clone());
                }
                let pid = answer.as_ref().and_then(info_pid);
                self.known
                    .insert(id.clone(), pid.map(|p| (name.clone(), p)));
            }
            if let Some(Some((name, pid))) = self.known.get(&id) {
                members.push(Member {
                    name: name.clone(),
                    pid: *pid,
                    engine: false,
                    since_ms,
                });
            }
        }
        if let Some(pid) = self.engine_pid(&alive) {
            members.push(Member {
                name: "engine".into(),
                pid,
                engine: true,
                since_ms: 0,
            });
        }
        Some(members)
    }
}

async fn call(iii: &IIIClient, function: &str, payload: Value) -> Option<Value> {
    let request = CallRequest {
        function_id: function.to_string(),
        payload,
        action: None,
        timeout_ms: Some(CALL_TIMEOUT_MS),
    };
    match iii.call(request).await {
        Ok(v) => Some(v),
        Err(error) => {
            tracing::debug!(function, %error, "engine call failed");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_workers_that_may_run_here_are_asked_for_their_pid() {
        let list = json!({ "workers": [
            { "id": "a", "name": "ade", "namespace": "default", "runtime": "rust",
              "connected_at_ms": 5, "status": "connected" },
            { "id": "b", "name": "iii-http", "runtime": "engine", "status": "available" },
            { "id": "c", "name": "vm-worker", "runtime": "node", "isolation": "vm" },
            { "id": "d", "name": null, "runtime": "python" },
            { "id": "e", "name": "tmux", "runtime": "rust", "isolation": "" }
        ]});
        let local = local_workers(&list);
        let names: Vec<&str> = local.iter().map(|w| w.1.as_str()).collect();
        assert_eq!(names, ["ade", "tmux"]);
        assert_eq!(local[0].2.as_deref(), Some("default"));
        assert_eq!(local[0].3, 5);
        assert!(local_workers(&json!({ "nope": 1 })).is_empty());
    }

    #[test]
    fn info_gives_the_pid_of_a_worker_but_not_of_the_engine_s_own() {
        assert_eq!(
            info_pid(&json!({ "worker": { "pid": 4242, "internal": false } })),
            Some(4242)
        );
        assert_eq!(
            info_pid(&json!({ "worker": { "pid": 1, "internal": true } })),
            None
        );
        assert_eq!(info_pid(&json!({ "worker": {} })), None);
    }

    #[test]
    fn the_engine_is_the_live_marker_of_our_port() {
        assert_eq!(url_port("ws://127.0.0.1:49134"), Some(49134));
        assert_eq!(url_port("wss://engine.example/ws"), None);
        assert_eq!(url_port("ws://[::1]:5302/x"), Some(5302));
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "engine-100-49134.json",
            "engine-200-49134.json",
            "engine-300-5302.json",
            "worker-400-1.json",
        ] {
            std::fs::write(dir.path().join(name), "{}").unwrap();
        }
        assert_eq!(
            engine_from_markers(dir.path(), 49134, |p| p == 100),
            Some(100)
        );
        assert_eq!(engine_from_markers(dir.path(), 49134, |_| true), Some(200));
        assert_eq!(engine_from_markers(dir.path(), 5302, |_| false), None);
        assert_eq!(engine_from_markers(dir.path(), 1, |_| true), None);
    }
}
