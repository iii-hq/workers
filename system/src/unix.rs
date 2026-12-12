//! What Linux and macOS share: `statvfs` for space, `getloadavg`.

use std::ffi::CString;

use crate::reading::Space;

/// A mount point to `statvfs`, its C path made once.
#[derive(Debug)]
pub struct Statvfs {
    path: CString,
}

impl Statvfs {
    pub fn new(mount: &str) -> Option<Self> {
        Some(Self {
            path: CString::new(mount).ok()?,
        })
    }

    /// The space of the filesystem. `container`: `used` is everything but
    /// what is available (APFS, whose volumes share their container's free
    /// space and whose free count is one volume's); otherwise blocks not
    /// free, as `df` counts them.
    #[cfg(target_os = "linux")]
    #[allow(clippy::unnecessary_cast)] // `statvfs` field widths differ between libcs.
    pub fn space(&self, container: bool) -> Option<Space> {
        // SAFETY: `path` is NUL-terminated and `stat` is a valid place for
        // the call to write; it is only read after the call succeeds.
        let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(self.path.as_ptr(), &mut stat) } != 0 {
            return None;
        }
        Some(space(
            stat.f_frsize as u64,
            stat.f_blocks as u64,
            stat.f_bfree as u64,
            stat.f_bavail as u64,
            container,
        ))
    }

    /// As on Linux, through `statfs`: macOS's `statvfs` has 32-bit block
    /// counts.
    #[cfg(target_os = "macos")]
    pub fn space(&self, container: bool) -> Option<Space> {
        // SAFETY: as above.
        let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statfs(self.path.as_ptr(), &mut stat) } != 0 {
            return None;
        }
        Some(space(
            u64::from(stat.f_bsize),
            stat.f_blocks,
            stat.f_bfree,
            stat.f_bavail,
            container,
        ))
    }
}

fn space(unit: u64, blocks: u64, free: u64, avail: u64, container: bool) -> Space {
    let total = blocks.saturating_mul(unit);
    let avail = avail.saturating_mul(unit);
    let free = free.saturating_mul(unit);
    let used = if container {
        total.saturating_sub(avail)
    } else {
        total.saturating_sub(free)
    };
    Space { total, used, avail }
}

/// 1, 5 and 15 minute load averages (macOS; Linux reads `/proc/loadavg`).
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub fn loadavg() -> [f32; 3] {
    let mut v = [0f64; 3];
    // SAFETY: `v` has room for the three values asked.
    let n = unsafe { libc::getloadavg(v.as_mut_ptr(), 3) };
    if n != 3 {
        return [f32::NAN; 3];
    }
    v.map(|x| x as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_root_filesystem_has_space() {
        let space = Statvfs::new("/").unwrap().space(false).unwrap();
        assert!(space.total > 0);
        assert!(space.used <= space.total);
        assert!(
            Statvfs::new("/nonexistent/mount")
                .unwrap()
                .space(false)
                .is_none()
        );
    }
}
