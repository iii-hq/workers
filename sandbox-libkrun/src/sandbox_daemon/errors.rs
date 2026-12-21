//! S* family error codes for the sandbox subsystem.
//!
//! Payload shape mirrors vm-worker's existing Stripe-style errors:
//! { type, code, message, docs_url, retryable }.

use serde_json::json;
use thiserror::Error;

/// Where `error.docs_url` points to: one anchor per S-code on the iii.dev
/// sandboxes page. The anchor test for that page lives in
/// `iii-sandbox-contract`.
const DOCS_BASE: &str = "https://iii.dev/docs/creating-workers/sandboxes#";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxErrorCode {
    S001,
    S002,
    S003,
    S004,
    S100,
    S101,
    S102,
    S200,
    S210,
    S211,
    S212,
    S213,
    S214,
    S215,
    S216,
    S217,
    S218,
    S219,
    S300,
    /// BoundaryUnavailable: `sandbox::create` asked for a boundary this host
    /// does not make. Since contract 1.7.
    S305,
    S400,
    S501,
    S502,
    S503,
    S504,
    S505,
    S506,
    S507,
    S508,
    S509,
}

impl SandboxErrorCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::S001 => "S001",
            Self::S002 => "S002",
            Self::S003 => "S003",
            Self::S004 => "S004",
            Self::S100 => "S100",
            Self::S101 => "S101",
            Self::S102 => "S102",
            Self::S200 => "S200",
            Self::S210 => "S210",
            Self::S211 => "S211",
            Self::S212 => "S212",
            Self::S213 => "S213",
            Self::S214 => "S214",
            Self::S215 => "S215",
            Self::S216 => "S216",
            Self::S217 => "S217",
            Self::S218 => "S218",
            Self::S219 => "S219",
            Self::S300 => "S300",
            Self::S305 => "S305",
            Self::S400 => "S400",
            Self::S501 => "S501",
            Self::S502 => "S502",
            Self::S503 => "S503",
            Self::S504 => "S504",
            Self::S505 => "S505",
            Self::S506 => "S506",
            Self::S507 => "S507",
            Self::S508 => "S508",
            Self::S509 => "S509",
        }
    }

    pub fn error_type(&self) -> &'static str {
        match self {
            Self::S001
            | Self::S002
            | Self::S003
            | Self::S004
            | Self::S501
            | Self::S502
            | Self::S503
            | Self::S504
            | Self::S505
            | Self::S508
            | Self::S509 => "validation",
            Self::S100 | Self::S400 => "config",
            Self::S101 => "internal",
            Self::S102 | Self::S218 | Self::S506 => "transient",
            Self::S200 | Self::S507 => "execution",
            Self::S210
            | Self::S211
            | Self::S212
            | Self::S213
            | Self::S214
            | Self::S215
            | Self::S216
            | Self::S217
            | Self::S219 => "filesystem",
            Self::S300 | Self::S305 => "platform",
        }
    }

    pub fn retryable(&self) -> bool {
        matches!(self, Self::S102 | Self::S218 | Self::S506)
    }

    /// The `docs_url` of an error with this code.
    pub fn docs_url(&self) -> String {
        format!("{DOCS_BASE}{}", self.as_str())
    }
}

#[derive(Debug, Error, Clone)]
pub enum SandboxError {
    #[error("invalid request: {0}")]
    InvalidRequest(String),

    #[error("sandbox not found: {0}")]
    NotFound(String),

    #[error("sandbox {0} is at its exec concurrency cap (max_concurrent_exec_per_sandbox)")]
    ConcurrentExec(String),

    #[error("sandbox already stopped: {0}")]
    AlreadyStopped(String),

