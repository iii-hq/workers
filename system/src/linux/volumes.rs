//! Space: `statvfs` on the real filesystems of `/proc/self/mountinfo`
//! (`ext4`, `xfs`, `btrfs`, `zfs`, `f2fs`, `bcachefs`, `vfat`, `exfat`,
//! `ntfs3`), one per device; no `tmpfs`, `overlay`, `squashfs` or snaps,
//! and not the files a container runtime binds in (`/etc/hosts`…).

use std::path::PathBuf;

use crate::config::Exclude;
use crate::reading::VolumeInfo;
use crate::trouble::mount_of;
use crate::unix::Statvfs;

const REAL: [&str; 10] = [
    "ext4", "ext3", "xfs", "btrfs", "zfs", "f2fs", "bcachefs", "vfat", "exfat", "ntfs3",
];

/// Files Docker and Podman bind from the host's disk into a container:
/// they would stand for that disk under a file's name.
const INJECTED: [&str; 4] = [
    "/etc/hosts",
    "/etc/hostname",
    "/etc/resolv.conf",
    "/run/.containerenv",
];

#[derive(Debug)]
pub struct Volume {
    pub mount: String,
    pub fs: String,
    /// One of the folders iii works in lies on it.
    pub work: bool,
    stat: Statvfs,
}

impl Volume {
    pub fn info(&self) -> VolumeInfo {
        VolumeInfo {
            mount: self.mount.clone(),
            fs: self.fs.clone(),
            work: self.work,
        }
    }

    /// Used as `df` counts it: blocks not free, against what the person can
    /// fill (the root-reserved blocks are in neither).
    pub fn space(&self) -> Option<crate::reading::Space> {
        self.stat.space(false)
    }
}

/// A mountinfo path field with its `\040`-style octal escapes decoded.
fn unescape(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1..i + 4]
                .iter()
                .all(|b| (b'0'..=b'7').contains(b))
        {
            let v = (bytes[i + 1] - b'0') * 64 + (bytes[i + 2] - b'0') * 8 + (bytes[i + 3] - b'0');
            out.push(v);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `(mount point, fs type, source)` of each mountinfo line.
pub fn parse_mountinfo(data: &[u8]) -> Vec<(String, String, String)> {
    let text = String::from_utf8_lossy(data);
    let mut mounts = Vec::new();
    for line in text.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let Some(mount) = left.split_whitespace().nth(4) else {
            continue;
        };
        let mut right = right.split_whitespace();
        let (Some(fs), Some(source)) = (right.next(), right.next()) else {
            continue;
        };
        mounts.push((unescape(mount), fs.to_string(), unescape(source)));
    }
    mounts
}

/// The real filesystems, one per source (the shortest mount point of each:
/// `/` rather than a bind mount or a btrfs subvolume of the same device),
/// `/` first, then by mount point. Which hold one of `folders` goes by the
/// device: the mount point listed may be another one of the same device, and
/// what a folder lies on may not be listed at all (a `tmpfs`).
pub fn discover(mountinfo: &[u8], exclude: &Exclude, folders: &[PathBuf]) -> Vec<Volume> {
    let all = parse_mountinfo(mountinfo);
    let points: Vec<&str> = all.iter().map(|(mount, _, _)| mount.as_str()).collect();
    let work: Vec<String> = folders
        .iter()
        .filter_map(|folder| mount_of(folder, &points))
        .map(|i| all[i].2.clone())
        .collect();
    let mut chosen: Vec<(String, String, String)> = Vec::new();
    for (mount, fs, source) in all {
        let real = REAL.contains(&fs.as_str()) && !INJECTED.contains(&mount.as_str());
        if !real || !exclude.admits(&mount) {
            continue;
        }
        match chosen.iter_mut().find(|c| c.2 == source) {
            Some(c) if mount.len() < c.0.len() => *c = (mount, fs, source),
            Some(_) => {}
            None => chosen.push((mount, fs, source)),
        }
    }
    chosen.sort_by(|a, b| (a.0 != "/").cmp(&(b.0 != "/")).then_with(|| a.0.cmp(&b.0)));
    chosen
        .into_iter()
        .filter_map(|(mount, fs, source)| {
            Some(Volume {
                stat: Statvfs::new(&mount)?,
                mount,
                fs,
                work: work.contains(&source),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_in_paths_are_decoded() {
        assert_eq!(
            unescape(r"/run/media/user/Ubuntu\04026.04.1\040LTS"),
            "/run/media/user/Ubuntu 26.04.1 LTS"
        );
        assert_eq!(unescape(r"/a\b"), r"/a\b");
    }

    #[test]
    fn one_volume_per_device_root_first() {
        let info = b"44 1 259:2 / / rw - ext4 /dev/nvme0n1p2 rw\n\
            249 44 259:1 / /boot/efi rw - vfat /dev/nvme0n1p1 rw\n\
            300 44 259:2 /var/lib/docker /srv/docker rw - ext4 /dev/nvme0n1p2 rw\n\
            301 44 0:50 / /tmp rw - tmpfs tmpfs rw\n\
            302 44 7:1 / /snap/core24/1 ro - squashfs /dev/loop1 ro\n\
            303 44 0:60 / /var/lib/docker/rootfs/overlayfs/ab rw - overlay overlay rw\n";
        let volumes = discover(info, &Exclude::default(), &[]);
        let mounts: Vec<&str> = volumes.iter().map(|v| v.mount.as_str()).collect();
        assert_eq!(mounts, ["/", "/boot/efi"]);
        let volumes = discover(
            info,
            &Exclude {
                exclude: vec!["/boot/*".into()],
            },
            &[],
        );
        assert_eq!(volumes.len(), 1);
    }

    #[test]
    fn a_volume_holds_work_by_its_device() {
        let info = b"44 1 259:2 / / rw - ext4 /dev/root rw\n\
            45 44 259:1 / /boot rw - ext4 /dev/data rw\n\
            46 44 259:1 / /home rw - ext4 /dev/data rw\n\
            47 44 0:50 / /tmp rw - tmpfs tmpfs rw\n";
        let holding = |folders: &[&str]| -> Vec<String> {
            let folders: Vec<PathBuf> = folders.iter().map(PathBuf::from).collect();
            discover(info, &Exclude::default(), &folders)
                .into_iter()
                .filter(|v| v.work)
                .map(|v| v.mount)
                .collect()
        };
        // Where this machine has no /boot, the volume is not listed at all.
        if std::path::Path::new("/boot").exists() {
            assert_eq!(holding(&["/home/ada"]), ["/boot"]);
        }
        assert_eq!(holding(&["/srv"]), ["/"]);
        assert!(holding(&["/tmp/x"]).is_empty(), "in memory, not on /");
    }
}
