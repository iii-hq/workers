use super::*;
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::{net::UnixStream, process::CommandExt},
    process::{Command, Stdio},
    thread,
};

/// Run the program as the kernel would, for the instructions `policy` emits.
fn decide(serves: Serves, arch: u32, nr: c_long, args: [u64; 6]) -> u32 {
    let p = policy(serves);
    let (mut pc, mut a) = (0, 0u32);
    loop {
        let i = p[pc];
        pc += 1;
        match i.code {
            0x20 => {
                a = match i.k {
                    0 => nr as u32,
                    4 => arch,
                    k @ 16..=63 if k % 8 == 0 => args[(k as usize - 16) / 8] as u32,
                    k @ 16..=63 if k % 8 == 4 => (args[(k as usize - 16) / 8] >> 32) as u32,
                    k => panic!("load {k}"),
                }
            }
            0x54 => a &= i.k,
            0x15 | 0x45 => {
                let hit = if i.code == 0x15 {
                    a == i.k
                } else {
                    a & i.k != 0
                };
                pc += if hit { i.jt } else { i.jf } as usize;
            }
            6 => return i.k,
            code => panic!("instruction {code:#x}"),
        }
    }
}
fn call(nr: c_long, args: [u64; 6]) -> u32 {
    decide(Serves::Folders, ARCH, nr, args)
}

#[test]
fn only_the_serving_calls_pass() {
    for &nr in PLAIN {
        assert_eq!(call(nr, [0; 6]), ALLOW, "{nr}");
    }
    for nr in [
        SYS_openat,
        SYS_openat2,
        SYS_open_tree,
        SYS_newfstatat,
        SYS_statx,
        SYS_mknodat,
        SYS_unlinkat,
        SYS_renameat2,
        SYS_symlinkat,
        SYS_ftruncate,
        SYS_fchmod,
        SYS_socket,
        SYS_socketpair,
        SYS_connect,
        SYS_bind,
        SYS_sendto,
        SYS_sendmsg,
        SYS_recvmsg,
        SYS_execve,
        SYS_execveat,
        SYS_clone,
        SYS_clone3,
        SYS_ptrace,
        SYS_mount,
        SYS_unshare,
        SYS_setns,
        SYS_ioctl,
        SYS_dup3,
        SYS_prctl,
        SYS_seccomp,
        SYS_landlock_create_ruleset,
        SYS_landlock_restrict_self,
        SYS_kill,
        SYS_tgkill,
        SYS_io_uring_setup,
        SYS_pidfd_open,
        SYS_pidfd_getfd,
        SYS_process_vm_writev,
        SYS_userfaultfd,
        SYS_bpf,
        SYS_perf_event_open,
        SYS_personality,
        SYS_pkey_mprotect,
        SYS_ppoll,
        SYS_futex_waitv,
        SYS_set_robust_list,
    ] {
        assert_eq!(call(nr, [0; 6]), DENY, "{nr}");
    }
    #[cfg(target_arch = "x86_64")]
    for nr in [
        SYS_open,
        SYS_fork,
        SYS_vfork,
        SYS_poll,
        SYS_read | 0x4000_0000,
    ] {
        assert_eq!(call(nr, [0; 6]), DENY, "{nr}");
    }
    // A foreign ABI never reaches the list.
    for serves in [Serves::Folders, Serves::Files] {
        assert_eq!(
            decide(serves, 0x4000_0003, SYS_read, [0; 6]),
            SECCOMP_RET_KILL_PROCESS
        );
    }
}

#[test]
fn exact_files_wait_on_held_lanes_and_have_no_endpoint() {
    let files = |nr: c_long, args: [u64; 6]| decide(Serves::Files, ARCH, nr, args);
    // The client and the device loop: plain IO on held descriptors, waits.
    for &nr in PLAIN.iter().chain(WAIT) {
        assert_eq!(files(nr, [0; 6]), ALLOW, "{nr}");
    }
    #[cfg(target_arch = "x86_64")]
    assert_eq!(files(SYS_poll, [0; 6]), ALLOW);
    // No issuer endpoint: none of its calls, on any descriptor.
    for fd in [0, 1, 3, 7] {
        let len = size_of::<timeval>() as u64;
        for name in [SO_RCVTIMEO, SO_SNDTIMEO] {
            let opt = [fd, SOL_SOCKET as u64, name as u64, 0, len, 0];
            assert_eq!(files(SYS_setsockopt, opt), DENY);
        }
        assert_eq!(files(SYS_shutdown, [fd, 2, 0, 0, 0, 0]), DENY);
        assert_eq!(files(SYS_recvfrom, [fd, 0, 9, 0, 0, 0]), DENY);
        let nosig = MSG_NOSIGNAL as u64;
        assert_eq!(files(SYS_sendto, [fd, 0, 9, nosig, 0, 0]), DENY);
    }
    assert_eq!(
        files(SYS_memfd_create, [0, MFD_CLOEXEC as u64, 0, 0, 0, 0]),
        DENY
    );
    // The same limits as the folder view for the rest.
    assert_eq!(files(SYS_fcntl, [3, F_GETFD as u64, 0, 0, 0, 0]), ALLOW);
    assert_eq!(files(SYS_fcntl, [3, F_SETFL as u64, 0, 0, 0, 0]), DENY);
    assert_eq!(files(SYS_mmap, [0, 4096, PROT_EXEC as u64, 0, 0, 0]), DENY);
    for nr in [
        SYS_openat,
        SYS_socket,
        SYS_clone,
        SYS_clone3,
        SYS_execve,
        SYS_futex_waitv,
    ] {
        assert_eq!(files(nr, [0; 6]), DENY, "{nr}");
    }
    let wake = FUTEX_WAKE | FUTEX_PRIVATE_FLAG;
    assert_eq!(files(SYS_futex, [0x1000, wake as u64, 1, 0, 0, 0]), ALLOW);
    assert_eq!(
        files(SYS_futex, [0x1000, FUTEX_LOCK_PI as u64, 1, 0, 0, 0]),
        DENY
    );
}

