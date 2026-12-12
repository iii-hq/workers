//! Shared by the integration tests: a listener that records, and waiting on it.
#![allow(dead_code)]

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use iii_ui_runtime::quickjs::Memory;
use iii_ui_runtime::vm::{VmFailure, VmListener};

#[derive(Debug, Clone)]
pub enum Ev {
    Batch(Vec<u8>),
    Log(i32, String),
    Memory(Memory),
    Failure(VmFailure),
}

#[derive(Default)]
pub struct Recorder {
    events: Mutex<Vec<Ev>>,
    changed: Condvar,
}

impl Recorder {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn push(&self, e: Ev) {
        self.events.lock().unwrap().push(e);
        self.changed.notify_all();
    }

    pub fn events(&self) -> Vec<Ev> {
        self.events.lock().unwrap().clone()
    }

    /// Waits until `pred` holds over the events (5 s at most); returns them.
    pub fn wait(&self, pred: impl Fn(&[Ev]) -> bool) -> Vec<Ev> {
        let until = Instant::now() + Duration::from_secs(5);
        let mut g = self.events.lock().unwrap();
        while !pred(&g) {
            let now = Instant::now();
            assert!(now < until, "timed out; events: {:?}", *g);
            g = self.changed.wait_timeout(g, until - now).unwrap().0;
        }
        g.clone()
    }

    pub fn failure(&self) -> VmFailure {
        let evs = self.wait(|e| e.iter().any(|e| matches!(e, Ev::Failure(_))));
        evs.into_iter()
            .find_map(|e| match e {
                Ev::Failure(f) => Some(f),
                _ => None,
            })
            .unwrap()
    }
}

impl VmListener for Recorder {
    fn on_message(&self, bin: &[u8]) -> Result<(), String> {
        self.push(Ev::Batch(bin.to_vec()));
        Ok(())
    }
    fn on_log(&self, level: i32, message: &str) {
        self.push(Ev::Log(level, message.to_string()));
    }
    fn on_memory(&self, memory: Memory) {
        self.push(Ev::Memory(memory));
    }
    fn on_failure(&self, failure: VmFailure) {
        self.push(Ev::Failure(failure));
    }
}

/// The batches whose entries include one with `code`.
pub fn batches_with(events: &[Ev], code: i64) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Ev::Batch(b) if iii_ui_runtime::skim::has_entry(b, code)))
        .count()
}

pub fn failures(events: &[Ev]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Ev::Failure(_)))
        .count()
}

/// A bundle that sends `ready` at load and echoes each entry it receives as a batch of its own whose one entry
/// is `[<the entry's first element>]`.
pub const ECHO: &str = r#"
__vm_receive = function (m) {
  const entries = JSON.parse(m);
  for (const e of entries) __host_send([[e[0]]]);
};
__host_send([[23, { sdk: "test" }]]);
"#;
