// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Private one-shot manager. Only trusted process deployment supplies the token,
//! state HOME, executable, provider, and one project root. No daemon listener.
//!
//! ```text
//! admin    -> FHR1 Start {mode, ..}           (4096 bytes at most)
//!          -> 'P' + project fd                (exact and grants with exact_root)
//! delivery <- FHR1 deployed receipt
//! admin    -> FHR1 WorkerStartSealedRequest   (REQUEST_LIMIT, 1 MiB)
//! delivery <- started, then stopped receipts  (private_folder_exchange)
//! ```

use super::{HANDSHAKE, frame};
use crate::sealed::{
    caps::MAX_FOLDERS,
    start_failure::{StartCode, StartRefusal},
};
use crate::wire::{SealBoundary, State, WorkerStartSealedRequest, WorkerStopRequest};
use crate::worker_vm::WorkerVms;
use crate::{sandbox_daemon::SandboxError, sealed::handoff::BootEndpoints};
use serde::{Deserialize, Serialize};
use std::{
    io,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    time::Instant,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream as Socket,
    time::timeout,
};

#[derive(Debug, Deserialize)]
#[serde(tag = "mode", deny_unknown_fields)]
pub(super) enum Start {
    // Empty struct variants: a unit variant would ignore extra fields.
    #[serde(rename = "private-mounted-manager-v1")]
    Mounted {},
    #[serde(rename = "private-exact-manager-v1")]
    Exact {},
    /// F12: `folders` publisher folders (0 to 32) and, with `exact_root`,
    /// the exact files' project; at least one of them.
    #[serde(rename = "private-grants-manager-v1")]
    Grants {
        folders: usize,
        exact_root: Option<PathBuf>,
    },
}
#[derive(Serialize)]
struct Deployed<'a> {
    managed_folder: &'a Path,
}
#[derive(Serialize)]
struct Granted<'a> {
    managed_folders: &'a [PathBuf],
    exact_project: bool,
}
/// How the run's one start request is admitted.
enum Session {
    Folder(PathBuf),
    Exact,
    Grants(Vec<PathBuf>),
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
    let (manager, session) = match start {
        Start::Mounted {} => {
            let (manager, label) = WorkerVms::from_env().with_mounted_publisher()?;
            frame::write(
                &delivery,
                &Deployed {
                    managed_folder: &label,
                },
                Instant::now() + HANDSHAKE,
            )?;
            (manager, Session::Folder(label))
        }
        Start::Exact {} => {
            let manager = WorkerVms::from_env().with_exact_project(project(&admin)?)?;
            frame::write(
                &delivery,
                &serde_json::json!({"exact_project":true}),
                Instant::now() + HANDSHAKE,
            )?;
            (manager, Session::Exact)
        }
        Start::Grants {
            folders,
            exact_root,
        } => {
            if folders > MAX_FOLDERS || (folders == 0 && exact_root.is_none()) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut manager = WorkerVms::from_env();
            let exact_project = exact_root.is_some();
            if let Some(root) = exact_root {
                manager = manager.with_exact_placement(project(&admin)?, root)?;
            }
            let (manager, labels) = manager.with_mounted_publishers(folders)?;
            frame::write(
                &delivery,
                &Granted {
                    managed_folders: &labels,
                    exact_project,
                },
                Instant::now() + HANDSHAKE,
            )?;
            (manager, Session::Grants(labels))
        }
    };
    let req: WorkerStartSealedRequest =
        frame::read_request(&admin, Instant::now() + 6 * HANDSHAKE)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let (admin, delivery) = (socket(admin)?, socket(delivery)?);
        match session {
            Session::Folder(label) => {
                manager
                    .private_folder_session(req, &label, admin, delivery)
                    .await
            }
            Session::Exact => manager.private_exact_session(req, admin, delivery).await,
            Session::Grants(labels) => {
                manager
                    .private_grants_session(req, &labels, admin, delivery)
                    .await
            }
        }
    })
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

#[cfg(test)]
mod start_tests {
    use super::*;

    fn parse(text: &str) -> serde_json::Result<Start> {
        serde_json::from_str(text)
    }

    #[test]
    fn every_manager_mode_is_one_strict_object() {
        assert!(matches!(
            parse(r#"{"mode":"private-mounted-manager-v1"}"#),
            Ok(Start::Mounted {})
        ));
        assert!(matches!(
            parse(r#"{"mode":"private-exact-manager-v1"}"#),
            Ok(Start::Exact {})
        ));
        let grants = parse(
            r#"{"mode":"private-grants-manager-v1","folders":32,"exact_root":"/dev/shm/r7-x"}"#,
        )
        .unwrap();
        assert!(matches!(
            grants,
            Start::Grants { folders: 32, exact_root: Some(ref p) } if p == Path::new("/dev/shm/r7-x")
        ));
        assert!(matches!(
            parse(r#"{"mode":"private-grants-manager-v1","folders":2,"exact_root":null}"#),
            Ok(Start::Grants {
                folders: 2,
                exact_root: None
            })
        ));
        for bad in [
            r#"{"mode":"private-exact-manager-v1","folders":1}"#,
            r#"{"mode":"private-mounted-manager-v1","extra":true}"#,
            r#"{"mode":"private-grants-manager-v1","exact_root":null}"#,
            r#"{"mode":"private-grants-manager-v1","folders":-1,"exact_root":null}"#,
            r#"{"mode":"private-grants-manager-v1","folders":1,"exact_root":null,"x":0}"#,
            r#"{"mode":"private-grants-manager-v2","folders":1,"exact_root":null}"#,
            r#"{"folders":1,"exact_root":null}"#,
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
