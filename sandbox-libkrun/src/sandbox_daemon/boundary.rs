// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The boundaries a `sandbox::create` can ask for (contract 1.7): a microVM,
//! or on Linux a jail of namespaces on the host's kernel.

use crate::wire::{BOUNDARY_JAIL, BOUNDARY_VM};

/// The boundaries this host makes now, the default first.
pub fn host_boundaries() -> Vec<&'static str> {
    offered(vm_usable(), jail_usable())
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

/// macOS: Hypervisor.framework, which `__vm-boot` checks at boot.
#[cfg(not(target_os = "linux"))]
pub fn vm_usable() -> bool {
    cfg!(target_os = "macos")
}

#[cfg(target_os = "linux")]
fn jail_usable() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
fn jail_usable() -> bool {
    false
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
}
