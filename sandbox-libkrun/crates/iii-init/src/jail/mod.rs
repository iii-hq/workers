//! `iii-jail`: the jail boundary of sandbox-libkrun. Where a VM boots
//! iii-init, a jail runs the same shell dispatcher as PID 1 of new Linux
//! namespaces on the host's kernel, with no capabilities.
//!
//! ```text
//! __jail-boot ── exec ─> iii-jail run (A): unshare, one mapped id, TAP eth0
//!                         │  ctl socket: "tap" + fd, then "ready"
//!                         └─ fork ─> B, PID 1: new session, overlay root,
//!                                    pivot_root, drop capabilities, syscall
//!                                    filter, shell dispatcher on the shell
//!                                    socket, reap children
//! ```
//!
//! The jail has its own user, mount, network, PID, IPC and UTS namespaces.
//! One id is mapped: the host user is uid 0 inside, a label only. There is no
//! cgroup limit (`memory_mb` caps only the tmpfs mounts). PID 1 leads a new
//! session without a controlling tty and opens no tty as one; each TTY
//! session gets its own pty. The syscall filter refuses only terminal input
//! injection and console control ([`tty_filter`]); under the signed door it
//! also refuses new namespaces ([`run_filters`]).
//!
//! On a host that restricts user namespaces the adapter runs every mode
//! through the signed door (`iii-door v1 jail …`), which execs this launcher
//! under the AppArmor label `iii-door`. Every mode starts non-dumpable, and
//! opens a dumpable window only for its own id maps
//! (`iii_door::userns`).

pub mod build;
mod managed;
pub mod net;
pub mod root;
pub mod sys;
mod tty_filter;

use std::os::fd::{FromRawFd, RawFd};
use std::path::{Path, PathBuf};

use net::NetConfig;
use sys::{Fail, Res, check, cloexec, send_fd, send_msg, wait_for};

/// What `iii-jail run` takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunArgs {
    /// SEQPACKET socket to `__jail-boot`: the TAP fd, then `ready`.
    pub ctl_fd: RawFd,
    /// Stream socket the shell dispatcher serves, as a VM's `iii.exec` port.
    pub shell_fd: RawFd,
    /// The image: the overlay's read-only lower.
    pub rootfs: PathBuf,
    /// The sandbox's folder for the upper, work and root folders.
    pub state: PathBuf,
    /// The guest side of the host's stack; `None`: no network.
    pub net: Option<NetConfig>,
    /// The size of each tmpfs, in MiB.
    pub tmpfs_mb: u32,
}

impl RunArgs {
    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut out = RunArgs {
            ctl_fd: -1,
            shell_fd: -1,
            rootfs: PathBuf::new(),
            state: PathBuf::new(),
            net: None,
            tmpfs_mb: 512,
        };
        let mut it = args.iter();
        while let Some(flag) = it.next() {
            let value = it.next().ok_or_else(|| format!("{flag} needs a value"))?;
            let number = |v: &str| v.parse().map_err(|_| format!("{flag} {v:?}: not a number"));
            match flag.as_str() {
                "--ctl-fd" => out.ctl_fd = number(value)?,
                "--shell-fd" => out.shell_fd = number(value)?,
                "--rootfs" => out.rootfs = PathBuf::from(value),
                "--state" => out.state = PathBuf::from(value),
                "--net" => out.net = Some(NetConfig::parse(value)?),
                "--tmpfs-mb" => {
                    out.tmpfs_mb = value
                        .parse()
                        .map_err(|_| format!("{flag} {value:?}: not a number"))?
                }
                other => return Err(format!("unknown flag {other}")),
            }
        }
        if out.ctl_fd < 0 || out.shell_fd < 0 {
            return Err("--ctl-fd and --shell-fd are required".into());
        }
        if !out.rootfs.is_absolute() || !out.state.is_absolute() {
            return Err("--rootfs and --state must be absolute paths".into());
        }
        Ok(out)
    }
}

const USAGE: &str = "usage: iii-jail run --ctl-fd N --shell-fd N --rootfs DIR --state DIR \
                     [--net IP,GW,MAC,MTU] [--tmpfs-mb N]\n       \
                     iii-jail build --ctl-fd N --rootfs DIR --state DIR --exec PATH \
                     [--arg A]... [--bind-ro|--bind-rw HOST:GUEST]... [--workdir DIR] \
                     [--net IP,GW,MAC,MTU] [--tmpfs-mb N]\n       \
                     iii-jail probe --dir DIR";

/// What `iii-jail install` and `uninstall` say since v2: the one root step
/// is the signed door's.
pub const NO_INSTALL: &str = "iii-jail has no install step since v2: \
                              run sudo <adapter folder>/iii-door install";

