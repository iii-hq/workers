// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! The adapter's own copies of the sandbox contract's info and worker-VM types,
//! its scoped token and `validate_mounts` (`iii-sandbox-contract`, `info.rs` and
//! `worker.rs`). They are copies, not a dependency; `tests/wire_examples.rs` pins
//! them to the contract's `wire_examples.json` and `scoped_auth.json`, and the
//! tests below repeat the contract's cases of `validate_mounts`. `RouterInfo` is
//! not copied: only the router answers it.

mod seal;
pub use seal::*;

use hmac::{Hmac, KeyInit, Mac};
use iii_sdk::protocol::StreamChannelRef;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::BTreeMap;

pub const CONTRACT_MAJOR: u32 = 1;
pub const CONTRACT_MINOR: u32 = 8;

/// `worker::*` accepts a token scoped to one VM, [`scoped_auth_token`], besides the
/// project token. Since contract 1.2.
pub const FEATURE_SCOPED_AUTH: &str = "worker.scoped_auth";
/// The adapter stops a VM whose last log follower is gone and that no client reattaches to
/// within its grace. Since contract 1.2.
pub const FEATURE_LEASE: &str = "worker.lease";
/// `worker::logs` honours [`WorkerLogsRequest::from_end`]. Since contract 1.2.
pub const FEATURE_LOGS_FROM_END: &str = "worker.logs_from_end";
/// `worker::build`, and `worker::start` booting the image it built. Since contract 1.3.
///
/// An adapter advertises it only when it can boot a build (overlay mode); `sandbox-libkrun` in
/// legacy mode (`III_ROOTFS_MODE=legacy`, or a build without an embedded iii-init) does not.
pub const FEATURE_BUILD: &str = "worker.build";
/// `worker::build` of a [`WorkerSource::Binary`] with
/// [`WorkerBuildRequest::base_image`], and `worker::start` booting it with `build`. Since
/// contract 1.4.
///
/// An adapter advertises it only together with [`FEATURE_BUILD`].
pub const FEATURE_BINARY: &str = "worker.binary";
/// `worker::destroy` keeps the VM's data unless [`WorkerDestroyRequest::prune`] is set.
/// Since contract 1.4.
pub const FEATURE_PRUNE: &str = "worker.prune";
/// `network::set` and `network::events`: the policy of a sandbox's network, and the record of
/// what its guest tried to reach. Since contract 1.5.
pub const FEATURE_NETWORK_POLICY: &str = "network.policy";
/// `worker::build` and `worker::start` take `mounts`: host folders the guest sees (see
/// [`WorkerMount`]). Since contract 1.6.
///
/// `sandbox-libkrun` advertises it in the overlay mode only, with [`FEATURE_BUILD`].
pub const FEATURE_MOUNTS: &str = "worker.mounts";
/// Contract 1.8's sealed worker capability: [`WORKER_START_SEALED`] and
/// [`WORKER_SEAL_EVENTS`]. `sandbox-libkrun` advertises it only where a sealed
/// backend (a VM or a jail) works on this host, in the overlay mode.
pub const FEATURE_WORKER_SEAL: &str = "worker.seal";

/// The boundary of a microVM: the default before contract 1.7.
pub const BOUNDARY_VM: &str = "vm";
/// The boundary of a jail: Linux namespaces on the host's kernel, with the
/// same network policy as a VM. Since contract 1.7.
pub const BOUNDARY_JAIL: &str = "jail";

/// What the scoped token's MAC covers before the state key, so it can never equal another MAC
/// of the project token over the same bytes. A different derivation gets a new version.
const SCOPED_AUTH_DOMAIN: &[u8] = b"iii-sandbox/worker-scope/v1\0";

/// The token that authorizes `worker::*` calls for the VM of `state_key` alone: the lowercase
/// hex of HMAC-SHA256 keyed with the project token over `iii-sandbox/worker-scope/v1\0`
/// followed by the state key. `tests/fixtures/scoped_auth.json` pins it.
pub fn scoped_auth_token(project_token: &str, state_key: &str) -> String {
    hex::encode(scoped_mac(project_token, state_key).finalize().into_bytes())
}

