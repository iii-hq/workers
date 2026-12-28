// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! `__jail-boot`: the host side of one jail sandbox, as `__vm-boot` is of a
//! VM. It runs the VM's network stack (same policy and events files) and
//! shell relay, and starts `iii-jail run`, which becomes PID 1 of the jail.
//!
//! ```text
//! shell.sock ── shell_relay ── stream pair ──────────── fd 4 ─┐
//! smoltcp stack ── TAP fd <── ctl pair ("tap", "ready") ─ fd 3 ─┤
//!                                                    iii-jail run
//! ```
//!
//! The jail dies with this process: `iii-jail` asks for SIGKILL when its
//! parent goes (`PR_SET_PDEATHSIG`), and so does its PID 1. On a host that
//! restricts user namespaces `iii-jail run` starts through the signed door
//! (`--through-door`): `iii-door v1 jail <image> <sig> -- run …`, the same
//! PID.

use std::ffi::OsString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::PathBuf;

use crate::sandbox_daemon::jail::{LaunchCommand, Launcher, launch_command};

/// The ctl and shell fds in `iii-jail`.
const CTL_FD: RawFd = 3;
const SHELL_FD: RawFd = 4;

/// The launcher's PID while it is not reaped. The lifeline watchers signal
/// it under this lock, and the main thread clears it under the lock before
/// it reaps, so no signal reaches a PID the kernel gave to another process.
pub(super) static LAUNCHER: std::sync::Mutex<Option<libc::pid_t>> = std::sync::Mutex::new(None);

#[derive(clap::Args, Debug, Clone)]
pub struct JailBootArgs {
    /// The `iii-jail` to run (a host that needs no door, or a test's).
    #[arg(
        long,
        required_unless_present = "through_door",
        conflicts_with = "through_door"
    )]
    pub launcher: Option<PathBuf>,
    /// Run `iii-jail` through the installed signed door (a host that
    /// restricts user namespaces).
    #[arg(long)]
    pub through_door: bool,
    /// The image: the read-only lower of the jail's root.
    #[arg(long)]
    pub rootfs: PathBuf,
    /// The jail's folder for its upper, work and root folders.
    #[arg(long)]
    pub state: PathBuf,
    /// Unix socket of the shell relay, as `__vm-boot --shell-sock`.
    #[arg(long)]
    pub shell_sock: PathBuf,
    /// The size of each tmpfs of the jail, in MiB.
    #[arg(long, default_value = "512")]
    pub tmpfs_mb: u32,
    /// Give the jail the VM's network stack.
    #[arg(long)]
    pub network: bool,
    #[arg(long)]
    pub net_activity_file: Option<PathBuf>,
    #[arg(long)]
    pub net_events_file: Option<PathBuf>,
    #[arg(long)]
    pub net_policy_file: Option<PathBuf>,
    /// Read the sandbox env as an `iii.env` frame from stdin.
    #[arg(long)]
    pub env_stdin: bool,
}

/// Called from `main()` for `__jail-boot`. Never returns.
pub fn run(args: &JailBootArgs) -> ! {
    let env = if args.env_stdin {
        match crate::cli::vm_boot::read_env_stdin() {
            Ok(pairs) => pairs,
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
        }
    } else {
        Vec::new()
    };
    match boot(args, env) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("error: jail boot failed: {e}");
            std::process::exit(1)
        }
    }
}

/// The env of the jail's PID 1, and so of every command: what the VM's
/// kernel and iii-init give (`HOME=/`, `TERM=linux`), the sandbox env with
/// localhost URLs pointed at the gateway, and a default `PATH`.
pub fn jail_env(pairs: Vec<(String, String)>, gateway: Option<&str>) -> Vec<(String, String)> {
    use crate::cli::vm_boot::{DEFAULT_GUEST_PATH, maybe_rewrite_localhost};
    let mut env = vec![
        ("HOME".to_string(), "/".to_string()),
        ("TERM".to_string(), "linux".to_string()),
    ];
    let needs_path = !pairs.iter().any(|(key, _)| key == "PATH");
    env.extend(
        pairs
            .into_iter()
            .map(|(key, value)| (key, maybe_rewrite_localhost(&value, gateway))),
    );
    if needs_path {
        env.push(("PATH".to_string(), DEFAULT_GUEST_PATH.to_string()));
    }
    env
}

/// `iii-jail run` with the jail's env only, as `args` name the launcher.
fn run_command(
    args: &JailBootArgs,
    net_spec: Option<&str>,
    env: Vec<(String, String)>,
    gateway: Option<&str>,
) -> Result<LaunchCommand, String> {
    let launcher = Launcher::from_args(args.launcher.as_deref(), args.through_door)?;
    let mut launch = launch_command(&launcher, "run", &run_args(args, net_spec))?;
    launch
        .command
        .env_clear()
        .envs(jail_env(env, gateway))
        .stdin(std::process::Stdio::null());
    Ok(launch)
}

