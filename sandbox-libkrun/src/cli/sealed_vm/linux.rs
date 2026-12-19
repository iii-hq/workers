use super::{BootPlan, InstalledBackend, ReceivedGrants, SealJournal};
use crate::{
    cli::firmware::libkrunfw_bytes::LIBKRUNFW_BYTES, sealed::boot_plan::Lower, wire::SealBoundary,
};
use iii_network::{
    NetworkConfig, SmoltcpNetwork,
    seal::{SealPolicy, SealedNetwork},
};
use iii_supervisor::{
    env_channel,
    sealed_gate::{HostGate, MountSpec},
};
use std::{
    fs::File,
    io,
    net::{Shutdown, ToSocketAddrs},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::AsyncWriteExt,
    net::unix::pipe::{Receiver, Sender},
    sync::oneshot,
    time::timeout,
};

mod cmdline;
mod confined;
mod entry;
mod filter;
#[cfg(test)]
mod grant_tests;
mod grants;
use super::{VmStage, attempting, unsupported};
mod startup;
use crate::cli::sealed_jail::drain::Pending;
use crate::sealed::{cgroup, door, root_step, runtime};
use grants::GrantPlan;
use iii_door::Role;
const DEADLINE: Duration = Duration::from_secs(45);

pub(super) fn prerequisites() -> io::Result<()> {
    attempting(VmStage::BootAssets);
    if !iii_filesystem::init::has_init() {
        return Err(unsupported(
            "sealed VM requires the same-build embedded iii-init with iii.seal",
        ));
    }
    if LIBKRUNFW_BYTES.is_empty() {
        return Err(unsupported(
            "sealed VM requires embedded verified libkrunfw",
        ));
    }
    attempting(VmStage::BootIdentity);
    confined::unprivileged()?;
    attempting(VmStage::KvmAccess);
    let dev = std::fs::metadata("/dev/kvm").map_err(|_| unsupported("missing KVM device"))?;
    use std::os::unix::fs::MetadataExt;
    if dev.mode() & libc::S_IFMT != libc::S_IFCHR || dev.rdev() != libc::makedev(10, 232) {
        return Err(unsupported("unexpected KVM device identity"));
    }
    if unsafe {
        libc::faccessat(
            libc::AT_FDCWD,
            c"/dev/kvm".as_ptr(),
            libc::R_OK | libc::W_OK,
            libc::AT_EACCESS,
        )
    } != 0
    {
        return Err(unsupported(
            "KVM device is not accessible to the boot identity",
        ));
    }
    attempting(VmStage::CgroupDelegation);
    cgroup::delegated()?;
    Ok(())
}

// Private child frame has no host path, worker environment or command. Fds
// stay CLOEXEC everywhere except this specific single-use child exec.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    id: String,
    parent: i32,
    mib: u32,
    cpus: u8,
    cwd: String,
    mac: [u8; 6],
    ip: std::net::Ipv4Addr,
    gw: std::net::Ipv4Addr,
    net: RawFd,
    gate: RawFd,
    env: RawFd,
    /// The write end of the workload output pipe: the `iii.output` port.
    output: RawFd,
    hidden: Vec<(u64, u64)>,
    lower: RawFd,
    workspace: Option<RawFd>,
    /// One `files` device for every exact file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exact: Option<grants::ExactFds>,
    /// One `folders` device for every folder: the proxy's TreeFs stream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folders: Option<RawFd>,
}
/// R2: the frame bound is derived from the exact file count, which leads
/// the frame: the fixed fields, then one mode (`false,`) per file.
fn cfg_max(files: u32) -> Option<usize> {
    const FIXED: usize = 64 * 1024;
    const PER_FILE: usize = "false,".len();
    usize::try_from(files)
        .ok()?
        .checked_mul(PER_FILE)?
        .checked_add(4 + FIXED)
}
impl Config {
    fn fds(&self) -> Vec<RawFd> {
        let mut v = vec![self.net, self.gate, self.env, self.output, self.lower];
        v.extend(self.workspace);
        v.extend(self.folders);
        v.extend(self.exact.iter().flat_map(|e| e.channels));
        v
    }
    /// The folder proxy's stream: the only view the filter knows.
    fn files(&self) -> io::Result<u32> {
        let n = self.exact.as_ref().map_or(0, |e| e.read_only.len());
        u32::try_from(n).map_err(|_| unsupported("too many sealed exact files"))
    }
    /// `u32 files | json`, at most `cfg_max(files)` bytes.
    fn encode(&self) -> io::Result<Vec<u8>> {
        let files = self.files()?;
        let mut frame = files.to_be_bytes().to_vec();
        serde_json::to_writer(&mut frame, self)
            .map_err(|_| io::Error::other("invalid private VMM frame"))?;
        if cfg_max(files).is_none_or(|max| frame.len() > max) {
            return Err(io::Error::other("private VMM frame too large"));
        }
        Ok(frame)
    }
    /// Reads one frame of `len` bytes; the bound comes from its file count.
    fn decode(len: usize, mut input: impl io::Read) -> io::Result<Self> {
        let invalid = || io::Error::other("invalid private VMM frame size");
        let mut count = [0; 4];
        input.read_exact(&mut count)?;
        let files = u32::from_be_bytes(count);
        if !cfg_max(files).is_some_and(|max| (5..=max).contains(&len)) {
            return Err(invalid());
        }
        let mut data = vec![0; len - 4];
        input.read_exact(&mut data)?;
        let cfg: Self = serde_json::from_slice(&data)
            .map_err(|_| io::Error::other("invalid private VMM frame"))?;
        if cfg.files()? != files {
            return Err(invalid());
        }
        Ok(cfg)
    }
    fn validate(&self) -> io::Result<()> {
        if self.parent <= 1
            || self.mib < 64
            || self.mib > 32768
            || !(1..=32).contains(&self.cpus)
            || self.id.len() != 32
            || !self
                .id
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            || !self.cwd.starts_with('/')
            || self.cwd.len() > 512
            || !self
                .cwd
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"/-_.".contains(&c))
            || self.exact.as_ref().is_some_and(|e| {
                e.read_only.is_empty() || e.channels.iter().any(|fd| !(3..2048).contains(fd))
            })
            || self.folders.is_some_and(|fd| !(3..2048).contains(&fd))
        {
            return Err(unsupported(
                "unsupported sealed VM shape, run identity or kernel workdir",
            ));
        }
        let mut fds = self.fds();
        let n = fds.len();
        fds.sort_unstable();
        fds.dedup();
        if fds.len() != n || fds[0] < 3 {
            return Err(io::Error::other("invalid private VMM descriptors"));
        }
        Ok(())
    }
}
fn pin(base: &File, path: &std::path::Path, directory: bool, same_mount: bool) -> io::Result<File> {
    use nix::fcntl::{OFlag, OpenHow, ResolveFlag, openat2};
    use std::path::Component;
    if path.as_os_str().is_empty() || !path.components().all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(io::Error::other("invalid staged object path"));
    }
    let flags = OFlag::O_PATH
        | OFlag::O_CLOEXEC
        | if directory {
            OFlag::O_DIRECTORY
        } else {
            OFlag::empty()
        };
    let mut resolve = ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS;
    if same_mount {
        resolve |= ResolveFlag::RESOLVE_NO_XDEV;
    }
    let file = File::from(openat2(
        base,
        path,
        OpenHow::new().flags(flags).resolve(resolve),
    )?);
    let st = file.metadata()?;
    if !(if directory { st.is_dir() } else { st.is_file() }) {
        return Err(io::Error::other("invalid staged object type"));
    }
    Ok(file)
}
struct Stop(OwnedFd, std::sync::Weak<cgroup::Group>);
impl Stop {
    fn kill(&self) {
        // An owned pidfd cannot signal a subsequently reused pid. If the
        // caller's signal policy rejects SIGKILL, use the same run's leaf.
        let rc = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.0.as_raw_fd(),
                libc::SIGKILL,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            )
        };
        if rc < 0
            && io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
            && let Some(group) = self.1.upgrade()
        {
            group.kill();
        }
    }
}
// Cancelling an ambiguous release must stop the child even if the caller
// temporarily retains the owner. Disarm only after a positive init ACK.
struct ReleaseGuard(Option<Arc<Stop>>);
impl Drop for ReleaseGuard {
    fn drop(&mut self) {
        if let Some(target) = &self.0 {
            target.kill();
        }
    }
}
struct RelayGuard(Arc<Stop>);
impl Drop for RelayGuard {
    fn drop(&mut self) {
        self.0.kill();
    }
}
struct Owner {
    process: Arc<Stop>,
    stop: Option<oneshot::Sender<()>>,
    done: oneshot::Receiver<io::Result<()>>,
    gate: Option<HostGate<UnixStream>>,
    interrupt: UnixStream,
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.process.kill();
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
        let mut cancel = ReleaseGuard(Some(self.process.clone()));
        let result = tokio::select! {
            biased;
            _ = &mut self.done => Err(io::Error::other("VMM ended before release")),
            r = timeout(DEADLINE, tokio::task::spawn_blocking(move || gate.release())) => r??,
        };
        if result.is_ok() {
            cancel.0.take();
        }
        if result.is_err() {
            self.process.kill();
            self.stop.take();
            let _ = self.interrupt.shutdown(Shutdown::Both);
        }
        result
    }
    async fn wait(&mut self) -> io::Result<()> {
        (&mut self.done).await.map_err(io::Error::other)?
    }
}