/// Whether `presented` is the scoped token for `state_key`, compared in constant time. Never
/// with an empty project token, whose MAC anyone can compute, or an empty state key.
pub fn scoped_auth_matches(project_token: &str, state_key: &str, presented: &str) -> bool {
    if project_token.is_empty() || state_key.is_empty() {
        return false;
    }
    let Ok(tag) = hex::decode(presented) else {
        return false;
    };
    scoped_mac(project_token, state_key)
        .verify_slice(&tag)
        .is_ok()
}

fn scoped_mac(project_token: &str, state_key: &str) -> Hmac<Sha256> {
    // HMAC takes a key of any length; only fixed-size MACs can refuse one.
    let mut mac = Hmac::<Sha256>::new_from_slice(project_token.as_bytes())
        .expect("HMAC accepts a key of any length");
    mac.update(SCOPED_AUTH_DOMAIN);
    mac.update(state_key.as_bytes());
    mac
}

/// Worker-VM function suffixes, called as `<adapter>::<suffix>`.
pub const WORKER_PREPARE: &str = "worker::prepare";
/// Called directly as `<adapter>::worker::build`. Not a router operation: the router does not
/// publish `sandbox::worker::build`. Since contract 1.3 ([`FEATURE_BUILD`]).
pub const WORKER_BUILD: &str = "worker::build";
pub const WORKER_START: &str = "worker::start";
pub const WORKER_STATUS: &str = "worker::status";
pub const WORKER_LOGS: &str = "worker::logs";
pub const WORKER_STOP: &str = "worker::stop";
pub const WORKER_DESTROY: &str = "worker::destroy";
/// Direct adapter operations of [`FEATURE_WORKER_SEAL`]. A refused sealed start is
/// never retried as [`WORKER_START`].
pub const WORKER_START_SEALED: &str = "worker::start-sealed";
/// The refused connections of one sealed instance after a cursor; after a confirmed
/// reap, its final page.
pub const WORKER_SEAL_EVENTS: &str = "worker::seal-events";

/// Contract version. A different major is incompatible (S302); a minor only adds fields.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ContractVersion {
    pub major: u32,
    pub minor: u32,
}

impl ContractVersion {
    pub const CURRENT: Self = Self {
        major: CONTRACT_MAJOR,
        minor: CONTRACT_MINOR,
    };
}

/// Request of `<adapter>::adapter::info`; carries no fields.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AdapterInfoRequest {}

/// Reply of `<adapter>::adapter::info`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AdapterInfo {
    /// The adapter's name, e.g. `"sandbox-libkrun"`.
    pub adapter: String,
    pub adapter_version: String,
    /// The contract version the adapter implements.
    pub contract: ContractVersion,
    /// What the adapter implements beyond the base contract, e.g. [`FEATURE_SCOPED_AUTH`].
    /// Since contract 1.2; an older adapter sends none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    /// The boundaries `sandbox::create` makes on this host now; the first is
    /// the default. Empty when the host can make none. Since contract 1.7.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundaries: Option<Vec<String>>,
    /// The grants one sealed run takes. An adapter that sends none takes one
    /// read-only folder alone, or at most 64 files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal_limits: Option<SealLimits>,
    /// Why [`FEATURE_WORKER_SEAL`] is not in `features`, one line per cause
    /// (e.g. `"vm: missing KVM device"`); set exactly then. For a person to
    /// read, not to parse. An older adapter sends none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal_unavailable: Option<Vec<String>>,
    /// Why a sealed start here runs in the jail and not in a VM: the VM's
    /// first failed check (e.g. `"missing KVM device"`, or the signed door's
    /// reason for role `vmm`); sent with [`FEATURE_WORKER_SEAL`] exactly
    /// then. For a person to read, not to parse. An older adapter sends none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal_vm_unavailable: Option<String>,
}

