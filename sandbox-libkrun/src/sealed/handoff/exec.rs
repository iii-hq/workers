// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use nix::fcntl::FdFlag;
#[cfg(any(target_os = "linux", sealed_hvf))]
use std::os::fd::OwnedFd;
#[cfg(not(sealed_hvf))]
use tokio::process::Command;

// macOS: the boot owner is a clean spawn (`into_parts` below).
#[cfg(not(sealed_hvf))]
impl BootEndpoints {
    /// Attach ONLY the child ends to a fresh, single-use trusted boot command. Pass the
    /// returned (control, mounts) numbers in trusted boot arguments, never worker env or
    /// request-derived options. Attach the ordinary lifeline separately: no fixed fd
    /// numbers, dup2 targets or bulk fd closes compete with its independently owned pipe.
    /// Spawn once, then drop the command promptly (it owns the parent's copies of the child
    /// ends). Parent endpoints, project/root fds and all admission pins stay CLOEXEC.
    pub(crate) fn attach_to_boot(self, cmd: &mut Command) -> io::Result<(RawFd, RawFd)> {
        let Endpoints { control, mounts } = self.0;
        let numbers = (control.as_raw_fd(), mounts.as_raw_fd());
        if numbers.0 < 3 || numbers.1 < 3 {
            return Err(invalid("boot endpoint overlaps stdio"));
        }
        // SAFETY: the closure owns the two sockets, keeping their numbers live even if
        // spawn is delayed. After fork it performs only F_SETFD and errno conversion,
        // with no allocation, locks, environment access, fd creation or destructors.
        unsafe {
            cmd.pre_exec(move || {
                fcntl(&control, FcntlArg::F_SETFD(FdFlag::empty()))?;
                fcntl(&mounts, FcntlArg::F_SETFD(FdFlag::empty()))?;
                Ok(())
            });
        }
        Ok(numbers)
    }
}

/// macOS: the boot owner is a clean spawn (`platform::spawn_clean`), which
/// places the two child ends at fixed numbers itself.
#[cfg(sealed_hvf)]
impl BootEndpoints {
    pub(crate) fn into_parts(
        self,
    ) -> (
        std::os::unix::net::UnixStream,
        std::os::unix::net::UnixDatagram,
    ) {
        let Endpoints { control, mounts } = self.0;
        (control, mounts)
    }
}

#[cfg(any(target_os = "linux", sealed_hvf))]
impl Endpoints {
    /// Trusted boot entry takes exclusive ownership of the two inherited fds exactly once,
    /// before starting threads or children. Never adopt numbers supplied by worker code.
    /// Immediately restore CLOEXEC, including on the privileged readiness endpoint.
    pub(crate) fn from_boot_fds(control: OwnedFd, mounts: OwnedFd) -> io::Result<Self> {
        fcntl(&control, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC))?;
        fcntl(&mounts, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC))?;
        Ok(Self {
            control: control.into(),
            mounts: mounts.into(),
        })
    }
}
