//! Single-threaded fresh exec only. Bind the *open objects*, not the paths by
//! which they were admitted. Discard all source fds before the VMM exists:
//! in particular a directory fd across chroot would retain the old mount tree.
use super::{Config, LIBKRUNFW_BYTES, cmdline, filter, unsupported};
use iii_door::userns::{ScopedUserNsError, enter_user_ns_scoped_dumpable};
use iii_filesystem::{GrantMode, PassthroughFs};
use iii_supervisor::{env_channel, sealed_gate};
use std::{
    ffi::{CStr, CString},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    ptr,
};

fn check(rc: i32) -> io::Result<()> {
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn c(s: &str) -> io::Result<CString> {
    CString::new(s).map_err(io::Error::other)
}
fn mount(
    source: Option<&CStr>,
    target: &str,
    fs: Option<&CStr>,
    flags: libc::c_ulong,
    data: Option<&CStr>,
) -> io::Result<()> {
    // SAFETY: owned NUL-terminated strings live across the syscall.
    check(unsafe {
        libc::mount(
            source.map_or(ptr::null(), CStr::as_ptr),
            c(target)?.as_ptr(),
            fs.map_or(ptr::null(), CStr::as_ptr),
            flags,
            data.map_or(ptr::null(), |s| s.as_ptr().cast()),
        )
    })
}
fn attach(source: &str, dest: &str, directory: bool) -> io::Result<()> {
    if directory {
        fs::create_dir_all(dest)?;
    } else {
        File::create_new(dest)?;
    }
    mount(Some(&c(source)?), dest, None, libc::MS_BIND, None)
}
fn restrict(dest: &str, ro: bool, device: bool) -> io::Result<()> {
    let flags = libc::MS_BIND
        | libc::MS_REMOUNT
        | libc::MS_NOEXEC
        | libc::MS_NOSUID
        | if device { 0 } else { libc::MS_NODEV }
        | if ro { libc::MS_RDONLY } else { 0 };
    mount(None, dest, None, flags, None)
}
fn bind_data(source: &str, dest: &str, directory: bool, ro: bool) -> io::Result<()> {
    attach(source, dest, directory)?;
    restrict(dest, ro, false)
}

fn kvm_pin() -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open("/dev/kvm")?;
    let st = file.metadata()?;
    if st.mode() & libc::S_IFMT != libc::S_IFCHR || st.rdev() != libc::makedev(10, 232) {
        return Err(unsupported("unexpected KVM device identity"));
    }
    Ok(file)
}

fn require_same_object(a: &fs::Metadata, local: &File) -> io::Result<()> {
    let b = local.metadata()?;
    if (a.dev(), a.ino(), a.rdev(), a.mode() & libc::S_IFMT)
        != (b.dev(), b.ino(), b.rdev(), b.mode() & libc::S_IFMT)
    {
        return Err(unsupported("private mount source identity changed"));
    }
    Ok(())
}

/// The stage layout is owned by the adapter. No project path, raw grant label,
/// or path obtained by reading a descriptor link enters this lookup.
fn stage_inputs(
    root: &File,
    lower: RawFd,
    workspace: Option<RawFd>,
) -> io::Result<(File, Option<File>)> {
    let checked = |fd, name: &str, directory| {
        let local = super::pin(root, std::path::Path::new(name), directory, true)?;
        require_same_object(&fs::metadata(fdpath(fd))?, &local)?;
        Ok::<_, io::Error>(local)
    };
    Ok((
        checked(lower, "staged/lower.erofs", false)?,
        workspace
            .map(|fd| checked(fd, "staged/source", true))
            .transpose()?,
    ))
}

fn fdpath(fd: RawFd) -> String {
    format!("/proc/self/fd/{fd}")
}
fn status_zero(status: &str, key: &str) -> bool {
    status
        .lines()
        .find_map(|l| l.strip_prefix(key))
        .and_then(|s| u64::from_str_radix(s.trim(), 16).ok())
        == Some(0)
}

pub(super) fn unprivileged() -> io::Result<()> {
    unprivileged_from(&fs::read_to_string("/proc/self/status")?)
}

fn unprivileged_from(status: &str) -> io::Result<()> {
    if unsafe {
        libc::getuid() == 0
            || libc::getuid() != libc::geteuid()
            || libc::getgid() != libc::getegid()
    } {
        return Err(unsupported(
            "sealed VMM requires an unprivileged host identity",
        ));
    }
    no_capabilities(status)
}

