//! The adapter's side of the signed door (root step v2, design sections 5,
//! 12): readiness for `adapter::info` and the start, the payload images, the
//! signature candidates, and the one shared "exec through the door".
//!
//! ```text
//! door_ready(role) ── restricting host? no ──> NotNeeded (direct exec, as today)
//!   │ yes
//!   ├─ DOOR_BYTES empty ──────────────────────> NoDoorInBuild
//!   │  (write <folder>/iii-door and <folder>/iii-jail from the embedded bytes)
//!   ├─ v1 copies present ─────────────────────> V1Leftovers (refuse while present, review M5)
//!   ├─ vm.memfd_noexec = 2 ───────────────────> MemfdNoexec
//!   ├─ pin_installed(): check_root_path ──────> Absent | UnsafeInstall
//!   ├─ `<door> --abi`: abi 1, rev >= MIN_DOOR_REV, epoch-min >= EPOCH_MIN ──> else DoorTooOld
//!   └─ for each signature candidate (file; dev builds: dev self-sign, none):
//!        `<door> v1 check <role> <image> <sig>` from the real start's pre_exec state
//!        exit 0 ──> Ready(candidate)
//!        a host token (seccomp, dumpable, …) ──> its reason, no other candidate
//!        a signature token ──> next candidate; none left ──> conclude()
//! cached per role: Ready/NotNeeded 60 s, Unready 10 s; forget_readiness() after any refusal at start
//! ```
//!
//! Feeds `seal_unavailable` (`sandbox_daemon/mod.rs` `adapter_info`, through
//! `cli::sealed_vm::unavailable` and `cli::sealed_jail::unavailable`) and
//! `boundaries` (`sandbox_daemon/jail.rs` `usable`).
//!
//! The `vmm` image is ONE sealed memfd of this adapter's own bytes, made by
//! the long-lived daemon and passed to every `__sealed-boot` owner
//! ([`attach_vmm_image`], [`adopt_vmm_image`]): the VMMs share its pages.
// The vm and jail parts call the start side (`start`, `exec_through_door`,
// `door_pre_exec`); until they land some items have no caller.
#![allow(dead_code)]

#[cfg(door_dev_sign)]
use iii_door::Arch;
use iii_door::{
    Role,
    abi::AbiLine,
    paths::{self, RootPath},
    sigfile::{SIG_FILE_MAX, SignatureFile},
};
use std::ffi::{CStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The lowest door revision (`--abi` `rev`) this adapter runs with. Raise it
/// when the door gets a security fix the adapter needs: hosts with an older
/// door are asked for the root step again (review M6).
pub(crate) const MIN_DOOR_REV: u32 = 1;
/// How long a passed check is trusted (design section 12, Readiness).
pub(crate) const READY_TTL: Duration = Duration::from_secs(60);
/// How long a failed check is kept before the next try (as `jail::usable`).
pub(crate) const UNREADY_TTL: Duration = Duration::from_secs(10);
/// The longest reason line: the limit of a Compose before 400 (it cuts a
/// reason there). A longer text names `<adapter folder>` in place of the
/// folder.
pub(crate) const REASON_MAX: usize = 200;
/// Whether this build self-signs with a dev key (cfg `door_dev_sign`: every
/// build but a release, see `build.rs`). A release build never names
/// `--trust-dev-key`.
pub(crate) const DEV_SIGN: bool = cfg!(door_dev_sign);
/// The note the adapter logs once (a warning, at the first `adapter::info`)
/// when `/proc/sys/kernel/apparmor_restrict_unprivileged_unconfined` is 0.
pub(crate) const UNCONFINED_NOTE: &str = "apparmor_restrict_unprivileged_unconfined=0: any local \
     program can take the iii-door label with aa-exec";

/// How long `--abi` may take.
const ABI_TIMEOUT: Duration = Duration::from_secs(5);
/// How long `v1 check` may take (it hashes up to 256 MiB).
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
/// The most bytes read from the door's stdout or stderr.
const OUTPUT_MAX: u64 = 4096;
/// The folder name the reasons use when the real one makes a line too long.
const FOLDER_PLACEHOLDER: &str = "<adapter folder>";

/// Every token the door prints (`iii_door::DoorError::token`) and the ones
/// this module adds for a check that did not get a door answer. A token
/// that [`DoorUnready::from_check_token`] does not name comes back as
/// `Refused(t)` with `t` from this table; any other text is `unknown`.
pub(crate) const KNOWN_TOKENS: &[&str] = &[
    // The door's tokens.
    "usage",
    "status",
    "seccomp",
    "root",
    "ids",
    "caps",
    "no-new-privs",
    "threads",
    "traced",
    "dumpable",
    "unsupported-arch",
    "role",
    "mode",
    "vmm-args",
    "vmm-env",
    "fds",
    "trust-file",
    "not-sealed",
    "payload-size",
    "payload-noexec",
    "memfd-noexec",
    "not-native",
    "payload-read",
    "payload-copy",
    "sig-read",
    "sig-format",
    "sig-role",
    "sig-arch",
    "epoch",
    "unknown-key",
    "bad-signature",
    "no-signature",
    "pin-mismatch",
    "exec",
    "not-root",
    "no-sudo-user",
    "install-input",
    "install-io",
    "apparmor",
    // Exec part (workers#2370): the door runs only outside a user namespace;
    // role jail takes a static payload only.
    "userns",
    "dynamic-payload",
    // This module's: the check did not run or did not answer.
    "image",
    "sig-memfd",
    "spawn",
    "timeout",
    "signal",
    // The adapter's file was replaced while it runs (an upgrade).
    "restart",
    "unknown",
];

/// The tokens of a fault in this adapter, not in the host's setup: its
/// check did not start or did not answer, or its file was replaced while it
/// runs. Their reasons name no root step.
pub(crate) const ADAPTER_FAULT_TOKENS: &[&str] = &[
    "image",
    "sig-memfd",
    "spawn",
    "timeout",
    "signal",
    "restart",
];
/// The middle of an adapter fault's reason; its remedy follows.
const ADAPTER_FAULT: &str = "an adapter fault, not the host's setup";

/// The door's payload limit in MiB (`iii_door::payload::PAYLOAD_MAX`).
const PAYLOAD_LIMIT_MIB: u64 = iii_door::payload::PAYLOAD_MAX >> 20;
/// What makes an adapter over that limit fit it: in a dev build, its debug
/// info; a release adapter is stripped and signed, so a new copy.
fn payload_remedy(dev: bool) -> &'static str {
    if dev {
        "strip the adapter's debug info (strip --strip-debug) or build it with --release"
    } else {
        "reinstall the adapter"
    }
}

/// [`DoorUnready::PayloadTooLarge`] for a `vmm` payload of `size` bytes, or
/// `None` when the door takes that size.
fn payload_too_large(size: u64) -> Option<DoorUnready> {
    (size > iii_door::payload::PAYLOAD_MAX).then(|| {
        DoorUnready::PayloadTooLarge(u32::try_from(size.div_ceil(1 << 20)).unwrap_or(u32::MAX))
    })
}