/// The `iii-jail` command; `args` as from `std::env::args`.
pub fn main(args: Vec<String>) -> i32 {
    // First: no same-uid process attaches to this one or reads its memory
    // (`PR_SET_DUMPABLE 0`; forks keep it). The id maps open their own
    // short window (`enter_namespaces`).
    if !non_dumpable() {
        eprintln!("iii-jail: prctl(PR_SET_DUMPABLE, 0) failed");
        return 111;
    }
    let rest = args.get(2..).unwrap_or_default();
    let mode = args.get(1).map(String::as_str);
    match mode {
        Some("__managed-v1") => match managed::launch(rest) {
            Ok(code) => code,
            Err(e) => {
                eprintln!("iii-jail: managed launcher: {e}");
                111
            }
        },
        Some("run") => match RunArgs::parse(rest) {
            Ok(run_args) => run(&run_args),
            Err(e) => usage_error(&e),
        },
        Some("build") => match build::BuildArgs::parse(rest) {
            Ok(build_args) => build::run(&build_args),
            Err(e) => usage_error(&e),
        },
        Some("probe") => match rest {
            [flag, dir] if flag == "--dir" => probe(Path::new(dir)),
            _ => usage_error("probe takes --dir DIR"),
        },
        Some("install" | "uninstall") => {
            eprintln!("iii-jail: {NO_INSTALL}");
            1
        }
        Some("--version") => {
            println!("iii-jail {}", env!("CARGO_PKG_VERSION"));
            0
        }
        _ => usage_error("no command"),
    }
}

fn usage_error(msg: &str) -> i32 {
    eprintln!("iii-jail: {msg}\n{USAGE}");
    2
}

/// `PR_SET_DUMPABLE 0`, confirmed by `PR_GET_DUMPABLE`.
fn non_dumpable() -> bool {
    // SAFETY: plain prctl calls.
    unsafe {
        libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) == 0
            && libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) == 0
    }
}

fn die(fail: Fail) -> ! {
    eprintln!("iii-jail: {fail}");
    std::process::exit(111)
}

fn set_pdeathsig() {
    // SAFETY: plain prctl.
    unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) };
}

/// New user, mount, network, PID, IPC and UTS namespaces, with the host
/// user as uid 0 (and its group as gid 0) inside, and nothing else mapped.
/// A non-dumpable task cannot write its own id maps: the shared helper makes
/// it dumpable around the unshare and the three writes only, and
/// non-dumpable again on every path.
fn enter_namespaces() -> Res<()> {
    use iii_door::userns::{ScopedUserNsError, enter_user_ns_scoped_dumpable};
    // SAFETY: no failure mode.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let flags = libc::CLONE_NEWUSER
        | libc::CLONE_NEWNS
        | libc::CLONE_NEWNET
        | libc::CLONE_NEWPID
        | libc::CLONE_NEWIPC
        | libc::CLONE_NEWUTS;
    enter_user_ns_scoped_dumpable(flags, uid, gid).map_err(|e| match e {
        ScopedUserNsError::Unshare(e) => sys::fail("unshare(user, mount, net, pid, ipc, uts)", e),
        ScopedUserNsError::Maps(e) => sys::fail("write the id maps", e),
        ScopedUserNsError::Dumpable(e) => sys::fail("prctl(PR_SET_DUMPABLE, 1)", e),
    })
}

/// Whether this process runs under the signed door: its AppArmor label is
/// `iii-door`, or the host restricts unprivileged user namespaces (there
/// only a profile, such as the door's, gives the jail one). Kernel state,
/// never argv or env. `read` reads a file. The first label file that reads
/// names the label; when none does, an enabled AppArmor counts as the door.
/// Any doubt keeps the filter on.
fn under_door(read: impl Fn(&str) -> std::io::Result<String>) -> bool {
    let setting = |file: &str| read(file).ok().map(|v| v.trim().to_string());
    let apparmor = setting(iii_door::paths::APPARMOR_ENABLED).as_deref() == Some("Y");
    if apparmor && setting(iii_door::paths::RESTRICT_USERNS).as_deref() == Some("1") {
        return true;
    }
    for file in iii_door::paths::LABEL_FILES {
        if let Ok(text) = read(file) {
            return label_name(&text) == iii_door::paths::PROFILE_NAME;
        }
    }
    apparmor
}

/// The profile name of a label: `iii-door (unconfined)` is `iii-door`.
fn label_name(text: &str) -> &str {
    let text = text.trim_end_matches(['\n', '\0']);
    text.split_once(" (").map_or(text, |(name, _)| name)
}

/// PID 1's syscall filters, before the dispatcher's thread: every command
/// inherits them. Under the door, the namespace deny-list of `build` mode
/// as a second filter: the label lets the jail create user namespaces, and
/// no command may (another ABI, such as `int 0x80`, is killed).
fn run_filters(under_door: bool) -> std::io::Result<()> {
    tty_filter::install()?;
    if under_door {
        build::deny::install_namespaces()?;
    }
    Ok(())
}

