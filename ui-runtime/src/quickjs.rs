//! A QuickJS VM for a worker's UI script, over the vendored C ABI (`vendor/iiiui/iiiui.h`, ABI 1): one runtime
//! and one context, with its own heap, memory limit, stack limit and CPU deadline; the ECMAScript built-ins and no
//! I/O. The port of the iii app's `QuickJs.swift`; [`crate::vm::WorkerVm`] is the VM on top of it.
//!
//! The script and the host talk through one channel each way: the script calls `__host_send(x)`, which reaches the
//! host sink synchronously (an array as one bin-v1 message, [`Kind::BinV1`]; a string, [`Kind::Text`]; bytes,
//! [`Kind::Bytes`]); [`QuickJs::deliver_text`] calls the script's `__vm_receive(x)`. With [`HOST_GLOBALS`] the
//! script also has console (to the log sink), the timers ([`QuickJs::run_timers`]), queueMicrotask and
//! performance.now; with [`NO_EVAL`] it can't turn text into code, and [`QuickJs::compile`] refuses: compile in
//! another VM and [`QuickJs::run_bytecode`] here.
//!
//! Not thread-safe: one thread at a time uses a VM. Only the deadline may be set from another thread, through
//! [`RawVm`] while the VM is alive.

use std::ffi::{CStr, CString, c_int, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;

use crate::ffi;

/// `IIIUI_NO_EVAL`: eval() and the Function constructors throw.
pub const NO_EVAL: u32 = ffi::IIIUI_NO_EVAL;
/// `IIIUI_HOST_GLOBALS`: console, the timers, queueMicrotask, performance.now.
pub const HOST_GLOBALS: u32 = ffi::IIIUI_HOST_GLOBALS;

/// `iiiui_log_level`.
pub const LOG_DEBUG: i32 = ffi::IIIUI_LOG_DEBUG;
pub const LOG_INFO: i32 = ffi::IIIUI_LOG_INFO;
pub const LOG_WARN: i32 = ffi::IIIUI_LOG_WARN;
pub const LOG_ERROR: i32 = ffi::IIIUI_LOG_ERROR;

/// What `__host_send` got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Bytes,
    BinV1,
}

impl Kind {
    fn of(raw: ffi::iiiui_kind) -> Self {
        match raw {
            ffi::IIIUI_TEXT => Kind::Text,
            ffi::IIIUI_BIN_V1 => Kind::BinV1,
            _ => Kind::Bytes,
        }
    }
}

/// The outcome of a call that did not end in `IIIUI_OK`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Exception,
    Interrupted,
    OutOfMemory,
    Invalid,
}

/// A call that did not end in `IIIUI_OK`; `message` is the script's error and stack, or the engine's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptError {
    pub status: Status,
    pub message: String,
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ScriptError {}

/// A subset of the engine's JSMemoryUsage, in bytes and counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Memory {
    pub malloc_size: i64,
    pub malloc_limit: i64,
    pub memory_used_size: i64,
    pub object_count: i64,
}

/// Receives `__host_send(x)`; return false to refuse it (the script's call throws).
pub type HostSink = Box<dyn FnMut(&[u8], Kind) -> bool>;
/// Receives `console.*`: the level (`LOG_DEBUG`…`LOG_ERROR`) and the line.
pub type LogSink = Box<dyn FnMut(i32, &str)>;

struct Callbacks {
    host: Option<HostSink>,
    log: Option<LogSink>,
}

/// The engine compiled in, "quickjs 2026-06-04": bytecode is valid only for the same one and [`abi`].
pub fn engine() -> &'static str {
    static ENGINE: OnceLock<String> = OnceLock::new();
    ENGINE.get_or_init(|| {
        // SAFETY: iiiui_engine returns a static NUL-terminated string.
        unsafe { CStr::from_ptr(ffi::iiiui_engine()) }
            .to_string_lossy()
            .into_owned()
    })
}

/// `IIIUI_ABI` of the library linked in.
pub fn abi() -> i32 {
    // SAFETY: no arguments, no state.
    unsafe { ffi::iiiui_abi() }
}

/// Bytecode from [`QuickJs::compile`], the only bytes [`QuickJs::run_bytecode`] takes: the engine does not verify
/// what it reads (app D6), so only this build's own compile may make one. Valid on any VM of this build.
pub struct Bytecode(Vec<u8>);

/// A VM's pointer, for the one call that is safe from another thread ([`RawVm::set_deadline`]). Valid only while
/// its [`QuickJs`] is alive: the owner clears it (under its own lock) before the VM is dropped.
#[derive(Clone, Copy)]
pub struct RawVm(*mut ffi::iiiui_vm);

// SAFETY: only iiiui_vm_set_deadline goes through it, the ABI's one thread-safe call, and only while the VM lives.
unsafe impl Send for RawVm {}

