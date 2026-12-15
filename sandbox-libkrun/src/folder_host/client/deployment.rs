// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::{Activation, InstalledProvider, PendingRead, denied};
use crate::folder_host::{
    PinId,
    service::{
        HANDSHAKE, frame,
        mounted::{Admission, DeploymentRequest, Enroll, Mode, Placement, ProjectRefusal, Receipt},
    },
};
use crate::sealed::handoff::packet;
use crate::wire::SealRun;
use std::{
    fs::File,
    io,
    net::Shutdown,
    num::NonZeroU64,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// The spawned process, not a numeric PID supplied by a peer, owns this enrollment.
/// On normal close retain admin until the issuer exits after draining the read server.
pub(super) struct Issuer {
    admin: UnixStream,
    child: Option<Child>,
}
impl Issuer {
    fn wait(child: &mut Child, end: Instant) -> io::Result<Option<bool>> {
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(Some(status.success()));
            }
            let Some(left) = end.checked_duration_since(Instant::now()) else {
                return Ok(None);
            };
            std::thread::sleep(left.min(Duration::from_millis(10)));
        }
    }
    /// Keep the child in `self` across every await. If a stop future is dropped,
    /// Drop still interrupts and reaps this exact process before releasing the run.
    pub(super) async fn drained(&mut self) -> io::Result<()> {
        let end = Instant::now() + HANDSHAKE;
        while let Some(child) = self.child.as_mut() {
            if let Some(status) = child.try_wait()? {
                self.child.take();
                return if status.success() {
                    Ok(())
                } else {
                    Err(io::Error::other("folder issuer did not drain"))
                };
            }
            tokio::time::sleep(frame::remaining(end)?.min(Duration::from_millis(10))).await;
        }
        Err(io::ErrorKind::NotConnected.into())
    }
    pub(super) fn finish(&mut self, cancel: bool) -> io::Result<()> {
        let Some(mut child) = self.child.take() else {
            return Ok(());
        };
        if cancel {
            let _ = self.admin.shutdown(Shutdown::Both);
        }
        match Self::wait(&mut child, Instant::now() + HANDSHAKE) {
            Ok(Some(true)) => Ok(()),
            Ok(Some(false)) => Err(io::Error::other(
                "folder issuer exited without confirmed drain",
            )),
            result => {
                // Own fresh process group. Its leader is our still-unreaped child, so
                // neither its PID nor this PGID can have been reassigned. Do not signal
                // on wait errors (in particular ECHILD), only on a confirmed timeout.
                if matches!(result, Ok(None)) {
                    // SAFETY: signal only the private process group created below.
                    unsafe {
                        libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
                    }
                    if Self::wait(&mut child, Instant::now() + HANDSHAKE)
                        .ok()
                        .flatten()
                        .is_none()
                    {
                        // The kernel need not immediately schedule a killed child. Retain
                        // an exact-child reaper without indefinitely blocking a stop call.
                        std::thread::Builder::new()
                            .name("folder-reap".into())
                            .spawn(move || child.wait())?;
                    }
                }
                Err(io::Error::other(
                    "folder issuer did not confirm bounded teardown",
                ))
            }
        }
    }
}
impl Drop for Issuer {
    fn drop(&mut self) {
        let _ = self.finish(true);
    }
}

