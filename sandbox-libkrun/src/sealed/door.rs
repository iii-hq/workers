//! The adapter's side of the signed door (root step v2, design sections 5,
//! 12). Not wired in yet: the integration replaces the v1 root step
//! (`root_step`, `__vmm-ns-v1`, the installed `iii-jail` by path) with these.
//!
//! ```text
//! door_ready(role) ── restricting host? no ──> NotNeeded (direct exec, as today)
//!   │ yes
//!   ├─ DOOR_BYTES empty ──────────────────────> NoDoorInBuild
//!   ├─ v1 copies present ─────────────────────> V1Leftovers (refuse while present, review M5)
//!   ├─ pin_installed(): check_root_path ──────> Absent | UnsafeInstall
//!   ├─ `<door> --abi`: abi 1, rev >= MIN_DOOR_REV, epoch-min >= EPOCH_MIN ──> else DoorTooOld
//!   └─ for each signature candidate (file, dev self-sign, none):
//!        `<door> v1 check <role> <image> <sig>` from the real start's pre_exec state
//!        exit 0 ──> Ready(candidate) ; else the token ──> DoorUnready
//! cached per role: Ready 60 s, Unready 10 s; forget_readiness() after any refusal at start
//! ```
//!
//! Feeds `seal_unavailable` (`sandbox_daemon/mod.rs` `adapter_info`, through
//! `cli::sealed_vm::unavailable` and `cli::sealed_jail::unavailable`) and
//! `boundaries` (`sandbox_daemon/boundary.rs`, `sandbox_daemon/jail.rs`
//! `usable`).
#![allow(dead_code)] // The skeleton: the integration wires these in.