/// `AdapterInfo::seal_limits`. A file grant is read-only or writable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SealLimits {
    /// Most file grants; `null` (or absent) is no fixed cap.
    #[serde(default)]
    pub files: Option<u32>,
    /// Most folder grants; `null` (or absent) is no fixed cap.
    #[serde(default)]
    pub folders: Option<u32>,
    /// Whether one run takes folder and file grants together.
    pub mixed: bool,
    /// Whether a folder grant can be writable.
    #[serde(default)]
    pub writable_folders: bool,
}

/// Where the worker's code comes from.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkerSource {
    Bundle {
        /// Manifest name, not the container key.
        package: String,
        /// The container's directory in the project's `.iii/workers/`,
        /// `<project>/.iii/workers/<container>`. `worker::build` copies it into the image; a
        /// `worker::start` with `build` does not mount it. Before contract 1.3 it was the bundle
        /// in Compose's package cache.
        host_path: String,
    },
    /// A `binary` package's Linux build, run as the worker in the VM. Since contract 1.4
    /// ([`FEATURE_BINARY`]).
    ///
    /// Only `worker::build`, which needs [`WorkerBuildRequest::base_image`], and a
    /// `worker::start` with `build` take it; `worker::prepare` and a `worker::start` without
    /// `build` refuse it with `S501`. The guest runs `/workspace/<executable>` with no arguments.
    Binary {
        /// Manifest name, not the container key.
        package: String,
        /// The container's package directory, as for `Bundle`, where Compose put the binary's
        /// Linux build for the host's architecture. `worker::build` copies it into the image.
        /// It may hold an `iii.worker.yaml`; if it does, its name must equal `package`, it may
        /// not set `scripts.setup`, and its `scripts.install` and `env` apply. A manifest that
        /// breaks this gets `S501`.
        host_path: String,
        /// Path of the executable, relative to `host_path`: normal components only, inside
        /// `host_path`, not a symlink, and a regular executable file. Any other gets `S501`.
        executable: String,
    },
    /// Local sources always sync into the VM.
    Local {
        host_path: String,
        run_override: Option<String>,
    },
}

/// A host folder the guest sees at `guest_path`. `worker::build` and `worker::start` take a list
/// of them, which [`validate_mounts`] checks. Since contract 1.6 ([`FEATURE_MOUNTS`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkerMount {
    /// Absolute path of a folder on the adapter's host, with no `..` part. It must be under the
    /// adapter's host roots.
    pub host_path: String,
    /// Absolute path in the guest, in plain form: no `.`, `..` or empty part, and no `/` at the
    /// end.
    pub guest_path: String,
    /// `true`: the guest mounts the folder read-only. No default.
    pub read_only: bool,
}

/// The guest folders a mount may not be at or under, besides `/` itself: the worker's own
/// `/workspace` and the folders of the system. An adapter may refuse more, such as the folders
/// it uses itself. Since contract 1.6.
pub const RESERVED_GUEST_PATHS: [&str; 16] = [
    "/workspace",
    "/bin",
    "/boot",
    "/dev",
    "/etc",
    "/lib",
    "/lib32",
    "/lib64",
    "/libx32",
    "/proc",
    "/run",
    "/sbin",
    "/sys",
    "/tmp",
    "/usr",
    "/var",
];