/// The signature tokens: another candidate may pass where one of these
/// refused. Every other token is the host's or the door's and refuses
/// every candidate alike.
const SIGNATURE_TOKENS: &[&str] = &[
    "no-signature",
    "sig-read",
    "sig-format",
    "sig-role",
    "sig-arch",
    "bad-signature",
    "unknown-key",
    "epoch",
    "pin-mismatch",
];

/// The result of [`door_ready`].
#[derive(Debug, Clone)]
pub(crate) enum DoorReadiness {
    /// The host does not restrict user namespaces: run payloads directly.
    NotNeeded,
    /// The door runs this role's payload with this signature (`None`: `-`, a
    /// pin admits it).
    Ready {
        door: Arc<InstalledDoor>,
        signature: Option<Arc<SignatureFile>>,
    },
    Unready(DoorUnready),
}

/// Why the door cannot run this adapter's payloads. One reason line each,
/// for `seal_unavailable` and the start's refusal (G4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DoorUnready {
    /// This build has no `DOOR_BYTES`.
    NoDoorInBuild,
    /// No installed door.
    Absent,
    /// The installed door or a folder above it is not root-owned, is
    /// group/world writable, or has a set-ID bit; or it is dumpable while
    /// `fs.suid_dumpable` is not 1 (a readable door file); or its trust file
    /// is unsafe or does not parse.
    UnsafeInstall,
    /// A v1 copy (`iii-jail`, `iii-sealed-vmm`) is still installed.
    V1Leftovers,
    /// `--abi` failed, did not parse, or shows abi != 1, rev <
    /// [`MIN_DOOR_REV`] or epoch-min < this adapter's `EPOCH_MIN`.
    DoorTooOld,
    /// `check`: `epoch` (the door's epoch-min is above this adapter's
    /// signature epoch).
    AdapterRevoked,
    /// `check`: `unknown-key`.
    KeyNotTrusted,
    /// `check`: `pin-mismatch`; or `<folder>/iii-jail` differs from
    /// `JAIL_BYTES` while the door pins builds.
    PinnedBuildDiffers,
    /// Release build: the signature file is missing or `check` refused it
    /// (`no-signature`, `sig-read`, `sig-format`, `sig-role`, `sig-arch`,
    /// `bad-signature`).
    SignatureMissing,
    /// `check`: `memfd-noexec` or `payload-noexec`; or `vm.memfd_noexec` is 2.
    MemfdNoexec,
    /// `check`: `dumpable` with `fs.suid_dumpable` = 1.
    SuidDumpable,
    /// `check`: `seccomp` (the adapter runs under a seccomp filter).
    Seccomp,
    /// Role `vmm`: this adapter's file is larger than the door's payload
    /// limit (its size in MiB, rounded up), as a debug build with its debug
    /// info is. Seen before the door's check, which would refuse it with
    /// `payload-size`.
    PayloadTooLarge(u32),
    /// `check`: any other token, from [`KNOWN_TOKENS`].
    Refused(&'static str),
}

impl DoorUnready {
    /// A fault in this adapter ([`ADAPTER_FAULT_TOKENS`]), not the host's.
    /// The adapter's own size is its build's, not the host's, too.
    pub(crate) fn is_adapter_fault(&self) -> bool {
        match self {
            DoorUnready::PayloadTooLarge(_) | DoorUnready::Refused("payload-size") => true,
            DoorUnready::Refused(t) => ADAPTER_FAULT_TOKENS.contains(t),
            _ => false,
        }
    }

    /// The `check` token's reason (stderr `iii-door: <token>: …`, exit 2 or 3).
    /// Signature tokens map to [`DoorUnready::SignatureMissing`]; in a dev
    /// build the caller tries the next signature candidate first. A token
    /// this does not name is `Refused(t)`, `t == token` (from
    /// [`KNOWN_TOKENS`]; `unknown` for any other text).
    pub(crate) fn from_check_token(token: &str) -> DoorUnready {
        classify(
            token,
            read_sysctl(paths::SUID_DUMPABLE).as_deref() == Some("1"),
        )
    }

    /// The reason line for the adapter in `folder` (at most [`REASON_MAX`]
    /// characters). `{folder}` below is the folder, or `<adapter folder>` when
    /// the line would be longer than [`REASON_MAX`] with it. `{trust}` is
    /// ` --trust-dev-key` in a build with [`DEV_SIGN`] (`install` replaces
    /// the trust file, so every key hint keeps the dev key; the pin hint
    /// keeps the pin), empty in a release. `{remedy}` is `strip the adapter's
    /// debug info (strip --strip-debug) or build it with --release` in a build
    /// with [`DEV_SIGN`], `reinstall the adapter` in a release:
    ///
    /// | reason              | text |
    /// |---------------------|------|
    /// | NoDoorInBuild       | `this build has no embedded iii-door (Linux release builds embed it with embed-init)` |
    /// | Absent              | `root step needed: sudo {folder}/iii-door install{trust}` |
    /// | UnsafeInstall       | `root step needed again: the installed door is not root-owned or is writable: sudo {folder}/iii-door install{trust}` |
    /// | V1Leftovers         | `root step needed again: the v1 root step is installed: sudo {folder}/iii-door install{trust}` |
    /// | DoorTooOld          | `root step needed again: the installed door is too old: sudo {folder}/iii-door install{trust}` |
    /// | AdapterRevoked      | `the installed door no longer accepts this adapter version: upgrade the adapter` |
    /// | KeyNotTrusted       | `root step needed again: the door does not trust this adapter's key: sudo {folder}/iii-door install{trust}` |
    /// | PinnedBuildDiffers  | `root step needed again: the pinned build differs: sudo {folder}/iii-door install --trust-build {folder}` |
    /// | SignatureMissing    | `the adapter's signature is missing or bad: reinstall the adapter` |
    /// | MemfdNoexec         | `vm.memfd_noexec=2 forbids the door's memfd exec` |
    /// | SuidDumpable        | `fs.suid_dumpable=1 makes the door refuse: set it to 0 or 2` |
    /// | Seccomp             | `the adapter runs under a seccomp filter (systemd SystemCallFilter= or a container): the door refuses` |
    /// | Refused(image, sig-memfd, spawn) | `the adapter could not start the door check ({token}): an adapter fault, not the host's setup: restart the adapter` |
    /// | Refused(timeout, signal) | `the door check did not finish ({token}): an adapter fault, not the host's setup: retry, or restart the adapter` |
    /// | PayloadTooLarge(mib) | `the adapter's file is {mib} MiB, over the door's 256 MiB payload limit: {remedy}` |
    /// | Refused(payload-size) | `the payload's size is out of the door's range (at most 256 MiB): {remedy}` |
    /// | Refused(userns)     | `the adapter runs inside a user namespace (a container or a rootless runtime): the door refuses` |
    /// | Refused(dynamic-payload) | `the door refuses a jail payload that is not static: reinstall the adapter` |
    /// | Refused(restart)    | `the adapter's file was replaced while it runs: restart the adapter` |
    /// | Refused(token)      | `the installed door refused: {token}` |
    pub(crate) fn reason(&self, folder: &Path) -> String {
        self.reason_within(folder, REASON_MAX)
    }

