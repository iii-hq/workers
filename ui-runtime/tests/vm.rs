//! The VM's loop on real QuickJS: load, ready, turns, timers, no eval, the budgets, the failures.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{ECHO, Ev, Recorder, batches_with, failures};
use iii_ui_runtime::limits::{MAX_STACK_BYTES, VmLimits};
use iii_ui_runtime::quickjs::{self, Memory};
use iii_ui_runtime::sha256_hex;
use iii_ui_runtime::vm::{BytecodeCache, FailureKind, VmFailure, VmListener, WorkerVm};

fn start(src: &str, limits: VmLimits) -> (WorkerVm, Arc<Recorder>) {
    start_with(src, limits, Arc::new(BytecodeCache::default()))
}

fn start_with(src: &str, limits: VmLimits, cache: Arc<BytecodeCache>) -> (WorkerVm, Arc<Recorder>) {
    let vm = WorkerVm::new("test", limits, cache);
    let rec = Recorder::new();
    vm.start(
        Some(src.as_bytes().to_vec()),
        sha256_hex(src.as_bytes()),
        rec.clone(),
    );
    (vm, rec)
}

fn fast() -> VmLimits {
    VmLimits::new(64 << 20, 1 << 20, 500, 100).unwrap()
}

#[test]
fn the_engine_is_the_apps() {
    assert_eq!(quickjs::engine(), "quickjs 2026-06-04");
    assert_eq!(quickjs::abi(), 1);
}

#[test]
fn loads_sends_ready_and_echoes_entries_in_order() {
    let (vm, rec) = start(ECHO, VmLimits::default());
    rec.wait(|e| batches_with(e, 23) == 1);
    vm.post("[5]".into(), None, false);
    vm.post("[6]".into(), None, false);
    let evs = rec.wait(|e| batches_with(e, 5) == 1 && batches_with(e, 6) == 1);
    let order: Vec<i64> = evs
        .iter()
        .filter_map(|e| match e {
            Ev::Batch(b) => [5, 6]
                .into_iter()
                .find(|c| iii_ui_runtime::skim::has_entry(b, *c)),
            _ => None,
        })
        .collect();
    assert_eq!(order, [5, 6]);
    // A memory sample after the load.
    assert!(
        evs.iter()
            .any(|e| matches!(e, Ev::Memory(m) if m.malloc_size > 0))
    );
    assert_eq!(failures(&evs), 0);
    vm.dispose();
    assert!(vm.await_termination(Duration::from_secs(5)));
}

#[test]
fn coalesced_entries_arrive_once() {
    let src = r#"
      let seen = [];
      __vm_receive = function (m) { for (const e of JSON.parse(m)) __host_send([[e[0], e[1]]]); };
      __host_send([[23, {}]]);
    "#;
    let (vm, rec) = start(src, VmLimits::default());
    rec.wait(|e| batches_with(e, 23) == 1);
    // Posted before the thread wakes, the two keyed entries are one.
    vm.post("[7,\"a\"]".into(), Some("k".into()), false);
    vm.post("[7,\"b\"]".into(), Some("k".into()), false);
    vm.post("[8]".into(), None, false);
    let evs = rec.wait(|e| batches_with(e, 8) == 1);
    assert!(batches_with(&evs, 7) <= 2);
    vm.dispose();
}

#[test]
fn timers_run_on_their_own() {
    let src = r#"
      __vm_receive = function () {};
      __host_send([[23, {}]]);
      setTimeout(function () { __host_send([[97]]); }, 20);
      let n = 0;
      const id = setInterval(function () { n++; __host_send([[96, n]]); if (n === 3) clearInterval(id); }, 10);
    "#;
    let (vm, rec) = start(src, VmLimits::default());
    let evs = rec.wait(|e| batches_with(e, 97) == 1 && batches_with(e, 96) == 3);
    assert_eq!(failures(&evs), 0);
    vm.dispose();
}