/// Checks the `mounts` of a `worker::build` or `worker::start`, the same way for every adapter.
/// An adapter refuses a list that fails with `S001`; the message names the item. A `host_path`
/// outside its host roots is the adapter's own check (`S501`). Since contract 1.6.
pub fn validate_mounts(mounts: &[WorkerMount]) -> Result<(), String> {
    for (index, mount) in mounts.iter().enumerate() {
        if !is_absolute_host_path(&mount.host_path) {
            return Err(format!(
                "mounts[{index}].host_path {:?} is not an absolute path with no \"..\" part",
                mount.host_path
            ));
        }
        let guest = mount.guest_path.as_str();
        if guest == "/" {
            return Err(format!(
                "mounts[{index}].guest_path \"/\" would hide the guest's whole system"
            ));
        }
        if !is_plain_guest_path(guest) {
            return Err(format!(
                "mounts[{index}].guest_path {guest:?} is not a plain absolute path: no \".\", \
                 \"..\" or empty part, and no \"/\" at the end"
            ));
        }
        if let Some(reserved) = RESERVED_GUEST_PATHS
            .iter()
            .find(|reserved| is_at_or_under(guest, reserved))
        {
            return Err(format!(
                "mounts[{index}].guest_path {guest:?} is at or under {reserved:?}, which a mount \
                 may not hide"
            ));
        }
    }
    // Sorted by parts, a path at or under another comes right after it (or after
    // another path under it), so one pass over neighbours finds every overlap.
    let mut parts: Vec<(Vec<&str>, usize)> = mounts
        .iter()
        .enumerate()
        .map(|(index, mount)| (mount.guest_path.split('/').collect(), index))
        .collect();
    parts.sort();
    for pair in parts.windows(2) {
        let ((above, i), (below, j)) = (&pair[0], &pair[1]);
        if below.starts_with(above) {
            let (first, second) = ((*i).min(*j), (*i).max(*j));
            return Err(format!(
                "mounts[{first}].guest_path {:?} and mounts[{second}].guest_path {:?} \
                 overlap: one is at or under the other",
                mounts[first].guest_path, mounts[second].guest_path
            ));
        }
    }
    Ok(())
}

/// Absolute on the adapter's host, which need not be the caller's: a POSIX path, or an absolute
/// path of this machine.
fn is_absolute_host_path(path: &str) -> bool {
    (path.starts_with('/') || std::path::Path::new(path).is_absolute())
        && !path.contains('\0')
        && !path.split(['/', '\\']).any(|part| part == "..")
}

fn is_plain_guest_path(path: &str) -> bool {
    !path.contains('\0')
        && path.strip_prefix('/').is_some_and(|rest| {
            rest.split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..")
        })
}

/// Part by part: `/library` is not under `/lib`. Both paths are plain.
pub(crate) fn is_at_or_under(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Idempotent image and base-layer pull; long-running.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkerPrepareRequest {
    /// The project token or the VM's scoped token.
    pub auth: String,
    pub source: WorkerSource,
    /// The VM the prepare is for. Required with a scoped token, which the adapter checks
    /// against it. Since contract 1.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkerPrepareResponse {}

/// Builds the image of one container's VM; long-running. Every call builds anew: there is no
/// input-based skip, so a rebuild picks up a moved `:latest` base. The build pulls its base image
/// itself; no `worker::prepare` comes first. Since contract 1.3
/// ([`FEATURE_BUILD`]).
///
/// The adapter writes `image.erofs` and then `image.id` (the `build_id`) into `output_dir`, each
/// as a temporary file renamed into place. It builds in a build VM of its own, so a VM running
/// for the same `state_key` keeps the image it booted. One build per `state_key` runs at a time;
/// a second one gets `S509`. A setup or install step that exits non-zero, or an image that
/// cannot be written, fails with `S507`.
///
/// The build lives as long as its caller reads `logs`. When the channel closes or a write to it
/// fails, the adapter stops the build VM, deletes the temporary image, keeps the previous
/// `image.erofs` and `image.id`, and releases the `state_key`, so a retry does not get `S509`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkerBuildRequest {
    /// The project token or the VM's scoped token.
    pub auth: String,
    /// The VM the build is for; a scoped token is checked against it.
    pub state_key: String,
    /// Container key, for logs and errors.
    pub worker_name: String,
    pub source: WorkerSource,
    /// Absolute host directory of the build: `<project>/.iii/build/<container>`. Must be under the
    /// adapter's host roots. The adapter writes `image.erofs` there through a temporary file
    /// and a rename.
    pub output_dir: String,
    /// Env of the setup/install steps: `guest_env`, nothing from the host.
    pub env: BTreeMap<String, String>,
    /// Writer end of a channel for the build's output, one `LogRecord` JSON per text frame.
    /// Required: the build lives as long as the caller reads it. When it has had no output to
    /// write for 5 s, the adapter writes a one-byte binary frame to keep the channel alive;
    /// readers take records from text frames only.
    pub logs: StreamChannelRef,
    /// The image reference the build starts from, instead of the manifest's
    /// `runtime.base_image`; `None` keeps the manifest's. Required with a
    /// [`WorkerSource::Binary`], whose package names no base image: a binary build without it
    /// gets `S001`, and so does an implausible reference with any source. An older adapter
    /// ignores the field, so a caller sends it only to one that announces
    /// [`FEATURE_BINARY`]. Since contract 1.4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_image: Option<String>,
    /// Host folders the build VM sees, so `scripts.setup` and `scripts.install` can read them.
    /// The adapter refuses a list that breaks [`validate_mounts`] with `S001`. An older adapter
    /// ignores the field, so a caller sends it only to one that announces [`FEATURE_MOUNTS`].
    /// Empty: no field. Since contract 1.6.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<WorkerMount>,
}

/// Reply of `worker::build`, once the image is in place. Since contract 1.3.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkerBuildResponse {
    /// Digest of the image written, `sha256:<hex>`; passed back on `worker::start`.
    pub build_id: String,
    /// The base image the build started from.
    pub base_image: BaseImageRef,
    /// When the build finished, in milliseconds since the Unix epoch.
    pub built_at_ms: u64,
}

