// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use super::{SandboxError, SealBoundary, WorkerStartSealedRequest, Workload, artifact, snapshot};
use crate::cli::{
    bundle_download, local_worker, npm_lock,
    project::{ProjectInfo, WORKER_MANIFEST},
};
use crate::wire::{
    SEALED_ENGINE_GATEWAY, SEALED_GUEST_ENV, SealMount, SealMountKind, WorkerSource,
};

pub(super) type Result<T> = std::result::Result<T, SandboxError>;
pub(super) fn rejected() -> SandboxError {
    SandboxError::SourceRejected("unsupported or invalid sealed worker source".into())
}
pub(super) fn limit() -> SandboxError {
    SandboxError::ResourceLimit("sealed staging exceeds its resource budget".into())
}
pub(super) fn unsupported() -> SandboxError {
    SandboxError::BoundaryUnavailable(
        "a matching local read-only artifact is unavailable for this boundary".into(),
    )
}
pub(super) fn io_error(_: io::Error) -> SandboxError {
    SandboxError::PrepareFailed("private sealed staging failed".into())
}
pub(super) fn effective_uid() -> u32 {
    // SAFETY: geteuid takes no arguments and has no preconditions.
    unsafe { libc::geteuid() }
}
pub(super) fn directory(path: &Path) -> Result<()> {
    DirBuilder::new().mode(0o700).create(path).map_err(io_error)
}
pub(super) fn check(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::Relaxed) {
        Err(SandboxError::PrepareFailed(
            "sealed staging cancelled".into(),
        ))
    } else {
        Ok(())
    }
}

struct Cancel(Arc<AtomicBool>);
impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}
struct Pending(Option<PathBuf>);
impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = fs::remove_dir_all(p);
        }
    }
}

pub(super) async fn prepare(
    req: &WorkerStartSealedRequest,
    source: crate::sealed::mounts::PinnedSource,
    image: Option<&Path>,
    scratch: &Path,
    boundary: SealBoundary,
    service_home: impl FnOnce() -> Option<PathBuf> + Send + 'static,
) -> Result<Workload> {
    if req.build.is_some() != image.is_some() {
        return Err(SandboxError::BuildMismatch(
            "sealed build admission is incomplete".into(),
        ));
    }
    if matches!(req.source, WorkerSource::Binary { .. }) && image.is_none() {
        return Err(rejected());
    }
    let req = req.clone();
    let (image, scratch) = (image.map(Path::to_owned), scratch.to_owned());
    let cancel = Cancel(Arc::default());
    let stop = Arc::clone(&cancel.0);
    // Keep the guard in the blocking result. If the future disappears between
    // the last cancellation check and delivery, dropping the result cleans up.
    let (work, mut pending) = tokio::task::spawn_blocking(move || {
        let scratch_fd = snapshot::pin(&scratch, true).map_err(io_error)?;
        crate::sealed::mounts::require_disjoint(source.dir(), &scratch_fd)
            .map_err(|_| rejected())?;
        let meta = scratch_fd.metadata().map_err(io_error)?;
        if meta.uid() != effective_uid() || meta.mode() & 0o077 != 0 {
            return Err(rejected());
        }
        let stage = scratch.join("staged");
        directory(&stage)?;
        let pending = Pending(Some(stage.clone()));
        check(&stop)?;
        let built = image.is_some();
        let local = matches!(req.source, WorkerSource::Local { .. });
        let source_copy = stage.join("source");
        snapshot::copy(source, &source_copy, &req.source, built, &stop)?;
        let (project, kind) = match &req.source {
            WorkerSource::Local { run_override, .. } => local_worker::validate_source_with(
                &source_copy,
                None,
                run_override.as_deref(),
                !built,
            ),
            WorkerSource::Bundle { package, .. } => {
                local_worker::validate_source_with(&source_copy, Some(package), None, !built)
            }
            WorkerSource::Binary {
                package,
                executable,
                ..
            } => {
                if bundle_download::bundle_workers_disabled() {
                    return Err(rejected());
                }
                local_worker::validate_binary(&source_copy, package, executable)
                    .map(|p| (p, String::new()))
            }
        }
        .map_err(|_| rejected())?;
        let caps = bundle_download::ResourceCaps::default();
        let (vcpus, memory_mib) = if local || !source_copy.join(WORKER_MANIFEST).exists() {
            local_worker::parse_manifest_resources(&source_copy.join(WORKER_MANIFEST))
        } else {
            let r = bundle_download::parse_bundle_resources(&source_copy, caps)
                .map_err(|_| rejected())?;
            (r.cpus, r.memory_mb)
        };
        if !(1..=caps.max_cpus).contains(&vcpus) || !(1..=caps.max_memory_mb).contains(&memory_mib)
        {
            return Err(limit());
        }
        let package = artifact::Package::expected(&req.source, built, &source_copy)?;
        let (lower, image_env) = artifact::lower(
            image.as_deref(),
            req.build.as_ref(),
            || {
                let home = service_home().ok_or_else(unsupported)?;
                artifact::cached(&home, &kind, project.base_image.as_deref())
            },
            &stage,
            boundary,
            &stop,
            package,
        )?;
        let env = worker_env(&req, &project, image_env)?;
        let workspace = if local || !built {
            Some(source_copy)
        } else {
            fs::remove_dir_all(source_copy).map_err(io_error)?;
            None
        };
        let argv = command(&project, &req.source, built, &req.seal.mounts);
        if argv.iter().any(|s| !valid_text(s, &req.auth)) {
            return Err(rejected());
        }
        check(&stop)?;
        Ok((
            Workload {
                scratch,
                lower,
                workspace,
                argv,
                workdir: if matches!(req.source, WorkerSource::Binary { .. }) {
                    "/workspace"
                } else {
                    "/"
                }
                .into(),
                env,
                memory_mib,
                vcpus,
            },
            pending,
        ))
    })
    .await
    .map_err(|_| SandboxError::PrepareFailed("sealed staging interrupted".into()))??;
    pending.0.take();
    Ok(work)
}

