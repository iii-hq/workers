//! The guest kernel truncates its command line at `COMMAND_LINE_SIZE` with no
//! error; the VMM's own 16 KiB check (msb_krun_arch `CMDLINE_MAX_SIZE`) is not
//! the guest's limit. On x86 every virtio-mmio device and every guest env pair
//! is on the command line, so the boot owner checks the bound before the VMM.

use crate::sealed::control::StartupFailure;
use iii_supervisor::{env_channel, sealed_gate};
use std::net::Ipv4Addr;

/// `COMMAND_LINE_SIZE` of the embedded x86 guest kernel, terminating NUL included.
pub(in crate::cli::sealed_vm) const GUEST_CMDLINE_LIMIT: usize = 2048;
/// Upper bound of one ` virtio_mmio.device=4K@0x<addr>:<irq>` entry (x86).
pub(in crate::cli::sealed_vm) const DEVICE_ENTRY: usize = 37;
/// Every virtio-mmio device of `confined.rs` besides the grant devices,
/// counted wide: rng and generation (msb_krun defaults), the console,
/// `/dev/root`, the workspace snapshot, the lower disk, the network, and the
/// vsock that the VMM adds only for TSI.
pub(in crate::cli::sealed_vm) const FIXED_DEVICES: usize = 8;
/// Everything else on the line (msb_krun 0.1.42, msb_krun_vmm 0.1.45): the
/// x86 prolog with `root=` and `init=` (150 B); the `KRUN_INIT`,
/// `KRUN_WORKDIR`, empty `KRUN_RLIMITS`, `KRUN_ENV=` and 20-digit
/// `KRUN_BOOT_START_NS` words (95 B); the ` -- ` epilog (5 B); the NUL. That
/// is 251 B; the rest is room for a word that a VMM update adds. aarch64
/// (HVF, R8 spike S0): 230 B measured with the NUL, no device on the line
/// (they are in the device tree, `per_device` 0), and the same 2048 B limit.
const BASE: usize = 320;
/// The aarch64 base that S0 measured (`/proc/cmdline` 1082 chars less the
/// 853 B of the 11 pairs, plus the NUL).
#[cfg(test)]
const AARCH64_MEASURED_BASE: usize = 230;
const _: () = assert!(230 + 64 <= BASE, "room above the aarch64 base");
/// The quoting of one env pair: ` KEY="value"`.
const PAIR: usize = 4;