    #[error(
        "image '{image}' not in catalog; valid presets are 'python' and 'node', or add a custom image via worker config (see S100 docs)"
    )]
    ImageNotInCatalog { image: String },

    #[error(
        "rootfs missing on disk for image '{image}'. Enable auto_install in the sandbox-libkrun config or pre-provision the sandbox image cache (see S101 docs)"
    )]
    RootfsMissing { image: String },

    #[error("auto-install failed for image '{image}': {reason}")]
    AutoInstallFailed { image: String, reason: String },

    #[error("exec timed out after {timeout_ms} ms")]
    ExecTimedOut { timeout_ms: u64 },

    /// S300 means the boundary itself failed to boot, a VM or a jail (or
    /// its shell socket became unreachable mid-session). The text names no
    /// boundary: the same variant serves both (F19). Per-exec spawn failures
    /// (`execve` ENOENT/ENOTDIR/EACCES on a healthy VM) must NOT use
    /// this variant — they surface as a normal `ExecResponse` with
    /// `exit_code: 127` (or `126`) per POSIX shell semantics. See
    /// `adapters.rs::classify_dispatcher_spawn_error`.
    #[error("boot failed: {0}")]
    BootFailed(String),

    /// S300 too (Rev 3.6d): the adapter's own state folder, or a folder
    /// above it, does not keep other users out. The host must fix the
    /// folder the message names; never a fault of the run's grants.
    #[error("adapter state folder refused: {0}")]
    StateFolderRefused(String),

    /// S305: the `boundary` of a `sandbox::create` is not one this host
    /// makes now; the message names the ones it makes.
    #[error("boundary unavailable: {0}")]
    BoundaryUnavailable(String),

    /// S305 too, with the same text: a grant's host folder or file is on a
    /// file system whose names or identities are not stable
    /// (`sealed::mounts::unstable_filesystem`, and overlayfs for a writable
    /// exact file). No boundary or root step fixes it: only another file
    /// system does, so it has its own `fix_note`.
    #[error("boundary unavailable: {0}")]
    UnsupportedFilesystem(String),

    /// S305 too (R8, macOS): a grant is in a folder that macOS privacy
    /// (TCC) keeps from this adapter (`sealed::platform::privacy_refusal`).
    /// Found before use, without a prompt; never a retry, never unsealed.
    #[error("boundary unavailable: {0}")]
    PrivacyProtected(String),

    #[error("resource limit exceeded: {0}")]
    ResourceLimit(String),

    /// Bad manifest, `host_path` outside the allowed roots, an invalid binary
    /// executable, or a binary source outside a build (`worker::prepare`,
    /// `worker::start` without `build`).
    #[error("worker source rejected: {0}")]
    SourceRejected(String),

    #[error("VM {vm_id} is busy: instance {instance} is preparing or running")]
    StateBusy { vm_id: String, instance: u64 },

    #[error("VM {vm_id} is on instance {found}, not {expected}")]
    InstanceMismatch {
        vm_id: String,
        expected: u64,
        found: u64,
    },

    #[error("no VM {0} on this adapter")]
    VmNotFound(String),

    #[error(
        "worker::* needs the project token this adapter was started with, or the token scoped to that VM"
    )]
    Unauthorized,

    /// A scoped token named a build directory another VM recorded: S505, as
    /// for any VM but its own.
    #[error("the token scoped to this VM cannot use this build directory: {0}")]
    BuildDirRefused(String),

    /// A scoped token asked for what only the project token may do: S505.
    #[error("the token scoped to this VM cannot {0}")]
    ScopeRefused(String),

    #[error("worker prepare failed: {0}")]
    PrepareFailed(String),

    /// `scripts.setup`/`scripts.install` exited non-zero, or the image could not be
    /// written; the message carries the tail of the output.
    #[error("worker build failed: {0}")]
    BuildFailed(String),

    /// `worker::start.build.build_id` does not match the image in `build_dir`.
    #[error("build mismatch: {0}")]
    BuildMismatch(String),

    /// A build of this VM (its `state_key`) is already running.
    #[error("a build of VM {0} is already running")]
    BuildInProgress(String),

    // FS variants. Display impls now carry a kind prefix so a consumer
    // that surfaces only the raw string (logs, debug output, an agent
    // tool-call response that drops the structured envelope) still sees
    // what went wrong — not just a bare path. The wire-level `type` and
    // `code` fields produced by `to_payload` remain authoritative; this
    // change only affects the human-readable Display rendering.
    #[error("{0}")]
    FsInvalidRequest(String),

    #[error("file not found: {path}")]
    FsNotFound { path: String },

    /// Specialisation of `FsNotFound` for the case where the in-VM shell
    /// reports that an INTERMEDIATE directory on the target path is
    /// missing. Same wire S-code (S211), but its `fix_hint` returns a
    /// structured payload (`{ "parents": true }`) the agent can merge into
    /// the original request and resubmit. Splitting this out from the
    /// generic FsNotFound keeps `fix` honest: target-missing still
    /// returns `null` because the recovery depends on caller intent, but
    /// parent-missing has a single canonical fix every time.
    #[error("parent directory not found: {path}")]
    FsParentNotFound { path: String },

    #[error("not a directory or wrong type: {path}")]
    FsWrongType { path: String },

    #[error("already exists: {path}")]
    FsAlreadyExists { path: String },

    #[error("directory not empty: {path}")]
    FsNotEmpty { path: String },

    #[error("permission denied: {0}")]
    FsPermission(String),

    #[error("fs i/o error: {0}")]
    FsIo(String),

    #[error("invalid regex pattern: {0}")]
    FsRegex(String),

    #[error("fs channel aborted: {0}")]
    FsChannelAborted(String),

    #[error(
        "fs operation unsupported by this sandbox supervisor; upgrade sandbox-libkrun to enable the fs::* functions (see S219 docs)"
    )]
    FsUnsupported,

    /// Wrapper produced by sandbox::run when a sub-step (create / fs::write /
    /// exec / stop) fails. Preserves the inner error's S-code on the wire
    /// (via `code()` below) while adding structured step + sandbox_id
    /// attribution to the `fix` payload, so agents that need to identify
    /// which step failed don't have to substring-match the message.
    ///
    /// The `inner_code` is the originating variant's `SandboxErrorCode`;
    /// `to_payload` emits that as the top-level `code`/`type`, with this
    /// wrapper showing up only inside `fix.context`.
    #[error("during sandbox::run step `{step}` (sandbox_id={sandbox_id}): {message}")]
    RunStepFailed {
        step: String,
        sandbox_id: String,
        message: String,
        inner_code: SandboxErrorCode,
    },
}

