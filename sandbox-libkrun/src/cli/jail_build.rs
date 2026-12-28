// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! `__jail-build`: the host side of a `worker::build` in a jail, as
//! `__vm-boot --network` is of a build VM. It runs the build VM's network
//! stack (no policy: all egress, as the VM) and starts `iii-jail build`. It
//! also stops the build when the host disk is almost full: the jail's upper
//! is on the host disk, not on a fixed-size disk image.
//!
//! ```text
//! adapter ─ spawn ─> __jail-build ── smoltcp stack <── TAP ── ctl ─ fd 3 ─┐
//!                     └ disk guard (statvfs, 1 s)               iii-jail build
//! ```

use std::ffi::OsString;
use std::os::fd::{AsRawFd, RawFd};
use std::path::{Path, PathBuf};

use crate::sandbox_daemon::jail::{Launcher, launch_command};
use std::time::Duration;

use super::jail_boot::{
    LAUNCHER, dup_high, jail_env, mac_string, recv_ctl, seqpacket_pair, wait_exited, watch_lifeline,
};

const CTL_FD: RawFd = 3;
const DISK_POLL: Duration = Duration::from_secs(1);
/// The free space a build leaves on the host: the larger of this and
/// [`MIN_FREE_PERCENT`] of the filesystem, but at most
/// [`MAX_FLOOR_PERCENT`] of it (a small tmpfs home).
const MIN_FREE_BYTES: u64 = 2 << 30;
const MIN_FREE_PERCENT: u64 = 5;
const MAX_FLOOR_PERCENT: u64 = 25;

#[derive(clap::Args, Debug, Clone)]
pub struct JailBuildArgs {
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
    /// The base image: the read-only lower of the build's root.
    #[arg(long)]
    pub rootfs: PathBuf,
    /// The build's folder for the upper, work and root folders.
    #[arg(long)]
    pub state: PathBuf,
    /// The size of each tmpfs of the jail, in MiB.
    #[arg(long, default_value = "512")]
    pub tmpfs_mb: u32,
    /// `HOST:GUEST`, read-only, in order; before the `--bind-rw` ones.
    #[arg(long)]
    pub bind_ro: Vec<String>,
    /// `HOST:GUEST`, writable.
    #[arg(long)]
    pub bind_rw: Vec<String>,
    /// The program of the build in the jail.
    #[arg(long)]
    pub exec: String,
    #[arg(long, allow_hyphen_values = true)]
    pub arg: Vec<String>,
    #[arg(long, default_value = "/")]
    pub workdir: String,
    /// Read the build env as an `iii.env` frame from stdin.
    #[arg(long)]
    pub env_stdin: bool,
}

/// Called from `main()` for `__jail-build`. Never returns.
pub fn run(args: &JailBuildArgs) -> ! {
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
    match build(args, env) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("iii: ERROR the build jail failed: {e}");
            std::process::exit(1)
        }
    }
}

/// The launcher's arguments after `build`.
fn launcher_args(args: &JailBuildArgs, net: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = vec![
        "--ctl-fd".into(),
        CTL_FD.to_string(),
        "--rootfs".into(),
        args.rootfs.display().to_string(),
        "--state".into(),
        args.state.display().to_string(),
        "--tmpfs-mb".into(),
        args.tmpfs_mb.to_string(),
    ];
    if let Some(spec) = net {
        out.extend(["--net".into(), spec.to_string()]);
    }
    for bind in &args.bind_ro {
        out.extend(["--bind-ro".into(), bind.clone()]);
    }
    for bind in &args.bind_rw {
        out.extend(["--bind-rw".into(), bind.clone()]);
    }
    out.extend([
        "--workdir".into(),
        args.workdir.clone(),
        "--exec".into(),
        args.exec.clone(),
    ]);
    for arg in &args.arg {
        out.extend(["--arg".into(), arg.clone()]);
    }
    out
}

