// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent A. Host resource limits of a sealed VM where the host has no
//! cgroup (macOS, owner decisions on P42 and P43, design section 7). Linux
//! caps the VMM with its delegated cgroup leaf (`cgroup.rs`) and uses none
//! of this.
// R8 skeleton: the callers land with agent A; the integration removes this.
#![allow(dead_code)]

use std::fmt;
use std::io;
use std::time::Duration;

/// What the VMM process may use on top of the guest RAM (its own code,
/// device threads, queues, ~65 pipes and 3 kqueues after `enter()`).
/// Measured on an M-series Mac (macOS 15.8, the S0 msb_krun VMM, idle
/// guest): the VMM's own footprint is 29-30 MB; `phys_footprint` with the
/// touched guest pages is 67 MB (512 MiB, 1 vCPU) and 109 MB (2048 MiB,
/// 4 vCPUs). 256 MiB leaves room for the grant devices' buffers.
pub(crate) const VMM_OVERHEAD_MIB: u64 = 256;

/// macOS test and dev builds only (`debug_assertions`): a number of MiB (1 or more) in
/// this variable replaces [`VMM_OVERHEAD_MIB`], so a test can pass the limit
/// with a small guest. The daemon passes it on to the boot owner. A release
/// build never reads it.
pub(crate) const OVERHEAD_ENV: &str = "III_SEALED_WATCHDOG_OVERHEAD_MIB";

/// [`VMM_OVERHEAD_MIB`], or the test override ([`OVERHEAD_ENV`]).
pub(crate) fn overhead_mib() -> u64 {
    #[cfg(all(debug_assertions, sealed_hvf))]
    if let Some(mib) = std::env::var(OVERHEAD_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&mib| (1..=1 << 20).contains(&mib))
    {
        return mib;
    }
    VMM_OVERHEAD_MIB
}

/// How often the watchdog samples the VMM.
pub(crate) const WATCH_PERIOD: Duration = Duration::from_millis(500);

/// P42: the most host memory a VMM with `memory_mib` of guest RAM may use:
/// guest RAM plus [`VMM_OVERHEAD_MIB`] ([`overhead_mib`]), in bytes.
pub(crate) fn memory_limit_bytes(memory_mib: u32) -> u64 {
    (u64::from(memory_mib) + overhead_mib()) << 20
}

/// The typed end of a run that the memory watchdog killed. The boot owner
/// records it like its other sealed ends; its text is the run's end reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MemoryOver {
    /// The sample that passed the limit (`platform::memory_footprint`).
    pub(crate) footprint: u64,
    pub(crate) limit: u64,
}

impl fmt::Display for MemoryOver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the sealed VM used {} MiB of host memory, over its limit of {} MiB \
             (memory_mb + {} MiB): the macOS memory watchdog ended it",
            self.footprint >> 20,
            self.limit >> 20,
            overhead_mib()
        )
    }
}

impl std::error::Error for MemoryOver {}

/// P42: samples `pid` (the VMM) every [`WATCH_PERIOD`] and returns when its
/// footprint passes `limit`. The caller (the boot owner, the VMM's parent)
/// then kills the VMM and records the end as [`MemoryOver`]. An error: the
/// sample failed, or `NotFound` once no process has `pid`. The caller drops
/// this watch before it reaps the VMM: after the reap the pid can be
/// another process's.
pub(crate) async fn watch_memory(pid: u32, limit: u64) -> io::Result<MemoryOver> {
    loop {
        match crate::sealed::platform::memory_footprint(pid)? {
            None => return Err(io::ErrorKind::NotFound.into()),
            Some(footprint) if footprint > limit => return Ok(MemoryOver { footprint, limit }),
            Some(_) => tokio::time::sleep(WATCH_PERIOD).await,
        }
    }
}

/// P42 in the boot owner: waits for the VMM's spawn
/// (`staging::record::spawned_vmm`), then watches it against
/// `memory_mib` + [`VMM_OVERHEAD_MIB`]. Returns only when the run must end:
/// the error holds [`MemoryOver`], or the VMM cannot be sampled (fail
/// closed). Once the VMM is gone it never returns: the VMM's own end decides.
#[cfg(any(sealed_hvf, all(test, target_os = "linux")))]
pub(crate) async fn watch_vmm(memory_mib: u32) -> io::Error {
    let vmm = crate::sealed::staging::record::spawned_vmm().await;
    watch_process(vmm, memory_limit_bytes(memory_mib)).await
}