    /// [`DoorUnready::reason`] in at most `max` characters (a caller that
    /// adds a prefix such as `jail: ` passes `REASON_MAX` minus its length).
    pub(crate) fn reason_within(&self, folder: &Path, max: usize) -> String {
        let named = self.text(&folder.display().to_string(), DEV_SIGN);
        if named.chars().count() <= max {
            return named;
        }
        self.text(FOLDER_PLACEHOLDER, DEV_SIGN)
            .chars()
            .take(max)
            .collect()
    }

    fn text(&self, folder: &str, dev: bool) -> String {
        let trust = if dev { " --trust-dev-key" } else { "" };
        let again = |what: &str| {
            format!("root step needed again: {what}: sudo {folder}/iii-door install{trust}")
        };
        match self {
            DoorUnready::NoDoorInBuild => {
                "this build has no embedded iii-door (Linux release builds embed it with embed-init)"
                    .into()
            }
            DoorUnready::Absent => format!("root step needed: sudo {folder}/iii-door install{trust}"),
            DoorUnready::UnsafeInstall => {
                again("the installed door is not root-owned or is writable")
            }
            DoorUnready::V1Leftovers => again("the v1 root step is installed"),
            DoorUnready::DoorTooOld => again("the installed door is too old"),
            DoorUnready::AdapterRevoked => {
                "the installed door no longer accepts this adapter version: upgrade the adapter"
                    .into()
            }
            DoorUnready::KeyNotTrusted => again("the door does not trust this adapter's key"),
            DoorUnready::PinnedBuildDiffers => format!(
                "root step needed again: the pinned build differs: sudo {folder}/iii-door install \
                 --trust-build {folder}"
            ),
            DoorUnready::SignatureMissing => {
                "the adapter's signature is missing or bad: reinstall the adapter".into()
            }
            DoorUnready::MemfdNoexec => "vm.memfd_noexec=2 forbids the door's memfd exec".into(),
            DoorUnready::SuidDumpable => {
                "fs.suid_dumpable=1 makes the door refuse: set it to 0 or 2".into()
            }
            DoorUnready::Seccomp => "the adapter runs under a seccomp filter (systemd \
                 SystemCallFilter= or a container): the door refuses"
                .into(),
            DoorUnready::Refused(token @ ("image" | "sig-memfd" | "spawn")) => format!(
                "the adapter could not start the door check ({token}): {ADAPTER_FAULT}: restart \
                 the adapter"
            ),
            DoorUnready::Refused(token @ ("timeout" | "signal")) => {
                format!(
                    "the door check did not finish ({token}): {ADAPTER_FAULT}: retry, or restart \
                     the adapter"
                )
            }
            DoorUnready::Refused("userns") => "the adapter runs inside a user namespace \
                 (a container or a rootless runtime): the door refuses"
                .into(),
            DoorUnready::Refused("dynamic-payload") => {
                "the door refuses a jail payload that is not static: reinstall the adapter".into()
            }
            DoorUnready::Refused("restart") => {
                "the adapter's file was replaced while it runs: restart the adapter".into()
            }
            DoorUnready::PayloadTooLarge(mib) => format!(
                "the adapter's file is {mib} MiB, over the door's {PAYLOAD_LIMIT_MIB} MiB payload \
                 limit: {}",
                payload_remedy(dev)
            ),
            DoorUnready::Refused("payload-size") => format!(
                "the payload's size is out of the door's range (at most {PAYLOAD_LIMIT_MIB} MiB): \
                 {}",
                payload_remedy(dev)
            ),
            DoorUnready::Refused(token) => format!("the installed door refused: {token}"),
        }
    }
}

/// `token` as a reason; `suid_dumpable_one`: `fs.suid_dumpable` is 1.
fn classify(token: &str, suid_dumpable_one: bool) -> DoorUnready {
    match token {
        "epoch" => DoorUnready::AdapterRevoked,
        "unknown-key" => DoorUnready::KeyNotTrusted,
        "pin-mismatch" => DoorUnready::PinnedBuildDiffers,
        "no-signature" | "sig-read" | "sig-format" | "sig-role" | "sig-arch" | "bad-signature" => {
            DoorUnready::SignatureMissing
        }
        "memfd-noexec" | "payload-noexec" => DoorUnready::MemfdNoexec,
        "dumpable" if suid_dumpable_one => DoorUnready::SuidDumpable,
        "dumpable" | "trust-file" => DoorUnready::UnsafeInstall,
        "seccomp" => DoorUnready::Seccomp,
        other => DoorUnready::Refused(known_token(other)),
    }
}

/// `token` from [`KNOWN_TOKENS`], or `unknown`.
fn known_token(token: &str) -> &'static str {
    KNOWN_TOKENS
        .iter()
        .find(|known| **known == token)
        .copied()
        .unwrap_or("unknown")
}

/// The installed door, pinned by an `O_PATH|O_NOFOLLOW|O_CLOEXEC` descriptor
/// after `iii_door::paths::check_root_path(INSTALLED)` passed. Every exec goes
/// through this descriptor (`/proc/self/fd/<fd>`), never a second path lookup;
/// AppArmor attaches the profile by the file's path.
#[derive(Debug)]
pub(crate) struct InstalledDoor {
    pub(crate) fd: OwnedFd,
    pub(crate) abi: AbiLine,
}

/// Whether this host needs the door (AppArmor on and
/// `apparmor_restrict_unprivileged_userns` = 1).
pub(crate) fn needed() -> bool {
    restricted(
        read_sysctl(paths::APPARMOR_ENABLED).as_deref(),
        read_sysctl(paths::RESTRICT_USERNS).as_deref(),
    )
}

fn restricted(enabled: Option<&str>, restrict: Option<&str>) -> bool {
    enabled == Some("Y") && restrict == Some("1")
}

/// A one-line kernel setting, trimmed.
fn read_sysctl(path: &str) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
}

/// [`UNCONFINED_NOTE`] on a host that needs the door and lets any program
/// take a profile's label (`apparmor_restrict_unprivileged_unconfined` = 0).
pub(crate) fn unconfined_note() -> Option<&'static str> {
    (needed() && read_sysctl(paths::RESTRICT_UNCONFINED).as_deref() == Some("0"))
        .then_some(UNCONFINED_NOTE)
}

/// Why `role`'s payload cannot run through the door here, as one line of at
/// most `max` characters; `None` when it can, or when the host needs no door.
pub(crate) fn unavailable(role: Role, max: usize) -> Option<String> {
    match door_ready(role) {
        DoorReadiness::Unready(why) => Some(why.reason_within(&own_folder_or_placeholder(), max)),
        DoorReadiness::NotNeeded | DoorReadiness::Ready { .. } => None,
    }
}

// ---------------------------------------------------------------------------
// Readiness and its cache

/// The last readiness of each role and when it was found.
#[derive(Debug, Default)]
struct Cache {
    slots: [Option<(Instant, DoorReadiness)>; 2],
}

impl Cache {
    const fn new() -> Cache {
        Cache {
            slots: [None, None],
        }
    }

    fn slot(role: Role) -> usize {
        match role {
            Role::Vmm => 0,
            Role::Jail => 1,
        }
    }

    /// The cached readiness of `role`, if it is still fresh at `now`.
    fn get(&self, role: Role, now: Instant) -> Option<DoorReadiness> {
        let (at, readiness) = self.slots[Self::slot(role)].as_ref()?;
        (now.saturating_duration_since(*at) < ttl(readiness)).then(|| readiness.clone())
    }

