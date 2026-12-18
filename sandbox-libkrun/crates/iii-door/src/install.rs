//! `install` and `uninstall` (root only; design sections 4, 12; review M4,
//! M5, D1, L5).
//!
//! ```text
//! install:
//!   euid == 0, else InstallNotRoot
//!   inputs: one child, dropped fully to SUDO_USER (getpwnam: setgroups/initgroups, setresgid, setresuid),
//!           reads --trust-key files, --trust-build files (sha256), --trust-dev-key (reads or creates);
//!           sends only 64-hex lines to root over a pipe. Without SUDO_USER (or SUDO_USER=root):
//!           --trust-dev-key is refused; --trust-key/--trust-build are read by root itself, and only
//!           when check_root_path passes on them (root-owned file and folders).
//!           Every open: O_NOFOLLOW|O_NONBLOCK|O_CLOEXEC, regular file, size cap.
//!   INSTALL_DIR: mkdir, then chown root:root and chmod 0755 explicitly; refuse if a parent is unsafe
//!   copy /proc/self/exe -> INSTALLED (temp file in INSTALL_DIR, fchmod 0711, fsync, rename)
//!   write TRUST_FILE (temp + rename, 0644): REPLACES the old file; print every old line not in the new one
//!   AppArmor on: write PROFILE_PATH (0644, PROFILE_TEXT), APPARMOR_PARSER -r with an empty env
//!   V1_COPIES: unload each loaded profile, then remove its profile file and its copy
//!   print one line per action
//! uninstall:
//!   euid == 0; unload and remove the iii-door profile, remove INSTALLED and TRUST_FILE, then the V1_COPIES
//! ```
//!
//! Both are idempotent. Neither runs entry checks: root runs them.

use crate::{cli::InstallOptions, error::DoorError, trust::Pin};

/// Who reads the user's input files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reader {
    /// A child dropped to this user (from `SUDO_USER` and the passwd entry).
    User {
        name: String,
        uid: u32,
        gid: u32,
        home: std::path::PathBuf,
    },
    /// Root itself (no `SUDO_USER`): root-owned paths only.
    Root,
}

/// What the inputs give the trust file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustInputs {
    /// Public keys, in option order, without repeats.
    pub keys: Vec<[u8; 32]>,
    /// `--trust-build` pins: vmm (x86_64 doors only), then jail.
    pub pins: Vec<Pin>,
}

/// The reader for this `install`.
pub fn reader() -> Result<Reader, DoorError> {
    unimplemented!("iii-door crate: SUDO_USER lookup")
}

/// Read the inputs as `reader` (forked child for [`Reader::User`]).
pub fn read_inputs(reader: &Reader, options: &InstallOptions) -> Result<TrustInputs, DoorError> {
    let _ = (reader, options);
    unimplemented!("iii-door crate: dropped-privilege input reader")
}

/// The exact text `install` writes to the trust file: a `#` header line,
/// then one `trust::key_line` per key, then one `trust::pin_line` per pin,
/// each with LF.
pub fn trust_file_text(inputs: &TrustInputs) -> String {
    let _ = inputs;
    unimplemented!("iii-door crate: trust file text")
}

/// `install`. Returns the lines to print.
pub fn install(options: &InstallOptions) -> Result<Vec<String>, DoorError> {
    let _ = options;
    unimplemented!("iii-door crate: install")
}

/// `uninstall`. Returns the lines to print.
pub fn uninstall() -> Result<Vec<String>, DoorError> {
    unimplemented!("iii-door crate: uninstall")
}
