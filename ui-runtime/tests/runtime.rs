//! The runtime's sessions: the posts' order and hold, the lease, the capacity, the events' seq.

mod common;

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use common::ECHO;
use iii_ui_runtime::runtime::{EventSink, PostEntry, Runtime, RuntimeConfig};
use iii_ui_runtime::sha256_hex;
use iii_ui_runtime::skim::has_entry;
use serde_json::Value;

#[derive(Default)]
struct Sink {
    events: Mutex<Vec<Value>>,
    changed: Condvar,
}

impl EventSink for Sink {
    fn emit(&self, event: Value) {
        self.events.lock().unwrap().push(event);
        self.changed.notify_all();
    }
}

impl Sink {
    fn wait(&self, pred: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        let until = Instant::now() + Duration::from_secs(5);
        let mut g = self.events.lock().unwrap();
        while !pred(&g) {
            let now = Instant::now();
            assert!(now < until, "timed out; events: {:?}", *g);
            g = self.changed.wait_timeout(g, until - now).unwrap().0;
        }
        g.clone()
    }
}

fn bin(e: &Value) -> Option<Vec<u8>> {
    (e["kind"] == "batch").then(|| {
        base64::engine::general_purpose::STANDARD
            .decode(e["data"].as_str().unwrap())
            .unwrap()
    })
}

fn with_code(events: &[Value], code: i64) -> usize {
    events
        .iter()
        .filter_map(bin)
        .filter(|b| has_entry(b, code))
        .count()
}

fn failure(events: &[Value]) -> Option<&Value> {
    events.iter().find(|e| e["kind"] == "failure")
}

fn entry(text: &str) -> Vec<PostEntry> {
    vec![PostEntry {
        text: text.into(),
        key: None,
        drop: false,
    }]
}

fn open(config: RuntimeConfig) -> (Runtime, Arc<Sink>) {
    let sink = Arc::new(Sink::default());
    let rt = Runtime::new(config, sink.clone());
    let r = rt.reserve("vm-1").unwrap();
    rt.start(
        r,
        "test",
        ECHO.as_bytes().to_vec(),
        &sha256_hex(ECHO.as_bytes()),
    );
    sink.wait(|e| with_code(e, 23) == 1);
    (rt, sink)
}

#[test]
fn events_are_numbered_from_zero_and_carry_the_vm_id() {
    let (rt, sink) = open(RuntimeConfig::default());
    rt.post("vm-1", 0, entry("[5]")).unwrap();
    let evs = sink.wait(|e| with_code(e, 5) == 1);
    for (i, e) in evs.iter().enumerate() {
        assert_eq!(e["seq"], i as u64);
        assert_eq!(e["vm_id"], "vm-1");
    }
    assert_eq!(evs[0]["kind"], "batch");
    rt.close("vm-1");
}

#[test]
fn posts_apply_in_seq_order() {
    let (rt, sink) = open(RuntimeConfig::default());
    rt.post("vm-1", 1, entry("[6]")).unwrap();
    rt.post("vm-1", 2, entry("[7]")).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(with_code(&sink.events.lock().unwrap(), 6), 0);
    rt.post("vm-1", 0, entry("[5]")).unwrap();
    // A duplicate is ignored.
    rt.post("vm-1", 1, entry("[9]")).unwrap();
    let evs = sink.wait(|e| with_code(e, 7) == 1);
    let order: Vec<i64> = evs
        .iter()
        .filter_map(bin)
        .filter_map(|b| [5, 6, 7, 9].into_iter().find(|c| has_entry(&b, *c)))
        .collect();
    assert_eq!(order, [5, 6, 7]);
    rt.close("vm-1");
}