/// `iii-jail run`'s arguments after the mode.
fn run_args(args: &JailBootArgs, net_spec: Option<&str>) -> Vec<OsString> {
    let mut out: Vec<OsString> = vec![
        "--ctl-fd".into(),
        CTL_FD.to_string().into(),
        "--shell-fd".into(),
        SHELL_FD.to_string().into(),
        "--rootfs".into(),
        args.rootfs.clone().into(),
        "--state".into(),
        args.state.clone().into(),
        "--tmpfs-mb".into(),
        args.tmpfs_mb.to_string().into(),
    ];
    if let Some(spec) = net_spec {
        out.extend(["--net".into(), spec.into()]);
    }
    out
}

pub(super) fn mac_string(mac: [u8; 6]) -> String {
    mac.iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

fn boot(args: &JailBootArgs, env: Vec<(String, String)>) -> Result<i32, String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| format!("tokio runtime: {e}"))?;

    let mut network = if args.network {
        let config = iii_network::NetworkConfig {
            activity_file: args.net_activity_file.clone(),
            events_file: args.net_events_file.clone(),
            policy_file: args.net_policy_file.clone(),
            ..Default::default()
        };
        let mut network = iii_network::SmoltcpNetwork::new(config, 0);
        network.start(runtime.handle().clone());
        Some(network)
    } else {
        None
    };
    let gateway = network.as_ref().map(|n| n.gateway_ipv4().to_string());
    let net_spec = network.as_ref().map(|n| {
        format!(
            "{},{},{},{}",
            n.guest_ipv4(),
            n.gateway_ipv4(),
            mac_string(n.guest_mac()),
            n.mtu()
        )
    });

    let (relay_end, jail_shell) =
        std::os::unix::net::UnixStream::pair().map_err(|e| format!("shell socketpair: {e}"))?;
    crate::cli::shell_relay::spawn(runtime.handle(), args.shell_sock.clone(), relay_end)
        .map_err(|e| format!("shell relay: {e}"))?;
    let (ctl, jail_ctl) = seqpacket_pair()?;

    // Above the fds the child keeps, so the dup2s below cannot clobber one.
    let ctl_src = dup_high(jail_ctl.as_raw_fd())?;
    let shell_src = dup_high(jail_shell.as_raw_fd())?;
    drop((jail_ctl, jail_shell));

    let mut launch = run_command(args, net_spec.as_deref(), env, gateway.as_deref())?;
    let (ctl_raw, shell_raw) = (ctl_src.as_raw_fd(), shell_src.as_raw_fd());
    // SAFETY: only dup2, async-signal-safe, between fork and exec. Through
    // the door it runs after the door's step, which marks every descriptor
    // close-on-exec but the door's (at 10 or above): the dup2 copies stay
    // open.
    unsafe {
        launch.pre_exec(move || {
            for (src, dst) in [(ctl_raw, CTL_FD), (shell_raw, SHELL_FD)] {
                if libc::dup2(src, dst) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    // Spawned from this thread, which lives until the process exits: the
    // launcher's PR_SET_PDEATHSIG fires when this thread ends.
    let mut child = launch
        .command
        .spawn()
        .map_err(|e| format!("run iii-jail: {e}"))?;
    drop((launch, ctl_src, shell_src));
    *LAUNCHER.lock().unwrap_or_else(|e| e.into_inner()) = Some(child.id() as libc::pid_t);
    watch_lifeline();

    // The TAP, then `ready`. EOF first: the jail failed, and its stderr
    // (this log) says why.
    loop {
        match recv_ctl(ctl.as_raw_fd()) {
            Ok(Some((tag, Some(fd)))) if tag == b"tap" => match network.as_mut() {
                Some(net) => net
                    .attach_tap(fd)
                    .map_err(|e| format!("serve the jail's TAP: {e}"))?,
                None => return Err("the jail sent a TAP with no network".into()),
            },
            Ok(Some((tag, _))) if tag == b"ready" => break,
            Ok(Some((tag, _))) => {
                return Err(format!(
                    "unknown message from the jail: {:?}",
                    String::from_utf8_lossy(&tag)
                ));
            }
            Ok(None) => break,
            Err(e) => return Err(format!("read the jail's ctl socket: {e}")),
        }
    }
    drop(ctl);
    wait_exited(child.id() as libc::pid_t).map_err(|e| format!("wait for the jail: {e}"))?;
    let status = {
        let mut launcher = LAUNCHER.lock().unwrap_or_else(|e| e.into_inner());
        *launcher = None;
        child.wait()
    }
    .map_err(|e| format!("wait for the jail: {e}"))?;
    eprintln!("jail exited: {status}");
    Ok(status.code().unwrap_or(1))
}

/// Wait until `pid` has exited, and leave it to be reaped.
pub(super) fn wait_exited(pid: libc::pid_t) -> std::io::Result<()> {
    loop {
        // SAFETY: `info` is a valid out pointer.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let ret = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if ret == 0 {
            return Ok(());
        }
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

/// When the adapter dies, so does this process, and the jail with it.
pub(super) fn watch_lifeline() {
    let kill_jail = || {
        // The PID 1 dies with the launcher; the launcher dies with this
        // process anyway. Signal it first so the order does not matter.
        let launcher = LAUNCHER.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pid) = *launcher {
            // SAFETY: plain kill of a child that is not reaped yet.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        std::process::exit(0);
    };
    if let Some(fd) = crate::daemon_exit::take_early_lifeline() {
        std::thread::spawn(move || {
            if crate::daemon_exit::blocking_wait_lifeline_eof(fd) {
                kill_jail();
            }
        });
    }
    if let Some(pid) = crate::daemon_exit::early_spawner_pid() {
        std::thread::spawn(move || {
            crate::daemon_exit::blocking_wait_pid_gone(pid);
            kill_jail();
        });
    }
}

pub(super) fn seqpacket_pair() -> Result<(OwnedFd, OwnedFd), String> {
    let mut fds = [0; 2];
    // SAFETY: `fds` has room for two.
    let ret = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
            0,
            fds.as_mut_ptr(),
        )
    };
    if ret < 0 {
        return Err(format!(
            "ctl socketpair: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: two new fds, owned here.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// A close-on-exec copy of `fd` at 10 or above.
pub(super) fn dup_high(fd: RawFd) -> Result<OwnedFd, String> {
    // SAFETY: fcntl on an open fd.
    let new = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 10) };
    if new < 0 {
        return Err(format!("dup: {}", std::io::Error::last_os_error()));
    }
    // SAFETY: a new fd, owned here.
    Ok(unsafe { OwnedFd::from_raw_fd(new) })
}

/// One ctl message and the fd it carries, if any; `None` at EOF.
pub(super) fn recv_ctl(sock: RawFd) -> std::io::Result<Option<(Vec<u8>, Option<OwnedFd>)>> {
    use std::mem::{size_of, zeroed};
    let mut data = [0u8; 64];
    let mut iov = libc::iovec {
        iov_base: data.as_mut_ptr().cast(),
        iov_len: data.len(),
    };
    // SAFETY: CMSG_SPACE is a pure size computation.
    let space = unsafe { libc::CMSG_SPACE(size_of::<RawFd>() as u32) } as usize;
    let mut control = vec![0u8; space];
    // SAFETY: an all-zero msghdr is a valid empty header.
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = space as _;
    let n = loop {
        // SAFETY: `msg` points at live buffers.
        let n = unsafe { libc::recvmsg(sock, &mut msg, libc::MSG_CMSG_CLOEXEC) };
        if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        break n;
    };
    if n < 0 {
        return Err(std::io::Error::last_os_error());
    }
    if n == 0 {
        return Ok(None);
    }
    let mut fd = None;
    // SAFETY: walking the control buffer the kernel filled.
    unsafe {
        let cmsg = libc::CMSG_FIRSTHDR(&msg);
        if !cmsg.is_null()
            && (*cmsg).cmsg_level == libc::SOL_SOCKET
            && (*cmsg).cmsg_type == libc::SCM_RIGHTS
        {
            let raw = std::ptr::read_unaligned(libc::CMSG_DATA(cmsg).cast::<RawFd>());
            fd = Some(OwnedFd::from_raw_fd(raw));
        }
    }
    Ok(Some((data[..n as usize].to_vec(), fd)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_launcher_that_exited_is_still_there_to_reap() {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        wait_exited(child.id() as libc::pid_t).unwrap();
        // Not reaped by wait_exited: the PID is still this child's.
        assert!(child.try_wait().unwrap().is_some_and(|s| s.success()));
    }

    fn kv(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// The env a VM's commands see: the kernel's HOME and TERM, the sandbox
    /// env with localhost on the gateway, and PATH unless the env has one.
    #[derive(clap::Parser)]
    struct Cli {
        #[command(flatten)]
        args: JailBootArgs,
    }

    const BOOT: &[&str] = &[
        "x",
        "--rootfs",
        "/c/img",
        "--state",
        "/s/jail",
        "--shell-sock",
        "/s/shell.sock",
        "--tmpfs-mb",
        "256",
    ];

    fn parse(launcher: &[&str]) -> Result<JailBootArgs, clap::Error> {
        use clap::Parser;
        Cli::try_parse_from(BOOT.iter().chain(launcher)).map(|cli| cli.args)
    }

    /// Exactly one of `--launcher` and `--through-door`.
    #[test]
    fn the_launcher_is_a_file_or_the_door() {
        let file = parse(&["--launcher", "/x/iii-jail"]).unwrap();
        assert_eq!(
            Launcher::from_args(file.launcher.as_deref(), file.through_door),
            Ok(Launcher::File("/x/iii-jail".into()))
        );
        let door = parse(&["--through-door"]).unwrap();
        assert_eq!(
            Launcher::from_args(door.launcher.as_deref(), door.through_door),
            Ok(Launcher::Door)
        );
        assert!(parse(&[]).is_err());
        assert!(parse(&["--launcher", "/x/iii-jail", "--through-door"]).is_err());
    }

    /// `iii-jail run` gets the fds, the folders and the network in argv, and
    /// only the jail's env: nothing of this process's.
    #[test]
    fn the_run_command_has_its_arguments_and_only_the_jail_env() {
        let args = parse(&["--launcher", "/x/iii-jail"]).unwrap();
        let net = "100.96.0.2,100.96.0.1,02:00:00:00:00:02,1500";
        let launch = run_command(&args, Some(net), kv(&[("A", "1")]), Some("100.96.0.1")).unwrap();
        let cmd = &launch.command;
        assert_eq!(cmd.get_program(), "/x/iii-jail");
        let argv: Vec<_> = cmd.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            argv,
            [
                "run",
                "--ctl-fd",
                "3",
                "--shell-fd",
                "4",
                "--rootfs",
                "/c/img",
                "--state",
                "/s/jail",
                "--tmpfs-mb",
                "256",
                "--net",
                net
            ]
        );
        let env: Vec<(String, String)> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_str().unwrap().to_string(),
                    v.unwrap().to_str().unwrap().to_string(),
                )
            })
            .collect();
        let mut want = jail_env(kv(&[("A", "1")]), Some("100.96.0.1"));
        want.sort();
        assert_eq!(env, want);
        assert!(!launch.through_door());
        assert!(launch.keep().is_empty());
    }

    #[test]
    fn jail_env_is_the_vm_guest_env() {
        let env = jail_env(
            kv(&[("URL", "ws://localhost:49134"), ("A", "1")]),
            Some("100.96.0.1"),
        );
        assert_eq!(
            env,
            kv(&[
                ("HOME", "/"),
                ("TERM", "linux"),
                ("URL", "ws://100.96.0.1:49134"),
                ("A", "1"),
                ("PATH", crate::cli::vm_boot::DEFAULT_GUEST_PATH),
            ])
        );
        let own_path = jail_env(kv(&[("PATH", "/opt/bin")]), None);
        assert_eq!(own_path.last().unwrap(), &kv(&[("PATH", "/opt/bin")])[0]);
        assert_eq!(own_path.len(), 3);
    }

    #[test]
    fn ctl_messages_carry_an_fd() {
        let (a, b) = seqpacket_pair().unwrap();
        let file = std::fs::File::open("/dev/null").unwrap();
        iii_init_send(a.as_raw_fd(), b"tap", file.as_raw_fd());
        let (tag, fd) = recv_ctl(b.as_raw_fd()).unwrap().unwrap();
        assert_eq!(tag, b"tap");
        assert!(fd.is_some());
        // SAFETY: valid buffer.
        unsafe { libc::send(a.as_raw_fd(), b"ready".as_ptr().cast(), 5, 0) };
        let (tag, fd) = recv_ctl(b.as_raw_fd()).unwrap().unwrap();
        assert_eq!((tag.as_slice(), fd.is_none()), (&b"ready"[..], true));
        drop(a);
        assert!(recv_ctl(b.as_raw_fd()).unwrap().is_none());
    }

    /// The sender side, as `iii_init::jail::sys::send_fd` does it.
    fn iii_init_send(sock: RawFd, tag: &[u8], fd: RawFd) {
        use std::mem::{size_of, zeroed};
        let mut data = tag.to_vec();
        let mut iov = libc::iovec {
            iov_base: data.as_mut_ptr().cast(),
            iov_len: data.len(),
        };
        // SAFETY: test-only mirror of the launcher's send.
        unsafe {
            let space = libc::CMSG_SPACE(size_of::<RawFd>() as u32) as usize;
            let mut control = vec![0u8; space];
            let mut msg: libc::msghdr = zeroed();
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            msg.msg_control = control.as_mut_ptr().cast();
            msg.msg_controllen = space as _;
            let cmsg = libc::CMSG_FIRSTHDR(&msg);
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(size_of::<RawFd>() as u32) as _;
            std::ptr::write_unaligned(libc::CMSG_DATA(cmsg).cast::<RawFd>(), fd);
            assert!(libc::sendmsg(sock, &msg, 0) >= 0);
        }
    }
}