/// Process A. It never returns.
fn run(args: &RunArgs) -> i32 {
    set_pdeathsig();
    let under_door = under_door(|file| std::fs::read_to_string(file));
    let keep = [0, 1, 2, args.ctl_fd, args.shell_fd];
    if let Err(e) = sys::close_other_fds(&keep)
        .and_then(|()| cloexec(args.ctl_fd))
        .and_then(|()| cloexec(args.shell_fd))
    {
        die(e)
    }
    if let Err(e) = enter_namespaces() {
        die(e)
    }
    if let Some(net) = &args.net {
        let tap = net::open_tap().unwrap_or_else(|e| die(e));
        use std::os::fd::AsRawFd;
        if let Err(e) = send_fd(args.ctl_fd, b"tap", tap.as_raw_fd()) {
            die(sys::fail("send the TAP to the host", e))
        }
        drop(tap);
        if let Err(e) = net::configure(net) {
            die(e)
        }
    }
    // SAFETY: single-threaded here.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        die(sys::fail("fork (PID 1)", std::io::Error::last_os_error()))
    }
    if pid == 0 {
        init(args, under_door);
    }
    // Only PID 1 holds the sockets: the host sees them close when it ends.
    // SAFETY: closing fds this process owns.
    unsafe {
        libc::close(args.shell_fd);
        libc::close(args.ctl_fd);
    }
    wait_for(pid)
}

/// Process B: PID 1 of the jail. It never returns.
fn init(args: &RunArgs, under_door: bool) -> ! {
    set_pdeathsig();
    // A new session: the adapter's terminal is no controlling tty here, and
    // no command joins the adapter's session. Every exec mode makes its own
    // (a process group, or a session on the jail's own pty).
    // SAFETY: plain syscall; B is not a group leader.
    if let Err(e) = check(unsafe { libc::setsid() }, "setsid") {
        die(e)
    }
    let name = "jail";
    // SAFETY: valid buffer.
    if let Err(e) = check(
        unsafe { libc::sethostname(name.as_ptr().cast(), name.len()) },
        "sethostname",
    ) {
        die(e)
    }
    // The VM's init runs with the kernel's 022.
    // SAFETY: no failure mode.
    unsafe { libc::umask(0o022) };
    if let Err(e) = root::build(&args.rootfs, &args.state, args.tmpfs_mb)
        .and_then(|()| root::name_files(args.net.as_ref().map(|n| n.gateway)))
    {
        die(e)
    }
    raise_nofile();
    if let Err(e) = drop_capabilities() {
        die(e)
    }
    // Commands run as the same uid: without this they could open PID 1's
    // descriptors (its socket to the host) through /proc/1/fd.
    // SAFETY: plain prctl.
    if let Err(e) = check(
        unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0) },
        "prctl(PR_SET_DUMPABLE)",
    ) {
        die(e)
    }
    // After `no_new_privs`, before the dispatcher's thread: every command
    // inherits them.
    if let Err(e) = run_filters(under_door) {
        die(sys::fail("install the jail's syscall filter", e))
    }
    // After the filter, so the holder has it too; before any thread.
    if let Err(e) = fork_holder() {
        die(e)
    }
    let _ = send_msg(args.ctl_fd, b"ready");
    // SAFETY: closing an fd this process owns.
    unsafe { libc::close(args.ctl_fd) };

    // SAFETY: the shell fd is owned by this process from here on.
    let shell = unsafe { std::fs::File::from_raw_fd(args.shell_fd) };
    std::thread::Builder::new()
        .name("iii-jail-shell".into())
        .spawn(move || {
            if let Err(e) = crate::shell_dispatcher::run_on(shell) {
                eprintln!("iii-jail: shell dispatcher: {e}");
            }
            // The host closed the channel: the sandbox is over.
            // SAFETY: ends the process; PID 1's exit ends the jail.
            unsafe { libc::_exit(0) }
        })
        .unwrap_or_else(|e| die(sys::fail("spawn the dispatcher", e)));
    reap()
}

/// A child that never exits, so the reap loop always has one to wait for
/// (the VM's has the `sleep infinity` worker). It closes every descriptor,
/// and it inherits the caller's capability drop, `no_new_privs`, dumpable
/// flag and filter.
fn fork_holder() -> Res<libc::pid_t> {
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: valid out pointer.
    check(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) },
        "getrlimit(RLIMIT_NOFILE)",
    )?;
    // The soft limit is at most `fs.nr_open`, 1 << 20 unless the host
    // raised it; the cap keeps the loop below short when the limit reads as
    // RLIM_INFINITY.
    let below = lim.rlim_cur.min(1 << 20) as libc::c_int;
    // SAFETY: the child makes raw syscalls only.
    let pid = check(unsafe { libc::fork() }, "fork (the holder)")?;
    if pid == 0 {
        // SAFETY: closes fds only; then waits for a signal.
        unsafe {
            if libc::syscall(libc::SYS_close_range, 0u32, u32::MAX, 0u32) != 0 {
                // Before Linux 5.9. No fd is above the soft limit: it was
                // only raised.
                for fd in 0..below {
                    libc::close(fd);
                }
            }
            loop {
                libc::pause();
            }
        }
    }
    Ok(pid)
}

/// PID 1's loop, as iii-init's: hand each exit to its exec session.
fn reap() -> ! {
    use nix::sys::wait::WaitStatus;
    loop {
        match crate::child_exits::wait_any() {
            Ok(WaitStatus::Exited(pid, code)) => {
                crate::child_exits::dispatch_exit(pid.as_raw(), code);
            }
            Ok(WaitStatus::Signaled(pid, sig, _)) => {
                crate::child_exits::dispatch_exit(pid.as_raw(), 128 + sig as i32);
            }
            Ok(_) | Err(nix::Error::EINTR) => {}
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
}

/// The soft `RLIMIT_NOFILE` up to 65536, as iii-init raises it, within the
/// hard limit the host gave (only the host's root can raise that).
fn raise_nofile() {
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: valid out pointer.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } == 0 {
        lim.rlim_cur = lim.rlim_cur.max(65_536).min(lim.rlim_max);
        // SAFETY: valid pointer.
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lim) };
    }
}

