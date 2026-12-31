//! Which computer a download is for.

use std::path::Path;

/// As the list names it: `darwin-aarch64`, `linux-x86_64-musl`, ….
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Platform {
    os: Os,
    arm: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Os {
    Darwin,
    Linux,
    /// Linux with musl in place of glibc, such as Alpine.
    LinuxMusl,
    Windows,
}

impl Platform {
    pub(super) fn parse(name: &str) -> Option<Self> {
        let (os, arch) = name.split_once('-')?;
        let (arch, musl) = match arch.strip_suffix("-musl") {
            Some(arch) => (arch, true),
            None => (arch, false),
        };
        let os = match (os, musl) {
            ("darwin", false) => Os::Darwin,
            ("linux", false) => Os::Linux,
            ("linux", true) => Os::LinuxMusl,
            ("windows", false) => Os::Windows,
            _ => return None,
        };
        let arm = match arch {
            "aarch64" => true,
            "x86_64" => false,
            _ => return None,
        };
        Some(Self { os, arm })
    }

    /// The computer the worker runs on. None: the list has nothing for it.
    pub fn here() -> Option<Self> {
        let arch = std::env::consts::ARCH;
        // Asked of the computer, because the worker itself may be built with
        // musl and run on one with glibc.
        let loader = |dir: &str, name: &str| Path::new(dir).join(name).exists();
        let musl = loader("/lib", &format!("ld-musl-{arch}.so.1"));
        let glibc = ["/lib", "/lib64"]
            .iter()
            .any(|dir| loader(dir, "ld-linux-aarch64.so.1") || loader(dir, "ld-linux-x86-64.so.2"));
        let os = match std::env::consts::OS {
            "macos" => "darwin",
            os => os,
        };
        let libc = if os == "linux" && musl && !glibc {
            "-musl"
        } else {
            ""
        };
        Self::parse(&format!("{os}-{arch}{libc}"))
    }

    pub(super) fn is_mac(self) -> bool {
        self.os == Os::Darwin
    }

    pub(super) fn is_musl(self) -> bool {
        self.os == Os::LinuxMusl
    }

    pub(super) fn is_windows(self) -> bool {
        self.os == Os::Windows
    }

    /// The platforms whose downloads run here, the best one first: Windows on
    /// ARM also runs programs for x86.
    pub(super) fn runs(self) -> impl Iterator<Item = Self> {
        let x86 = Self { arm: false, ..self };
        std::iter::once(self).chain((self.os == Os::Windows && self.arm).then_some(x86))
    }
}