/// The exact files' end proof (the jail's drain witness), on this trusted
/// boot owner's own copy of the lanes, taken before any refusal. The proof
/// is written before that copy closes, and only for a refusal before the
/// VMM exists (here) or the VMM's reap (`end_exact`). Nothing the guest
/// controls holds the witness or this copy. Any other end of the lanes (this
/// owner ends first, or its wait fails) is a provider loss.
pub(super) async fn install(
    plan: BootPlan,
    received: ReceivedGrants,
    journal: Arc<SealJournal>,
) -> io::Result<Box<dyn InstalledBackend>> {
    let mut end = match grants::exact_lanes(&received)? {
        Some(lanes) => {
            let scratch = plan.workload.scratch.strip_prefix("/");
            let scratch = pin(
                &File::open("/")?,
                scratch.map_err(io::Error::other)?,
                true,
                false,
            )?;
            Some(ExactEnd {
                proof: Pending::take(&scratch, &plan.run)?,
                lanes,
            })
        }
        None => None,
    };
    let result = boot(plan, received, journal, &mut end).await;
    if result.is_err()
        && let Some(end) = end.take()
    {
        end.prove();
    }
    result
}

/// The exact files' end proof and this boot owner's own copy of the lanes.
/// Fields drop in order: the proof (no witness unless `prove` wrote it),
/// then the lanes.
struct ExactEnd {
    proof: Pending,
    lanes: (UnixStream, UnixStream),
}
impl ExactEnd {
    /// The witness, then the lanes close. No witness when a lane is shut
    /// down already: the VMM's client breaks off that way while it runs
    /// (`Wire::break_off`), and the owner must read it as a loss however
    /// late it sees it. The owner's own shutdown (a revoke, or its failure,
    /// which is sticky) needs no witness.
    fn prove(self) {
        let Self { proof, lanes } = self;
        let mut fds = [&lanes.0, &lanes.1].map(|s| libc::pollfd {
            fd: s.as_raw_fd(),
            events: libc::POLLRDHUP,
            revents: 0,
        });
        // Timeout 0; an event (POLLHUP and POLLERR always count) or an error
        // writes no witness.
        let shut = loop {
            // SAFETY: both sockets and the poll array stay live across the call.
            let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, 0) };
            if n >= 0 {
                break n != 0;
            }
            if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                break true;
            }
        };
        if !shut {
            let _ = proof.finish(Ok(()));
        }
        drop(lanes);
    }
}

/// The witness for a VMM this owner reaped, whatever its status, then the
/// lanes close (`ExactEnd::prove`). The VMM was their only other holder, so
/// no guest can reach them now: its own exit (0, or the workload's code) and
/// a signal (the run's memory limit, a crash, or this owner's own kill) are
/// an orderly end for the owner. A failed wait writes none.
fn end_exact(end: Option<ExactEnd>, vmm: &io::Result<std::process::ExitStatus>) {
    if let Some(end) = end
        && vmm.is_ok()
    {
        end.prove();
    }
}

/// The VMM's end, as `Owner::wait` reads it. `kill` stops a VMM that still
/// runs. The packet relay ends as the VMM exits (its EOF), most often before
/// the reap: then the VMM's own exit 0 is still an orderly end.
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