#[test]
fn the_folders_stream_is_plain_frames_on_fd_3_only() {
    let len = size_of::<timeval>() as u64;
    // No socket option at all: `TreeViewFs` has no deadline.
    for name in [
        SO_RCVTIMEO,
        SO_SNDTIMEO,
        SO_SNDBUF,
        SO_PASSCRED,
        SO_ATTACH_FILTER,
    ] {
        let opt = [3, SOL_SOCKET as u64, name as u64, 0, len, 0];
        assert_eq!(call(SYS_setsockopt, opt), DENY, "{name}");
    }
    assert_eq!(call(SYS_shutdown, [3, 2, 0, 0, 0, 0]), ALLOW);
    assert_eq!(call(SYS_shutdown, [1, 2, 0, 0, 0, 0]), DENY);
    // Frames to and from the connected peer only: no other fd, flag or address.
    let nosig = MSG_NOSIGNAL as u64;
    assert_eq!(call(SYS_sendto, [3, 0, 9, nosig, 0, 0]), ALLOW);
    assert_eq!(call(SYS_sendto, [4, 0, 9, nosig, 0, 0]), DENY);
    assert_eq!(call(SYS_sendto, [1, 0, 9, nosig, 0, 0]), DENY);
    assert_eq!(call(SYS_sendto, [3, 0, 9, 0, 0, 0]), DENY);
    assert_eq!(call(SYS_sendto, [3, 0, 9, nosig, 1 << 32, 0]), DENY);
    assert_eq!(call(SYS_sendto, [3, 0, 9, nosig, 0x1000, 16]), DENY);
    assert_eq!(call(SYS_recvfrom, [3, 0, 9, 0, 0, 0]), ALLOW);
    assert_eq!(call(SYS_recvfrom, [0, 0, 9, 0, 0, 0]), DENY);
    assert_eq!(call(SYS_recvfrom, [3, 0, 9, MSG_PEEK as u64, 0, 0]), DENY);
    assert_eq!(call(SYS_recvfrom, [3, 0, 9, 0, 0x1000, 0]), DENY);
    assert_eq!(call(SYS_recvfrom, [3, 0, 9, 0, 0, 1 << 32]), DENY);
    for nr in [SYS_recvmsg, SYS_sendmsg, SYS_clone, SYS_clone3, SYS_ppoll] {
        assert_eq!(call(nr, [3, 0, 0, 0, 0, 0]), DENY, "{nr}");
    }
    // No reply copy: the vendored server always streams.
    let memfd = [0, MFD_CLOEXEC as u64, 0, 0, 0, 0];
    assert_eq!(call(SYS_memfd_create, memfd), DENY);
    // std's debug fd check, nothing else of fcntl.
    assert_eq!(call(SYS_fcntl, [3, F_GETFD as u64, 0, 0, 0, 0]), ALLOW);
    for cmd in [F_SETFD, F_DUPFD, F_DUPFD_CLOEXEC, F_SETFL, F_GETFL] {
        assert_eq!(call(SYS_fcntl, [3, cmd as u64, 0, 0, 0, 0]), DENY);
    }
}

#[test]
fn futex_is_wait_and_wake_only() {
    let futex = |op: c_int| call(SYS_futex, [0x1000, op as u32 as u64, 1, 0, 0, 0]);
    let flags = [
        0,
        FUTEX_PRIVATE_FLAG,
        FUTEX_CLOCK_REALTIME,
        FUTEX_PRIVATE_FLAG | FUTEX_CLOCK_REALTIME,
    ];
    for op in [FUTEX_WAIT, FUTEX_WAKE, FUTEX_WAIT_BITSET, FUTEX_WAKE_BITSET] {
        for flag in flags {
            assert_eq!(futex(op | flag), ALLOW, "{op} {flag}");
        }
        // No other flag rides on an allowed operation.
        for flag in [
            FUTEX_ROBUST_UNLOCK,
            FUTEX_ROBUST_LIST32,
            1 << 12,
            c_int::MIN,
        ] {
            assert_eq!(futex(op | flag), DENY, "{op} {flag}");
        }
    }
    for op in [
        FUTEX_FD,
        FUTEX_REQUEUE,
        FUTEX_CMP_REQUEUE,
        FUTEX_WAKE_OP,
        FUTEX_LOCK_PI,
        FUTEX_UNLOCK_PI,
        FUTEX_TRYLOCK_PI,
        FUTEX_WAIT_REQUEUE_PI,
        FUTEX_CMP_REQUEUE_PI,
        FUTEX_LOCK_PI2,
        14,
        0x7f,
    ] {
        for flag in flags {
            assert_eq!(futex(op | flag), DENY, "{op} {flag}");
        }
    }
}

#[test]
fn memory_is_never_executable() {
    for nr in [SYS_mmap, SYS_mprotect] {
        let prot = |p: c_int| call(nr, [0, 4096, p as u64, 0, 0, 0]);
        assert_eq!(prot(PROT_NONE), ALLOW);
        assert_eq!(prot(PROT_READ | PROT_WRITE), ALLOW);
        assert_eq!(prot(PROT_EXEC), DENY);
        assert_eq!(prot(PROT_READ | PROT_EXEC), DENY);
    }
}

#[test]
fn landlock_handles_every_right_of_the_abi() {
    let rights = |abi| {
        let (a, size) = ruleset(abi);
        (a.handled_access_fs, a.handled_access_net, a.scoped, size)
    };
    assert_eq!(rights(1), (0x1fff, 0, 0, 8));
    assert_eq!(rights(2), (0x3fff, 0, 0, 8));
    assert_eq!(rights(3), (0x7fff, 0, 0, 8));
    assert_eq!(rights(4), (0x7fff, 3, 0, 16));
    assert_eq!(rights(5), (0xffff, 3, 0, 16));
    assert_eq!(rights(6), (0xffff, 3, 3, 24));
    assert_eq!(rights(8), (0xffff, 3, 3, 24));
    assert_eq!(rights(9), (0x1ffff, 3, 3, 24));
    // An ABI newer than this code knows: the newest known rights.
    assert_eq!(rights(u32::MAX), (0x1ffff, 3, 3, 24));
}

#[test]
fn the_boot_owner_names_the_errno() {
    assert_eq!(probe_for(Ok(8)), Ok(None));
    assert_eq!(
        probe_for(Err(ENOSYS)),
        Ok(Some(
            "iii jail view: Landlock unavailable (ENOSYS); the syscall filter alone refuses paths"
                .to_owned()
        ))
    );
    for (errno, name) in [(EOPNOTSUPP, "(EOPNOTSUPP)"), (EPERM, "(EPERM)")] {
        assert!(probe_for(Err(errno)).unwrap().unwrap().contains(name));
    }
    // Any other failure stops the start, visibly.
    let line = probe_for(Err(EINVAL)).unwrap_err();
    assert!(
        line.starts_with("iii jail view: Landlock query failed: "),
        "{line}"
    );
    assert!(line.contains("(os error 22)"), "{line}");
}

const PROCESS: &str = "cli::sealed_jail::confine::tests::confined_process";
const PROCESS_ENV: &str = "III_TEST_CONFINED_VIEW";

