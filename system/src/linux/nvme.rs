//! NVMe health: the SMART / Health Information log page (`0x02`), asked of
//! each controller (`/dev/nvme<N>`) with `NVME_IOCTL_ADMIN_CMD`. The kernel
//! lets only `CAP_SYS_ADMIN` send Get Log Page, so an ordinary worker gets
//! `EACCES` (opening the root-only node) or `EPERM` (the command): it then
//! reports the drive's model and temperature, readable by anyone from
//! `/sys/class/nvme/nvme<N>/` and its hwmon, with `error: "permission"`.
//! Read at most once an hour (see `Probe::ssd`).

use std::io;
use std::path::{Path, PathBuf};

use super::{Root, millidegrees, parse_i64, read_text};
use crate::reading::{SsdError, SsdInfo, parse_smart_log};

/// One controller.
#[derive(Debug, Clone)]
pub struct Controller {
    pub id: String,
    pub model: String,
    dev: PathBuf,
    temp: Option<PathBuf>,
}

impl Controller {
    /// °C now, from the controller's hwmon (`Composite`).
    pub fn temperature(&self) -> Option<f32> {
        let text = read_text(self.temp.as_ref()?)?;
        millidegrees(parse_i64(text.as_bytes()))
    }
}

/// The NVMe controllers, by number.
pub fn controllers(root: &Root) -> Vec<Controller> {
    let mut found: Vec<(u32, Controller)> = Vec::new();
    let Ok(entries) = std::fs::read_dir(root.path("sys/class/nvme")) else {
        return Vec::new();
    };
    for entry in entries.flatten() {
        let id = entry.file_name().to_string_lossy().into_owned();
        let Some(n) = id.strip_prefix("nvme").and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        let dir = entry.path();
        let temp = std::fs::read_dir(&dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().starts_with("hwmon"))
            .map(|e| e.path().join("temp1_input"));
        found.push((
            n,
            Controller {
                model: read_text(&dir.join("model")).unwrap_or_else(|| "NVMe drive".into()),
                dev: root.path(&format!("dev/{id}")),
                temp,
                id,
            },
        ));
    }
    found.sort_by_key(|(n, _)| *n);
    found.into_iter().map(|(_, c)| c).collect()
}

/// Each controller's health, its log page read by `read_log`.
pub fn read_with(
    controllers: &[Controller],
    read_log: impl Fn(&Path) -> io::Result<Vec<u8>>,
) -> Vec<SsdInfo> {
    controllers
        .iter()
        .map(|c| {
            let health = match read_log(&c.dev) {
                Ok(page) => parse_smart_log(&page).ok_or(SsdError::Unsupported),
                Err(e) => Err(match e.kind() {
                    io::ErrorKind::PermissionDenied => SsdError::Permission,
                    _ => SsdError::Unsupported,
                }),
            };
            let (health, log_c) = match health {
                Ok((h, c)) => (Ok(h), c),
                Err(e) => (Err(e), None),
            };
            SsdInfo {
                id: c.id.clone(),
                model: c.model.clone(),
                c: c.temperature().or(log_c),
                health,
            }
        })
        .collect()
}

/// `struct nvme_passthru_cmd` (`linux/nvme_ioctl.h`), 72 bytes.
#[repr(C)]
#[derive(Default)]
struct PassthruCmd {
    opcode: u8,
    flags: u8,
    rsvd1: u16,
    nsid: u32,
    cdw2: u32,
    cdw3: u32,
    metadata: u64,
    addr: u64,
    metadata_len: u32,
    data_len: u32,
    cdw10: u32,
    cdw11: u32,
    cdw12: u32,
    cdw13: u32,
    cdw14: u32,
    cdw15: u32,
    timeout_ms: u32,
    result: u32,
}

/// `_IOWR('N', 0x41, struct nvme_passthru_cmd)`.
const NVME_IOCTL_ADMIN_CMD: u64 = (3 << 30) | (72 << 16) | ((b'N' as u64) << 8) | 0x41;
const GET_LOG_PAGE: u8 = 0x02;
const SMART_LOG: u32 = 0x02;
const LOG_LEN: usize = 512;

/// The SMART / Health log of the controller at `dev`.
pub fn read_log(dev: &Path) -> io::Result<Vec<u8>> {
    use std::os::fd::AsRawFd;
    let file = std::fs::File::open(dev)?;
    let mut page = vec![0u8; LOG_LEN];
    let dwords = (LOG_LEN / 4) as u32;
    let mut cmd = PassthruCmd {
        opcode: GET_LOG_PAGE,
        // Every namespace: the controller's own log.
        nsid: 0xFFFF_FFFF,
        addr: page.as_mut_ptr() as u64,
        data_len: LOG_LEN as u32,
        cdw10: ((dwords - 1) << 16) | SMART_LOG,
        timeout_ms: 2_000,
        ..PassthruCmd::default()
    };
    // SAFETY: `cmd` is a valid `nvme_passthru_cmd` whose `addr` points at
    // `page`, `data_len` bytes the kernel may write; both outlive the call.
    let rc = unsafe { libc::ioctl(file.as_raw_fd(), NVME_IOCTL_ADMIN_CMD as _, &mut cmd) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    if rc > 0 {
        // An NVMe status: the drive refused the command.
        return Err(io::Error::other(format!("NVMe status {rc:#x}")));
    }
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_admin_command_has_the_kernels_layout() {
        assert_eq!(std::mem::size_of::<PassthruCmd>(), 72);
        assert_eq!(NVME_IOCTL_ADMIN_CMD, 0xC048_4E41);
    }
}
