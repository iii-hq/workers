//! Use only a pre-delegated cgroup v2 subtree. Never enable a controller or
//! move the boot owner. The launcher enters a fresh limited leaf before exec;
//! the worker and its descendants inherit it, without a cgroupfs mount.
fn unsupported(message: impl Into<String>) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Unsupported, message.into())
}
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::path::{Component, Path, PathBuf};

fn location(cgroups: &str) -> io::Result<&Path> {
    let path = cgroups
        .lines()
        .find_map(|l| l.strip_prefix("0::"))
        .ok_or_else(|| unsupported("no unified cgroup membership"))?;
    let p = Path::new(path);
    if !p.is_absolute()
        || !p
            .components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_)))
    {
        return Err(unsupported("unusable cgroup namespace path"));
    }
    p.parent().ok_or_else(|| {
        unsupported("boot owner must occupy a leaf below a delegated cgroup v2 parent")
    })
}

pub(crate) fn delegated() -> io::Result<PathBuf> {
    let groups = fs::read_to_string("/proc/self/cgroup")?;
    let parent = Path::new("/sys/fs/cgroup").join(
        location(&groups)?
            .strip_prefix("/")
            .map_err(io::Error::other)?,
    );
    let fd = File::open(&parent)?;
    let mut s = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::fstatfs(fd.as_raw_fd(), s.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { s.assume_init() }.f_type != libc::CGROUP2_SUPER_MAGIC {
        return Err(unsupported("delegation is not on cgroup v2"));
    }
    let enabled = fs::read_to_string(parent.join("cgroup.subtree_control"))?;
    if !["cpu", "memory", "pids"]
        .iter()
        .all(|c| enabled.split_whitespace().any(|s| &s == c))
    {
        return Err(unsupported(
            "delegation requires already-enabled cpu, memory and pids controllers",
        ));
    }
    Ok(parent)
}

pub(crate) struct Group {
    path: PathBuf,
}
impl Group {
    pub fn create(mib: u32, cpus: u32) -> io::Result<Self> {
        if mib == 0 || cpus == 0 {
            return Err(unsupported("zero sealed CPU or memory budget"));
        }
        let parent = delegated()?;
        let path = parent.join(format!("iii-sealed-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir(&path)
            .map_err(|e| unsupported(format!("cannot create delegated sealed leaf: {e}")))?;
        let group = Self { path };
        for (file, value) in [
            ("memory.max", (u64::from(mib) << 20).to_string()),
            ("memory.swap.max", "0".into()),
            ("cpu.max", format!("{} 100000", u64::from(cpus) * 100000)),
            ("pids.max", "512".into()),
        ] {
            let p = group.path.join(file);
            fs::write(&p, &value)
                .map_err(|e| unsupported(format!("cannot set {file} in sealed cgroup: {e}")))?;
            if fs::read_to_string(p)?.trim() != value {
                return Err(unsupported(format!("{file} limit did not take effect")));
            }
        }
        OpenOptions::new()
            .write(true)
            .open(group.path.join("cgroup.kill"))
            .map_err(|e| unsupported(format!("sealed requires delegated cgroup.kill: {e}")))?;
        Ok(group)
    }
    pub fn enrollment(&self) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .open(self.path.join("cgroup.procs"))
    }
    pub fn verify(&self, pid: u32) -> io::Result<()> {
        if fs::read_to_string(self.path.join("cgroup.procs"))?
            .lines()
            .any(|l| l.parse() == Ok(pid))
        {
            Ok(())
        } else {
            Err(unsupported("launcher did not enter its resource cgroup"))
        }
    }
    pub fn kill(&self) {
        if let Ok(mut f) = OpenOptions::new()
            .write(true)
            .open(self.path.join("cgroup.kill"))
        {
            let _ = f.write_all(b"1");
        }
    }
}
impl Drop for Group {
    fn drop(&mut self) {
        self.kill();
        // cgroup.kill can complete just before the final task leaves the leaf.
        for _ in 0..100 {
            match fs::remove_dir(&self.path) {
                Ok(()) => return,
                Err(e) if e.raw_os_error() == Some(libc::EBUSY) => {
                    std::thread::sleep(std::time::Duration::from_millis(10))
                }
                Err(_) => break,
            }
        }
        tracing::warn!("could not remove the per-run sealed cgroup");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delegation_requires_a_real_leaf_and_no_ascent() {
        assert_eq!(
            location("0::/delegated/owner\n").unwrap(),
            Path::new("/delegated")
        );
        for s in ["0::/", "0::/../../escape", "0::leaf", "1:cpu:/leaf"] {
            assert!(location(s).is_err());
        }
    }
}