/// The base image a build started from. Since contract 1.3.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BaseImageRef {
    /// The image reference the adapter pulled, e.g. `docker.io/iiidev/node:latest`.
    pub reference: String,
    /// Resolved digest, `None` when the cached rootfs carries none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// Boots the VM. The adapter reads resources from the worker's manifest.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkerStartRequest {
    /// The project token or the VM's scoped token.
    pub auth: String,
    /// Hash of the compose state dir and container key; the same key gets the same persistent upper.
    pub state_key: String,
    /// Container key; becomes `III_WORKER_NAME`.
    pub worker_name: String,
    pub source: WorkerSource,
    /// Complete guest env. Never on the `__vm-boot` argv: the adapter writes it
    /// to `__vm-boot`'s stdin, which sends it to the guest init over the
    /// `iii.env` virtio-console port, not the kernel cmdline (only a build
    /// without an embedded init still uses the cmdline).
    pub env: BTreeMap<String, String>,
    /// The engine's URL as seen from the host.
    pub engine_url: String,
    /// Boot the image `worker::build` wrote, without running `scripts.setup`/`scripts.install`.
    /// With it, the caller does not call `worker::prepare`. An older adapter ignores the field,
    /// so a caller sends it only to one that announces [`FEATURE_BUILD`].
    /// Since contract 1.3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<WorkerBuildRef>,
    /// Host folders the guest sees, as for [`WorkerBuildRequest::mounts`]. Since contract 1.6.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<WorkerMount>,
}

/// The build `worker::start` boots. The adapter compares `build_id` with `build_dir/image.id`
/// and refuses a mismatch or a missing file with `S508`; it does not hash the image on start.
/// Since contract 1.3.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkerBuildRef {
    /// [`WorkerBuildResponse::build_id`] of the build.
    pub build_id: String,
    /// The `output_dir` the build was written to.
    pub build_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkerStartResponse {
    /// Opaque; stable per `state_key`.
    pub vm_id: String,
    /// Increments on every boot of this `vm_id`.
    pub instance: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkerStatusRequest {
    pub auth: String,
    pub vm_id: String,
    pub instance: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Preparing,
    Running,
    Exited,
    Stopped,
    Unknown,
}

/// Reply of `worker::status` and `worker::stop`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkerStatus {
    pub vm_id: String,
    pub instance: u64,
    pub state: State,
    pub exit_code: Option<i32>,
    /// The signal that ended the VM, if one did.
    pub signal: Option<i32>,
    pub started_at_ms: u64,
    pub ended_at_ms: Option<u64>,
    /// Why the adapter ended the VM, when its exit alone does not say it, such as
    /// [`FX_SEAL_MEMORY_LIMIT`]. A VM with an end reason did not end cleanly,
    /// whatever its exit code. Added in contract 1.8 before its release; an
    /// older adapter sends none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_reason: Option<WorkerEndReason>,
}

/// A typed end of a VM, given in [`WorkerStatus::end_reason`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkerEndReason {
    /// A stable code, such as [`FX_SEAL_MEMORY_LIMIT`].
    pub code: String,
    /// One line for a person; no secret, path or worker output.
    pub message: String,
}

