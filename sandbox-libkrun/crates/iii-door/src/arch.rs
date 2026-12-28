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
    let Some(h) = header.get(..ELF_HEADER_LEN) else {
        return Err(DoorError::NotNativeElf);
    };
    let le16 = |at: usize| u16::from_le_bytes([h[at], h[at + 1]]);
    let le32 = |at: usize| u32::from_le_bytes([h[at], h[at + 1], h[at + 2], h[at + 3]]);
    let ok = h[..4] == *b"\x7fELF"
        && h[4] == 2
        && h[5] == 1
        && h[6] == 1
        && matches!(le16(16), 2 | 3)
        && le16(18) == arch.e_machine()
        && le32(20) == 1;
    if ok {
        Ok(())
    } else {
        Err(DoorError::NotNativeElf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal ELF64 LE header for `machine`, `e_type` 3.
    fn header(machine: u16) -> [u8; ELF_HEADER_LEN] {
        let mut h = [0u8; ELF_HEADER_LEN];
        h[..4].copy_from_slice(b"\x7fELF");
        h[4] = 2;
        h[5] = 1;
        h[6] = 1;
        h[16..18].copy_from_slice(&3u16.to_le_bytes());
        h[18..20].copy_from_slice(&machine.to_le_bytes());
        h[20..24].copy_from_slice(&1u32.to_le_bytes());
        h
    }

    #[test]
    fn a_native_elf_header_passes_for_its_arch_only() {
        for arch in [Arch::X86_64, Arch::Aarch64] {
            let h = header(arch.e_machine());
            assert_eq!(check_native_elf(&h, arch), Ok(()));
            let mut exec = h;
            exec[16] = 2; // ET_EXEC
            assert_eq!(check_native_elf(&exec, arch), Ok(()));
            // Longer input: only the header counts.
            let mut long = h.to_vec();
            long.extend_from_slice(&[0xff; 100]);
            assert_eq!(check_native_elf(&long, arch), Ok(()));
            let other = match arch {
                Arch::X86_64 => Arch::Aarch64,
                Arch::Aarch64 => Arch::X86_64,
            };
            assert_eq!(check_native_elf(&h, other), Err(DoorError::NotNativeElf));
        }
    }

    #[test]
    fn every_other_header_is_refused() {
        let good = header(EM_X86_64);
        // One byte changed: (what, offset, value).
        let cases = [
            ("magic", 0, 0x7e),
            ("magic E", 1, b'e'),
            ("ELFCLASS32", 4, 1),
            ("big endian", 5, 2),
            ("EI_VERSION", 6, 0),
            ("ET_REL", 16, 1),
            ("ET_CORE", 16, 4),
            ("e_type high byte", 17, 1),
            ("i386", 18, 3),
            ("x86_64 with high byte", 19, 1),
            ("e_version 0", 20, 0),
            ("e_version high", 23, 1),
        ];
        for (name, at, value) in cases {
            let mut h = good;
            h[at] = value;
            assert_eq!(
                check_native_elf(&h, Arch::X86_64),
                Err(DoorError::NotNativeElf),
                "{name}"
            );
        }
        let mut script = good;
        script[..4].copy_from_slice(b"#!/b");
        assert_eq!(
            check_native_elf(&script, Arch::X86_64),
            Err(DoorError::NotNativeElf)
        );
        for len in [0, 4, 20, ELF_HEADER_LEN - 1] {
            assert_eq!(
                check_native_elf(&good[..len], Arch::X86_64),
                Err(DoorError::NotNativeElf),
                "{len} bytes"
            );
        }
    }

    #[test]
    fn this_test_binary_is_native() {
        let Some(arch) = Arch::native() else { return };
        let exe = std::fs::read("/proc/self/exe").unwrap_or_default();
        if cfg!(target_os = "linux") {
            assert_eq!(check_native_elf(&exe, arch), Ok(()));
        }
    }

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
