//! Internal managed entry. Unlike `run`, it has no shell socket or holder
//! process. The one worker can start only after a private, per-run release.
mod filesystem;
#[allow(dead_code)] // The host shares this codec and uses the encoder.
mod frame;
mod groups;
mod security;
mod view;

use super::{net, sys};
use iii_supervisor::sealed_gate::GuestGate;
use std::collections::HashSet;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::{fs::MetadataExt, net::UnixStream};
use std::process::Command;

fn unsupported(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, s)
}
fn step<T>(r: sys::Res<T>) -> io::Result<T> {
    r.map_err(|e| io::Error::other(e.to_string()))
}

/// The private FUSE stages A mounts for the guest: at most one `folders`
/// stage and one `files` stage. No host file or folder descriptor is ever an
/// input: grants reach the guest only through these. Counts only: each
/// entry's mode is in the gate plan.
#[derive(Clone, Debug, Default, PartialEq)]
struct View {
    /// Entries of the folders stage.
    folders: usize,
    /// Entries of the files stage.
    files: usize,
}
impl View {
    /// Zero, one or two words, in this order: `folders-v3:<K>`, then
    /// `exact-files-v4:<N>`, each count at least 1. Nothing else, nothing
    /// twice.
    fn parse(tail: &[String]) -> io::Result<Self> {
        let count = |word: Option<&String>, name: &str| -> Option<io::Result<usize>> {
            let text = word?.strip_prefix(name)?.strip_prefix(':')?;
            Some(
                text.parse::<usize>()
                    .ok()
                    .filter(|&n| n >= 1 && n.to_string() == text)
                    .ok_or_else(|| unsupported("invalid managed view count")),
            )
        };
        let mut view = Self::default();
        let mut words = tail.iter().peekable();
        if let Some(k) = count(words.peek().copied(), frame::FOLDERS_V3) {
            view.folders = k?;
            words.next();
        }
        if let Some(n) = count(words.peek().copied(), frame::EXACT_V4) {
            view.files = n?;
            words.next();
        }
        if words.next().is_some() {
            return Err(unsupported("invalid managed view"));
        }
        Ok(view)
    }
    fn is_empty(&self) -> bool {
        self.folders == 0 && self.files == 0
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
    let deferred = security::deferred_groups(&std::fs::read_to_string("/proc/self/status")?)?;
    verify_parent_signal()?;
    let parent_pid = unsafe { libc::getppid() };
    let before = ns()?;
    if let Some(gid) = deferred {
        groups::drop_extra(args.ctl, gid)?;
    }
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
    let stage = (!args.view.is_empty())
        .then(|| view::Stage::create(args.scratch, args.ctl, &args.view))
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
    // Again before the root setup (A made it non-dumpable first, and fork
    // keeps it): no host process attaches to PID 1 while it holds caps.
    step(sys::check(
        unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0) },
        "make init non-dumpable",
    ))?;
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
        view::Roots::default()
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
    // fd 1 is the boot owner's output pipe (launcher A's stdout): the
    // workload's stdout, and a copy for its stderr. fd 2 stays the trusted
    // lines' pipe, which the workload never gets.
    let output = io::stdout().as_fd().try_clone_to_owned()?;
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
        .stderr(std::process::Stdio::from(output));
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
    /// Extra groups are dropped after the entry rules and before the jail's
    /// own namespaces; `groups::drop_extra` ends with `verify_entry` unchanged.
    #[test]
    fn the_launcher_drops_extra_groups_before_its_namespaces() {
        let src = include_str!("mod.rs");
        let launch =
            &src[src.find("pub(super) fn launch").unwrap()..src.find("\nfn init(").unwrap()];
        let at = |step: &str| launch.find(step).unwrap_or_else(|| panic!("{step}"));
        // `?`: a failed drop stops the launcher; PID 1's `verify_drop` checks again.
        let drop =
            "if let Some(gid) = deferred {\n        groups::drop_extra(args.ctl, gid)?;\n    }";
        assert!(at("security::deferred_groups(") < at(drop));
        assert!(at(drop) < at("super::enter_namespaces()"));
        let init = &src[src.find("\nfn init(").unwrap()..];
        // PID 1 is non-dumpable again before any root setup.
        let first = |step: &str| init.find(step).unwrap_or_else(|| panic!("{step}"));
        for later in ["sethostname", "GuestGate::receive", "filesystem::build("] {
            assert!(first("libc::PR_SET_DUMPABLE, 0") < first(later), "{later}");
        }
        assert!(
            init.contains(
                "security::verify_drop(&std::fs::read_to_string(\"/proc/self/status\")?)?;"
            )
        );
    }
    #[test]
    fn managed_launcher_accepts_only_distinct_private_descriptors() {
        let mut args="0123456789abcdef0123456789abcdef 100.96.0.2,100.96.0.1,02:6d:73:00:00:02,1500 128 3 4 5 6 7 -".split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(Args::parse(&args).unwrap().view, View::default());
        assert_eq!(Args::parse(&args).unwrap().fds(), [3, 4, 5, 6, 7]);
        *args.last_mut().unwrap() = "8".into();
        assert_eq!(Args::parse(&args).unwrap().fds(), [3, 4, 5, 6, 7, 8]);
        *args.last_mut().unwrap() = "4".into();
        assert!(Args::parse(&args).is_err());
        *args.last_mut().unwrap() = "-".into();
        args.push("folders-v3:1".into());
        assert_eq!(Args::parse(&args).unwrap().view.folders, 1);
        args.push("8".into());
        assert!(Args::parse(&args).is_err());
    }
    #[test]
    fn the_view_is_one_folders_count_then_one_files_count() {
        let base = "0123456789abcdef0123456789abcdef 100.96.0.2,100.96.0.1,02:6d:73:00:00:02,1500 128 3 4 5 6 7 -";
        let parse = |tail: &str| {
            let args = format!("{base} {tail}")
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>();
            Args::parse(&args).map(|a| a.view)
        };
        let view = |folders, files| View { folders, files };
        assert_eq!(parse("").unwrap(), view(0, 0));
        assert_eq!(parse("folders-v3:1").unwrap(), view(1, 0));
        assert_eq!(parse("exact-files-v4:1").unwrap(), view(0, 1));
        assert_eq!(parse("folders-v3:2 exact-files-v4:2").unwrap(), view(2, 2));
        // No cap: the counts of a plan of 50 000 files and 300 folders.
        assert_eq!(
            parse(&frame::view_args(300, 50_000).join(" ")).unwrap(),
            view(300, 50_000)
        );
        for tail in [
            // The order, each word once, nothing else.
            "exact-files-v4:1 folders-v3:1",
            "folders-v3:1 folders-v3:1",
            "exact-files-v4:1 exact-files-v4:1",
            "folders-v3:1 exact-files-v4:1 8",
            "8",
            // A count: at least 1, plain decimal, no modes.
            "folders-v3:0",
            "folders-v3:01",
            "folders-v3:+1",
            "folders-v3:",
            "folders-v3",
            "folders-v3x:1",
            "exact-files-v4:0",
            "exact-files-v4:ro",
            "exact-files-v4:1,1",
            "exact-files-v4:99999999999999999999999",
            // The old words: modes in argv, one folder view, one stage per file.
            "folders-v2:1",
            "exact-files-v3:ro",
            "filtered-read-v1",
            "exact-files-v2:ro",
            "filtered-read-v1 exact-files-v4:1",
        ] {
            assert!(parse(tail).is_err(), "{tail}");
        }
    }
}