/// The child side of the tests below: a fresh process confined as
/// `__jail-view` confines itself. It writes its findings as the last line
/// of stdout (past libtest's capture).
#[test]
fn confined_process() {
    let Some(mode) = std::env::var_os(PROCESS_ENV) else {
        return;
    };
    let errno = |r: io::Result<File>| r.err().and_then(|e| e.raw_os_error());
    let mode = mode.to_str().unwrap_or_default();
    // `<mode>:<errno>`: under an outer filter (a container runtime, a service
    // manager) that fails the Landlock version query with that errno.
    let mode = match mode.split_once(':') {
        Some((mode, outer)) => {
            outer_filter(outer.parse().unwrap());
            mode
        }
        None => mode,
    };
    let code = match mode {
        // Landlock alone: a held file stays readable, no new path opens.
        "landlock" => {
            let mut held = File::open("/proc/self/stat").unwrap();
            // SAFETY: plain prctl.
            assert_eq!(unsafe { prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) }, 0);
            let abi = landlock().unwrap();
            let mut text = String::new();
            held.read_to_string(&mut text).unwrap();
            report(&format!(
                "abi={abi:?} open={:?}",
                errno(File::open("/proc/self/status"))
            ));
            0
        }
        // What the boot owner probes, then what the view does about it.
        "probe" => {
            let probed = probe();
            let confined = landlock().map_err(|e| e.raw_os_error());
            report(&format!(
                "probe={probed:?} landlock={confined:?} open={:?}",
                errno(File::open("/proc/self/status"))
            ));
            0
        }
        // The view as `serve_folders` runs it: fd 3 the folder proxy's
        // stream (`FOLDERS_STREAM`), fd 4 the device (fd 1 is the report).
        "folders" => {
            // SAFETY: the parent set fd 3 and fd 4 for this process only.
            let (stream, device) = unsafe {
                (
                    UnixStream::from(OwnedFd::from_raw_fd(3)),
                    File::from(OwnedFd::from_raw_fd(4)),
                )
            };
            let served = super::super::filtered::folders(
                stream,
                &device,
                || restrict().map(drop),
                || filter(Serves::Folders),
            );
            report(&refusals(served));
            0
        }
        // The view as `serve_files` runs it: fd 0 the control lane, fd 3 the
        // one device, fd 4 the byte lane (fd 1 is the report). `files-rw`:
        // slot 1 is read-write (`files-rw-3`: slots 1 and 2); `files-1024`:
        // every 64th slot is.
        "files" | "files-rw" | "files-rw-3" | "files-1024" => {
            // The owner's hello states each slot's mode.
            let count = match mode {
                "files-1024" => 1024,
                "files-rw-3" => 3,
                _ => 2,
            };
            // SAFETY: the parent set these descriptors for this process only.
            let (control, device, data) = unsafe {
                (
                    UnixStream::from(OwnedFd::from_raw_fd(0)),
                    Ending(File::from(OwnedFd::from_raw_fd(3))),
                    UnixStream::from(OwnedFd::from_raw_fd(4)),
                )
            };
            let served = super::super::filtered::files(
                (control, data),
                FILES_GENERATION,
                &device,
                count,
                || confine(Serves::Files).map(drop),
            );
            report(&refusals(served));
            0
        }
        _ => 2,
    };
    std::process::exit(code);
}

/// A SOCK_SEQPACKET device whose end of file reads as the kernel's ENODEV.
struct Ending(File);
impl iii_filesystem::fuse_dev::Device for Ending {
    fn receive(&self, request: &mut [u8]) -> io::Result<usize> {
        match (&self.0).read(request)? {
            0 => Err(io::Error::from_raw_os_error(ENODEV)),
            n => Ok(n),
        }
    }
    fn reply(&self, reply: &[u8]) -> io::Result<usize> {
        (&self.0).write(reply)
    }
}
impl std::os::fd::AsRawFd for Ending {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}
const FILES_GENERATION: [u8; 32] = [7; 32];

/// A served view, still confined: every authority beyond serving is refused.
fn refusals(served: io::Result<()>) -> String {
    let errno = |r: io::Result<File>| r.err().and_then(|e| e.raw_os_error());
    let mut out = Vec::new();
    out.push(format!("served={:?}", served.map_err(|e| e.kind())));
    out.push(format!("open={:?}", errno(File::open("/proc/self/status"))));
    let socket = unsafe { socket(AF_UNIX, SOCK_STREAM, 0) };
    out.push(format!(
        "socket={socket}/{:?}",
        io::Error::last_os_error().raw_os_error()
    ));
    let map = unsafe {
        mmap(
            std::ptr::null_mut(),
            4096,
            PROT_READ | PROT_EXEC,
            MAP_PRIVATE | MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    out.push(format!(
        "exec-map={}/{:?}",
        map == MAP_FAILED,
        io::Error::last_os_error().raw_os_error()
    ));
    let pid = unsafe { syscall(SYS_clone, SIGCHLD, 0, 0, 0, 0) };
    out.push(format!(
        "clone={pid}/{:?}",
        io::Error::last_os_error().raw_os_error()
    ));
    // No deadline on any socket: the stream needs none.
    let timeout = timeval {
        tv_sec: 1,
        tv_usec: 0,
    };
    let set = unsafe {
        setsockopt(
            1,
            SOL_SOCKET,
            SO_RCVTIMEO,
            (&raw const timeout).cast(),
            size_of::<timeval>() as u32,
        )
    };
    out.push(format!(
        "deadline={set}/{:?}",
        io::Error::last_os_error().raw_os_error()
    ));
    out.join(" ")
}

/// Fail `landlock_create_ruleset` with `errno`, allow the rest.
fn outer_filter(errno: i32) {
    let mut code = [
        load(0),
        eq(SYS_landlock_create_ruleset as u32, 0, 1),
        ret(SECCOMP_RET_ERRNO | errno as u32),
        ret(ALLOW),
    ];
    let prog = sock_fprog {
        len: code.len() as u16,
        filter: code.as_mut_ptr(),
    };
    // SAFETY: plain prctl, then the kernel copies the program.
    unsafe {
        assert_eq!(prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0), 0);
        assert_eq!(syscall(SYS_seccomp, SECCOMP_SET_MODE_FILTER, 0, &prog), 0);
    }
}

fn report(line: &str) {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}").unwrap();
    out.flush().unwrap();
}

