//! Arches: the name in the signed message and the signature file, and the
//! native-ELF check of the payload (design section 12, review H3: a foreign
//! arch payload would run under a binfmt_misc emulator with the door's label).

use crate::error::DoorError;

/// `e_machine` of x86_64.
pub const EM_X86_64: u16 = 62;
/// `e_machine` of aarch64.
pub const EM_AARCH64: u16 = 183;
/// The ELF64 header the door checks: the first bytes of the hashed bytes.
pub const ELF_HEADER_LEN: usize = 64;

/// A CPU arch the door supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    /// The name in the signed message and the signature file.
    pub const fn name(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86_64",
            Arch::Aarch64 => "aarch64",
        }
    }

    /// The arch whose [`Arch::name`] is exactly `name`.
    pub fn from_name(name: &[u8]) -> Option<Arch> {
        match name {
            b"x86_64" => Some(Arch::X86_64),
            b"aarch64" => Some(Arch::Aarch64),
            _ => None,
        }
    }

    pub const fn e_machine(self) -> u16 {
        match self {
            Arch::X86_64 => EM_X86_64,
            Arch::Aarch64 => EM_AARCH64,
        }
    }

    /// The arch this door was compiled for. `None` on any other arch: the
    /// door then refuses every `v1` call.
    pub const fn native() -> Option<Arch> {
        if cfg!(target_arch = "x86_64") {
            Some(Arch::X86_64)
        } else if cfg!(target_arch = "aarch64") {
            Some(Arch::Aarch64)
        } else {
            None
        }
    }

    /// The arch of a Rust target triple's first part (`x86_64-unknown-linux-gnu`
    /// → x86_64): how the sign job names the arch of a release target.
    pub fn from_target_triple(triple: &str) -> Option<Arch> {
        Arch::from_name(triple.split('-').next()?.as_bytes())
    }
}

/// Refuse (`DoorError::NotNativeElf`) unless `header` (the first
/// [`ELF_HEADER_LEN`] bytes of the hashed payload, from the same `pread` pass
/// as the hash) is an ELF64 little-endian executable for `arch`:
///
/// | offset | field        | required                         |
/// |--------|--------------|----------------------------------|
/// | 0..4   | magic        | `7f 45 4c 46`                    |
/// | 4      | EI_CLASS     | 2 (ELFCLASS64)                   |
/// | 5      | EI_DATA      | 1 (ELFDATA2LSB)                  |
/// | 6      | EI_VERSION   | 1                                |
/// | 16..18 | e_type (LE)  | 2 (ET_EXEC) or 3 (ET_DYN)        |
/// | 18..20 | e_machine    | `arch.e_machine()`               |
/// | 20..24 | e_version    | 1                                |
///
/// A shorter `header` is refused.
pub fn check_native_elf(header: &[u8], arch: Arch) -> Result<(), DoorError> {
    let _ = (header, arch);
    unimplemented!("iii-door crate: ELF header check")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for arch in [Arch::X86_64, Arch::Aarch64] {
            assert_eq!(Arch::from_name(arch.name().as_bytes()), Some(arch));
        }
        assert_eq!(Arch::from_name(b"amd64"), None);
        assert_eq!(
            Arch::from_target_triple("aarch64-unknown-linux-gnu"),
            Some(Arch::Aarch64)
        );
        assert_eq!(
            Arch::from_target_triple("aarch64-apple-darwin"),
            Some(Arch::Aarch64)
        );
    }
}
