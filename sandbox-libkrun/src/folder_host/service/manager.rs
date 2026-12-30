// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Private one-shot manager. Only trusted process deployment supplies the token,
//! state HOME, executable and host roots. No daemon listener.
//!
//! ```text
//! admin    -> FHR1 Start {mode, ..}            (frame::LIMIT)
//!          -> 'P' + exact project fd           (exact-v1; grants-v2 with exact_root)
//! delivery <- FHR1 {"exact_project":bool}
//! admin    -> FHR1 WorkerStartSealedRequest    (bound derived from its mounts)
//! delivery <- started, then stopped receipts   (private_folder_exchange)
//! ```

use super::{HANDSHAKE, frame};
use crate::sealed::start_failure::{StartCode, StartRefusal};
use crate::wire::{SealBoundary, State, WorkerStartSealedRequest, WorkerStopRequest};
use crate::worker_vm::WorkerVms;
use crate::{sandbox_daemon::SandboxError, sealed::handoff::BootEndpoints};
use serde::{Deserialize, Serialize};
use std::{io, os::unix::net::UnixStream, path::PathBuf, time::Instant};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream as Socket,
    time::timeout,
};

#[derive(Debug, Deserialize)]
#[serde(tag = "mode", deny_unknown_fields)]
pub(super) enum Start {
    // An empty struct variant: a unit variant would ignore extra fields.
    #[serde(rename = "private-exact-manager-v1")]
    Exact {},
    /// Grants manager v2: host folders (any mode, plain host paths in the start
    /// request) and exact files; with `exact_root`, the exact files' project
    /// apart from the source root.
    #[serde(rename = "private-grants-manager-v2")]
    Grants { exact_root: Option<PathBuf> },
}
#[derive(Serialize)]
struct Placed {
    exact_project: bool,
}

/// Every field of a start request but its mounts fits in `frame::LIMIT`, as in
/// v1; each mount adds at most one row: fixed keys plus two paths of
/// `PATH_MAX` bytes, each byte at most a 6-byte JSON escape.
const MOUNT_ROW: usize = 128 + 2 * 6 * libc::PATH_MAX as usize;
fn request_bound(req: &WorkerStartSealedRequest) -> usize {
    req.seal
        .mounts
        .len()
        .saturating_mul(MOUNT_ROW)
        .saturating_add(frame::LIMIT)
}

/// The bound the header alone can check: each mount holds at least one
/// descriptor, so a request has at most the hard `RLIMIT_NOFILE` mounts.
fn request_ceiling() -> usize {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid out pointer for the call.
    let hard = match unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } {
        0 => usize::try_from(limit.rlim_max).unwrap_or(usize::MAX),
        _ => 0,
    };
    hard.saturating_mul(MOUNT_ROW).saturating_add(frame::LIMIT)
}

/// The exact project's descriptor: one `P` packet on `admin`.
fn project(admin: &UnixStream) -> io::Result<std::fs::File> {
    admin.set_read_timeout(Some(HANDSHAKE))?;
    let mut tag = [0];
    let (n, files) = crate::sealed::handoff::packet::receive(admin, &mut tag)?;
    let [project] = <[_; 1]>::try_from(files).map_err(|_| io::ErrorKind::InvalidData)?;
    if n != 1 || tag != *b"P" || !project.metadata()?.is_dir() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(project)
}

// The ordinary stop request is forwards compatible. The private one-shot
// protocol deliberately rejects extra commands/fields, including partial frames.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stop {
    auth: String,
    vm_id: String,
    instance: u64,
    grace_ms: u64,
}

async fn read_stop(s: &mut Socket) -> io::Result<Stop> {
    let mut magic = [0; 4];
    s.read_exact(&mut magic).await?;
    let n = s.read_u32().await? as usize;
    if magic != *b"FHR1" || !(1..=4096).contains(&n) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0; n];
    s.read_exact(&mut body).await?;
    serde_json::from_slice(&body).map_err(|_| io::ErrorKind::InvalidData.into())
}
fn packet(value: &impl Serialize) -> io::Result<Vec<u8>> {
    let body = serde_json::to_vec(value)?;
    if !(1..=4096).contains(&body.len()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut packet = b"FHR1".to_vec();
    packet.extend_from_slice(&(body.len() as u32).to_be_bytes());
    packet.extend(body);
    Ok(packet)
}
async fn receipt(s: &mut Socket, value: &impl Serialize) -> io::Result<()> {
    let packet = packet(value)?;
    timeout(HANDSHAKE, s.write_all(&packet))
        .await
        .map_err(|_| io::ErrorKind::TimedOut)?
}
fn socket(s: UnixStream) -> io::Result<Socket> {
    s.set_nonblocking(true)?;
    Socket::from_std(s)
}
fn lost() -> io::Error {
    io::Error::other("private manager lifeline or run lost")
}

pub(super) fn run(start: Start, admin: UnixStream, delivery: UnixStream) -> io::Result<()> {
    if !std::env::var("III_SANDBOX_WORKER_TOKEN").is_ok_and(|v| !v.is_empty()) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let (manager, grants) = place(WorkerVms::from_env(), start, &admin, &delivery)?;
    let req: WorkerStartSealedRequest = frame::read_derived(
        &admin,
        Instant::now() + 6 * HANDSHAKE,
        request_ceiling(),
        request_bound,
    )?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let (admin, delivery) = (socket(admin)?, socket(delivery)?);
        if grants {
            manager.private_grants_session(req, admin, delivery).await
        } else {
            manager.private_exact_session(req, admin, delivery).await
        }
    })
}