use iii_door::{Role, abi::AbiLine, sigfile::SignatureFile};
use std::ffi::OsString;
use std::os::fd::{BorrowedFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// The lowest door revision (`--abi` `rev`) this adapter runs with. Raise it
/// when the door gets a security fix the adapter needs: hosts with an older
/// door are asked for the root step again (review M6).
pub(crate) const MIN_DOOR_REV: u32 = 1;
/// How long a passed check is trusted (design section 12, Readiness).
pub(crate) const READY_TTL: Duration = Duration::from_secs(60);
/// How long a failed check is kept before the next try (as `jail::usable`).
pub(crate) const UNREADY_TTL: Duration = Duration::from_secs(10);
/// The longest reason line (Compose's limit). A longer text names
/// `<adapter folder>` in place of the folder.
pub(crate) const REASON_MAX: usize = 200;
/// Whether this build self-signs with a dev key (cfg `door_dev_sign`: every
/// build but a release, see `build.rs`). A release build never names
/// `--trust-dev-key`.
pub(crate) const DEV_SIGN: bool = cfg!(door_dev_sign);
/// The note `adapter::info` adds when
/// `/proc/sys/kernel/apparmor_restrict_unprivileged_unconfined` is 0.
pub(crate) const UNCONFINED_NOTE: &str = "apparmor_restrict_unprivileged_unconfined=0: any local \
     program can take the iii-door label with aa-exec";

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
    /// `fs.suid_dumpable` is not 1 (a readable door file).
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
    /// `check`: `memfd-noexec` or `payload-noexec`.
    MemfdNoexec,
    /// `check`: `dumpable` with `fs.suid_dumpable` = 1.
    SuidDumpable,
    /// `check`: `seccomp` (the adapter runs under a seccomp filter).
    Seccomp,
    /// `check`: any other token.
    Refused(&'static str),
}

impl DoorUnready {
    /// The `check` token's reason (stderr `iii-door: <token>: …`, exit 2 or 3).
    /// Signature tokens map to [`DoorUnready::SignatureMissing`]; in a dev
    /// build the caller tries the next signature candidate first.
    pub(crate) fn from_check_token(token: &str) -> DoorUnready {
        let _ = token;
        unimplemented!("adapter integration: map door tokens")
    }

    /// The reason line for the adapter in `folder` (at most [`REASON_MAX`]
    /// characters). `{folder}` below is the folder, or `<adapter folder>` when
    /// the line would be longer than [`REASON_MAX`] with it:
    ///
    /// | reason              | text |
    /// |---------------------|------|
    /// | NoDoorInBuild       | `this build has no embedded iii-door (Linux release builds embed it with embed-init)` |
    /// | Absent              | `root step needed: sudo {folder}/iii-door install` |
    /// | UnsafeInstall       | `root step needed again: the installed door is not root-owned or is writable: sudo {folder}/iii-door install` |
    /// | V1Leftovers         | `root step needed again: the v1 root step is installed: sudo {folder}/iii-door install` |
    /// | DoorTooOld          | `root step needed again: the installed door is too old: sudo {folder}/iii-door install` |
    /// | AdapterRevoked      | `the installed door no longer accepts this adapter version: upgrade the adapter` |
    /// | KeyNotTrusted       | `root step needed again: the door does not trust this adapter's key: sudo {folder}/iii-door install` (+ ` --trust-dev-key` when [`DEV_SIGN`]) |
    /// | PinnedBuildDiffers  | `root step needed again: the pinned build differs: sudo {folder}/iii-door install --trust-build {folder}` |
    /// | SignatureMissing    | `the adapter's signature is missing or bad: reinstall the adapter` |
    /// | MemfdNoexec         | `vm.memfd_noexec=2 forbids the door's memfd exec` |
    /// | SuidDumpable        | `fs.suid_dumpable=1 makes the door refuse: set it to 0 or 2` |
    /// | Seccomp             | `the adapter runs under a seccomp filter (systemd SystemCallFilter= or a container): the door refuses` |
    /// | Refused(token)      | `the installed door refused: {token}` |
    pub(crate) fn reason(&self, folder: &Path) -> String {
        let _ = folder;
        unimplemented!("adapter integration: reason texts")
    }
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
/// `apparmor_restrict_unprivileged_userns` = 1; `root_step::userns_restricted`).
pub(crate) fn needed() -> bool {
    unimplemented!("adapter integration: restricting host")
}

/// The readiness of `role` on this host, cached (module diagram).
pub(crate) fn door_ready(role: Role) -> DoorReadiness {
    let _ = role;
    unimplemented!("adapter integration: door_ready")
}

/// Drop the cache: a start refusal makes the next `door_ready` check again.
pub(crate) fn forget_readiness() {
    unimplemented!("adapter integration: cache reset")
}

/// Write `DOOR_BYTES` beside this binary as `iii-door` (0755, atomic, as
/// `sandbox_daemon::jail::write_if_different`) so the hint's command exists.
pub(crate) fn write_door_sibling() -> Result<PathBuf, String> {
    unimplemented!("adapter integration: write iii-door beside the adapter")
}

/// Pin the installed door and read its `--abi` line.
pub(crate) fn pin_installed() -> Result<InstalledDoor, DoorUnready> {
    unimplemented!("adapter integration: pin the installed door")
}

/// Role `vmm`'s payload: ONE sealed memfd of this adapter's own bytes
/// (`/proc/self/exe`; `MFD_CLOEXEC|MFD_ALLOW_SEALING|MFD_EXEC`, seals WRITE,
/// GROW, SHRINK, SEAL; reopened read-only), made once by the long-lived
/// adapter daemon and passed by descriptor to every `__sealed-boot` owner, so
/// the VMMs share its pages. Its SHA-256 is computed once with it.
pub(crate) fn vmm_image() -> std::io::Result<(BorrowedFd<'static>, [u8; 32])> {
    unimplemented!("adapter integration: the daemon's vmm memfd")
}

/// Role `jail`'s payload: one sealed memfd of `JAIL_BYTES` per process (as
/// `cli::sealed_jail::launcher` makes it today, plus `MFD_EXEC`), and its
/// SHA-256.
pub(crate) fn jail_image() -> std::io::Result<(BorrowedFd<'static>, [u8; 32])> {
    unimplemented!("adapter integration: the launcher memfd")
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

/// The signature file beside this binary, parsed; `None` when absent or bad.
pub(crate) fn signature_file(role: Role) -> Option<SignatureFile> {
    let _ = role;
    unimplemented!("adapter integration: read <folder>/<role>.iii-sig")
}

/// The dev key's path: `III_DEV_SIGNING_KEY` when set (then never the
/// default), else `<passwd home of this uid>/.config/iii/dev-key`. The
/// adapter never creates a key (see crates/iii-door/DESIGN-NOTES.md).
#[cfg(door_dev_sign)]
pub(crate) fn dev_key_path() -> Option<PathBuf> {
    unimplemented!("adapter integration: dev key path")
}

/// Sign `payload_sha256` for `role` with the dev key (`iii_door::sign`); `None`
/// when no dev key is readable (`devkey` read rules).
#[cfg(door_dev_sign)]
pub(crate) fn dev_sign(role: Role, payload_sha256: &[u8; 32]) -> Option<SignatureFile> {
    let _ = (role, payload_sha256);
    unimplemented!("adapter integration: dev self-sign")
}

/// A sealed memfd (`MFD_CLOEXEC|MFD_ALLOW_SEALING`, all four seals) holding
/// `signature.to_text()`: the sig-fd. The door reads it with `pread` from 0,
/// so one memfd may serve concurrent doors.
pub(crate) fn signature_memfd(signature: &SignatureFile) -> std::io::Result<OwnedFd> {
    let _ = signature;
    unimplemented!("adapter integration: signature memfd")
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
) -> std::process::Command {
    door_command(door, exec_args(role, payload_fd, signature_fd, mode, args))
}

/// A command that runs the pinned door (`/proc/self/fd/<door.fd>`) with
/// `args` ([`exec_args`] or [`check_args`]). The caller sets the env (empty
/// for role `vmm`), stdio and its `pre_exec`, and keeps the payload and
/// signature descriptors open and not close-on-exec in the child; the door
/// descriptor itself stays close-on-exec.
pub(crate) fn door_command(door: &InstalledDoor, args: Vec<OsString>) -> std::process::Command {
    let _ = (door, args);
    unimplemented!("adapter integration: door command")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argv_follows_the_door_grammar() {
        let args = exec_args(Role::Jail, 5, None, "run", &["--ctl-fd".into(), "3".into()]);
        assert_eq!(args, ["v1", "jail", "5", "-", "--", "run", "--ctl-fd", "3"]);
        assert_eq!(
            check_args(Role::Vmm, 7, Some(8)),
            ["v1", "check", "vmm", "7", "8"]
        );
    }
}
