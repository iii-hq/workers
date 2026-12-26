//! `iii-jail build`: the jail of a `worker::build` on a host with no KVM.
//! PID 1 does what iii-init does in a build VM: it runs the build script,
//! and when the script exits 0 it writes the merged root as a tar
//! (`crate::export`) to `III_BUILD_EXPORT`, a folder the host reads back.
//!
//! ```text
//! __jail-build ── exec ─> iii-jail build (A): namespaces, one mapped id, TAP
//!                          └─ fork ─> B, PID 1: overlay root, binds, pivot,
//!                                     deny filter; script with no capability;
//!                                     exit 0 ─> export_root("/")
//! ```
//!
//! PID 1 keeps one capability, `CAP_DAC_READ_SEARCH` in its own user
//! namespace, so the export reads files of mode 000 as a VM's root does. The
//! script and all it starts have none, with `no_new_privs`, and the filter of
//! [`deny`] stops nested namespaces and other kernel interfaces.

use std::os::fd::RawFd;
use std::path::{Path, PathBuf};

use super::net::NetConfig;
use super::root::Bind;
use super::sys::{self, check, cloexec, send_fd, send_msg, wait_for};

/// What `iii-jail build` takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildArgs {
    /// SEQPACKET socket to `__jail-build`: the TAP fd, then `ready`.
    pub ctl_fd: RawFd,
    /// The base image: the overlay's read-only lower.
    pub rootfs: PathBuf,
    /// The build's folder for the upper, work and root folders.
    pub state: PathBuf,
    /// The guest side of the host's stack; `None`: no network.
    pub net: Option<NetConfig>,
    /// The size of each tmpfs, in MiB.
    pub tmpfs_mb: u32,
    /// Host folders in the root, in order.
    pub binds: Vec<Bind>,
    /// The script's working folder, when the image has it.
    pub workdir: String,
    /// The program of the script and its arguments.
    pub exec: String,
    pub args: Vec<String>,
}

impl BuildArgs {
    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut out = BuildArgs {
            ctl_fd: -1,
            rootfs: PathBuf::new(),
            state: PathBuf::new(),
            net: None,
            tmpfs_mb: 512,
            binds: Vec::new(),
            workdir: "/".into(),
            exec: String::new(),
            args: Vec::new(),
        };
        let mut it = args.iter();
        while let Some(flag) = it.next() {
            let value = it.next().ok_or_else(|| format!("{flag} needs a value"))?;
            let number = |v: &str| v.parse().map_err(|_| format!("{flag} {v:?}: not a number"));
            match flag.as_str() {
                "--ctl-fd" => out.ctl_fd = number(value)?,
                "--rootfs" => out.rootfs = PathBuf::from(value),
                "--state" => out.state = PathBuf::from(value),
                "--net" => out.net = Some(NetConfig::parse(value)?),
                "--tmpfs-mb" => {
                    out.tmpfs_mb = value
                        .parse()
                        .map_err(|_| format!("{flag} {value:?}: not a number"))?
                }
                "--bind-ro" | "--bind-rw" => {
                    let (host, guest) = value
                        .split_once(':')
                        .ok_or_else(|| format!("{flag} {value:?}: not HOST:GUEST"))?;
                    if !host.starts_with('/') || !plain_absolute(guest) {
                        return Err(format!("{flag} {value:?}: not two absolute paths"));
                    }
                    out.binds.push(Bind {
                        host: host.into(),
                        guest: guest.into(),
                        read_only: flag == "--bind-ro",
                    });
                }
                "--workdir" => out.workdir = value.clone(),
                "--exec" => out.exec = value.clone(),
                "--arg" => out.args.push(value.clone()),
                other => return Err(format!("unknown flag {other}")),
            }
        }
        if out.ctl_fd < 0 || out.exec.is_empty() {
            return Err("--ctl-fd and --exec are required".into());
        }
        let workdir = out.workdir == "/" || plain_absolute(&out.workdir);
        if !out.rootfs.is_absolute() || !out.state.is_absolute() || !workdir {
            return Err("--rootfs, --state and --workdir must be absolute paths".into());
        }
        Ok(out)
    }
}