impl RawVm {
    /// The CPU watchdog from any thread; false when the C side's watchdog thread can't start.
    ///
    /// # Safety
    /// The VM must still be alive (not dropped).
    pub unsafe fn set_deadline(self, ns_from_now: u64) -> bool {
        // SAFETY: the caller guarantees the VM is alive; the call itself is thread-safe.
        unsafe { ffi::iiiui_vm_set_deadline(self.0, ns_from_now) == 0 }
    }
}

pub struct QuickJs {
    vm: *mut ffi::iiiui_vm,
    callbacks: *mut Callbacks,
}

unsafe extern "C" fn host_trampoline(
    opaque: *mut c_void,
    data: *const u8,
    len: usize,
    kind: ffi::iiiui_kind,
) -> c_int {
    // SAFETY: opaque is the Callbacks box this VM owns; the VM calls back only on its own thread, during a call.
    let callbacks = unsafe { &mut *(opaque as *mut Callbacks) };
    let Some(host) = callbacks.host.as_mut() else {
        return 1;
    };
    let bytes: &[u8] = if len == 0 || data.is_null() {
        &[]
    } else {
        // SAFETY: the C side passes len valid bytes for the duration of the call.
        unsafe { std::slice::from_raw_parts(data, len) }
    };
    match catch_unwind(AssertUnwindSafe(|| host(bytes, Kind::of(kind)))) {
        Ok(true) => 0,
        _ => 1,
    }
}

unsafe extern "C" fn log_trampoline(
    opaque: *mut c_void,
    level: ffi::iiiui_log_level,
    utf8: *const u8,
    len: usize,
) {
    // SAFETY: as host_trampoline.
    let callbacks = unsafe { &mut *(opaque as *mut Callbacks) };
    let Some(log) = callbacks.log.as_mut() else {
        return;
    };
    let line = if len == 0 || utf8.is_null() {
        String::new()
    } else {
        // SAFETY: the C side passes len valid bytes for the duration of the call.
        String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(utf8, len) }).into_owned()
    };
    let _ = catch_unwind(AssertUnwindSafe(|| log(level, &line)));
}

/// How a VM is made: [`QuickJs::new`].
pub struct Options {
    pub memory_limit: usize,
    /// Below the VM thread's stack, so the engine's own check fires before the thread's guard page.
    pub max_stack_size: usize,
    pub flags: u32,
    /// The largest bin-v1 message `__host_send` sends; 0 = the ABI's default, 8 MiB.
    pub max_message_bytes: usize,
    pub host: Option<HostSink>,
    pub log: Option<LogSink>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            memory_limit: 64 << 20,
            max_stack_size: 256 << 10,
            flags: 0,
            max_message_bytes: 0,
            host: None,
            log: None,
        }
    }
}

impl QuickJs {
    /// `OutOfMemory` when the engine can't allocate the runtime (or `memory_limit` is below 1 MiB).
    pub fn new(options: Options) -> Result<Self, ScriptError> {
        let has_host = options.host.is_some();
        let has_log = options.log.is_some();
        let callbacks = Box::into_raw(Box::new(Callbacks {
            host: options.host,
            log: options.log,
        }));
        let config = ffi::iiiui_config {
            memory_limit: options.memory_limit,
            max_stack_size: options.max_stack_size,
            host: if has_host {
                Some(host_trampoline)
            } else {
                None
            },
            host_opaque: callbacks as *mut c_void,
            flags: options.flags,
            log: if has_log { Some(log_trampoline) } else { None },
            max_message_bytes: options.max_message_bytes,
        };
        // SAFETY: config is a valid iiiui_config; host_opaque outlives the VM (freed in Drop after it).
        let vm = unsafe { ffi::iiiui_vm_new(&config) };
        if vm.is_null() {
            // SAFETY: the box was never handed to a live VM.
            drop(unsafe { Box::from_raw(callbacks) });
            return Err(ScriptError {
                status: Status::OutOfMemory,
                message: "QuickJS: could not create a runtime".into(),
            });
        }
        Ok(Self { vm, callbacks })
    }

    /// The pointer for [`RawVm::set_deadline`] from another thread.
    pub fn raw(&self) -> RawVm {
        RawVm(self.vm)
    }

    /// Compiles a script without running it; the bytecode runs with [`run_bytecode`](Self::run_bytecode) on any VM
    /// of this build.
    pub fn compile(&mut self, source: &[u8], name: &str) -> Result<Bytecode, ScriptError> {
        let name = CString::new(name.replace('\0', "")).unwrap_or_default();
        // SAFETY: source is valid for its length; name is NUL-terminated.
        let st = unsafe {
            ffi::iiiui_vm_compile(self.vm, source.as_ptr().cast(), source.len(), name.as_ptr())
        };
        self.ok(st)?;
        Ok(Bytecode(self.result()))
    }

    /// Evaluates a classic script (tests; the app's VM never evaluates source).
    pub fn eval(&mut self, source: &[u8], name: &str) -> Result<String, ScriptError> {
        let name = CString::new(name.replace('\0', "")).unwrap_or_default();
        // SAFETY: as compile.
        let st = unsafe {
            ffi::iiiui_vm_eval(self.vm, source.as_ptr().cast(), source.len(), name.as_ptr())
        };
        self.ok(st)?;
        Ok(String::from_utf8_lossy(&self.result()).into_owned())
    }

