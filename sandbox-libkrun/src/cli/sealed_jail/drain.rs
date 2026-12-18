//! Private local completion evidence. The manager holds the actual inode in its
//! fresh per-run scratch. A signal/exit status or lost boot transport cannot set
//! it. This is never a mount grant, an issuer credential or workload input.
use super::unsupported;
use crate::wire::SealRun;
use nix::{
    fcntl::{OFlag, openat},
    sys::stat::Mode,
};
use std::{
    fs::File,
    io,
    os::unix::fs::{FileExt, MetadataExt},
    path::Path,
};

const NAME: &str = ".jail-filtered-drain-v1";
fn open(scratch: &File, flags: OFlag) -> io::Result<File> {
    open_named(scratch, NAME, flags)
}
fn open_named(scratch: &File, name: &str, flags: OFlag) -> io::Result<File> {
    let m = scratch.metadata()?;
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err(unsupported("filtered drain requires private run staging"));
    }
    let f: File = openat(
        scratch,
        name,
        flags | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK,
        Mode::S_IRUSR | Mode::S_IWUSR,
    )?
    .into();
    let m = f.metadata()?;
    if !m.is_file()
        || m.nlink() != 1
        || m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o7777 != 0o600
    {
        return Err(unsupported("invalid private drain witness"));
    }
    Ok(f)
}
fn record(run: &SealRun) -> io::Result<Vec<u8>> {
    let mut data = vec![0];
    serde_json::to_writer(&mut data, run)?;
    Ok(data)
}
fn state(file: &File, expected: &[u8]) -> io::Result<u8> {
    if file.metadata()?.len() != expected.len() as u64 {
        return Err(unsupported("wrong filtered drain witness"));
    }
    let mut got = vec![0; expected.len()];
    file.read_exact_at(&mut got, 0)?;
    if got[1..] != expected[1..] {
        return Err(unsupported(
            "filtered jail teardown unconfirmed for this run",
        ));
    }
    Ok(got[0])
}