const SECBIT_NOROOT: libc::c_ulong = 1 << 0;
const SECBIT_NOROOT_LOCKED: libc::c_ulong = 1 << 1;
const LINUX_CAPABILITY_VERSION_3: u32 = 0x2008_0522;

#[repr(C)]
struct CapHeader {
    version: u32,
    pid: libc::c_int,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct CapData {
    effective: u32,
    permitted: u32,
    inheritable: u32,
}

/// No capability for PID 1 and all it starts, and no way to get one back:
/// uid 0 inside gains none at execve, and setuid files are inert.
fn drop_capabilities() -> Res<()> {
    // SAFETY: plain prctl calls.
    unsafe {
        check(
            libc::prctl(
                libc::PR_SET_SECUREBITS,
                SECBIT_NOROOT | SECBIT_NOROOT_LOCKED,
                0,
                0,
                0,
            ),
            "prctl(PR_SET_SECUREBITS)",
        )?;
        for cap in 0..64 {
            libc::prctl(libc::PR_CAPBSET_DROP, cap, 0, 0, 0);
        }
        libc::prctl(
            libc::PR_CAP_AMBIENT,
            libc::PR_CAP_AMBIENT_CLEAR_ALL,
            0,
            0,
            0,
        );
    }
    let header = CapHeader {
        version: LINUX_CAPABILITY_VERSION_3,
        pid: 0,
    };
    let data = [CapData::default(); 2];
    // SAFETY: header and two data entries, as version 3 wants.
    let ret = unsafe { libc::syscall(libc::SYS_capset, &header, data.as_ptr()) };
    check(ret as libc::c_int, "capset (drop all)")?;
    // SAFETY: plain prctl.
    check(
        unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) },
        "prctl(PR_SET_NO_NEW_PRIVS)",
    )?;
    Ok(())
}

/// Whether a jail works here: the namespaces, the id maps, a TAP, an overlay
/// with `userxattr` in `dir`, and a `/proc` of a new PID namespace. Exit 0
/// when all work; else the failed step is on stderr. `dir` must not exist:
/// the probe makes it and removes only what it made.
fn probe(dir: &Path) -> i32 {
    match std::fs::create_dir(dir) {
        Ok(()) => {}
        Err(e) => {
            eprintln!("iii-jail: mkdir {} (it must not exist): {e}", dir.display());
            return 1;
        }
    }
    // SAFETY: single-threaded.
    let code = match unsafe { libc::fork() } {
        0 => {
            set_pdeathsig();
            if let Err(e) = probe_steps(dir) {
                die(e)
            }
            std::process::exit(0)
        }
        pid if pid > 0 => wait_for(pid),
        _ => {
            eprintln!("iii-jail: fork: {}", std::io::Error::last_os_error());
            1
        }
    };
    let _ = sys::remove_tree(dir);
    code
}