/// [`watch_memory`] on `vmm`, by identity: a sample counts only while `pid`
/// still has the start of `vmm` (after the VMM's reap the pid can be
/// another process's).
#[cfg(any(sealed_hvf, all(test, target_os = "linux")))]
async fn watch_process(vmm: crate::sealed::platform::ProcId, limit: u64) -> io::Error {
    let same = || {
        crate::sealed::platform::proc_id(vmm.pid)
            .map(|now| now.is_some_and(|now| now.start == vmm.start))
    };
    match watch_memory(vmm.pid, limit).await {
        Ok(over) => match same() {
            Ok(true) => return io::Error::other(over),
            Ok(false) => (),
            Err(e) => return e,
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        // A failed sample of a VMM that is gone is no failure.
        Err(e) if !matches!(same(), Ok(false)) => {
            return io::Error::other(format!(
                "the macOS memory watchdog cannot sample the VMM: {e}"
            ));
        }
        Err(_) => (),
    }
    std::future::pending().await
}

/// P43: whole vCPUs for a CPU request, rounded up (macOS has no CPU quota).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Vcpus {
    pub(crate) count: u32,
    /// The request was fractional: Compose logs a warning, the docs say so.
    pub(crate) rounded_up: bool,
}

/// `requested` CPUs as whole vCPUs, at least 1; `None` for a value that is
/// not a finite positive number or does not fit.
pub(crate) fn whole_vcpus(requested: f64) -> Option<Vcpus> {
    if !requested.is_finite() || requested <= 0.0 || requested > f64::from(u32::MAX) {
        return None;
    }
    let count = requested.ceil() as u32;
    Some(Vcpus {
        count: count.max(1),
        rounded_up: requested.fract() != 0.0,
    })
}

/// The warning line for a rounded request (Compose log and adapter log).
pub(crate) fn rounded_warning(requested: f64, vcpus: Vcpus) -> String {
    format!(
        "cpus {requested} is not a whole number: on macOS a sealed VM gets {} whole vCPUs \
         (rounded up; macOS has no CPU quota)",
        vcpus.count
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_cpus_round_up() {
        let v = |r| whole_vcpus(r).map(|v| (v.count, v.rounded_up)).unwrap();
        assert_eq!(v(0.5), (1, true));
        assert_eq!(v(1.0), (1, false));
        assert_eq!(v(2.25), (3, true));
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(whole_vcpus(bad), None);
        }
        assert!(rounded_warning(0.5, whole_vcpus(0.5).unwrap()).contains("1 whole vCPUs"));
    }

    #[tokio::test]
    async fn the_watchdog_returns_on_a_footprint_over_the_limit() {
        let over = watch_memory(std::process::id(), 0).await.unwrap();
        assert!(over.footprint > 0);
        assert_eq!(over.limit, 0);
    }

    /// The sample follows what a process touches (`phys_footprint` on
    /// macOS): 384 MiB more passes a limit 128 MiB over the start.
    #[cfg(any(target_os = "linux", sealed_hvf))]
    #[tokio::test]
    async fn the_watchdog_sees_a_process_grow() {
        use crate::sealed::platform::{memory_footprint, proc_id};
        let me = proc_id(std::process::id()).unwrap().unwrap();
        let limit = memory_footprint(me.pid).unwrap().unwrap() + (128 << 20);
        let grown = vec![1u8; 384 << 20];
        let over =
            tokio::time::timeout(std::time::Duration::from_secs(10), watch_process(me, limit))
                .await
                .unwrap();
        let over = *over.into_inner().unwrap().downcast::<MemoryOver>().unwrap();
        assert!(over.footprint > limit, "{over}");
        drop(std::hint::black_box(grown));
    }

    /// A live process past the limit ends the run with [`MemoryOver`]; a
    /// gone one, or a pid with another start, never does.
    #[cfg(any(target_os = "linux", sealed_hvf))]
    #[tokio::test]
    async fn the_vmm_watch_counts_only_the_recorded_process() {
        use crate::sealed::platform::{ProcId, proc_id};
        use std::time::Duration;
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let vmm = proc_id(child.id()).unwrap().unwrap();
        let over = watch_process(vmm, 0).await;
        assert!(over.into_inner().unwrap().is::<MemoryOver>());
        // Another start on the same pid: not this VMM.
        let other = ProcId {
            start: vmm.start + 1,
            ..vmm
        };
        let watch = tokio::time::timeout(Duration::from_secs(2), watch_process(other, 0));
        assert!(watch.await.is_err());
        child.kill().unwrap();
        child.wait().unwrap();
        let watch = tokio::time::timeout(Duration::from_secs(2), watch_process(vmm, 0));
        assert!(watch.await.is_err());
    }

    #[test]
    fn the_memory_limit_is_guest_ram_plus_overhead() {
        assert_eq!(memory_limit_bytes(512), (512 + overhead_mib()) << 20);
        let over = MemoryOver {
            footprint: 900 << 20,
            limit: memory_limit_bytes(512),
        };
        assert!(over.to_string().contains("900 MiB"));
    }
}