/// Holds the exact project of `start` (one `P` packet), if any, and replies
/// `{"exact_project":bool}`. `true` with the grants manager (v2).
fn place(
    manager: WorkerVms,
    start: Start,
    admin: &UnixStream,
    delivery: &UnixStream,
) -> io::Result<(WorkerVms, bool)> {
    let (manager, grants) = match start {
        Start::Exact {} => (manager.with_exact_project(project(admin)?)?, false),
        Start::Grants { exact_root: None } => (manager, true),
        Start::Grants {
            exact_root: Some(root),
        } => (manager.with_exact_placement(project(admin)?, root)?, true),
    };
    let placed = Placed {
        exact_project: manager.has_exact_project(),
    };
    frame::write(delivery, &placed, Instant::now() + HANDSHAKE)?;
    Ok((manager, grants))
}

impl WorkerVms {
    pub(crate) async fn private_folder_exchange(
        &self,
        req: WorkerStartSealedRequest,
        mut parent: Socket,
        mut output: Socket,
        select: impl FnOnce() -> Result<SealBoundary, SandboxError> + Send + 'static,
        command: impl FnOnce(BootEndpoints) -> io::Result<tokio::process::Command> + Send + 'static,
    ) -> io::Result<()> {
        let (process, start) = self.tracked_start(req, select, command);
        let _owner = process.stop_on_session_loss();
        let mut refusal = None;
        let result = async {
            let started = tokio::select! {
                biased;
                _ = more_input(&parent) => return Err(lost()),
                _ = output.readable() => return Err(lost()),
                r = timeout(6 * HANDSHAKE, start) => r.map_err(|_| {
                    refusal = Some(StartCode::Unclassified);
                    io::ErrorKind::TimedOut
                })?.map_err(|err| {
                    refusal = Some(process.start_hint());
                    io::Error::other(err)
                })?,
            };
            if !process.ready() { return Err(lost()); }
            let stop = tokio::select! {
                biased;
                _ = process.invalidated() => return Err(lost()),
                r = async {
                    receipt(&mut output, &started).await?;
                    tokio::select! {
                        biased;
                        _ = output.readable() => Err(lost()),
                        r = timeout(12 * HANDSHAKE, read_stop(&mut parent)) => r.map_err(|_| io::ErrorKind::TimedOut)?,
                    }
                } => r?,
            };
            if stop.vm_id != started.run.vm_id || stop.instance != started.run.instance.get() || !process.ready() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let req = WorkerStopRequest { auth: stop.auth, vm_id: stop.vm_id, instance: stop.instance, grace_ms: stop.grace_ms };
            let stopped = tokio::select! {
                biased;
                _ = more_input(&parent) => return Err(lost()),
                _ = output.readable() => return Err(lost()),
                r = timeout(4 * HANDSHAKE, self.stop(req)) => r.map_err(|_| io::ErrorKind::TimedOut)?.map_err(io::Error::other)?,
            };
            process.wait().await.map_err(io::Error::other)?;
            if stopped.vm_id != started.run.vm_id || stopped.instance != started.run.instance.get() || !matches!(stopped.state, State::Stopped) || (stopped.exit_code.is_none() && stopped.signal.is_none()) {
                return Err(io::Error::other("exact stopped status unconfirmed"));
            }
            tokio::select! { biased; _ = more_input(&parent) => Err(lost()), r = receipt(&mut output, &stopped) => r }
        }.await;
        if result.is_err() {
            // Losing a response requests cancellation, never generation release.
            // Keep this runtime alive until the independent owner reports its result.
            process.stop();
            after_wait(
                async { process.wait().await.map_err(io::Error::other) },
                refusal,
                parent,
                output,
            )
            .await?;
        }
        result
    }
}

async fn after_wait(
    wait: impl std::future::Future<Output = io::Result<()>>,
    refusal: Option<StartCode>,
    parent: Socket,
    output: Socket,
) -> io::Result<()> {
    let cleanup = wait.await;
    if let Some(code) = refusal {
        // Check the nonblocking descriptors themselves: reactor readiness may be
        // stale after waiting. EOF, errors or any input invalidate the lifeline.
        let quiet = |s: &Socket| {
            matches!(
                nix::unistd::read(s, &mut [0]),
                Err(nix::errno::Errno::EAGAIN)
            )
        };
        if quiet(&parent)
            && quiet(&output)
            && let (Ok(bytes), Ok(mut stream)) = (
                packet(&StartRefusal::StartFailed { code }),
                output.into_std(),
            )
        {
            // One nonblocking attempt. A partial frame is transport failure.
            let _ = io::Write::write(&mut stream, &bytes);
        }
    }
    cleanup
}

#[cfg(test)]
mod grants_tests;
#[cfg(test)]
mod start_failure_tests;

// Ignore cached/spurious Tokio readiness after a complete stop frame. EOF, a
// read error, or any further byte before the receipt invalidates the exchange.
async fn more_input(s: &Socket) {
    while s.readable().await.is_ok() {
        if !matches!(s.try_read(&mut [0]), Err(e) if e.kind() == io::ErrorKind::WouldBlock) {
            break;
        }
    }
}