fn build(args: &JailBuildArgs, env: Vec<(String, String)>) -> Result<i32, String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| format!("tokio runtime: {e}"))?;
    let mut network = iii_network::SmoltcpNetwork::new(iii_network::NetworkConfig::default(), 0);
    network.start(runtime.handle().clone());
    let gateway = network.gateway_ipv4().to_string();
    let net_spec = format!(
        "{},{},{},{}",
        network.guest_ipv4(),
        network.gateway_ipv4(),
        mac_string(network.guest_mac()),
        network.mtu()
    );

    let (ctl, jail_ctl) = seqpacket_pair()?;
    let ctl_src = dup_high(jail_ctl.as_raw_fd())?;
    drop(jail_ctl);
    let launcher = Launcher::from_args(args.launcher.as_deref(), args.through_door)?;
    let build_args: Vec<OsString> = launcher_args(args, Some(&net_spec))
        .into_iter()
        .map(OsString::from)
        .collect();
    let mut launch = launch_command(&launcher, "build", &build_args)?;
    launch
        .command
        .env_clear()
        .envs(jail_env(env, Some(&gateway)))
        .stdin(std::process::Stdio::null());
    let ctl_raw = ctl_src.as_raw_fd();
    // SAFETY: only dup2, async-signal-safe, between fork and exec; through
    // the door after the door's step (see `jail_boot`).
    unsafe {
        launch.pre_exec(move || {
            if libc::dup2(ctl_raw, CTL_FD) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    // From this thread, which lives until the process exits: the launcher's
    // PR_SET_PDEATHSIG fires when this thread ends.
    let mut child = launch
        .command
        .spawn()
        .map_err(|e| format!("run iii-jail: {e}"))?;
    drop((launch, ctl_src));
    *LAUNCHER.lock().unwrap_or_else(|e| e.into_inner()) = Some(child.id() as libc::pid_t);
    watch_lifeline();
    let stopped = watch_disk(args.state.clone());

    loop {
        match recv_ctl(ctl.as_raw_fd()) {
            Ok(Some((tag, Some(fd)))) if tag == b"tap" => network
                .attach_tap(fd)
                .map_err(|e| format!("serve the jail's TAP: {e}"))?,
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
    if let Some(reason) = stopped.lock().unwrap_or_else(|e| e.into_inner()).take() {
        eprintln!("iii: ERROR the build stopped: {reason}");
        return Ok(1);
    }
    Ok(status.code().unwrap_or(1))
}

/// Why a build must stop now for the filesystem of its upper, if it must:
/// less free space than max([`MIN_FREE_BYTES`], [`MIN_FREE_PERCENT`]) (at most
/// [`MAX_FLOOR_PERCENT`]), or
/// less than [`MIN_FREE_PERCENT`] of the inodes. Sizes as `statvfs` gives
/// them to a user that is not root.
pub(crate) fn low_on_disk(
    block_size: u64,
    blocks: u64,
    blocks_free: u64,
    files: u64,
    files_free: u64,
) -> Option<String> {
    let free = blocks_free.saturating_mul(block_size);
    let total = blocks.saturating_mul(block_size);
    let floor = MIN_FREE_BYTES
        .max(total / 100 * MIN_FREE_PERCENT)
        .min(total / 100 * MAX_FLOOR_PERCENT);
    if free < floor {
        return Some(format!(
            "the host disk of the build has {} MiB free, under the floor of {} MiB",
            free >> 20,
            floor >> 20
        ));
    }
    // Some filesystems (btrfs) report no inode count.
    if files > 0 && files_free < files / 100 * MIN_FREE_PERCENT {
        return Some(format!(
            "the host disk of the build has {files_free} of {files} inodes free"
        ));
    }
    None
}

/// [`low_on_disk`] for the filesystem of `path` now.
pub(crate) fn disk_low(path: &Path) -> std::io::Result<Option<String>> {
    statvfs_low(path)
}

fn statvfs_low(path: &Path) -> std::io::Result<Option<String>> {
    let s = nix::sys::statvfs::statvfs(path).map_err(std::io::Error::from)?;
    Ok(low_on_disk(
        s.fragment_size() as u64,
        s.blocks() as u64,
        s.blocks_available() as u64,
        s.files() as u64,
        s.files_available() as u64,
    ))
}

/// Each [`DISK_POLL`], check the disk of `state`; when it is low, keep the
/// reason and kill the launcher (its PID 1, and so the jail, dies with it).
fn watch_disk(state: PathBuf) -> std::sync::Arc<std::sync::Mutex<Option<String>>> {
    let stopped = std::sync::Arc::new(std::sync::Mutex::new(None));
    let slot = stopped.clone();
    std::thread::spawn(move || {
        // The launcher makes `state`; the first poll may run before it.
        let watched = state.parent().map_or(state.clone(), Path::to_path_buf);
        loop {
            match statvfs_low(&watched) {
                Ok(Some(reason)) => {
                    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(reason);
                    let launcher = LAUNCHER.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(pid) = *launcher {
                        // SAFETY: a kill of a child that is not reaped yet.
                        unsafe { libc::kill(pid, libc::SIGKILL) };
                    }
                    return;
                }
                Ok(None) => {}
                Err(e) => eprintln!("iii: cannot check the build's disk: {e}"),
            }
            std::thread::sleep(DISK_POLL);
        }
    });
    stopped
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(clap::Parser)]
    struct Cli {
        #[command(flatten)]
        args: JailBuildArgs,
    }

    #[test]
    fn the_adapters_arguments_reach_the_launcher_in_order() {
        let cli = Cli::try_parse_from([
            "x",
            "--through-door",
            "--rootfs",
            "/c/rootfs",
            "--state",
            "/s/jail",
            "--tmpfs-mb",
            "2048",
            "--bind-ro",
            "/s/src:/mnt/host-src",
            "--bind-rw",
            "/s/root/runtime:/opt/iii",
            "--bind-ro",
            "/s/mounts/0:/worker-clients",
            "--exec",
            "/bin/sh",
            "--arg",
            "-c",
            "--arg",
            "exec sh /opt/iii/dev-run.sh",
            "--env-stdin",
        ])
        .unwrap();
        assert!(cli.args.env_stdin);
        assert_eq!(
            Launcher::from_args(cli.args.launcher.as_deref(), cli.args.through_door),
            Ok(Launcher::Door)
        );
        let out = launcher_args(
            &cli.args,
            Some("100.96.0.2,100.96.0.1,02:00:00:00:00:02,1500"),
        );
        assert_eq!(
            out,
            [
                "--ctl-fd",
                "3",
                "--rootfs",
                "/c/rootfs",
                "--state",
                "/s/jail",
                "--tmpfs-mb",
                "2048",
                "--net",
                "100.96.0.2,100.96.0.1,02:00:00:00:00:02,1500",
                "--bind-ro",
                "/s/src:/mnt/host-src",
                "--bind-ro",
                "/s/mounts/0:/worker-clients",
                "--bind-rw",
                "/s/root/runtime:/opt/iii",
                "--workdir",
                "/",
                "--exec",
                "/bin/sh",
                "--arg",
                "-c",
                "--arg",
                "exec sh /opt/iii/dev-run.sh",
            ]
        );
    }

    #[test]
    fn the_disk_guard_keeps_two_gib_or_five_percent() {
        const GIB: u64 = 1 << 30;
        let kib4 = 4096;
        let blocks = |bytes: u64| bytes / kib4;
        // 100 GiB disk: the floor is 5 GiB.
        assert!(low_on_disk(kib4, blocks(100 * GIB), blocks(6 * GIB), 1000, 900).is_none());
        let low = low_on_disk(kib4, blocks(100 * GIB), blocks(4 * GIB), 1000, 900).unwrap();
        assert!(low.contains("4096 MiB free"), "{low}");
        // 10 GiB disk: the floor is 2 GiB.
        assert!(low_on_disk(kib4, blocks(10 * GIB), blocks(3 * GIB), 1000, 900).is_none());
        assert!(low_on_disk(kib4, blocks(10 * GIB), blocks(GIB), 1000, 900).is_some());
        // A 1 GiB tmpfs: the floor is 25 %, 256 MiB.
        assert!(low_on_disk(kib4, blocks(GIB), blocks(GIB / 2), 1000, 900).is_none());
        assert!(low_on_disk(kib4, blocks(GIB), blocks(GIB / 8), 1000, 900).is_some());
        // Inodes: under 5 % free stops; no inode count does not.
        assert!(low_on_disk(kib4, blocks(10 * GIB), blocks(9 * GIB), 1000, 40).is_some());
        assert!(low_on_disk(kib4, blocks(10 * GIB), blocks(9 * GIB), 0, 0).is_none());
    }
}
