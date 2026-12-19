use super::{
    cgroup::Group,
    filtered::{Helpers, Served},
    frame::{self, Work},
    groups, launcher,
    owner::{Guard, Owner, Stop},
    tap::Relay,
    unsupported,
};
use crate::{
    cli::jail_boot,
    sealed::{
        boot_plan::{BootPlan, ExactSlot, FolderSlot, Lower},
        handoff::ReceivedGrants,
        runtime::{self, InstalledBackend},
    },
    wire::{SealBoundary, SealMountKind},
};
use iii_network::{
    SmoltcpNetwork,
    seal::{SealJournal, SealPolicy, SealedNetwork},
};
use iii_supervisor::sealed_gate::{HostGate, MountSpec};
use nix::fcntl::{OFlag, OpenHow, ResolveFlag, openat2};
use std::{
    ffi::OsString,
    fs::File,
    io::{self, Read, Write},
    net::ToSocketAddrs,
    os::{
        fd::{AsRawFd, BorrowedFd, OwnedFd, RawFd},
        unix::{fs::MetadataExt, net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tokio::sync::oneshot;

type Ready = oneshot::Sender<io::Result<HostGate<UnixStream>>>;
const DEADLINE: Duration = Duration::from_secs(12);
/// At most this much of the launcher's stderr reaches ours after the install.
const SAID_LIMIT: usize = 64 * 1024;
/// How long the launcher's stderr may stay open after its reap.
const SAID_WAIT: Duration = Duration::from_secs(2);

pub(super) async fn install(
    plan: BootPlan,
    mounts: ReceivedGrants,
    journal: Arc<SealJournal>,
) -> io::Result<Box<dyn InstalledBackend>> {
    let guard = Guard(Stop::default());
    let stop = guard.0.clone();
    let runtime = tokio::runtime::Handle::current();
    let (ready, installed) = oneshot::channel();
    let (ended, done) = oneshot::channel();
    // The spawning thread stays alive through wait(), even after cancellation.
    // The dedicated boot runtime joins blocking tasks on shutdown, so normal
    // owner drop cannot strand a launcher, its namespace or its cgroup.
    tokio::task::spawn_blocking(move || {
        let mut ready = Some(ready);
        let result = run(plan, mounts, journal, runtime, stop, &mut ready);
        if let Some(ready) = ready {
            let error = result
                .err()
                .unwrap_or_else(|| io::Error::other("missing jail installation"));
            // The manager gets only a failure code. This one line goes to the
            // boot owner's stderr: the worker's console log. Not `eprintln!`,
            // which panics on a closed pipe and would lose the typed failure.
            let _ = writeln!(
                io::stderr(),
                "iii jail: install failed: {}",
                error.to_string().replace('\n', " / ")
            );
            let _ = ready.send(Err(error));
        } else {
            // After the release: the run's end, with the launcher's status.
            if let Err(e) = &result {
                let _ = writeln!(
                    io::stderr(),
                    "iii jail: run ended: {}",
                    e.to_string().replace('\n', " / ")
                );
            }
            let _ = ended.send(result);
        }
    });
    let gate = installed.await.map_err(io::Error::other)??;
    Ok(Box::new(Owner {
        guard,
        gate: Some(gate),
        done,
    }))
}

fn staged(base: &File, rel: &Path) -> io::Result<File> {
    if rel.as_os_str().is_empty()
        || !rel
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Err(unsupported("jail requires a private staged directory"));
    }
    Ok(openat2(
        base,
        rel,
        OpenHow::new()
            .flags(OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )?
    .into())
}
/// The jail takes no raw file grant: exact files come mediated
/// (`ReceivedGrants::Mediated`), and the manager refuses the rest before
/// launch. This is the second check.
fn file_grant(kind: SealMountKind) -> io::Error {
    if kind != SealMountKind::File {
        unsupported(
            "live jail directory grant cannot hide .iii and reserved directory identities throughout the run (read-only or writable)",
        )
    } else {
        io::Error::new(
            io::ErrorKind::Unsupported,
            crate::sealed::control::StartupFailure::ExactFilesNeedVm,
        )
    }
}
/// How a sealed jail starts `iii-jail __managed-v1`.
enum Managed {
    /// Through the signed door (a host that restricts user namespaces).
    Door(crate::sealed::door::DoorStart),
    /// The embedded launcher's sealed memfd, by descriptor.
    Image(BorrowedFd<'static>),
}

impl Managed {
    /// The launcher's mode of a sealed jail.
    const MODE: &str = "__managed-v1";

    fn command(&self, args: &[OsString]) -> Command {
        match self {
            Managed::Door(start) => start.command(Self::MODE, args),
            Managed::Image(image) => {
                let mut cmd = Command::new(format!("/proc/self/fd/{}", image.as_raw_fd()));
                cmd.arg(Self::MODE).args(args);
                cmd
            }
        }
    }

    /// The door's payload and signature descriptors, for `door_pre_exec`.
    fn keep(&self) -> Option<Vec<RawFd>> {
        match self {
            Managed::Door(start) => Some(start.keep()),
            Managed::Image(_) => None,
        }
    }
}

fn deadline(s: &UnixStream) -> io::Result<()> {
    s.set_read_timeout(Some(DEADLINE))?;
    s.set_write_timeout(Some(DEADLINE))
}
struct Running {
    child: Child,
    group: Group,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.group.kill();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn run(
    plan: BootPlan,
    mounts: ReceivedGrants,
    journal: Arc<SealJournal>,
    runtime: tokio::runtime::Handle,
    stop: Stop,
    ready: &mut Option<Ready>,
) -> io::Result<()> {
    if plan.selected != SealBoundary::Jail {
        return Err(unsupported("selected boundary is not jail"));
    }
    let id = plan.run.seal_id.as_str();
    journal.snapshot(&(&plan.run).try_into().map_err(io::Error::other)?, 0)?;
    let (specs, served) = jail_slots(&plan.folders, &plan.mediated_files, mounts)?;
    // The mediated lanes outlive the view: the drain ticket holds them until
    // its witness. The manager's owner reads any earlier close as a loss.
    let lanes = match served.as_ref().and_then(|s| s.files.as_ref()) {
        Some(view) => Some((view.channels.0.try_clone()?, view.channels.1.try_clone()?)),
        None => None,
    };
    let w = plan.workload;
    let Lower::Directory(lower) = w.lower else {
        return Err(unsupported(
            "jail needs a safely materialized private directory lower; cannot directly mount an EROFS file",
        ));
    };
    if !cfg!(all(
        target_pointer_width = "64",
        target_endian = "little",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )) || unsafe { libc::geteuid() } == 0
    {
        return Err(unsupported(
            "managed jail requires an unprivileged native Linux x86-64 or AArch64 service",
        ));
    }
    // A host that restricts user namespaces runs the launcher only through
    // the signed door; a refusal there is the root-step refusal (S300) with
    // the door's reason, the same as the VM's.
    let launch = match crate::sealed::door::start(iii_door::Role::Jail) {
        Ok(Some(start)) => Managed::Door(start),
        Ok(None) => Managed::Image(launcher::trusted()?),
        Err(why) => {
            crate::sealed::door::forget_readiness();
            return Err(crate::sealed::root_step::refused(why));
        }
    };
    // With extra groups: A asks for its gid map first (`groups::Plan`).
    let gidmap = groups::plan()?;
    let slash = File::open("/")?;
    let scratch = staged(
        &slash,
        w.scratch
            .strip_prefix("/")
            .map_err(|_| unsupported("jail scratch must be absolute"))?,
    )?;
    let m = scratch.metadata()?;
    if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err(unsupported("jail scratch is not private to the service"));
    }
    let pin = |path: &Path| {
        staged(
            &scratch,
            path.strip_prefix(&w.scratch).map_err(|_| {
                unsupported("jail lower and workspace must be private per-run materializations")
            })?,
        )
    };
    let lower = pin(&lower)?;
    let workspace = w.workspace.as_deref().map(pin).transpose()?;
    let workload = Work {
        cwd: w.workdir,
        argv: w.argv,
        env: w.env.into_iter().collect(),
    }
    .encode()?;
    let policy = SealPolicy::compile(
        &plan.network.into_iter().map(Into::into).collect::<Vec<_>>(),
        |name| {
            (name, 0)
                .to_socket_addrs()?
                .find(|a| a.is_ipv4())
                .map(|a| a.ip())
                .ok_or_else(|| unsupported("sealed destination has no supported IPv4 address"))
        },
    )?;
    let mut network = SmoltcpNetwork::new_sealed(
        Default::default(),
        0,
        Arc::new(SealedNetwork::new(policy, journal)),
    )?;
    let mac = network.guest_mac().map(|b| format!("{b:02x}")).join(":");
    let net = format!(
        "{},{},{mac},{}",
        network.guest_ipv4(),
        network.gateway_ipv4(),
        network.mtu()
    );
    let group = Group::create(w.memory_mib, w.vcpus, || {
        super::drain::LeafOwner::claim(&scratch, &plan.run, SealBoundary::Jail)
    })?;
    stop.arm_leaf(group.cancellation_endpoint()?)?;
    let enroll = group.enrollment()?;
    let (ctl, child_ctl) = jail_boot::seqpacket_pair().map_err(io::Error::other)?;
    let ctl = UnixStream::from(ctl);
    deadline(&ctl)?;
    if gidmap.is_some() {
        groups::Plan::listen(&ctl)?;
    }
    let (gate, child_gate) = UnixStream::pair()?;
    deadline(&gate)?;
    let (data, child_data) = UnixStream::pair()?;
    deadline(&data)?;
    let mut fds = vec![
        child_ctl.as_raw_fd(),
        child_gate.as_raw_fd(),
        child_data.as_raw_fd(),
        lower.as_raw_fd(),
        scratch.as_raw_fd(),
    ];
    let mut args: Vec<OsString> = vec![id.into(), net.into(), w.memory_mib.to_string().into()];
    args.extend(fds.iter().map(|fd| fd.to_string().into()));
    if let Some(f) = &workspace {
        args.push(f.as_raw_fd().to_string().into());
        fds.push(f.as_raw_fd());
    } else {
        args.push("-".into());
    }
    // R3: one folders stage, then one files stage, counts only. PID 1 takes
    // each entry's mode from the gate plan.
    if served.is_some() {
        args.extend(
            frame::view_args(plan.folders.len(), plan.mediated_files.len())
                .into_iter()
                .map(Into::into),
        );
    }
    // The workload's stdout and stderr: the launcher's fd 1, which PID 1 and
    // the workload inherit. Its bytes are never parsed (the trusted lines
    // stay on fd 2, the piped stderr below).
    let (output_read, output_write) = crate::sealed::output::pipe()?;
    let output = crate::sealed::output::Relay::start(output_read)?;
    let mut cmd = launch.command(&args);
    cmd.env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::from(output_write))
        .stderr(Stdio::piped());
    // The door's payload and signature, open in the child (none without it).
    let keep = launch.keep();
    let through_door = keep.is_some();
    let parent = std::process::id();
    let cgroup_fd = enroll.as_raw_fd();
    // Only async-signal-safe syscalls in the forked child. Enrollment is
    // BEFORE exec, and every granted fd remains CLOEXEC in the boot owner.
    unsafe {
        cmd.pre_exec(move || {
            match &keep {
                // drop_inherited, no_new_privs, PDEATHSIG, every fd >= 3
                // close-on-exec but the door's; the grants follow below.
                Some(keep) => crate::sealed::door::door_pre_exec(keep)?,
                None => {
                    crate::sealed::inherited::drop_inherited();
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0
                        || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0
                    {
                        return Err(io::Error::last_os_error());
                    }
                }
            }
            if libc::getppid() as u32 != parent {
                return Err(io::Error::from_raw_os_error(libc::EPIPE));
            }
            if libc::write(cgroup_fd, b"0".as_ptr().cast(), 1) != 1 {
                return Err(io::Error::last_os_error());
            }
            for fd in &fds {
                if libc::fcntl(*fd, libc::F_SETFD, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        })
    };
    let drain = served
        .as_ref()
        .map(|_| super::drain::Pending::take(&scratch, &plan.run).map(|d| d.hold(lanes)))
        .transpose()?;
    let child = match cmd.spawn() {
        Ok(child) => child,
        Err(_) => {
            if let Some(ticket) = drain {
                ticket.finish(Ok(()))?;
            }
            return Err(unsupported(
                "cannot enroll and execute matching jail launcher",
            ));
        }
    };
    let mut running = Running { child, group };
    // `cmd` holds our copy of the output's write end: only the jail keeps one.
    drop((
        cmd, child_gate, child_ctl, child_data, launch, enroll, lower, scratch, workspace,
    ));
    let mut helped = false;
    let killed = stop.clone();
    let handshake = (|| {
        stop.attach(&running.child)?;
        running.group.verify(running.child.id())?;
        if let Some(plan) = &gidmap {
            plan.serve(&ctl, running.child.id())?;
        }
        let tap = expect_tap(jail_boot::recv_ctl(ctl.as_raw_fd())?)?;
        let helpers = served
            .map(|served| Helpers::start(&ctl, served, &stop, &mut helped))
            .transpose()?;
        network.start(runtime);
        let relay = Relay::connect(tap, network.take_backend(), stop)?;
        let gate = frame::install_gate(gate, data, id, &specs, &workload)?;
        Ok::<_, io::Error>((gate, relay, helpers))
    })();
    let (gate, _relay, helpers) = match handshake {
        Ok(ok) => ok,
        Err(e) => {
            running.group.kill();
            let _ = running.child.kill();
            let reaped = running.child.wait().is_ok();
            // Only the trusted launcher owns this pipe. Never capture the workload's stderr.
            let mut detail = String::new();
            if let Some(pipe) = running.child.stderr.take() {
                let _ = pipe.take(2048).read_to_string(&mut detail);
            }
            let whole = super::drain::failed_install_whole(helped, reaped, || {
                running.group.retire().is_ok()
            });
            end_failed_install(drain, whole);
            // The door's own refusal at exec (the readiness check passed
            // before): the root-step refusal with its reason, as the VM's.
            if through_door && let Some(token) = crate::sandbox_daemon::jail::door_token(&detail) {
                crate::sealed::door::forget_readiness();
                return Err(crate::sealed::root_step::refused(
                    crate::sealed::door::DoorUnready::from_check_token(token),
                ));
            }
            let failed = format!("managed jail installation failed: {e}; {}", detail.trim());
            // A failed group drop keeps its type: the manager names the groups.
            if groups::is_failed(&e) {
                let _ = writeln!(io::stderr(), "iii jail: {failed}");
                return Err(groups::typed());
            }
            return Err(unsupported(failed));
        }
    };
    // Only trusted code writes this pipe: the launcher and PID 1. PID 1 is
    // not dumpable and gives the workload the output pipe, never this one
    // (managed/mod.rs).
    // No thread: keep the pipe open and copy what it holds after the reap.
    // Closed, a write gets EPIPE (SIGPIPE is ignored) and `eprintln!` panics.
    let said = running.child.stderr.take().map(|pipe| {
        let pipe = Arc::new(File::from(OwnedFd::from(pipe)));
        let (copied, said) = std::sync::mpsc::channel();
        let reader = pipe.clone();
        let copy = std::thread::Builder::new()
            .name("jail-stderr".into())
            .spawn(move || {
                let _ = copy_said(&*reader, &mut io::stderr(), SAID_LIMIT);
                let _ = copied.send(());
            });
        copy.map(|_| said).map_err(|_| pipe)
    });
    ready
        .take()
        .ok_or_else(|| io::Error::other("duplicate jail install"))?
        .send(Ok(gate))
        .map_err(|_| io::Error::other("jail owner cancelled"))?;
    let status = running.child.wait();
    match said {
        Some(Ok(copied)) => drop(copied.recv_timeout(SAID_WAIT)),
        Some(Err(kept)) => drop(copy_held(&kept, &mut io::stderr())),
        None => (),
    }
    // The launcher's PID namespace is gone: so is every writer of the output.
    output.finish(crate::sealed::output::DRAIN_WAIT);
    let cleanup = (|| {
        match (helpers, drain) {
            (Some(helpers), Some(drain)) => {
                // PID 1 can have been intentionally killed. Its exit code is not
                // an unmount receipt; only the reaped launcher's message is.
                let proof = status
                    .as_ref()
                    .map_err(|_| super::drain::Failure::LauncherWait)
                    .and_then(|_| helpers.finish(&ctl));
                // A failure returns here: `Group::drop` retires the leaf.
                drain.finish(proof)?;
            }
            (None, None) => (),
            _ => return Err(io::Error::other("incomplete filtered jail lifetime")),
        }
        running.group.retire()
    })();
    run_result(&status, cleanup, killed.killed())
}

/// [`run_end`] as the run's result. It keeps the launcher's exit code (the
/// workload's), so that the boot owner exits with it; none after a cleanup
/// failure (as the VM's), or after this owner `killed` the run (PID 1 then
/// gives 137).
fn run_result(
    status: &io::Result<std::process::ExitStatus>,
    cleanup: io::Result<()>,
    killed: bool,
) -> io::Result<()> {
    let clean = cleanup.is_ok();
    let Some(end) = run_end(status, cleanup) else {
        return Ok(());
    };
    Err(match status {
        Ok(status) if clean && !killed => runtime::exited(*status, end),
        _ => io::Error::other(end),
    })
}

/// The run's end after the release: the launcher's status (its workload's,
/// or 111 for a PID 1 failure), then the first cleanup failure. `None` for
/// an exit 0 with a clean cleanup.
fn run_end(
    status: &io::Result<std::process::ExitStatus>,
    cleanup: io::Result<()>,
) -> Option<String> {
    let launcher = match status {
        Ok(s) if s.success() && cleanup.is_ok() => return None,
        Ok(s) => format!("launcher {s}"),
        Err(e) => format!("launcher wait failed: {e}"),
    };
    Some(match cleanup {
        Ok(()) => launcher,
        Err(e) => format!("{launcher}; then: {e}"),
    })
}

/// What a kept pipe holds now, never waiting for a writer.
fn copy_held(pipe: &File, to: &mut impl Write) -> io::Result<()> {
    nix::fcntl::fcntl(pipe, nix::fcntl::FcntlArg::F_SETFL(OFlag::O_NONBLOCK))?;
    match copy_said(pipe, to, SAID_LIMIT) {
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(()),
        result => result,
    }
}

/// Copy at most `limit` bytes, then one truncation line; read on to EOF,
/// also after a failed write, so that no writer blocks on a full pipe.
fn copy_said(mut from: impl Read, to: &mut impl Write, limit: usize) -> io::Result<()> {
    let (mut buf, mut left, mut cut) = ([0u8; 8192], limit, false);
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let take = n.min(left);
        left -= take;
        if to.write_all(&buf[..take]).is_err() {
            (left, cut) = (0, true);
        }
        if take < n && !cut {
            cut = true;
            let _ = writeln!(
                to,
                "\niii jail: launcher stderr truncated after {limit} bytes"
            );
        }
    }
}

/// A whole failed install (`drain::failed_install_whole`) writes a positive
/// witness; otherwise it stays unconfirmed. The ticket ends its lanes after
/// the witness.
fn end_failed_install(drain: Option<super::drain::Pending>, whole: bool) {
    if whole && let Some(ticket) = drain {
        let _ = ticket.finish(Ok(()));
    }
}

/// The gate's slots and what serves them (F2, F3): one `folders` stage for
/// every folder and one `files` stage for every exact file, as on the VM.
/// Every slot is a private stage of the launcher; no host file or folder
/// descriptor reaches it.
fn jail_slots(
    folders: &[FolderSlot],
    mediated: &[ExactSlot],
    mounts: ReceivedGrants,
) -> io::Result<(Vec<MountSpec>, Option<Served>)> {
    match mounts {
        ReceivedGrants::Files(files) if folders.is_empty() && mediated.is_empty() => {
            match files.first() {
                Some(m) => Err(file_grant(m.slot().kind)),
                None => Ok((vec![], None)),
            }
        }
        // Each folder and each file in its own mode.
        ReceivedGrants::Mediated(grants) => {
            let planned = grants
                .planned(folders, mediated)
                .map_err(|_| unsupported("wrong authenticated jail view"))?;
            let served = Served {
                folders: planned.folders,
                files: planned.files,
            };
            Ok((planned.specs, Some(served)))
        }
        ReceivedGrants::Files(_) => Err(unsupported("missing authenticated jail view")),
    }
}

fn expect_tap(message: Option<(Vec<u8>, Option<OwnedFd>)>) -> io::Result<OwnedFd> {
    match message {
        Some((tag, Some(fd))) if tag == frame::TAP => Ok(fd),
        _ => Err(unsupported("missing managed TAP handoff")),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    /// A later adapter takes a retired leaf with the drain witness taken
    /// and not written as the run's end (`drain::ended_without_leaf`): the
    /// leaf must be retired only after every stage helper was killed and
    /// reaped. Keep this order in `run`: the leaf is claimed before the
    /// witness is taken; the helpers come after `running`, so they drop
    /// first (`Group::drop` retires the leaf); a failed install retires only
    /// before the first helper; the cleanup retires after `helpers.finish`.
    #[test]
    fn the_leaf_is_retired_only_after_the_stage_helpers() {
        let src = include_str!("linux.rs");
        let run = &src[src.find("\nfn run(").unwrap()..src.find("\nfn run_result(").unwrap()];
        let at = |step: &str| run.find(step).unwrap_or_else(|| panic!("{step}"));
        assert!(at("Group::create(") < at("drain::Pending::take("));
        let running = at("let mut running = Running { child, group };");
        assert!(running < at("Helpers::start("));
        assert!(running < at("let (gate, _relay, helpers) = match handshake"));
        assert_eq!(run.matches("Helpers::start(").count(), 1);
        assert_eq!(run.matches(".retire()").count(), 2);
        assert!(run.contains(
            "failed_install_whole(helped, reaped, || {\n                running.group.retire().is_ok()"
        ));
        assert!(
            at(".and_then(|_| helpers.finish(&ctl));")
                < at("        running.group.retire()\n    })();")
        );
        // `helped` is set before the first helper; a helper's drop kills
        // and waits for it.
        let filtered = include_str!("filtered.rs");
        let at = |step: &str| filtered.find(step).unwrap_or_else(|| panic!("{step}"));
        assert!(at("*helped = true;") < at("helpers.0.push(Helper::spawn("));
        let dropped = &filtered[at("impl Drop for Helper {")..];
        assert!(
            dropped.find("self.child.kill()").unwrap() < dropped.find("self.child.wait()").unwrap()
        );
    }
    #[test]
    fn ordinary_ready_and_missing_tap_cannot_install_a_backend() {
        for msg in [
            None,
            Some((b"ready".to_vec(), None)),
            Some((frame::TAP.to_vec(), None)),
        ] {
            assert!(expect_tap(msg).is_err());
        }
    }
    /// The run's end names the launcher's exit or signal first, then the
    /// first cleanup failure; only exit 0 with a clean cleanup is no end.
    #[test]
    fn the_run_end_names_the_launcher_status_then_the_cleanup() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::ExitStatus;
        let unmount = || Err(io::Error::other("sealed-stop/filtered-unmount"));
        let end = |raw, cleanup| run_end(&Ok(ExitStatus::from_raw(raw)), cleanup);
        assert_eq!(end(0, Ok(())), None);
        assert_eq!(end(111 << 8, Ok(())).unwrap(), "launcher exit status: 111");
        assert_eq!(end(9, Ok(())).unwrap(), "launcher signal: 9 (SIGKILL)");
        assert_eq!(
            end(0, unmount()).unwrap(),
            "launcher exit status: 0; then: sealed-stop/filtered-unmount"
        );
        let lost = run_end(&Err(io::Error::from_raw_os_error(libc::ECHILD)), unmount());
        assert!(lost.unwrap().starts_with("launcher wait failed: "));
        // The result keeps the launcher's exit code (the workload's) and the
        // text; a cleanup failure, a signal or a failed wait keeps none.
        let code = |raw, cleanup| {
            let end = run_result(&Ok(ExitStatus::from_raw(raw)), cleanup, false).unwrap_err();
            (runtime::exit_code(&end).map(|c| c.get()), end.to_string())
        };
        assert!(run_result(&Ok(ExitStatus::from_raw(0)), Ok(()), false).is_ok());
        assert_eq!(
            code(3 << 8, Ok(())),
            (Some(3), "launcher exit status: 3".into())
        );
        assert_eq!(code(3 << 8, unmount()).0, None);
        assert_eq!(code(9, Ok(())).0, None);
        assert_eq!(code(0, unmount()).0, None);
        let lost = run_result(
            &Err(io::Error::from_raw_os_error(libc::ECHILD)),
            Ok(()),
            false,
        );
        assert_eq!(runtime::exit_code(&lost.unwrap_err()), None);
        // After this owner's own kill, PID 1's 137 is not the workload's.
        let ours = run_result(&Ok(ExitStatus::from_raw(137 << 8)), Ok(()), true).unwrap_err();
        assert_eq!(runtime::exit_code(&ours), None);
        assert_eq!(ours.to_string(), "launcher exit status: 137");
    }
    /// At most the limit, one truncation line, and the rest read to EOF.
    #[test]
    fn the_launcher_stderr_copy_is_bounded() {
        let mut out = Vec::new();
        copy_said(&b"iii-jail: managed init: x\n"[..], &mut out, 64).unwrap();
        assert_eq!(out, b"iii-jail: managed init: x\n");
        let said = vec![b'a'; 20_000];
        let mut rest = &said[..];
        let mut out = Vec::new();
        copy_said(&mut rest, &mut out, 10_000).unwrap();
        assert!(rest.is_empty(), "read to EOF");
        let line = "\niii jail: launcher stderr truncated after 10000 bytes\n";
        assert_eq!(out.len(), 10_000 + line.len());
        assert!(out.ends_with(line.as_bytes()));
        let mut out = Vec::new();
        copy_said(&said[..10_000], &mut out, 10_000).unwrap();
        assert_eq!(out.len(), 10_000, "no line when nothing was cut");
        // A closed stderr: nothing more is written, the pipe is still read.
        let mut rest = &said[..];
        let mut closed = [0u8; 0];
        copy_said(&mut rest, &mut &mut closed[..], 10_000).unwrap();
        assert!(rest.is_empty(), "read to EOF after a failed write");
    }
    /// A kept pipe gives what it holds while its writer is still open.
    #[test]
    fn a_kept_launcher_stderr_is_copied_without_waiting() {
        let (read, mut write) = std::io::pipe().unwrap();
        write.write_all(b"iii-jail: managed init: x\n").unwrap();
        let mut out = Vec::new();
        copy_held(&File::from(OwnedFd::from(read)), &mut out).unwrap();
        assert_eq!(out, b"iii-jail: managed init: x\n");
        drop(write);
    }
    /// A failed install's witness is positive only for a whole drain.
    #[test]
    fn a_failed_install_drains_only_when_no_helper_ran() {
        use super::super::drain::{FilteredDrain, Pending};
        use std::os::unix::fs::PermissionsExt;
        for whole in [true, false] {
            let d = tempfile::Builder::new()
                .permissions(std::fs::Permissions::from_mode(0o700))
                .tempdir()
                .unwrap();
            let witness = FilteredDrain::arm(d.path(), &run()).unwrap();
            let ticket = Pending::take(&std::fs::File::open(d.path()).unwrap(), &run()).unwrap();
            end_failed_install(Some(ticket), whole);
            assert_eq!(witness.confirm().is_ok(), whole);
        }
    }
    fn slot(path: &str, read_only: bool) -> ExactSlot {
        ExactSlot {
            guest_path: path.into(),
            read_only,
        }
    }
    fn run() -> crate::wire::SealRun {
        serde_json::from_value(
            serde_json::json!({"vm_id":"local", "instance":1,"seal_id":"a".repeat(32)}),
        )
        .unwrap()
    }
    /// The grants as the boot child receives them: FRV3 with the proxy's
    /// stream for `folders`, then EFM1 with `files` (a view of those slots,
    /// unchecked here). Also returns the proxy's end.
    fn mediated(
        folders: Option<&[FolderSlot]>,
        files: Option<&[ExactSlot]>,
    ) -> (ReceivedGrants, Option<UnixStream>) {
        use crate::sealed::handoff::{self, MediatedGrants};
        let (tree, proxy) = match folders {
            Some(folders) => {
                let (proxy, stream) = UnixStream::pair().unwrap();
                let (tx, rx) = std::os::unix::net::UnixDatagram::pair().unwrap();
                handoff::filtered::send_tree(&tx, &run(), folders, &stream).unwrap();
                let tree = handoff::filtered::receive_tree(&rx, &run(), folders).unwrap();
                (Some(tree), Some(proxy))
            }
            None => (None, None),
        };
        let grants = ReceivedGrants::Mediated(MediatedGrants {
            folders: tree,
            files: files.map(|slots| handoff::exact::View {
                slots: slots.to_vec(),
                generation: [0; 32],
                channels: (UnixStream::pair().unwrap().0, UnixStream::pair().unwrap().0),
            }),
        });
        (grants, proxy)
    }
    fn files_only(files: Option<&[ExactSlot]>) -> ReceivedGrants {
        mediated(None, files).0
    }
    fn spec(tag: &str, path: &str, file: bool, read_only: bool, entry: u32) -> MountSpec {
        MountSpec {
            tag: tag.into(),
            guest_path: path.into(),
            file,
            read_only,
            entry: Some(entry),
        }
    }
    #[test]
    fn mediated_exact_files_are_jail_slots_in_their_own_mode() {
        let planned = [slot("/data/a", true), slot("/data/b", true)];
        let (specs, served) = jail_slots(&[], &planned, files_only(Some(&planned))).unwrap();
        let served = served.unwrap();
        assert!(served.folders.is_none());
        assert!(served.files.is_some_and(|v| v.slots == planned));
        assert_eq!(
            specs,
            [
                spec("files", "/data/a", true, true, 0),
                spec("files", "/data/b", true, true, 1)
            ]
        );
        // A writable file is a read-write slot of the same mediated view.
        let writable = [slot("/data/a", true), slot("/data/b", false)];
        let (specs, _) = jail_slots(&[], &writable, files_only(Some(&writable))).unwrap();
        assert_eq!(
            specs.iter().map(|s| s.read_only).collect::<Vec<_>>(),
            [true, false]
        );
        assert!(specs.iter().all(|s| s.file));
        // Only the planned modes: a view that changes one is not this plan.
        let flipped = [slot("/data/a", true), slot("/data/b", true)];
        assert!(jail_slots(&[], &writable, files_only(Some(&flipped))).is_err());
        // Only the planned slots, and never as raw files.
        let folder = [FolderSlot {
            guest_path: "/notas".into(),
            read_only: true,
        }];
        for (folders, plan, received) in [
            (&[][..], &planned[..1], files_only(Some(&planned))),
            (&[], &planned[..], files_only(Some(&planned[..1]))),
            (&[], &[][..], files_only(Some(&[]))),
            (&[], &[][..], files_only(None)),
            (&folder, &planned[..], files_only(Some(&planned))),
            (&[], &planned[..], ReceivedGrants::Files(vec![])),
        ] {
            assert!(jail_slots(folders, plan, received).is_err());
        }
        let (specs, served) = jail_slots(&[], &[], ReceivedGrants::Files(vec![])).unwrap();
        assert!(specs.is_empty() && served.is_none());
    }
    /// R3 on the jail: every folder entry of the one `folders` stage, each in
    /// its own mode, then every file entry of the one `files` stage.
    #[test]
    fn a_mixed_jail_run_serves_one_folders_and_one_files_stage() {
        let folders: Vec<_> = (0..3)
            .map(|j| FolderSlot {
                guest_path: format!("/notas/{j}"),
                read_only: j != 1,
            })
            .collect();
        let files = [slot("/data/a", true), slot("/data/b", false)];
        let (received, proxy) = mediated(Some(&folders), Some(&files));
        let (specs, served) = jail_slots(&folders, &files, received).unwrap();
        assert_eq!(
            specs,
            [
                spec("folders", "/notas/0", false, true, 0),
                spec("folders", "/notas/1", false, false, 1),
                spec("folders", "/notas/2", false, true, 2),
                spec("files", "/data/a", true, true, 0),
                spec("files", "/data/b", true, false, 1),
            ]
        );
        let served = served.unwrap();
        assert!(served.files.is_some_and(|v| v.slots == files));
        // The folders stage gets the proxy's stream.
        {
            use std::io::{Read, Write};
            (&proxy.unwrap()).write_all(b"tree").unwrap();
            let mut b = [0; 4];
            (&served.folders.unwrap()).read_exact(&mut b).unwrap();
            assert_eq!(&b, b"tree");
        }
        // Folders alone, and every mismatch, as on the VM.
        let (received, _proxy) = mediated(Some(&folders), None);
        let (specs, served) = jail_slots(&folders, &[], received).unwrap();
        assert_eq!(specs.len(), 3);
        assert!(served.is_some_and(|s| s.folders.is_some() && s.files.is_none()));
        let (both, _a) = mediated(Some(&folders), Some(&files));
        let (both2, _b) = mediated(Some(&folders), Some(&files));
        let (no_files, _c) = mediated(Some(&folders), None);
        for (plan_folders, plan_files, received) in [
            (&[][..], &files[..], both),
            (&folders[..], &files[..], files_only(Some(&files))),
            (&folders[..], &files[..], no_files),
            (&folders[..], &[][..], both2),
            (&folders[..], &files[..], ReceivedGrants::Files(vec![])),
        ] {
            assert!(jail_slots(plan_folders, plan_files, received).is_err());
        }
    }
    #[test]
    fn the_jail_takes_no_raw_directory_or_file_grant() {
        use crate::sealed::control::StartupFailure;
        let typed = |e: &io::Error| {
            e.get_ref()
                .and_then(|e| e.downcast_ref::<StartupFailure>())
                .copied()
        };
        let directory = file_grant(SealMountKind::Directory);
        assert_eq!(directory.kind(), io::ErrorKind::Unsupported);
        assert_eq!(typed(&directory), None);
        // A raw file, read-only or read-write: exact files come mediated.
        let file = file_grant(SealMountKind::File);
        assert_eq!(file.kind(), io::ErrorKind::Unsupported);
        assert_eq!(typed(&file), Some(StartupFailure::ExactFilesNeedVm));
        assert_eq!(
            file.to_string(),
            crate::sealed::control::EXACT_FILES_NEED_VM
        );
    }
}
