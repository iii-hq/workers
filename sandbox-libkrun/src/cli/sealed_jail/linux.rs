use super::{
    cgroup::Group,
    filtered::Helper,
    frame::{self, Work},
    launcher,
    owner::{Guard, Owner, Stop},
    tap::Relay,
    unsupported,
};
use crate::{
    cli::jail_boot,
    sealed::{
        boot_plan::{BootPlan, ExactSlot, FolderSlot, Lower},
        handoff::{MediatedGrants, ReceivedGrants},
        runtime::InstalledBackend,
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
    fs::File,
    io::{self, Read, Write},
    net::ToSocketAddrs,
    os::{
        fd::{AsRawFd, OwnedFd},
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
    let lanes = match &served {
        Some(Served::Files(view)) => {
            Some((view.channels.0.try_clone()?, view.channels.1.try_clone()?))
        }
        _ => None,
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
    let image = launcher::trusted()?;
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
    let mut cmd = Command::new(format!("/proc/self/fd/{}", image.as_raw_fd()));
    cmd.env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .arg("__managed-v1")
        .arg(id)
        .arg(net)
        .arg(w.memory_mib.to_string())
        .args(fds.iter().map(ToString::to_string));
    if let Some(f) = &workspace {
        cmd.arg(f.as_raw_fd().to_string());
        fds.push(f.as_raw_fd());
    } else {
        cmd.arg("-");
    }
    match &served {
        Some(Served::Folder(_)) => {
            cmd.arg(frame::FILTERED);
        }
        Some(Served::Files(view)) => {
            let modes: Vec<_> = view.slots.iter().map(|s| s.read_only).collect();
            cmd.arg(format!("{}:{}", frame::EXACT, frame::exact_modes(&modes)));
        }
        None => (),
    }
    let parent = std::process::id();
    let cgroup_fd = enroll.as_raw_fd();
    // Only async-signal-safe syscalls in the forked child. Enrollment is
    // BEFORE exec, and every granted fd remains CLOEXEC in the boot owner.
    unsafe {
        cmd.pre_exec(move || {
            crate::sealed::inherited::drop_inherited();
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0
                || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0
            {
                return Err(io::Error::last_os_error());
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
    drop((
        child_gate, child_ctl, child_data, image, enroll, lower, scratch, workspace,
    ));
    stop.attach(&running.child)?;
    let handshake = (|| {
        running.group.verify(running.child.id())?;
        let tap = expect_tap(jail_boot::recv_ctl(ctl.as_raw_fd())?)?;
        let helper = served
            .map(|served| match served {
                Served::Folder(endpoint) => Helper::start(&ctl, endpoint, &stop),
                Served::Files(view) => Helper::start_files(&ctl, view, &stop),
            })
            .transpose()?;
        network.start(runtime);
        let relay = Relay::connect(tap, network.take_backend(), stop)?;
        let gate = frame::install_gate(gate, data, id, &specs, &workload)?;
        Ok::<_, io::Error>((gate, relay, helper))
    })();
    let (gate, _relay, helper) = match handshake {
        Ok(ok) => ok,
        Err(e) => {
            running.group.kill();
            let _ = running.child.kill();
            let _ = running.child.wait();
            // Only the trusted launcher owns this pipe. Never capture the workload's stderr.
            let mut detail = String::new();
            if let Some(pipe) = running.child.stderr.take() {
                let _ = pipe.take(2048).read_to_string(&mut detail);
            }
            return Err(unsupported(format!(
                "managed jail installation failed: {e}; {}",
                detail.trim()
            )));
        }
    };
    ready
        .take()
        .ok_or_else(|| io::Error::other("duplicate jail install"))?
        .send(Ok(gate))
        .map_err(|_| io::Error::other("jail owner cancelled"))?;
    let status = running.child.wait();
    match (helper, drain) {
        (Some(helper), Some(drain)) => {
            // PID 1 can have been intentionally killed. Its exit code is not
            // an unmount receipt; only the reaped launcher's message is.
            let proof = status
                .as_ref()
                .map_err(|_| super::drain::Failure::LauncherWait)
                .and_then(|_| helper.finish(&ctl));
            drain.finish(proof)?;
        }
        (None, None) => (),
        _ => return Err(io::Error::other("incomplete filtered jail lifetime")),
    }
    running.group.retire()?;
    let status = status?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "managed jail workload exited: {status}"
        )))
    }
}

/// What the boot owner serves the launcher's private FUSE stages from.
enum Served {
    /// The live folder view's issuer endpoint.
    Folder(UnixStream),
    /// Exact files: the mediated lanes to the manager's owner.
    Files(crate::sealed::handoff::exact::View),
}

/// The gate's slots and what serves them. Every slot is a private stage of
/// the launcher; no host file or folder descriptor reaches it.
// TODO(B): any mix, with one `folders` and one `files` stage (F4/F5). Until
// then: one folder alone, or files alone.
fn jail_slots(
    folders: &[FolderSlot],
    mediated: &[ExactSlot],
    mounts: ReceivedGrants,
) -> io::Result<(Vec<MountSpec>, Option<Served>)> {
    let filtered = match folders {
        [] => None,
        [one] => Some(&one.guest_path),
        _ => return Err(unsupported("more than one jail folder")),
    };
    match mounts {
        ReceivedGrants::Files(files) if filtered.is_none() && mediated.is_empty() => {
            match files.first() {
                Some(m) => Err(file_grant(m.slot().kind)),
                None => Ok((vec![], None)),
            }
        }
        ReceivedGrants::Mediated(MediatedGrants {
            mut folders,
            files: None,
        }) if folders.len() == 1 => {
            let (path, endpoint) = folders.remove(0).into_parts();
            if filtered != Some(&path) || !mediated.is_empty() {
                return Err(unsupported("wrong filtered jail destination"));
            }
            let spec = MountSpec {
                tag: frame::FILTERED.into(),
                guest_path: path,
                file: false,
                read_only: true,
                entry: None,
            };
            Ok((vec![spec], Some(Served::Folder(endpoint))))
        }
        // Each slot in its own mode, read-only or read-write.
        ReceivedGrants::Mediated(MediatedGrants {
            folders,
            files: Some(view),
        }) if folders.is_empty()
            && filtered.is_none()
            && !view.slots.is_empty()
            && view.slots == mediated =>
        {
            let specs = view
                .slots
                .iter()
                .enumerate()
                .map(|(i, slot)| MountSpec {
                    tag: format!("grant{i}"),
                    guest_path: slot.guest_path.clone(),
                    file: true,
                    read_only: slot.read_only,
                    entry: None,
                })
                .collect();
            Ok((specs, Some(Served::Files(view))))
        }
        _ => Err(unsupported("missing authenticated jail view")),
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
    #[test]
    fn mediated_exact_files_are_jail_slots_in_their_own_mode() {
        let slot = |path: &str, read_only| ExactSlot {
            guest_path: path.into(),
            read_only,
        };
        let mediated = |slots: &[ExactSlot]| {
            let (control, data) = (UnixStream::pair().unwrap().0, UnixStream::pair().unwrap().0);
            ReceivedGrants::Mediated(MediatedGrants {
                folders: vec![],
                files: Some(crate::sealed::handoff::exact::View {
                    slots: slots.to_vec(),
                    generation: [0; 32],
                    channels: (control, data),
                }),
            })
        };
        let planned = [slot("/data/a", true), slot("/data/b", true)];
        let (specs, served) = jail_slots(&[], &planned, mediated(&planned)).unwrap();
        assert!(matches!(served, Some(Served::Files(v)) if v.slots == planned));
        assert_eq!(
            specs,
            [("grant0", "/data/a"), ("grant1", "/data/b")].map(|(tag, path)| MountSpec {
                tag: tag.into(),
                guest_path: path.into(),
                file: true,
                read_only: true,
                entry: None,
            })
        );
        // A writable file is a read-write slot of the same mediated view.
        let writable = [slot("/data/a", true), slot("/data/b", false)];
        let (specs, served) = jail_slots(&[], &writable, mediated(&writable)).unwrap();
        assert!(matches!(served, Some(Served::Files(v)) if v.slots == writable));
        assert_eq!(
            specs.iter().map(|s| s.read_only).collect::<Vec<_>>(),
            [true, false]
        );
        assert!(specs.iter().all(|s| s.file));
        // Only the planned modes: a view that changes one is not this plan.
        let flipped = [slot("/data/a", true), slot("/data/b", true)];
        assert!(jail_slots(&[], &writable, mediated(&flipped)).is_err());
        // Only the planned slots, and never with a folder or as raw files.
        let folder = [FolderSlot {
            guest_path: "/notas".into(),
            read_only: true,
        }];
        for (filtered, plan, received) in [
            (&[][..], &planned[..1], mediated(&planned)),
            (&[], &planned[..], mediated(&planned[..1])),
            (&[], &[][..], mediated(&[])),
            (&folder, &planned[..], mediated(&planned)),
            (&[], &planned[..], ReceivedGrants::Files(vec![])),
        ] {
            assert!(jail_slots(filtered, plan, received).is_err());
        }
        let (specs, served) = jail_slots(&[], &[], ReceivedGrants::Files(vec![])).unwrap();
        assert!(specs.is_empty() && served.is_none());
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