/// `/a/b`: absolute, no empty, `.` or `..` part, not `/` itself.
fn plain_absolute(path: &str) -> bool {
    path.strip_prefix('/').is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..")
    })
}

/// Process A. Returns the exit code of PID 1.
pub(super) fn run(args: &BuildArgs) -> i32 {
    super::set_pdeathsig();
    if let Err(e) =
        sys::close_other_fds(&[0, 1, 2, args.ctl_fd]).and_then(|()| cloexec(args.ctl_fd))
    {
        super::die(e)
    }
    if let Err(e) = super::enter_namespaces() {
        super::die(e)
    }
    if let Some(net) = &args.net {
        let tap = super::net::open_tap().unwrap_or_else(|e| super::die(e));
        use std::os::fd::AsRawFd;
        if let Err(e) = send_fd(args.ctl_fd, b"tap", tap.as_raw_fd()) {
            super::die(sys::fail("send the TAP to the host", e))
        }
        drop(tap);
        if let Err(e) = super::net::configure(net) {
            super::die(e)
        }
    }
    // SAFETY: single-threaded here.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        super::die(sys::fail("fork (PID 1)", std::io::Error::last_os_error()))
    }
    if pid == 0 {
        init(args);
    }
    // SAFETY: closing an fd this process owns; PID 1 holds the other copy.
    unsafe { libc::close(args.ctl_fd) };
    wait_for(pid)
}

/// Process B: PID 1 of the build. It never returns.
fn init(args: &BuildArgs) -> ! {
    super::set_pdeathsig();
    // A new session and process group: `kill(0, ..)` in the script reaches
    // the jail only, not the adapter's group (the pid namespace does not
    // filter a group), and the host's terminal is no controlling tty here.
    // SAFETY: plain syscall; B is not a group leader.
    if let Err(e) = check(unsafe { libc::setsid() }, "setsid") {
        super::die(e)
    }
    let name = "jail";
    // SAFETY: valid buffer.
    if let Err(e) = check(
        unsafe { libc::sethostname(name.as_ptr().cast(), name.len()) },
        "sethostname",
    ) {
        super::die(e)
    }
    // SAFETY: no failure mode.
    unsafe { libc::umask(0o022) };
    if let Err(e) = super::root::build_with(&args.rootfs, &args.state, args.tmpfs_mb, &args.binds)
        .and_then(|()| super::root::name_files(args.net.as_ref().map(|n| n.gateway)))
    {
        super::die(e)
    }
    super::raise_nofile();
    // Single-threaded: the env changes before any child exists.
    let export = crate::export::take_export_dest();
    if let Err(e) = keep_read_search() {
        super::die(e)
    }
    // SAFETY: plain prctl.
    if let Err(e) = check(
        unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0) },
        "prctl(PR_SET_DUMPABLE)",
    ) {
        super::die(e)
    }
    if let Err(e) = deny::install() {
        super::die(sys::fail("install the build's syscall filter", e))
    }
    let _ = send_msg(args.ctl_fd, b"ready");
    // SAFETY: closing an fd this process owns.
    unsafe { libc::close(args.ctl_fd) };
    let status = run_script(args);
    let status = match export {
        Some(dest) if status == 0 => export_root(&dest),
        Some(_) => {
            crate::export::log(&format!(
                "the build script exited {status}; nothing exported"
            ));
            status
        }
        None => status,
    };
    std::process::exit(status)
}

