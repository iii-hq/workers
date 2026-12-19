// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent A. Host and process identity for reclaim (P47, P48) and the
//! memory watchdog's sample (P42).

use super::super::{HostId, ProcId, unsupported};
use std::io;

/// `IOPlatformUUID` (IOKit `IOPlatformExpertDevice`), `kern.bootsessionuuid`,
/// `pidns` 0.
pub(in crate::sealed::platform) fn host_id() -> io::Result<HostId> {
    Err(unsupported("sealed host identity"))
}

/// `proc_pidinfo(PROC_PIDTBSDINFO)`: `pbi_start_tvsec * 1_000_000 +
/// pbi_start_tvusec`; `SZOMB` is `Zombie`; `ESRCH` is `None`.
pub(in crate::sealed::platform) fn proc_id(_pid: u32) -> io::Result<Option<ProcId>> {
    Err(unsupported("sealed process identity"))
}

/// `proc_pid_rusage(RUSAGE_INFO_V2)` `ri_phys_footprint`; `ESRCH` is `None`.
pub(in crate::sealed::platform) fn memory_footprint(_pid: u32) -> io::Result<Option<u64>> {
    Err(unsupported("sealed memory footprint"))
}
