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
/// device threads, queues, ~65 pipes and 3 kqueues after `enter()`). Agent
/// A measures it on the Mac and sets the final value.
pub(crate) const VMM_OVERHEAD_MIB: u64 = 256;

/// How often the watchdog samples the VMM.
pub(crate) const WATCH_PERIOD: Duration = Duration::from_millis(500);

/// P42: the most host memory a VMM with `memory_mib` of guest RAM may use:
/// guest RAM plus [`VMM_OVERHEAD_MIB`], in bytes.
pub(crate) fn memory_limit_bytes(memory_mib: u32) -> u64 {
    (u64::from(memory_mib) + VMM_OVERHEAD_MIB) << 20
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
             (memory_mb + {VMM_OVERHEAD_MIB} MiB): the macOS memory watchdog ended it",
            self.footprint >> 20,
            self.limit >> 20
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

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_watchdog_returns_on_a_footprint_over_the_limit() {
        let over = watch_memory(std::process::id(), 0).await.unwrap();
        assert!(over.footprint > 0);
        assert_eq!(over.limit, 0);
    }

    #[test]
    fn the_memory_limit_is_guest_ram_plus_overhead() {
        assert_eq!(memory_limit_bytes(512), (512 + VMM_OVERHEAD_MIB) << 20);
        let over = MemoryOver {
            footprint: 900 << 20,
            limit: memory_limit_bytes(512),
        };
        assert!(over.to_string().contains("900 MiB"));
    }
}