    fn put(&mut self, role: Role, at: Instant, readiness: DoorReadiness) {
        self.slots[Self::slot(role)] = Some((at, readiness));
    }

    fn clear(&mut self) {
        self.slots = [None, None];
    }
}

/// How long a readiness is trusted.
fn ttl(readiness: &DoorReadiness) -> Duration {
    match readiness {
        DoorReadiness::Unready(_) => UNREADY_TTL,
        DoorReadiness::NotNeeded | DoorReadiness::Ready { .. } => READY_TTL,
    }
}

/// One cache per role (`role_index`): a check of one role never waits for
/// the other's.
static CACHE: [Mutex<Cache>; 2] = [Mutex::new(Cache::new()), Mutex::new(Cache::new())];

fn role_index(role: Role) -> usize {
    match role {
        Role::Vmm => 0,
        Role::Jail => 1,
    }
}

/// The readiness of `role` on this host, cached (module diagram).
pub(crate) fn door_ready(role: Role) -> DoorReadiness {
    #[cfg(test)]
    if let Some(readiness) = test_readiness(role) {
        return readiness;
    }
    // One check at a time: a second caller waits and reads the first's.
    let mut cache = CACHE[role_index(role)]
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(readiness) = cache.get(role, Instant::now()) {
        return readiness;
    }
    let readiness = compute(role);
    cache.put(role, Instant::now(), readiness.clone());
    readiness
}

/// Drop the cache: a start refusal makes the next `door_ready` check again.
pub(crate) fn forget_readiness() {
    for cache in &CACHE {
        cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn compute(role: Role) -> DoorReadiness {
    if !needed() {
        return DoorReadiness::NotNeeded;
    }
    match ready_on_restricting_host(role) {
        Ok((door, signature)) => DoorReadiness::Ready { door, signature },
        Err(why) => {
            tracing::info!(
                role = role.name(),
                reason = %why.reason(&own_folder_or_placeholder()),
                "the signed door cannot run this payload"
            );
            DoorReadiness::Unready(why)
        }
    }
}

type Admitted = (Arc<InstalledDoor>, Option<Arc<SignatureFile>>);

fn ready_on_restricting_host(role: Role) -> Result<Admitted, DoorUnready> {
    if iii_filesystem::init::DOOR_BYTES.is_empty() {
        return Err(DoorUnready::NoDoorInBuild);
    }
    // An upgraded adapter in the same folder: its siblings and signatures are
    // the new build's. Never write this build's over them.
    if replaced_on_disk(std::fs::read_link("/proc/self/exe").ok().as_deref()) {
        return Err(DoorUnready::Refused("restart"));
    }
    // The door refuses a payload over its limit (`payload-size`): say so with
    // the size and the remedy before the root step's hint (it needs no door)
    // and before a copy of the whole file is made.
    if role == Role::Vmm
        && let Some(why) = std::fs::metadata("/proc/self/exe")
            .ok()
            .and_then(|m| payload_too_large(m.len()))
    {
        return Err(why);
    }
    // The hints name `<folder>/iii-door install` and `--trust-build <folder>`,
    // which hashes `<folder>/iii-jail`: both must be this build's.
    if let Err(e) = write_door_sibling() {
        tracing::warn!(error = %e, "cannot write iii-door beside the adapter");
    }
    if role == Role::Jail
        && let Err(e) = write_sibling(Role::Jail.payload_file(), iii_filesystem::init::JAIL_BYTES)
    {
        tracing::warn!(error = %e, "cannot write iii-jail beside the adapter");
    }
    if v1_leftovers() {
        return Err(DoorUnready::V1Leftovers);
    }
    if read_sysctl(paths::MEMFD_NOEXEC).as_deref() == Some("2") {
        return Err(DoorUnready::MemfdNoexec);
    }
    let door = Arc::new(pin_installed()?);
    let payload = image(role).map_err(|e| {
        tracing::warn!(role = role.name(), error = %e, "cannot make the payload image");
        DoorUnready::Refused("image")
    })?;
    let mut tried: Vec<(SignatureSource, String)> = Vec::new();
    for &source in sources(DEV_SIGN) {
        let Some(signature) = candidate(source, role, payload) else {
            continue;
        };
        match run_check(&door, role, payload.fd(), signature.as_ref()) {
            Ok(()) => return Ok((door, signature.map(Arc::new))),
            Err(token) if !SIGNATURE_TOKENS.contains(&token.as_str()) => {
                return Err(DoorUnready::from_check_token(&token));
            }
            Err(token) => tried.push((source, token)),
        }
    }
    Err(conclude(DEV_SIGN, &tried))
}

/// Where a signature candidate comes from, in the order [`door_ready`] tries
/// them; the first that `check` admits wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignatureSource {
    /// `<own folder>/<role.signature_file()>`: `O_NOFOLLOW|O_NONBLOCK`,
    /// regular, at most `SIG_FILE_MAX` bytes, `SignatureFile::parse`.
    File,
    /// Dev self-sign in memory (cfg `door_dev_sign` only), with the key of
    /// [`dev_key_path`], epoch `iii_door::EPOCH_MIN`, arch native.
    DevSigned,
    /// No signature (`-`): a `--trust-build` pin must admit the payload. Tried
    /// only in dev builds (a release refuses with SignatureMissing).
    None,
}

/// The candidates a build tries, in order.
fn sources(dev: bool) -> &'static [SignatureSource] {
    if dev {
        &[
            SignatureSource::File,
            SignatureSource::DevSigned,
            SignatureSource::None,
        ]
    } else {
        &[SignatureSource::File]
    }
}

/// The candidate of `source`: `None` when it has none (no file, no dev key);
/// `Some(None)` is the `-` of [`SignatureSource::None`].
fn candidate(
    source: SignatureSource,
    role: Role,
    payload: &'static Image,
) -> Option<Option<SignatureFile>> {
    match source {
        SignatureSource::File => signature_file(role).map(Some),
        #[cfg(door_dev_sign)]
        SignatureSource::DevSigned => {
            let sha256 = payload.sha256().ok()?;
            dev_sign(role, &sha256).map(Some)
        }
        #[cfg(not(door_dev_sign))]
        SignatureSource::DevSigned => {
            let _ = payload;
            None
        }
        SignatureSource::None => Some(None),
    }
}

/// The reason when every candidate refused with a signature token (`tried`;
/// empty when no candidate existed).
///
/// - A pin that does not match: the host pins builds ([`DoorUnready::PinnedBuildDiffers`]).
/// - Dev build: the dev signature's refusal when there was one (no dev key:
///   [`DoorUnready::KeyNotTrusted`], whose hint makes and trusts one).
/// - Release build: the file's refusal; no file is [`DoorUnready::SignatureMissing`].
fn conclude(dev: bool, tried: &[(SignatureSource, String)]) -> DoorUnready {
    if tried.iter().any(|(_, token)| token == "pin-mismatch") {
        return DoorUnready::PinnedBuildDiffers;
    }
    let refusal_of = |wanted: SignatureSource| {
        tried
            .iter()
            .find(|(source, _)| *source == wanted)
            .map(|(_, token)| classify(token, false))
    };
    if dev {
        return match refusal_of(SignatureSource::DevSigned) {
            Some(DoorUnready::AdapterRevoked) => DoorUnready::AdapterRevoked,
            _ => DoorUnready::KeyNotTrusted,
        };
    }
    refusal_of(SignatureSource::File).unwrap_or(DoorUnready::SignatureMissing)
}