impl SandboxError {
    // Code assignments are the wire ABI surfaced to SDK callers via the
    // flat `{type, code, message, docs_url, retryable}` payload they
    // receive from `iii.call()`. The `sdk_contract_mapping` test
    // pins this mapping; changing any arm below silently changes the
    // S-code every SDK user sees.
    pub fn code(&self) -> SandboxErrorCode {
        match self {
            Self::InvalidRequest(_) => SandboxErrorCode::S001,
            Self::NotFound(_) => SandboxErrorCode::S002,
            Self::ConcurrentExec(_) => SandboxErrorCode::S003,
            Self::AlreadyStopped(_) => SandboxErrorCode::S004,
            Self::ImageNotInCatalog { .. } => SandboxErrorCode::S100,
            Self::RootfsMissing { .. } => SandboxErrorCode::S101,
            Self::AutoInstallFailed { .. } => SandboxErrorCode::S102,
            Self::ExecTimedOut { .. } => SandboxErrorCode::S200,
            Self::FsInvalidRequest(_) => SandboxErrorCode::S210,
            Self::FsNotFound { .. } | Self::FsParentNotFound { .. } => SandboxErrorCode::S211,
            Self::FsWrongType { .. } => SandboxErrorCode::S212,
            Self::FsAlreadyExists { .. } => SandboxErrorCode::S213,
            Self::FsNotEmpty { .. } => SandboxErrorCode::S214,
            Self::FsPermission(_) => SandboxErrorCode::S215,
            Self::FsIo(_) => SandboxErrorCode::S216,
            Self::FsRegex(_) => SandboxErrorCode::S217,
            Self::FsChannelAborted(_) => SandboxErrorCode::S218,
            Self::FsUnsupported => SandboxErrorCode::S219,
            Self::BootFailed(_) | Self::StateFolderRefused(_) => SandboxErrorCode::S300,
            Self::BoundaryUnavailable(_)
            | Self::UnsupportedFilesystem(_)
            | Self::PrivacyProtected(_) => SandboxErrorCode::S305,
            Self::ResourceLimit(_) => SandboxErrorCode::S400,
            Self::SourceRejected(_) => SandboxErrorCode::S501,
            Self::StateBusy { .. } => SandboxErrorCode::S502,
            Self::InstanceMismatch { .. } => SandboxErrorCode::S503,
            Self::VmNotFound(_) => SandboxErrorCode::S504,
            Self::Unauthorized | Self::BuildDirRefused(_) | Self::ScopeRefused(_) => {
                SandboxErrorCode::S505
            }
            Self::PrepareFailed(_) => SandboxErrorCode::S506,
            Self::BuildFailed(_) => SandboxErrorCode::S507,
            Self::BuildMismatch(_) => SandboxErrorCode::S508,
            Self::BuildInProgress(_) => SandboxErrorCode::S509,
            // RunStepFailed transparently carries the inner code so the
            // wire-level type/code identify the actual failure category;
            // step + sandbox_id attribution lives in fix.context.
            Self::RunStepFailed { inner_code, .. } => *inner_code,
        }
    }

    pub fn to_payload(&self) -> serde_json::Value {
        let code = self.code();
        let (mut fix, fix_note) = self.fix_hint();

        // sandbox::run sub-step attribution. When the error originated
        // inside sandbox::run, fix.context carries the structured step
        // name and sandbox_id so agents don't have to grep the message.
        // We promote `fix` from None to Some({...}) just for this case;
        // other variants keep whatever fix_hint produced.
        if let Self::RunStepFailed {
            step,
            sandbox_id,
            inner_code,
            ..
        } = self
        {
            fix = Some(json!({
                "context": format!("during sandbox::run step `{step}`"),
                "sandbox_id": sandbox_id,
                "inner_code": inner_code.as_str(),
            }));
        }

        json!({
            "type": code.error_type(),
            "code": code.as_str(),
            "message": self.to_string(),
            "docs_url": code.docs_url(),
            "retryable": code.retryable(),
            // Magical-moment field (D4). When non-null, contains a JSON
            // payload the caller can resubmit verbatim as the next call.
            // For RunStepFailed (E2), `fix.context` names which step
            // inside sandbox::run failed and the sandbox_id (so a caller
            // with keep_sandbox:true can clean up). Null when the error
            // has no machine-fixable shape (boot failed, allowlist
            // mismatch, etc.); `fix_note` then explains why.
            "fix": fix,
            "fix_note": fix_note,
        })
    }

