// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent B1. The second layer of the sealed VMM on macOS (P30-P35,
//! P39, P45): what namespaces, seccomp and the cgroup do on Linux.
use super::unsupported;
use std::io;
use std::os::fd::OwnedFd;

/// `main`'s first statement for `__sealed-vmm`: `ptrace(PT_DENY_ATTACH)`,
/// stderr to `/dev/null`, refuse euid 0 and a set-ID binary. `false` only
/// when a step fails (the caller exits 1). Other modes: `true`, no change.
pub(in crate::cli::sealed_vm) fn deny_attach_first(arg1: Option<&std::ffi::OsStr>) -> bool {
    // Not done yet: only the VMM mode fails (closed); every other mode runs.
    arg1 != Some(std::ffi::OsStr::new(crate::cli::sealed_vm::VMM_MODE))
}

/// P39: kqueue `EVFILT_PROC NOTE_EXIT` on `parent`, then `getppid()` must
/// still be `parent`. The returned kqueue is the VMM's parent watch.
pub(in crate::cli::sealed_vm) fn watch_parent(parent: i32) -> io::Result<OwnedFd> {
    let _ = parent;
    Err(unsupported("sealed VMM parent watch"))
}

/// P45: `RLIMIT_CORE 0`, `RLIMIT_NOFILE 2048`.
pub(in crate::cli::sealed_vm) fn limits() -> io::Result<()> {
    Err(unsupported("sealed VMM limits"))
}

/// `sandbox_init` with `profile` (Seatbelt SBPL text). A failure is the
/// `F` stage (`VmStage::Seccomp`): no VM runs.
pub(in crate::cli::sealed_vm) fn apply_profile(profile: &str) -> io::Result<()> {
    let _ = profile;
    Err(unsupported("sealed VMM Seatbelt profile"))
}