/// The VMM's reaped status: exit 0, or a failure that keeps its non-zero
/// code, which is the workload's (the guest's PID 1 passes it on).
fn vmm_exit(status: std::process::ExitStatus) -> io::Result<()> {
    if status.success() {
        Ok(())
    } else {
        Err(runtime::exited(status, "sealed VMM failed"))
    }
}

/// Why the door cannot run this adapter as the VMM here, for
/// `adapter::info` (the reason a start would give, G4); `None` on a host that
/// needs no door.
pub(super) fn door_unavailable() -> Option<String> {
    door::unavailable(Role::Vmm, door::REASON_MAX - "vm: ".len())
}

/// The VMM's exec. Through the door (a restricting host): `iii-door v1 vmm
/// <image> <sig|-> -- __sealed-vmm`, the image being the daemon's sealed
/// memfd of this adapter; the door execs it in place, and `__sealed-vmm`
/// makes its own namespaces under the door's label. Else `/proc/self/exe
/// __sealed-vmm`. Either way: an empty env (the door's role `vmm` refuses any
/// other), the setup and progress pipes. Stderr: through the door a pipe for
/// the door's own refusal line (`__sealed-vmm` moves its stderr to /dev/null
/// first, so nothing else writes it), else /dev/null.
fn vmm_command(door: Option<&door::DoorStart>) -> Command {
    let mut cmd = match door {
        Some(start) => start.command(super::VMM_MODE, &[]),
        None => {
            let mut cmd = Command::new("/proc/self/exe");
            cmd.arg(super::VMM_MODE);
            cmd
        }
    };
    cmd.env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(if door.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    cmd
}

/// The most bytes read from the door's stderr, and how long a failed setup
/// waits for them.
const SAID_MAX: u64 = 4096;
const SAID_WAIT: Duration = Duration::from_secs(2);

/// The door's stderr until it closes: the door's line, or nothing once
/// `__sealed-vmm` moved its own stderr to /dev/null.
fn door_said(pipe: std::process::ChildStderr) -> tokio::task::JoinHandle<Vec<u8>> {
    tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let mut said = Vec::new();
        let _ = pipe.take(SAID_MAX).read_to_end(&mut said);
        said
    })
}

/// The door's own refusal at its exec (a state its check before did not
/// see, such as a tracer): the root-step refusal with the door's reason, as
/// on the jail. `said` is only the door's stderr, never the guest's.
fn door_refusal(said: &[u8]) -> Option<io::Error> {
    let said = String::from_utf8_lossy(said);
    let token = crate::sandbox_daemon::jail::door_token(&said)?;
    Some(root_step::refused(door::DoorUnready::from_check_token(
        token,
    )))
}

/// The setup frame and the VMM's progress bytes. When they fail and the door
/// said why, its refusal replaces the stage.
async fn setup(
    input: Sender,
    frame: &[u8],
    status: Receiver,
    said: Option<tokio::task::JoinHandle<Vec<u8>>>,
) -> io::Result<()> {
    match timeout(DEADLINE, startup::deliver(input, frame, status)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(or_door_refusal(e, said).await),
        Err(elapsed) => Err(or_door_refusal(elapsed.into(), said).await),
    }
}

/// `failed`, or the door's refusal when the door said why (waiting at most
/// [`SAID_WAIT`] for its stderr to close). A door that refuses at once can
/// exit before the boot owner checks its cgroup, so the cgroup check uses
/// this too.
async fn or_door_refusal(
    failed: io::Error,
    said: Option<tokio::task::JoinHandle<Vec<u8>>>,
) -> io::Error {
    let said = match said {
        Some(said) => timeout(SAID_WAIT, said).await.ok().and_then(Result::ok),
        None => None,
    };
    said.as_deref().and_then(door_refusal).unwrap_or(failed)
}