    /// Returns `(fix, note)` for `to_payload`'s `fix`/`fix_note` fields.
    ///
    /// `fix` is a JSON payload the caller can resubmit verbatim if known.
    /// Returning `None` here yields `"fix": null` on the wire, with `note`
    /// explaining why the error has no auto-fix (operator-config-driven,
    /// platform failure, capacity, etc.) so agents know not to retry blindly.
    ///
    /// Today we surface a fix only for the most common SDK-side mistake
    /// — `S001 InvalidRequest` carrying our `cmd must be a single binary`
    /// or `cmd contains whitespace AND args is set` hint. Other variants
    /// return `fix: null`. Future improvements may extend coverage as
    /// real agent-failure logs identify high-value targets.
    fn fix_hint(&self) -> (Option<serde_json::Value>, Option<&'static str>) {
        match self {
            // Shell-line input the validator can normalise to argv. We
            // could try to construct a literal `fix` payload here, but
            // shape-resolving without the original request is fragile;
            // the prose message already names the canonical fix. Leave
            // `fix: null` with a pointer note rather than a guessed
            // payload that could collide with an unrelated `args` field.
            Self::InvalidRequest(_) => (None, Some("see message: examples are inline")),
            Self::ImageNotInCatalog { .. } => (
                None,
                Some(
                    "set `image` to a listed value or add it to the adapter's custom_images config",
                ),
            ),
            Self::RootfsMissing { .. } => (
                None,
                Some(
                    "operator action required: enable auto_install or pre-provision the sandbox image cache",
                ),
            ),
            Self::AutoInstallFailed { .. } => (None, Some("transient: retry after a short delay")),
            Self::ExecTimedOut { .. } => (
                None,
                Some("raise `timeout_ms` on the exec call or split the work into smaller steps"),
            ),
            Self::ConcurrentExec(_) => (
                None,
                Some(
                    "this sandbox already has max_concurrent_exec_per_sandbox execs running \
                     (default 4); execs run concurrently but are capped, because the guest \
                     defaults to 1 vCPU and 512 MB and enough simultaneous interpreters OOM it. \
                     If those in-flight execs are long-running or FOREGROUND processes (a server, \
                     `npm install`, a build/watch), waiting will NOT free a slot — each holds \
                     until it exits or hits its timeout_ms (default 300s). Detach servers with \
                     `nohup <cmd> > /tmp/out.log 2>&1 &` and read progress via sandbox::fs::read, \
                     or sandbox::stop + sandbox::create to reset. Retry-after-wait only helps for \
                     short commands.",
                ),
            ),
            Self::AlreadyStopped(_) | Self::NotFound(_) => (
                None,
                Some("the sandbox is gone; call sandbox::create first"),
            ),
            Self::BootFailed(_) | Self::ResourceLimit(_) => {
                (None, Some("platform-level failure; not auto-recoverable"))
            }
            Self::StateFolderRefused(_) => (
                None,
                Some(
                    "operator action required: fix the folder the message names as it says, \
                     then start again",
                ),
            ),
            Self::BoundaryUnavailable(_) => (
                None,
                Some(
                    "pick a boundary that adapter::info lists, or omit `boundary`. When it \
                     lists none, the host must offer one: read-write /dev/kvm for `vm`, or a \
                     Linux jail. On a host that restricts user namespaces (Ubuntu 24.04 and \
                     later), `jail` and sealed workers on both boundaries need the root step \
                     `sudo <adapter folder>/iii-door install` once; adapter::info \
                     seal_unavailable says when it is needed and why",
                ),
            ),
            // R8 (owner decision Q4): on macOS only a local APFS volume.
            #[cfg(target_os = "macos")]
            Self::UnsupportedFilesystem(_) => (
                None,
                Some(
                    "operator action required: a sealed grant needs a local APFS volume \
                     (case-sensitive or not). Move the granted folder or file to one (the \
                     startup disk, or a local APFS disk image), then start again. The grant \
                     must stay under the project root (Compose's directory), or a host root \
                     when no project root is set. The adapter refuses HFS+, exFAT, FAT32/msdos, \
                     SMB, NFS, AFP, WebDAV and FUSE (macFUSE, FUSE-T) for every grant, \
                     read-only too; the project folder and unsealed workers are not checked",
                ),
            ),
            #[cfg(not(target_os = "macos"))]
            Self::UnsupportedFilesystem(_) => (
                None,
                Some(
                    "operator action required: put the granted folder or file on a file system \
                     with stable names and identities (ext4, xfs, btrfs or tmpfs, for example), \
                     then start again. The grant must stay under the project root (Compose's \
                     directory), or a host root when no project root is set: move it to such a \
                     folder, or mount such a file system at the granted path. The adapter \
                     refuses vfat/msdos, exfat, cifs, smb, smb2, ntfs, ntfs3 and FUSE for every \
                     grant, read-only too, and overlayfs for a writable exact file. Another \
                     boundary, /dev/kvm or the root step does not change this",
                ),
            ),
            Self::PrivacyProtected(_) => (
                None,
                Some(
                    "operator action required: macOS privacy settings (TCC) keep the adapter out \
                     of the granted folder. Give Full Disk Access to the app that runs Compose \
                     (System Settings > Privacy & Security > Full Disk Access), or move the \
                     folder out of Desktop, Documents, Downloads, iCloud Drive or a removable \
                     volume, then start again",
                ),
            ),
            // S502/S503 carry the live VM so Compose can stop that instance
            // and retry once.
            Self::StateBusy { vm_id, instance } => {
                (Some(json!({ "vm_id": vm_id, "instance": instance })), None)
            }
            Self::InstanceMismatch { vm_id, found, .. } => {
                (Some(json!({ "vm_id": vm_id, "instance": found })), None)
            }
            Self::SourceRejected(_) => (None, None),
            Self::VmNotFound(_) => (
                None,
                Some(
                    "destroyed, never started on this adapter, or lost in an adapter restart; start the VM again",
                ),
            ),
            Self::Unauthorized => (
                None,
                Some("call worker::* through Compose, which passes the token"),
            ),
            Self::BuildDirRefused(_) => (
                None,
                Some(
                    "another VM of the project recorded this build directory: destroy that VM, \
                     or delete its build-dir record, or call with the project token",
                ),
            ),
            Self::ScopeRefused(_) => (None, Some("only the project token may do this")),
            Self::PrepareFailed(_) => (None, Some("transient: retry after a short delay")),
            Self::BuildFailed(_) => (
                None,
                Some("fix the step the output tail names, then build again"),
            ),
            Self::BuildMismatch(_) => (
                None,
                Some("rebuild the container (iii sandbox build <container>), then start it"),
            ),
            Self::BuildInProgress(_) => (
                None,
                Some("wait for the running build to end, or stop its caller to cancel it"),
            ),
            // Parent directory missing on a write/mkdir: the fix is a
            // single boolean. Emit a structured `fix` payload the agent
            // can merge into the original request and resubmit verbatim,
            // plus a fix_note so the same recipe is readable in logs.
            Self::FsParentNotFound { .. } => (
                Some(json!({ "parents": true })),
                Some(
                    "merge `fix` into the original request and resubmit: `parents: true` auto-creates missing intermediate directories",
                ),
            ),
            // Other FS variants. The fix is usually obvious from the path;
            // the structured envelope plus prose message together suffice.
            // Treat them as "no machine-fixable shape" by default.
            Self::FsInvalidRequest(_)
            | Self::FsNotFound { .. }
            | Self::FsWrongType { .. }
            | Self::FsAlreadyExists { .. }
            | Self::FsNotEmpty { .. }
            | Self::FsPermission(_)
            | Self::FsIo(_)
            | Self::FsRegex(_)
            | Self::FsChannelAborted(_)
            | Self::FsUnsupported => (None, None),
            // RunStepFailed's fix is set explicitly in to_payload above
            // (with structured context); this arm is the no-op default.
            Self::RunStepFailed { .. } => (None, None),
        }
    }

