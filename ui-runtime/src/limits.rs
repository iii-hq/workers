//! The caps of one VM (the app's `VmLimits.swift`, the catalogue's `limits`): the engine heap, the native stack the
//! engine may use, the CPU budget of the load (evaluating the bundle and its first microtasks) and of each step of a
//! turn (one delivery, the due timers, the microtasks).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VmLimits {
    pub heap_bytes: usize,
    pub stack_bytes: usize,
    pub load_budget_ms: u64,
    pub step_budget_ms: u64,
    /// The compile of an uncached bundle, here only (the app compiles without a deadline): far more than a real
    /// bundle takes, less than a pathological one can (a regex literal's alternatives cost the engine's regex
    /// compiler quadratic time: 13 s for a bundle of 1 MiB).
    pub compile_budget_ms: u64,
}

impl Default for VmLimits {
    /// The catalogue's limits.
    fn default() -> Self {
        Self {
            heap_bytes: 64 << 20,
            stack_bytes: 1 << 20,
            load_budget_ms: 2_000,
            step_budget_ms: 250,
            compile_budget_ms: COMPILE_BUDGET_MS,
        }
    }
}

impl VmLimits {
    /// Other caps (the tests'); an error when one is out of range.
    pub fn new(
        heap_bytes: usize,
        stack_bytes: usize,
        load_budget_ms: u64,
        step_budget_ms: u64,
    ) -> Result<Self, String> {
        if load_budget_ms == 0 || step_budget_ms == 0 {
            return Err("VmLimits must be positive".into());
        }
        if load_budget_ms > MAX_BUDGET_MS || step_budget_ms > MAX_BUDGET_MS {
            return Err(format!("a budget must be at most {MAX_BUDGET_MS} ms"));
        }
        // The C side refuses a smaller heap (IIIUI_MIN_MEMORY_LIMIT): the context alone takes ~150 KiB.
        if heap_bytes < MIN_HEAP_BYTES {
            return Err(format!("heap_bytes must be at least {MIN_HEAP_BYTES}"));
        }
        // The engine's own check has to fire before the thread's guard page.
        if stack_bytes == 0 || stack_bytes > MAX_STACK_BYTES {
            return Err(format!(
                "stack_bytes must be at most {MAX_STACK_BYTES} (the VM thread's {THREAD_STACK_BYTES} less \
                 {STACK_RESERVE_BYTES})"
            ));
        }
        Ok(Self {
            heap_bytes,
            stack_bytes,
            load_budget_ms,
            step_budget_ms,
            compile_budget_ms: COMPILE_BUDGET_MS,
        })
    }

    /// Another compile budget (the tests').
    pub fn with_compile_budget_ms(self, compile_budget_ms: u64) -> Result<Self, String> {
        if compile_budget_ms == 0 || compile_budget_ms > MAX_BUDGET_MS {
            return Err(format!(
                "the compile budget must be positive and at most {MAX_BUDGET_MS} ms"
            ));
        }
        Ok(Self {
            compile_budget_ms,
            ..self
        })
    }
}

/// The compile budget of an uncached bundle (see [`VmLimits::compile_budget_ms`]).
pub const COMPILE_BUDGET_MS: u64 = 5_000;

/// The longest load or step budget: an hour.
pub const MAX_BUDGET_MS: u64 = 3_600_000;
/// The smallest heap a VM accepts (`IIIUI_MIN_MEMORY_LIMIT`).
pub const MIN_HEAP_BYTES: usize = 1 << 20;
/// The VM thread's stack: a thread of its own, 2 MiB, as on the device.
pub const THREAD_STACK_BYTES: usize = 2 << 20;
/// What `stack_bytes` leaves of the thread's stack at least. The engine counts its limit from where each call
/// enters it, below the thread's own frames, and needs room past the limit to raise its stack error; a host
/// callback (`__host_send`, `console`) made at the limit runs past it too. The tests run a VM at the largest limit.
pub const STACK_RESERVE_BYTES: usize = 512 << 10;
/// The largest `stack_bytes` [`VmLimits::new`] takes.
pub const MAX_STACK_BYTES: usize = THREAD_STACK_BYTES - STACK_RESERVE_BYTES;
/// Host→VM entries waiting for the next turn (the catalogue's `limits.maxPendingHostEntries`).
pub const MAX_PENDING_HOST_ENTRIES: usize = 2000;
/// What the entries waiting for a VM may hold at most ([`crate::queue::HostQueue::bytes`]), the ones that are
/// never dropped included, and with the runtime's posts held for a missing one: past it the VM fails
/// (`protocol`). The engine's own; the app has no such cap.
pub const MAX_PENDING_HOST_BYTES: usize = 64 << 20;
/// Entries one turn delivers at most; the rest wait for the next turn.
pub const MAX_ENTRIES_PER_TURN: usize = 256;
/// The largest VM→host message (the catalogue's `limits.maxMessageBytes`): `__host_send` throws RangeError past it.
pub const MAX_MESSAGE_BYTES: usize = 8 << 20;
/// How often a VM that ran something samples its memory.
pub const MEMORY_SAMPLE_MS: u64 = 2_000;
/// A sample whose engine heap passes this share of `heap_bytes` is out of memory.
pub const MEMORY_FATAL_SHARE: f64 = 0.95;
/// This many uncaught exceptions in turns within `EXCEPTION_WINDOW_MS` are fatal (fewer are logged).
pub const EXCEPTIONS_FATAL: usize = 5;
pub const EXCEPTION_WINDOW_MS: u64 = 10_000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stack_limit_leaves_the_reserve() {
        assert!(VmLimits::new(64 << 20, VmLimits::default().stack_bytes, 1, 1).is_ok());
        assert!(VmLimits::new(64 << 20, MAX_STACK_BYTES, 1, 1).is_ok());
        assert!(VmLimits::new(64 << 20, MAX_STACK_BYTES + 1, 1, 1).is_err());
        assert!(VmLimits::new(64 << 20, THREAD_STACK_BYTES - 1, 1, 1).is_err());
        assert!(VmLimits::new(64 << 20, 0, 1, 1).is_err());
    }
}
