//! Internal managed entry. Unlike `run`, it has no shell socket or holder
//! process. The one worker can start only after a private, per-run release.
mod filesystem;
#[allow(dead_code)] // The host shares this codec and uses the encoder.
mod frame;
mod security;
mod view;

use super::{net, sys};
use iii_supervisor::sealed_gate::GuestGate;
use std::collections::HashSet;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::{fs::MetadataExt, net::UnixStream};
use std::process::Command;

fn unsupported(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, s)
}
fn step<T>(r: sys::Res<T>) -> io::Result<T> {
    r.map_err(|e| io::Error::other(e.to_string()))
}

/// The private FUSE stages A mounts for the guest. No host file or folder
/// descriptor is ever an input: grants reach the guest only through these.
#[derive(Clone, Copy, Debug, PartialEq)]
enum View {
    None,
    /// The live folder view: one read-only directory.
    Filtered,
    /// `count` exact files (1 to 64), one stage each. Bit `i` of
    /// `writable` set: slot `i` is read-write.
    Files {
        count: usize,
        writable: u64,
    },
}
impl View {
    fn parse(tail: &[String]) -> io::Result<Self> {
        match tail {
            [] => Ok(Self::None),
            [v] if v == frame::FILTERED => Ok(Self::Filtered),
            [v] => v
                .strip_prefix(frame::EXACT)
                .and_then(|m| m.strip_prefix(':'))
                .and_then(frame::parse_exact_modes)
                .map(|modes| Self::files(&modes))
                .ok_or_else(|| unsupported("invalid managed view")),
            _ => Err(unsupported("invalid managed view")),
        }
    }
    /// `read_only` has 1 to 64 slots (`frame::parse_exact_modes`).
    fn files(read_only: &[bool]) -> Self {
        let writable = read_only
            .iter()
            .enumerate()
            .filter(|(_, ro)| !**ro)
            .fold(0u64, |w, (i, _)| {
                w | 1u64.checked_shl(i as u32).unwrap_or(0)
            });
        Self::Files {
            count: read_only.len(),
            writable,
        }
    }
    /// The mode of stage `i`: the folder view and every unset bit are read-only.
    fn read_only(self, i: usize) -> bool {
        match self {
            // Never a masked shift: a slot past 64 is read-only.
            Self::Files { writable, .. } => u32::try_from(i)
                .ok()
                .and_then(|i| writable.checked_shr(i))
                .is_none_or(|w| w & 1 == 0),
            _ => true,
        }
    }
}

struct Args {
    id: String,
    net: net::NetConfig,
    mib: u32,
    ctl: RawFd,
    gate: RawFd,
    data: RawFd,
    lower: RawFd,
    scratch: RawFd,
    workspace: Option<RawFd>,
    view: View,
}
impl Args {
    fn parse(args: &[String]) -> io::Result<Self> {
        let [
            id,
            net,
            mib,
            ctl,
            gate,
            data,
            lower,
            scratch,
            workspace,
            view @ ..,
        ] = args
        else {
            return Err(unsupported("invalid managed launcher arguments"));
        };
        if id.len() != 32
            || !id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(unsupported("invalid managed run identity"));
        }
        let mib = mib
            .parse::<u32>()
            .ok()
            .filter(|m| *m > 0)
            .ok_or_else(|| unsupported("invalid jail memory budget"))?;
        let net =
            net::NetConfig::parse(net).map_err(|_| unsupported("invalid managed TAP settings"))?;
        let mut used = HashSet::new();
        let mut fd = |s: &String| {
            s.parse::<RawFd>()
                .ok()
                .filter(|n| *n >= 3 && used.insert(*n))
                .ok_or_else(|| unsupported("invalid or repeated managed descriptor"))
        };
        Ok(Self {
            id: id.clone(),
            net,
            mib,
            ctl: fd(ctl)?,
            gate: fd(gate)?,
            data: fd(data)?,
            lower: fd(lower)?,
            scratch: fd(scratch)?,
            workspace: if workspace == "-" {
                None
            } else {
                Some(fd(workspace)?)
            },
            view: View::parse(view)?,
        })
    }
    fn fds(&self) -> Vec<RawFd> {
        let mut v = vec![self.ctl, self.gate, self.data, self.lower, self.scratch];
        v.extend(self.workspace);
        v
    }
}

fn ns() -> io::Result<Vec<(u64, u64)>> {
    ["user", "mnt", "net", "pid", "ipc", "uts", "cgroup"]
        .iter()
        .map(|name| {
            let m = std::fs::metadata(format!("/proc/self/ns/{name}"))?;
            Ok((m.dev(), m.ino()))
        })
        .collect()
}

fn verify_parent_signal() -> io::Result<()> {
    let mut sig: libc::c_int = 0;
    step(sys::check(
        unsafe { libc::prctl(libc::PR_GET_PDEATHSIG, &mut sig) },
        "read parent-death signal",
    ))?;
    if sig != libc::SIGKILL {
        return Err(unsupported("missing managed parent lifeline"));
    }
    Ok(())
}