const INHERITED: &str = "sealed VMM refuses inheritable or ambient capabilities";

/// Empty capability sets. Inheritable or ambient ones are named: `main`
/// clears both, so one left means that the clear was refused.
fn no_capabilities(status: &str) -> io::Result<()> {
    if !["CapEff:", "CapPrm:"]
        .iter()
        .all(|k| status_zero(status, k))
    {
        return Err(unsupported(
            "sealed VMM requires an unprivileged host identity",
        ));
    }
    if !["CapAmb:", "CapInh:"]
        .iter()
        .all(|k| status_zero(status, k))
    {
        return Err(unsupported(INHERITED));
    }
    Ok(())
}
/// The VMM's namespaces. With the signed door (a restricting host) its
/// AppArmor label lets this unprivileged exec create them; elsewhere the
/// kernel does.
const NAMESPACES: libc::c_int = libc::CLONE_NEWUSER
    | libc::CLONE_NEWNS
    | libc::CLONE_NEWNET
    | libc::CLONE_NEWIPC
    | libc::CLONE_NEWUTS
    | libc::CLONE_NEWCGROUP;

/// The host identity check, read once. Inheritable or ambient capabilities
/// write `c` in place of `V`: they have a stage of their own.
fn host_identity() -> io::Result<()> {
    let identity = unprivileged();
    let inherited = identity.as_ref().is_err_and(|e| e.to_string() == INHERITED);
    progress(if inherited { b'c' } else { b'V' })?;
    identity
}

fn drop_caps(mut status: File, last: u32) -> io::Result<()> {
    if last >= 64 {
        return Err(unsupported("unknown capability ABI"));
    }
    // SAFETY: scalar prctls and the two records specified by capability ABI v3.
    unsafe {
        check(libc::prctl(libc::PR_SET_SECUREBITS, 3, 0, 0, 0))?; // NOROOT + NOROOT_LOCKED
        check(libc::prctl(
            libc::PR_CAP_AMBIENT,
            libc::PR_CAP_AMBIENT_CLEAR_ALL,
            0,
            0,
            0,
        ))?;
        for i in 0..=last {
            check(libc::prctl(libc::PR_CAPBSET_DROP, i, 0, 0, 0))?;
        }
        let header = [0x2008_0522u32, 0];
        let data = [0u32; 6];
        check(libc::syscall(libc::SYS_capset, header.as_ptr(), data.as_ptr()) as i32)?;
        check(libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0))?;
        check(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0))?;
    }
    let mut state = String::new();
    status.read_to_string(&mut state)?;
    if !["CapEff:", "CapInh:", "CapPrm:", "CapBnd:", "CapAmb:"]
        .iter()
        .all(|k| status_zero(&state, k))
        || !state
            .lines()
            .any(|l| l.split_whitespace().eq(["NoNewPrivs:", "1"]))
    {
        return Err(unsupported("VMM capability drop failed verification"));
    }
    Ok(())
}
fn limit(resource: libc::__rlimit_resource_t, max: u64) -> io::Result<()> {
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    unsafe {
        check(libc::getrlimit(resource, &mut lim))?;
        lim.rlim_max = lim.rlim_max.min(max);
        lim.rlim_cur = lim.rlim_cur.min(lim.rlim_max);
        check(libc::setrlimit(resource, &lim))
    }
}
fn progress(stage: u8) -> io::Result<()> {
    let mut pipe = io::stdout().lock();
    pipe.write_all(&[stage])?;
    pipe.flush()
}
fn death(parent: i32) -> io::Result<()> {
    check(unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) })?;
    if unsafe { libc::getppid() } != parent {
        Err(io::Error::other("sealed boot owner disconnected"))
    } else {
        Ok(())
    }
}