    pub fn image_not_in_catalog(image: impl Into<String>) -> Self {
        Self::ImageNotInCatalog {
            image: image.into(),
        }
    }

    pub fn auto_install_failed(image: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::AutoInstallFailed {
            image: image.into(),
            reason: reason.into(),
        }
    }

    pub fn exec_timed_out(timeout_ms: u64) -> Self {
        Self::ExecTimedOut { timeout_ms }
    }

    /// Construct an `FsNotFound` error for `path`.
    pub fn fs_not_found(path: impl Into<String>) -> Self {
        Self::FsNotFound { path: path.into() }
    }

    /// Construct an `FsWrongType` error for `path`.
    pub fn fs_wrong_type(path: impl Into<String>) -> Self {
        Self::FsWrongType { path: path.into() }
    }

    /// Construct an `FsAlreadyExists` error for `path`.
    pub fn fs_already_exists(path: impl Into<String>) -> Self {
        Self::FsAlreadyExists { path: path.into() }
    }

    /// Construct an `FsNotEmpty` error for `path`.
    pub fn fs_not_empty(path: impl Into<String>) -> Self {
        Self::FsNotEmpty { path: path.into() }
    }

    /// Classify a `std::io::Error` into the closest S21x variant. Callers
    /// use this when bubbling `std::fs` / `tokio::fs` errors out of a
    /// supervisor handler so the wire-level S-code is stable.
    pub fn from_io(path: &str, err: std::io::Error) -> Self {
        match err.kind() {
            std::io::ErrorKind::NotFound => Self::fs_not_found(path),
            std::io::ErrorKind::AlreadyExists => Self::fs_already_exists(path),
            std::io::ErrorKind::PermissionDenied => Self::FsPermission(format!("{path}: {err}")),
            _ => Self::FsIo(format!("{path}: {err}")),
        }
    }
}

/// Display-as-JSON wire adapter for `RegisterFunction::new_async`.
///
/// The `sandbox::*` wire contract is the structured payload produced by
/// [`SandboxError::to_payload`] (`code`/`type`/`message`/`docs_url`/
/// `retryable`). `Display` emits that JSON, and the `From` impl below wraps
/// it in the SDK error, so callers (CLI, agents, engine clients) see the
/// same body they did when handlers wrote
/// `Error::Handler(serde_json::to_string(&e.to_payload())…)` by hand.
///
/// SDK contract dependency: the SDK's `error_body` turns that error into the
/// wire body. `sealed_calls_through_the_engine_reach_the_handler` runs the
/// real SDK dispatch and pins the result; re-audit this adapter whenever
/// `iii-sdk`'s handler-error path changes.
pub struct SandboxErrorWire(pub SandboxError);

impl From<SandboxError> for SandboxErrorWire {
    fn from(err: SandboxError) -> Self {
        SandboxErrorWire(err)
    }
}

impl std::fmt::Display for SandboxErrorWire {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Falls back to the inner `thiserror` Display only if the JSON
        // payload itself cannot be serialized — matching the
        // `unwrap_or_else(|_| e.to_string())` branch of the legacy
        // hand-written handlers.
        match serde_json::to_string(&self.0.to_payload()) {
            Ok(json) => f.write_str(&json),
            Err(_) => std::fmt::Display::fmt(&self.0, f),
        }
    }
}

impl std::fmt::Debug for SandboxErrorWire {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.0, f)
    }
}

/// The wire error the contract names: `invocation_failed`, message
/// `handler error: {json}`. `Remote`, not `Handler`: for `Handler` the SDK
/// adds a backtrace of its own dispatch to the error body, and a refusal is
/// an answer, not a crash. The backtrace stays on the adapter's own span.
impl From<SandboxErrorWire> for iii_sdk::Error {
    fn from(err: SandboxErrorWire) -> Self {
        iii_sdk::Error::Remote {
            code: "invocation_failed".to_string(),
            message: format!("handler error: {err}"),
            stacktrace: None,
        }
    }
}

/// Top-level field the engine adds to the input of every call a worker makes
/// (Compose's included): transport metadata, not part of any request.
pub const ENGINE_CALLER_FIELD: &str = "_caller_worker_id";

/// A handler's request, decoded by the handler instead of the SDK.
///
/// `RegisterFunction::new_async` decodes a typed argument before the handler
/// runs and answers a failure as a bare `serialization error`, with no S-code.
/// Taking `Payload<T>` instead keeps that failure for [`Payload::decode`],
/// which answers S001 like every other invalid request. The advertised
/// request schema is `T`'s. Every registered function decodes through it, so
/// it is also where [`ENGINE_CALLER_FIELD`] goes.
pub struct Payload<T>(pub Result<T, serde_json::Error>);

impl<T> Payload<T> {
    pub fn decode(self) -> Result<T, SandboxErrorWire> {
        self.0
            .map_err(|e| SandboxErrorWire(SandboxError::InvalidRequest(e.to_string())))
    }
}

impl<'de, T: serde::de::DeserializeOwned> serde::Deserialize<'de> for Payload<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // Any JSON value decodes, so the SDK always reaches the handler.
        let mut value = serde_json::Value::deserialize(d)?;
        // A strict request (`deny_unknown_fields`) would refuse the engine's
        // stamp. Only that top-level field goes; any other is still refused.
        if let Some(input) = value.as_object_mut() {
            input.remove(ENGINE_CALLER_FIELD);
        }
        Ok(Self(serde_json::from_value(value)))
    }
}

