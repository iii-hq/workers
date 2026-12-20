// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The boot owner's side of the sealed VM on macOS: the Linux flow
//! (`linux.rs`: setup frame, progress bytes, gate, release, reap) without
//! door, cgroup or pidfd. The VMM is `__sealed-vmm` of this build, spawned
//! with `platform::spawn_clean`: it runs no instruction before its cdhash
//! equals ours (P37). Its record (`staging::record`, P48) is made empty
//! before the spawn and holds its identity right after it.
//!
//! One kill ends the whole run (P46): the VMM cannot fork (Seatbelt), so
//! `SIGKILL` to the unreaped child is all of it. Reap and kill take the
//! same lock ([`Vmm`]): a kill never reaches a pid that was reaped and
//! reused.
//!
//! Folders and exact files reach the VMM as on Linux (`GrantPlan`): the
//! proxy's TreeFs stream and the exact lanes, kept at their numbers. No
//! drain witness here: this process holds its own copy of the lanes and,
//! after the VMM's reap or for a refusal before any VMM, writes the END
//! frame on it (`ExactEnd`, `exact_file::end`), then closes it. The
//! workspace snapshot is a staged folder the VMM reads from its held
//! descriptor (`macos/snapshot.rs`).
use super::super::common::{cmdline, config::Config, grants::GrantPlan, startup};
use super::super::{VMM_MODE, VmStage, attempting, unsupported};
use crate::sealed::boot_plan::{BootPlan, Lower};
use crate::sealed::handoff::ReceivedGrants;
use crate::sealed::platform::{self, CleanChild, Spawn};
use crate::sealed::runtime::{self, InstalledBackend};
use crate::sealed::staging::record::VmmRecord;
use crate::wire::SealBoundary;
use iii_network::{
    NetworkConfig, SmoltcpNetwork,
    seal::{SealJournal, SealPolicy, SealedNetwork},
};
use iii_supervisor::{env_channel, sealed_gate::HostGate};
use nix::fcntl::OFlag;
use nix::sys::stat::Mode;
use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::net::{Shutdown, ToSocketAddrs};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::process::ExitStatus;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::{
    io::AsyncWriteExt,
    net::unix::pipe::{Receiver, Sender},
    sync::oneshot,
    time::timeout,
};

const DEADLINE: Duration = Duration::from_secs(45);

/// The VMM child. Its reap and its kill take this one lock.
struct Vmm(Mutex<CleanChild>);

impl Vmm {
    fn child(&self) -> MutexGuard<'_, CleanChild> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `SIGKILL` while it is not reaped; nothing after.
    fn kill(&self) {
        let _ = self.child().kill();
    }

