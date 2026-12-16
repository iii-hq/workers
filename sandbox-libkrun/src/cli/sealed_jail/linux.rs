use super::{
    cgroup::Group,
    filtered::{Helpers, Served},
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
        handoff::ReceivedGrants,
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
    // F4: one folders stage, then one files stage.
    if let Some(served) = &served {
        let modes: Vec<_> = served
            .files
            .iter()
            .flat_map(|view| view.slots.iter().map(|s| s.read_only))
            .collect();
        cmd.args(frame::view_args(served.folders.len(), &modes));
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
        let helpers = served
            .map(|served| Helpers::start(&ctl, served, &stop))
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
    match (helpers, drain) {
        (Some(helpers), Some(drain)) => {
            // PID 1 can have been intentionally killed. Its exit code is not
            // an unmount receipt; only the reaped launcher's message is.
            let proof = status
                .as_ref()
                .map_err(|_| super::drain::Failure::LauncherWait)
                .and_then(|_| helpers.finish(&ctl));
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
        // Each folder read-only, each file in its own mode.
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
    /// The grants as the boot child receives them: FRV2 with `views`, then
    /// EFM1 with `files` (a view of those slots, unchecked here).
    fn mediated(views: &[(&str, &UnixStream)], files: Option<&[ExactSlot]>) -> ReceivedGrants {
        use crate::sealed::handoff::{self, MediatedGrants};
        let folders = if views.is_empty() {
            vec![]
        } else {
            let (tx, rx) = std::os::unix::net::UnixDatagram::pair().unwrap();
            handoff::filtered::send_endpoints(&tx, &run(), views).unwrap();
            let paths: Vec<String> = views.iter().map(|(p, _)| p.to_string()).collect();
            handoff::filtered::receive(&rx, &run(), &paths).unwrap()
        };
        ReceivedGrants::Mediated(MediatedGrants {
            folders,
            files: files.map(|slots| handoff::exact::View {
                slots: slots.to_vec(),
                generation: [0; 32],
                channels: (UnixStream::pair().unwrap().0, UnixStream::pair().unwrap().0),
            }),
        })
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
        let (specs, served) = jail_slots(&[], &planned, mediated(&[], Some(&planned))).unwrap();
        let served = served.unwrap();
        assert!(served.folders.is_empty());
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
        let (specs, _) = jail_slots(&[], &writable, mediated(&[], Some(&writable))).unwrap();
        assert_eq!(
            specs.iter().map(|s| s.read_only).collect::<Vec<_>>(),
            [true, false]
        );
        assert!(specs.iter().all(|s| s.file));
        // Only the planned modes: a view that changes one is not this plan.
        let flipped = [slot("/data/a", true), slot("/data/b", true)];
        assert!(jail_slots(&[], &writable, mediated(&[], Some(&flipped))).is_err());
        // Only the planned slots, and never as raw files.
        let folder = [FolderSlot {
            guest_path: "/notas".into(),
            read_only: true,
        }];
        for (folders, plan, received) in [
            (&[][..], &planned[..1], mediated(&[], Some(&planned))),
            (&[], &planned[..], mediated(&[], Some(&planned[..1]))),
            (&[], &[][..], mediated(&[], Some(&[]))),
            (&[], &[][..], mediated(&[], None)),
            (&folder, &planned[..], mediated(&[], Some(&planned))),
            (&[], &planned[..], ReceivedGrants::Files(vec![])),
        ] {
            assert!(jail_slots(folders, plan, received).is_err());
        }
        let (specs, served) = jail_slots(&[], &[], ReceivedGrants::Files(vec![])).unwrap();
        assert!(specs.is_empty() && served.is_none());
    }
    /// F2 on the jail: every folder entry of the one `folders` stage, then
    /// every file entry of the one `files` stage, the same as on the VM.
    #[test]
    fn a_mixed_jail_run_serves_one_folders_and_one_files_stage() {
        let folders: Vec<_> = (0..3)
            .map(|j| FolderSlot {
                guest_path: format!("/notas/{j}"),
                read_only: true,
            })
            .collect();
        let pairs: Vec<_> = (0..3).map(|_| UnixStream::pair().unwrap()).collect();
        let views: Vec<_> = folders
            .iter()
            .zip(&pairs)
            .map(|(f, (_, v))| (f.guest_path.as_str(), v))
            .collect();
        let files = [slot("/data/a", true), slot("/data/b", false)];
        let (specs, served) = jail_slots(&folders, &files, mediated(&views, Some(&files))).unwrap();
        assert_eq!(
            specs,
            [
                spec("folders", "/notas/0", false, true, 0),
                spec("folders", "/notas/1", false, true, 1),
                spec("folders", "/notas/2", false, true, 2),
                spec("files", "/data/a", true, true, 0),
                spec("files", "/data/b", true, false, 1),
            ]
        );
        let served = served.unwrap();
        assert!(served.files.is_some_and(|v| v.slots == files));
        // The folders stage gets each issuer endpoint, in folder order.
        for (j, (endpoint, (host, _))) in served.folders.iter().zip(&pairs).enumerate() {
            use std::io::{Read, Write};
            (&*host).write_all(&[j as u8]).unwrap();
            let mut b = [0];
            (&*endpoint).read_exact(&mut b).unwrap();
            assert_eq!(b[0], j as u8);
        }
        // The launcher's view words: one folders stage, then one files stage.
        assert_eq!(
            frame::view_args(folders.len(), &[true, false]),
            ["folders-v2:3", "exact-files-v3:ro,rw"]
        );
        // Folders alone, and every mismatch, as on the VM.
        let (specs, served) = jail_slots(&folders, &[], mediated(&views, None)).unwrap();
        assert_eq!(specs.len(), 3);
        assert!(served.is_some_and(|s| s.folders.len() == 3 && s.files.is_none()));
        let reversed: Vec<_> = folders.iter().rev().cloned().collect();
        for (plan_folders, plan_files, received) in [
            (&reversed[..], &files[..], mediated(&views, Some(&files))),
            (&folders[..2], &files[..], mediated(&views, Some(&files))),
            (
                &folders[..],
                &files[..],
                mediated(&views[..2], Some(&files)),
            ),
            (&folders[..], &files[..], mediated(&views, None)),
            (&folders[..], &[][..], mediated(&views, Some(&files))),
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