pub(super) fn launch(args: &[String]) -> io::Result<i32> {
    if unsafe { libc::geteuid() } == 0
        || unsafe { libc::getuid() != libc::geteuid() || libc::getgid() != libc::getegid() }
    {
        return Err(unsupported(
            "managed launcher must run without host privilege",
        ));
    }
    let args = Args::parse(args)?;
    let mut keep = args.fds();
    for &fd in &keep {
        step(sys::cloexec(fd))?;
    }
    keep.extend([0, 1, 2]);
    step(sys::close_other_fds(&keep))?;
    security::verify_entry(&std::fs::read_to_string("/proc/self/status")?)?;
    verify_parent_signal()?;
    let parent_pid = unsafe { libc::getppid() };
    let before = ns()?;
    step(super::enter_namespaces())?;
    step(sys::check(
        unsafe { libc::unshare(libc::CLONE_NEWCGROUP) },
        "unshare(cgroup)",
    ))?;
    // A remains in the boot owner's PID namespace. Re-arm and corroborate
    // the parent after credential/namespace changes, before forking PID 1.
    step(sys::check(
        unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) },
        "retain launcher parent lifeline",
    ))?;
    if unsafe { libc::getppid() } != parent_pid {
        return Err(unsupported("boot owner disappeared during namespace setup"));
    }
    let tap = step(net::open_tap())?;
    step(net::configure(&args.net))?;
    sys::send_fd(args.ctl, frame::TAP, tap.as_raw_fd())?;
    drop(tap);
    let stage = (args.view != View::None)
        .then(|| view::Stage::create(args.scratch, args.ctl, args.view))
        .transpose()?;
    if stage.is_none() {
        unsafe { libc::close(args.ctl) };
    }
    // getppid() in a new PID namespace is zero for a parent outside it. A
    // pipe with exactly one writer in A closes even if A dies before prctl.
    let mut pipes = [0; 2];
    step(sys::check(
        unsafe { libc::pipe2(pipes.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) },
        "pipe2",
    ))?;
    let (read, write) = unsafe {
        (
            OwnedFd::from_raw_fd(pipes[0]),
            OwnedFd::from_raw_fd(pipes[1]),
        )
    };
    let pid = step(sys::check(unsafe { libc::fork() }, "fork managed PID 1"))?;
    if pid == 0 {
        drop(write);
        let code = match init(&args, &before, read, stage) {
            Ok(code) => code,
            Err(e) => {
                eprintln!("iii-jail: managed init: {e}");
                111
            }
        };
        unsafe { libc::_exit(code) }
    }
    drop(read);
    if let Some(stage) = stage {
        // PID 1 death drains every task in its PID namespace. Keep only the
        // private mount pins, completion channel and PID 1's parent lifeline.
        let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        if raw < 0 {
            return view::at("PID 1 pidfd", Err(io::Error::last_os_error()));
        }
        let pidfd = unsafe { OwnedFd::from_raw_fd(raw as RawFd) };
        view::at(
            "send PID 1",
            sys::send_fd(args.ctl, frame::INIT_PID, pidfd.as_raw_fd()),
        )?;
        drop(pidfd);
        let mut keep = vec![0, 1, 2, args.ctl, write.as_raw_fd()];
        keep.extend(stage.keep());
        step(sys::close_other_fds(&keep))?;
        let mut status = 0;
        loop {
            if unsafe { libc::waitpid(pid, &mut status, 0) } == pid {
                break;
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
        let code = sys::exit_code(status);
        view::at("remove stages", stage.remove())?;
        view::at("unmount receipt", sys::send_msg(args.ctl, frame::UNMOUNTED))?;
        return Ok(code);
    }
    // Parent holds no grant or channel while waiting on PID 1.
    step(sys::close_other_fds(&[0, 1, 2, write.as_raw_fd()]))?;
    Ok(sys::wait_for(pid))
}

fn init(
    args: &Args,
    before: &[(u64, u64)],
    parent: OwnedFd,
    stage: Option<view::Stage>,
) -> io::Result<i32> {
    step(sys::check(
        unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) },
        "bind PID 1 to launcher",
    ))?;
    let mut byte = 0u8;
    if unsafe { libc::read(parent.as_raw_fd(), (&mut byte as *mut u8).cast(), 1) } != -1
        || io::Error::last_os_error().kind() != io::ErrorKind::WouldBlock
    {
        return Err(unsupported("launcher disappeared before PID 1 setup"));
    }
    drop(parent);
    if unsafe { libc::getpid() } != 1 || ns()?.iter().zip(before).any(|(a, b)| a == b) {
        return Err(unsupported("managed PID 1 namespace verification failed"));
    }
    step(sys::check(
        unsafe { libc::sethostname(c"sealed-jail".as_ptr(), 11) },
        "sethostname",
    ))?;
    let views = if let Some(s) = stage {
        unsafe { libc::close(args.ctl) };
        s.enter_guest(args)?
    } else {
        view::Stage::prepare_dirs(args)?;
        Vec::new()
    };
    let gate_stream = unsafe { UnixStream::from_raw_fd(args.gate) };
    let mut data = unsafe { UnixStream::from_raw_fd(args.data) };
    let gate = GuestGate::receive(gate_stream, &args.id)?;
    filesystem::build(args, gate.mounts(), &views)?;
    drop(views);
    // All host object fds go away before any worker bytes arrive.
    step(sys::close_other_fds(&[0, 1, 2, args.gate, args.data]))?;
    step(super::drop_capabilities())?;
    step(sys::check(
        unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0) },
        "make init non-dumpable",
    ))?;
    verify_parent_signal()?;
    security::verify_drop(&std::fs::read_to_string("/proc/self/status")?)?;
    if unsafe { libc::prctl(libc::PR_GET_DUMPABLE) } != 0
        || std::path::Path::new("/proc/sys").try_exists()?
    {
        return Err(unsupported(
            "PID 1 must be non-dumpable and procfs must be PID-only",
        ));
    }
    security::install()?;
    let status = std::fs::read_to_string("/proc/self/status")?;
    if !status.lines().any(|line| {
        line.split_once(':')
            .is_some_and(|(k, v)| k == "Seccomp" && v.trim() == "2")
    }) {
        return Err(unsupported("PID 1 seccomp filter did not take effect"));
    }
    data.write_all(frame::ISOLATED)?;
    let work = frame::Work::read(&mut data)?;
    drop(data);
    std::env::set_current_dir(&work.cwd)?;
    let mut command = Command::new(&work.argv[0]);
    command
        .args(&work.argv[1..])
        .env_clear()
        .envs(work.env)
        .stderr(std::process::Stdio::null());
    // The ack acknowledges an exact release, never a worker-reported status.
    gate.installed_and_wait()?;
    let worker = command.spawn()?.id() as libc::pid_t;
    loop {
        let mut status = 0;
        let pid = unsafe { libc::waitpid(-1, &mut status, 0) };
        if pid == worker {
            return Ok(sys::exit_code(status));
        }
        if pid < 0 {
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                return Err(err);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn managed_launcher_accepts_only_distinct_private_descriptors() {
        let mut args="0123456789abcdef0123456789abcdef 100.96.0.2,100.96.0.1,02:6d:73:00:00:02,1500 128 3 4 5 6 7 -".split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(Args::parse(&args).unwrap().view, View::None);
        assert_eq!(Args::parse(&args).unwrap().fds(), [3, 4, 5, 6, 7]);
        *args.last_mut().unwrap() = "8".into();
        assert_eq!(Args::parse(&args).unwrap().fds(), [3, 4, 5, 6, 7, 8]);
        *args.last_mut().unwrap() = "4".into();
        assert!(Args::parse(&args).is_err());
        *args.last_mut().unwrap() = "-".into();
        args.push(frame::FILTERED.into());
        assert_eq!(Args::parse(&args).unwrap().view, View::Filtered);
        args.push("8".into());
        assert!(Args::parse(&args).is_err());
    }
    #[test]
    fn the_launcher_takes_no_host_file_and_one_to_64_exact_stages() {
        let base = "0123456789abcdef0123456789abcdef 100.96.0.2,100.96.0.1,02:6d:73:00:00:02,1500 128 3 4 5 6 7 -";
        let parse = |tail: &str| {
            let args = format!("{base} {tail}")
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>();
            Args::parse(&args).map(|a| a.view)
        };
        let files = |count, writable| View::Files { count, writable };
        assert_eq!(parse("exact-files-v2:ro").unwrap(), files(1, 0));
        assert_eq!(parse("exact-files-v2:rw").unwrap(), files(1, 1));
        assert_eq!(
            parse("exact-files-v2:ro,rw,ro,rw").unwrap(),
            files(4, 0b1010)
        );
        let all = vec!["rw"; 64].join(",");
        assert_eq!(
            parse(&format!("exact-files-v2:{all}")).unwrap(),
            files(64, u64::MAX)
        );
        let view = parse("exact-files-v2:rw,ro").unwrap();
        assert!(!view.read_only(0) && view.read_only(1));
        // A slot outside the 64 bits is read-only, never a wrapped one.
        let all = View::files(&[false; 64]);
        assert!(!all.read_only(63) && all.read_only(64) && all.read_only(usize::MAX));
        let many = vec!["ro"; 65].join(",");
        // A pinned host file descriptor is no longer a grant.
        for tail in [
            "8".to_owned(),
            "8 9".into(),
            "exact-read-v1:1".into(),
            "exact-files-v2".into(),
            "exact-files-v2:".into(),
            "exact-files-v2:1".into(),
            "exact-files-v2:ro,".into(),
            "exact-files-v2:ro,,rw".into(),
            "exact-files-v2:wo".into(),
            format!("exact-files-v2:{many}"),
            "exact-files-v2:ro exact-files-v2:ro".into(),
            "exact-files-v2:ro 8".into(),
            "filtered-read-v1 exact-files-v2:ro".into(),
        ] {
            assert!(parse(&tail).is_err(), "{tail}");
        }
    }
}