    /// Blocks until the VMM ends, then reaps it. A kqueue `NOTE_EXIT` wakes
    /// it; the timeout covers an exit before the watch was armed.
    fn wait(&self) -> io::Result<ExitStatus> {
        // Not under the child's lock: `exit_watch` takes `fd_lock`.
        let pid = self.child().id();
        let watch = exit_watch(pid).ok();
        loop {
            if let Some(status) = self.child().try_wait()? {
                return Ok(status);
            }
            match &watch {
                Some(kq) => wait_event(kq, Duration::from_secs(1)),
                None => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }
}

/// A close-on-exec kqueue armed with `EVFILT_PROC NOTE_EXIT` on `pid`.
fn exit_watch(pid: u32) -> io::Result<OwnedFd> {
    let kq = {
        // No spawn of this process sees the kqueue before its close-on-exec.
        let _lock = platform::fd_lock();
        // SAFETY: kqueue makes a new descriptor; nothing else owns it.
        let raw = unsafe { libc::kqueue() };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: kqueue returned a fresh descriptor.
        let kq = unsafe { OwnedFd::from_raw_fd(raw) };
        // SAFETY: scalar fcntl on our own descriptor.
        if unsafe { libc::fcntl(raw, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
            return Err(io::Error::last_os_error());
        }
        kq
    };
    // SAFETY: kevent is plain data.
    let mut ev: libc::kevent = unsafe { std::mem::zeroed() };
    ev.ident = pid as usize;
    ev.filter = libc::EVFILT_PROC;
    ev.flags = libc::EV_ADD | libc::EV_ONESHOT;
    ev.fflags = libc::NOTE_EXIT;
    // SAFETY: one change, no event list.
    let armed = unsafe {
        libc::kevent(
            kq.as_raw_fd(),
            &ev,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    };
    if armed < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(kq)
}

/// One event on `kq`, or `wait`, or an error: the caller checks again.
fn wait_event(kq: &OwnedFd, wait: Duration) {
    let limit = libc::timespec {
        tv_sec: wait.as_secs() as libc::time_t,
        tv_nsec: wait.subsec_nanos().into(),
    };
    // SAFETY: kevent is plain data.
    let mut out: libc::kevent = unsafe { std::mem::zeroed() };
    // SAFETY: one writable event, no changes, a valid timeout.
    unsafe { libc::kevent(kq.as_raw_fd(), std::ptr::null(), 0, &mut out, 1, &limit) };
}

// Cancelling an ambiguous release must stop the child even if the caller
// temporarily retains the owner. Disarm only after a positive init ACK.
struct ReleaseGuard(Option<Arc<Vmm>>);
impl Drop for ReleaseGuard {
    fn drop(&mut self) {
        if let Some(vmm) = &self.0 {
            vmm.kill();
        }
    }
}
struct RelayGuard(Arc<Vmm>);
impl Drop for RelayGuard {
    fn drop(&mut self) {
        self.0.kill();
    }
}
struct Owner {
    vmm: Arc<Vmm>,
    stop: Option<oneshot::Sender<()>>,
    done: oneshot::Receiver<io::Result<()>>,
    gate: Option<HostGate<UnixStream>>,
    interrupt: UnixStream,
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.vmm.kill();
        self.stop.take();
        let _ = self.interrupt.shutdown(Shutdown::Both);
    }
}
#[async_trait::async_trait]
impl InstalledBackend for Owner {
    fn boundary(&self) -> SealBoundary {
        SealBoundary::Vm
    }
    async fn release(&mut self) -> io::Result<()> {
        if !matches!(
            self.done.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ) {
            return Err(io::Error::other("sealed VMM is no longer live"));
        }
        let mut gate = self
            .gate
            .take()
            .ok_or_else(|| io::Error::other("sealed gate already consumed"))?;
        let mut cancel = ReleaseGuard(Some(self.vmm.clone()));
        let result = tokio::select! {
            biased;
            _ = &mut self.done => Err(io::Error::other("VMM ended before release")),
            r = timeout(DEADLINE, tokio::task::spawn_blocking(move || gate.release())) => r??,
        };
        if result.is_ok() {
            cancel.0.take();
        } else {
            self.vmm.kill();
            self.stop.take();
            let _ = self.interrupt.shutdown(Shutdown::Both);
        }
        result
    }
    async fn wait(&mut self) -> io::Result<()> {
        (&mut self.done).await.map_err(io::Error::other)?
    }
}

/// The VMM's end, as `Owner::wait` reads it (`linux.rs` `vmm_end`). `kill`
/// stops a VMM that still runs. The packet relay ends as the VMM exits (its
/// EOF), most often before the reap: then the VMM's own exit 0 is still an
/// orderly end.
async fn vmm_end(
    mut stopped: oneshot::Receiver<()>,
    mut reaped: tokio::task::JoinHandle<io::Result<()>>,
    relay: impl Future<Output = io::Result<()>>,
    kill: impl FnOnce(),
) -> io::Result<()> {
    let flat = |r: Result<io::Result<()>, tokio::task::JoinError>| r.map_err(io::Error::other)?;
    let (result, relay_ended) = tokio::select! {
        biased;
        _ = &mut stopped => (Err(io::Error::other("sealed VMM cancelled")), false),
        r = &mut reaped => return flat(r),
        r = relay => (r.and(Err(io::Error::other("sealed packet relay ended"))), true),
    };
    kill();
    let reaped = flat(reaped.await);
    // Exit 0, or an exit code (the workload's) that the kill cannot have made.
    let own_end = reaped
        .as_ref()
        .err()
        .is_none_or(|e| runtime::exit_code(e).is_some());
    if relay_ended && own_end {
        return reaped;
    }
    result
}

/// The VMM's end after its reap, with `proved`, the exact files' END proof
/// (`true` without exact files). Without the proof the end is no orderly
/// end of the workload, whatever its status: the VMM shut the lanes or held
/// back writes (files L5), so the run ends with no end record and the
/// manager keeps no final page.
fn reaped_end(status: io::Result<ExitStatus>, proved: bool) -> io::Result<()> {
    let status = status?;
    if !proved {
        return Err(io::Error::other(
            "the exact files' end was not proved: their last writes may be lost",
        ));
    }
    vmm_exit(status)
}

/// The VMM's reaped status: exit 0, or a failure that keeps its non-zero
/// code, which is the workload's (the guest's PID 1 passes it on).
fn vmm_exit(status: ExitStatus) -> io::Result<()> {
    if status.success() {
        Ok(())
    } else {
        Err(runtime::exited(status, "sealed VMM failed"))
    }
}

/// The exact files' end proof (`exact_file::end`), on this trusted boot
/// owner's own copy of the lanes (close-on-exec, never in `keep`), taken
/// before any refusal. Proved only for a refusal before the VMM exists
/// (here) or the VMM's reap; nothing the guest controls holds this copy
/// (the VMM can write an END of its own while it runs: `exact_file::end`).
/// The END cannot be written on lanes the VMM shut (`Wire::break_off`): a
/// loss for the owner, as on Linux.
pub(in crate::cli::sealed_vm) async fn install(
    plan: BootPlan,
    received: ReceivedGrants,
    journal: Arc<SealJournal>,
) -> io::Result<Box<dyn InstalledBackend>> {
    let mut end = ExactEnd::take(&received)?;
    let result = boot(plan, received, journal, &mut end).await;
    if result.is_err()
        && let Some(end) = end.take()
    {
        // Blocking: at most the END write and the ACK wait (`end.rs`).
        // The start failed already: its own error stays.
        let _ = tokio::task::spawn_blocking(move || end.prove()).await;
    }
    result
}

/// The END proof's inputs: the generation and this process's lane copy.
struct ExactEnd {
    generation: [u8; 32],
    lanes: (UnixStream, UnixStream),
}
impl ExactEnd {
    fn take(received: &ReceivedGrants) -> io::Result<Option<Self>> {
        let ReceivedGrants::Mediated(grants) = received else {
            return Ok(None);
        };
        grants
            .files
            .as_ref()
            .map(|view| {
                Ok(Self {
                    generation: view.generation,
                    lanes: (view.channels.0.try_clone()?, view.channels.1.try_clone()?),
                })
            })
            .transpose()
    }
    /// END, the owner's ACK, then the lanes close: whether the owner took
    /// the END. Blocking.
    fn prove(self) -> bool {
        crate::sealed::exact_file::prove_end(&self.generation, &self.lanes)
    }
}

async fn boot(
    plan: BootPlan,
    received: ReceivedGrants,
    journal: Arc<SealJournal>,
    end: &mut Option<ExactEnd>,
) -> io::Result<Box<dyn InstalledBackend>> {
    attempting(VmStage::BootAssets);
    super::prerequisites()?;
    attempting(VmStage::Image);
    let run = (&plan.run).try_into().map_err(io::Error::other)?;
    journal.snapshot(&run, 0)?;
    let work = plan.workload;
    let Lower::Erofs(image) = work.lower else {
        return Err(unsupported(
            "sealed VM requires an admitted EROFS block image",
        ));
    };
    attempting(VmStage::GrantPlan);
    let GrantPlan {
        mut specs,
        exact,
        folders,
        keep: grants,
    } = GrantPlan::prepare(&plan.folders, &plan.mediated_files, received)?;
    cmdline::check(
        &cmdline::planned_env(&run.seal_id, &work.workdir, work.memory_mib),
        usize::from(exact.is_some()) + usize::from(folders.is_some()),
    )
    .map_err(io::Error::other)?;
    attempting(VmStage::GuestEnvironment);
    use iii_supervisor::sealed_gate::{ARGV_ENV, BOOT_ID_ENV, encode_argv};
    let mut pairs: Vec<_> = work.env.into_iter().collect();
    if pairs.iter().any(|(k, _)| {
        matches!(
            k.as_str(),
            ARGV_ENV | BOOT_ID_ENV | "III_WORKER_CMD" | env_channel::ENV_PORT_ENV
        )
    }) {
        return Err(io::Error::other("reserved sealed workload env"));
    }
    pairs.push((ARGV_ENV.into(), encode_argv(&work.argv)?));
    let env_frame = env_channel::encode_frame(&pairs)
        .map_err(|_| io::Error::other("invalid sealed workload environment"))?;
    // A system resolver lookup blocks and cannot be cancelled: one thread
    // of its own, as on Linux.
    attempting(VmStage::SealedNetwork);
    let (reply, lookup) = oneshot::channel();
    std::thread::Builder::new()
        .name("sealed-resolver".into())
        .spawn(move || {
            let destinations: Vec<_> = plan.network.into_iter().map(Into::into).collect();
            let policy = SealPolicy::compile(&destinations, |name| {
                if reply.is_closed() {
                    return Err(io::Error::other("sealed resolution cancelled"));
                }
                (name, 0)
                    .to_socket_addrs()?
                    .find(|a| a.is_ipv4())
                    .map(|a| a.ip())
                    .ok_or_else(|| unsupported("no pinned IPv4 transport for sealed destination"))
            });
            let _ = reply.send(policy);
        })?;
    let policy = timeout(Duration::from_secs(10), lookup)
        .await?
        .map_err(io::Error::other)??;
    let mut stack = SmoltcpNetwork::new_sealed(
        NetworkConfig::default(),
        0,
        Arc::new(SealedNetwork::new(policy, journal)),
    )?;
    let (net, relay) = stack.sealed_packet_pair()?;
    let (host_gate, guest_gate) = platform::stream_pair()?;
    host_gate.set_read_timeout(Some(DEADLINE))?;
    host_gate.set_write_timeout(Some(DEADLINE))?;
    let (host_env, guest_env) = platform::stream_pair()?;
    host_env.set_nonblocking(true)?;
    let mut env = tokio::net::UnixStream::from_std(host_env)?;
    // The workload's stdout and stderr (the `iii.output` port), never parsed.
    let (output_read, output_write) = crate::sealed::output::pipe()?;
    attempting(VmStage::StagedObjects);
    let scratch = work
        .scratch
        .strip_prefix("/")
        .map_err(|_| io::Error::other("the staging folder is not an absolute path"))?;
    let root = platform::open_beneath(
        File::open("/")?.as_fd(),
        scratch,
        OFlag::O_RDONLY | OFlag::O_DIRECTORY,
        Mode::empty(),
        false,
    )?;
    let rel = image
        .strip_prefix(&work.scratch)
        .map_err(|_| unsupported("sealed VMM requires private per-run staged objects"))?;
    // Non-blocking: a FIFO at the path cannot stall the open.
    let lower = File::from(platform::open_beneath(
        root.as_fd(),
        rel,
        OFlag::O_RDONLY | OFlag::O_NONBLOCK,
        Mode::empty(),
        true,
    )?);
    // The workspace snapshot: a private staged folder. The VMM opens every
    // entry of it from this descriptor before its Seatbelt profile.
    let workspace = work
        .workspace
        .as_deref()
        .map(|dir| {
            let rel = dir
                .strip_prefix(&work.scratch)
                .map_err(|_| unsupported("sealed VMM requires private per-run staged objects"))?;
            let dir = File::from(platform::open_beneath(
                root.as_fd(),
                rel,
                OFlag::O_RDONLY | OFlag::O_DIRECTORY,
                Mode::empty(),
                true,
            )?);
            Ok::<_, io::Error>(dir)
        })
        .transpose()?;
    drop(root);
    if !lower.metadata()?.is_file() {
        return Err(io::Error::other("invalid staged object type"));
    }
    nix::fcntl::fcntl(&lower, nix::fcntl::FcntlArg::F_SETFL(OFlag::empty()))?;
    attempting(VmStage::MachineConfig);
    let cfg = Config {
        id: run.seal_id,
        parent: std::process::id() as i32,
        mib: work.memory_mib,
        cpus: work
            .vcpus
            .try_into()
            .map_err(|_| unsupported("unsupported sealed vCPU count"))?,
        cwd: work.workdir,
        mac: stack.guest_mac(),
        ip: stack.guest_ipv4(),
        gw: stack.gateway_ipv4(),
        net: net.as_raw_fd(),
        gate: guest_gate.as_raw_fd(),
        env: guest_env.as_raw_fd(),
        output: output_write.as_raw_fd(),
        hidden: plan.hidden_dirs,
        lower: lower.as_raw_fd(),
        workspace: workspace.as_ref().map(AsRawFd::as_raw_fd),
        exact,
        folders,
    };
    cfg.validate()?;
    // F2 order: the folders, the exact files, then the snapshot.
    if cfg.workspace.is_some() {
        specs.push(iii_supervisor::sealed_gate::MountSpec::source_snapshot());
    }
    let frame = cfg.encode()?;
    // The VMM's stdin (the frame) and stdout (the progress bytes).
    let (setup_read, setup_write) = platform::pipe()?;
    let (status_read, status_write) = platform::pipe()?;
    let interrupt = host_gate.try_clone()?;
    attempting(VmStage::ChildExecEnrollment);
    let output = crate::sealed::output::Relay::start(output_read)?;
    // P48: the record is empty before the spawn, so a VMM never runs
    // unrecorded (an empty record keeps the run's claim).
    // The record calls sync the disk: not on this runtime's thread. A
    // cancel before the record is taken removes it (no VMM yet).
    let scratch = work.scratch.clone();
    let (made, taken) = oneshot::channel();
    tokio::task::spawn_blocking(move || {
        if let Err(Ok(record)) = made.send(VmmRecord::expect(&scratch)) {
            let _ = record.forget();
        }
    });
    let record = taken.await.map_err(io::Error::other)??;
    let spawned = {
        // Each kept descriptor keeps its number in the VMM (the frame names
        // them); stdin and stdout are the setup pipes, stderr /dev/null.
        let keep = [
            (net.as_fd(), cfg.net),
            (guest_gate.as_fd(), cfg.gate),
            (guest_env.as_fd(), cfg.env),
            (output_write.as_fd(), cfg.output),
            (lower.as_fd(), cfg.lower),
            (setup_read.as_fd(), 0),
            (status_write.as_fd(), 1),
        ];
        let workspace = workspace.as_ref().zip(cfg.workspace);
        let keep: Vec<_> = keep
            .into_iter()
            .chain(workspace.map(|(dir, n)| (dir.as_fd(), n)))
            // The grant devices (TreeFs stream, exact lanes) keep their own.
            .chain(grants.iter().map(|fd| (fd.as_fd(), fd.as_raw_fd())))
            .collect();
        // Its own group: if this boot owner dies before the resume, the
        // suspended VMM's group is orphaned and the kernel ends it
        // (`spawn_clean`).
        platform::spawn_clean(Spawn {
            mode: OsStr::new(VMM_MODE),
            args: &[],
            keep: &keep,
            new_group: true,
            env: &[],
        })
    };
    let child = match spawned {
        Ok(child) => child,
        Err(e) => {
            // No VMM is left (`spawn_clean`): the empty record must not keep
            // the run's claim.
            let _ = tokio::task::spawn_blocking(move || record.forget()).await;
            return Err(e);
        }
    };
    // The VMM holds the only other copies now: its output write end too, so
    // the copy ends with it.
    drop((
        net,
        guest_gate,
        guest_env,
        output_write,
        lower,
        workspace,
        setup_read,
        status_write,
        grants,
    ));
    // From here the VMM's reap decides the exact files' proof.
    let end = end.take();
    let pid = child.id();
    let vmm = Arc::new(Vmm(Mutex::new(child)));
    // Runtime shutdown waits for blocking tasks. Dropping the boot owner's
    // outer future cannot cancel the reap. Before the VMM gets anything of
    // the run, its identity goes in the record; only then can it be reaped
    // (`spawned` needs the unreaped child).
    let waiter = vmm.clone();
    let (written, recorded) = oneshot::channel();
    let reaped = tokio::task::spawn_blocking(move || {
        // The VMM was the lanes' only other holder: once reaped, whatever
        // its status, the END can say so. A failed wait proves nothing.
        // `true` with no exact files.
        let proved = |status: &io::Result<ExitStatus>| match (status, end) {
            (Ok(_), Some(end)) => end.prove(),
            (Ok(_), None) => true,
            (Err(_), _) => false,
        };
        if let Err(e) = record.spawned(pid) {
            waiter.kill();
            let status = waiter.wait();
            // Reaped: no VMM of this record is left.
            if status.is_ok() {
                let _ = record.forget();
            }
            proved(&status);
            let _ = written.send(Err(e));
            output.finish(crate::sealed::output::DRAIN_WAIT);
            return Err(io::Error::other("the sealed VMM was not recorded"));
        }
        drop(record);
        let _ = written.send(Ok(()));
        let status = waiter.wait();
        let proof = proved(&status);
        // The VMM was the only writer: its last bytes reach the log before the end.
        output.finish(crate::sealed::output::DRAIN_WAIT);
        reaped_end(status, proof)
    });
    let (stop, stopped) = oneshot::channel();
    let (finish, done) = oneshot::channel();
    let for_relay = RelayGuard(vmm.clone());
    tokio::spawn(async move {
        let _ = finish.send(vmm_end(stopped, reaped, relay, move || drop(for_relay)).await);
    });
    let mut owner = Owner {
        vmm,
        stop: Some(stop),
        done,
        gate: None,
        interrupt,
    };
    // The owner kills the VMM on any error or a cancel from here; the reap
    // waits for the record.
    recorded.await.map_err(io::Error::other)??;
    attempting(VmStage::SetupPipe);
    let input = Sender::from_owned_fd(setup_write)?;
    let status = Receiver::from_owned_fd(status_read)?;
    timeout(DEADLINE, startup::deliver(input, &frame, status)).await??;
    attempting(VmStage::GuestInstallGate);
    let id = cfg.id;
    let install = tokio::task::spawn_blocking(move || HostGate::install(host_gate, &id, &specs));
    let (_, gate) = timeout(DEADLINE, async {
        tokio::try_join!(env.write_all(&env_frame), async {
            use iii_supervisor::sealed_gate::InstallRefusal;
            install.await?.inspect_err(|error| {
                if let Some(reason) = error
                    .get_ref()
                    .and_then(|e| e.downcast_ref::<InstallRefusal>())
                {
                    attempting(match reason {
                        InstallRefusal::Mount => VmStage::GuestMount,
                        InstallRefusal::Workspace => VmStage::GuestWorkspace,
                        InstallRefusal::Network => VmStage::GuestNetwork,
                        InstallRefusal::Command => VmStage::GuestCommand,
                        InstallRefusal::Resources => VmStage::GuestResources,
                    });
                }
            })
        })
    })
    .await??;
    if !matches!(
        owner.done.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ) {
        return Err(io::Error::other("VMM ended before installation"));
    }
    owner.gate = Some(gate);
    Ok(Box::new(owner))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};

    #[expect(
        clippy::zombie_processes,
        reason = "`Vmm` reaps it through `CleanChild`"
    )]
    fn vmm(program: &str, args: &[&str]) -> Vmm {
        // No parallel test's half-made descriptor reaches the child.
        let _lock = platform::fd_lock();
        let child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        // Only `Vmm` reaps it: std's `Child` drop neither waits nor kills.
        Vmm(Mutex::new(CleanChild::from_pid(child.id()).unwrap()))
    }