#[test]
fn too_many_held_posts_fail_the_vm() {
    let (rt, sink) = open(RuntimeConfig {
        hold_max_posts: 2,
        ..RuntimeConfig::default()
    });
    rt.post("vm-1", 1, entry("[1]")).unwrap();
    rt.post("vm-1", 2, entry("[1]")).unwrap();
    assert_eq!(
        rt.post("vm-1", 3, entry("[1]")).unwrap_err().code(),
        "UNKNOWN_VM"
    );
    let evs = sink.wait(|e| failure(e).is_some());
    let f = failure(&evs).unwrap();
    assert_eq!(f["failure"], "protocol");
    assert_eq!(f["message"], "Lost part of the app's input to the UI.");
    // Forgotten: the id is free again, and nothing follows the failure.
    assert_eq!(rt.len(), 0);
    assert_eq!(evs.last().unwrap()["kind"], "failure");
}

#[test]
fn a_gap_that_lasts_fails_the_vm_at_the_sweep() {
    let (rt, sink) = open(RuntimeConfig::default());
    rt.post("vm-1", 1, entry("[1]")).unwrap();
    rt.sweep(Instant::now() + Duration::from_secs(1));
    std::thread::sleep(Duration::from_millis(30));
    assert!(failure(&sink.events.lock().unwrap()).is_none());
    rt.sweep(Instant::now() + Duration::from_secs(6));
    let evs = sink.wait(|e| failure(e).is_some());
    assert_eq!(failure(&evs).unwrap()["failure"], "protocol");
}

#[test]
fn the_lease_runs_out_without_renew_or_post() {
    let (rt, sink) = open(RuntimeConfig::default());
    assert_eq!(rt.renew("vm-1").unwrap(), Duration::from_secs(20));
    rt.sweep(Instant::now() + Duration::from_secs(19));
    std::thread::sleep(Duration::from_millis(30));
    assert!(failure(&sink.events.lock().unwrap()).is_none());
    rt.sweep(Instant::now() + Duration::from_secs(21));
    let evs = sink.wait(|e| failure(e).is_some());
    let f = failure(&evs).unwrap();
    assert_eq!(f["failure"], "lease");
    assert_eq!(f["message"], "The app stopped renewing its lease.");
    assert_eq!(rt.renew("vm-1").unwrap_err().code(), "UNKNOWN_VM");
    assert_eq!(
        rt.post("vm-1", 0, entry("[1]")).unwrap_err().code(),
        "UNKNOWN_VM"
    );
}

#[test]
fn close_is_silent_and_frees_the_id() {
    let (rt, sink) = open(RuntimeConfig::default());
    let before = sink.events.lock().unwrap().len();
    rt.close("vm-1");
    rt.close("vm-1");
    rt.close("never");
    std::thread::sleep(Duration::from_millis(50));
    let evs = sink.events.lock().unwrap().clone();
    assert!(failure(&evs).is_none());
    assert!(evs.len() <= before + 1, "{evs:?}");
    assert_eq!(rt.gc("vm-1").unwrap_err().code(), "UNKNOWN_VM");
    assert!(rt.reserve("vm-1").is_ok());
}

#[test]
fn capacity_and_existing_ids() {
    let sink = Arc::new(Sink::default());
    let rt = Runtime::new(
        RuntimeConfig {
            max_vms: 1,
            ..RuntimeConfig::default()
        },
        sink,
    );
    let r = rt.reserve("a").unwrap();
    assert_eq!(rt.reserve("a").unwrap_err().code(), "VM_EXISTS");
    assert_eq!(rt.reserve("b").unwrap_err().code(), "CAPACITY");
    drop(r);
    assert!(rt.reserve("b").is_ok());
    assert_eq!(rt.reserve("bad id").unwrap_err().code(), "INVALID_ARGS");
}

#[test]
fn a_failing_bundle_ends_with_one_failure_event() {
    let sink = Arc::new(Sink::default());
    let rt = Runtime::new(RuntimeConfig::default(), sink.clone());
    let src = "__vm_receive = function () {};";
    let r = rt.reserve("vm-2").unwrap();
    rt.start(
        r,
        "test",
        src.as_bytes().to_vec(),
        &sha256_hex(src.as_bytes()),
    );
    let evs = sink.wait(|e| failure(e).is_some());
    let f = failure(&evs).unwrap();
    assert_eq!(f["failure"], "protocol");
    assert_eq!(f["message"], "This bundle didn't call defineApp.");
    assert_eq!(rt.len(), 0);
}