fn valid_text(text: &str, auth: &str) -> bool {
    text.len() <= 120 * 1024 && !text.contains('\0') && (auth.is_empty() || !text.contains(auth))
}

pub(super) fn worker_env(
    req: &WorkerStartSealedRequest,
    project: &ProjectInfo,
    image_env: Vec<(String, String)>,
) -> Result<BTreeMap<String, String>> {
    let mut values = project.env.clone();
    values.extend(req.env.clone());
    for (key, value) in image_env {
        // An image's root-login default is not a worker home. Explicit worker
        // choices still win; never chown a path supplied by the environment.
        if key != "HOME" || value != "/root" {
            values.entry(key).or_insert(value);
        }
    }
    // Applied here (not just in the script): binaries are exec'd directly.
    for (key, default) in [("HOME", "/workspace"), ("TMPDIR", "/tmp")] {
        let value = values.entry(key.into()).or_default();
        if value.is_empty() {
            *value = default.into();
        }
    }
    // Only worker data. Neither image config nor caller env sets adapter/init
    // controls, authority, or engine routing. Network grants travel separately.
    values.retain(|key, _| !key.starts_with("III_"));
    // The guest's identity on the sealed engine listener, from the request
    // alone: never a manifest or image value, and no other `III_*` name.
    for key in SEALED_GUEST_ENV {
        if let Some(value) = req.env.get(key) {
            values.insert(key.into(), value.clone());
        }
    }
    // Both sealed owners use network slot zero. This is URL translation only:
    // it does not add a gateway/port grant (or any other destination).
    let engine_url =
        crate::cli::vm_boot::maybe_rewrite_localhost(&req.engine_url, Some(SEALED_ENGINE_GATEWAY));
    let env = local_worker::build_local_env(&engine_url, &req.worker_name, &values);
    let size: usize = env.iter().map(|(k, v)| k.len() + v.len() + 2).sum();
    if env.len() > 512 || size > 256 * 1024 {
        return Err(limit());
    }
    if env.iter().any(|(k, v)| {
        k.is_empty()
            || k.contains(['=', '\0'])
            || !valid_text(k, &req.auth)
            || !valid_text(v, &req.auth)
    }) {
        return Err(rejected());
    }
    Ok(env.into_iter().collect())
}

pub(super) fn command(
    p: &ProjectInfo,
    source: &WorkerSource,
    built: bool,
    mounts: &[SealMount],
) -> Vec<String> {
    if let WorkerSource::Binary { executable, .. } = source {
        return vec![format!("/workspace/{executable}")];
    }
    let mut script = String::from(
        "set -e\nexport PATH=${PATH:+$PATH:}/usr/local/bin:/usr/bin:/bin\nexport LANG=${LANG:-C.UTF-8}\n",
    );
    if matches!(source, WorkerSource::Local { .. }) || !built {
        // Mount the private snapshot here, not over /workspace. The build's
        // installed dependencies must remain visible below the writable upper.
        script.push_str(
            r#"SRC=/mnt/host-src
WS=/workspace
awk '$5 == "/mnt/host-src" { mounted=1 } END { exit !mounted }' /proc/self/mountinfo
test -f "$SRC/iii.worker.yaml"
test -d "$WS" && test -w "$WS" || exit 1
"#,
        );
        if matches!(source, WorkerSource::Local { .. }) {
            // Keep this one-shot run's bookkeeping writable without granting access
            // to /var/lib/iii. Only the old build manifest is a cleanup input.
            script.push_str("IIISTATE=$(mktemp -d /tmp/iii-copy.XXXXXXXX)\n");
            if built {
                script.push_str("if [ -f /var/lib/iii/build.manifest ]; then cp /var/lib/iii/build.manifest \"$IIISTATE/build.manifest\"; fi\n");
            }
            let (cleanup, copy) = local_worker::sealed_local_copy(built);
            script.push_str(&format!("{cleanup}\n{copy}\nrm -rf \"$IIISTATE\"\n"));
        } else {
            script.push_str(
                "(set -o pipefail; (cd \"$SRC\" && tar -cf - .) | (cd \"$WS\" && tar -xpf -))\n",
            );
        }
    }
    script.push_str("cd /workspace\n");
    if !built {
        let folders = mounts
            .iter()
            .filter(|mount| mount.read_only && mount.kind == SealMountKind::Directory)
            .map(|mount| (mount.host_path.as_str(), mount.guest_path.as_str()));
        let worker = match source {
            WorkerSource::Local { host_path, .. }
            | WorkerSource::Bundle { host_path, .. }
            | WorkerSource::Binary { host_path, .. } => Path::new(host_path),
        };
        let npm_lock = npm_lock::script(&npm_lock::names(worker, folders));
        script.push_str(&format!("{}\n{npm_lock}{}\n", p.setup_cmd, p.install_cmd));
    }
    script.push_str(&format!(
        "exec /bin/sh -c {}",
        local_worker::shell_quote(&p.run_cmd)
    ));
    vec![
        "/bin/sh".into(),
        "-c".into(),
        "if command -v bash >/dev/null; then exec bash -c \"$1\"; else exec sh -c \"$1\"; fi"
            .into(),
        "iii-sealed".into(),
        script,
    ]
}
