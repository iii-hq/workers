//! A foreground entry lasts as long as its call. It has no job id for
//! shell::list, no notices and no saved record.

mod buffer;
use iii_quiet_traces::Quiet;

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use iii_sdk::{Capture, IIIClient, RegisterFunction, Source, errors::Error};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::jobs;
use crate::observed::{Delivered, delivered_event};
pub(crate) use buffer::StreamWriter;
use buffer::{Buffer, plain_tail};

static ENTRIES: LazyLock<Mutex<HashMap<Key, Entry>>> = LazyLock::new(Default::default);

pub(crate) const RUNNING: &str = "shell::background::running";
const DISCONNECT: &str = "shell::background::on-disconnect";

type Key = (String, String);

struct Entry {
    worker: String,
    job: Arc<Buffer>,
    started_at_ms: u64,
    deadline: Instant,
}

pub(crate) struct Running {
    key: Key,
    job: Weak<Buffer>,
}

fn entries() -> MutexGuard<'static, HashMap<Key, Entry>> {
    ENTRIES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Running {
    pub(crate) fn current(timeout: Duration, suppressed: bool) -> Result<Option<Self>, String> {
        if suppressed {
            return Ok(None);
        }
        let Some(call) = iii_sdk::current_invocation().filter(|c| c.function_id == "shell::exec")
        else {
            return Ok(None);
        };
        let Some(worker) = call
            .caller
            .and_then(|caller| caller.worker_id)
            .filter(|id| !id.is_empty())
        else {
            return Ok(None);
        };
        let Some(metadata) = call.metadata else {
            return Ok(None);
        };
        Self::start(&metadata, worker, timeout)
    }

    fn start(metadata: &Value, worker: String, timeout: Duration) -> Result<Option<Self>, String> {
        let stamp = |key: &str| metadata[key].as_str().filter(|id| !id.is_empty());
        let (Some(session), Some(call), Some(run)) = (
            stamp("__harness_session"),
            stamp("__harness_call"),
            stamp("__harness_run"),
        ) else {
            return Ok(None);
        };
        let key = (session.to_string(), call.to_string());
        let mut entries = entries();
        let std::collections::hash_map::Entry::Vacant(slot) = entries.entry(key.clone()) else {
            return Err("this shell call is already running".into());
        };
        let started_at_ms = jobs::now_ms();
        let job = Arc::new(Buffer::new(run));
        let running = Self {
            key,
            job: Arc::downgrade(&job),
        };
        slot.insert(Entry {
            worker,
            job,
            started_at_ms,
            deadline: Instant::now() + timeout,
        });
        Ok(Some(running))
    }

    pub(crate) fn writer(&self) -> StreamWriter {
        StreamWriter::new(self.job.clone())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut jobs = entries();
        if jobs
            .get(&self.key)
            .is_some_and(|entry| self.job.ptr_eq(&Arc::downgrade(&entry.job)))
        {
            jobs.remove(&self.key);
        }
    }
}

pub(crate) fn stop(sessions: &[String]) {
    entries().retain(|(session, _), _| !sessions.contains(session));
}

fn disconnected(worker: &str) {
    entries().retain(|_, entry| entry.worker != worker);
}

#[derive(Deserialize, JsonSchema)]
struct Request {
    session_id: String,
    call_id: String,
    run: String,
    #[serde(default)]
    after: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
struct Answer {
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<Lines>,
}

#[derive(Serialize, JsonSchema)]
struct Lines {
    next: u64,
    text: String,
    started_at_ms: u64,
    now_ms: u64,
}

fn lines(req: Request, worker: &str) -> Option<Lines> {
    let key = (req.session_id, req.call_id);
    let (job, started_at_ms) = {
        let jobs = entries();
        let entry = jobs.get(&key)?;
        if entry.worker != worker || entry.job.id != req.run || Instant::now() >= entry.deadline {
            return None;
        }
        (entry.job.clone(), entry.started_at_ms)
    };
    let (next, bytes) = job.snapshot(req.after);
    let text = plain_tail(&bytes);
    // A stop, disconnect or replacement during formatting wins.
    let rows = entries();
    let current = rows.get(&key)?;
    if !Arc::ptr_eq(&job, &current.job) || Instant::now() >= current.deadline {
        return None;
    }
    Some(Lines {
        next,
        text,
        started_at_ms,
        now_ms: jobs::now_ms(),
    })
}

pub fn register(iii: &IIIClient) {
    let internal = || json!({ "internal": true, "trace_hidden": true });
    iii.register_function(
        RUNNING,
        RegisterFunction::new(|Quiet(req): Quiet<Request>| {
            let output = iii_sdk::current_invocation()
                .filter(|call| call.activation.is_none() && call.observe_depth == 0)
                .and_then(|call| call.caller?.worker_id)
                .and_then(|worker| lines(req, &worker));
            Ok::<_, Error>(Answer { output })
        })
        .description("Internal: the newest lines of a running host command for its harness.")
        .metadata(internal())
        .observable(false),
    );
    iii.register_function(
        DISCONNECT,
        RegisterFunction::new(|event: Delivered<Value>| {
            if let Some(change) = delivered_event(event)
                && change["event"] == "worker_disconnected"
                && let Some(worker) = change["worker_id"].as_str()
            {
                disconnected(worker);
            }
            Ok::<_, Error>(true)
        })
        .description("Internal: forget running calls when their harness disconnects.")
        .metadata(internal())
        .observable(false),
    );
    iii.observe(
        Source::function("engine::on-workers-changed")
            .filters(json!({ "input.event": { "$eq": "worker_disconnected" } }))
            .capture([Capture::Output]),
        DISCONNECT,
    );
}

#[cfg(test)]
mod tests;