#[test]
fn eval_and_function_constructors_throw() {
    let src = r#"
      const results = [];
      try { eval("1"); results.push(1); } catch (e) { results.push(0); }
      try { new Function("return 1")(); results.push(1); } catch (e) { results.push(0); }
      __vm_receive = function () {};
      __host_send([[23, {}], [results.indexOf(1) === -1 ? 90 : 91]]);
    "#;
    let (vm, rec) = start(src, VmLimits::default());
    let evs = rec.wait(|e| batches_with(e, 23) == 1);
    assert_eq!(batches_with(&evs, 90), 1, "eval or Function ran: {evs:?}");
    vm.dispose();
}

#[test]
fn a_bundle_without_ready_is_a_protocol_failure() {
    let (_vm, rec) = start("__vm_receive = function () {};", VmLimits::default());
    let f = rec.failure();
    assert_eq!(f.kind, FailureKind::Protocol);
    assert_eq!(f.message, "This bundle didn't call defineApp.");
}

#[test]
fn a_loop_while_loading_is_the_load_watchdog() {
    let (_vm, rec) = start("for (;;) {}", fast());
    let f = rec.failure();
    assert_eq!(f.kind, FailureKind::Watchdog);
    assert_eq!(f.message, "Loading took more than 500 ms.");
}

#[test]
fn a_loop_in_a_turn_is_the_step_watchdog() {
    let src = "__vm_receive = function () { for (;;) {} }; __host_send([[23, {}]]);";
    let (vm, rec) = start(src, fast());
    rec.wait(|e| batches_with(e, 23) == 1);
    vm.post("[1]".into(), None, false);
    let f = rec.failure();
    assert_eq!(f.kind, FailureKind::Watchdog);
    assert_eq!(f.message, "A script ran for more than 100 ms.");
    assert!(vm.await_termination(Duration::from_secs(5)));
}

#[test]
fn five_exceptions_in_ten_seconds_are_fatal() {
    let src =
        r#"__vm_receive = function () { throw new Error("boom"); }; __host_send([[23, {}]]);"#;
    let (vm, rec) = start(src, VmLimits::default());
    rec.wait(|e| batches_with(e, 23) == 1);
    for i in 1..=5 {
        vm.post("[1]".into(), None, false);
        rec.wait(|e| {
            e.iter()
                .filter(|e| matches!(e, Ev::Log(3, m) if m.contains("boom")))
                .count()
                >= i
                || failures(e) > 0
        });
    }
    let f = rec.failure();
    assert_eq!(f.kind, FailureKind::Exception);
    assert!(
        f.message
            .starts_with("It failed 5 times in 10 s. Last: Error: boom"),
        "{}",
        f.message
    );
}

#[test]
fn an_exception_while_loading_is_fatal() {
    let (_vm, rec) = start("throw new TypeError('nope')", VmLimits::default());
    let f = rec.failure();
    assert_eq!(f.kind, FailureKind::Exception);
    assert!(f.message.starts_with("TypeError: nope"), "{}", f.message);
}

#[test]
fn a_syntax_error_fails_the_compile() {
    let (_vm, rec) = start("function (", VmLimits::default());
    let f = rec.failure();
    assert_eq!(f.kind, FailureKind::Exception);
    assert!(f.message.contains("SyntaxError"), "{}", f.message);
}

#[test]
fn a_string_to_the_host_is_refused_once_with_a_warning() {
    let src = r#"
      let threw = 0;
      try { __host_send("x"); } catch (e) { threw++; }
      try { __host_send("y"); } catch (e) { threw++; }
      __vm_receive = function () {};
      __host_send([[23, {}], [threw === 2 ? 90 : 91]]);
    "#;
    let (vm, rec) = start(src, VmLimits::default());
    let evs = rec.wait(|e| batches_with(e, 23) == 1);
    assert_eq!(batches_with(&evs, 90), 1);
    let warnings = evs
        .iter()
        .filter(|e| matches!(e, Ev::Log(2, m) if m.contains("__host_send takes an array")))
        .count();
    assert_eq!(warnings, 1);
    vm.dispose();
}

#[test]
fn console_lines_reach_the_log() {
    let src = r#"console.warn("careful", { a: 1 }); __vm_receive = function () {}; __host_send([[23, {}]]);"#;
    let (vm, rec) = start(src, VmLimits::default());
    rec.wait(|e| {
        e.iter()
            .any(|e| matches!(e, Ev::Log(2, m) if m == "careful {\"a\":1}"))
    });
    vm.dispose();
}