// ---------------------------------------------------------------------------
// The installed door

/// Whether a v1 root-step copy is still installed.
fn v1_leftovers() -> bool {
    paths::V1_COPIES
        .iter()
        .any(|copy| std::fs::symlink_metadata(copy.installed).is_ok())
}

/// Pin the installed door and read its `--abi` line.
pub(crate) fn pin_installed() -> Result<InstalledDoor, DoorUnready> {
    let path = Path::new(paths::INSTALLED);
    // Absent is the common case: answer it without the full chain check.
    if let Err(e) = std::fs::symlink_metadata(path)
        && e.kind() == io::ErrorKind::NotFound
    {
        return Err(DoorUnready::Absent);
    }
    let meta = paths::check_root_path(path).map_err(|e| match e {
        RootPath::Absent => DoorUnready::Absent,
        _ => DoorUnready::UnsafeInstall,
    })?;
    // Root-owned 0711: the adapter runs it as "other".
    if meta.mode() & 0o001 == 0 {
        return Err(DoorUnready::UnsafeInstall);
    }
    let fd: OwnedFd = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| DoorUnready::UnsafeInstall)?
        .into();
    // The file checked is the file pinned.
    let pinned = fstat(fd.as_fd()).map_err(|_| DoorUnready::UnsafeInstall)?;
    if (pinned.st_dev, pinned.st_ino) != (meta.dev(), meta.ino()) {
        return Err(DoorUnready::UnsafeInstall);
    }
    let abi = read_abi(fd.as_fd()).ok_or(DoorUnready::DoorTooOld)?;
    if !abi_ok(&abi) {
        return Err(DoorUnready::DoorTooOld);
    }
    Ok(InstalledDoor { fd, abi })
}

/// Whether this adapter runs with a door that shows `abi`.
fn abi_ok(abi: &AbiLine) -> bool {
    abi.abi == iii_door::DOOR_ABI && abi.rev >= MIN_DOOR_REV && abi.epoch_min >= iii_door::EPOCH_MIN
}

/// `<door> --abi`, parsed.
fn read_abi(door: BorrowedFd<'_>) -> Option<AbiLine> {
    let mut cmd = Command::new(format!("/proc/self/fd/{}", door.as_raw_fd()));
    cmd.arg0(paths::DOOR_NAME)
        .arg("--abi")
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let out = run_bounded(cmd, ABI_TIMEOUT).ok()?;
    if !out.status.success() {
        return None;
    }
    AbiLine::parse(std::str::from_utf8(&out.stdout).ok()?)
}

fn fstat(fd: BorrowedFd<'_>) -> io::Result<libc::stat> {
    // SAFETY: an all-zero stat is valid; fstat fills it for a live descriptor.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: as above.
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut st) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(st)
}

// ---------------------------------------------------------------------------
// Running the door

/// A finished child's status and its first [`OUTPUT_MAX`] bytes of output.
struct Finished {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Run `cmd` to its end, or kill it after `limit`. The door prints one short
/// line, so the pipes are read after the exit.
fn run_bounded(mut cmd: Command, limit: Duration) -> io::Result<Finished> {
    let mut child = cmd.spawn()?;
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the door timed out",
            ));
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let stdout = read_pipe(child.stdout.take());
    let stderr = read_pipe(child.stderr.take());
    Ok(Finished {
        status,
        stdout,
        stderr,
    })
}

/// The first [`OUTPUT_MAX`] bytes of a finished child's pipe.
fn read_pipe(pipe: Option<impl Read>) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Some(pipe) = pipe {
        let _ = pipe.take(OUTPUT_MAX).read_to_end(&mut bytes);
    }
    bytes
}

/// The token of the door's stderr line `iii-door: <token>: <text>`.
fn token_of(stderr: &[u8]) -> Option<&str> {
    std::str::from_utf8(stderr)
        .ok()?
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("iii-door: ")?.split_once(": "))
        .map(|(token, _)| token)
}

