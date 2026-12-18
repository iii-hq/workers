//! Every refusal and failure of the door, with a stable token, exit code and
//! one-line text. The door prints exactly one line on stderr:
//!
//! ```text
//! iii-door: <token>: <text>
//! ```
//!
//! Texts never name a key id, a key or a hash (design section 4.1). Tokens
//! and exit codes are an interface: the adapter maps `check`'s token to its
//! readiness reason (`sandbox-libkrun` `sealed::door::DoorUnready`), and tests
//! and smoke cases match them. Add variants; never reuse a token.
//!
//! | exit | when                                                                 |
//! |------|----------------------------------------------------------------------|
//! | 0    | `check` passed; `--abi`, `install`, `uninstall` done                  |
//! | 1    | `install` / `uninstall` failed                                       |
//! | 2    | usage (every command); `v1 <role>`: an entry check refused           |
//! | 3    | `v1 check`: any refusal (entry, trust, payload, signature)           |
//! | 4    | `v1 <role>`: the payload descriptor refused                           |
//! | 5    | `v1 <role>`: the trust file, signature or pin refused                 |
//! | 6    | `v1 <role>`: `execveat` failed (nothing ran)                          |
//!
//! After a successful exec the process is the payload, so its exit codes are
//! the payload's: the adapter learns a start refusal's reason by running
//! `check` from the same state (design section 12, Readiness).

use std::fmt;

pub const EXIT_OK: i32 = 0;
pub const EXIT_INSTALL: i32 = 1;
pub const EXIT_ENTRY: i32 = 2;
pub const EXIT_CHECK: i32 = 3;
pub const EXIT_PAYLOAD: i32 = 4;
pub const EXIT_SIGNATURE: i32 = 5;
pub const EXIT_EXEC: i32 = 6;

/// A refusal or failure. See the module table for exit codes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoorError {
    // Usage (exit 2).
    /// argv does not match the grammar of [`crate::cli`].
    Usage,

    // Entry checks (exit 2), in the order [`crate::entry::check_all`] runs them.
    /// `/proc/self/status` could not be read through a procfs descriptor, or
    /// did not parse.
    StatusUnreadable,
    /// `Seccomp:` is not `0`: a filter is attached (design section 12, H1).
    Seccomp,
    /// euid is 0.
    Root,
    /// uid, euid, suid and fsuid are not all equal.
    Ids,
    /// One of CapInh, CapPrm, CapEff, CapAmb is not zero.
    Caps,
    /// `NoNewPrivs:` is not `1`.
    NoNewPrivs,
    /// `Threads:` is not `1`.
    Threads,
    /// `TracerPid:` is not `0`.
    Traced,
    /// `PR_GET_DUMPABLE` is 1 (`fs.suid_dumpable=1`, or a readable door file).
    Dumpable,
    /// The door was not compiled for a supported arch.
    UnsupportedArch,
    /// The role is not `vmm` or `jail`.
    Role,
    /// The payload's `argv[1]` is not allowed for the role.
    Mode,
    /// Role `vmm` got arguments after `argv[1]`.
    VmmArgs,
    /// Role `vmm` and the door's environment is not empty.
    VmmEnv,
    /// payload-fd or sig-fd is below 3, equal to the other, or not open.
    Fds,
    /// `/proc/self/uid_map` is not the initial user namespace's identity
    /// map: root-owned files and the status file mean nothing there.
    UserNamespace,

    // Trust file (exit 5).
    /// The trust file is unsafe (owner, mode, folders) or does not parse.
    TrustFile,

    // Payload (exit 4).
    /// payload-fd is not a regular memfd with the seals WRITE, GROW, SHRINK
    /// and SEAL.
    NotSealedMemfd,
    /// The payload is larger than [`crate::payload::PAYLOAD_MAX`] or smaller
    /// than an ELF header.
    PayloadSize,
    /// The payload has no owner execute bit (a `MFD_NOEXEC_SEAL` memfd).
    PayloadNotExecutable,
    /// `vm.memfd_noexec` is 2: no memfd can be executed.
    MemfdNoexec,
    /// The payload is not an ELF64 LE executable for the door's arch.
    NotNativeElf,
    /// A `pread` of the payload failed or came back short.
    PayloadRead,
    /// The private copy (role `jail`) could not be made.
    PayloadCopy,
    /// A role that passes the environment (`jail`) got a payload with a
    /// program interpreter (`PT_INTERP`): the label's exec is not secure
    /// (`AT_SECURE` 0), so `LD_PRELOAD` would run first.
    DynamicPayload,

    // Signature (exit 5).
    /// sig-fd could not be read, or holds more than
    /// [`crate::sigfile::SIG_FILE_MAX`] bytes.
    SignatureRead,
    /// The signature file does not parse.
    SignatureFormat,
    /// The signature is for another role.
    SignatureRole,
    /// The signature is for another arch.
    SignatureArch,
    /// The signature's epoch is below the door's epoch-min.
    Epoch,
    /// The signature's key id is neither compiled nor in the trust file.
    UnknownKey,
    /// The Ed25519 strict verification failed.
    BadSignature,
    /// No signature (`-`), no pins for the role.
    NoSignature,
    /// No signature (`-`), and no pin of the role matches.
    PinMismatch,

    // Exec (exit 6).
    /// `execveat` returned this errno.
    Exec(i32),

    // install / uninstall (exit 1).
    /// `install` or `uninstall` without euid 0.
    InstallNotRoot,
    /// `--trust-dev-key` without a `SUDO_USER` that names a non-root user.
    InstallNoSudoUser,
    /// A key file, dev key or build file was refused; the text says which.
    InstallInput(String),
    /// A file system step failed; the text says which.
    InstallIo(String),
    /// `apparmor_parser` failed; the text says how.
    InstallAppArmor(String),
}