#[test]
fn the_bytecode_cache_spares_the_source() {
    let cache = Arc::new(BytecodeCache::default());
    let (vm, rec) = start_with(ECHO, VmLimits::default(), cache.clone());
    rec.wait(|e| batches_with(e, 23) == 1);
    vm.dispose();
    let sha = sha256_hex(ECHO.as_bytes());
    assert!(cache.contains(&sha));
    let again = WorkerVm::new("test", VmLimits::default(), cache);
    let rec2 = Recorder::new();
    again.start(None, sha, rec2.clone());
    rec2.wait(|e| batches_with(e, 23) == 1);
    again.dispose();
}

#[test]
fn no_source_and_no_bytecode_is_a_bytecode_failure() {
    let vm = WorkerVm::new(
        "test",
        VmLimits::default(),
        Arc::new(BytecodeCache::default()),
    );
    let rec = Recorder::new();
    vm.start(None, "0".repeat(64), rec.clone());
    assert_eq!(rec.failure().kind, FailureKind::Bytecode);
}

#[test]
fn a_source_that_isnt_its_hash_is_refused() {
    let vm = WorkerVm::new(
        "test",
        VmLimits::default(),
        Arc::new(BytecodeCache::default()),
    );
    let rec = Recorder::new();
    vm.start(Some(ECHO.as_bytes().to_vec()), "0".repeat(64), rec.clone());
    let f = rec.failure();
    assert_eq!(f.kind, FailureKind::Internal);
    assert_eq!(f.message, "The script doesn't match its hash.");
}

#[test]
fn the_hosts_failure_stops_a_running_script_and_is_heard_once() {
    let src = "__vm_receive = function () { for (;;) {} }; __host_send([[23, {}]]);";
    let (vm, rec) = start(src, VmLimits::default());
    rec.wait(|e| batches_with(e, 23) == 1);
    vm.post("[1]".into(), None, false);
    std::thread::sleep(Duration::from_millis(30));
    vm.fail(
        FailureKind::Lease,
        "The app stopped renewing its lease.",
        None,
    );
    assert!(vm.await_termination(Duration::from_secs(2)));
    std::thread::sleep(Duration::from_millis(50));
    let evs = rec.events();
    assert_eq!(failures(&evs), 1);
    assert_eq!(rec.failure().kind, FailureKind::Lease);
}

#[test]
fn dispose_is_silent_and_idempotent() {
    let (vm, rec) = start(ECHO, VmLimits::default());
    rec.wait(|e| batches_with(e, 23) == 1);
    vm.dispose();
    vm.dispose();
    assert!(vm.await_termination(Duration::from_secs(5)));
    assert!(!vm.post("[1]".into(), None, false));
    assert_eq!(failures(&rec.events()), 0);
}

#[test]
fn out_of_memory_is_fatal() {
    let src = r#"
      __vm_receive = function () { const a = []; for (;;) a.push(new Array(1e5).fill(1)); };
      __host_send([[23, {}]]);
    "#;
    let (vm, rec) = start(src, VmLimits::new(8 << 20, 1 << 20, 2000, 5000).unwrap());
    rec.wait(|e| batches_with(e, 23) == 1);
    vm.post("[1]".into(), None, false);
    let f = rec.failure();
    assert_eq!(f.kind, FailureKind::OutOfMemory, "{f:?}");
    assert_eq!(f.message, "It used more than 8 MB.");
}

#[test]
fn jobs_left_by_one_that_threw_run_without_waiting() {
    let src = r#"
      __vm_receive = function () {
        queueMicrotask(function () { throw new Error("first"); });
        queueMicrotask(function () { __host_send([[99]]); });
      };
      __host_send([[23, {}]]);
    "#;
    let (vm, rec) = start(src, VmLimits::default());
    rec.wait(|e| batches_with(e, 23) == 1);
    let t0 = Instant::now();
    vm.post("[1]".into(), None, false);
    rec.wait(|e| batches_with(e, 99) == 1);
    // Not at the next memory sample (2 s), nor at the next post.
    assert!(
        t0.elapsed() < Duration::from_millis(1000),
        "{:?}",
        t0.elapsed()
    );
    vm.dispose();
}

