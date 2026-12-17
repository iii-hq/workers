//! Use only a pre-delegated cgroup v2 subtree. Never enable a controller or
//! move the boot owner. The launcher enters a fresh limited leaf before exec;
//! the worker and its descendants inherit it, without a cgroupfs mount.
fn unsupported(message: impl Into<String>) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Unsupported, message.into())
}
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

/// Bound for the kernel to empty a killed leaf. On timeout the leaf stays and
/// retire fails closed. The manager's stop grace for a boot owner is derived
/// from it (`BOOT_STOP_GRACE`), so the owner is not killed while it waits.
pub(crate) const RETIRE_DEADLINE: Duration = Duration::from_secs(10);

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

/// Its error texts name no path: `adapter::info` shows them.
pub(crate) fn delegated() -> io::Result<PathBuf> {
    let context =
        |what: &'static str| move |e: io::Error| io::Error::new(e.kind(), format!("{what}: {e}"));
    let groups = fs::read_to_string("/proc/self/cgroup")
        .map_err(context("cannot read the boot owner's cgroup"))?;
    let parent = Path::new("/sys/fs/cgroup").join(
        location(&groups)?
            .strip_prefix("/")
            .map_err(io::Error::other)?,
    );
    let fd = File::open(&parent).map_err(context("cannot open the delegated cgroup parent"))?;
    let mut s = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::fstatfs(fd.as_raw_fd(), s.as_mut_ptr()) } != 0 {
        return Err(context("cannot inspect the delegated cgroup parent")(
            io::Error::last_os_error(),
        ));
    }
    if unsafe { s.assume_init() }.f_type != libc::CGROUP2_SUPER_MAGIC {
        return Err(unsupported("delegation is not on cgroup v2"));
    }
    let enabled = fs::read_to_string(parent.join("cgroup.subtree_control"))
        .map_err(context("cannot read the parent's enabled controllers"))?;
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
    owner: std::sync::Mutex<Option<crate::cli::sealed_jail::drain::LeafOwner>>,
}
impl Group {
    pub fn create(
        mib: u32,
        cpus: u32,
        claim: impl FnOnce() -> io::Result<crate::cli::sealed_jail::drain::LeafOwner>,
    ) -> io::Result<Self> {
        if mib == 0 || cpus == 0 {
            return Err(unsupported("zero sealed CPU or memory budget"));
        }
        let parent = delegated()?;
        let path = parent.join(format!("iii-sealed-{}", uuid::Uuid::new_v4().simple()));
        let owner = claim().map_err(|_| unsupported("sealed-stop/cgroup-witness"))?;
        if fs::create_dir(&path).is_err() {
            owner.finish(Ok(()))?; // mkdir failed; this generation acquired nothing.
            return Err(unsupported("cannot create delegated sealed leaf"));
        }
        let group = Self {
            path,
            owner: std::sync::Mutex::new(Some(owner)),
        };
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
    /// Pin this generation's kill endpoint before a launcher can become live.
    /// A successful write requests termination; only `retire` confirms removal.
    pub(crate) fn cancellation_endpoint(&self) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .open(self.path.join("cgroup.kill"))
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
    fn kill_checked(&self) -> io::Result<()> {
        OpenOptions::new()
            .write(true)
            .open(self.path.join("cgroup.kill"))?
            .write_all(b"1")
    }
    pub fn kill(&self) {
        let _ = self.kill_checked();
    }
    pub fn retire(&self) -> io::Result<()> {
        self.retire_within(RETIRE_DEADLINE)
    }
    fn retire_within(&self, limit: Duration) -> io::Result<()> {
        let mut slot = self
            .owner
            .lock()
            .map_err(|_| unsupported("sealed-stop/cgroup-witness"))?;
        let owner = slot
            .take()
            .ok_or_else(|| unsupported("sealed-stop/cgroup-witness"))?;
        let until = Instant::now() + limit;
        // Open the witness first; always request the kill, then rmdir once.
        let events = File::open(self.path.join("cgroup.events"));
        let removed = self
            .kill_checked()
            .and(events)
            .and_then(|events| unpopulated(&events, until))
            .and_then(|()| fs::remove_dir(&self.path));
        owner.finish(removed.map_err(|_| unsupported("sealed-stop/cgroup-retire")))
    }
}

/// Wait until the kernel reports `populated 0` in `cgroup.events`. POLLPRI is
/// its documented change signal; the 100 ms cap only re-reads the file if a
/// signal is missed. Only the read can end the wait with success.
fn unpopulated(mut events: &File, until: Instant) -> io::Result<()> {
    let mut text = String::new();
    loop {
        text.clear();
        events.seek(SeekFrom::Start(0))?;
        events.read_to_string(&mut text)?;
        match text.lines().find_map(|l| l.strip_prefix("populated ")) {
            Some("0") => return Ok(()),
            Some("1") => (),
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut fd = libc::pollfd {
            fd: events.as_raw_fd(),
            events: libc::POLLPRI,
            revents: 0,
        };
        let ms = left.min(Duration::from_millis(100)).as_millis() as libc::c_int;
        if unsafe { libc::poll(&mut fd, 1, ms) } < 0 {
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
    }
}
impl Drop for Group {
    fn drop(&mut self) {
        // Partial installs still execute the same checked kernel operations.
        // Destruction alone never sets the success byte.
        if self.owner.get_mut().is_ok_and(|slot| slot.is_some()) && self.retire().is_err() {
            tracing::warn!("sealed-stop/cgroup-retire");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::sealed_jail::drain::{LeafDrain, LeafOwner};
    use crate::wire::{SealBoundary, SealRun};
    use std::os::unix::fs::FileExt;

    // Regular files stand in for the kernel's leaf interface.
    fn fake_leaf() -> (tempfile::TempDir, Group, LeafDrain) {
        let d = tempfile::Builder::new()
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir()
            .unwrap();
        let run = SealRun {
            vm_id: "demo".into(),
            instance: 1.try_into().unwrap(),
            seal_id: "a".repeat(32).try_into().unwrap(),
        };
        let ticket = LeafDrain::arm(d.path(), &run, SealBoundary::Vm).unwrap();
        let owner =
            LeafOwner::claim(&File::open(d.path()).unwrap(), &run, SealBoundary::Vm).unwrap();
        let path = d.path().join("iii-sealed-leaf");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("cgroup.kill"), "").unwrap();
        fs::write(path.join("cgroup.events"), "populated 1\nfrozen 0\n").unwrap();
        let group = Group {
            path,
            owner: std::sync::Mutex::new(Some(owner)),
        };
        (d, group, ticket)
    }

    #[test]
    fn retire_removes_the_leaf_once_the_kernel_reports_it_empty() {
        let (_d, group, ticket) = fake_leaf();
        let path = group.path.clone();
        // The "kernel": some time after the kill, the leaf empties and its
        // files go; populated flips in the file the waiter holds open.
        let kernel = std::thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(5);
            while fs::read(path.join("cgroup.kill")).unwrap() != b"1" {
                assert!(Instant::now() < until, "no kill request");
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_millis(300));
            let events = OpenOptions::new()
                .write(true)
                .open(path.join("cgroup.events"))
                .unwrap();
            fs::remove_file(path.join("cgroup.kill")).unwrap();
            fs::remove_file(path.join("cgroup.events")).unwrap();
            events.write_all_at(b"0", 10).unwrap();
        });
        let started = Instant::now();
        group.retire().unwrap();
        // The old loop gave up after 1 s of EBUSY; this waits for the signal.
        assert!(started.elapsed() >= Duration::from_millis(300));
        kernel.join().unwrap();
        assert!(!group.path.exists());
        assert!(ticket.confirm().is_ok());
    }

    #[test]
    fn a_leaf_that_stays_populated_fails_closed_at_the_deadline() {
        let (_d, group, ticket) = fake_leaf();
        let started = Instant::now();
        let err = group.retire_within(Duration::from_millis(250)).unwrap_err();
        assert_eq!(err.to_string(), "sealed-stop/cgroup-retire");
        assert!(started.elapsed() >= Duration::from_millis(250));
        assert_eq!(fs::read(group.path.join("cgroup.kill")).unwrap(), b"1");
        assert!(group.path.exists());
        assert_eq!(ticket.confirm(), Err("sealed-stop/cgroup-witness"));
        // The owner is spent: a second retire or the drop cannot report success.
        assert!(group.retire().is_err());
        assert_eq!(ticket.confirm(), Err("sealed-stop/cgroup-witness"));
    }

    #[test]
    fn an_unrecognized_witness_or_a_missing_endpoint_fails_closed_at_once() {
        for case in 0..4 {
            let (_d, group, ticket) = fake_leaf();
            match case {
                0 => fs::write(group.path.join("cgroup.events"), "frozen 0\n").unwrap(),
                1 => fs::write(group.path.join("cgroup.events"), "populated x\n").unwrap(),
                2 => fs::remove_file(group.path.join("cgroup.events")).unwrap(),
                _ => fs::remove_file(group.path.join("cgroup.kill")).unwrap(),
            }
            let started = Instant::now();
            let err = group.retire().unwrap_err();
            assert_eq!(err.to_string(), "sealed-stop/cgroup-retire", "case {case}");
            assert!(started.elapsed() < Duration::from_secs(1), "case {case}");
            assert!(group.path.exists(), "case {case}");
            assert_eq!(ticket.confirm(), Err("sealed-stop/cgroup-witness"));
            if case < 3 {
                // The kill is requested even when the witness is unusable.
                assert_eq!(fs::read(group.path.join("cgroup.kill")).unwrap(), b"1");
            }
        }
    }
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
