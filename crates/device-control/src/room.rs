//! What a device takes and what this machine has: memory and disk.

use std::path::Path;

use schemars::JsonSchema;
use serde::Serialize;

pub const MB: u64 = 1024 * 1024;
pub const GB: u64 = 1024 * MB;

/// `3.4 GiB`, as the page writes sizes.
pub fn gb(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / GB as f64)
}

/// Memory nobody uses, with what only keeps files at hand and is given up at
/// once. `None` where nothing tells.
pub async fn free_memory() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let out = tokio::process::Command::new("/usr/bin/vm_stat")
            .output()
            .await
            .ok()?;
        mac_memory(&String::from_utf8_lossy(&out.stdout))
    }
    #[cfg(not(target_os = "macos"))]
    {
        linux_memory(&tokio::fs::read_to_string("/proc/meminfo").await.ok()?)
    }
}

/// `vm_stat` counts pages. "Inactive" ones hold programs' own memory too, so
/// they don't count as free.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn mac_memory(vm_stat: &str) -> Option<u64> {
    let (_, size) = vm_stat.split_once("page size of ")?;
    let size: u64 = size.split_whitespace().next()?.parse().ok()?;
    let pages = |name: &str| -> Option<u64> {
        let line = vm_stat.lines().find_map(|l| l.strip_prefix(name))?;
        line.trim().trim_end_matches('.').parse().ok()
    };
    // The speculative ones are among the file-backed.
    let kept = pages("File-backed pages:")? + pages("Pages purgeable:")?;
    Some((pages("Pages free:")? + kept) * size)
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn linux_memory(meminfo: &str) -> Option<u64> {
    let line = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?;
    let kb: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kb * 1024)
}

/// Room on the disk that holds `path`, or the nearest folder above it that
/// exists. `None` where nothing tells.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // `statvfs` field widths differ between platforms.
pub fn free_disk(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let there = path.ancestors().find(|p| p.exists())?;
    let there = std::ffi::CString::new(there.as_os_str().as_bytes()).ok()?;
    // SAFETY: `statvfs` is plain data, and is written by the call before it is
    // read; `there` is a C string that outlives the call.
    let stat = unsafe {
        let mut stat: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(there.as_ptr(), &mut stat) != 0 {
            return None;
        }
        stat
    };
    Some(stat.f_bavail as u64 * stat.f_frsize as u64)
}

/// What a folder really takes on the disk: a virtual disk is mostly holes. It
/// reads every file's entry, so call it off the async threads.
#[cfg(unix)]
pub fn folder_size(path: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let mut size = 0;
    let mut folders = vec![path.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let entries = std::fs::read_dir(folder).into_iter().flatten();
        for entry in entries.flatten() {
            // Not following links: what they lead to is not this folder's.
            let Ok(meta) = entry.metadata() else { continue };
            size += meta.blocks() * 512;
            if meta.is_dir() {
                folders.push(entry.path());
            }
        }
    }
    size
}

/// What one device takes on the disk.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct DeviceStorage {
    pub udid: String,
    pub name: String,
    /// The device with its apps and data.
    pub bytes: u64,
    /// Its screenshots and recordings.
    pub media_bytes: u64,
    /// The worker created it: only these are offered for a clean-up. The
    /// others are Xcode's, Android Studio's, or made by hand.
    pub ours: bool,
}

/// Screenshots and recordings of simulators that are gone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LeftOver {
    pub count: u64,
    pub bytes: u64,
}

