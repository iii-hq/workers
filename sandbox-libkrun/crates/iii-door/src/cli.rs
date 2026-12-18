//! The command line (design sections 3, 4, 12). `args` below is argv without
//! `argv[0]` (the door ignores its own `argv[0]`).
//!
//! ```text
//! iii-door --abi
//! iii-door v1 <vmm|jail> <payload-fd> <sig-fd|-> -- <mode> [arg…]
//! iii-door v1 check <vmm|jail> <payload-fd> <sig-fd|->
//! iii-door install [--trust-key <file>]… [--trust-dev-key] [--trust-build <folder>]
//! iii-door uninstall
//! ```
//!
//! - `--abi`, `install` and `uninstall` take nothing else than shown.
//! - `<payload-fd>`, `<sig-fd>`: decimal, no sign, no leading zero, 3 to
//!   `i32::MAX`, different from each other. `<sig-fd>` may be `-`: no
//!   signature (a pin must then match).
//! - The `--` is required before `<mode>`; `<mode>` is the payload's
//!   `argv[1]` and must be one of [`crate::Role::modes`].
//! - Role `vmm`: nothing after `<mode>` ([`DoorError::VmmArgs`]).
//! - `install`: options in any order; `--trust-key` may repeat;
//!   `--trust-dev-key` and `--trust-build` at most once. `<file>` is a
//!   65-byte public key file (`devkey::parse_key_file`). `<folder>` holds
//!   `sandbox-libkrun` (pinned as role vmm; read only by an x86_64 door) and
//!   `iii-jail` (pinned as role jail); a file that is read must exist.
//! - Errors: a bad role is [`DoorError::Role`], a bad mode
//!   [`DoorError::Mode`], a bad descriptor number [`DoorError::Fds`], anything
//!   else [`DoorError::Usage`].

use crate::{error::DoorError, role::Role};
use std::ffi::OsString;
use std::path::PathBuf;

/// `v1 <role> …` and `v1 check <role> …`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub role: Role,
    pub payload_fd: i32,
    /// `None` for `-`.
    pub signature_fd: Option<i32>,
}

/// `install` options.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstallOptions {
    /// `--trust-key <file>`, in order.
    pub trust_keys: Vec<PathBuf>,
    /// `--trust-dev-key`.
    pub trust_dev_key: bool,
    /// `--trust-build <folder>`.
    pub trust_build: Option<PathBuf>,
}

/// One parsed command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// `v1 <role> <payload-fd> <sig-fd|-> -- <mode> [arg…]`.
    Exec {
        request: Request,
        /// The payload's `argv[1]`.
        mode: OsString,
        /// The payload's `argv[2..]`.
        args: Vec<OsString>,
    },
    /// `v1 check <role> <payload-fd> <sig-fd|->`.
    Check(Request),
    /// `--abi`.
    Abi,
    /// `install …`.
    Install(InstallOptions),
    /// `uninstall`.
    Uninstall,
}

/// Parse argv without `argv[0]`. Pure: opens nothing, checks no descriptor.
pub fn parse(args: &[OsString]) -> Result<Command, DoorError> {
    let _ = args;
    unimplemented!("iii-door crate: argv grammar")
}

/// The door's `main`: parse, run, print at most one line on stderr (the
/// [`DoorError`] `Display`), and return the exit code. `--abi` prints
/// `abi::AbiLine::current().to_line()` on stdout. Returns only on refusal or
/// for the commands that do not exec.
#[cfg(target_os = "linux")]
pub fn main_with(args: &[OsString]) -> i32 {
    if args.len() == 1 && args[0] == "--abi" {
        print!("{}", crate::abi::AbiLine::current().to_line());
        return crate::error::EXIT_OK;
    }
    unimplemented!("iii-door crate: dispatch of v1, check, install and uninstall")
}
