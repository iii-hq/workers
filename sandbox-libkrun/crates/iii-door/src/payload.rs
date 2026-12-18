//! The payload descriptor (design sections 4.2, 12; review M1, H2).
//!
//! ```text
//! payload-fd ── check_sealed: memfd, regular, seals ⊇ WRITE|GROW|SHRINK|SEAL, 64 B <= size <= 256 MiB, owner x bit
//!   role vmm  ── hash(payload-fd)  ───────────────────────────────┐
//!   role jail ── private_copy ── hash(copy) ──────────────────────┤  pread [0, st_size), ELF header from the same pass
//!                                                                 └─> sha256 → verify::admit → exec that fd
//! ```
//!
//! - The size is `fstat.st_size` taken once after the seal check (the seals
//!   fix it); the hash reads `[0, size)` with `pread` only, never the shared
//!   file offset; a short read is [`DoorError::PayloadRead`].
//! - `F_SEAL_FUTURE_WRITE` alone is not enough: `F_SEAL_WRITE` is required.
//! - Role `jail`: the door copies into its own memfd
//!   (`MFD_CLOEXEC|MFD_ALLOW_SEALING|MFD_EXEC`, name [`COPY_NAME`]), seals it
//!   with [`REQUIRED_SEALS`], sets mode [`COPY_MODE`], drops every writable
//!   descriptor of it, then hashes and execs THAT copy (never the caller's
//!   descriptor): unreadable at exec, so the payload stays non-dumpable.
//! - Role `vmm`: no copy (132 MiB, pages shared through the adapter's one
//!   memfd); the payload sets `PR_SET_DUMPABLE 0` first (accepted residual).
//! - `check` and exec call the same [`crate::exec::admit`].

use crate::{arch::Arch, error::DoorError};
use std::os::fd::{BorrowedFd, OwnedFd};

/// The largest payload.
pub const PAYLOAD_MAX: u64 = 256 * 1024 * 1024;
/// The seals the payload (and the jail copy) must hold.
pub const REQUIRED_SEALS: i32 =
    libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
/// The mode of the jail copy: execute only for its owner.
pub const COPY_MODE: u32 = 0o100;
/// The memfd name of the jail copy (`/proc/<pid>/exe` shows `/memfd:iii-jail (deleted)`).
pub const COPY_NAME: &std::ffi::CStr = c"iii-jail";

/// Refuse when `/proc/sys/vm/memfd_noexec` is 2 ([`DoorError::MemfdNoexec`]).
pub fn check_memfd_exec_allowed() -> Result<(), DoorError> {
    unimplemented!("iii-door crate: memfd_noexec")
}

/// The seal, type, mode and size checks; returns the size.
pub fn check_sealed(fd: BorrowedFd<'_>) -> Result<u64, DoorError> {
    let _ = fd;
    unimplemented!("iii-door crate: sealed memfd check")
}

/// Role `jail`: the door's own sealed copy of `[0, size)` of `fd`.
pub fn private_copy(fd: BorrowedFd<'_>, size: u64) -> Result<OwnedFd, DoorError> {
    let _ = (fd, size);
    unimplemented!("iii-door crate: private copy")
}

/// SHA-256 of `[0, size)` of `fd` by `pread`, and the native-ELF check of
/// its first [`crate::arch::ELF_HEADER_LEN`] bytes for `arch`.
pub fn hash(fd: BorrowedFd<'_>, size: u64, arch: Arch) -> Result<[u8; 32], DoorError> {
    let _ = (fd, size, arch);
    unimplemented!("iii-door crate: pread hash")
}