impl<T: schemars::JsonSchema> schemars::JsonSchema for Payload<T> {
    fn is_referenceable() -> bool {
        T::is_referenceable()
    }

    fn schema_name() -> String {
        T::schema_name()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        T::schema_id()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        T::json_schema(generator)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s100_serializes_with_inline_fix() {
        let err = SandboxError::image_not_in_catalog("dangerous-image");
        let payload = err.to_payload();
        assert_eq!(payload["code"], "S100");
        assert_eq!(payload["type"], "config");
        assert!(
            payload["message"]
                .as_str()
                .unwrap()
                .contains("dangerous-image")
        );
        assert!(payload["message"].as_str().unwrap().contains("python"));
        assert_eq!(payload["retryable"], false);
    }

    #[test]
    fn fs_parent_not_found_emits_structured_fix_with_parents_true() {
        // The highest-leverage S211 case: an agent wrote to /workspace/x.js
        // and the parent didn't exist. The daemon must surface a
        // structured `fix` payload the agent can merge verbatim — this
        // is the "magical moment" for fs::write/mkdir error UX.
        let err = SandboxError::FsParentNotFound {
            path: "parent not found: /workspace".into(),
        };
        let payload = err.to_payload();

        // Same wire S-code as a plain FsNotFound.
        assert_eq!(payload["code"], "S211");
        assert_eq!(payload["type"], "filesystem");

        // The magical moment: fix is non-null and resubmittable.
        let fix = &payload["fix"];
        assert!(fix.is_object(), "fix must be a structured object");
        assert_eq!(fix["parents"], true);

        // fix_note explains how to use the fix payload.
        let note = payload["fix_note"].as_str().expect("fix_note set");
        assert!(
            note.contains("parents: true"),
            "fix_note must mention `parents: true`, got: {note}"
        );
        assert!(
            note.contains("merge"),
            "fix_note must tell the agent to merge into the original request"
        );
    }

    #[test]
    fn fs_not_found_target_missing_still_returns_null_fix() {
        // Inverse pin: when the TARGET path is missing (not a parent), the
        // recovery depends on caller intent (was the path wrong? was the
        // file already deleted?), so `fix` stays null. We don't want to
        // bait agents into a wrong retry by emitting `{ parents: true }`
        // for every S211.
        let err = SandboxError::fs_not_found("/workspace/missing.js");
        let payload = err.to_payload();

        assert_eq!(payload["code"], "S211");
        assert_eq!(payload["type"], "filesystem");
        assert!(payload["fix"].is_null());
        assert!(payload["fix_note"].is_null());
    }

    #[test]
    fn run_step_failed_emits_structured_fix_context() {
        // RunStepFailed wraps a sub-step error from sandbox::run with
        // structured attribution. The wire-level S-code transparently
        // carries the inner code so agents see the actual failure
        // category; the step + sandbox_id live in fix.context for
        // machine-readable handling.
        let err = SandboxError::RunStepFailed {
            step: "fs::write (code)".to_string(),
            sandbox_id: "11111111-2222-3333-4444-555555555555".to_string(),
            message: "permission denied: /tmp/run.py".to_string(),
            inner_code: SandboxErrorCode::S215,
        };
        let payload = err.to_payload();

        // Inner code surfaces as the top-level S-code; the wrapper is
        // invisible at the wire level except via fix.context.
        assert_eq!(payload["code"], "S215");
        assert_eq!(payload["type"], "filesystem");

        let fix = &payload["fix"];
        assert!(fix.is_object(), "fix must be a structured object, not null");
        assert_eq!(
            fix["context"],
            "during sandbox::run step `fs::write (code)`"
        );
        assert_eq!(fix["sandbox_id"], "11111111-2222-3333-4444-555555555555");
        assert_eq!(fix["inner_code"], "S215");

        // Message round-trips the inner error verbatim with a step prefix.
        let message = payload["message"].as_str().unwrap();
        assert!(
            message.contains("fs::write (code)") && message.contains("permission denied"),
            "message must show both the step and the inner cause; got {message:?}"
        );
    }

    #[test]
    fn s102_serializes_retryable_true() {
        let err = SandboxError::auto_install_failed("python", "network down");
        let payload = err.to_payload();
        assert_eq!(payload["code"], "S102");
        assert_eq!(payload["retryable"], true);
    }

    #[test]
    fn s200_timeout_code() {
        let err = SandboxError::exec_timed_out(30_000);
        let payload = err.to_payload();
        assert_eq!(payload["code"], "S200");
    }

    #[test]
    fn s400_resource_limit_is_config_type() {
        let err = SandboxError::ResourceLimit("cpu cap".into());
        let payload = err.to_payload();
        assert_eq!(payload["code"], "S400");
        assert_eq!(payload["type"], "config");
    }

    #[test]
    fn fs_codes_serialize_with_filesystem_type() {
        let err = SandboxError::FsNotFound {
            path: "/missing".into(),
        };
        let payload = err.to_payload();
        assert_eq!(payload["code"], "S211");
        assert_eq!(payload["type"], "filesystem");
        assert_eq!(payload["retryable"], false);
    }

    #[test]
    fn fs_channel_aborted_is_retryable() {
        let err = SandboxError::FsChannelAborted("closed early".into());
        let payload = err.to_payload();
        assert_eq!(payload["code"], "S218");
        assert_eq!(payload["retryable"], true);
    }

    #[test]
    fn s305_says_what_to_do_when_the_host_offers_no_boundary() {
        let err = SandboxError::BoundaryUnavailable(
            "this host cannot make a sandbox; it makes: none".into(),
        );
        let payload = err.to_payload();
        assert_eq!(payload["code"], "S305");
        let note = payload["fix_note"].as_str().unwrap();
        assert!(note.contains("omit `boundary`"), "{note}");
        assert!(note.contains("/dev/kvm"), "{note}");
        assert!(
            note.contains("sudo <adapter folder>/iii-door install"),
            "{note}"
        );
        assert!(note.contains("seal_unavailable"), "{note}");
        // One root step for both boundaries: the v1 step is gone.
        assert!(!note.contains("iii-jail install"), "{note}");
        assert!(!note.contains("iii-sealed-vmm"), "{note}");
    }

    /// R8 (Q4): on macOS the remedy is a local APFS volume.
    #[cfg(target_os = "macos")]
    #[test]
    fn s305_for_a_grant_off_local_apfs_names_its_own_remedy() {
        let text = "folder grant at guest path /data/in: a sealed grant needs a local APFS \
                    volume (this one is exfat)";
        let fs = SandboxError::UnsupportedFilesystem(text.into()).to_payload();
        assert_eq!(fs["code"], "S305");
        assert_eq!(fs["message"], format!("boundary unavailable: {text}"));
        let note = fs["fix_note"].as_str().unwrap();
        assert!(
            note.starts_with("operator action required: a sealed grant needs a local APFS volume"),
            "{note}"
        );
        for name in ["HFS+", "exFAT", "FAT32", "SMB", "NFS", "FUSE"] {
            assert!(note.contains(name), "{name}: {note}");
        }
    }

    /// F18 (smoke case 82): an unstable file system is S305 with the same
    /// type and text as any S305, but its own remedy.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn s305_for_an_unstable_file_system_names_its_own_remedy() {
        let text = "folder grant at guest path /data/in: filesystem exfat is not supported \
                    (names and identities are not stable)";
        let fs = SandboxError::UnsupportedFilesystem(text.into()).to_payload();
        let boundary = SandboxError::BoundaryUnavailable(text.into()).to_payload();
        for key in ["type", "code", "message", "retryable", "fix"] {
            assert_eq!(fs[key], boundary[key], "{key}");
        }
        assert_eq!(fs["message"], format!("boundary unavailable: {text}"));
        let note = fs["fix_note"].as_str().unwrap();
        assert!(
            note.starts_with(
                "operator action required: put the granted folder or file on a file system"
            ),
            "{note}"
        );
        for name in [
            "vfat/msdos",
            "exfat",
            "cifs",
            "smb2",
            "ntfs3",
            "FUSE",
            "overlayfs",
        ] {
            assert!(note.contains(name), "{name}: {note}");
        }
        assert!(!note.contains("pick a boundary"), "{note}");
        assert!(!note.contains("iii-jail install"), "{note}");
        assert!(!note.contains("iii-door install"), "{note}");
    }