/// This test binary in `mode`: fd 0 the endpoint, fd 3 the device.
fn spawn(mode: &str, endpoint: Option<UnixStream>, device: Option<File>) -> std::process::Child {
    spawn_with(
        mode,
        endpoint,
        device.into_iter().map(OwnedFd::from).collect(),
    )
}
/// This test binary in `mode`: fd 0 `stdin`, then `fds` at 3, 4 and on.
fn spawn_with(mode: &str, stdin: Option<UnixStream>, fds: Vec<OwnedFd>) -> std::process::Child {
    use std::os::fd::AsRawFd;
    let mut cmd = Command::new("/proc/self/exe");
    cmd.args(["--exact", PROCESS, "--test-threads=1", "-q"])
        .env_clear()
        .env(PROCESS_ENV, mode)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    cmd.stdin(stdin.map_or_else(Stdio::null, |e| Stdio::from(OwnedFd::from(e))));
    let raw: Vec<RawFd> = fds.iter().map(AsRawFd::as_raw_fd).collect();
    // SAFETY: fd calls only, between fork and exec; `fds` outlive spawn.
    unsafe {
        cmd.pre_exec(move || {
            let mut high = [0; 8];
            for (i, &fd) in raw.iter().enumerate() {
                high[i] = fcntl(fd, F_DUPFD_CLOEXEC, 3 + raw.len() as c_int);
                if high[i] < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            for (i, &fd) in high[..raw.len()].iter().enumerate() {
                if dup2(fd, 3 + i as c_int) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let child = cmd.spawn().unwrap();
    drop(fds);
    child
}
/// The child's last line, after a successful exit.
fn finish(child: std::process::Child) -> String {
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    text.lines().last().unwrap_or_default().to_owned()
}
fn child(mode: &str, endpoint: Option<UnixStream>, device: Option<File>) -> String {
    finish(spawn(mode, endpoint, device))
}

#[test]
fn an_outer_filter_skips_landlock_or_stops_the_start() {
    for (errno, name) in [(ENOSYS, "ENOSYS"), (EPERM, "EPERM")] {
        // Landlock is skipped with the notice; the path opens, as no
        // syscall filter is installed in this mode.
        assert_eq!(
            child(&format!("probe:{errno}"), None, None),
            format!(
                "probe=Ok(Some({:?})) landlock=Ok(None) open=None",
                skipped(name)
            )
        );
    }
    assert_eq!(
        child(&format!("probe:{EINVAL}"), None, None),
        format!(
            "probe=Err({:?}) landlock=Err(Some({EINVAL})) open=None",
            refused(EINVAL)
        )
    );
}

#[test]
fn landlock_keeps_held_files_and_opens_no_path() {
    let line = child("landlock", None, None);
    // A kernel without Landlock reports no ABI and still opens the path.
    let expected = if line.starts_with("abi=None") {
        "open=None"
    } else {
        "open=Some(13)"
    };
    assert!(line.trim_end().ends_with(expected), "{line}");
}

/// The kernel side of a SOCK_SEQPACKET device: raw FUSE 7.27 frames.
struct Kernel {
    dev: File,
    unique: u64,
}
impl Kernel {
    fn call(&mut self, opcode: u32, node: u64, body: &[u8]) -> (i32, Vec<u8>) {
        self.unique += 1;
        let mut message = Vec::with_capacity(40 + body.len());
        message.extend((40 + body.len() as u32).to_le_bytes());
        message.extend(opcode.to_le_bytes());
        message.extend(self.unique.to_le_bytes());
        message.extend(node.to_le_bytes());
        message.extend([1000u32, 1000, 1, 0].iter().flat_map(|v| v.to_le_bytes()));
        message.extend(body);
        assert_eq!((&self.dev).write(&message).unwrap(), message.len());
        let mut reply = vec![0; 1 << 16];
        let n = (&self.dev).read(&mut reply).unwrap();
        let len = u32::from_le_bytes(reply[..4].try_into().unwrap()) as usize;
        let error = i32::from_le_bytes(reply[4..8].try_into().unwrap());
        let unique = u64::from_le_bytes(reply[8..16].try_into().unwrap());
        assert_eq!((len, unique), (n, self.unique));
        (error, reply[16..n].to_vec())
    }
    fn ok(&mut self, opcode: u32, node: u64, body: &[u8]) -> Vec<u8> {
        let (error, payload) = self.call(opcode, node, body);
        assert_eq!(error, 0, "opcode {opcode}");
        payload
    }
}
fn word(payload: &[u8]) -> u64 {
    u64::from_le_bytes(payload[..8].try_into().unwrap())
}
fn read_in(fh: u64, size: u32) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(fh.to_le_bytes());
    body.extend(0u64.to_le_bytes());
    body.extend(size.to_le_bytes());
    body.extend([0u8; 20]);
    body
}

/// A read-only folder `0` holding `note` ("hello"), served by the
/// in-process folder proxy: `(dir, view stream, manager, server)`. Modes a
/// non-root kernel caller may read under `default_permissions`.
fn note_proxy() -> (
    tempfile::TempDir,
    UnixStream,
    UnixStream,
    thread::JoinHandle<io::Result<()>>,
) {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.path().join("note"), b"hello").unwrap();
    std::fs::set_permissions(
        dir.path().join("note"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let (stream, manager, served) = crate::folder_proxy::test_proxy(&[(dir.path(), true)]);
    (dir, stream, manager, served)
}

/// The view in `mode` serves a SOCK_SEQPACKET device; its last line.
fn serve_seqpacket(mode: &str) -> String {
    let mode = mode.to_owned();
    let (_dir, stream, _manager, served) = note_proxy();
    let (mut kernel, device) = seqpacket();
    let view =
        thread::spawn(move || finish(spawn_with(&mode, None, vec![stream.into(), device.into()])));

    let init: Vec<u8> = [7u32, 27, 128 * 1024, 0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let out = kernel.ok(26, 0, &init); // INIT
    assert_eq!(&out[..8], &[7, 0, 0, 0, 27, 0, 0, 0]);
    let root = word(&kernel.ok(1, 1, b"0\0")); // LOOKUP folder 0 in TOP
    assert_eq!(kernel.call(1, 1, b"1\0").0, -ENOENT);
    assert_eq!(kernel.call(27, 1, &[0; 8]).0, -EACCES); // TOP lists nothing
    let note = word(&kernel.ok(1, root, b"note\0"));
    assert_eq!(kernel.call(1, root, b"absent\0").0, -ENOENT);
    kernel.ok(3, note, &[0; 16]); // GETATTR
    let fh = word(&kernel.ok(14, note, &[0; 8])); // OPEN, O_RDONLY
    assert_eq!(kernel.ok(15, note, &read_in(fh, 4096)), b"hello"); // READ
    kernel.ok(18, note, &[fh.to_le_bytes().as_slice(), &[0; 16]].concat()); // RELEASE
    let write = (O_WRONLY as u32).to_le_bytes();
    assert_eq!(
        kernel.call(14, note, &[&write[..], &[0; 4]].concat()).0,
        -EROFS
    );
    let dir = word(&kernel.ok(27, root, &[0; 8])); // OPENDIR
    let listing = kernel.ok(28, root, &read_in(dir, 4096)); // READDIR
    assert!(listing.windows(4).any(|w| w == b"note"));
    kernel.ok(29, root, &[dir.to_le_bytes().as_slice(), &[0; 16]].concat()); // RELEASEDIR
    kernel.ok(17, 1, &[]); // STATFS
    drop(kernel); // The child's next read ends the loop.

    let line = view.join().unwrap();
    // The view's end closed the stream: the proxy drained.
    served.join().unwrap().unwrap();
    line.trim_end().to_owned()
}
/// The last line of a view that served until the device closed.
fn refused_all_else() -> String {
    let eperm = EPERM;
    format!(
        "served=Err(InvalidData) open=Some({eperm}) socket=-1/Some({eperm}) \
         exec-map=true/Some({eperm}) clone=-1/Some({eperm}) deadline=-1/Some({eperm})"
    )
}

#[test]
fn the_confined_view_serves_and_holds_no_other_authority() {
    assert_eq!(serve_seqpacket("folders"), refused_all_else());
}

/// Without Landlock the view still serves, and the filter alone refuses
/// the path and everything else.
#[test]
fn the_view_without_landlock_serves_on_the_filter_alone() {
    assert_eq!(
        serve_seqpacket(&format!("folders:{ENOSYS}")),
        refused_all_else()
    );
}

/// The kernel's own FUSE mount, served by the confined view from the
/// folder proxy. Needs /dev/fuse and fusermount3: run with `--ignored`.
#[test]
#[ignore]
fn the_confined_view_serves_a_kernel_mount() {
    let (_dir, stream, _manager, served) = note_proxy();
    let mnt_dir = tempfile::tempdir().unwrap();
    // After `mnt_dir`: a failed assertion stops the view and unmounts first.
    let (mut mounted, device) = crate::cli::test_support::FuseMount::new(
        mnt_dir.path(),
        "ro,nosuid,nodev,noexec,default_permissions",
    );
    mounted.serve(spawn_with(
        "folders",
        None,
        vec![stream.into(), device.into()],
    ));

    let mnt = mnt_dir.path();
    // TOP is lookup only.
    let top = std::fs::read_dir(mnt).err().and_then(|e| e.raw_os_error());
    assert_eq!(top, Some(EACCES));
    let listed: Vec<_> = std::fs::read_dir(mnt.join("0"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(listed, ["note"]);
    let path = mnt.join("0/note");
    assert_eq!(std::fs::read(&path).unwrap(), b"hello");
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 5);
    assert!(std::fs::metadata(mnt.join("0/absent")).is_err());
    assert!(std::fs::metadata(mnt.join("1")).is_err());
    let write = std::fs::OpenOptions::new().write(true).open(&path);
    assert_eq!(write.err().and_then(|e| e.raw_os_error()), Some(EROFS));
    let mut st = std::mem::MaybeUninit::<statfs>::uninit();
    let c = std::ffi::CString::new(mnt.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: valid C path and writable output, read only on success.
    assert_eq!(unsafe { statfs(c.as_ptr(), st.as_mut_ptr()) }, 0);
    // SAFETY: statfs succeeded.
    assert_eq!(unsafe { st.assume_init() }.f_type, 0x65735546);

    mounted.unmount();
    // Unmount ends the connection with ENODEV: the only clean end.
    let line = finish(mounted.server());
    served.join().unwrap().unwrap();
    let eperm = EPERM;
    assert_eq!(
        line,
        format!(
            "served=Ok(()) open=Some({eperm}) socket=-1/Some({eperm}) \
             exec-map=true/Some({eperm}) clone=-1/Some({eperm}) deadline=-1/Some({eperm})"
        )
    );
}

fn seqpacket() -> (Kernel, File) {
    let mut fds = [0; 2];
    // SAFETY: socketpair writes two fresh descriptors.
    assert_eq!(
        unsafe { socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, fds.as_mut_ptr()) },
        0
    );
    // SAFETY: socketpair transferred both descriptors to us.
    let (kernel, device) = unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) };
    (
        Kernel {
            dev: kernel,
            unique: 0,
        },
        device,
    )
}

/// Two read-only exact files, served by the confined view as `serve_files`
/// runs it, as a kernel sees them: one device, its root lists nothing and
/// looks up only the canonical names `0` and `1` (inodes 2 and 3). Nothing
/// may be cached (zero entry and attribute timeouts, direct IO only): each
/// read must reach the owner's held object, which the R7 jail lane checks
/// with a live host write.
#[test]
fn the_confined_view_serves_exact_files_uncached_and_read_only() {
    use crate::sealed::exact_file::Owner;
    use std::os::unix::fs::FileExt;
    let files = [&b"first a"[..], b"first b"].map(|bytes| {
        let file = tempfile::tempfile().unwrap();
        file.write_all_at(bytes, 0).unwrap();
        file
    });
    let slots = files
        .iter()
        .map(|f| (f.try_clone().unwrap(), iii_filesystem::GrantMode::ReadOnly))
        .collect();
    let (owner, (control, data)) = Owner::new(FILES_GENERATION, slots).unwrap();
    let (mut kernel, device) = seqpacket();
    let view = spawn_with("files", Some(control), vec![device.into(), data.into()]);

    let init: Vec<u8> = [7u32, 27, 128 * 1024, 0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    kernel.ok(26, 0, &init); // INIT
    for name in [&b"file\0"[..], b"2\0", b"00\0", b"-1\0", b"\0"] {
        assert_eq!(kernel.call(1, 1, name).0, -ENOENT, "{name:?}");
    }
    let attr = kernel.ok(3, 1, &[0; 16]); // GETATTR of the root
    let mode = u32::from_le_bytes(attr[76..80].try_into().unwrap());
    assert_eq!(mode, S_IFDIR | 0o555);
    assert_eq!(kernel.call(27, 1, &[0; 8]).0, -EOPNOTSUPP); // OPENDIR
    for (index, (file, original)) in files.iter().zip(["first a", "first b"]).enumerate() {
        let node = index as u64 + 2;
        let entry = kernel.ok(1, 1, format!("{index}\0").as_bytes()); // LOOKUP
        assert_eq!(word(&entry), node);
        // entry_valid, attr_valid and their nanoseconds: no caching.
        assert_eq!(&entry[16..40], &[0; 24]);
        // Nothing under an entry.
        assert_eq!(kernel.call(1, node, b"0\0").0, -ENOENT);
        let attr = kernel.ok(3, node, &[0; 16]); // GETATTR
        assert_eq!(&attr[..12], &[0; 12]);
        let mode = u32::from_le_bytes(attr[76..80].try_into().unwrap());
        assert_eq!(mode, S_IFREG | 0o444);
        let open = kernel.ok(14, node, &[0; 8]); // OPEN, O_RDONLY
        // FOPEN_DIRECT_IO alone: no KEEP_CACHE, no CACHE_DIR.
        assert_eq!(u32::from_le_bytes(open[8..12].try_into().unwrap()), 1);
        let fh = word(&open);
        assert_eq!(kernel.ok(15, node, &read_in(fh, 4096)), original.as_bytes());
        // The host changes the granted object: the same handle reads it.
        file.write_all_at(b"second", 0).unwrap();
        assert_eq!(
            kernel.ok(15, node, &read_in(fh, 4096)),
            format!("second{}", &original[6..]).as_bytes()
        );
        kernel.ok(18, node, &[fh.to_le_bytes().as_slice(), &[0; 16]].concat()); // RELEASE
        for flags in [O_WRONLY, O_RDWR, O_RDONLY | O_TRUNC] {
            let open = [(flags as u32).to_le_bytes(), [0; 4]].concat();
            assert_eq!(kernel.call(14, node, &open).0, -EROFS, "{flags:#x}");
        }
    }
    drop(kernel); // The device ends; the view ends with it.

    let eperm = EPERM;
    assert_eq!(
        finish(view).trim_end(),
        format!(
            "served=Ok(()) open=Some({eperm}) socket=-1/Some({eperm}) \
             exec-map=true/Some({eperm}) clone=-1/Some({eperm}) deadline=-1/Some({eperm})"
        )
    );
    // The host files are as the host left them.
    for (file, original) in files.iter().zip(["first a", "first b"]) {
        let mut text = String::new();
        (&*file).read_to_string(&mut text).unwrap();
        assert_eq!(text, format!("second{}", &original[6..]));
    }
    owner.drain().unwrap();
}

/// A read-only and a read-write exact file, served by the confined view as
/// a kernel sees them. The write reaches the owner's held object under the
/// real filter; the view offers nothing beyond positional reads and writes
/// and a truncate: no other setattr (mode, times), no allocation, no append
/// or truncate open, no cached write. The owner clears the host's set-ID bits.
#[test]
fn the_confined_view_serves_a_read_write_exact_file_and_nothing_more() {
    use crate::sealed::exact_file::Owner;
    use iii_filesystem::GrantMode::{ReadOnly, ReadWrite};
    use std::os::unix::fs::{FileExt, MetadataExt, PermissionsExt};
    let files = [&b"first a"[..], b"first b"].map(|bytes| {
        let file = tempfile::tempfile().unwrap();
        file.write_all_at(bytes, 0).unwrap();
        file
    });
    files[1]
        .set_permissions(std::fs::Permissions::from_mode(0o6755))
        .unwrap();
    let slots = [ReadOnly, ReadWrite]
        .into_iter()
        .zip(&files)
        .map(|(mode, f)| (f.try_clone().unwrap(), mode))
        .collect();
    let (owner, (control, data)) = Owner::new(FILES_GENERATION, slots).unwrap();
    let (mut kernel, device) = seqpacket();
    let view = spawn_with("files-rw", Some(control), vec![device.into(), data.into()]);
    let init: Vec<u8> = [7u32, 27, 128 * 1024, 0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    kernel.ok(26, 0, &init); // INIT
    let open = |flags: i32| [(flags as u32).to_le_bytes(), [0; 4]].concat();
    let write_in = |fh: u64, offset: u64, flags: u32, bytes: &[u8]| {
        let mut body = Vec::new();
        body.extend(fh.to_le_bytes());
        body.extend(offset.to_le_bytes());
        body.extend((bytes.len() as u32).to_le_bytes());
        body.extend(flags.to_le_bytes()); // write_flags
        body.extend([0u8; 16]); // lock_owner, flags, padding
        body.extend(bytes);
        body
    };
    // Entry 0 stays read-only on the writable device.
    assert_eq!(word(&kernel.ok(1, 1, b"0\0")), 2);
    assert_eq!(kernel.call(14, 2, &open(O_RDWR)).0, -EROFS);
    let attr = kernel.ok(3, 2, &[0; 16]);
    assert_eq!(
        u32::from_le_bytes(attr[76..80].try_into().unwrap()),
        S_IFREG | 0o444
    );
    // Entry 1: read-write, nothing cached.
    let entry = kernel.ok(1, 1, b"1\0"); // LOOKUP
    assert_eq!(word(&entry), 3);
    assert_eq!(&entry[16..40], &[0; 24]);
    let attr = kernel.ok(3, 3, &[0; 16]); // GETATTR
    assert_eq!(&attr[..12], &[0; 12]);
    assert_eq!(
        u32::from_le_bytes(attr[76..80].try_into().unwrap()),
        S_IFREG | 0o666
    );
    let opened = kernel.ok(14, 3, &open(O_RDWR));
    assert_eq!(u32::from_le_bytes(opened[8..12].try_into().unwrap()), 1); // DIRECT_IO only
    let fh = word(&opened);
    // FUSE_WRITE_KILL_SUIDGID, as Linux sends it for a caller without CAP_FSETID.
    let written = kernel.ok(16, 3, &write_in(fh, 7, 4, b"-written"));
    assert_eq!(u32::from_le_bytes(written[..4].try_into().unwrap()), 8);
    assert_eq!(kernel.ok(15, 3, &read_in(fh, 4096)), b"first b-written");
    assert_eq!(files[1].metadata().unwrap().mode() & 0o7777, 0o755);
    // A cached (writeback) write is refused: every write is the caller's.
    assert_eq!(kernel.call(16, 3, &write_in(fh, 0, 1, b"x")).0, -EOPNOTSUPP);
    // SQLite's open, as the kernel sends it: O_NOFOLLOW arrives.
    let sqlite = kernel.ok(14, 3, &open(O_RDWR | O_NOFOLLOW | O_LARGEFILE));
    let read = kernel.ok(15, 3, &read_in(word(&sqlite), 4096));
    assert_eq!(read, b"first b-written");
    // No append or truncate open. This INIT offers no ATOMIC_O_TRUNC; a real
    // kernel negotiates it with this server and sends O_TRUNC in OPEN, which
    // the owner refuses here. `ftruncate` is a SETATTR (below).
    for flags in [O_RDWR | O_APPEND, O_WRONLY | O_APPEND, O_RDWR | O_TRUNC] {
        assert_eq!(
            kernel.call(14, 3, &open(flags)).0,
            -EOPNOTSUPP,
            "{flags:#x}"
        );
    }
    // SETATTR of the size: a truncate of the read-write entry only.
    let mut setattr = vec![0u8; 88];
    setattr[..4].copy_from_slice(&(1u32 << 3 | 1 << 6).to_le_bytes()); // FATTR_SIZE | FATTR_FH
    setattr[8..16].copy_from_slice(&fh.to_le_bytes());
    for size in [20u64, 15] {
        setattr[16..24].copy_from_slice(&size.to_le_bytes());
        let attr = kernel.ok(4, 3, &setattr);
        assert_eq!(word(&attr[24..]), size); // attr.size
        assert_eq!(files[1].metadata().unwrap().len(), size);
    }
    setattr[..4].copy_from_slice(&(1u32 << 3).to_le_bytes());
    assert_eq!(kernel.call(4, 2, &setattr).0, -EROFS);
    for flags in [0u32, 1] {
        let fsync = [&fh.to_le_bytes()[..], &flags.to_le_bytes(), &[0; 4]].concat();
        kernel.ok(20, 3, &fsync); // FSYNC, all and data only
    }
    // Mode or times, and FALLOCATE: not offered.
    setattr[..4].copy_from_slice(&1u32.to_le_bytes()); // FATTR_MODE
    assert_eq!(kernel.call(4, 3, &setattr).0, -ENOSYS);
    let fallocate = [
        fh.to_le_bytes(),
        0u64.to_le_bytes(),
        4096u64.to_le_bytes(),
        [0; 8],
    ]
    .concat();
    assert_eq!(kernel.call(43, 3, &fallocate).0, -ENOSYS);
    kernel.ok(18, 3, &[fh.to_le_bytes().as_slice(), &[0; 16]].concat()); // RELEASE
    drop(kernel);

    let eperm = EPERM;
    assert_eq!(
        finish(view).trim_end(),
        format!(
            "served=Ok(()) open=Some({eperm}) socket=-1/Some({eperm}) \
             exec-map=true/Some({eperm}) clone=-1/Some({eperm}) deadline=-1/Some({eperm})"
        )
    );
    let mut text = String::new();
    (&files[1]).read_to_string(&mut text).unwrap();
    assert_eq!(text, "first b-written");
    owner.drain().unwrap();
}

/// Two read-only exact files on one real kernel FUSE mount, served by the
/// confined view: the path-only root reopen of PID 1 (a read open is an
/// OPENDIR, which the export refuses), a held handle that reads the host's
/// later write, and no write. Needs /dev/fuse and fusermount3: run with
/// `--ignored`.
#[test]
#[ignore]
fn the_confined_view_serves_exact_files_on_kernel_mounts() {
    use crate::sealed::exact_file::Owner;
    use std::os::unix::fs::{FileExt, OpenOptionsExt, PermissionsExt};
    let files = [&b"first a"[..], b"first b"].map(|bytes| {
        let file = tempfile::tempfile().unwrap();
        file.write_all_at(bytes, 0).unwrap();
        file
    });
    let slots = files
        .iter()
        .map(|f| (f.try_clone().unwrap(), iii_filesystem::GrantMode::ReadOnly))
        .collect();
    let (owner, (control, data)) = Owner::new(FILES_GENERATION, slots).unwrap();
    let dir = tempfile::tempdir().unwrap();
    // After `dir`: a failed assertion stops the view and unmounts first.
    let options = "ro,nosuid,nodev,noexec,default_permissions";
    let (mut stage, device) = crate::cli::test_support::FuseMount::new(dir.path(), options);
    stage.serve(spawn_with(
        "files",
        Some(control),
        vec![device.into(), data.into()],
    ));

    let dir = dir.path();
    let opened = File::open(dir).err().and_then(|e| e.raw_os_error());
    assert_eq!(opened, Some(EOPNOTSUPP));
    let root = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_PATH | O_DIRECTORY)
        .open(dir)
        .unwrap();
    assert_eq!(
        root.metadata().unwrap().permissions().mode(),
        S_IFDIR | 0o555
    );
    // The launcher's mount check: fstatfs on the path-only root.
    let fd = std::os::fd::AsRawFd::as_raw_fd(&root);
    let (mut st, mut vfs) = (
        std::mem::MaybeUninit::<statfs>::uninit(),
        std::mem::MaybeUninit::<statvfs>::uninit(),
    );
    // SAFETY: a held descriptor and writable outputs, read only on success.
    assert_eq!(unsafe { fstatfs(fd, st.as_mut_ptr()) }, 0);
    assert_eq!(unsafe { fstatvfs(fd, vfs.as_mut_ptr()) }, 0);
    // SAFETY: both calls succeeded.
    let (st, vfs) = unsafe { (st.assume_init(), vfs.assume_init()) };
    let flags = ST_RDONLY | ST_NOSUID | ST_NODEV | ST_NOEXEC;
    assert_eq!((st.f_type, vfs.f_flag & flags), (0x65735546, flags));
    for name in ["file", "2", "00"] {
        let missing = std::fs::symlink_metadata(dir.join(name));
        assert_eq!(missing.err().and_then(|e| e.raw_os_error()), Some(ENOENT));
    }
    for (index, (file, original)) in files.iter().zip(["first a", "first b"]).enumerate() {
        let path = dir.join(index.to_string());
        assert_eq!(
            std::fs::symlink_metadata(&path)
                .unwrap()
                .permissions()
                .mode(),
            S_IFREG | 0o444
        );
        let held = File::open(&path).unwrap();
        let mut bytes = [0; 64];
        let n = held.read_at(&mut bytes, 0).unwrap();
        assert_eq!(&bytes[..n], original.as_bytes());
        file.write_all_at(b"second", 0).unwrap();
        let n = held.read_at(&mut bytes, 0).unwrap();
        assert_eq!(&bytes[..n], format!("second{}", &original[6..]).as_bytes());
        let write = std::fs::OpenOptions::new().write(true).open(&path);
        assert_eq!(write.err().and_then(|e| e.raw_os_error()), Some(EROFS));
    }
    drop(root);

    stage.unmount();
    // The unmount ends the connection with ENODEV; the view ends with it.
    let eperm = EPERM;
    assert_eq!(
        finish(stage.server()),
        format!(
            "served=Ok(()) open=Some({eperm}) socket=-1/Some({eperm}) \
             exec-map=true/Some({eperm}) clone=-1/Some({eperm}) deadline=-1/Some({eperm})"
        )
    );
    owner.drain().unwrap();
}

/// A read-only and a read-write exact file on one writable kernel FUSE
/// mount: the read-only entry is never opened for writing; a held handle
/// writes the owner's held object; the kernel refuses what the
/// export does not offer (mode, times, allocation, shared
/// writable mapping, append or truncate open). `fsync` returns the host
/// file's own answer. Needs /dev/fuse and fusermount3: run with `--ignored`.
#[test]
#[ignore]
fn the_confined_view_serves_a_read_write_exact_file_on_a_kernel_mount() {
    use crate::sealed::exact_file::Owner;
    use iii_filesystem::GrantMode::{ReadOnly, ReadWrite};
    use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    let files = [&b"first a"[..], b"first b"].map(|bytes| {
        let file = tempfile::tempfile().unwrap();
        file.write_all_at(bytes, 0).unwrap();
        file
    });
    files[1]
        .set_permissions(std::fs::Permissions::from_mode(0o6755))
        .unwrap();
    let mut slots: Vec<_> = [ReadOnly, ReadWrite]
        .into_iter()
        .zip(&files)
        .map(|(mode, f)| (f.try_clone().unwrap(), mode))
        .collect();
    // A regular file that the host cannot sync (EINVAL).
    let cannot_sync = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/proc/self/coredump_filter")
        .unwrap();
    slots.push((cannot_sync, ReadWrite));
    let (owner, (control, data)) = Owner::new(FILES_GENERATION, slots).unwrap();
    let dir = tempfile::tempdir().unwrap();
    // After `dir`: a failed assertion stops the view and unmounts first.
    let (mut stage, device) = crate::cli::test_support::FuseMount::new(
        dir.path(),
        "nosuid,nodev,noexec,default_permissions",
    );
    stage.serve(spawn_with(
        "files-rw-3",
        Some(control),
        vec![device.into(), data.into()],
    ));

    let dir = dir.path();
    let root = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_PATH | O_DIRECTORY)
        .open(dir)
        .unwrap();
    let mut vfs = std::mem::MaybeUninit::<statvfs>::uninit();
    // SAFETY: a held descriptor and a writable output, read only on success.
    assert_eq!(
        unsafe { fstatvfs(std::os::fd::AsRawFd::as_raw_fd(&root), vfs.as_mut_ptr()) },
        0
    );
    // SAFETY: fstatvfs succeeded.
    let flag = unsafe { vfs.assume_init() }.f_flag;
    let always = ST_NOSUID | ST_NODEV | ST_NOEXEC;
    assert_eq!(flag & (always | ST_RDONLY), always);
    // Entry 0 keeps its read-only mode on the writable mount.
    let read_only = dir.join("0");
    assert_eq!(
        std::fs::symlink_metadata(&read_only)
            .unwrap()
            .permissions()
            .mode(),
        S_IFREG | 0o444
    );
    let write = std::fs::OpenOptions::new().write(true).open(&read_only);
    let refused_open = write.err().and_then(|e| e.raw_os_error());
    assert!(
        matches!(refused_open, Some(EACCES | EROFS)),
        "{refused_open:?}"
    );
    let path = dir.join("1");
    assert_eq!(
        std::fs::symlink_metadata(&path)
            .unwrap()
            .permissions()
            .mode(),
        S_IFREG | 0o666
    );
    let held = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    assert_eq!(held.write_at(b"-written", 7).unwrap(), 8);
    let mut bytes = [0; 64];
    let n = held.read_at(&mut bytes, 0).unwrap();
    assert_eq!(&bytes[..n], b"first b-written");
    // Positional: the shared file offset never moves.
    let host = || {
        let mut bytes = [0; 64];
        let n = files[1].read_at(&mut bytes, 0).unwrap();
        let text = String::from_utf8(bytes[..n].to_vec()).unwrap();
        (text, files[1].metadata().unwrap().mode() & 0o7777)
    };
    assert_eq!(host(), ("first b-written".into(), 0o755));
    // Nothing beyond positional reads and writes reaches the host file. The
    // errors are those the R7 peer accepts (`beyond` in .github/r7-ci/peer.c).
    let refused = |r: io::Result<()>| {
        let e = r.err().and_then(|e| e.raw_os_error());
        assert!(
            matches!(
                e,
                Some(ENOSYS | EOPNOTSUPP | EPERM | EACCES | EROFS | ENODEV)
            ),
            "{e:?}"
        );
    };
    let fd = std::os::fd::AsRawFd::as_raw_fd(&held);
    // A truncate, by handle and by path, changes only the read-write file.
    held.set_len(20).unwrap();
    assert_eq!(files[1].metadata().unwrap().len(), 20);
    let by_path = |path: &std::path::Path, size| {
        let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: a live C string.
        match unsafe { truncate(path.as_ptr(), size) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    };
    by_path(&path, 15).unwrap();
    assert_eq!(host().0, "first b-written");
    refused(by_path(&read_only, 0));
    assert_eq!(files[0].metadata().unwrap().len(), 7);
    refused(held.set_permissions(std::fs::Permissions::from_mode(0o644)));
    let epoch = [timespec {
        tv_sec: 0,
        tv_nsec: 0,
    }; 2];
    // SAFETY: a held descriptor and two valid times.
    let touched = unsafe { futimens(fd, epoch.as_ptr()) };
    refused(if touched == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    });
    // SAFETY: plain calls on a held descriptor.
    assert_eq!(unsafe { fallocate(fd, 0, 0, 1 << 22) }, -1);
    assert_eq!(io::Error::last_os_error().raw_os_error(), Some(EOPNOTSUPP));
    // SAFETY: a shared writable mapping of a held descriptor; never used.
    let map = unsafe {
        mmap(
            std::ptr::null_mut(),
            4096,
            PROT_READ | PROT_WRITE,
            MAP_SHARED,
            fd,
            0,
        )
    };
    assert_eq!(map, MAP_FAILED);
    assert_eq!(io::Error::last_os_error().raw_os_error(), Some(ENODEV));
    for flags in [O_APPEND, O_TRUNC, O_SYNC, O_DSYNC, O_DIRECT] {
        let opened = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(flags)
            .open(&path);
        refused(opened.map(drop));
    }
    // Flags without effect on one regular file open both entries, in the
    // mode of each: the kernel keeps O_CREAT, O_NOCTTY and O_CLOEXEC, and
    // sends O_NOFOLLOW (SQLite sets it on every open) and O_NONBLOCK.
    for flags in [O_NOFOLLOW, O_NONBLOCK, O_NOCTTY | O_NOFOLLOW | O_NONBLOCK] {
        let mut opts = std::fs::OpenOptions::new();
        opts.read(true).custom_flags(flags);
        let read_only = opts.open(&read_only).unwrap();
        let n = read_only.read_at(&mut bytes, 0).unwrap();
        assert_eq!(&bytes[..n], b"first a", "{flags:#x}");
        let database = opts.write(true).create(true).open(&path).unwrap();
        let n = database.read_at(&mut bytes, 0).unwrap();
        assert_eq!(&bytes[..n], b"first b-written", "{flags:#x}");
    }
    // First the error: a kernel that got ENOSYS once sends no more FSYNC.
    let failing = std::fs::OpenOptions::new()
        .write(true)
        .open(dir.join("2"))
        .unwrap();
    for synced in [failing.sync_all(), failing.sync_data()] {
        assert_eq!(synced.unwrap_err().raw_os_error(), Some(EINVAL));
    }
    held.sync_all().unwrap();
    held.sync_data().unwrap();
    drop(failing);
    assert_eq!(host(), ("first b-written".into(), 0o755));
    drop((held, root));

    stage.unmount();
    let eperm = EPERM;
    assert_eq!(
        finish(stage.server()),
        format!(
            "served=Ok(()) open=Some({eperm}) socket=-1/Some({eperm}) \
             exec-map=true/Some({eperm}) clone=-1/Some({eperm}) deadline=-1/Some({eperm})"
        )
    );
    owner.drain().unwrap();
}

/// The many-files lane's shape on one real kernel FUSE mount: 1024 exact
/// files, read-write iff `i % 64 == 0`, each its own entry in its own mode.
/// The jail binds each entry; the R7 `many-files` lane runs those binds.
/// Needs /dev/fuse and fusermount3: run with `--ignored`.
#[test]
#[ignore]
fn the_confined_view_serves_1024_exact_files_on_one_kernel_mount() {
    use crate::sealed::exact_file::{Owner, reserve_descriptors};
    use iii_filesystem::GrantMode::{ReadOnly, ReadWrite};
    use std::os::unix::fs::{FileExt, PermissionsExt};
    reserve_descriptors(1024).unwrap();
    let writable = |i: usize| i.is_multiple_of(64);
    let files: Vec<File> = (0..1024)
        .map(|i| {
            let file = tempfile::tempfile().unwrap();
            file.write_all_at(format!("f{i}").as_bytes(), 0).unwrap();
            file
        })
        .collect();
    let slots = files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let mode = if writable(i) { ReadWrite } else { ReadOnly };
            (f.try_clone().unwrap(), mode)
        })
        .collect();
    let (owner, (control, data)) = Owner::new(FILES_GENERATION, slots).unwrap();
    let dir = tempfile::tempdir().unwrap();
    // After `dir`: a failed assertion stops the view and unmounts first.
    let (mut stage, device) = crate::cli::test_support::FuseMount::new(
        dir.path(),
        "nosuid,nodev,noexec,default_permissions",
    );
    stage.serve(spawn_with(
        "files-1024",
        Some(control),
        vec![device.into(), data.into()],
    ));

    let missing = std::fs::symlink_metadata(dir.path().join("1024"));
    assert_eq!(missing.err().and_then(|e| e.raw_os_error()), Some(ENOENT));
    for (i, file) in files.iter().enumerate() {
        let path = dir.path().join(i.to_string());
        let mode = std::fs::symlink_metadata(&path)
            .unwrap()
            .permissions()
            .mode();
        let expected = if writable(i) { 0o666 } else { 0o444 };
        assert_eq!(mode, S_IFREG | expected, "{i}");
        let mut text = String::new();
        File::open(&path)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, format!("f{i}"));
        let opened = std::fs::OpenOptions::new().write(true).open(&path);
        if writable(i) {
            assert_eq!(opened.unwrap().write_at(b"w", 0).unwrap(), 1);
            let mut bytes = [0; 8];
            let n = file.read_at(&mut bytes, 0).unwrap();
            assert_eq!(&bytes[..n], format!("w{}", i).as_bytes());
        } else {
            let e = opened.err().and_then(|e| e.raw_os_error());
            assert!(matches!(e, Some(EACCES | EROFS)), "{i}: {e:?}");
        }
    }

    stage.unmount();
    let eperm = EPERM;
    assert_eq!(
        finish(stage.server()),
        format!(
            "served=Ok(()) open=Some({eperm}) socket=-1/Some({eperm}) \
             exec-map=true/Some({eperm}) clone=-1/Some({eperm}) deadline=-1/Some({eperm})"
        )
    );
    owner.drain().unwrap();
}