impl DoorError {
    /// The stable token (second field of the stderr line).
    pub fn token(&self) -> &'static str {
        match self {
            DoorError::Usage => "usage",
            DoorError::StatusUnreadable => "status",
            DoorError::Seccomp => "seccomp",
            DoorError::Root => "root",
            DoorError::Ids => "ids",
            DoorError::Caps => "caps",
            DoorError::NoNewPrivs => "no-new-privs",
            DoorError::Threads => "threads",
            DoorError::Traced => "traced",
            DoorError::Dumpable => "dumpable",
            DoorError::UnsupportedArch => "unsupported-arch",
            DoorError::Role => "role",
            DoorError::Mode => "mode",
            DoorError::VmmArgs => "vmm-args",
            DoorError::VmmEnv => "vmm-env",
            DoorError::Fds => "fds",
            DoorError::UserNamespace => "userns",
            DoorError::TrustFile => "trust-file",
            DoorError::NotSealedMemfd => "not-sealed",
            DoorError::PayloadSize => "payload-size",
            DoorError::PayloadNotExecutable => "payload-noexec",
            DoorError::MemfdNoexec => "memfd-noexec",
            DoorError::NotNativeElf => "not-native",
            DoorError::PayloadRead => "payload-read",
            DoorError::PayloadCopy => "payload-copy",
            DoorError::DynamicPayload => "dynamic-payload",
            DoorError::SignatureRead => "sig-read",
            DoorError::SignatureFormat => "sig-format",
            DoorError::SignatureRole => "sig-role",
            DoorError::SignatureArch => "sig-arch",
            DoorError::Epoch => "epoch",
            DoorError::UnknownKey => "unknown-key",
            DoorError::BadSignature => "bad-signature",
            DoorError::NoSignature => "no-signature",
            DoorError::PinMismatch => "pin-mismatch",
            DoorError::Exec(_) => "exec",
            DoorError::InstallNotRoot => "not-root",
            DoorError::InstallNoSudoUser => "no-sudo-user",
            DoorError::InstallInput(_) => "install-input",
            DoorError::InstallIo(_) => "install-io",
            DoorError::InstallAppArmor(_) => "apparmor",
        }
    }

    /// The exit code in `v1 <role>`, `install` and `uninstall`. `v1 check`
    /// uses [`DoorError::check_exit_code`].
    pub fn exit_code(&self) -> i32 {
        match self {
            DoorError::Usage
            | DoorError::StatusUnreadable
            | DoorError::Seccomp
            | DoorError::Root
            | DoorError::Ids
            | DoorError::Caps
            | DoorError::NoNewPrivs
            | DoorError::Threads
            | DoorError::Traced
            | DoorError::Dumpable
            | DoorError::UnsupportedArch
            | DoorError::Role
            | DoorError::Mode
            | DoorError::VmmArgs
            | DoorError::VmmEnv
            | DoorError::Fds
            | DoorError::UserNamespace => EXIT_ENTRY,
            DoorError::NotSealedMemfd
            | DoorError::PayloadSize
            | DoorError::PayloadNotExecutable
            | DoorError::MemfdNoexec
            | DoorError::NotNativeElf
            | DoorError::PayloadRead
            | DoorError::PayloadCopy
            | DoorError::DynamicPayload => EXIT_PAYLOAD,
            DoorError::TrustFile
            | DoorError::SignatureRead
            | DoorError::SignatureFormat
            | DoorError::SignatureRole
            | DoorError::SignatureArch
            | DoorError::Epoch
            | DoorError::UnknownKey
            | DoorError::BadSignature
            | DoorError::NoSignature
            | DoorError::PinMismatch => EXIT_SIGNATURE,
            DoorError::Exec(_) => EXIT_EXEC,
            DoorError::InstallNotRoot
            | DoorError::InstallNoSudoUser
            | DoorError::InstallInput(_)
            | DoorError::InstallIo(_)
            | DoorError::InstallAppArmor(_) => EXIT_INSTALL,
        }
    }

    /// The exit code in `v1 check`: 2 for usage, 3 for every refusal (design
    /// section 3); the token tells them apart.
    pub fn check_exit_code(&self) -> i32 {
        match self {
            DoorError::Usage => EXIT_ENTRY,
            _ => EXIT_CHECK,
        }
    }

    /// The one-line text (third field of the stderr line).
    pub fn text(&self) -> String {
        let fixed = match self {
            DoorError::Usage => {
                "usage: iii-door v1 <vmm|jail> <payload-fd> <sig-fd|-> -- <mode> [arg…] | \
                 v1 check <vmm|jail> <payload-fd> <sig-fd|-> | --abi | \
                 install [--trust-key <file>]… [--trust-dev-key] [--trust-build <folder>] | uninstall"
            }
            DoorError::StatusUnreadable => "cannot read /proc/self/status through procfs",
            DoorError::Seccomp => "a seccomp filter is attached: start the door without one",
            DoorError::Root => "the door does not run as root",
            DoorError::Ids => "uid, euid, suid and fsuid differ",
            DoorError::Caps => "the caller holds capabilities",
            DoorError::NoNewPrivs => "no_new_privs is not set",
            DoorError::Threads => "the door has more than one thread",
            DoorError::Traced => "the door is traced",
            DoorError::Dumpable => {
                "the door is dumpable: install it with `iii-door install` and keep \
                 fs.suid_dumpable at 0 or 2"
            }
            DoorError::UnsupportedArch => {
                "this role does not run on this door's arch (role vmm: x86_64 only)"
            }
            DoorError::Role => "the role is not vmm or jail",
            DoorError::Mode => "this mode is not allowed for the role",
            DoorError::VmmArgs => "role vmm takes no argument after its mode",
            DoorError::VmmEnv => "role vmm needs an empty environment",
            DoorError::Fds => "payload-fd and sig-fd must be distinct open descriptors >= 3",
            DoorError::UserNamespace => "the door runs only in the initial user namespace",
            DoorError::TrustFile => "the trust file is unsafe or does not parse",
            DoorError::NotSealedMemfd => "the payload is not a sealed memfd",
            DoorError::PayloadSize => "the payload size is out of range",
            DoorError::PayloadNotExecutable => "the payload memfd is not executable",
            DoorError::MemfdNoexec => "vm.memfd_noexec=2 forbids running a memfd",
            DoorError::NotNativeElf => "the payload is not a native ELF executable",
            DoorError::PayloadRead => "cannot read the payload",
            DoorError::PayloadCopy => "cannot copy the payload",
            DoorError::DynamicPayload => {
                "the payload needs a program interpreter: role jail runs static executables only"
            }
            DoorError::SignatureRead => "cannot read the signature",
            DoorError::SignatureFormat => "the signature file does not parse",
            DoorError::SignatureRole => "the signature is for another role",
            DoorError::SignatureArch => "the signature is for another arch",
            DoorError::Epoch => "the signature's epoch is below this door's epoch-min",
            DoorError::UnknownKey => "the signing key is not trusted by this door",
            DoorError::BadSignature => "the signature does not match the payload",
            DoorError::NoSignature => "no signature and no pin for this role",
            DoorError::PinMismatch => "no signature and no pin matches the payload",
            DoorError::InstallNotRoot => "run it as root: sudo <folder>/iii-door install",
            DoorError::InstallNoSudoUser => {
                "--trust-dev-key needs sudo from the developer's account (SUDO_USER); \
                 use --trust-key <file> otherwise"
            }
            DoorError::Exec(errno) => return format!("execveat failed: errno {errno}"),
            DoorError::InstallInput(what) => return format!("refused input: {what}"),
            DoorError::InstallIo(what) => return format!("install failed: {what}"),
            DoorError::InstallAppArmor(what) => return format!("apparmor_parser: {what}"),
        };
        fixed.to_string()
    }
}

impl fmt::Display for DoorError {
    /// The full stderr line, without the final LF.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "iii-door: {}: {}", self.token(), self.text())
    }
}

impl std::error::Error for DoorError {}