/// The adapter ended a sealed VM that used more host memory than its limit
/// allows: on macOS, the memory watchdog (P42).
pub const FX_SEAL_MEMORY_LIMIT: &str = "FX_SEAL_MEMORY_LIMIT";

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkerLogsRequest {
    pub auth: String,
    pub vm_id: String,
    /// `LogRecord.cursor` of the last record the caller has; reading resumes right after it.
    /// Opaque to Compose: an offset into all the instance logged, valid across a log
    /// rotation. A cursor past the end (another instance's) reads from the oldest record kept.
    pub cursor: Option<u64>,
    /// Keep the channel open while the instance runs.
    pub follow: bool,
    /// Writer end of a channel Compose created; one `LogRecord` JSON per text frame.
    pub channel: StreamChannelRef,
    /// Start after the record that is last when the request arrives, ignoring `cursor`: a client
    /// that reattaches to a running instance gets only what follows, not the log again. Since
    /// contract 1.2; the response's `cursor` says where the stream started.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_end: bool,
}

/// Returned once the log pump starts; the records travel over the channel.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct WorkerLogsResponse {
    /// With `from_end`: the cursor of the record that was last when the request arrived, the
    /// one the stream starts after, so a stream reopened later resumes there instead of at the
    /// end again; `None` when the log was empty. Since contract 1.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LogStream {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LogRecord {
    pub stream: LogStream,
    pub line: String,
    pub ts_ms: u64,
    /// Resume point: pass it as `WorkerLogsRequest.cursor` to continue after this record.
    pub cursor: u64,
}

/// Idempotent; `grace_ms: 0` kills. Replies with the final `WorkerStatus`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkerStopRequest {
    pub auth: String,
    pub vm_id: String,
    /// Names the boot to stop, so a stale stop cannot hit a newer one.
    pub instance: u64,
    pub grace_ms: u64,
}

/// Refused while the VM is running. Deletes the VM's runtime state; `prune` says whether its
/// data goes too.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkerDestroyRequest {
    pub auth: String,
    pub state_key: String,
    /// Delete the VM's data too, as every destroy did before contract 1.4.
    ///
    /// Without it, what the guest wrote stays; the VM's runtime state, its logs and its binding
    /// to a build directory go, so that directory is free again. A later `worker::start` with
    /// `build` of the same `state_key` boots on the kept data disk. The reply's
    /// [`WorkerDestroyResponse::kept`] lists what stayed.
    ///
    /// In `sandbox-libkrun`, which advertises `worker.prune` only in its overlay mode, the VM's
    /// directory `~/.iii/sandbox/workers/<vm_id>/` keeps the data disk (`upper.ext4`) and the
    /// pre-build copies (`upper.ext4.pre-build[.<n>]`, `root.pre-build[.<n>]`), keeps or writes the
    /// `build-mode` seal, and loses `state.json`, the state-key file, `console.log*`, `root/`,
    /// scratch and the `build-dir` record; a VM with no data goes whole, seal included. Every
    /// destroy without `prune` first moves the disk of a start without `build` (`root/upper.ext4`,
    /// a 0.26 disk among them) or a legacy clone (`root/`) to the next free pre-build name, so it
    /// never deletes what a guest wrote. A later `worker::start` with `build` boots on the kept
    /// data disk; one without `build` begins with a new disk, and what the previous one held stays
    /// under the pre-build names. Its legacy mode does not advertise `worker.prune` but keeps the
    /// data the same way; a caller that wants it gone sends `prune: true`.
    ///
    /// Sent only when `true`, like [`WorkerLogsRequest::from_end`]. An older adapter ignores it
    /// and deletes everything, so a caller that means to keep the data checks
    /// [`FEATURE_PRUNE`] first. Since contract 1.4.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prune: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkerDestroyResponse {
    /// `true` when the destroy removed the VM's runtime state, or, with `prune`, anything;
    /// `false` when there was nothing to remove. A VM that held only data answers `false` to a
    /// destroy without `prune`, with [`WorkerDestroyResponse::kept`] listing that data.
    pub destroyed: bool,
    /// Absolute host paths of the VM's data that stayed: empty with `prune`, or when the VM had
    /// none. Since contract 1.4; an older adapter sends none, and keeps nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<String>,
}