    /// F19: an S300 names no boundary, so a jail's refusal never reads as
    /// a VM's.
    #[test]
    fn a_boot_failure_names_no_boundary() {
        let payload = SandboxError::BootFailed(
            "the jail refuses the adapter's supplementary groups 4".into(),
        )
        .to_payload();
        assert_eq!(payload["code"], "S300");
        let message = payload["message"].as_str().unwrap();
        assert_eq!(
            message,
            "boot failed: the jail refuses the adapter's supplementary groups 4"
        );
        assert!(!message.contains("VM"), "{message}");
    }

    #[test]
    fn fs_unsupported_surfaces_version_hint() {
        let err = SandboxError::FsUnsupported;
        let payload = err.to_payload();
        assert_eq!(payload["code"], "S219");
        assert!(payload["message"].as_str().unwrap().contains("supervisor"));
    }

    #[test]
    fn fs_contract_mapping() {
        let cases: &[(SandboxError, &str)] = &[
            (SandboxError::FsInvalidRequest("bad mode".into()), "S210"),
            (SandboxError::FsNotFound { path: "x".into() }, "S211"),
            (SandboxError::FsWrongType { path: "x".into() }, "S212"),
            (SandboxError::FsAlreadyExists { path: "x".into() }, "S213"),
            (SandboxError::FsNotEmpty { path: "x".into() }, "S214"),
            (SandboxError::FsPermission("x".into()), "S215"),
            (SandboxError::FsIo("x".into()), "S216"),
            (SandboxError::FsRegex("x".into()), "S217"),
            (SandboxError::FsChannelAborted("x".into()), "S218"),
            (SandboxError::FsUnsupported, "S219"),
        ];
        for (err, expected) in cases {
            assert_eq!(err.code().as_str(), *expected, "case: {err:?}");
        }
    }