/// `<door> v1 check <role> <payload> <sig|->` from the real start's state
/// ([`door_pre_exec`]): `Ok`, or the refusal's token.
fn run_check(
    door: &InstalledDoor,
    role: Role,
    payload: BorrowedFd<'static>,
    signature: Option<&SignatureFile>,
) -> Result<(), String> {
    let signature = signature
        .map(signature_memfd)
        .transpose()
        .map_err(|_| "sig-memfd".to_string())?;
    let mut cmd = door_command(
        door,
        check_args(
            role,
            payload.as_raw_fd(),
            signature.as_ref().map(AsRawFd::as_raw_fd),
        ),
    );
    cmd.env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let keep: Vec<RawFd> = std::iter::once(payload.as_raw_fd())
        .chain(signature.as_ref().map(AsRawFd::as_raw_fd))
        .collect();
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: door_pre_exec and getppid make only async-signal-safe syscalls;
    // `keep` is allocated before the fork and only read in the child.
    unsafe {
        cmd.pre_exec(move || {
            door_pre_exec(&keep)?;
            // The parent died before PDEATHSIG was set: do not run orphaned.
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
    let out = match run_bounded(cmd, CHECK_TIMEOUT) {
        Ok(out) => out,
        Err(e) if e.kind() == io::ErrorKind::TimedOut => return Err("timeout".into()),
        Err(_) => return Err("spawn".into()),
    };
    drop(signature);
    if out.status.success() {
        return Ok(());
    }
    if out.status.code().is_none() {
        return Err("signal".into());
    }
    Err(token_of(&out.stderr).unwrap_or("unknown").to_string())
}

/// The process state every door child starts from, the check and the real
/// starts alike (design section 12, Readiness): no inheritable or ambient
/// capability, `no_new_privs`, `PDEATHSIG` = SIGKILL, every descriptor >= 3
/// close-on-exec but `keep` (the payload and signature descriptors).
/// `PDEATHSIG` fires when the spawning thread exits; the caller checks
/// `getppid()` after this call (the parent may die before it).
///
/// # Safety
/// Call only in a `pre_exec` closure: raw async-signal-safe syscalls only,
/// no allocation.
pub(crate) unsafe fn door_pre_exec(keep: &[RawFd]) -> io::Result<()> {
    crate::sealed::inherited::drop_inherited();
    // SAFETY: scalar prctl and close_range calls.
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
            || libc::syscall(
                libc::SYS_close_range,
                3u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) != 0
        {
            return Err(io::Error::last_os_error());
        }
        for &fd in keep {
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

/// The door's argv after its path, for an exec: `v1 <role> <payload-fd>
/// <sig-fd|-> -- <mode> [arg…]`. The numbers are the descriptors in the child.
pub(crate) fn exec_args(
    role: Role,
    payload_fd: RawFd,
    signature_fd: Option<RawFd>,
    mode: &str,
    args: &[OsString],
) -> Vec<OsString> {
    let mut argv = request_args(role, payload_fd, signature_fd);
    argv.push("--".into());
    argv.push(mode.into());
    argv.extend(args.iter().cloned());
    argv
}

/// The door's argv after its path, for a check: `v1 check <role> <payload-fd>
/// <sig-fd|->`.
pub(crate) fn check_args(
    role: Role,
    payload_fd: RawFd,
    signature_fd: Option<RawFd>,
) -> Vec<OsString> {
    let mut argv: Vec<OsString> = vec!["v1".into(), "check".into()];
    argv.extend(
        request_args(role, payload_fd, signature_fd)
            .into_iter()
            .skip(1),
    );
    argv
}

fn request_args(role: Role, payload_fd: RawFd, signature_fd: Option<RawFd>) -> Vec<OsString> {
    vec![
        "v1".into(),
        role.name().into(),
        payload_fd.to_string().into(),
        signature_fd
            .map_or_else(|| "-".to_string(), |fd| fd.to_string())
            .into(),
    ]
}

/// The shared "exec through the door": the command that runs `mode` of
/// `role`'s payload through the installed door. The vm part
/// (`cli/sealed_vm/linux.rs`, role `vmm`, mode `__sealed-vmm`) and the jail
/// part (`cli/sealed_jail/linux.rs`, `cli/jail_boot.rs`, `cli/jail_build.rs`,
/// `sandbox_daemon/jail.rs` probe; role `jail`) call this and own their
/// `pre_exec`, env and stdio ([`door_command`]).
pub(crate) fn exec_through_door(
    door: &InstalledDoor,
    role: Role,
    payload_fd: RawFd,
    signature_fd: Option<RawFd>,
    mode: &str,
    args: &[OsString],
) -> Command {
    door_command(door, exec_args(role, payload_fd, signature_fd, mode, args))
}

/// A command that runs the pinned door (`/proc/self/fd/<door.fd>`) with
/// `args` ([`exec_args`] or [`check_args`]). The caller sets the env (empty
/// for role `vmm`), stdio and its `pre_exec`, and keeps the payload and
/// signature descriptors open and not close-on-exec in the child
/// ([`door_pre_exec`]); the door descriptor itself stays close-on-exec (the
/// kernel resolves the path before it closes it).
pub(crate) fn door_command(door: &InstalledDoor, args: Vec<OsString>) -> Command {
    let mut cmd = Command::new(format!("/proc/self/fd/{}", door.fd.as_raw_fd()));
    cmd.arg0(paths::DOOR_NAME).args(args);
    cmd
}

/// Everything one start needs to run `role`'s payload through the door.
#[derive(Debug)]
pub(crate) struct DoorStart {
    pub(crate) door: Arc<InstalledDoor>,
    pub(crate) role: Role,
    /// The payload image ([`vmm_image`] or [`jail_image`]).
    pub(crate) payload: BorrowedFd<'static>,
    /// The signature memfd; `None` passes `-` (a pin admits the payload).
    pub(crate) signature: Option<OwnedFd>,
}

impl DoorStart {
    /// [`exec_through_door`] with this start's descriptors.
    pub(crate) fn command(&self, mode: &str, args: &[OsString]) -> Command {
        exec_through_door(
            &self.door,
            self.role,
            self.payload.as_raw_fd(),
            self.signature.as_ref().map(AsRawFd::as_raw_fd),
            mode,
            args,
        )
    }

    /// The descriptors the child keeps: pass them to [`door_pre_exec`].
    pub(crate) fn keep(&self) -> Vec<RawFd> {
        std::iter::once(self.payload.as_raw_fd())
            .chain(self.signature.as_ref().map(AsRawFd::as_raw_fd))
            .collect()
    }
}

/// What a start of `role` runs: `Ok(None)` on a host that needs no door (run
/// the payload directly), the door with its payload and signature, or why
/// not.
pub(crate) fn start(role: Role) -> Result<Option<DoorStart>, DoorUnready> {
    let (door, signature) = match door_ready(role) {
        DoorReadiness::NotNeeded => return Ok(None),
        DoorReadiness::Unready(why) => return Err(why),
        DoorReadiness::Ready { door, signature } => (door, signature),
    };
    let payload = image(role).map_err(|_| DoorUnready::Refused("image"))?.fd();
    let signature = signature
        .as_deref()
        .map(signature_memfd)
        .transpose()
        .map_err(|_| DoorUnready::Refused("sig-memfd"))?;
    Ok(Some(DoorStart {
        door,
        role,
        payload,
        signature,
    }))
}

// ---------------------------------------------------------------------------
// Payload images

/// A sealed memfd image and its SHA-256 (computed once, when first asked).
#[derive(Debug)]
pub(crate) struct Image {
    fd: OwnedFd,
    sha256: OnceLock<[u8; 32]>,
}

impl Image {
    fn fd(&'static self) -> BorrowedFd<'static> {
        self.fd.as_fd()
    }

    /// SHA-256 of `[0, st_size)` by `pread`, as the door hashes it.
    fn sha256(&self) -> io::Result<[u8; 32]> {
        if let Some(sha) = self.sha256.get() {
            return Ok(*sha);
        }
        let sha = hash_fd(self.fd.as_fd())?;
        Ok(*self.sha256.get_or_init(|| sha))
    }
}

/// The image of `role`.
fn image(role: Role) -> io::Result<&'static Image> {
    match role {
        Role::Vmm => vmm_image_ref(),
        Role::Jail => jail_image_ref(),
    }
}

/// The daemon's `vmm` image, or the one a boot owner adopted.
static VMM: Mutex<VmmImage> = Mutex::new(VmmImage::Unmade);

#[derive(Debug)]
enum VmmImage {
    /// The daemon makes it at first need.
    Unmade,
    Made(&'static Image),
    /// A boot owner whose daemon passed none: it never makes its own.
    NotPassed,
}

/// Role `vmm`'s payload: ONE sealed memfd of this adapter's own bytes
/// (`/proc/self/exe`; `MFD_CLOEXEC|MFD_ALLOW_SEALING|MFD_EXEC`, seals WRITE,
/// GROW, SHRINK, SEAL; reopened read-only), made once by the long-lived
/// adapter daemon and passed by descriptor to every `__sealed-boot` owner, so
/// the VMMs share its pages. Its SHA-256 is computed once with it.
pub(crate) fn vmm_image() -> io::Result<(BorrowedFd<'static>, [u8; 32])> {
    let image = vmm_image_ref()?;
    Ok((image.fd(), image.sha256()?))
}

fn vmm_image_ref() -> io::Result<&'static Image> {
    let mut state = VMM.lock().unwrap_or_else(|e| e.into_inner());
    match *state {
        VmmImage::Made(image) => Ok(image),
        VmmImage::NotPassed => Err(io::Error::other(
            "the adapter daemon passed no vmm image to this boot owner",
        )),
        VmmImage::Unmade => {
            let image: &'static Image = Box::leak(Box::new(own_image()?));
            *state = VmmImage::Made(image);
            Ok(image)
        }
    }
}

/// The adapter's own bytes as a sealed memfd, hashed while copied.
fn own_image() -> io::Result<Image> {
    use sha2::Digest as _;
    let mut exe = File::open("/proc/self/exe")?;
    let mut sha = sha2::Sha256::new();
    let fd = sealed_memfd(c"sandbox-libkrun", true, |memfd| {
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = exe.read(&mut buf)?;
            if n == 0 {
                return Ok(());
            }
            sha.update(&buf[..n]);
            memfd.write_all(&buf[..n])?;
        }
    })?;
    Ok(Image {
        fd,
        sha256: OnceLock::from(<[u8; 32]>::from(sha.finalize())),
    })
}

/// The `__sealed-boot` argument that names the inherited `vmm` image.
pub(crate) const VMM_IMAGE_ARG: &str = "--vmm-image-fd";

/// Daemon side: when this daemon made the `vmm` image, pass it to the boot
/// owner `cmd` (appends [`VMM_IMAGE_ARG`] `<fd>`; the descriptor stays open
/// across that exec only); when no readiness ran yet, [`door_ready`] runs
/// and makes it. Nothing on a host that needs no door or where the door is
/// not ready (the boot owner's start then refuses with the reason).
pub(crate) fn attach_vmm_image(cmd: &mut Command) {
    let made = || match *VMM.lock().unwrap_or_else(|e| e.into_inner()) {
        VmmImage::Made(image) => Some(image),
        VmmImage::Unmade | VmmImage::NotPassed => None,
    };
    // No readiness made it yet (none ran in this process since the root
    // step): a ready door makes it, since the boot owner never makes one.
    let Some(made) = made().or_else(|| {
        let ready = matches!(door_ready(Role::Vmm), DoorReadiness::Ready { .. });
        ready.then(made).flatten()
    }) else {
        return;
    };
    let raw = made.fd.as_raw_fd();
    cmd.arg(VMM_IMAGE_ARG).arg(raw.to_string());
    // SAFETY: one fcntl on a descriptor that lives for the process.
    unsafe {
        cmd.pre_exec(move || {
            if libc::fcntl(raw, libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// Boot owner side, once, before any thread: adopt the image the daemon
/// passed (`raw`, from [`VMM_IMAGE_ARG`]), or record that it passed none. A
/// boot owner never makes its own. The descriptor must be inherited (not
/// close-on-exec), a memfd with the door's seals; it is made close-on-exec.
///
/// # Safety
/// `raw` came from this process's own argv in a fresh exec, and nothing else
/// owns it.
pub(crate) unsafe fn adopt_vmm_image(raw: Option<RawFd>) -> io::Result<()> {
    let mut state = VMM.lock().unwrap_or_else(|e| e.into_inner());
    let Some(raw) = raw else {
        *state = VmmImage::NotPassed;
        return Ok(());
    };
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "invalid vmm image descriptor");
    // SAFETY: integer-only queries before any ownership is taken.
    let (flags, seals) = unsafe {
        (
            libc::fcntl(raw, libc::F_GETFD),
            libc::fcntl(raw, libc::F_GET_SEALS),
        )
    };
    if raw <= 2 || flags != 0 || seals < 0 {
        return Err(invalid());
    }
    let required = iii_door::payload::REQUIRED_SEALS;
    if seals & required != required {
        return Err(invalid());
    }
    // SAFETY: the caller's precondition: an inherited descriptor nothing else owns.
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    // SAFETY: as above, on the now owned descriptor.
    if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let image: &'static Image = Box::leak(Box::new(Image {
        fd,
        sha256: OnceLock::new(),
    }));
    *state = VmmImage::Made(image);
    Ok(())
}

static JAIL: Mutex<Option<&'static Image>> = Mutex::new(None);

/// Role `jail`'s payload: one sealed memfd of `JAIL_BYTES` per process (as
/// `cli::sealed_jail::launcher` makes it today, plus `MFD_EXEC`), and its
/// SHA-256.
pub(crate) fn jail_image() -> io::Result<(BorrowedFd<'static>, [u8; 32])> {
    let image = jail_image_ref()?;
    Ok((image.fd(), image.sha256()?))
}

fn jail_image_ref() -> io::Result<&'static Image> {
    let mut made = JAIL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(image) = *made {
        return Ok(image);
    }
    let bytes = iii_filesystem::init::JAIL_BYTES;
    if bytes.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "this build has no embedded iii-jail",
        ));
    }
    use sha2::Digest as _;
    let fd = sealed_memfd(c"iii-jail", true, |memfd| memfd.write_all(bytes))?;
    let image: &'static Image = Box::leak(Box::new(Image {
        fd,
        sha256: OnceLock::from(<[u8; 32]>::from(sha2::Sha256::digest(bytes))),
    }));
    *made = Some(image);
    Ok(image)
}