/// The contract's own `validate_mounts` tests (`iii-sandbox-contract`, `worker.rs`), case for case.
#[cfg(test)]
mod tests {
    use super::*;

    fn mount(host_path: &str, guest_path: &str) -> WorkerMount {
        WorkerMount {
            host_path: host_path.into(),
            guest_path: guest_path.into(),
            read_only: true,
        }
    }

    fn refusal(mounts: &[WorkerMount]) -> String {
        validate_mounts(mounts).expect_err("refused")
    }

    #[test]
    fn the_worker_clients_mount_and_no_mounts_pass() {
        assert_eq!(validate_mounts(&[]), Ok(()));
        let clients = mount("/home/me/shop/worker-clients", "/worker-clients");
        assert_eq!(validate_mounts(std::slice::from_ref(&clients)), Ok(()));
        let data = WorkerMount {
            read_only: false,
            ..mount("/home/me/shop/data", "/data")
        };
        assert_eq!(validate_mounts(&[clients, data]), Ok(()));
    }

    #[test]
    fn a_host_path_is_absolute_without_parent_parts() {
        for host in [
            "worker-clients",
            "./worker-clients",
            "",
            "/p/../etc",
            "/p/..",
            "/p/a\0b",
        ] {
            let error = refusal(&[mount(host, "/worker-clients")]);
            assert!(
                error.starts_with("mounts[0].host_path"),
                "{host:?}: {error}"
            );
        }
        // A file name that starts with dots is a name.
        assert_eq!(
            validate_mounts(&[mount("/p/..cache", "/worker-clients")]),
            Ok(())
        );
    }

    #[test]
    fn a_guest_path_is_absolute_and_plain() {
        for guest in [
            "worker-clients",
            "",
            "/worker-clients/",
            "//worker-clients",
            "/a//b",
            "/a/./b",
            "/a/../workspace",
            "/a\0b",
        ] {
            let error = refusal(&[mount("/p/w", guest)]);
            assert!(
                error.contains("not a plain absolute path"),
                "{guest:?}: {error}"
            );
        }
    }

    #[test]
    fn the_root_the_workspace_and_system_folders_are_refused() {
        assert!(refusal(&[mount("/p/w", "/")]).contains("whole system"));
        for guest in [
            "/workspace",
            "/workspace/node_modules",
            "/proc",
            "/sys/fs",
            "/dev",
            "/etc",
            "/usr/lib/node",
            "/bin",
            "/lib",
            "/lib64",
            "/tmp",
            "/run/iii",
            "/var/lib/iii",
        ] {
            let error = refusal(&[mount("/p/w", guest)]);
            assert!(
                error.contains("which a mount may not hide"),
                "{guest}: {error}"
            );
        }
        // Compared part by part, not as text.
        for guest in ["/library", "/workspaces", "/etcetera", "/opt/lib"] {
            assert_eq!(validate_mounts(&[mount("/p/w", guest)]), Ok(()), "{guest}");
        }
    }

    #[test]
    fn two_mounts_may_not_share_or_nest_a_guest_path() {
        let same = refusal(&[mount("/p/a", "/data"), mount("/p/b", "/data")]);
        assert_eq!(
            same,
            "mounts[0].guest_path \"/data\" and mounts[1].guest_path \"/data\" overlap: one is \
             at or under the other"
        );
        // Nested, in either order.
        for (first, second) in [("/data/cache", "/data"), ("/data", "/data/cache")] {
            let nested = refusal(&[mount("/p/a", first), mount("/p/b", second)]);
            assert!(nested.contains("overlap"), "{nested}");
        }
        // One host folder at two guest paths is no overlap.
        assert_eq!(
            validate_mounts(&[mount("/p/a", "/data"), mount("/p/a", "/data-copy")]),
            Ok(())
        );
        // A path under another that is not its neighbour in sorted order.
        let far = refusal(&[
            mount("/p/a", "/data/z"),
            mount("/p/b", "/data-x"),
            mount("/p/c", "/data"),
        ]);
        assert_eq!(
            far,
            "mounts[0].guest_path \"/data/z\" and mounts[2].guest_path \"/data\" overlap: one \
             is at or under the other"
        );
    }