// In the fresh single-threaded child, all slots have already passed F_GETFD.
pub(super) fn validate_ports(cfg: &Config) -> io::Result<()> {
    let mut ports = std::collections::HashSet::new();
    for fd in [cfg.net, cfg.env, cfg.gate]
        .into_iter()
        .chain(cfg.folders)
        .chain(cfg.exact.iter().flat_map(|e| e.channels))
    {
        // Duplicate with fcntl: even a bad input is rejected without taking ownership.
        let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
        check(copy)?;
        // SAFETY: fcntl returned a fresh descriptor.
        let file = unsafe { File::from_raw_fd(copy) };
        let st = file.metadata()?;
        if !ports.insert((st.dev(), st.ino())) {
            return Err(unsupported("aliased VMM ports"));
        }
        crate::folder_host::service::check_view_socket(&std::os::unix::net::UnixStream::from(
            OwnedFd::from(file),
        ))?;
    }
    if let Some(exact) = &cfg.exact {
        // The owner's hello is already queued on the control lane, and
        // Client::new checks it. Only the byte lane must be idle.
        iii_filesystem::require_idle(exact.channels[1])?;
    }
    output_pipe(cfg.output, &mut ports)
}

/// The workload output lane: the write end of a pipe, aliasing no port.
fn output_pipe(fd: RawFd, ports: &mut std::collections::HashSet<(u64, u64)>) -> io::Result<()> {
    let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    check(copy)?;
    // SAFETY: fcntl returned a fresh descriptor.
    let file = unsafe { File::from_raw_fd(copy) };
    let st = file.metadata()?;
    let mode = unsafe { libc::fcntl(copy, libc::F_GETFL) };
    check(mode)?;
    if st.mode() & libc::S_IFMT != libc::S_IFIFO
        || mode & libc::O_ACCMODE != libc::O_WRONLY
        || !ports.insert((st.dev(), st.ino()))
    {
        return Err(unsupported(
            "sealed output must be a private write-only pipe",
        ));
    }
    Ok(())
}