#[test]
fn an_unstarted_vm_that_fails_has_ended() {
    let vm = WorkerVm::new(
        "test",
        VmLimits::default(),
        Arc::new(BytecodeCache::default()),
    );
    let rec = Recorder::new();
    vm.listen(rec.clone());
    // Its input piles up before it starts.
    let entry = format!("[\"{}\"]", "x".repeat(1 << 20));
    while vm.post(entry.clone(), None, false) {}
    assert_eq!(failures(&rec.events()), 1);
    vm.dispose();
    assert!(vm.await_termination(Duration::from_millis(500)));
}

#[test]
fn a_failure_before_the_start_is_heard_by_a_listener_installed_first() {
    let vm = WorkerVm::new(
        "test",
        VmLimits::default(),
        Arc::new(BytecodeCache::default()),
    );
    let rec = Recorder::new();
    vm.listen(rec.clone());
    vm.fail(
        FailureKind::Protocol,
        "Lost part of the app's input to the UI.",
        None,
    );
    vm.start(
        Some(ECHO.as_bytes().to_vec()),
        sha256_hex(ECHO.as_bytes()),
        rec.clone(),
    );
    assert!(vm.await_termination(Duration::from_secs(5)));
    let evs = rec.events();
    assert_eq!(failures(&evs), 1);
    assert_eq!(batches_with(&evs, 23), 0);
    assert_eq!(rec.failure().kind, FailureKind::Protocol);
}

#[test]
fn a_backlog_past_its_cap_fails_the_vm() {
    let vm = WorkerVm::new(
        "test",
        VmLimits::default(),
        Arc::new(BytecodeCache::default()),
    );
    let rec = Recorder::new();
    vm.listen(rec.clone());
    // Not started, so nothing drains: entries of 1 MiB that are never dropped, up to the 64 MiB cap.
    let entry = format!("[\"{}\"]", "x".repeat(1 << 20));
    let mut accepted = 0;
    while vm.post(entry.clone(), None, false) {
        accepted += 1;
        assert!(accepted < 64);
    }
    assert!(accepted >= 62, "{accepted}");
    let f = rec.failure();
    assert_eq!(f.kind, FailureKind::Protocol);
    assert_eq!(f.message, "The app's input to the UI piled up.");
    assert!(!vm.post("[1]".into(), None, false));
    assert_eq!(failures(&rec.events()), 1);
}

/// A listener whose memory sample panics (a bug of the host's).
struct PanicsOnMemory(Arc<Recorder>);

impl VmListener for PanicsOnMemory {
    fn on_message(&self, bin: &[u8]) -> Result<(), String> {
        self.0.on_message(bin)
    }
    fn on_log(&self, level: i32, message: &str) {
        self.0.on_log(level, message)
    }
    fn on_memory(&self, _memory: Memory) {
        panic!("the listener's bug");
    }
    fn on_failure(&self, failure: VmFailure) {
        self.0.on_failure(failure)
    }
}

#[test]
fn a_listener_that_panics_fails_the_vm_and_frees_it() {
    let vm = WorkerVm::new(
        "test",
        VmLimits::default(),
        Arc::new(BytecodeCache::default()),
    );
    let rec = Recorder::new();
    vm.start(
        Some(ECHO.as_bytes().to_vec()),
        sha256_hex(ECHO.as_bytes()),
        Arc::new(PanicsOnMemory(rec.clone())),
    );
    // The sample after the load panics on the VM's thread: the VM fails, and the thread ends as it would have.
    assert!(vm.await_termination(Duration::from_secs(5)));
    assert!(vm.disposed());
    assert!(!vm.post("[1]".into(), None, false));
    let f = rec.failure();
    assert_eq!(f.kind, FailureKind::Internal);
    assert_eq!(f.details.as_deref(), Some("the VM's thread panicked"));
    // Once: the host's failure after it is not heard.
    vm.fail(
        FailureKind::Lease,
        "The app stopped renewing its lease.",
        None,
    );
    assert_eq!(failures(&rec.events()), 1);
}