/// The VMM child before its exec. First the state of every door child (its
/// readiness check too): no inheritable or ambient capability,
/// `no_new_privs`, PDEATHSIG, every fd >= 3 close-on-exec but the door's
/// (the door marks those close-on-exec again). Then the staged root as cwd
/// (only the VMM inherits it: the door execs in place; unlike an open fd,
/// CLONE_NEWNS maps the cwd to the copied tree; the root fd itself stays
/// close-on-exec and is never in the frame), the parent check, the cgroup
/// enrollment, and the explicit VMM resources inherited. The close-on-exec
/// sweep keeps the std spawn error pipe.
///
/// # Safety
/// Only in a `pre_exec` closure: raw async-signal-safe syscalls, no
/// allocation.
unsafe fn vmm_pre_exec(
    door_keep: &[RawFd],
    root: RawFd,
    parent: i32,
    enrollment: RawFd,
    keep: &[OwnedFd],
) -> io::Result<()> {
    // SAFETY: the caller's contract; scalar syscalls on held descriptors.
    unsafe {
        door::door_pre_exec(door_keep)?;
        if libc::fchdir(root) != 0
            || libc::getppid() != parent
            || libc::write(enrollment, b"0".as_ptr().cast(), 1) != 1
        {
            return Err(io::Error::last_os_error());
        }
        for fd in keep {
            if libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

async fn boot(
    plan: BootPlan,
    received: ReceivedGrants,
    journal: Arc<SealJournal>,
    end: &mut Option<ExactEnd>,
) -> io::Result<Box<dyn InstalledBackend>> {
    prerequisites()?;
    // Before any resource or exec: the signed door that runs this adapter as
    // the VMM, or its refusal (S300 with the reason). Its readiness check can
    // take seconds, so not on this runtime's only thread.
    let door = tokio::task::spawn_blocking(|| door::start(Role::Vmm))
        .await
        .map_err(io::Error::other)?
        .map_err(root_step::refused)?;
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
        mut keep,
    } = GrantPlan::prepare(&plan.folders, &plan.mediated_files, received)?;
    // Before any VMM resource: on x86 each device and env pair is on the
    // guest command line, which the guest kernel cuts with no error.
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
    // A system NSS resolver is blocking and not cancellable. Do not make
    // runtime shutdown wait on it. This one-shot process owns a single lookup
    // thread, started before any grants/cgroups/VMM are handed off to a child.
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
    let (host_gate, guest_gate) = UnixStream::pair()?;
    host_gate.set_read_timeout(Some(DEADLINE))?;
    host_gate.set_write_timeout(Some(DEADLINE))?;
    let (host_env, guest_env) = UnixStream::pair()?;
    host_env.set_nonblocking(true)?;
    let mut env = tokio::net::UnixStream::from_std(host_env)?;
    // The workload's stdout and stderr (the `iii.output` port), never parsed.
    let (output_read, output_write) = crate::sealed::output::pipe()?;
    attempting(VmStage::StagedObjects);
    let root = pin(
        &File::open("/")?,
        work.scratch.strip_prefix("/").map_err(io::Error::other)?,
        true,
        false,
    )?;
    let pin_staged = |p: &std::path::Path, dir| {
        pin(
            &root,
            p.strip_prefix(&work.scratch)
                .map_err(|_| unsupported("sealed VMM requires private per-run staged objects"))?,
            dir,
            true,
        )
    };
    let lower = pin_staged(&image, false)?;
    let workspace = work
        .workspace
        .as_deref()
        .map(|p| pin_staged(p, true))
        .transpose()?;
    // F2 order: the folders, the exact files, then the snapshot.
    if workspace.is_some() {
        specs.push(MountSpec::source_snapshot());
    }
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
    let frame = cfg.encode()?;
    attempting(VmStage::CgroupLimits);
    let group = Arc::new(cgroup::Group::create(cfg.mib, cfg.cpus.into(), || {
        crate::cli::sealed_jail::drain::LeafOwner::claim(
            &root,
            &plan.run,
            crate::wire::SealBoundary::Vm,
        )
    })?);
    let enrollment = group.enrollment()?;
    let mut cmd = vmm_command(door.as_ref());
    let door_keep = door.as_ref().map(door::DoorStart::keep).unwrap_or_default();
    keep.extend([
        net,
        guest_gate.into(),
        guest_env.into(),
        output_write,
        lower.into(),
    ]);
    keep.extend(workspace.map(OwnedFd::from));
    let parent = cfg.parent;
    // SAFETY: `vmm_pre_exec` makes only async-signal-safe syscalls on held
    // descriptors; every value is made before the fork.
    unsafe {
        cmd.pre_exec(move || {
            // The door, its image and signature stay open until the exec.
            let _door = &door;
            vmm_pre_exec(
                &door_keep,
                root.as_raw_fd(),
                parent,
                enrollment.as_raw_fd(),
                &keep,
            )
        });
    }
    let interrupt = host_gate.try_clone()?;
    attempting(VmStage::ChildExecEnrollment);
    let output = crate::sealed::output::Relay::start(output_read)?;
    let mut child = cmd.spawn()?;
    // Our copy of the output's write end goes with `cmd`: the VMM holds the only one.
    drop(cmd);
    // From here the VMM's own end decides the exact files' proof.
    let end = end.take();
    let pid = child.id();
    // The waiter doesn't own the child until pidfd_open succeeds, so its pid
    // cannot be reclaimed in between. Reap synchronously on this error path.
    attempting(VmStage::Pidfd);
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if raw < 0 {
        let e = io::Error::last_os_error();
        let _ = child.kill();
        end_exact(end, &child.wait());
        return Err(unsupported(format!("sealed VMM requires pidfd_open: {e}")));
    }
    let process = Arc::new(Stop(
        unsafe { OwnedFd::from_raw_fd(raw as i32) },
        Arc::downgrade(&group),
    ));
    // Being able to open a pidfd is not proof that the boot owner's own
    // syscall policy permits pidfd_send_signal. Check the exact capability.
    if unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            process.0.as_raw_fd(),
            0,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    } < 0
    {
        group.kill();
        let _ = child.kill();
        end_exact(end, &child.wait());
        return Err(unsupported("sealed VMM requires pidfd_send_signal"));
    }
    let enrolled = group.verify(pid);
    let input = child.stdin.take();
    let status = child.stdout.take();
    let said = child.stderr.take().map(door_said);
    // Runtime shutdown waits for blocking tasks. Dropping the boot owner's
    // outer future cannot cancel wait(2) or release/remove the cgroup early.
    let reaped = tokio::task::spawn_blocking(move || {
        let status = child.wait();
        // The VMM was the only writer: its last bytes reach the log before the end.
        output.finish(crate::sealed::output::DRAIN_WAIT);
        end_exact(end, &status);
        let result = status.and_then(vmm_exit);
        group.retire()?;
        result
    });
    let (stop, stopped) = oneshot::channel();
    let (finish, done) = oneshot::channel();
    let for_relay = RelayGuard(process.clone());
    tokio::spawn(async move {
        let _ = finish.send(vmm_end(stopped, reaped, relay, move || drop(for_relay)).await);
    });
    let mut owner = Owner {
        process,
        stop: Some(stop),
        done,
        gate: None,
        interrupt,
    };
    attempting(VmStage::CgroupMembership);
    let said = match enrolled {
        Ok(()) => said,
        Err(e) => return Err(or_door_refusal(e, said).await),
    };
    attempting(VmStage::SetupPipe);
    let input = Sender::from_owned_fd(
        input
            .ok_or_else(|| io::Error::other("missing VMM setup pipe"))?
            .into(),
    )?;
    let status = Receiver::from_owned_fd(
        status
            .ok_or_else(|| io::Error::other("missing VMM hardening pipe"))?
            .into(),
    )?;
    setup(input, &frame, status, said).await?;
    attempting(VmStage::GuestInstallGate);
    let install =
        tokio::task::spawn_blocking(move || HostGate::install(host_gate, &cfg.id, &specs));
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

pub(super) fn vmm() -> io::Result<()> {
    use std::io::Read;
    if std::env::args_os().count() != 2 || std::env::vars_os().next().is_some() {
        return Err(unsupported("private VMM requires a clean exec"));
    }
    // `main` made it so before any other work (`undumpable_first`).
    // SAFETY: a scalar prctl.
    if unsafe { libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        return Err(unsupported("private VMM must not be dumpable"));
    }
    let mut header = [0u8; 4];
    let mut input = io::stdin().lock();
    input.read_exact(&mut header)?;
    let len = u32::from_be_bytes(header) as usize;
    let cfg = Config::decode(len, &mut input)?;
    drop(input);
    cfg.validate()?;
    confined::enter(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_start(signed: bool) -> door::DoorStart {
        use std::os::fd::AsFd;
        let open = || OwnedFd::from(File::open("/dev/null").unwrap());
        let payload: &'static OwnedFd = Box::leak(Box::new(open()));
        door::DoorStart {
            door: Arc::new(door::InstalledDoor {
                fd: open(),
                abi: iii_door::abi::AbiLine::current(),
            }),
            role: Role::Vmm,
            payload: payload.as_fd(),
            signature: signed.then(open),
        }
    }

    /// A sealed, read-only memfd of `bytes`, as the daemon's `vmm` image.
    #[cfg(feature = "integration-vm")]
    fn sealed_image(bytes: &[u8]) -> OwnedFd {
        use std::io::Write;
        let flags = libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING;
        // SAFETY: a valid C string and flags.
        let mut raw =
            unsafe { libc::memfd_create(c"sandbox-libkrun".as_ptr(), flags | libc::MFD_EXEC) };
        if raw < 0 {
            // SAFETY: as above (before Linux 6.3 there is no MFD_EXEC).
            raw = unsafe { libc::memfd_create(c"sandbox-libkrun".as_ptr(), flags) };
        }
        assert!(raw >= 0, "memfd_create: {}", io::Error::last_os_error());
        // SAFETY: a fresh descriptor.
        let mut file = File::from(unsafe { OwnedFd::from_raw_fd(raw) });
        file.write_all(bytes).unwrap();
        let seals =
            libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
        // SAFETY: fcntl on our descriptor.
        assert_eq!(unsafe { libc::fcntl(raw, libc::F_ADD_SEALS, seals) }, 0);
        // Read-only, so no writable descriptor stays open at the exec.
        let image = File::open(format!("/proc/self/fd/{raw}")).unwrap();
        drop(file);
        image.into()
    }

    /// The CI door lane: a host that restricts user namespaces, after
    /// `sudo <folder>/iii-door install --trust-key <job key>`, with
    /// `SEALED_TEST_ADAPTER` the adapter built with `embed-init,embed-libkrunfw`
    /// and signed beside it (`sandbox-libkrun.iii-sig`). The installed door
    /// admits the adapter as role `vmm`, and `__sealed-vmm` makes its
    /// namespaces and writes its maps under the door's label, not dumpable but
    /// for that window: progress `V N U M`. Without the label the map write
    /// is EPERM (no `M`); without the window it is EACCES (no `M`).
    #[cfg(feature = "integration-vm")]
    #[test]
    #[ignore = "needs the installed signed door: the CI door lane runs it"]
    fn the_installed_door_runs_the_vmm_through_its_namespace_step() {
        use std::io::{Read, Write};
        use std::os::fd::AsFd;
        let adapter = std::path::PathBuf::from(
            std::env::var_os("SEALED_TEST_ADAPTER").expect("SEALED_TEST_ADAPTER"),
        );
        assert!(door::needed(), "the door lane needs a restricting host");
        // `__sealed-vmm` opens /dev/kvm before its namespace step.
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/kvm")
            .expect("the door lane needs /dev/kvm");
        let installed = door::pin_installed().expect("the installed door");
        let signature = std::fs::read(adapter.with_file_name("sandbox-libkrun.iii-sig")).unwrap();
        let signature = iii_door::sigfile::SignatureFile::parse(&signature).unwrap();
        let image: &'static OwnedFd =
            Box::leak(Box::new(sealed_image(&std::fs::read(&adapter).unwrap())));
        let start = door::DoorStart {
            door: Arc::new(installed),
            role: Role::Vmm,
            payload: image.as_fd(),
            signature: Some(door::signature_memfd(&signature).unwrap()),
        };
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("staged")).unwrap();
        let lower = File::create_new(root.path().join("staged/lower.erofs")).unwrap();
        let (net, _net) = UnixStream::pair().unwrap();
        let (gate, _gate) = UnixStream::pair().unwrap();
        let (env, _env) = UnixStream::pair().unwrap();
        let (_output, output) = crate::sealed::output::pipe().unwrap();
        let cfg = Config {
            parent: std::process::id() as i32,
            net: net.as_raw_fd(),
            gate: gate.as_raw_fd(),
            env: env.as_raw_fd(),
            output: output.as_raw_fd(),
            lower: lower.as_raw_fd(),
            workspace: None,
            ..fixture()
        };
        cfg.validate().unwrap();
        let frame = cfg.encode().unwrap();
        let keep: Vec<OwnedFd> = vec![net.into(), gate.into(), env.into(), output, lower.into()];
        let (enrolled, enrollment) = std::io::pipe().unwrap();
        let mut cmd = vmm_command(Some(&start));
        let door_keep = start.keep();
        let root_fd = File::open(root.path()).unwrap();
        let parent = cfg.parent;
        // SAFETY: as in `boot`.
        unsafe {
            cmd.pre_exec(move || {
                let _start = &start;
                vmm_pre_exec(
                    &door_keep,
                    root_fd.as_raw_fd(),
                    parent,
                    enrollment.as_raw_fd(),
                    &keep,
                )
            });
        }
        let mut child = cmd.spawn().unwrap();
        drop(cmd);
        drop(enrolled);
        let mut input = child.stdin.take().unwrap();
        input
            .write_all(&(frame.len() as u32).to_be_bytes())
            .unwrap();
        input.write_all(&frame).unwrap();
        drop(input);
        let mut progress = [0u8; 4];
        let read = child.stdout.take().unwrap().read_exact(&mut progress);
        let _ = child.kill();
        let status = child.wait().unwrap();
        // The door's own line, if it refused (the VMM moves its stderr away).
        let mut said = String::new();
        let _ = child.stderr.take().unwrap().read_to_string(&mut said);
        assert!(
            read.is_ok(),
            "no namespace step through the door ({status}): {progress:?} {said}"
        );
        assert_eq!(&progress, b"VNUM", "{status}: {said}");
    }

    fn argv(cmd: &Command) -> Vec<String> {
        cmd.get_args()
            .map(|a| a.to_str().unwrap().to_owned())
            .collect()
    }

    /// The door's own refusal at its exec is the root step with its reason;
    /// any other text keeps the stage.
    #[test]
    fn the_doors_exec_refusal_is_the_root_step() {
        use crate::sealed::control::{DoorToken, RootStepReason as R, StartupFailure as F};
        let typed = |said: &str| door_refusal(said.as_bytes()).map(|e| root_step::refusal(&e));
        assert_eq!(
            typed("iii-door: traced: a process traces the door\n"),
            Some(Some(F::RootStep(R::Refused(DoorToken("traced")))))
        );
        assert_eq!(
            typed("iii-door: unknown-key: no such key\n"),
            Some(Some(F::RootStep(R::KeyNotTrusted)))
        );
        assert_eq!(
            typed("iii-door: made-up: x\n"),
            Some(Some(F::RootStep(R::Refused(DoorToken::UNKNOWN))))
        );
        for not in [
            "",
            "warning\niii-door: traced: x",
            "iii-jail: mount: EPERM\n",
        ] {
            assert!(door_refusal(not.as_bytes()).is_none(), "{not:?}");
        }
    }

    /// A stand-in door that refuses at its exec: it says why on stderr and
    /// exits before the frame. The setup fails with its reason, not a stage;
    /// a child that says nothing, or a start with no door pipe, keeps the
    /// setup's own error.
    #[tokio::test]
    async fn a_door_that_refuses_at_exec_gives_its_reason() {
        use crate::sealed::control::{DoorToken, RootStepReason as R, StartupFailure as F};
        async fn start(script: &str, door_pipe: bool) -> io::Error {
            let mut child = std::process::Command::new("/bin/sh")
                .args(["-c", script])
                .env_clear()
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let said = child.stderr.take().filter(|_| door_pipe).map(door_said);
            let input = Sender::from_owned_fd(OwnedFd::from(child.stdin.take().unwrap())).unwrap();
            let status =
                Receiver::from_owned_fd(OwnedFd::from(child.stdout.take().unwrap())).unwrap();
            let result = setup(input, b"{}", status, said).await;
            child.wait().unwrap();
            result.expect_err(script)
        }
        let traced = "printf 'iii-door: traced: a process traces the door\\n' >&2; exit 2";
        let error = start(traced, true).await;
        assert_eq!(
            root_step::refusal(&error),
            Some(F::RootStep(R::Refused(DoorToken("traced")))),
            "{error}"
        );
        let unread = start(traced, false).await;
        assert_eq!(root_step::refusal(&unread), None, "{unread}");
        let (quiet, plain) = (start("exit 2", true).await, start("exit 2", false).await);
        assert_eq!(root_step::refusal(&quiet), None, "{quiet}");
        // Both keep the setup's own error. Which one depends on whether the
        // child's exit closes the pipe before or after the write, so accept
        // either, but only those two (never a door reason or a timeout).
        for kept in [&quiet, &plain] {
            assert!(
                matches!(
                    kept.kind(),
                    io::ErrorKind::BrokenPipe | io::ErrorKind::UnexpectedEof
                ),
                "{kept:?}"
            );
        }
    }

    /// A door that refused and exited before the cgroup check: the failed
    /// check gives the door's reason; with no door line, the check's error.
    #[tokio::test]
    async fn a_door_that_exits_before_the_cgroup_check_gives_its_reason() {
        use crate::sealed::control::{DoorToken, RootStepReason as R, StartupFailure as F};
        let said = |script: &str| {
            let mut child = std::process::Command::new("/bin/sh")
                .args(["-c", script])
                .env_clear()
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let said = child.stderr.take().map(door_said);
            child.wait().unwrap();
            said
        };
        let not_enrolled = || io::Error::other("the VMM is not in its cgroup");
        let refused = or_door_refusal(
            not_enrolled(),
            said("printf 'iii-door: traced: a process traces the door\\n' >&2; exit 2"),
        )
        .await;
        assert_eq!(
            root_step::refusal(&refused),
            Some(F::RootStep(R::Refused(DoorToken("traced"))))
        );
        let kept = or_door_refusal(not_enrolled(), said("exit 0")).await;
        assert_eq!(kept.to_string(), "the VMM is not in its cgroup");
        let none = or_door_refusal(not_enrolled(), None).await;
        assert_eq!(none.to_string(), "the VMM is not in its cgroup");
    }

    /// The door's reason is the VM's line in `seal_unavailable` (G4), within
    /// Compose's limit after `vm: `; a host that needs no door, or a door
    /// that is ready, adds none.
    #[test]
    fn the_vm_is_unavailable_with_the_doors_reason() {
        use door::{DoorReadiness, DoorUnready};
        for why in [
            DoorUnready::Absent,
            DoorUnready::V1Leftovers,
            DoorUnready::KeyNotTrusted,
            DoorUnready::Refused("traced"),
        ] {
            door::set_test_readiness(Role::Vmm, Some(DoorReadiness::Unready(why)));
            let line = door_unavailable().expect("a reason");
            assert!(
                line.chars().count() + "vm: ".len() <= door::REASON_MAX,
                "{line}"
            );
            let full = why.reason(std::path::Path::new("/x"));
            let head = full.split(": sudo").next().unwrap();
            assert!(line.starts_with(head), "{line} / {full}");
        }
        door::set_test_readiness(Role::Vmm, Some(DoorReadiness::NotNeeded));
        assert_eq!(door_unavailable(), None);
        door::set_test_readiness(Role::Vmm, None);
    }

    /// Through the door: the pinned door with role `vmm`, the image and the
    /// signature (or `-`) by descriptor, then `__sealed-vmm` and nothing
    /// else, with an empty env. The door keeps exactly those descriptors.
    /// Without: this binary as `__sealed-vmm`, empty env too.
    #[test]
    fn the_vmm_exec_goes_through_the_door_with_an_empty_env() {
        assert_eq!(iii_door::role::VMM_MODES, [super::super::VMM_MODE]);
        for signed in [true, false] {
            let start = fake_start(signed);
            let cmd = vmm_command(Some(&start));
            assert_eq!(
                cmd.get_program().to_str(),
                Some(format!("/proc/self/fd/{}", start.door.fd.as_raw_fd()).as_str())
            );
            let image = start.payload.as_raw_fd();
            let sig = start.signature.as_ref().map(AsRawFd::as_raw_fd);
            let sig_arg = sig.map_or("-".to_string(), |fd| fd.to_string());
            assert_eq!(
                argv(&cmd),
                [
                    "v1",
                    "vmm",
                    &image.to_string(),
                    &sig_arg,
                    "--",
                    "__sealed-vmm"
                ]
            );
            assert_eq!(
                start.keep(),
                [Some(image), sig].into_iter().flatten().collect::<Vec<_>>()
            );
            assert_eq!(cmd.get_envs().count(), 0);
            assert!(format!("{cmd:?}").starts_with("env -i "), "{cmd:?}");
        }
        let direct = vmm_command(None);
        assert_eq!(direct.get_program(), "/proc/self/exe");
        assert_eq!(argv(&direct), ["__sealed-vmm"]);
        assert_eq!(direct.get_envs().count(), 0);
        assert!(format!("{direct:?}").starts_with("env -i "), "{direct:?}");
    }
    pub(super) fn fixture() -> Config {
        Config {
            id: "a".repeat(32),
            parent: 42,
            mib: 256,
            cpus: 1,
            cwd: "/".into(),
            mac: [0; 6],
            ip: std::net::Ipv4Addr::LOCALHOST,
            gw: std::net::Ipv4Addr::LOCALHOST,
            net: 3,
            gate: 4,
            env: 5,
            output: 8,
            lower: 6,
            workspace: Some(7),
            exact: None,
            folders: None,
            hidden: vec![],
        }
    }
    /// The VM's exact files end in order only with this boot owner's proof
    /// (the jail's witness): never from the stand-in VMM, which holds the
    /// lanes and writes on them; for every VMM this owner reaped, whatever
    /// its status (exit 0, the workload's own exit code, 137 for a workload
    /// killed in the guest, or a signal such as the run's memory limit);
    /// never for a failed wait, an owner that ends before its reap, or lanes
    /// that the VMM's client broke off while it ran; and always before this
    /// owner's copy of the lanes closes.
    #[test]
    fn only_the_reaped_vmm_proves_the_exact_end_before_the_lanes_close() {
        use crate::cli::sealed_jail::drain::FilteredDrain;
        use std::os::unix::{fs::PermissionsExt, process::CommandExt};
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        /// The witness as the lanes close: a field dropped before them.
        struct Seen(Box<dyn Fn() -> bool + Send>, Arc<AtomicBool>);
        impl Drop for Seen {
            fn drop(&mut self) {
                self.1.store((self.0)(), SeqCst);
            }
        }
        let run: crate::wire::SealRun = serde_json::from_value(
            serde_json::json!({"vm_id":"local", "instance":1,"seal_id":"a".repeat(32)}),
        )
        .unwrap();
        // (the stand-in VMM, how this boot owner ends, proven)
        for (vmm, end, proven) in [
            ("exit 0", "reaped", true),
            ("exit 3", "reaped", true),
            ("exit 137", "reaped", true),
            ("kill -KILL $$", "reaped", true),
            ("kill -TERM $$", "reaped", true),
            ("exit 3", "wait failed", false),
            ("exit 3", "gone before the reap", false),
            ("exit 3", "reaped after a break", false),
        ] {
            let vmm_end = format!("{vmm}, {end}");
            let scratch = tempfile::Builder::new()
                .permissions(std::fs::Permissions::from_mode(0o700))
                .tempdir()
                .unwrap();
            let witness = FilteredDrain::arm(scratch.path(), &run).unwrap();
            let (owner, (ctrl, bytes)) =
                crate::sealed::exact_file::Owner::new([0; 32], vec![]).unwrap();
            owner.end_when(witness.completion().unwrap()).unwrap();
            let failure = owner.failure_signal();
            let seen = Arc::new(AtomicBool::new(!proven));
            let proof = ExactEnd {
                proof: Pending::take(&File::open(scratch.path()).unwrap(), &run)
                    .unwrap()
                    .hold(Seen(Box::new(witness.completion().unwrap()), seen.clone())),
                lanes: (ctrl.try_clone().unwrap(), bytes.try_clone().unwrap()),
            };
            // The VMM's client, which breaks off (shuts down) the lanes. Only in
            // its row: elsewhere `prove` closes the last copy of the lanes.
            let client = (end == "reaped after a break").then(|| ctrl.try_clone().unwrap());
            // The stand-in VMM gets its own lanes (fds 3 and 4), never the
            // witness, and writes on the control lane before it ends.
            let (c, b) = (ctrl.as_raw_fd(), bytes.as_raw_fd());
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", &format!("printf '\\001' >&3; {vmm}")]);
            // SAFETY: only async-signal-safe dup2 on descriptors held across spawn.
            unsafe {
                cmd.pre_exec(move || {
                    if libc::dup2(c, 3) < 0 || libc::dup2(b, 4) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let status = cmd.status();
            drop((ctrl, bytes));
            assert!(
                !owner.ended_by_itself(),
                "{vmm_end}: the boot owner's copy holds"
            );
            match end {
                "reaped" => end_exact(Some(proof), &status),
                "wait failed" => end_exact(Some(proof), &Err(io::Error::other("wait"))),
                "reaped after a break" => {
                    let client = client.expect("the client of this row");
                    client.shutdown(Shutdown::Both).unwrap();
                    drop(client);
                    end_exact(Some(proof), &status);
                }
                _ => drop(proof),
            }
            assert_eq!(
                seen.load(SeqCst),
                proven,
                "{vmm_end}: the witness as the lanes close"
            );
            let until = std::time::Instant::now() + Duration::from_secs(5);
            while !owner.ended_by_itself() {
                assert!(std::time::Instant::now() < until, "{vmm_end}");
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(*failure.borrow(), !proven, "{vmm_end}");
        }
    }

    /// Fail-closed: an exact-file owner that fails while the VMM still runs
    /// (here a frame of another generation) is a loss at once. Its shutdown
    /// leaves the VMM's later reap without a witness, and the loss stays.
    #[test]
    fn an_exact_owner_lost_while_the_vmm_runs_stays_lost_after_its_reap() {
        use crate::cli::sealed_jail::drain::FilteredDrain;
        use std::os::unix::fs::PermissionsExt;
        let run: crate::wire::SealRun = serde_json::from_value(
            serde_json::json!({"vm_id":"local", "instance":1,"seal_id":"a".repeat(32)}),
        )
        .unwrap();
        let scratch = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let witness = FilteredDrain::arm(scratch.path(), &run).unwrap();
        let (owner, (ctrl, bytes)) =
            crate::sealed::exact_file::Owner::new([0; 32], vec![]).unwrap();
        owner.end_when(witness.completion().unwrap()).unwrap();
        let failure = owner.failure_signal();
        let proof = ExactEnd {
            proof: Pending::take(&File::open(scratch.path()).unwrap(), &run).unwrap(),
            lanes: (ctrl.try_clone().unwrap(), bytes.try_clone().unwrap()),
        };
        // The stand-in VMM sends one request of another generation, reads the
        // control lane to its end (the owner's shutdown; at most 10 s, never a
        // hang), then exits 3.
        let (c, b) = (ctrl.as_raw_fd(), bytes.as_raw_fd());
        let mut cmd = Command::new("/bin/sh");
        cmd.args([
            "-c",
            "head -c 88 /dev/zero | tr '\\000' '\\377' >&3; timeout 10 cat <&3 >/dev/null; exit 3",
        ]);
        // SAFETY: only async-signal-safe dup2 on descriptors held across spawn.
        unsafe {
            cmd.pre_exec(move || {
                if libc::dup2(c, 3) < 0 || libc::dup2(b, 4) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let status = cmd.status();
        drop((ctrl, bytes));
        assert_eq!(status.as_ref().unwrap().code(), Some(3));
        assert!(*failure.borrow(), "the owner failed while the VMM ran");
        end_exact(Some(proof), &status);
        assert!(
            !witness.completion().unwrap()(),
            "a witness after the owner's shutdown"
        );
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while !owner.ended_by_itself() {
            assert!(std::time::Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(*failure.borrow(), "the loss stays");
    }

    /// A refusal before the VMM (a prerequisite, or here at the latest the
    /// lower image): `install` writes the proof before its copy of the lanes
    /// closes, so the manager's owner ends with no loss.
    #[tokio::test]
    async fn a_refusal_before_the_vmm_proves_the_exact_end() {
        use crate::cli::sealed_jail::drain::FilteredDrain;
        use crate::sealed::{
            boot_plan::{ExactSlot, Workload},
            handoff,
        };
        use std::os::unix::fs::PermissionsExt;
        let scratch = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let run: crate::wire::SealRun = serde_json::from_value(
            serde_json::json!({"vm_id":"local", "instance":1,"seal_id":"a".repeat(32)}),
        )
        .unwrap();
        let slots = vec![ExactSlot {
            guest_path: "/data/a".into(),
            read_only: true,
        }];
        let generation = handoff::exact::generation(&run, &slots).unwrap();
        let file = (
            tempfile::tempfile().unwrap(),
            iii_filesystem::GrantMode::ReadOnly,
        );
        let (owner, channels) =
            crate::sealed::exact_file::Owner::new(generation, vec![file]).unwrap();
        let witness = FilteredDrain::arm(scratch.path(), &run).unwrap();
        owner.end_when(witness.completion().unwrap()).unwrap();
        let failure = owner.failure_signal();
        // EFM1, as the boot child gets it; only the boot owner holds the lanes.
        let (tx, rx) = std::os::unix::net::UnixDatagram::pair().unwrap();
        handoff::exact::send(&tx, &run, &slots, &channels).unwrap();
        drop(channels);
        let view = handoff::exact::receive(&rx, &run, slots.clone()).unwrap();
        let received = ReceivedGrants::Mediated(handoff::MediatedGrants {
            folders: None,
            files: Some(view),
        });
        let plan = BootPlan {
            run: run.clone(),
            selected: SealBoundary::Vm,
            network: vec![],
            workload: Workload {
                scratch: scratch.path().into(),
                lower: Lower::Directory(scratch.path().into()),
                workspace: None,
                argv: vec!["true".into()],
                workdir: "/".into(),
                env: Default::default(),
                memory_mib: 256,
                vcpus: 1,
            },
            hidden_dirs: vec![],
            folders: vec![],
            mediated_files: slots,
        };
        let journal = Arc::new(SealJournal::new((&run).try_into().unwrap(), 16).unwrap());
        assert!(install(plan, received, journal).await.is_err());
        assert!(witness.completion().unwrap()());
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while !owner.ended_by_itself() {
            assert!(std::time::Instant::now() < until);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(
            !*failure.borrow(),
            "the refusal closed the lanes before the proof"
        );
    }

    /// The relay ends with the VMM: its own exit decides, and a non-zero
    /// code (the workload's) stays. A stop never is an orderly end, and a
    /// relay that ends while the VMM runs is killed: a signal keeps no code.
    #[tokio::test]
    async fn a_relay_that_ends_with_the_vmm_leaves_its_exit() {
        use std::os::unix::process::ExitStatusExt;
        for (by, vmm, ok, code) in [
            ("relay", 0, true, None),
            ("relay", 3 << 8, false, Some(3)),
            ("relay", 137 << 8, false, Some(137)),
            ("relay", libc::SIGKILL, false, None),
            ("stop", 0, false, None),
            ("stop", 3 << 8, false, None),
            ("reap", 0, true, None),
            ("reap", 3 << 8, false, Some(3)),
        ] {
            let (stop, stopped) = oneshot::channel();
            let (kill, killed) = std::sync::mpsc::channel();
            let reaped = tokio::task::spawn_blocking(move || {
                // The reap comes after the relay's EOF, and after a kill;
                // or first, with the relay still open.
                if by != "reap" {
                    killed.recv().unwrap();
                }
                vmm_exit(std::process::ExitStatus::from_raw(vmm))
            });
            let relay = async move {
                match by {
                    "relay" => Err(io::ErrorKind::UnexpectedEof.into()),
                    "stop" => {
                        drop(stop);
                        std::future::pending().await
                    }
                    _ => {
                        let _open = stop;
                        std::future::pending().await
                    }
                }
            };
            let end = vmm_end(stopped, reaped, relay, move || kill.send(()).unwrap()).await;
            assert_eq!(end.is_ok(), ok, "{by} {vmm}");
            let kept = end.err().and_then(|e| runtime::exit_code(&e));
            assert_eq!(kept.map(std::num::NonZeroU8::get), code, "{by} {vmm}");
        }
    }

    #[test]
    fn setup_frame_cannot_alias_ports_disks_or_stdio() {
        let mut cfg = fixture();
        cfg.validate().unwrap();
        cfg.net = cfg.gate;
        assert!(cfg.validate().is_err());
        let mut cfg = fixture();
        cfg.lower = 1;
        assert!(cfg.validate().is_err());
        let mut cfg = fixture();
        cfg.output = cfg.env;
        assert!(cfg.validate().is_err());
    }
    #[test]
    fn workdir_must_not_add_a_kernel_argument() {
        let mut cfg = fixture();
        cfg.cwd = "/path with spaces".into();
        assert!(cfg.validate().is_err());
    }
}