    #[test]
    fn a_kill_ends_the_vmm_and_nothing_reaches_it_after_the_reap() {
        let vmm = vmm("/bin/sleep", &["30"]);
        vmm.kill();
        let status = vmm.wait().unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL));
        // Reaped: the kill is a no-op and the status stays.
        vmm.kill();
        assert_eq!(vmm.wait().unwrap().signal(), Some(libc::SIGKILL));
        assert!(vmm_exit(status).is_err());
    }

    #[test]
    fn the_reap_sees_an_exit_before_and_after_its_watch() {
        let done = vmm("/usr/bin/true", &[]);
        std::thread::sleep(Duration::from_millis(200));
        assert!(done.wait().unwrap().success());
        let later = vmm("/bin/sh", &["-c", "sleep 0.3; exit 7"]);
        let status = later.wait().unwrap();
        assert_eq!(status.code(), Some(7));
        let error = vmm_exit(status).unwrap_err();
        assert_eq!(runtime::exit_code(&error).map(|c| c.get()), Some(7));
    }

    /// Files L5: an END the owner did not take after the reap is no
    /// orderly end, even with exit 0 or the workload's own code: no code
    /// for an end record.
    #[test]
    fn an_unproved_exact_end_is_no_orderly_end() {
        let ok = ExitStatus::from_raw(0);
        let seven = ExitStatus::from_raw(7 << 8);
        assert!(reaped_end(Ok(ok), true).is_ok());
        let code = |r: io::Result<()>| runtime::exit_code(&r.unwrap_err()).map(|c| c.get());
        assert_eq!(code(reaped_end(Ok(seven), true)), Some(7));
        for status in [ok, seven] {
            let unproved = reaped_end(Ok(status), false);
            assert!(unproved.is_err(), "{status:?}");
            assert_eq!(code(unproved), None, "{status:?}");
        }
        assert!(reaped_end(Err(io::Error::other("wait")), true).is_err());
    }

    #[test]
    fn a_kill_from_another_thread_wakes_the_reap() {
        let vmm = Arc::new(vmm("/bin/sleep", &["30"]));
        let killer = vmm.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            killer.kill();
        });
        let started = std::time::Instant::now();
        assert_eq!(vmm.wait().unwrap().signal(), Some(libc::SIGKILL));
        assert!(started.elapsed() < Duration::from_secs(5));
        t.join().unwrap();
    }
}
