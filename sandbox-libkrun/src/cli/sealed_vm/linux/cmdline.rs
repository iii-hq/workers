//! The guest kernel truncates its command line at `COMMAND_LINE_SIZE` with no
//! error; the VMM's own 16 KiB check (msb_krun_arch `CMDLINE_MAX_SIZE`) is not
//! the guest's limit. On x86 every virtio-mmio device and every guest env pair
//! is on the command line, so the boot owner checks the bound before the VMM.
#![allow(dead_code)] // TODO(A): call `check` after `GrantPlan::prepare`.

use crate::sealed::control::StartupFailure;

/// `COMMAND_LINE_SIZE` of the embedded x86 guest kernel, terminating NUL included.
pub(super) const GUEST_CMDLINE_LIMIT: usize = 2048;
/// Upper bound of one ` virtio_mmio.device=4K@0x<addr>:<irq>` entry (x86).
pub(super) const DEVICE_ENTRY: usize = 37;

/// The guest env pairs that go on the command line, as the VMM gets them.
pub(super) fn guest_env(
    _id: &str,
    _cwd: &str,
    _mib: u32,
    _ip: std::net::Ipv4Addr,
    _gw: std::net::Ipv4Addr,
) -> Vec<(String, String)> {
    todo!("A: the 11 pairs that confined.rs sets today")
}

/// `guest_env` before the network stack exists: the widest IPv4 strings.
pub(super) fn planned_env(_id: &str, _cwd: &str, _mib: u32) -> Vec<(String, String)> {
    todo!("A: guest_env with the widest addresses")
}

/// Refuse before boot if the guest command line could pass the guest limit.
/// `grant_devices` are the virtio-fs grant devices (at most `folders` and
/// `files`); the fixed device set comes from `confined.rs`.
pub(super) fn check(
    _env: &[(String, String)],
    _grant_devices: usize,
) -> Result<(), StartupFailure> {
    todo!("A: conservative bound of base + env + devices against GUEST_CMDLINE_LIMIT")
}