/// A memfd filled by `fill`, sealed WRITE, GROW, SHRINK and SEAL, reopened
/// read-only (no writable descriptor stays: an exec of it would get
/// ETXTBSY). `exec`: ask for `MFD_EXEC` (Linux 6.3+; an older kernel's
/// EINVAL retries without it).
fn sealed_memfd(
    name: &CStr,
    exec: bool,
    fill: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<OwnedFd> {
    let flags = libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING;
    // A data memfd (the signature) is never executable: MFD_NOEXEC_SEAL.
    // Both flags are Linux 6.3; an older kernel says EINVAL and gets neither.
    let mode = if exec {
        libc::MFD_EXEC
    } else {
        libc::MFD_NOEXEC_SEAL
    };
    // SAFETY: a valid C string and flags.
    let mut raw = unsafe { libc::memfd_create(name.as_ptr(), flags | mode) };
    if raw < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL) {
        // SAFETY: as above.
        raw = unsafe { libc::memfd_create(name.as_ptr(), flags) };
    }
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new descriptor this function owns.
    let mut file = unsafe { File::from_raw_fd(raw) };
    fill(&mut file)?;
    // SAFETY: scalar fcntl on the owned descriptor.
    if unsafe { libc::fcntl(raw, libc::F_ADD_SEALS, iii_door::payload::REQUIRED_SEALS) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let read_only = File::open(format!("/proc/self/fd/{raw}"))?;
    drop(file);
    Ok(read_only.into())
}

/// SHA-256 of `[0, st_size)` of `fd` by `pread`.
fn hash_fd(fd: BorrowedFd<'_>) -> io::Result<[u8; 32]> {
    use sha2::Digest as _;
    let size = u64::try_from(fstat(fd)?.st_size).map_err(io::Error::other)?;
    let mut sha = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut at = 0u64;
    while at < size {
        let want = usize::try_from((size - at).min(buf.len() as u64)).map_err(io::Error::other)?;
        // SAFETY: `buf` holds at least `want` bytes.
        let n = unsafe {
            libc::pread(
                fd.as_raw_fd(),
                buf.as_mut_ptr().cast(),
                want,
                i64::try_from(at).map_err(io::Error::other)?,
            )
        };
        match n {
            n if n > 0 => {
                let n = n as usize;
                sha.update(&buf[..n]);
                at += n as u64;
            }
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            _ => {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::Interrupted {
                    return Err(e);
                }
            }
        }
    }
    Ok(sha.finalize().into())
}

// ---------------------------------------------------------------------------
// Signatures

/// The folder of this adapter binary.
/// `/proc/self/exe` names a file removed or replaced since this exec.
fn replaced_on_disk(exe: Option<&Path>) -> bool {
    exe.is_some_and(|p| p.as_os_str().as_encoded_bytes().ends_with(b" (deleted)"))
}

fn own_folder() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

fn own_folder_or_placeholder() -> PathBuf {
    own_folder().unwrap_or_else(|| PathBuf::from(FOLDER_PLACEHOLDER))
}

/// The signature file beside this binary, parsed; `None` when absent or bad.
pub(crate) fn signature_file(role: Role) -> Option<SignatureFile> {
    read_signature(&own_folder()?.join(role.signature_file()))
}

fn read_signature(path: &Path) -> Option<SignatureFile> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > SIG_FILE_MAX as u64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(SIG_FILE_MAX);
    file.take(SIG_FILE_MAX as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    SignatureFile::parse(&bytes).ok()
}

/// The dev key's path: `III_DEV_SIGNING_KEY` when set (then never the
/// default; empty: no key), else `<passwd home of this uid>/.config/iii/dev-key`.
/// The adapter never creates a key (see crates/iii-door/DESIGN-NOTES.md).
#[cfg(door_dev_sign)]
pub(crate) fn dev_key_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(iii_door::devkey::DEV_KEY_ENV) {
        return (!path.is_empty()).then(|| PathBuf::from(path));
    }
    let user = nix::unistd::User::from_uid(nix::unistd::geteuid()).ok()??;
    Some(user.dir.join(iii_door::devkey::DEV_KEY_REL))
}