// Negative outcomes are diagnostic only. No value other than COMPLETE can
// confirm a drain, including unknown bytes or a record for a different run.
const COMPLETE: u8 = 1;
#[derive(Clone, Copy, Debug)]
#[repr(u8)]
pub(crate) enum Failure {
    LauncherWait = 2,
    Unmount,
    HelperWait,
    MonitorJoin,
}
impl Failure {
    fn code(byte: u8) -> &'static str {
        match byte {
            b if b == Self::LauncherWait as u8 => "sealed-stop/launcher-wait",
            b if b == Self::Unmount as u8 => "sealed-stop/filtered-unmount",
            b if b == Self::HelperWait as u8 => "sealed-stop/filtered-helper-wait",
            b if b == Self::MonitorJoin as u8 => "sealed-stop/filtered-monitor-join",
            _ => "sealed-stop/filtered-witness",
        }
    }
    /// Whether `byte` is a failure that `Pending::finish` wrote at the run's
    /// end. Not 255 (taken, never finished) and no unknown byte.
    fn at_end(byte: u8) -> bool {
        [
            Self::LauncherWait,
            Self::Unmount,
            Self::HelperWait,
            Self::MonitorJoin,
        ]
        .into_iter()
        .any(|f| f as u8 == byte)
    }
}
#[must_use]
pub(crate) struct FilteredDrain {
    dir: File,
    file: File,
    expected: Vec<u8>,
}
impl FilteredDrain {
    // Only the manager arms/checks this ticket, never the boot owner. A new
    // scratch, O_EXCL and this retained fd prevent reuse across generations.
    pub(crate) fn arm(scratch: &Path, run: &SealRun) -> io::Result<Self> {
        let dir = File::open(scratch)?;
        let file = open(&dir, OFlag::O_RDWR | OFlag::O_CREAT | OFlag::O_EXCL)?;
        let expected = record(run)?;
        file.write_all_at(&expected, 0)?;
        Ok(Self {
            dir,
            file,
            expected,
        })
    }
    /// Whether the boot owner wrote its completion: after the launcher's
    /// unmount receipt and the view's clean exit, nothing earlier.
    pub(crate) fn completion(&self) -> io::Result<impl Fn() -> bool + Send + Sync + 'static> {
        let file = self.file.try_clone()?;
        let expected = self.expected.clone();
        Ok(move || matches!(state(&file, &expected), Ok(COMPLETE)))
    }
    pub(crate) fn confirm(&self) -> Result<(), &'static str> {
        if !same_ticket(&self.dir, NAME, &self.file).unwrap_or(false) {
            return Err("sealed-stop/filtered-witness");
        }
        match state(&self.file, &self.expected) {
            Ok(0 | COMPLETE) => Ok(()),
            Ok(byte) => Err(Failure::code(byte)),
            Err(_) => Err("sealed-stop/filtered-witness"),
        }
    }
}
pub(crate) struct Pending(File, Option<Box<dyn Send>>);
impl Pending {
    pub fn take(scratch: &File, run: &SealRun) -> io::Result<Self> {
        let f = open(scratch, OFlag::O_RDWR).map_err(|e| {
            unsupported(format!(
                "manager did not arm the filtered jail drain witness: {e}"
            ))
        })?;
        if !matches!(state(&f, &record(run)?), Ok(0)) {
            f.write_all_at(&[255], 0)?;
            return Err(unsupported("filtered drain already consumed"));
        }
        f.write_all_at(&[255], 0)?; // Before spawn; only explicit completion clears this.
        Ok(Self(f, None))
    }
    /// Keep `held` (the mediated lanes) until `finish` wrote the witness: the
    /// manager's exact-file owner reads an earlier lane end as a provider loss.
    pub fn hold(self, held: impl Send + 'static) -> Self {
        Self(self.0, Some(Box::new(held)))
    }
    pub fn finish(self, proof: Result<(), Failure>) -> io::Result<()> {
        let Self(file, held) = self;
        let byte = proof.map_or_else(|e| e as u8, |()| COMPLETE);
        let written = file.write_all_at(&[byte], 0);
        drop(held); // Only after the witness.
        written?;
        proof.map_err(|e| io::Error::other(Failure::code(e as u8)))
    }
}
fn same_ticket(dir: &File, name: &str, file: &File) -> io::Result<bool> {
    let current = open_named(dir, name, OFlag::O_RDONLY)?.metadata()?;
    let held = file.metadata()?;
    Ok((current.dev(), current.ino()) == (held.dev(), held.ino()))
}
const LEAF: &str = ".sealed-leaf-drain-v1";
const ALLOCATING: u8 = 2;
const FAILED: u8 = 3;
const LEAF_ERROR: &str = "sealed-stop/cgroup-witness";
fn leaf_record(run: &SealRun, boundary: crate::wire::SealBoundary) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0];
    serde_json::to_writer(&mut bytes, &(run, boundary))?;
    Ok(bytes)
}
pub(crate) struct LeafDrain {
    dir: File,
    file: File,
    expected: Vec<u8>,
}
impl LeafDrain {
    pub(crate) fn arm(
        path: &Path,
        run: &SealRun,
        boundary: crate::wire::SealBoundary,
    ) -> io::Result<Self> {
        let dir = File::open(path)?;
        let expected = leaf_record(run, boundary)?;
        let file = open_named(&dir, LEAF, OFlag::O_RDWR | OFlag::O_CREAT | OFlag::O_EXCL)?;
        file.write_all_at(&expected, 0)?;
        Ok(Self {
            dir,
            file,
            expected,
        })
    }
    // Called only after the trusted boot and its blocking owners have exited.
    // The armed zero state is a positive allocation interlock: neither backend
    // may issue mkdir until it has changed these bytes to ALLOCATING.
    pub(crate) fn confirm(&self) -> Result<(), &'static str> {
        let check = || -> io::Result<bool> {
            Ok(same_ticket(&self.dir, LEAF, &self.file)?
                && matches!(state(&self.file, &self.expected)?, 0 | COMPLETE))
        };
        if check().unwrap_or(false) {
            Ok(())
        } else {
            Err(LEAF_ERROR)
        }
    }
}
pub(crate) struct LeafOwner(File);
impl LeafOwner {
    pub(crate) fn claim(
        dir: &File,
        run: &SealRun,
        boundary: crate::wire::SealBoundary,
    ) -> io::Result<Self> {
        let file = open_named(dir, LEAF, OFlag::O_RDWR)?;
        if !matches!(state(&file, &leaf_record(run, boundary)?), Ok(0)) {
            file.write_all_at(&[FAILED], 0)?;
            return Err(io::Error::other(LEAF_ERROR));
        }
        file.write_all_at(&[ALLOCATING], 0)?;
        Ok(Self(file))
    }
    pub(crate) fn finish(self, result: io::Result<()>) -> io::Result<()> {
        self.0
            .write_all_at(&[if result.is_ok() { COMPLETE } else { FAILED }], 0)?;
        result
    }
}
/// For a run whose manager and boot owner are gone (a later adapter that
/// would release the run's write claim): no cgroup leaf of the run is left,
/// as its witness was never claimed or the leaf was retired; and on the jail
/// no stage is left, as its drain witness was never taken or completed, or
/// the boot owner wrote a failure at the run's end (`Failure::at_end`) and
/// then retired the leaf of the same run. On the VM that witness only orders
/// the exact files' lanes: the leaf holds the VMM. A missing witness was
/// never armed. Else the reason the run is not known to have ended.
///
/// The failure case is a launcher killed before its unmount receipt (smoke
/// case 47, a kill of Compose's unit). The boot owner writes such a failure
/// only after its wait for the launcher returned (`LauncherWait`: the wait
/// failed) and after it killed and reaped every stage helper; the leaf is
/// retired after it (by `Group::drop`, as the failure ends the cleanup). A
/// boot owner that dies before that leaves the witness taken (255): not an
/// end. The launcher enters the leaf before exec, and PID 1 and the workload
/// are its children under a cgroup namespace rooted there: every process of
/// the jail's namespaces ran in the leaf, so a retired leaf (killed, seen
/// empty, removed) ended those namespaces and the stages mounted in them.
/// The caller proves the boot owner, the folder proxy and the adapter (the
/// exact-file owner) gone: no process is left that holds a host descriptor
/// of a grant.
pub(crate) fn ended_without_leaf(scratch: &File, vm_id: &str) -> Result<(), &'static str> {
    use std::io::Read;
    const UNREAD: &str = "a witness of its run cannot be read";
    let read = |name: &str| match open_named(scratch, name, OFlag::O_RDONLY) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(UNREAD),
        Ok(f) => {
            let mut data = Vec::new();
            f.take(64 * 1024)
                .read_to_end(&mut data)
                .map_err(|_| UNREAD)?;
            match data.split_first() {
                Some((&byte, record)) => Ok(Some((byte, record.to_vec()))),
                None => Err(UNREAD),
            }
        }
    };
    let ours = |run: &SealRun| (run.vm_id == vm_id).then_some(()).ok_or(UNREAD);
    let leaf = match read(LEAF)? {
        None => None,
        Some((byte, record)) => {
            let (run, boundary): (SealRun, crate::wire::SealBoundary) =
                serde_json::from_slice(&record).map_err(|_| UNREAD)?;
            ours(&run)?;
            if !matches!(byte, 0 | COMPLETE) {
                return Err("its cgroup leaf was not confirmed retired");
            }
            Some((run, boundary, byte == COMPLETE))
        }
    };
    match read(NAME)? {
        None => Ok(()),
        Some((byte, record)) => {
            let run: SealRun = serde_json::from_slice(&record).map_err(|_| UNREAD)?;
            ours(&run)?;
            match &leaf {
                _ if matches!(byte, 0 | COMPLETE) => Ok(()),
                Some((_, crate::wire::SealBoundary::Vm, _)) => Ok(()),
                Some((leaf_run, crate::wire::SealBoundary::Jail, true))
                    if *leaf_run == run && Failure::at_end(byte) =>
                {
                    Ok(())
                }
                _ => Err("its jail stages were not confirmed unmounted"),
            }
        }
    }
}