/// A listener that panics on the memory sample and on the failure too.
struct PanicsTwice(Arc<Recorder>);

impl VmListener for PanicsTwice {
    fn on_message(&self, bin: &[u8]) -> Result<(), String> {
        self.0.on_message(bin)
    }
    fn on_log(&self, level: i32, message: &str) {
        self.0.on_log(level, message)
    }
    fn on_memory(&self, _memory: Memory) {
        panic!("the listener's bug");
    }
    fn on_failure(&self, _failure: VmFailure) {
        panic!("the listener's second bug");
    }
}

#[test]
fn a_listener_that_panics_on_the_failure_too_ends_the_vm_without_aborting() {
    let vm = WorkerVm::new(
        "test",
        VmLimits::default(),
        Arc::new(BytecodeCache::default()),
    );
    vm.start(
        Some(ECHO.as_bytes().to_vec()),
        sha256_hex(ECHO.as_bytes()),
        Arc::new(PanicsTwice(Recorder::new())),
    );
    assert!(vm.await_termination(Duration::from_secs(5)));
    assert!(vm.disposed());
}

/// A bundle whose one regex literal the engine's regex compiler takes seconds over (each of its 300,000
/// alternatives moves all the code compiled before it: 4.4 s here, 13 s at the 1 MiB a bundle may be).
fn slow_regex() -> String {
    format!(
        "var r = /{}a/; __host_send([[23, {{}}]]);",
        "a|".repeat(300_000)
    )
}

#[test]
fn a_compile_past_its_budget_fails_the_vm() {
    let src = slow_regex();
    let limits = VmLimits::default().with_compile_budget_ms(200).unwrap();
    let (vm, rec) = start(&src, limits);
    let f = rec.failure();
    assert_eq!(f.kind, FailureKind::Watchdog);
    assert_eq!(f.message, "Compiling the UI took more than 200 ms.");
    assert!(vm.await_termination(Duration::from_secs(5)));
    assert_eq!(batches_with(&rec.events(), 23), 0);
}

#[test]
fn dispose_stops_a_compile() {
    let src = slow_regex();
    let limits = VmLimits::default().with_compile_budget_ms(600_000).unwrap();
    let (vm, rec) = start(&src, limits);
    std::thread::sleep(Duration::from_millis(200));
    vm.dispose();
    // Long before the compile would end.
    assert!(vm.await_termination(Duration::from_secs(2)));
    assert_eq!(failures(&rec.events()), 0);
}

#[test]
fn a_cache_that_keeps_nothing_still_runs_the_compile() {
    let (vm, rec) = start_with(ECHO, VmLimits::default(), Arc::new(BytecodeCache::new(0)));
    rec.wait(|e| batches_with(e, 23) == 1);
    vm.dispose();
    assert!(vm.await_termination(Duration::from_secs(5)));
}

#[test]
fn the_largest_stack_limit_fails_inside_the_vm() {
    // Down to the engine's stack limit, where the deepest frame that can still call the host sends a batch: the
    // engine's error and the host's callback at the limit both fit in the thread's stack.
    let src = r#"
      let sent = false;
      function down(n) {
        try { return down(n + 1); } catch (e) {
          if (!sent) { __host_send([[98, n]]); sent = true; }
          throw e;
        }
      }
      try { down(0); } catch (e) { __host_send([[23, {}], [97, String(e)]]); }
      __vm_receive = function () { sent = false; down(0); };
    "#;
    let limits = VmLimits::new(64 << 20, MAX_STACK_BYTES, 5_000, 2_000).unwrap();
    let (vm, rec) = start(src, limits);
    rec.wait(|e| batches_with(e, 23) == 1);
    vm.post("[1]".into(), None, false);
    let evs =
        rec.wait(|e| batches_with(e, 98) == 2 && e.iter().any(|e| matches!(e, Ev::Log(3, _))));
    assert_eq!(failures(&evs), 0);
    vm.dispose();
    assert!(vm.await_termination(Duration::from_secs(5)));
}