pub(super) struct Deployment {
    owner: Issuer,
    delivery: UnixStream,
    placement: Placement,
}
impl Deployment {
    pub(super) fn start(project: &File) -> io::Result<Self> {
        if !project.metadata()?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        // No subprocess or provisioning on a host without the shared identity domain.
        let project_id = PinId::from_pin(project)?;
        let (admin, input) = UnixStream::pair()?;
        let (delivery, output) = UnixStream::pair()?;
        let mut cmd = Command::new("/proc/self/exe");
        cmd.arg("__folder-host")
            .env_clear()
            .process_group(0)
            .stdin(Stdio::from(OwnedFd::from(input)))
            .stdout(Stdio::from(OwnedFd::from(output)))
            .stderr(Stdio::null());
        // SAFETY: only an async-signal-safe syscall between fork and exec. Ensure
        // no unrelated operator fds are inherited even in an embedding process.
        unsafe {
            cmd.pre_exec(|| {
                if libc::syscall(
                    libc::SYS_close_range,
                    3u32,
                    u32::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                ) < 0
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut owner = Issuer {
            child: Some(cmd.spawn()?),
            admin,
        };
        drop(cmd);
        let end = Instant::now() + HANDSHAKE;
        frame::write(
            &owner.admin,
            &DeploymentRequest {
                mode: Mode::MountedPublisher,
            },
            end,
        )?;
        packet::send(&owner.admin, b"P", &[project.as_raw_fd()])?;
        let placement = match frame::read(&delivery, end)? {
            Admission::Placement(p) => p,
            Admission::Refused(refused) => return Err(refusal(refused)),
        };
        if placement.project != project_id
            || placement.folder.mount == project_id.mount
            || !valid_name(&placement.name)
        {
            owner.finish(true)?;
            return Err(denied("live-dir-v1: invalid publisher placement"));
        }
        Ok(Self {
            owner,
            delivery,
            placement,
        })
    }
    pub(super) fn name(&self) -> &str {
        &self.placement.name
    }
    pub(super) fn cancel_socket(&self) -> io::Result<UnixStream> {
        self.owner.admin.try_clone()
    }
    pub(super) fn enroll(
        self,
        run: &SealRun,
        project: PinId,
        folder: PinId,
    ) -> io::Result<(PendingRead, NonZeroU64)> {
        let expected = &self.placement;
        if expected.project != project || expected.folder != folder {
            return Err(denied("live-dir-v1: publisher pins differ"));
        }
        let end = Instant::now() + HANDSHAKE;
        frame::write_bytes(&self.owner.admin, b"E", end)?;
        frame::write(
            &self.owner.admin,
            &Enroll {
                run: run.clone(),
                generation: expected.generation,
            },
            end,
        )?;
        let receipt: Receipt = frame::read(&self.delivery, end)?;
        let child_pid = self
            .owner
            .child
            .as_ref()
            .ok_or(io::ErrorKind::NotConnected)?
            .id() as libc::pid_t;
        if receipt.run != *run
            || receipt.placement != *expected
            || receipt.activation.issuer_pid != child_pid
        {
            return Err(denied(
                "live-dir-v1: enrollment differs from deployed publisher",
            ));
        }
        self.delivery
            .set_read_timeout(Some(frame::remaining(end)?))?;
        let mut tag = [0];
        let (n, files) = packet::receive(&self.delivery, &mut tag)?;
        let [control] = <[_; 1]>::try_from(files).map_err(|_| io::ErrorKind::InvalidData)?;
        if n != 1 || tag != *b"C" {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let record = Activation {
            issuer_pid: child_pid,
            control_cookie: receipt.activation.control_cookie,
        };
        let mut pending =
            InstalledProvider::inherited(UnixStream::from(OwnedFd::from(control)), record)?
                .claim()?;
        pending.owner = Some(self.owner);
        Ok((pending, expected.generation))
    }
}
fn refusal(refused: ProjectRefusal) -> io::Error {
    denied(match refused {
        ProjectRefusal::ProjectModeMismatch => "live-dir-v1: project mode mismatch",
        ProjectRefusal::UnmountUnavailable => {
            "live-dir-v1: /etc/mtab is not the kernel mount list, so a non-root FUSE unmount \
             would fail; link /etc/mtab to ../proc/self/mounts"
        }
    })
}
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !matches!(name, "." | "..")
        && !name.eq_ignore_ascii_case(".iii")
        && !name.contains(['/', '\0'])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unmount_refusal_reaches_the_manager_as_a_hint() -> io::Result<()> {
        let (issuer, manager) = UnixStream::pair()?;
        let end = Instant::now() + HANDSHAKE;
        frame::write(&issuer, &ProjectRefusal::UnmountUnavailable, end)?;
        let Admission::Refused(refused) = frame::read(&manager, end)? else {
            panic!("a refusal must not decode as a placement");
        };
        let err = refusal(refused);
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(
            err.to_string(),
            "live-dir-v1: /etc/mtab is not the kernel mount list, so a non-root FUSE unmount \
             would fail; link /etc/mtab to ../proc/self/mounts"
        );
        assert_eq!(
            refusal(ProjectRefusal::ProjectModeMismatch).to_string(),
            "live-dir-v1: project mode mismatch"
        );
        Ok(())
    }
}