/// Sign `payload_sha256` for `role` with the dev key (`iii_door::sign`); `None`
/// when no dev key is readable (`devkey` read rules).
#[cfg(door_dev_sign)]
pub(crate) fn dev_sign(role: Role, payload_sha256: &[u8; 32]) -> Option<SignatureFile> {
    sign_with_key_at(&dev_key_path()?, role, payload_sha256)
}

/// [`dev_sign`] with the key at `path`.
#[cfg(door_dev_sign)]
fn sign_with_key_at(path: &Path, role: Role, payload_sha256: &[u8; 32]) -> Option<SignatureFile> {
    let seed = read_dev_key(path)?;
    Some(iii_door::sign::sign_payload(
        &seed,
        role,
        Arch::native()?,
        iii_door::EPOCH_MIN,
        payload_sha256,
    ))
}

/// The dev key's seed at `path`: `O_NOFOLLOW|O_NONBLOCK|O_CLOEXEC`, a
/// regular file owned by this uid with no group or other bit, exactly 65
/// bytes (`iii_door::devkey`).
#[cfg(door_dev_sign)]
fn read_dev_key(path: &Path) -> Option<[u8; 32]> {
    use iii_door::devkey::{KEY_FILE_LEN, parse_key_file};
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || meta.uid() != nix::unistd::geteuid().as_raw()
        || meta.mode() & 0o077 != 0
        || meta.len() != KEY_FILE_LEN as u64
    {
        tracing::warn!(
            path = %path.display(),
            "the dev key is ignored: it must be a regular file of this user, mode 0600, \
             64 hex digits and a newline"
        );
        return None;
    }
    let mut bytes = Vec::with_capacity(KEY_FILE_LEN);
    file.take(KEY_FILE_LEN as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    parse_key_file(&bytes)
}

/// The dev key variable to give a child this adapter starts with a cleared
/// environment (`__sealed-boot`, `__jail-boot`, `__jail-build`), so its own
/// self-sign uses the daemon's key. `None` in a release build or when unset.
pub(crate) fn dev_key_env() -> Option<(&'static str, OsString)> {
    dev_key_env_from(|key: &str| std::env::var_os(key))
}

/// [`dev_key_env`] from `var` (this process's environment in the adapter).
fn dev_key_env_from(var: impl Fn(&str) -> Option<OsString>) -> Option<(&'static str, OsString)> {
    #[cfg(door_dev_sign)]
    {
        let key = iii_door::devkey::DEV_KEY_ENV;
        var(key).map(|value| (key, value))
    }
    #[cfg(not(door_dev_sign))]
    {
        let _ = var;
        None
    }
}

/// A sealed memfd (`MFD_CLOEXEC|MFD_ALLOW_SEALING`, all four seals) holding
/// `signature.to_text()`: the sig-fd. The door reads it with `pread` from 0,
/// so one memfd may serve concurrent doors.
pub(crate) fn signature_memfd(signature: &SignatureFile) -> io::Result<OwnedFd> {
    let text = signature.to_text();
    sealed_memfd(c"iii-sig", false, |memfd| memfd.write_all(text.as_bytes()))
}

// ---------------------------------------------------------------------------
// Siblings

/// Write `DOOR_BYTES` beside this binary as `iii-door` (0755, atomic, as
/// `sandbox_daemon::jail::write_if_different`) so the hint's command exists.
pub(crate) fn write_door_sibling() -> Result<PathBuf, String> {
    write_sibling(paths::DOOR_NAME, iii_filesystem::init::DOOR_BYTES)
}

/// Write `bytes` beside this binary as `name`.
fn write_sibling(name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    if bytes.is_empty() {
        return Err(format!("this build has no embedded {name}"));
    }
    let path = own_folder()
        .ok_or("the adapter binary has no folder")?
        .join(name);
    write_if_different(&path, bytes)?;
    Ok(path)
}

/// Write `bytes` to `path` with mode 0755, whatever the umask, unless it holds
/// them already (then only the mode is made 0755). Atomic: a running
/// program keeps its old file.
fn write_if_different(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let executable = || std::fs::Permissions::from_mode(0o755);
    let same = std::fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64)
        && std::fs::read(path).is_ok_and(|have| have == bytes);
    if same {
        let mode = std::fs::metadata(path).map_or(0, |m| m.mode());
        if mode & 0o777 == 0o755 {
            return Ok(());
        }
        return std::fs::set_permissions(path, executable())
            .map_err(|e| format!("chmod {}: {e}", path.display()));
    }
    let name = path
        .file_name()
        .map_or_else(|| "sibling".into(), |n| n.to_string_lossy().into_owned());
    // Unique per call: two threads (or `jail::resolve_launcher`, which uses
    // `.<name>.<pid>`) never share a temporary file.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".{name}.{}.door{n}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let write = || -> io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(&tmp)?;
        // The mode of open() is masked by the umask: set it explicitly.
        file.set_permissions(executable())?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("write {}: {e}", path.display())
    })
}

// ---------------------------------------------------------------------------
// Tests' readiness

#[cfg(test)]
thread_local! {
    static TEST_READINESS: std::cell::RefCell<[Option<DoorReadiness>; 2]> =
        const { std::cell::RefCell::new([None, None]) };
}

/// Test only: the readiness [`door_ready`] gives on this thread (`None`:
/// the real one).
#[cfg(test)]
pub(crate) fn set_test_readiness(role: Role, readiness: Option<DoorReadiness>) {
    TEST_READINESS.with(|slots| slots.borrow_mut()[Cache::slot(role)] = readiness);
}

#[cfg(test)]
fn test_readiness(role: Role) -> Option<DoorReadiness> {
    TEST_READINESS.with(|slots| slots.borrow()[Cache::slot(role)].clone())
}

#[cfg(test)]
mod tests;