impl LeftOver {
    /// `bytes`: the size of each file.
    pub fn of(bytes: impl Iterator<Item = u64>) -> Self {
        bytes.fold(Self::default(), |all, bytes| Self {
            count: all.count + 1,
            bytes: all.bytes + bytes,
        })
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Storage {
    pub devices: Vec<DeviceStorage>,
    /// Screenshots and recordings of all of them, deleted devices' too.
    pub media_bytes: u64,
    /// Beyond it no new recording starts; 0 when there is no limit.
    pub media_limit_bytes: u64,
    /// Room left on the disk, where that can be told.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free_bytes: Option<u64>,
    /// Of simulators that are gone: what `media::delete-left-over` would delete.
    pub left_over: LeftOver,
}

/// What a start or a recording needs, 0 for what isn't looked at.
#[derive(Debug, Clone, Copy, Default)]
pub struct Needs {
    pub memory: u64,
    pub disk: u64,
}

impl Needs {
    /// Refuse when this machine has less. `running` are devices that could be
    /// shut down; nothing is shut down for anybody.
    pub fn met(
        self,
        free_memory: Option<u64>,
        free_disk: Option<u64>,
        running: &[String],
    ) -> Result<(), String> {
        if let Some(free) = free_memory.filter(|free| *free < self.memory) {
            let advice = match running {
                [] => "close something first".to_string(),
                names => format!("shut one down first ({})", names.join(", ")),
            };
            return Err(format!(
                "{NO_ROOM} it needs about {} of free memory, and {} are free; {advice}",
                gb(self.memory),
                gb(free)
            ));
        }
        if let Some(free) = free_disk.filter(|free| *free < self.disk) {
            return Err(format!(
                "{NO_ROOM} the disk has {} left, and at least {} have to stay free",
                gb(free),
                gb(self.disk)
            ));
        }
        Ok(())
    }
}

/// How every refusal for lack of room begins: a page offers a person to go on
/// all the same.
pub const NO_ROOM: &str = "not enough room:";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_memory_is_read_as_each_system_tells_it() {
        let mac = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\n\
            Pages free:                               10.\n\
            Pages active:                         900000.\n\
            Pages inactive:                       800000.\n\
            Pages speculative:                        20.\n\
            Pages purgeable:                          30.\n\
            File-backed pages:                        40.\n";
        assert_eq!(mac_memory(mac), Some(80 * 16384));
        assert_eq!(mac_memory("vm_stat: failed\n"), None);
        let linux = "MemTotal:       16000000 kB\nMemFree: 1 kB\nMemAvailable:    2048 kB\n";
        assert_eq!(linux_memory(linux), Some(2 * MB));
        assert_eq!(linux_memory("MemTotal: 1 kB\n"), None);
    }

    #[test]
    fn what_is_missing_is_said_with_numbers_and_what_would_help() {
        let needs = Needs {
            memory: 4 * GB,
            disk: 5 * GB,
        };
        let running = ["Pixel 7".to_string()];
        let error = needs.met(Some(2 * GB), None, &running).unwrap_err();
        assert!(error.starts_with(NO_ROOM), "{error}");
        for part in ["4.0 GiB", "2.0 GiB", "Pixel 7"] {
            assert!(error.contains(part), "{error}");
        }
        let error = needs.met(Some(9 * GB), Some(GB), &[]).unwrap_err();
        assert!(error.contains("1.0 GiB left"), "{error}");
        assert!(needs.met(Some(4 * GB), Some(5 * GB), &[]).is_ok());
        // Nobody tells, or nobody wants to know.
        assert!(needs.met(None, None, &[]).is_ok());
        assert!(Needs::default().met(Some(0), Some(0), &[]).is_ok());
    }

    #[test]
    fn a_folder_counts_what_it_takes_and_not_what_it_links_to() {
        let dir = std::env::temp_dir().join(format!("device-room-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        let empty = folder_size(&dir.join("a"));
        std::fs::write(dir.join("a/b/file"), vec![1; 100_000]).unwrap();
        std::fs::write(dir.join("big"), vec![1; 5_000_000]).unwrap();
        std::os::unix::fs::symlink(dir.join("big"), dir.join("a/link")).unwrap();
        let size = folder_size(&dir.join("a")) - empty;
        assert!((100_000..1_000_000).contains(&size), "{size}");
        assert_eq!(folder_size(&dir.join("nothing")), 0);
        assert!(free_disk(&dir.join("not/there/yet")).unwrap() > 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