    /// Wire ABI pin. SDKs receive the flat `to_payload()` shape via
    /// `iii.call()`; the S-codes below are the stable surface callers
    /// branch on. Changing any row silently renumbers the error every
    /// Node / Python / Rust caller sees.
    #[test]
    fn sdk_contract_mapping() {
        let cases: &[(SandboxError, &str)] = &[
            (SandboxError::InvalidRequest("x".into()), "S001"),
            (SandboxError::NotFound("x".into()), "S002"),
            (SandboxError::ConcurrentExec("x".into()), "S003"),
            (SandboxError::AlreadyStopped("x".into()), "S004"),
            (SandboxError::image_not_in_catalog("x"), "S100"),
            (SandboxError::RootfsMissing { image: "x".into() }, "S101"),
            (SandboxError::auto_install_failed("x", "y"), "S102"),
            (SandboxError::exec_timed_out(1), "S200"),
            (SandboxError::BootFailed("x".into()), "S300"),
            (SandboxError::StateFolderRefused("x".into()), "S300"),
            (SandboxError::BoundaryUnavailable("x".into()), "S305"),
            (SandboxError::UnsupportedFilesystem("x".into()), "S305"),
            (SandboxError::PrivacyProtected("x".into()), "S305"),
            (SandboxError::ResourceLimit("x".into()), "S400"),
        ];
        for (err, expected) in cases {
            assert_eq!(
                err.code().as_str(),
                *expected,
                "variant {err:?} expected to serialize with code {expected}"
            );
        }
    }

    #[test]
    fn adapter_worker_errors_keep_their_message_and_fix_note() {
        let cases: &[(SandboxError, &str, Option<&str>)] = &[
            (
                SandboxError::SourceRejected("x".into()),
                "worker source rejected: x",
                None,
            ),
            (
                SandboxError::StateBusy {
                    vm_id: "v".into(),
                    instance: 3,
                },
                "VM v is busy: instance 3 is preparing or running",
                None,
            ),
            (
                SandboxError::InstanceMismatch {
                    vm_id: "v".into(),
                    expected: 1,
                    found: 2,
                },
                "VM v is on instance 2, not 1",
                None,
            ),
            (
                SandboxError::VmNotFound("v".into()),
                "no VM v on this adapter",
                Some(
                    "destroyed, never started on this adapter, or lost in an adapter restart; start the VM again",
                ),
            ),
            (
                SandboxError::Unauthorized,
                "worker::* needs the project token this adapter was started with, or the token scoped to that VM",
                Some("call worker::* through Compose, which passes the token"),
            ),
            (
                SandboxError::ScopeRefused("x".into()),
                "the token scoped to this VM cannot x",
                Some("only the project token may do this"),
            ),
            (
                SandboxError::BuildDirRefused("x".into()),
                "the token scoped to this VM cannot use this build directory: x",
                Some(
                    "another VM of the project recorded this build directory: destroy that VM, \
                     or delete its build-dir record, or call with the project token",
                ),
            ),
            (
                SandboxError::PrepareFailed("x".into()),
                "worker prepare failed: x",
                Some("transient: retry after a short delay"),
            ),
            (
                SandboxError::BuildFailed("x".into()),
                "worker build failed: x",
                Some("fix the step the output tail names, then build again"),
            ),
            (
                SandboxError::BuildMismatch("x".into()),
                "build mismatch: x",
                Some("rebuild the container (iii sandbox build <container>), then start it"),
            ),
            (
                SandboxError::BuildInProgress("v".into()),
                "a build of VM v is already running",
                Some("wait for the running build to end, or stop its caller to cancel it"),
            ),
        ];
        for (err, message, note) in cases {
            let p = err.to_payload();
            assert_eq!(p["message"], *message, "{err:?}");
            assert_eq!(p["fix_note"].as_str(), *note, "{err:?}");
        }
    }

    /// Pins the wire format `RegisterFunction::new_async` callers see for
    /// `sandbox::*` errors. Before the migration, handlers wrote
    /// `Error::Handler(serde_json::to_string(&e.to_payload())…)`
    /// directly; after, they `map_err` into `SandboxErrorWire`, whose
    /// `Display` the `From` impl sends. This test asserts both
    /// paths produce the same JSON bytes, so callers branching on
    /// `code` / `type` / `retryable` keep working.
    #[test]
    fn sandbox_error_wire_display_matches_to_payload_json() {
        let cases: &[SandboxError] = &[
            SandboxError::InvalidRequest("cmd must be a single binary".into()),
            SandboxError::NotFound("11111111-1111-1111-1111-111111111111".into()),
            SandboxError::ExecTimedOut { timeout_ms: 1500 },
            SandboxError::FsUnsupported,
        ];
        for err in cases {
            let expected = serde_json::to_string(&err.to_payload()).unwrap();
            let actual = SandboxErrorWire(err.clone()).to_string();
            assert_eq!(actual, expected, "wire format drift for {err:?}");
            // And the embedded code stays parseable by clients.
            let parsed: serde_json::Value = serde_json::from_str(&actual).unwrap();
            assert_eq!(parsed["code"], err.code().as_str());
        }
    }

    /// An S-code refusal is an answer, not a crash: the SDK error keeps the
    /// wire code and message (`invocation_failed`, `handler error: {json}`)
    /// and has no stacktrace, so the SDK sends the caller no backtrace.
    #[test]
    fn sandbox_error_wire_into_sdk_error_carries_no_stacktrace() {
        let cases: &[SandboxError] = &[
            SandboxError::BoundaryUnavailable(
                "a matching local read-only artifact is unavailable for this boundary".into(),
            ),
            SandboxError::InvalidRequest("cmd must be a single binary".into()),
            SandboxError::Unauthorized,
        ];
        for err in cases {
            let json = SandboxErrorWire(err.clone()).to_string();
            match iii_sdk::Error::from(SandboxErrorWire(err.clone())) {
                iii_sdk::Error::Remote {
                    code,
                    message,
                    stacktrace,
                } => {
                    assert_eq!(code, "invocation_failed", "{err:?}");
                    // The prefix the contract's `code_of` names.
                    assert_eq!(message, format!("handler error: {json}"), "{err:?}");
                    assert_eq!(stacktrace, None, "{err:?}");
                }
                other => panic!("{err:?} became {other:?}"),
            }
        }
    }
}
