//! Roles: which payload the door runs, the `argv[1]` values it allows, and the
//! rules for the rest of argv and for the environment (design sections 3, 12).
//!
//! | role | payload file      | argv[0] set by the door | argv[1] allowed                       | rest of argv | env          | arches signed       | payload copied |
//! |------|-------------------|-------------------------|---------------------------------------|--------------|--------------|---------------------|----------------|
//! | vmm  | `sandbox-libkrun` | `sandbox-libkrun`       | `__sealed-vmm`                        | none (argc 2)| must be empty| x86_64              | no (132 MiB)   |
//! | jail | `iii-jail`        | `iii-jail`              | `__managed-v1`, `run`, `build`, `probe` | any          | passed as is | x86_64, aarch64     | yes (3.5 MiB)  |

use crate::arch::Arch;

/// The suffix of a signature file beside its binary: `<binary>.iii-sig`.
pub const SIG_SUFFIX: &str = ".iii-sig";

/// `argv[1]` values of role `vmm`.
pub const VMM_MODES: &[&str] = &["__sealed-vmm"];
/// `argv[1]` values of role `jail`. Not `install`/`uninstall`: v2 `iii-jail`
/// has none (design section 12, review M5).
pub const JAIL_MODES: &[&str] = &["__managed-v1", "run", "build", "probe"];

/// What the payload is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// The adapter `sandbox-libkrun`, run as `__sealed-vmm`.
    Vmm,
    /// The launcher `iii-jail`.
    Jail,
}

/// Every role, in the order `install` writes pins.
pub const ROLES: [Role; 2] = [Role::Vmm, Role::Jail];

/// What the door does with its own environment for a role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvRule {
    /// The door refuses unless its environment is empty, and execs the
    /// payload with an empty one.
    Empty,
    /// The door execs the payload with its own environment, unchanged.
    PassThrough,
}

/// What may follow `argv[1]` in the payload's argv.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgRule {
    /// Nothing: the payload's argv is exactly `[argv0, argv[1]]` (argc 2).
    None,
    /// Any arguments, passed as given.
    Any,
}

impl Role {
    /// The name in argv, the signature file and the signed message.
    pub const fn name(self) -> &'static str {
        match self {
            Role::Vmm => "vmm",
            Role::Jail => "jail",
        }
    }

    /// The role whose [`Role::name`] is exactly `name`.
    pub fn from_name(name: &[u8]) -> Option<Role> {
        match name {
            b"vmm" => Some(Role::Vmm),
            b"jail" => Some(Role::Jail),
            _ => None,
        }
    }

    /// The `argv[0]` the door gives the payload.
    pub const fn argv0(self) -> &'static str {
        self.payload_file()
    }

    /// The payload's file name in a release archive or a build folder.
    pub const fn payload_file(self) -> &'static str {
        match self {
            Role::Vmm => "sandbox-libkrun",
            Role::Jail => "iii-jail",
        }
    }

    /// The signature file beside the payload: [`Role::payload_file`] +
    /// [`SIG_SUFFIX`].
    pub const fn signature_file(self) -> &'static str {
        match self {
            Role::Vmm => "sandbox-libkrun.iii-sig",
            Role::Jail => "iii-jail.iii-sig",
        }
    }

    /// The `argv[1]` values this role allows.
    pub const fn modes(self) -> &'static [&'static str] {
        match self {
            Role::Vmm => VMM_MODES,
            Role::Jail => JAIL_MODES,
        }
    }

    /// Whether `mode` (the payload's `argv[1]`) is allowed: exact bytes.
    pub fn allows_mode(self, mode: &[u8]) -> bool {
        self.modes().iter().any(|m| m.as_bytes() == mode)
    }

    pub const fn env_rule(self) -> EnvRule {
        match self {
            Role::Vmm => EnvRule::Empty,
            Role::Jail => EnvRule::PassThrough,
        }
    }

    pub const fn arg_rule(self) -> ArgRule {
        match self {
            Role::Vmm => ArgRule::None,
            Role::Jail => ArgRule::Any,
        }
    }

    /// The arches a release signs this role for. The sealed VMM filter
    /// exists only for x86_64, so `vmm` is never signed for aarch64.
    pub const fn signed_arches(self) -> &'static [Arch] {
        match self {
            Role::Vmm => &[Arch::X86_64],
            Role::Jail => &[Arch::X86_64, Arch::Aarch64],
        }
    }

    /// Whether the door runs a private copy of the payload (sealed memfd,
    /// mode 0100) in place of the caller's descriptor, so the payload stays
    /// non-dumpable after the exec (design section 12, review H2).
    pub const fn copies_payload(self) -> bool {
        match self {
            Role::Vmm => false,
            Role::Jail => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_files_agree() {
        for role in ROLES {
            assert_eq!(Role::from_name(role.name().as_bytes()), Some(role));
            assert_eq!(
                role.signature_file(),
                format!("{}{SIG_SUFFIX}", role.payload_file())
            );
        }
        assert_eq!(Role::from_name(b"VMM"), None);
        assert_eq!(Role::from_name(b"check"), None);
        assert!(Role::Jail.allows_mode(b"run"));
        assert!(!Role::Jail.allows_mode(b"install"));
        assert!(!Role::Vmm.allows_mode(b"__vmm-ns-v1"));
    }

    #[test]
    fn modes_are_exact_bytes() {
        for mode in JAIL_MODES {
            assert!(Role::Jail.allows_mode(mode.as_bytes()));
            assert!(!Role::Vmm.allows_mode(mode.as_bytes()));
            for bad in [
                format!("{mode}\0"),
                format!("{mode} "),
                format!(" {mode}"),
                mode.to_uppercase(),
                mode[..mode.len() - 1].to_string(),
            ] {
                assert!(!Role::Jail.allows_mode(bad.as_bytes()), "{bad:?}");
            }
        }
        assert!(Role::Vmm.allows_mode(b"__sealed-vmm"));
        assert!(!Role::Jail.allows_mode(b"__sealed-vmm"));
        for bad in [&b""[..], b"install", b"uninstall", b"--", b"__vmm-ns-v1"] {
            assert!(!Role::Jail.allows_mode(bad) && !Role::Vmm.allows_mode(bad));
        }
    }

    #[test]
    fn rules_per_role() {
        assert_eq!(Role::Vmm.env_rule(), EnvRule::Empty);
        assert_eq!(Role::Vmm.arg_rule(), ArgRule::None);
        assert_eq!(Role::Vmm.signed_arches(), &[Arch::X86_64]);
        assert!(!Role::Vmm.copies_payload());
        assert_eq!(Role::Jail.env_rule(), EnvRule::PassThrough);
        assert_eq!(Role::Jail.arg_rule(), ArgRule::Any);
        assert_eq!(Role::Jail.signed_arches(), &[Arch::X86_64, Arch::Aarch64]);
        assert!(Role::Jail.copies_payload());
        assert_eq!(Role::Vmm.argv0(), "sandbox-libkrun");
        assert_eq!(Role::Jail.argv0(), "iii-jail");
    }
}