pub(super) fn enter(cfg: Config) -> io::Result<()> {
    host_identity()?;
    if !iii_filesystem::init::has_init() || LIBKRUNFW_BYTES.is_empty() {
        return Err(unsupported("missing sealed VM boot assets"));
    }
    if fs::read_dir("/proc/self/task")?.count() != 1 {
        return Err(unsupported(
            "confinement requires a fresh single-threaded exec",
        ));
    }
    death(cfg.parent)?;
    // Config and fds come only from the trusted fresh exec. Check existence
    // before opening anything, so no invalid slot can alias a later open.
    for fd in cfg.fds() {
        check(unsafe { libc::fcntl(fd, libc::F_GETFD) })?;
    }
    // Refuse even an incidental inherited directory or socket. The scan's
    // own temporary descriptor is closed before the F_GETFD checks.
    let open = fs::read_dir("/proc/self/fd")?
        .map(|e| {
            e?.file_name()
                .to_string_lossy()
                .parse::<RawFd>()
                .map_err(io::Error::other)
        })
        .collect::<io::Result<Vec<_>>>()?;
    let keep = cfg.fds();
    for fd in open {
        if fd >= 3 && !keep.contains(&fd) && unsafe { libc::fcntl(fd, libc::F_GETFD) } >= 0 {
            return Err(unsupported("unaccounted VMM descriptor"));
        }
    }
    for fd in [0, 1] {
        if fs::metadata(fdpath(fd))?.mode() & libc::S_IFMT != libc::S_IFIFO {
            return Err(unsupported("private setup pipe required"));
        }
    }
    let stderr = fs::metadata(fdpath(2))?;
    if stderr.mode() & libc::S_IFMT != libc::S_IFCHR || stderr.rdev() != libc::makedev(1, 3) {
        return Err(unsupported("private VMM stderr must be /dev/null"));
    }
    validate_ports(&cfg)?;
    if !fs::metadata(fdpath(cfg.lower))?.is_file()
        || cfg
            .workspace
            .map(|fd| fs::metadata(fdpath(fd)))
            .transpose()?
            .is_some_and(|st| !st.is_dir())
    {
        return Err(unsupported("invalid staged disk or snapshot descriptor"));
    }
    let original_kvm = kvm_pin()?;
    let last = fs::read_to_string("/proc/sys/kernel/cap_last_cap")?
        .trim()
        .parse()
        .map_err(io::Error::other)?;
    let status = File::open("/proc/self/status")?;
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    progress(b'N')?;
    // Not dumpable since `main`'s first statement, but for the namespace
    // step and its maps (the task's own /proc files need it).
    match enter_user_ns_scoped_dumpable(NAMESPACES, uid, gid) {
        Ok(()) => (),
        Err(ScopedUserNsError::Unshare(e) | ScopedUserNsError::Dumpable(e)) => return Err(e),
        Err(ScopedUserNsError::Maps(e)) => {
            progress(b'U')?;
            return Err(e);
        }
    }
    progress(b'U')?;
    progress(b'M')?;
    mount(None, "/", None, libc::MS_REC | libc::MS_PRIVATE, None)?;
    // Resolve only adapter-created inputs in the private cwd before covering
    // /tmp (which may contain the original scratch). Keep only matching pins.
    let (lower, workspace) = stage_inputs(&File::open(".")?, cfg.lower, cfg.workspace)?;
    progress(b'R')?;
    // This overmount exists only in the private tree, and disappears with the
    // helper. Never create a file or directory on the host's /tmp backing.
    mount(
        Some(c"tmpfs"),
        "/tmp",
        Some(c"tmpfs"),
        libc::MS_NODEV | libc::MS_NOSUID,
        Some(c"size=128m,nr_inodes=512,mode=0700"),
    )?;
    std::env::set_current_dir("/tmp")?;
    for dir in [
        "dev",
        "proc/self",
        "boot/dev",
        "boot/overlay-lower",
        "boot/overlay-upperfs",
        "boot/new-root",
        "exports",
    ] {
        fs::create_dir_all(dir)?;
    }
    progress(b'T')?;
    // An fd opened before CLONE_NEWNS still names a mount in the old tree. Only
    // this fixed bootstrap device has a name here: never re-resolve grant paths.
    let kvm = kvm_pin()?;
    require_same_object(&original_kvm.metadata()?, &kvm)?;
    drop(original_kvm);
    progress(b'P')?;
    attach(&fdpath(kvm.as_raw_fd()), "dev/kvm", false)?;
    progress(b'K')?;
    restrict("dev/kvm", false, true)?;
    drop(kvm);
    progress(b'A')?;
    // This mount contains just this process's fd magic links, not host procfs
    // or /proc/<other pid>. Only fds opened *inside* the confined mounts can
    // be directory fds when the VMM starts.
    bind_data("/proc/self/fd", "proc/self/fd", true, true)?;
    progress(b'Q')?;
    bind_data(&fdpath(lower.as_raw_fd()), "lower", false, true)?;
    drop(lower);
    progress(b'I')?;
    if let Some(dir) = workspace {
        bind_data(&fdpath(dir.as_raw_fd()), "exports/workspace", true, true)?;
    }
    progress(b'W')?;
    fs::write("firmware.so", LIBKRUNFW_BYTES)?;
    fs::write("boot/init.sealed.krun", iii_filesystem::init::INIT_BYTES)?;
    fs::set_permissions("boot/init.sealed.krun", fs::Permissions::from_mode(0o555))?;
    mount(
        None,
        ".",
        None,
        libc::MS_REMOUNT | libc::MS_RDONLY | libc::MS_NOSUID | libc::MS_NODEV,
        None,
    )?;
    // Drop every original host data descriptor; do not carry a handle into
    // the old mount tree, even for a read-only grant. stdin and stdout here
    // are anonymous private setup pipes, stderr is /dev/null.
    for fd in cfg.fds() {
        if ![cfg.net, cfg.env, cfg.gate, cfg.output].contains(&fd)
            && cfg.exact.as_ref().is_none_or(|e| !e.channels.contains(&fd))
            && cfg.folders != Some(fd)
        {
            check(unsafe { libc::close(fd) })?;
        }
    }
    check(unsafe { libc::chroot(c".".as_ptr()) })?;
    std::env::set_current_dir("/")?;
    progress(b'C')?;
    drop_caps(status, last)?;
    death(cfg.parent)?;
    limit(libc::RLIMIT_CORE, 0)?;
    limit(libc::RLIMIT_NOFILE, 2048)?;
    // No paths from the workload are consulted below. In particular even a
    // compromised backend reopening its own /proc/self/fd sees sealed mounts.
    progress(b'L')?;
    let root = PassthroughFs::from_directory(File::open("/boot")?, GrantMode::ReadOnly)?;
    let mut exports: Vec<super::grants::Export> = Vec::new();
    if cfg.workspace.is_some() {
        exports.push((
            "workspace".into(),
            crate::cli::vm_boot::sealed_snapshot(File::open("/exports/workspace")?, &cfg.hidden)?,
        ));
    }
    progress(b'S')?;
    filter::install()?;
    progress(b'F')?;
    if let Some(fd) = cfg.folders {
        // SAFETY: this exec owns the unique, checked, retained stream.
        let stream = unsafe { std::os::unix::net::UnixStream::from_raw_fd(fd) };
        exports.push(super::grants::folders_export(stream)?);
    }
    if let Some(e) = cfg.exact {
        // SAFETY: inventory and socket checks proved unique ownership before confinement.
        let [control, bytes] = e
            .channels
            .map(|fd| unsafe { std::os::unix::net::UnixStream::from_raw_fd(fd) });
        let modes = e
            .read_only
            .iter()
            .map(|&ro| {
                if ro {
                    GrantMode::ReadOnly
                } else {
                    GrantMode::ReadWrite
                }
            })
            .collect();
        let client = crate::sealed::exact_file::Client::new(e.generation, (control, bytes), modes)?;
        exports.push((sealed_gate::FILES_TAG.into(), client.export_set()?));
    }
    progress(b'H')?;
    // Keep SDK stdio on /dev/null. The bootstrap status pipe is consumed
    // before guest execution; it cannot confirm installation or release.
    let build_status = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    check(unsafe { libc::dup2(2, 0) })?;
    check(unsafe { libc::dup2(2, 1) })?;
    // SAFETY: this fresh exec exclusively owns the validated connected fd.
    let net = unsafe { OwnedFd::from_raw_fd(cfg.net) };
    let mut builder = msb_krun::VmBuilder::new()
        .machine(|m| {
            m.vcpus(cfg.cpus)
                .memory_mib(cfg.mib as usize)
                .msb_metrics(false)
                .split_irqchip(true)
                .nested_virt(false)
                .balloon(false)
                .enable_inet_hijack(false)
        })
        .kernel(|k| k.krunfw_path("/firmware.so").init_path("/init.sealed.krun"))
        .disk(|d| {
            d.path("/lower")
                .format(msb_krun::DiskImageFormat::Raw)
                .read_only(true)
        })
        .fs(|f| f.tag("/dev/root").custom(Box::new(root)))
        .net(|n| n.mac(cfg.mac).unixstream(net))
        .console(|c| {
            c.disable_implicit()
                .port(sealed_gate::PORT_NAME, cfg.gate, cfg.gate)
                .port(env_channel::ENV_PORT_NAME, cfg.env, -1)
                // Output only: the guest never reads a byte from the host here.
                .port(sealed_gate::OUTPUT_PORT_NAME, -1, cfg.output)
        })
        // The same pairs that the boot owner's command line check counted.
        .exec(|e| {
            e.path("/init.sealed.krun")
                .workdir("/")
                .envs(cmdline::guest_env(
                    &cfg.id, &cfg.cwd, cfg.mib, cfg.ip, cfg.gw,
                ))
        });
    for (tag, fs) in exports {
        builder = builder.fs(|f| f.tag(&tag).custom(fs));
    }
    super::entry::run(builder, build_status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherited_capabilities_are_named_at_the_host_identity_check() {
        let clean = "CapInh:\t0000000000000000\nCapPrm:\t0000000000000000\n\
                     CapEff:\t0000000000000000\nCapAmb:\t0000000000000000\n";
        no_capabilities(clean).unwrap();
        let message = |s: &str| no_capabilities(s).unwrap_err().to_string();
        let inherited = clean.replace("CapInh:\t0000000000000000", "CapInh:\t0000000000200100");
        assert!(message(&inherited).contains("inheritable or ambient"));
        let ambient = clean.replace("CapAmb:\t0000000000000000", "CapAmb:\t0000000000000001");
        assert!(message(&ambient).contains("inheritable or ambient"));
        let privileged =
            inherited.replace("CapPrm:\t0000000000000000", "CapPrm:\t0000000000200000");
        assert!(message(&privileged).contains("unprivileged host identity"));
    }

    /// In a forked child (one thread, raw syscalls only): `step`, then its
    /// result and whether the child is dumpable, as one exit code.
    fn in_child(step: impl FnOnce() -> u8) -> (u8, bool) {
        // SAFETY: the child runs only `step` (raw syscalls, no allocation)
        // and `_exit`.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0, "fork");
        if pid == 0 {
            let code = step();
            let dumpable = unsafe { libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) } != 0;
            unsafe { libc::_exit(i32::from(code) | if dumpable { 0x80 } else { 0 }) };
        }
        let mut status = 0;
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        assert!(libc::WIFEXITED(status), "child status {status:#x}");
        let code = libc::WEXITSTATUS(status) as u8;
        (code & 0x7f, code & 0x80 != 0)
    }

    const OK: u8 = 0;
    const UNSHARE: u8 = 1;
    const MAPS_EPERM: u8 = 2;
    const MAPS_EACCES: u8 = 3;
    const MAPS_OTHER: u8 = 4;
    const DUMPABLE: u8 = 5;

    fn code(result: Result<(), ScopedUserNsError>) -> u8 {
        match result {
            Ok(()) => OK,
            Err(ScopedUserNsError::Unshare(_)) => UNSHARE,
            Err(ScopedUserNsError::Maps(e)) => match e.raw_os_error() {
                Some(libc::EPERM) => MAPS_EPERM,
                Some(libc::EACCES) => MAPS_EACCES,
                _ => MAPS_OTHER,
            },
            Err(ScopedUserNsError::Dumpable(_)) => DUMPABLE,
        }
    }

    /// The VMM is not dumpable from `main` on, and stays not dumpable after
    /// its namespace step (all of its namespaces), whatever the kernel allows.
    /// The step gets past the dumpable check: where the kernel refuses, it is
    /// the namespace (EPERM from `unshare`) or, on a host that restricts user
    /// namespaces and without the door's label, the map write (EPERM: no
    /// capability in the namespace), never EACCES (the /proc file of a task
    /// that is not dumpable, so no window). The CI door lane proves the maps
    /// under the label.
    #[test]
    fn the_namespace_step_leaves_the_task_undumpable() {
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let (result, dumpable) = in_child(|| {
            unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) };
            code(enter_user_ns_scoped_dumpable(NAMESPACES, uid, gid))
        });
        assert!(!dumpable, "dumpable after the namespace step");
        assert!(
            [OK, UNSHARE, MAPS_EPERM].contains(&result),
            "namespace step result {result}"
        );
    }

    #[test]
    fn namespace_local_source_must_match_the_still_open_pin() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("object");
        let original = File::create_new(&path).unwrap();
        require_same_object(&original.metadata().unwrap(), &File::open(&path).unwrap()).unwrap();
        fs::rename(&path, dir.path().join("old")).unwrap();
        let replacement = File::create_new(path).unwrap();
        assert!(require_same_object(&original.metadata().unwrap(), &replacement).is_err());
    }

    #[test]
    fn staged_inputs_are_relative_to_the_held_root_and_require_the_original_objects() {
        let dir = tempfile::tempdir().unwrap();
        let scratch = dir.path().join("scratch");
        let stage = scratch.join("staged");
        fs::create_dir_all(stage.join("source")).unwrap();
        let lower = File::create_new(stage.join("lower.erofs")).unwrap();
        let workspace = File::open(stage.join("source")).unwrap();
        let root = File::open(&scratch).unwrap();
        fs::rename(&scratch, dir.path().join("moved")).unwrap();
        let select = |ws| stage_inputs(&root, lower.as_raw_fd(), ws);
        let (disk, ws) = select(Some(workspace.as_raw_fd())).unwrap();
        require_same_object(&lower.metadata().unwrap(), &disk).unwrap();
        require_same_object(&workspace.metadata().unwrap(), &ws.unwrap()).unwrap();
        let stage = dir.path().join("moved/staged");
        fs::rename(stage.join("source"), stage.join("previous")).unwrap();
        fs::create_dir(stage.join("source")).unwrap();
        assert!(select(Some(workspace.as_raw_fd())).is_err());
        assert!(select(None).unwrap().1.is_none());
        fs::rename(stage.join("lower.erofs"), stage.join("previous.erofs")).unwrap();
        std::os::unix::fs::symlink("previous.erofs", stage.join("lower.erofs")).unwrap();
        assert!(select(None).is_err());
        fs::remove_file(stage.join("lower.erofs")).unwrap();
        File::create_new(stage.join("lower.erofs")).unwrap();
        assert!(select(None).is_err());
    }
}