/// The script, with no capability, then its exit code; other children of
/// PID 1 (orphans) are reaped on the way.
fn run_script(args: &BuildArgs) -> i32 {
    use std::os::unix::process::CommandExt;
    let mut cmd = std::process::Command::new(&args.exec);
    cmd.args(&args.args)
        .stdin(std::process::Stdio::null())
        .current_dir(if Path::new(&args.workdir).is_dir() {
            args.workdir.as_str()
        } else {
            "/"
        });
    // SAFETY: capset only, async-signal-safe, between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            let ret = capset(0);
            if ret < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = match cmd.spawn() {
        Ok(child) => child.id() as libc::pid_t,
        Err(e) => {
            eprintln!("iii-jail: run {}: {e}", args.exec);
            return 127;
        }
    };
    loop {
        let mut status = 0;
        // SAFETY: `status` is a valid out pointer.
        let pid = unsafe { libc::waitpid(-1, &mut status, 0) };
        if pid == child {
            return sys::exit_code(status);
        }
        if pid < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return 1;
        }
    }
}

/// Write the merged root to `dest`, as iii-init does in a build VM.
fn export_root(dest: &Path) -> i32 {
    crate::export::log(&format!("exporting the image root to {}", dest.display()));
    nix::unistd::sync();
    match crate::export::export_root(Path::new("/"), dest) {
        Ok(entries) => {
            crate::export::log(&format!("exported {entries} entries"));
            0
        }
        Err(e) => {
            crate::export::log(&format!("cannot export the image root: {e}"));
            1
        }
    }
}

const CAP_DAC_READ_SEARCH: u32 = 2;

/// `capset` of the calling thread: `permitted` = `effective` = `caps` (the
/// low 32 capabilities), nothing inheritable.
fn capset(caps: u32) -> libc::c_long {
    let header = super::CapHeader {
        version: super::LINUX_CAPABILITY_VERSION_3,
        pid: 0,
    };
    let data = [
        super::CapData {
            effective: caps,
            permitted: caps,
            inheritable: 0,
        },
        super::CapData::default(),
    ];
    // SAFETY: header and two data entries, as version 3 wants.
    unsafe { libc::syscall(libc::SYS_capset, &header, data.as_ptr()) }
}