fn probe_steps(dir: &Path) -> Res<()> {
    enter_namespaces()?;
    drop(net::open_tap()?);
    sys::mount("none", "/", None, libc::MS_REC | libc::MS_PRIVATE, None)?;
    let d = dir
        .to_str()
        .ok_or_else(|| sys::fail("--dir", std::io::Error::other("not UTF-8")))?;
    for sub in ["lower", "upper", "work", "merged", "proc"] {
        sys::mkdir_p(&format!("{d}/{sub}"))?;
    }
    sys::write_file(&format!("{d}/lower/file"), "lower")?;
    let data = format!("lowerdir={d}/lower,upperdir={d}/upper,workdir={d}/work,userxattr");
    sys::mount(
        "overlay",
        &format!("{d}/merged"),
        Some("overlay"),
        0,
        Some(&data),
    )?;
    sys::write_file(&format!("{d}/merged/file"), "upper")?;
    sys::mount(
        "tmpfs",
        &format!("{d}/merged"),
        Some("tmpfs"),
        libc::MS_NOSUID,
        Some("size=1m"),
    )?;
    // SAFETY: single-threaded.
    match unsafe { libc::fork() } {
        0 => {
            let ret = sys::mount("proc", &format!("{d}/proc"), Some("proc"), 0, None);
            std::process::exit(if ret.is_ok() { 0 } else { 3 })
        }
        pid if pid > 0 => match wait_for(pid) {
            0 => Ok(()),
            _ => Err(sys::fail(
                "mount proc in a new PID namespace",
                std::io::Error::from_raw_os_error(libc::EPERM),
            )),
        },
        _ => Err(sys::fail("fork", std::io::Error::last_os_error())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn run_args_parse_every_flag() {
        let parsed = RunArgs::parse(&args(&[
            "--ctl-fd",
            "3",
            "--shell-fd",
            "4",
            "--rootfs",
            "/cache/img",
            "--state",
            "/tmp/sb/jail",
            "--net",
            "100.96.0.2,100.96.0.1,02:6d:73:00:00:02,1500",
            "--tmpfs-mb",
            "256",
        ]))
        .unwrap();
        assert_eq!((parsed.ctl_fd, parsed.shell_fd), (3, 4));
        assert_eq!(parsed.rootfs, PathBuf::from("/cache/img"));
        assert_eq!(parsed.tmpfs_mb, 256);
        assert!(parsed.net.is_some());
    }

    #[test]
    fn run_args_refuse_what_cannot_run() {
        for bad in [
            &["--ctl-fd", "3"][..],
            &[
                "--ctl-fd",
                "3",
                "--shell-fd",
                "4",
                "--rootfs",
                "rel",
                "--state",
                "/s",
            ],
            &[
                "--ctl-fd",
                "x",
                "--shell-fd",
                "4",
                "--rootfs",
                "/r",
                "--state",
                "/s",
            ],
            &["--bogus", "1"],
            &["--ctl-fd"],
        ] {
            assert!(RunArgs::parse(&args(bad)).is_err(), "{bad:?}");
        }
    }

    /// `main` in a forked child: its exit code, and whether the child was
    /// non-dumpable after it (main changes this process's state).
    fn main_in_child(list: &[&str]) -> (i32, bool) {
        let argv = args(list);
        let mut pipe = [0; 2];
        // SAFETY: valid out array.
        assert_eq!(
            unsafe { libc::pipe2(pipe.as_mut_ptr(), libc::O_CLOEXEC) },
            0
        );
        // SAFETY: the child runs `main` and reports, then `_exit`s.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            // SAFETY: start dumpable, as a plain exec of a readable file.
            unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 1, 0, 0, 0) };
            let code = main(argv);
            // SAFETY: plain prctl; a valid buffer to our pipe.
            unsafe {
                let report = [
                    code as u8,
                    libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) as u8,
                ];
                libc::write(pipe[1], report.as_ptr().cast(), 2);
                libc::_exit(0)
            }
        }
        let mut report = [0u8; 2];
        // SAFETY: our fds and child.
        unsafe {
            libc::close(pipe[1]);
            assert_eq!(libc::read(pipe[0], report.as_mut_ptr().cast(), 2), 2);
            libc::close(pipe[0]);
            libc::waitpid(pid, std::ptr::null_mut(), 0);
        }
        (i32::from(report[0]), report[1] == 0)
    }

    /// Every mode, and even a usage error, leaves the process non-dumpable.
    #[test]
    fn every_mode_starts_non_dumpable() {
        assert_eq!(main_in_child(&["iii-jail", "--version"]), (0, true));
        assert_eq!(main_in_child(&["iii-jail"]), (2, true));
        assert_eq!(main_in_child(&["iii-jail", "run"]), (2, true));
        assert_eq!(main_in_child(&["iii-jail", "build"]), (2, true));
        assert_eq!(main_in_child(&["iii-jail", "probe"]), (2, true));
        // The first statement of `main`, before any mode.
        let src = include_str!("mod.rs");
        let body = &src[src.find("pub fn main(args").unwrap()..];
        let first = body.lines().skip(1).find(|l| !l.trim().starts_with("//"));
        assert_eq!(first.map(str::trim), Some("if !non_dumpable() {"));
    }

    /// v2 has no root step of its own: `install` and `uninstall` name the
    /// door's, change nothing and exit 1, and the v1 VMM step is gone.
    #[test]
    fn install_and_the_vmm_step_are_gone() {
        assert_eq!(main_in_child(&["iii-jail", "install"]), (1, true));
        assert_eq!(main_in_child(&["iii-jail", "uninstall"]), (1, true));
        assert!(NO_INSTALL.contains("sudo <adapter folder>/iii-door install"));
        assert_eq!(main_in_child(&["iii-jail", "__vmm-ns-v1", "3"]), (2, true));
    }

    #[test]
    fn the_label_name_is_the_profile_before_its_mode() {
        for (text, name) in [
            ("iii-door (unconfined)\n", "iii-door"),
            ("iii-door (enforce)", "iii-door"),
            ("unconfined\n", "unconfined"),
            ("unprivileged_userns (enforce)\n", "unprivileged_userns"),
            ("iii-jail (unconfined)\n", "iii-jail"),
            ("iii-door-x (unconfined)\n", "iii-door-x"),
            (
                "unconfined_u:unconfined_r:unconfined_t:s0-s0:c0.c1023\0",
                "unconfined_u:unconfined_r:unconfined_t:s0-s0:c0.c1023",
            ),
        ] {
            assert_eq!(label_name(text), name, "{text:?}");
        }
    }

    /// Fixtures of `/proc/self/attr/*` and the AppArmor switch.
    fn fixture(files: &[(&str, &str)]) -> impl Fn(&str) -> std::io::Result<String> {
        let files: Vec<(String, String)> = files
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |path| {
            files
                .iter()
                .find(|(k, _)| k == path)
                .map(|(_, v)| v.clone())
                .ok_or_else(|| std::io::Error::from_raw_os_error(libc::ENOENT))
        }
    }

    #[test]
    fn under_the_door_is_the_label_iii_door() {
        let (stacked, plain) = (
            iii_door::paths::LABEL_FILES[0],
            iii_door::paths::LABEL_FILES[1],
        );
        assert_eq!(stacked, "/proc/self/attr/apparmor/current");
        assert_eq!(plain, "/proc/self/attr/current");
        const APPARMOR_ENABLED: &str = iii_door::paths::APPARMOR_ENABLED;
        let on = (APPARMOR_ENABLED, "Y\n");
        let restricting = [on, (iii_door::paths::RESTRICT_USERNS, "1\n")];
        for (files, door) in [
            (vec![(stacked, "iii-door (unconfined)\n"), on], true),
            (vec![(plain, "iii-door (unconfined)\n"), on], true),
            // The stacked file decides when it reads.
            (
                vec![
                    (stacked, "unconfined\n"),
                    (plain, "iii-door (unconfined)\n"),
                    on,
                ],
                false,
            ),
            (vec![(stacked, "unconfined\n"), on], false),
            (vec![(plain, "iii-jail (unconfined)\n"), on], false),
            (vec![(plain, "iii-door-dev (unconfined)\n"), on], false),
            (vec![(plain, "system_u:system_r:unconfined_t:s0\0")], false),
            // No label readable: the door only where AppArmor is on.
            (vec![on], true),
            (vec![(APPARMOR_ENABLED, "N\n")], false),
            (vec![], false),
            // A restricting host keeps the filter whatever the label says
            // (a stacked or namespaced label, a profile that is not ours).
            (
                vec![
                    (stacked, "iii-door//&x (mixed)\n"),
                    restricting[0],
                    restricting[1],
                ],
                true,
            ),
            (
                vec![(plain, "unconfined\n"), restricting[0], restricting[1]],
                true,
            ),
            (
                vec![
                    (plain, "unconfined\n"),
                    on,
                    (iii_door::paths::RESTRICT_USERNS, "0\n"),
                ],
                false,
            ),
            // The setting without AppArmor on is not a restriction.
            (
                vec![
                    (plain, "unconfined\n"),
                    (APPARMOR_ENABLED, "N\n"),
                    (iii_door::paths::RESTRICT_USERNS, "1\n"),
                ],
                false,
            ),
        ] {
            assert_eq!(under_door(fixture(&files)), door, "{files:?}");
        }
        // The live process (tests never run with the door's label): under
        // the door exactly where the host restricts user namespaces.
        let setting = |f: &str| {
            std::fs::read_to_string(f)
                .map(|v| v.trim().to_string())
                .ok()
        };
        let restricting = setting(APPARMOR_ENABLED).as_deref() == Some("Y")
            && setting(iii_door::paths::RESTRICT_USERNS).as_deref() == Some("1");
        assert_eq!(under_door(|f| std::fs::read_to_string(f)), restricting);
    }

    /// `run`'s filters under the door, in a child: a new user namespace is
    /// EPERM natively, and through the i386 ABI (`int 0x80`) the process is
    /// killed; fork and threads still work. Unprivileged; no AppArmor.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn under_the_door_run_refuses_nested_namespaces() {
        // SAFETY: the child makes raw syscalls only, then `_exit`.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            // SAFETY: raw syscalls on this child's own state.
            unsafe { libc::_exit(nested_namespace_child()) }
        }
        assert_eq!(sys::wait_for(pid), 0, "failed step");
        #[cfg(target_arch = "x86_64")]
        {
            // SAFETY: the child makes raw syscalls only, then `_exit`.
            let pid = unsafe { libc::fork() };
            assert!(pid >= 0);
            if pid == 0 {
                // SAFETY: raw syscalls on this child's own state.
                unsafe {
                    if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                        || run_filters(true).is_err()
                    {
                        libc::_exit(10);
                    }
                    // i386 unshare is 310: the second filter kills.
                    let r = int80(310, libc::CLONE_NEWUSER as u32);
                    libc::_exit(if r == -libc::ENOSYS { 9 } else { 11 })
                }
            }
            let mut status = 0;
            // SAFETY: valid out pointer.
            assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
            if libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGSEGV
                || libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 9
            {
                eprintln!("no IA32 emulation: int 0x80 step skipped");
            } else {
                assert!(
                    libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGSYS,
                    "{status:#x}"
                );
            }
        }
    }

    /// 0, or the number of the step that failed.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    fn nested_namespace_child() -> i32 {
        let errno = || std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        // SAFETY: raw syscalls on this child's own state.
        unsafe {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 || run_filters(true).is_err()
            {
                return 1;
            }
            for flags in [
                libc::CLONE_NEWUSER,
                libc::CLONE_NEWUSER | libc::CLONE_NEWNS,
                libc::CLONE_NEWNS,
                libc::CLONE_NEWNET,
            ] {
                if libc::unshare(flags) != -1 || errno() != libc::EPERM {
                    return 2;
                }
            }
            let fd = libc::open(
                c"/proc/self/ns/user".as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC,
            );
            if fd < 0 || libc::setns(fd, 0) != -1 || errno() != libc::EPERM {
                return 3;
            }
            if libc::syscall(libc::SYS_clone3, std::ptr::null::<u8>(), 0) != -1
                || errno() != libc::ENOSYS
            {
                return 4;
            }
            match libc::fork() {
                0 => libc::_exit(0),
                child if child > 0 => {
                    if sys::wait_for(child) != 0 {
                        return 5;
                    }
                }
                _ => return 5,
            }
            #[cfg(target_arch = "x86_64")]
            if libc::syscall(0x4000_0000 | libc::SYS_unshare, libc::CLONE_NEWUSER) != -1
                || errno() != libc::EPERM
            {
                return 6;
            }
            // The tty filter is still there.
            if libc::ioctl(-1, libc::TIOCSTI, c"x".as_ptr()) != -1 || errno() != libc::EPERM {
                return 7;
            }
        }
        0
    }

    /// One i386 syscall with one argument: eax = `nr`, ebx = `a`.
    #[cfg(target_arch = "x86_64")]
    unsafe fn int80(nr: i32, a: u32) -> i32 {
        let ret: i32;
        // SAFETY: rbx is LLVM's, so it is swapped around the trap; the
        // kernel can zero r8-r11 on this path.
        unsafe {
            std::arch::asm!(
                "xchg {a}, rbx",
                "int 0x80",
                "xchg {a}, rbx",
                a = inout(reg) u64::from(a) => _,
                inlateout("eax") nr => ret,
                lateout("r8") _,
                lateout("r9") _,
                lateout("r10") _,
                lateout("r11") _,
            );
        }
        ret
    }

    #[test]
    fn the_probe_leaves_a_folder_it_did_not_make() {
        let dir = tempfile::tempdir().unwrap();
        let mine = dir.path().join("keep.txt");
        std::fs::write(&mine, "not the probe's").unwrap();
        assert_eq!(probe(dir.path()), 1);
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), "not the probe's");
    }

    #[test]
    fn the_probe_removes_the_folder_it_made() {
        let dir = tempfile::tempdir().unwrap();
        let scratch = dir.path().join("probe");
        // Exit 0 or a failed step: the folder goes either way.
        let _ = probe(&scratch);
        assert!(!scratch.exists());
    }

    #[test]
    fn main_without_a_command_is_a_usage_error() {
        assert_eq!(main_in_child(&["iii-jail"]).0, 2);
        assert_eq!(main_in_child(&["iii-jail", "probe"]).0, 2);
    }

    /// The holder keeps none of its parent's descriptors.
    #[test]
    fn the_holder_holds_no_descriptor() {
        let pid = fork_holder().expect("fork the holder");
        let dir = format!("/proc/{pid}/fd");
        let open = || {
            std::fs::read_dir(&dir)
                .map(|d| d.count())
                .unwrap_or(usize::MAX)
        };
        let start = std::time::Instant::now();
        while open() != 0 && start.elapsed() < std::time::Duration::from_secs(5) {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let left = open();
        // SAFETY: our own child.
        unsafe {
            libc::kill(pid, libc::SIGKILL);
            libc::waitpid(pid, std::ptr::null_mut(), 0);
        }
        assert_eq!(left, 0, "fds left in the holder");
    }

    /// The holder has PID 1's limits: init forks it after the capability
    /// drop, `no_new_privs` and the filter, and the holder keeps them.
    #[test]
    fn the_holder_has_no_capability_and_the_filter() {
        let src = include_str!("mod.rs");
        let init = &src[src.find("fn init(args").unwrap()..src.find("\nfn fork_holder").unwrap()];
        let at = |step: &str| init.find(step).unwrap_or_else(|| panic!("{step}"));
        assert!(at("drop_capabilities()") < at("PR_SET_DUMPABLE"));
        assert!(at("PR_SET_DUMPABLE") < at("run_filters(under_door)"));
        assert!(at("run_filters(under_door)") < at("fork_holder()"));
        assert!(at("fork_holder()") < at("thread::Builder"));

        // The same steps in a child (no securebits: they need privilege).
        let parent_status = std::fs::read_to_string("/proc/self/status");
        let mut p = tty_filter::policy();
        let prog = libc::sock_fprog {
            len: p.len() as u16,
            filter: p.as_mut_ptr(),
        };
        let header = CapHeader {
            version: LINUX_CAPABILITY_VERSION_3,
            pid: 0,
        };
        let caps = [CapData::default(); 2];
        let mut pipe = [0; 2];
        // SAFETY: valid out array.
        assert_eq!(
            unsafe { libc::pipe2(pipe.as_mut_ptr(), libc::O_CLOEXEC) },
            0
        );
        // SAFETY: the child makes raw syscalls only, then `_exit`.
        let child = unsafe { libc::fork() };
        assert!(child >= 0);
        if child == 0 {
            // SAFETY: raw syscalls on this child's own state.
            unsafe {
                let ok = libc::syscall(libc::SYS_capset, &header, caps.as_ptr()) == 0
                    && libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
                    && libc::prctl(libc::PR_SET_DUMPABLE, 0) == 0
                    && libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &prog) == 0;
                let holder = if ok { fork_holder().unwrap_or(-1) } else { -1 };
                libc::write(pipe[1], (&holder as *const libc::pid_t).cast(), 4);
                libc::_exit(0)
            }
        }
        let mut holder: libc::pid_t = -1;
        // SAFETY: valid buffers; our fds and child.
        unsafe {
            libc::close(pipe[1]);
            assert_eq!(
                libc::read(pipe[0], (&mut holder as *mut libc::pid_t).cast(), 4),
                4
            );
            libc::close(pipe[0]);
            libc::waitpid(child, std::ptr::null_mut(), 0);
        }
        assert!(holder > 0, "the child failed");
        let status = std::fs::read_to_string(format!("/proc/{holder}/status"));
        let owner = std::fs::metadata(format!("/proc/{holder}/fd"))
            .map(|m| std::os::unix::fs::MetadataExt::uid(&m));
        // SAFETY: the holder runs as our uid.
        unsafe { libc::kill(holder, libc::SIGKILL) };
        let field = |status: &str, name: &str| {
            status
                .lines()
                .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
                .map(|v| v.trim().to_string())
        };
        let (status, ours) = (status.unwrap(), parent_status.unwrap());
        let field = |name| field(&status, name).unwrap_or_else(|| panic!("no {name}"));
        assert_eq!(field("Seccomp"), "2");
        assert_eq!(field("NoNewPrivs"), "1");
        assert_eq!(field("CapEff"), "0000000000000000");
        assert_eq!(field("CapPrm"), "0000000000000000");
        // One filter more than this process: the child's, not one of ours
        // (`Seccomp_filters` is from Linux 5.9).
        let ours = ours
            .lines()
            .find_map(|l| l.strip_prefix("Seccomp_filters:"))
            .map(|v| v.trim().parse::<u32>().unwrap());
        if let Some(ours) = ours {
            assert_eq!(field("Seccomp_filters"), (ours + 1).to_string());
        }
        // Not dumpable: its /proc files are root's, out of our uid's reach
        // (not /proc/<pid> itself, which shows the owner).
        // SAFETY: no failure mode.
        if unsafe { libc::geteuid() } != 0 {
            assert_eq!(owner.unwrap(), 0);
        }
    }

    /// The jail maps one uid and one gid ("0 {uid} 1"); a file with any
    /// other id shows it as 65534, and a chown to that is EINVAL. A mv across
    /// filesystems of such a file still works there: the copy stays PID 1's
    /// and drops its set-GID bit. Skipped where this host gives no user
    /// namespace (as under Ubuntu's AppArmor restriction) or no second
    /// filesystem and group to make such a file.
    #[test]
    fn a_mv_of_a_file_with_an_unmapped_group_works_under_the_jails_ids() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        // SAFETY: no failure mode.
        let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
        let mut groups = [0 as libc::gid_t; 256];
        // SAFETY: valid buffer of that size.
        let n = unsafe { libc::getgroups(256, groups.as_mut_ptr()) };
        let other = groups[..n.max(0) as usize]
            .iter()
            .copied()
            .find(|&g| g != gid);
        let shm = tempfile::tempdir_in("/dev/shm").ok();
        let dir = tempfile::tempdir().unwrap();
        let dev = |p: &Path| std::fs::metadata(p).unwrap().dev();
        let (Some(other), Some(shm)) = (other, shm) else {
            eprintln!("[skip] no second group or no /dev/shm");
            return;
        };
        if dev(shm.path()) == dev(dir.path()) {
            eprintln!("[skip] /dev/shm and the temp dir share a filesystem");
            return;
        }
        // New files take our gid, not that of a set-GID temp dir.
        std::os::unix::fs::chown(dir.path(), None, Some(gid)).unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let src = shm.path().join("src");
        std::fs::write(&src, "x").unwrap();
        std::os::unix::fs::chown(&src, None, Some(other)).unwrap();
        std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o2755)).unwrap();
        let dst = dir.path().join("dst");
        let maps = [
            (c"/proc/self/setgroups", "deny".to_string()),
            (c"/proc/self/uid_map", format!("0 {uid} 1")),
            (c"/proc/self/gid_map", format!("0 {gid} 1")),
        ];
        let (from, to) = (
            src.to_string_lossy().into_owned(),
            dst.to_string_lossy().into_owned(),
        );
        // SAFETY: the child sets up its own user namespace, runs the mv,
        // then `_exit`s.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            // SAFETY: syscalls on this child's own state.
            let code = unsafe {
                let mapped = libc::unshare(libc::CLONE_NEWUSER) == 0
                    && maps.iter().all(|(file, text)| {
                        let fd = libc::open(file.as_ptr(), libc::O_WRONLY);
                        fd >= 0
                            && libc::write(fd, text.as_ptr().cast(), text.len())
                                == text.len() as isize
                    });
                if !mapped {
                    77
                } else if crate::fs_handler::ops::mv(from, to, false).is_ok() {
                    0
                } else {
                    1
                }
            };
            unsafe { libc::_exit(code) }
        }
        let mut status = 0;
        // SAFETY: valid out pointer.
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        assert!(libc::WIFEXITED(status), "{status:#x}");
        match libc::WEXITSTATUS(status) {
            77 => {
                eprintln!("[skip] no user namespace here");
                return;
            }
            0 => {}
            _ => panic!("the mv failed under the jail's ids"),
        }
        let md = std::fs::metadata(&dst).unwrap();
        assert_eq!((md.gid(), md.mode() & 0o7777), (gid, 0o755));
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), "x");
        assert!(!src.exists());
    }
}