/// The guest env pairs that go on the command line, as the VMM gets them.
pub(in crate::cli::sealed_vm) fn guest_env(
    id: &str,
    cwd: &str,
    mib: u32,
    ip: Ipv4Addr,
    gw: Ipv4Addr,
) -> Vec<(String, String)> {
    [
        (sealed_gate::BOOT_ID_ENV, id.to_owned()),
        (
            env_channel::ENV_PORT_ENV,
            env_channel::ENV_PORT_NAME.to_owned(),
        ),
        ("III_BLOCK_ROOT_LOWER", "/dev/vda".to_owned()),
        ("III_BLOCK_ROOT_LOWER_FSTYPE", "erofs".to_owned()),
        ("III_BLOCK_ROOT_UPPER", "tmpfs".to_owned()),
        ("III_WORKER_WORKDIR", cwd.to_owned()),
        ("III_WORKER_MEM_BYTES", (u64::from(mib) << 20).to_string()),
        ("III_INIT_IP", ip.to_string()),
        ("III_INIT_GW", gw.to_string()),
        ("III_INIT_CIDR", "30".to_owned()),
        ("III_INIT_DNS", gw.to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect()
}

/// `guest_env` before the network stack exists: the widest IPv4 strings.
pub(in crate::cli::sealed_vm) fn planned_env(
    id: &str,
    cwd: &str,
    mib: u32,
) -> Vec<(String, String)> {
    guest_env(id, cwd, mib, Ipv4Addr::BROADCAST, Ipv4Addr::BROADCAST)
}

/// The bound of the whole line, NUL included, with `devices` devices of
/// `per_device` bytes each.
fn length(env: &[(String, String)], devices: usize, per_device: usize) -> usize {
    let pairs: usize = env.iter().map(|(k, v)| k.len() + v.len() + PAIR).sum();
    BASE + pairs + devices * per_device
}

/// Refuse before boot if the guest command line could pass the guest limit.
/// `grant_devices` are the virtio-fs grant devices (at most `folders` and
/// `files`); the fixed device set comes from `confined.rs`. On aarch64 the
/// devices are in the FDT, not on the line.
pub(in crate::cli::sealed_vm) fn check(
    env: &[(String, String)],
    grant_devices: usize,
) -> Result<(), StartupFailure> {
    let per_device = if cfg!(target_arch = "x86_64") {
        DEVICE_ENTRY
    } else {
        0
    };
    if length(env, FIXED_DEVICES + grant_devices, per_device) > GUEST_CMDLINE_LIMIT {
        return Err(StartupFailure::GuestCommandLine);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The longest workdir `Config::validate` accepts, its widest memory, a
    /// boot ID and the widest IPv4 strings.
    fn widest() -> Vec<(String, String)> {
        let cwd = format!("/{}", "w".repeat(511));
        planned_env(&"f".repeat(32), &cwd, 32768)
    }

    #[test]
    fn the_worst_sealed_line_keeps_a_quarter_kilobyte_of_room() {
        // The workspace snapshot is a fixed device; folders and files are one
        // device each.
        let worst = length(&widest(), FIXED_DEVICES + 2, DEVICE_ENTRY);
        assert!(worst <= GUEST_CMDLINE_LIMIT - 256, "{worst}");
        check(&widest(), 2).unwrap();
    }

    #[test]
    fn a_line_past_the_limit_is_a_typed_refusal_before_boot() {
        let long = format!("/{}", "w".repeat(1800));
        let env = planned_env(&"f".repeat(32), &long, 32768);
        assert_eq!(check(&env, 0), Err(StartupFailure::GuestCommandLine));
        // The R7 P0 layout, one device per exact file, never fits on x86;
        // on aarch64 the devices cost nothing on the line.
        assert!(length(&widest(), FIXED_DEVICES + 64, DEVICE_ENTRY) > GUEST_CMDLINE_LIMIT);
        assert!(length(&widest(), FIXED_DEVICES + 64, 0) <= GUEST_CMDLINE_LIMIT);
        assert_eq!(check(&widest(), 64).is_err(), cfg!(target_arch = "x86_64"));
    }

    /// S0 on the Mac: 1082 chars with 11 pairs of 853 B and 15, 45 or 5
    /// devices alike. The bound covers that base, with room.
    #[test]
    fn the_aarch64_line_has_no_devices_and_a_smaller_base() {
        let measured = |env: &[(String, String)]| {
            AARCH64_MEASURED_BASE
                + env
                    .iter()
                    .map(|(k, v)| k.len() + v.len() + PAIR)
                    .sum::<usize>()
        };
        assert!(measured(&widest()) <= length(&widest(), FIXED_DEVICES + 2, 0));
    }

    #[test]
    fn the_planned_env_is_the_vmm_env_with_the_widest_addresses() {
        let id = "0123456789abcdef0123456789abcdef";
        let planned = planned_env(id, "/workspace", 512);
        let names: Vec<_> = planned.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names.len(), 11);
        assert_eq!(names[0], sealed_gate::BOOT_ID_ENV);
        assert_eq!(planned[6].1, (512u64 << 20).to_string());
        for ip in [[100, 96, 0, 2], [10, 0, 0, 1], [255, 255, 255, 254]] {
            let ip = Ipv4Addr::from(ip);
            let real = guest_env(id, "/workspace", 512, ip, ip);
            let keys =
                |e: &[(String, String)]| e.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
            assert_eq!(keys(&real), keys(&planned));
            assert!(length(&real, 0, 0) <= length(&planned, 0, 0));
        }
    }
}