/// As `super::drop_capabilities`, but PID 1 keeps `CAP_DAC_READ_SEARCH` for
/// the export. Nothing it starts gets a capability: uid 0 gains none at
/// execve (`SECBIT_NOROOT`), the bounding set is empty, and the script's
/// child drops the one it inherits before its exec.
fn keep_read_search() -> sys::Res<()> {
    // SAFETY: plain prctl calls.
    unsafe {
        check(
            libc::prctl(
                libc::PR_SET_SECUREBITS,
                super::SECBIT_NOROOT | super::SECBIT_NOROOT_LOCKED,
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
    check(
        capset(1 << CAP_DAC_READ_SEARCH) as libc::c_int,
        "capset (keep CAP_DAC_READ_SEARCH)",
    )?;
    // SAFETY: plain prctl.
    check(
        unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) },
        "prctl(PR_SET_NO_NEW_PRIVS)",
    )?;
    Ok(())
}

/// The build's syscall filter: a deny-list over the native ABI. A build
/// runs any tool, so it allows all but the kernel interfaces that a jail
/// does not need and that open the most of the kernel: new namespaces (so no
/// nested user namespace gives back capabilities), io_uring, BPF, perf,
/// userfaultfd and the keyrings. Another ABI (i386 on x86-64, arm32 on
/// AArch64) kills the process, as the numbers below would not apply.
pub mod deny {
    use libc::{sock_filter as Ins, sock_fprog};
    use std::io;

    /// Every `CLONE_NEW*` flag `clone` takes.
    const CLONE_NEW: u32 = (libc::CLONE_NEWNS
        | libc::CLONE_NEWCGROUP
        | libc::CLONE_NEWUTS
        | libc::CLONE_NEWIPC
        | libc::CLONE_NEWUSER
        | libc::CLONE_NEWPID
        | libc::CLONE_NEWNET) as u32;
    /// `unshare` also takes `CLONE_NEWTIME`.
    const UNSHARE_NEW: u32 = CLONE_NEW | 0x80;
    /// The x32 ABI's numbers on x86-64: the same audit arch, another table.
    #[cfg(target_arch = "x86_64")]
    const X32_SYSCALL_BIT: u32 = 0x4000_0000;

    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000_003e;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc000_00b7;

    const ALLOW: u32 = libc::SECCOMP_RET_ALLOW;
    const NO: u32 = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
    const NOSYS: u32 = libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32;

    // seccomp_data: nr at 0, audit arch at 4, little-endian args at 16.
    fn ins(code: u16, jt: u8, jf: u8, k: u32) -> Ins {
        Ins { code, jt, jf, k }
    }
    /// LD W ABS.
    fn load(offset: u32) -> Ins {
        ins(0x20, 0, 0, offset)
    }
    /// JEQ K.
    fn eq(v: u32, jt: u8, jf: u8) -> Ins {
        ins(0x15, jt, jf, v)
    }
    /// RET K.
    fn ret(v: u32) -> Ins {
        ins(0x06, 0, 0, v)
    }

    /// Another ABI kills; then the number, and every x32 call refused.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    fn native_only() -> Vec<Ins> {
        let p = vec![
            load(4),
            eq(ARCH, 1, 0),
            ret(libc::SECCOMP_RET_KILL_PROCESS),
            load(0),
        ];
        #[cfg(target_arch = "x86_64")]
        let p = [p, vec![ins(0x35, 0, 1, X32_SYSCALL_BIT), ret(NO)]].concat(); // JGE K
        p
    }

    /// `clone` and `unshare` with any new namespace refused. The flags are
    /// the first argument of both; JSET K tests them.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    fn new_namespaces(p: &mut Vec<Ins>) {
        for (nr, new) in [
            (libc::SYS_clone, CLONE_NEW),
            (libc::SYS_unshare, UNSHARE_NEW),
        ] {
            p.extend([
                eq(nr as u32, 0, 4),
                load(16),
                ins(0x45, 0, 1, new),
                ret(NO),
                ret(ALLOW),
            ]);
        }
    }

    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    pub(crate) fn policy() -> Vec<Ins> {
        use libc::*;
        let mut p = native_only();
        for nr in [
            SYS_setns,
            SYS_bpf,
            SYS_perf_event_open,
            SYS_userfaultfd,
            SYS_keyctl,
            SYS_add_key,
            SYS_request_key,
        ] {
            p.extend([eq(nr as u32, 0, 1), ret(NO)]);
        }
        // ENOSYS: libc and runtimes fall back (clone3 to clone, io_uring to
        // threads), as on a kernel without them.
        for nr in [
            SYS_clone3,
            SYS_io_uring_setup,
            SYS_io_uring_enter,
            SYS_io_uring_register,
        ] {
            p.extend([eq(nr as u32, 0, 1), ret(NOSYS)]);
        }
        new_namespaces(&mut p);
        // No input injected into a terminal, no console control (the
        // bubblewrap CVE-2017-5226 class): the request is the low 32 bits
        // of arg 1. x32's ioctl is refused above with every x32 call; before
        // Linux 5.4 it was also 514 without the bit.
        use super::super::tty_filter::{TIOCLINUX, TIOCSTI};
        #[cfg(target_arch = "x86_64")]
        p.push(eq(514, 1, 0));
        p.extend([
            eq(SYS_ioctl as u32, 0, 5),
            load(24),
            eq(TIOCSTI, 2, 0),
            eq(TIOCLINUX, 1, 0),
            ret(ALLOW),
            ret(NO),
        ]);
        p.push(ret(ALLOW));
        p
    }

    /// The namespace rules of [`policy`] alone: `iii-jail run` adds them as
    /// a second filter under the signed door (its tty filter allows the
    /// rest). Another ABI kills (`int 0x80`), x32 and `setns` are refused,
    /// `clone3` is ENOSYS, and `clone` or `unshare` with a new namespace is
    /// refused.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    pub(crate) fn namespaces_policy() -> Vec<Ins> {
        use libc::*;
        let mut p = native_only();
        p.extend([eq(SYS_setns as u32, 0, 1), ret(NO)]);
        p.extend([eq(SYS_clone3 as u32, 0, 1), ret(NOSYS)]);
        new_namespaces(&mut p);
        p.push(ret(ALLOW));
        p
    }

    /// Install [`policy`] on the calling thread and all it starts. The
    /// caller is single-threaded and has set `no_new_privs`.
    pub fn install() -> io::Result<()> {
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        return install_policy(policy());
        #[allow(unreachable_code)]
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no build syscall filter for this ABI",
        ))
    }

    /// Install [`namespaces_policy`], as [`install`].
    pub fn install_namespaces() -> io::Result<()> {
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        return install_policy(namespaces_policy());
        #[allow(unreachable_code)]
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no namespace syscall filter for this ABI",
        ))
    }

    #[cfg_attr(
        not(any(target_arch = "x86_64", target_arch = "aarch64")),
        allow(dead_code)
    )]
    fn install_policy(mut p: Vec<Ins>) -> io::Result<()> {
        #[cfg(all(
            target_endian = "little",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        {
            let prog = sock_fprog {
                len: p.len() as u16,
                filter: p.as_mut_ptr(),
            };
            // SAFETY: the kernel copies and checks the program before it returns.
            if unsafe { libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &prog) } < 0 {
                return Err(io::Error::last_os_error());
            }
            return Ok(());
        }
        #[allow(unreachable_code)]
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no build syscall filter for this ABI",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    const BASE: &[&str] = &[
        "--ctl-fd",
        "3",
        "--rootfs",
        "/cache/img",
        "--state",
        "/w/build-1/jail",
        "--exec",
        "/bin/sh",
    ];

    #[test]
    fn build_args_parse_every_flag() {
        let mut list = BASE.to_vec();
        list.extend([
            "--net",
            "100.96.0.2,100.96.0.1,02:6d:73:00:00:02,1500",
            "--tmpfs-mb",
            "2048",
            "--bind-ro",
            "/w/build-1/src:/mnt/host-src",
            "--bind-rw",
            "/w/build-1/root/runtime:/opt/iii",
            "--workdir",
            "/workspace",
            "--arg",
            "-c",
            "--arg",
            "exec sh /opt/iii/dev-run.sh",
        ]);
        let parsed = BuildArgs::parse(&args(&list)).unwrap();
        assert_eq!(parsed.ctl_fd, 3);
        assert_eq!(parsed.tmpfs_mb, 2048);
        assert!(parsed.net.is_some());
        assert_eq!(
            parsed.binds,
            [
                Bind {
                    host: "/w/build-1/src".into(),
                    guest: "/mnt/host-src".into(),
                    read_only: true
                },
                Bind {
                    host: "/w/build-1/root/runtime".into(),
                    guest: "/opt/iii".into(),
                    read_only: false
                },
            ]
        );
        assert_eq!(parsed.workdir, "/workspace");
        assert_eq!(
            (parsed.exec.as_str(), parsed.args.as_slice()),
            ("/bin/sh", &args(&["-c", "exec sh /opt/iii/dev-run.sh"])[..])
        );
    }

    #[test]
    fn build_args_refuse_what_cannot_run() {
        let with = |extra: &[&str]| {
            let mut list = BASE.to_vec();
            list.extend(extra);
            BuildArgs::parse(&args(&list))
        };
        assert!(with(&[]).is_ok());
        for bad in [
            &["--bind-ro", "/a"][..],
            &["--bind-ro", "rel:/g"],
            &["--bind-ro", "/a:rel"],
            &["--bind-ro", "/a:/"],
            &["--bind-rw", "/a:/g/../h"],
            &["--workdir", "rel"],
            &["--tmpfs-mb", "x"],
            &["--bogus", "1"],
            &["--arg"],
        ] {
            assert!(with(bad).is_err(), "{bad:?}");
        }
        for missing in ["--ctl-fd", "--exec"] {
            let i = BASE.iter().position(|a| *a == missing).unwrap();
            let mut list = BASE.to_vec();
            list.drain(i..i + 2);
            assert!(BuildArgs::parse(&args(&list)).is_err(), "{missing}");
        }
    }

    /// Run `policy()` over one synthetic call, as the kernel would.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    fn decide(abi: u32, nr: u32, arg0: u32) -> u32 {
        decide_args(abi, nr, arg0, 0)
    }

    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    fn decide_args(abi: u32, nr: u32, arg0: u32, arg1: u32) -> u32 {
        run_policy(&deny::policy(), abi, nr, arg0, arg1)
    }

    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    fn run_policy(p: &[libc::sock_filter], abi: u32, nr: u32, arg0: u32, arg1: u32) -> u32 {
        let (mut pc, mut acc) = (0usize, 0u32);
        loop {
            let ins = p[pc];
            pc += 1;
            match ins.code {
                0x20 => {
                    acc = match ins.k {
                        0 => nr,
                        4 => abi,
                        16 => arg0,
                        24 => arg1,
                        _ => panic!("unexpected load"),
                    }
                }
                0x15 | 0x35 | 0x45 => {
                    let yes = match ins.code {
                        0x15 => acc == ins.k,
                        0x35 => acc >= ins.k,
                        _ => acc & ins.k != 0,
                    };
                    pc += usize::from(if yes { ins.jt } else { ins.jf });
                }
                0x06 => return ins.k,
                _ => panic!("unexpected instruction"),
            }
        }
    }

    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn the_filter_denies_namespaces_and_kernel_interfaces_only() {
        #[cfg(target_arch = "x86_64")]
        let arch = 0xc000_003e;
        #[cfg(target_arch = "aarch64")]
        let arch = 0xc000_00b7;
        let allow = libc::SECCOMP_RET_ALLOW;
        let no = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
        let nosys = libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32;
        let nr = |n: libc::c_long| n as u32;
        for n in [
            libc::SYS_read,
            libc::SYS_execve,
            libc::SYS_mount,
            libc::SYS_flock,
            libc::SYS_fallocate,
            libc::SYS_ptrace,
        ] {
            assert_eq!(decide(arch, nr(n), 0), allow, "{n}");
        }
        for n in [
            libc::SYS_setns,
            libc::SYS_bpf,
            libc::SYS_perf_event_open,
            libc::SYS_userfaultfd,
            libc::SYS_keyctl,
            libc::SYS_add_key,
            libc::SYS_request_key,
        ] {
            assert_eq!(decide(arch, nr(n), 0), no, "{n}");
        }
        for n in [
            libc::SYS_clone3,
            libc::SYS_io_uring_setup,
            libc::SYS_io_uring_enter,
            libc::SYS_io_uring_register,
        ] {
            assert_eq!(decide(arch, nr(n), 0), nosys, "{n}");
        }
        // A fork or a thread passes; any new namespace does not.
        let thread =
            (libc::CLONE_VM | libc::CLONE_FS | libc::CLONE_FILES | libc::CLONE_THREAD) as u32;
        assert_eq!(
            decide(arch, nr(libc::SYS_clone), libc::SIGCHLD as u32),
            allow
        );
        assert_eq!(decide(arch, nr(libc::SYS_clone), thread), allow);
        assert_eq!(
            decide(arch, nr(libc::SYS_unshare), libc::CLONE_FILES as u32),
            allow
        );
        for flag in [
            libc::CLONE_NEWNS,
            libc::CLONE_NEWCGROUP,
            libc::CLONE_NEWUTS,
            libc::CLONE_NEWIPC,
            libc::CLONE_NEWUSER,
            libc::CLONE_NEWPID,
            libc::CLONE_NEWNET,
        ] {
            let flag = flag as u32;
            assert_eq!(decide(arch, nr(libc::SYS_clone), flag | 17), no, "{flag:x}");
            assert_eq!(decide(arch, nr(libc::SYS_unshare), flag), no, "{flag:x}");
        }
        assert_eq!(decide(arch, nr(libc::SYS_unshare), 0x80), no);
        // ioctl: no terminal input injection, no console control; the
        // requests a shell or a build tool needs pass.
        let ioctl = nr(libc::SYS_ioctl);
        for request in [libc::TIOCSTI, libc::TIOCLINUX] {
            assert_eq!(decide_args(arch, ioctl, 0, request as u32), no);
            #[cfg(target_arch = "x86_64")]
            for x32 in [514, 0x4000_0000 | 514] {
                assert_eq!(decide_args(arch, x32, 0, request as u32), no);
            }
        }
        for request in [
            libc::TCGETS,
            libc::TIOCGWINSZ,
            libc::TIOCSCTTY,
            libc::FIONREAD,
        ] {
            assert_eq!(decide_args(arch, ioctl, 0, request as u32), allow);
            #[cfg(target_arch = "x86_64")]
            assert_eq!(decide_args(arch, 514, 0, request as u32), allow);
        }
        assert_eq!(
            decide_args(arch, nr(libc::SYS_read), 0, libc::TIOCSTI as u32),
            allow
        );
        // Another ABI: killed, whatever the number.
        assert_eq!(
            decide(0x4000_0003, nr(libc::SYS_read), 0),
            libc::SECCOMP_RET_KILL_PROCESS
        );
        #[cfg(target_arch = "x86_64")]
        assert_eq!(decide(arch, 0x4000_0000 | nr(libc::SYS_unshare), 0), no);
    }

    /// `run`'s second filter under the door: the namespace calls of the
    /// build filter, the same kill for another ABI, and nothing else.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn the_namespace_filter_refuses_namespaces_only() {
        #[cfg(target_arch = "x86_64")]
        let arch = 0xc000_003e;
        #[cfg(target_arch = "aarch64")]
        let arch = 0xc000_00b7;
        let p = deny::namespaces_policy();
        let decide = |abi, nr: libc::c_long, arg0: u32| run_policy(&p, abi, nr as u32, arg0, 0);
        let allow = libc::SECCOMP_RET_ALLOW;
        let no = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
        let nosys = libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32;
        // What the build filter refuses beyond namespaces, and the tty
        // requests (the tty filter's): allowed here.
        for n in [
            libc::SYS_read,
            libc::SYS_execve,
            libc::SYS_mount,
            libc::SYS_ptrace,
            libc::SYS_bpf,
            libc::SYS_perf_event_open,
            libc::SYS_userfaultfd,
            libc::SYS_keyctl,
            libc::SYS_io_uring_setup,
            libc::SYS_ioctl,
        ] {
            assert_eq!(decide(arch, n, libc::TIOCSTI as u32), allow, "{n}");
        }
        assert_eq!(decide(arch, libc::SYS_setns, 0), no);
        assert_eq!(decide(arch, libc::SYS_clone3, 0), nosys);
        let thread =
            (libc::CLONE_VM | libc::CLONE_FS | libc::CLONE_FILES | libc::CLONE_THREAD) as u32;
        assert_eq!(decide(arch, libc::SYS_clone, libc::SIGCHLD as u32), allow);
        assert_eq!(decide(arch, libc::SYS_clone, thread), allow);
        assert_eq!(
            decide(arch, libc::SYS_unshare, libc::CLONE_FILES as u32),
            allow
        );
        for flag in [
            libc::CLONE_NEWNS,
            libc::CLONE_NEWCGROUP,
            libc::CLONE_NEWUTS,
            libc::CLONE_NEWIPC,
            libc::CLONE_NEWUSER,
            libc::CLONE_NEWPID,
            libc::CLONE_NEWNET,
        ] {
            let flag = flag as u32;
            assert_eq!(decide(arch, libc::SYS_clone, flag | 17), no, "{flag:x}");
            assert_eq!(decide(arch, libc::SYS_unshare, flag), no, "{flag:x}");
        }
        assert_eq!(decide(arch, libc::SYS_unshare, 0x80), no);
        // Another ABI: killed, whatever the number (i386 unshare is 310);
        // x32: refused.
        for abi in [0x4000_0003, 0x4000_0028, 0] {
            assert_eq!(decide(abi, 310, 0), libc::SECCOMP_RET_KILL_PROCESS);
        }
        #[cfg(target_arch = "x86_64")]
        assert_eq!(
            run_policy(&p, arch, 0x4000_0000 | libc::SYS_unshare as u32, 0, 0),
            no
        );
        // The same namespace and ABI rules as the build filter.
        for (abi, n, arg0) in [
            (arch, libc::SYS_setns, 0),
            (arch, libc::SYS_clone3, 0),
            (arch, libc::SYS_unshare, libc::CLONE_NEWUSER as u32),
            (arch, libc::SYS_clone, libc::CLONE_NEWNET as u32 | 17),
            (0x4000_0003, libc::SYS_read, 0),
        ] {
            assert_eq!(decide(abi, n, arg0), decide_args(abi, n as u32, arg0, 0));
        }
    }

    /// The real kernel filter, in a child: the test harness has threads.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn the_installed_filter_refuses_a_user_namespace_and_keeps_fork() {
        // SAFETY: the child makes plain syscalls only, then _exit.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            let errno = || std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            let mut bad = 0;
            // SAFETY: plain syscalls with valid arguments in a child.
            unsafe {
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                    || deny::install().is_err()
                {
                    libc::_exit(10);
                }
                if libc::unshare(libc::CLONE_NEWUSER) != -1 || errno() != libc::EPERM {
                    bad |= 1;
                }
                let mut params = [0u8; 120];
                if libc::syscall(libc::SYS_io_uring_setup, 1, params.as_mut_ptr()) != -1
                    || errno() != libc::ENOSYS
                {
                    bad |= 2;
                }
                if libc::syscall(libc::SYS_keyctl, 0, -3, 0) != -1 || errno() != libc::EPERM {
                    bad |= 4;
                }
                match libc::fork() {
                    0 => libc::_exit(0),
                    child if child > 0 => {
                        if sys::wait_for(child) != 0 {
                            bad |= 8;
                        }
                    }
                    _ => bad |= 8,
                }
                #[cfg(target_arch = "x86_64")]
                if libc::syscall(0x4000_0000 | libc::SYS_getpid) != -1 || errno() != libc::EPERM {
                    bad |= 16;
                }
                // TIOCSTI on the child's own controlling pty: EPERM (else
                // success, or EIO under `legacy_tiocsti=0`).
                let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
                let master = libc::open(c"/dev/ptmx".as_ptr(), flags);
                let unlock: libc::c_int = 0;
                let slave = if master < 0 || libc::ioctl(master, libc::TIOCSPTLCK, &unlock) != 0 {
                    -1
                } else {
                    libc::ioctl(master, libc::TIOCGPTPEER, flags)
                };
                let mut termios: libc::termios = std::mem::zeroed();
                if slave < 0
                    || libc::setsid() < 0
                    || libc::ioctl(slave, libc::TIOCSCTTY, 0) != 0
                    || libc::ioctl(slave, libc::TCGETS, &mut termios) != 0
                {
                    bad |= 32;
                }
                let byte = b'x';
                if libc::ioctl(slave, libc::TIOCSTI, &byte) != -1 || errno() != libc::EPERM {
                    bad |= 64;
                }
                let mut sub = [0u8; 2];
                if libc::ioctl(slave, libc::TIOCLINUX, sub.as_mut_ptr()) != -1
                    || errno() != libc::EPERM
                {
                    bad |= 128;
                }
                libc::_exit(bad);
            }
        }
        assert_eq!(sys::wait_for(pid), 0);
    }
}