    #[test]
    fn many_mounts_are_checked_in_one_sorted_pass() {
        let mounts: Vec<WorkerMount> = (0..200_000)
            .map(|n| mount("/p", &format!("/m{n:06}")))
            .collect();
        assert_eq!(validate_mounts(&mounts), Ok(()));
    }

    #[test]
    fn the_error_names_the_item() {
        let error = refusal(&[mount("/p/w", "/worker-clients"), mount("/p/w", "/etc/x")]);
        assert!(
            error.starts_with("mounts[1].guest_path \"/etc/x\""),
            "{error}"
        );
    }

    /// `seal_limits` is omitted while unset, carries the caps when set, and
    /// an older adapter's reply without it reads as unset.
    #[test]
    fn adapter_info_seal_limits_are_optional_on_the_wire() {
        let mut info: AdapterInfo = serde_json::from_value(serde_json::json!({
            "adapter": "sandbox-libkrun",
            "adapter_version": "0.1.0",
            "contract": ContractVersion::CURRENT,
        }))
        .unwrap();
        assert_eq!(info.seal_limits, None);
        assert!(
            serde_json::to_value(&info)
                .unwrap()
                .get("seal_limits")
                .is_none()
        );
        info.seal_limits = Some(crate::sealed::caps::LIMITS);
        let value = serde_json::to_value(&info).unwrap();
        assert_eq!(
            value["seal_limits"],
            serde_json::json!({"files": null, "folders": null, "mixed": true, "writable_folders": true})
        );
        let back: AdapterInfo = serde_json::from_value(value).unwrap();
        assert_eq!(back.seal_limits, Some(crate::sealed::caps::LIMITS));
    }

    /// `seal_unavailable` is omitted while unset, and an older adapter's
    /// reply without it reads as unset.
    #[test]
    fn adapter_info_seal_unavailable_is_optional_on_the_wire() {
        let mut info: AdapterInfo = serde_json::from_value(serde_json::json!({
            "adapter": "sandbox-libkrun",
            "adapter_version": "0.1.0",
            "contract": ContractVersion::CURRENT,
        }))
        .unwrap();
        assert_eq!(info.seal_unavailable, None);
        let value = serde_json::to_value(&info).unwrap();
        assert!(value.get("seal_unavailable").is_none());
        info.seal_unavailable = Some(vec!["vm: missing KVM device".into()]);
        let value = serde_json::to_value(&info).unwrap();
        assert_eq!(
            value["seal_unavailable"],
            serde_json::json!(["vm: missing KVM device"])
        );
        let back: AdapterInfo = serde_json::from_value(value).unwrap();
        assert_eq!(back.seal_unavailable, info.seal_unavailable);
    }

    /// `seal_vm_unavailable` is omitted while unset, and an older adapter's
    /// reply without it reads as unset.
    #[test]
    fn adapter_info_seal_vm_unavailable_is_optional_on_the_wire() {
        let mut info: AdapterInfo = serde_json::from_value(serde_json::json!({
            "adapter": "sandbox-libkrun",
            "adapter_version": "0.1.0",
            "contract": ContractVersion::CURRENT,
        }))
        .unwrap();
        assert_eq!(info.seal_vm_unavailable, None);
        let value = serde_json::to_value(&info).unwrap();
        assert!(value.get("seal_vm_unavailable").is_none());
        info.seal_vm_unavailable = Some("missing KVM device".into());
        let value = serde_json::to_value(&info).unwrap();
        assert_eq!(
            value["seal_vm_unavailable"],
            serde_json::json!("missing KVM device")
        );
        let back: AdapterInfo = serde_json::from_value(value).unwrap();
        assert_eq!(back.seal_vm_unavailable, info.seal_vm_unavailable);
    }
}
