// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Private one-shot manager. Only trusted process deployment supplies the token,
//! state HOME, executable, provider, and one project root. No daemon listener.

use super::{HANDSHAKE, frame};
use crate::wire::{SealBoundary, State, WorkerStartSealedRequest, WorkerStopRequest};
use crate::worker_vm::WorkerVms;
use crate::{sandbox_daemon::SandboxError, sealed::handoff::BootEndpoints};
use serde::{Deserialize, Serialize};
use std::{io, os::unix::net::UnixStream, path::Path, time::Instant};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream as Socket,
    time::timeout,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Start {
    mode: Mode,
}
#[derive(Deserialize)]
enum Mode {
    #[serde(rename = "private-mounted-manager-v1")]
    Mounted,
}
#[derive(Serialize)]
struct Deployed<'a> {
    managed_folder: &'a Path,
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
async fn receipt(s: &mut Socket, value: &impl Serialize) -> io::Result<()> {
    let body = serde_json::to_vec(value)?;
    if !(1..=4096).contains(&body.len()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut packet = b"FHR1".to_vec();
    packet.extend_from_slice(&(body.len() as u32).to_be_bytes());
    packet.extend(body);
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
    let Mode::Mounted = start.mode;
    if std::env::var_os("III_SANDBOX_WORKER_TOKEN").is_none_or(|v| v.is_empty()) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let (manager, label) = WorkerVms::from_env().with_mounted_publisher()?;
    frame::write(
        &delivery,
        &Deployed {
            managed_folder: &label,
        },
        Instant::now() + HANDSHAKE,
    )?;
    let req: WorkerStartSealedRequest = frame::read(&admin, Instant::now() + 6 * HANDSHAKE)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        manager
            .private_folder_session(req, &label, socket(admin)?, socket(delivery)?)
            .await
    })
}

impl WorkerVms {
    pub(crate) async fn private_folder_exchange(
        &self,
        req: WorkerStartSealedRequest,
        mut parent: Socket,
        mut output: Socket,
        select: impl FnOnce() -> Result<SealBoundary, SandboxError>,
        command: impl FnOnce(BootEndpoints) -> io::Result<tokio::process::Command>,
    ) -> io::Result<()> {
        let (process, start) = self.tracked_start(req, select, command);
        let _owner = process.stop_on_session_loss();
        let result = async {
            let started = tokio::select! {
                biased;
                _ = more_input(&parent) => return Err(lost()),
                _ = output.readable() => return Err(lost()),
                r = timeout(6 * HANDSHAKE, start) => r.map_err(|_| io::ErrorKind::TimedOut)?.map_err(io::Error::other)?,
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
            // The start future (and thus its Preparing reservation or boot handshake)
            // has been dropped. Keep driving the runtime until the sole post-spawn
            // waiter finishes or reports unconfirmed cleanup; never look up a PID.
            process.stop();
            let _ = process.wait().await;
        }
        result
    }
}

// Ignore cached/spurious Tokio readiness after a complete stop frame. EOF, a
// read error, or any further byte before the receipt invalidates the exchange.
async fn more_input(s: &Socket) {
    while s.readable().await.is_ok() {
        if !matches!(s.try_read(&mut [0]), Err(e) if e.kind() == io::ErrorKind::WouldBlock) {
            break;
        }
    }
}
