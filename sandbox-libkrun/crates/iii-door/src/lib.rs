//! `iii-door`, the signed door (root step v2): the one program that `sudo
//! <adapter folder>/iii-door install` puts under the AppArmor profile
//! `iii-door` (`flags=(unconfined) { userns, }`). It runs only payloads signed
//! by a trusted key, or pinned by hash, and execs them in place.
//!
//! ```text
//! adapter ── sealed memfd (payload) + memfd (signature) ──> iii-door v1 <role> <pfd> <sfd> -- <mode> …
//!   entry checks (entry) ─ trust file (trust) ─ payload (payload) ─ signature (verify)
//!   └─ execveat(payload, "", [argv0, mode, …], envp, AT_EMPTY_PATH): same PID, label kept
//! ```
//!
//! Design: `signed-door-design.md` sections 3, 4 and 12 (12 overrides).
//! `DESIGN-NOTES.md` beside this crate answers the review's open points.
//!
//! The format modules (roles, arches, signed message, signature file, trust
//! file, `--abi` line, key ids) compile on every platform: the adapter uses
//! them too. The modules that touch descriptors and processes are Linux only.

pub mod abi;
pub mod arch;
pub mod cli;
pub mod devkey;
pub mod entry;
pub mod error;
pub mod hex;
pub mod keys;
pub mod message;
pub mod paths;
pub mod role;
pub mod sigfile;
pub mod trust;
pub mod verify;

#[cfg(target_os = "linux")]
pub mod exec;
#[cfg(target_os = "linux")]
pub mod install;
#[cfg(target_os = "linux")]
pub mod payload;
#[cfg(feature = "dev-sign")]
pub mod sign;
#[cfg(target_os = "linux")]
pub mod userns;

pub use arch::Arch;
pub use error::DoorError;
pub use keys::{EPOCH_MIN, KeyId, RELEASE_KEYS, TrustedKey};
pub use role::Role;

/// The invocation grammar: `iii-door v1 …`, and the first number of the
/// `--abi` line. A new grammar is a new door binary and a new root step.
pub const DOOR_ABI: u32 = 1;

/// This door's revision, printed by `--abi` (`rev <n>`). Raise it with every
/// change to the door's checks; an adapter that needs a fix raises its own
/// minimum (`sandbox-libkrun` `sealed::door::MIN_DOOR_REV`), which asks for the
/// root step again on hosts with an older door (review M6).
pub const DOOR_REV: u32 = 1;