    /// Runs bytecode from [`compile`](Self::compile) (the engine does not verify it; [`Bytecode`] is only ever
    /// this build's compile).
    pub fn run_bytecode(&mut self, code: &Bytecode) -> Result<(), ScriptError> {
        let code = &code.0;
        // SAFETY: code is valid for its length and was compiled by this build (Bytecode's only maker).
        let st = unsafe { ffi::iiiui_vm_run_bytecode(self.vm, code.as_ptr(), code.len()) };
        self.ok(st)
    }

    /// Runs the pending promise jobs; returns how many ran.
    pub fn run_jobs(&mut self) -> Result<i32, ScriptError> {
        let mut n: c_int = 0;
        // SAFETY: a live VM on its thread.
        let st = unsafe { ffi::iiiui_vm_run_jobs(self.vm, &mut n) };
        self.ok(st)?;
        Ok(n)
    }

    /// True when promise jobs are pending.
    pub fn has_jobs(&mut self) -> bool {
        // SAFETY: a live VM on its thread.
        unsafe { ffi::iiiui_vm_has_jobs(self.vm) != 0 }
    }

    /// `HOST_GLOBALS`: runs the timers that are due now; returns how many ran.
    pub fn run_timers(&mut self) -> Result<i32, ScriptError> {
        let mut n: c_int = 0;
        // SAFETY: a live VM on its thread.
        let st = unsafe { ffi::iiiui_vm_run_timers(self.vm, &mut n) };
        self.ok(st)?;
        Ok(n)
    }

    /// Nanoseconds until the next timer is due; 0 when one is due; -1 when there is none.
    pub fn next_timer(&mut self) -> i64 {
        // SAFETY: a live VM on its thread.
        unsafe { ffi::iiiui_vm_next_timer(self.vm) }
    }

    /// Calls the script's `__vm_receive(text)` with text already in UTF-8.
    pub fn deliver_text(&mut self, utf8: &[u8]) -> Result<(), ScriptError> {
        // SAFETY: utf8 is valid for its length.
        let st =
            unsafe { ffi::iiiui_vm_deliver(self.vm, utf8.as_ptr(), utf8.len(), ffi::IIIUI_TEXT) };
        self.ok(st)
    }

    /// The CPU watchdog: a script still running `ns_from_now` ns from now is interrupted; 0 clears it; 1 stops it
    /// now. False when the C side's watchdog thread can't start: the deadline then holds only at the engine's polls.
    pub fn set_deadline(&mut self, ns_from_now: u64) -> bool {
        // SAFETY: a live VM.
        unsafe { ffi::iiiui_vm_set_deadline(self.vm, ns_from_now) == 0 }
    }

    /// Runs the cycle collector.
    pub fn gc(&mut self) {
        // SAFETY: a live VM on its thread.
        unsafe { ffi::iiiui_vm_gc(self.vm) }
    }

    pub fn memory(&mut self) -> Memory {
        let mut m = ffi::iiiui_memory::default();
        // SAFETY: a live VM on its thread; m is a valid out pointer.
        unsafe { ffi::iiiui_vm_memory(self.vm, &mut m) };
        Memory {
            malloc_size: m.malloc_size,
            malloc_limit: m.malloc_limit,
            memory_used_size: m.memory_used_size,
            object_count: m.obj_count,
        }
    }

    /// The result of the last call: a string, bytecode or an error message.
    fn result(&self) -> Vec<u8> {
        let mut len: usize = 0;
        // SAFETY: a live VM; the result stays valid until the next call on it, and is copied at once.
        let p = unsafe { ffi::iiiui_vm_result(self.vm, &mut len) };
        if p.is_null() || len == 0 {
            return Vec::new();
        }
        // SAFETY: the C side owns len valid bytes at p.
        unsafe { std::slice::from_raw_parts(p, len) }.to_vec()
    }

    fn ok(&self, st: ffi::iiiui_status) -> Result<(), ScriptError> {
        let status = match st {
            ffi::IIIUI_OK => return Ok(()),
            ffi::IIIUI_EXCEPTION => Status::Exception,
            ffi::IIIUI_INTERRUPTED => Status::Interrupted,
            ffi::IIIUI_OUT_OF_MEMORY => Status::OutOfMemory,
            _ => Status::Invalid,
        };
        Err(ScriptError {
            status,
            message: String::from_utf8_lossy(&self.result()).into_owned(),
        })
    }
}

impl Drop for QuickJs {
    fn drop(&mut self) {
        // SAFETY: the VM and its callbacks box are this object's; the VM goes first, so no callback runs after.
        unsafe {
            ffi::iiiui_vm_free(self.vm);
            drop(Box::from_raw(self.callbacks));
        }
    }
}
