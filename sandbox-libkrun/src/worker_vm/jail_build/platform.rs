// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! A jail build of a binary package, for the R7 `jail-build` lane. The
//! acceptance unit has no network, so the base image is the host's
//! `busybox-static`, put in the rootfs cache as a pull would. From there the
//! build is the product's: [`jail_build_command`], its cgroup leaf,
//! `__jail-build`, `iii-jail build`, and the image writer.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::AtomicU8;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use tokio::io::AsyncReadExt;

use super::BuildLeaf;
use crate::cli::local_worker::jail_build::jail_build_command;
use crate::cli::local_worker::open_build_export;

/// The base image of the lane: a name no registry serves.
pub(in crate::worker_vm) const OFFLINE_BASE: &str = "r7.invalid/busybox-static:offline";
const BUILD_LIMIT: Duration = Duration::from_secs(60);

/// Put the host's static busybox in the rootfs cache as [`OFFLINE_BASE`]:
/// `bin/busybox` and one link per applet.
fn seed_base() -> Result<PathBuf> {
    let busybox = ["/usr/bin/busybox", "/bin/busybox"]
        .into_iter()
        .map(Path::new)
        .find(|p| p.is_file())
        .context("no busybox-static on this host")?;
    let root = crate::cli::rootfs_cache::canonical_path(OFFLINE_BASE);
    let bin = root.join("bin");
    // Rev 3.6f: strict cache entries, as a pull leaves them, under any umask.
    crate::cli::rootfs_cache::private_cache_root(root.parent().context("no cache folder")?)?;
    std::fs::create_dir_all(&bin)?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755))?;
    }
    for dir in ["etc", "tmp", "workspace"] {
        std::fs::create_dir_all(root.join(dir))?;
    }
    std::fs::copy(busybox, bin.join("busybox"))?;
    let list = std::process::Command::new(busybox).arg("--list").output()?;
    ensure!(list.status.success(), "busybox --list: {}", list.status);
    for applet in String::from_utf8(list.stdout)?.lines() {
        if applet.is_empty() || applet.contains('/') || applet == "busybox" {
            continue;
        }
        let link = bin.join(applet);
        if std::fs::symlink_metadata(&link).is_err() {
            std::os::unix::fs::symlink("busybox", link)?;
        }
    }
    ensure!(crate::cli::rootfs_cache::is_populated(&root));
    Ok(root)
}

/// The launcher the root step installed, else the one the jail probe finds.
fn launcher() -> Result<PathBuf> {
    let installed = Path::new(crate::sandbox_daemon::jail::INSTALLED);
    if installed.is_file() {
        return Ok(installed.to_path_buf());
    }
    crate::sandbox_daemon::jail::usable().map_err(anyhow::Error::msg)
}

/// Build the binary package at `source` (`executable` in it) in a jail, on
/// [`OFFLINE_BASE`], into `out`'s `image.erofs` and `image.id`. `adapter` runs
/// `__jail-build`: this test binary cannot. Returns the build id. Every
/// cgroup leaf of the build is gone when it returns.
pub(in crate::worker_vm) async fn build_binary(
    adapter: &Path,
    source: &Path,
    package: &str,
    executable: &str,
    out: &Path,
) -> Result<String> {
    let base_rootfs = seed_base()?;
    let launcher = launcher()?;
    let scratch = tempfile::tempdir()?;
    let (vm, (vcpus, ram)) = jail_build_command(
        source,
        Some(package),
        None,
        Some(executable),
        Some(OFFLINE_BASE),
        scratch.path(),
        HashMap::new(),
        &[],
        &[],
        &launcher,
    )
    .await
    .map_err(anyhow::Error::msg)?;
    ensure!(
        vm.base_rootfs == base_rootfs,
        "the build did not use the seeded base"
    );
    let leaf = BuildLeaf::create(ram, vcpus).context("the build's cgroup")?;
    let parent = leaf.parent().to_path_buf();
    let mut cmd = tokio::process::Command::new(adapter);
    cmd.args(vm.command.command.as_std().get_args())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    leaf.enroll(&mut cmd);
    let mut child = cmd.spawn().context("start __jail-build")?;
    crate::cli::worker_manager::libkrun::feed_env_stdin(child.stdin.take(), &vm.command.env_stdin)
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    // stdout is the libtest transcript the verifier reads: the build's lines
    // go to the error only.
    let (mut said, mut errors) = (Vec::new(), Vec::new());
    let (mut out_pipe, mut err_pipe) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let status = tokio::time::timeout(BUILD_LIMIT, async {
        let (mut a, mut b) = (Vec::new(), Vec::new());
        let (ra, rb, status) = tokio::join!(
            out_pipe.read_to_end(&mut a),
            err_pipe.read_to_end(&mut b),
            child.wait()
        );
        ra?;
        rb?;
        said = [&a[..], &b[..]].concat();
        errors = b;
        status
    })
    .await
    .context("the jail build did not finish in time")??;
    drop(leaf);
    if !status.success() {
        bail!(
            "the jail build failed ({status}): {}",
            failure(&errors, &said)
        );
    }
    leaves_gone(&parent).await?;
    let export = open_build_export(&vm.root).context("the jail left no image root")?;
    std::fs::create_dir_all(out)?;
    let image = super::super::ImageWrite {
        _writer_claim: None,
        export,
        out: out.to_path_buf(),
        spool: scratch.path().join("image.spool"),
        base_rootfs: vm.base_rootfs,
        tag: format!("{}-0", std::process::id()),
        state: Arc::new(AtomicU8::new(super::super::BUILD_RUNNING)),
    };
    let build_id = tokio::task::spawn_blocking(move || image.write())
        .await?
        .map_err(anyhow::Error::msg)?;
    crate::sandbox_daemon::overlay::remove_tree(scratch.path())?;
    Ok(build_id)
}

