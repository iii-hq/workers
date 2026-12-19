// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The boundaries a `sandbox::create` can ask for (contract 1.7): a microVM
//! (KVM on Linux, Hypervisor.framework on Apple Silicon macOS), or on Linux a
//! jail of namespaces on the host's kernel.

use crate::sandbox_daemon::adapters::VmBootLauncher;
use crate::sandbox_daemon::create::{BootHandle, BootParams, VmLauncher};
use crate::sandbox_daemon::errors::SandboxError;
use crate::sandbox_daemon::jail::JailLauncher;
use crate::wire::{BOUNDARY_JAIL, BOUNDARY_VM};

/// The boundaries this adapter makes on this host now, the default first. A
/// VM needs the embedded init too: without it every VM create fails.
pub fn host_boundaries() -> Vec<&'static str> {
    offered(
        iii_filesystem::init::has_init() && vm_usable(),
        jail_usable(),
    )
}

/// A VM first when the host runs one: the stronger boundary is the default.
pub fn offered(vm: bool, jail: bool) -> Vec<&'static str> {
    let mut list = Vec::with_capacity(2);
    if vm {
        list.push(BOUNDARY_VM);
    }
    if jail {
        list.push(BOUNDARY_JAIL);
    }
    list
}

/// Linux: `/dev/kvm` opens for read and write, as `__vm-boot` needs.
#[cfg(target_os = "linux")]
pub fn vm_usable() -> bool {
    std::fs::File::options()
        .read(true)
        .write(true)
        .open("/dev/kvm")
        .is_ok()
}

/// macOS: Hypervisor.framework on Apple Silicon (this adapter's microVMs
/// need it), when the kernel says it runs here.
#[cfg(target_os = "macos")]
pub fn vm_usable() -> bool {
    cfg!(target_arch = "aarch64") && hv_support()
}

/// `kern.hv_support` is 1: Hypervisor.framework runs on this Mac. It is 0,
/// or absent, in a VM without nested virtualization.
#[cfg(target_os = "macos")]
pub(crate) fn hv_support() -> bool {
    let mut value: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>();
    // SAFETY: a NUL-terminated name; `value` and `len` hold one c_int and its
    // size for the whole call; no new value is set.
    let rc = unsafe {
        libc::sysctlbyname(
            c"kern.hv_support".as_ptr(),
            (&raw mut value).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    rc == 0 && len == std::mem::size_of::<libc::c_int>() && value == 1
}

/// No microVM of this adapter runs on another host.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn vm_usable() -> bool {
    false
}

#[cfg(target_os = "linux")]
fn jail_usable() -> bool {
    crate::sandbox_daemon::jail::usable().is_ok()
}

#[cfg(not(target_os = "linux"))]
fn jail_usable() -> bool {
    false
}

/// The launcher of `sandbox::create`: a VM or a jail, as the request picks.
pub struct BoundaryLauncher {
    pub vm: VmBootLauncher,
    pub jail: JailLauncher,
}

#[async_trait::async_trait]
impl VmLauncher for BoundaryLauncher {
    fn boundaries(&self) -> Vec<&'static str> {
        host_boundaries()
    }

    fn preflight(&self, boundary: &str) -> Result<(), SandboxError> {
        match boundary {
            BOUNDARY_JAIL => self.jail.preflight(),
            _ => self.vm.preflight(boundary),
        }
    }

    async fn boot(&self, params: &BootParams) -> Result<BootHandle, SandboxError> {
        match params.boundary {
            BOUNDARY_JAIL => self.jail.boot(params).await,
            _ => self.vm.boot(params).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_vm_is_the_default_when_the_host_runs_one() {
        assert_eq!(offered(true, true), vec!["vm", "jail"]);
        assert_eq!(offered(false, true), vec!["jail"]);
        assert_eq!(offered(true, false), vec!["vm"]);
        assert!(offered(false, false).is_empty());
    }

    #[test]
    fn a_build_without_the_init_offers_no_vm() {
        if !iii_filesystem::init::has_init() {
            assert!(!host_boundaries().contains(&BOUNDARY_VM));
        }
    }

    /// `hv_support` reads what `sysctl` prints, and a Mac never offers a
    /// jail.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_reads_kern_hv_support_and_offers_no_jail() {
        let out = std::process::Command::new("/usr/sbin/sysctl")
            .args(["-n", "kern.hv_support"])
            .output()
            .unwrap();
        let printed = out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "1";
        assert_eq!(hv_support(), printed);
        assert!(!host_boundaries().contains(&BOUNDARY_JAIL));
    }
}
