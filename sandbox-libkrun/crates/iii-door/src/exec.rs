//! The one path for `check` and exec (design sections 4.3, 4.4, 12, review
//! M1, L1).
//!
//! ```text
//! admit(request): entry checks ─ env rule ─ fds (CLOEXEC) ─ native arch ─ memfd_noexec
//!                 ─ trust file ─ payload (seal, copy for jail, hash, ELF) ─ signature file ─ verify::admit
//! check:  admit, drop it, exit 0
//! exec:   admit ─ reset signal mask and dispositions ─ execveat(fd, "", [argv0, mode, args…], envp, AT_EMPTY_PATH)
//! ```
//!
//! The exec keeps the PID, parent, PDEATHSIG, no_new_privs, cwd and every
//! descriptor that is not close-on-exec; the door's own descriptors (payload,
//! signature, status, trust file) are close-on-exec. `envp` is empty for role
//! `vmm` and the door's environment for role `jail`.

use crate::{cli::Request, error::DoorError, verify::Admission};
use std::ffi::OsString;
use std::os::fd::OwnedFd;

/// The descriptor to exec.
#[derive(Debug)]
pub enum ExecFd {
    /// The caller's payload-fd (role `vmm`).
    Caller(i32),
    /// The door's private copy (role `jail`).
    Copy(OwnedFd),
}

/// An admitted payload.
#[derive(Debug)]
pub struct Admitted {
    pub fd: ExecFd,
    pub admission: Admission,
}

/// Every check of the module's diagram. The signature is read from
/// `request.signature_fd` with `pread` from offset 0 (never the shared file
/// offset: one adapter memfd may serve concurrent doors), at most
/// `sigfile::SIG_FILE_MAX` + 1 bytes (more is [`DoorError::SignatureRead`]),
/// then `SignatureFile::parse`. A descriptor that cannot `pread` (a pipe) is
/// [`DoorError::SignatureRead`].
pub fn admit(request: &Request) -> Result<Admitted, DoorError> {
    let _ = request;
    unimplemented!("iii-door crate: admit")
}

/// Reset the signal mask to empty and every catchable signal to `SIG_DFL`.
pub fn reset_signals() {
    unimplemented!()
}

/// Exec the admitted payload in place. Returns only on failure
/// ([`DoorError::Exec`]).
pub fn exec(
    admitted: Admitted,
    request: &Request,
    mode: &OsString,
    args: &[OsString],
) -> DoorError {
    let _ = (admitted, request, mode, args);
    unimplemented!("iii-door crate: execveat")
}