/// Longest line of the build's output in a failure.
const LINE_MAX: usize = 200;
/// Words of a line that names a failure.
const FAILURE_WORDS: &[&str] = &[
    "unrecognized",
    "ERROR",
    "error",
    "cannot",
    "can't",
    "denied",
    "No such",
    "not found",
];

/// A failed build's output for a panic, the cause first (R7 prints two
/// lines): the first line of `errors` (stderr) that names a failure, then its
/// last line, each at most [`LINE_MAX`] bytes; then the last 2 KiB of `all`.
/// The adapter's own log lines (a timestamp first) are not the build's.
fn failure(errors: &[u8], all: &[u8]) -> String {
    let errors = String::from_utf8_lossy(errors);
    let lines: Vec<&str> = errors
        .split(['\n', '\r'])
        .map(str::trim)
        .filter(|l| !l.is_empty() && !is_log(l))
        .collect();
    let mut head: Vec<&str> = lines
        .iter()
        .find(|l| FAILURE_WORDS.iter().any(|w| l.contains(w)))
        .into_iter()
        .copied()
        .collect();
    if let Some(last) = lines.last()
        && head.first() != Some(last)
    {
        head.push(last);
    }
    let head: Vec<&str> = head.into_iter().map(|l| cut(l, LINE_MAX)).collect();
    let all = String::from_utf8_lossy(all);
    let start = (all.len().saturating_sub(2048)..all.len())
        .find(|&i| all.is_char_boundary(i))
        .unwrap_or(all.len());
    format!("{}\n{}", head.join(" | "), &all[start..])
}

/// A tracing line: `2026-12-17T01:16:00.881916Z ...`, or one in color.
fn is_log(line: &str) -> bool {
    let b = line.as_bytes();
    line.starts_with('\x1b')
        || (b.len() > 11 && b[0].is_ascii_digit() && b[4] == b'-' && b[10] == b'T')
}

/// `line` cut to at most `max` bytes, on a character boundary.
fn cut(line: &str, max: usize) -> &str {
    let mut end = line.len().min(max);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    &line[..end]
}

/// Wait until no `iii-build-*` leaf is left under `parent`: the verifier
/// counts the leaves of the delegated parent.
async fn leaves_gone(parent: &Path) -> Result<()> {
    for _ in 0..500 {
        let left = std::fs::read_dir(parent)?
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("iii-build-"));
        if !left {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    bail!("the build's cgroup leaf was not removed")
}

/// Replace the synthesized image of `req`, a binary package's start, with
/// one the jail build makes from the same package.
pub(in crate::worker_vm) async fn rebuild_in_jail(
    req: &mut crate::wire::WorkerStartSealedRequest,
) -> Result<()> {
    let crate::wire::WorkerSource::Binary {
        package,
        host_path,
        executable,
    } = &req.source
    else {
        bail!("the jail-build lane builds a binary package");
    };
    let adapter = std::env::var_os("SEALED_TEST_ADAPTER").context("missing adapter")?;
    let build = req.build.as_mut().context("missing build")?;
    build.build_id = build_binary(
        Path::new(&adapter),
        Path::new(host_path),
        package,
        executable,
        Path::new(&build.build_dir),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_names_the_cause_first_and_stays_short() {
        let errors = "2026-12-17T01:16:00.881916Z ERROR iii_network::dns: failed to create DNS resolver\n\
            iii: build: copying the worker's code into /workspace\n\
            tar: unrecognized option '--exclude=.iii'\n\
            Usage: tar c|x|t [-ZzJjahmvokO] [-f TARFILE] [-C DIR] [FILE]...\n\
            \t--to-command COMMAND\tPipe files to COMMAND\n\
            tar: short read\n\
            iii: ERROR workspace copy-in failed\n";
        let text = failure(errors.as_bytes(), errors.as_bytes());
        let first = text.lines().next().unwrap();
        assert_eq!(
            first,
            "tar: unrecognized option '--exclude=.iii' | iii: ERROR workspace copy-in failed"
        );
        // One long line with no newline (a progress bar) stays cut.
        let long = format!("{}\r{}", "x".repeat(5000), "é".repeat(5000));
        let text = failure(long.as_bytes(), long.as_bytes());
        let first = text.lines().next().unwrap();
        assert!(first.len() <= 2 * LINE_MAX + 3, "{}", first.len());
        assert!(text.len() <= 2 * LINE_MAX + 3 + 1 + 2048, "{}", text.len());
        // No failure word: the last line alone.
        assert!(failure(b"a\nb\n", b"").starts_with("b\n"));
    }
}