/// A failed install's drain is whole only when no stage helper ran, the
/// launcher is reaped and its group retired: nothing can serve a stage then.
pub(crate) fn failed_install_whole(
    helped: bool,
    reaped: bool,
    retire: impl FnOnce() -> bool,
) -> bool {
    !helped && reaped && retire()
}

// Only an inert re-exec of the manager test uses this; production completion is
// exclusively issued by the trusted jail installer after its real unmount.
#[cfg(test)]
pub(crate) fn inert_completion(
    scratch: &Path,
    run: &SealRun,
) -> io::Result<impl FnOnce() -> io::Result<()> + use<>> {
    let ticket = Pending::take(&File::open(scratch)?, run)?;
    Ok(move || ticket.finish(Ok(())))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_failed_install_is_whole_only_without_a_helper_after_reap_and_retire() {
        for bits in 0..8u8 {
            let (helped, reaped, retired) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
            let whole = failed_install_whole(helped, reaped, || retired);
            assert_eq!(whole, bits == 6, "helped {helped}, reaped {reaped}");
        }
    }
    #[test]
    fn leaf_witness_requires_the_armed_identity_and_completed_cleanup() {
        use crate::wire::SealBoundary::{Jail, Vm};
        for boundary in [Jail, Vm] {
            for scenario in 0..8 {
                let d = tempfile::Builder::new()
                    .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
                    .tempdir()
                    .unwrap();
                let dir = File::open(d.path()).unwrap();
                let mut run = SealRun {
                    vm_id: "demo".into(),
                    instance: 1.try_into().unwrap(),
                    seal_id: "a".repeat(32).try_into().unwrap(),
                };
                let ticket = LeafDrain::arm(d.path(), &run, boundary).unwrap();
                match scenario {
                    0 => (), // No allocation was attempted.
                    1 | 2 => {
                        let owner = LeafOwner::claim(&dir, &run, boundary).unwrap();
                        let (tx, rx) = std::sync::mpsc::channel();
                        drop(rx); // No consumer remains for the boot result.
                        std::thread::spawn(move || {
                            let cleanup = || {
                                if scenario == 1 {
                                    Ok(())
                                } else {
                                    Err(io::Error::other("failed"))
                                }
                            };
                            let _ = tx.send(owner.finish(cleanup()));
                        })
                        .join()
                        .unwrap();
                    }
                    3 => drop(LeafOwner::claim(&dir, &run, boundary).unwrap()),
                    4 => {
                        run.instance = 2.try_into().unwrap();
                        assert!(LeafOwner::claim(&dir, &run, boundary).is_err());
                    }
                    5 => {
                        assert!(
                            LeafOwner::claim(&dir, &run, if boundary == Vm { Jail } else { Vm })
                                .is_err()
                        );
                    }
                    6 => std::fs::remove_file(d.path().join(LEAF)).unwrap(),
                    _ => {
                        let owner = LeafOwner::claim(&dir, &run, boundary).unwrap();
                        std::fs::rename(d.path().join(LEAF), d.path().join("old")).unwrap();
                        let _new = LeafDrain::arm(d.path(), &run, boundary).unwrap();
                        owner.finish(Ok(())).unwrap();
                    }
                }
                assert_eq!(ticket.confirm().is_ok(), scenario < 2);
            }
        }
    }
    #[test]
    fn death_wrong_generation_or_replaced_witness_cannot_confirm() {
        let d = tempfile::Builder::new()
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir()
            .unwrap();
        let dir = File::open(d.path()).unwrap();
        let mut run = SealRun {
            vm_id: "demo".into(),
            instance: 1.try_into().unwrap(),
            seal_id: "a".repeat(32).try_into().unwrap(),
        };
        assert!(Pending::take(&dir, &run).is_err());
        let guard = FilteredDrain::arm(d.path(), &run).unwrap();
        assert!(FilteredDrain::arm(d.path(), &run).is_err());
        drop(Pending::take(&dir, &run).unwrap());
        assert!(guard.confirm().is_err());
        run.instance = 2.try_into().unwrap();
        assert!(Pending::take(&dir, &run).is_err());
        std::fs::rename(d.path().join(NAME), d.path().join("retired")).unwrap();
        let new = FilteredDrain::arm(d.path(), &run).unwrap();
        Pending::take(&dir, &run).unwrap().finish(Ok(())).unwrap();
        assert!(new.confirm().is_ok());
        assert!(guard.confirm().is_err());
    }
    /// What the boot owner holds (the mediated lanes) ends only after the
    /// witness, so the manager's owner sees a completed drain at that end.
    #[test]
    fn the_held_lanes_end_after_the_witness() {
        use std::sync::{
            Arc,
            atomic::{AtomicU8, Ordering},
        };
        struct Lanes<F: Fn() -> bool>(F, Arc<AtomicU8>);
        impl<F: Fn() -> bool> Drop for Lanes<F> {
            fn drop(&mut self) {
                self.1.store(1 + u8::from((self.0)()), Ordering::SeqCst);
            }
        }
        for proof in [Ok(()), Err(Failure::Unmount)] {
            let d = tempfile::Builder::new()
                .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
                .tempdir()
                .unwrap();
            let run = SealRun {
                vm_id: "demo".into(),
                instance: 1.try_into().unwrap(),
                seal_id: "a".repeat(32).try_into().unwrap(),
            };
            let guard = FilteredDrain::arm(d.path(), &run).unwrap();
            let seen = Arc::new(AtomicU8::new(0));
            let held = Lanes(guard.completion().unwrap(), seen.clone());
            let ticket = Pending::take(&File::open(d.path()).unwrap(), &run).unwrap();
            let ticket = ticket.hold(held);
            assert_eq!(seen.load(Ordering::SeqCst), 0, "held until finish");
            assert_eq!(ticket.finish(proof).is_ok(), proof.is_ok());
            // 2: the lanes ended on a completed drain; 1: on a failed one.
            assert_eq!(seen.load(Ordering::SeqCst), 1 + u8::from(proof.is_ok()));
        }
    }
    /// A later adapter's proof of the end (smoke case 47, a kill of Compose's
    /// unit): on the jail, a drain failure written at the run's end counts
    /// only with the leaf of the same run retired.
    #[test]
    fn a_failed_jail_drain_ends_the_run_only_with_its_leaf_retired() {
        use crate::wire::SealBoundary::{self, Jail, Vm};
        const LEAF_HELD: &str = "its cgroup leaf was not confirmed retired";
        const STAGES: &str = "its jail stages were not confirmed unmounted";
        let run = SealRun {
            vm_id: "demo".into(),
            instance: 1.try_into().unwrap(),
            seal_id: "a".repeat(32).try_into().unwrap(),
        };
        let other = SealRun {
            instance: 2.try_into().unwrap(),
            ..run.clone()
        };
        // The witnesses as bytes: (leaf state, its boundary), (drain state,
        // its run); `None` for one that was never armed.
        let check = |leaf: Option<(u8, SealBoundary)>,
                     drain: Option<(u8, &SealRun)>,
                     expected: Result<(), &str>| {
            let d = tempfile::Builder::new()
                .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
                .tempdir()
                .unwrap();
            if let Some((byte, boundary)) = leaf {
                drop(LeafDrain::arm(d.path(), &run, boundary).unwrap());
                let f = open_named(&File::open(d.path()).unwrap(), LEAF, OFlag::O_RDWR).unwrap();
                f.write_all_at(&[byte], 0).unwrap();
            }
            if let Some((byte, drained)) = drain {
                drop(FilteredDrain::arm(d.path(), drained).unwrap());
                let f = open(&File::open(d.path()).unwrap(), OFlag::O_RDWR).unwrap();
                f.write_all_at(&[byte], 0).unwrap();
            }
            let got = ended_without_leaf(&File::open(d.path()).unwrap(), "demo");
            assert_eq!(got, expected, "leaf {leaf:?}, drain {drain:?}");
        };
        let at_end = [
            Failure::LauncherWait,
            Failure::Unmount,
            Failure::HelperWait,
            Failure::MonitorJoin,
        ]
        .map(|f| f as u8);
        for byte in at_end {
            check(Some((COMPLETE, Jail)), Some((byte, &run)), Ok(()));
            // Not with a leaf that is held, failed, never claimed or not armed.
            check(Some((ALLOCATING, Jail)), Some((byte, &run)), Err(LEAF_HELD));
            check(Some((FAILED, Jail)), Some((byte, &run)), Err(LEAF_HELD));
            check(Some((0, Jail)), Some((byte, &run)), Err(STAGES));
            check(None, Some((byte, &run)), Err(STAGES));
            // Nor with a drain witness of another run of the key.
            check(Some((COMPLETE, Jail)), Some((byte, &other)), Err(STAGES));
        }
        // Taken and never finished, or a byte no end writes: unproved.
        for byte in [255, 6, 0x80] {
            check(Some((COMPLETE, Jail)), Some((byte, &run)), Err(STAGES));
        }
        // As before: a drain never taken or completed, any drain on the VM.
        for byte in [0, COMPLETE] {
            check(Some((COMPLETE, Jail)), Some((byte, &run)), Ok(()));
            check(Some((ALLOCATING, Jail)), Some((byte, &run)), Err(LEAF_HELD));
        }
        for byte in [Failure::Unmount as u8, 255] {
            check(Some((COMPLETE, Vm)), Some((byte, &run)), Ok(()));
        }
        check(Some((COMPLETE, Jail)), None, Ok(()));
    }
}
