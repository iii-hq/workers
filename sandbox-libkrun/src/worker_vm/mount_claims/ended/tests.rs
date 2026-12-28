// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use crate::cli::sealed_jail::drain::{Failure, FilteredDrain, LeafDrain, LeafOwner, Pending};
use crate::sealed::mounts::{MountAuthority, ProjectMountRoot};
use crate::wire::{SealBoundary, SealMount, SealMountKind, SealRun};
use crate::worker_vm::mount_claims::fixture;

struct Case {
    _area: tempfile::TempDir,
    root: PathBuf,
}
impl Case {
    fn new() -> Self {
        let area = fixture::area();
        fixture::directory(area.path().join("control"));
        let root = area.path().canonicalize().unwrap();
        std::fs::write(root.join("notes"), b"note").unwrap();
        // Whatever umask another test of this process set.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(root.join("notes"), std::fs::Permissions::from_mode(0o600))
            .unwrap();
        Self { _area: area, root }
    }
    /// A new adapter on the same state folder.
    fn manager(&self) -> WorkerVms {
        WorkerVms::new(
            self.root.join("control"),
            Some("project".into()),
            vec![self.root.clone()],
        )
    }
    /// A sealed start of `key` with one writable exact file.
    fn reserve<'a>(&self, vms: &'a WorkerVms) -> Result<SealedWriteReservation<'a>, SandboxError> {
        self.reserve_key(vms, "key")
    }
    /// The same writable file for `key`.
    fn reserve_key<'a>(
        &self,
        vms: &'a WorkerVms,
        key: &str,
    ) -> Result<SealedWriteReservation<'a>, SandboxError> {
        let file = self.root.join("notes");
        let mount = SealMount {
            host_path: file.to_str().unwrap().into(),
            guest_path: "/notes".into(),
            kind: SealMountKind::File,
            read_only: false,
        };
        let project = ProjectMountRoot::open(&self.root).unwrap();
        let pins = PinnedMountSet::admit(&project, &[mount], MountAuthority::Project, &[]).unwrap();
        vms.reserve_sealed_writes("project", key, &pins, &[file])
    }
    /// What an adapter killed while its run ran leaves: the claim, and the
    /// staging folder with the adapter in it. Its staging folder.
    fn left(&self) -> PathBuf {
        let vms = self.manager();
        let held = self.reserve(&vms).unwrap();
        let stage = vms.base.join(stage_name(held.marker().generation()));
        make_stage(&stage).unwrap();
        held.marker().retain();
        drop(held);
        stage
    }
    fn claim(&self) -> PathBuf {
        self.root
            .join("control")
            .join(SEALS)
            .join(super::super::vm_id("key"))
    }
}

/// A process that ran: its identity, taken while it ran.
fn ended() -> Identity {
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let who = Identity::of(child.id()).unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    who
}

/// `who` as the record `name` of `stage`; `None` for an empty one.
fn record(stage: &Path, name: &str, who: Option<&Identity>) {
    let _ = std::fs::remove_file(stage.join(name));
    let file = create(&File::open(stage).unwrap(), name).unwrap();
    if let Some(who) = who {
        file.write_all_at(&encode(who).unwrap(), 0).unwrap();
    }
}

fn run() -> SealRun {
    SealRun {
        vm_id: super::super::vm_id("key"),
        instance: 1.try_into().unwrap(),
        seal_id: "a".repeat(32).try_into().unwrap(),
    }
}

/// The boot owner's witnesses, as a run of `boundary` that the boot owner
/// stopped leaves them: the leaf retired, or not (`retired`); the drain
/// witness taken and not completed.
fn witnesses(stage: &Path, boundary: SealBoundary, retired: bool) {
    witnesses_drained(stage, boundary, retired, None);
}

/// The same; with `Some(end)`, the drain witness written at the run's end
/// with `end` (before the leaf's retirement, as the boot owner does).
fn witnesses_drained(
    stage: &Path,
    boundary: SealBoundary,
    retired: bool,
    drained: Option<Result<(), Failure>>,
) {
    let dir = File::open(stage).unwrap();
    drop(LeafDrain::arm(stage, &run(), boundary).unwrap());
    let leaf = LeafOwner::claim(&dir, &run(), boundary).unwrap();
    drop(FilteredDrain::arm(stage, &run()).unwrap());
    let pending = Pending::take(&dir, &run()).unwrap();
    if let Some(end) = drained {
        assert_eq!(pending.finish(end).is_ok(), end.is_ok());
    }
    if retired {
        leaf.finish(Ok(())).unwrap();
    }
}

fn refusal(case: &Case) -> String {
    let vms = case.manager();
    let error = case.reserve(&vms).err().unwrap().to_string();
    assert!(
        error.contains("state key already has a write generation"),
        "{error}"
    );
    error
}

/// Smoke case 47: the adapter, its folder proxy and its boot owner ended;
/// the boot owner retired the VM's leaf. A new adapter releases the claim,
/// removes the staging folder, and the key starts.
#[test]
fn a_claim_whose_run_ended_with_its_adapter_is_released() {
    let case = Case::new();
    let stage = case.left();
    let (owner, proxy, boot) = (ended(), ended(), ended());
    record(&stage, OWNER, Some(&owner));
    record(&stage, PROXY, Some(&proxy));
    record(&stage, BOOT, Some(&boot));
    witnesses(&stage, SealBoundary::Vm, true);
    std::fs::create_dir(stage.join("staged")).unwrap();
    let vms = case.manager();
    let next = case.reserve(&vms).unwrap();
    assert!(!stage.exists(), "the staging folder stays");
    assert!(case.claim().exists());
    drop(next);
    assert!(!case.claim().exists());
}

#[test]
fn a_claim_is_kept_while_its_adapter_runs() {
    let case = Case::new();
    let stage = case.left();
    let error = refusal(&case);
    let pid = std::process::id();
    assert!(
        error.contains(&format!(
            "the adapter process {pid} that holds it still runs"
        )),
        "{error}"
    );
    assert!(stage.exists() && case.claim().exists());
}

#[test]
fn a_claim_is_kept_while_a_helper_of_its_run_runs() {
    let case = Case::new();
    let stage = case.left();
    record(&stage, OWNER, Some(&ended()));
    let mut proxy = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    Helper::expect(&stage, PROXY).unwrap().spawned(proxy.id());
    let error = refusal(&case);
    assert!(
        error.contains(&format!(
            "a process of its run (pid {}) still runs",
            proxy.id()
        )),
        "{error}"
    );
    assert!(stage.exists());
    proxy.kill().unwrap();
    proxy.wait().unwrap();
    drop(case.reserve(&case.manager()).unwrap());
    assert!(!stage.exists());
}

/// A helper spawned and not recorded yet, a leaf not retired, a jail stage
/// not unmounted, no record of the adapter, no staging folder: the adapter
/// cannot prove the end, so it keeps the claim and tells how to clear it.
#[test]
fn a_claim_is_kept_when_the_end_is_not_proved() {
    type Setup = fn(&Path);
    let cases: [(&str, Setup); 5] = [
        ("a helper of its run was not recorded", |stage| {
            record(stage, OWNER, Some(&ended()));
            drop(Helper::expect(stage, BOOT).unwrap());
        }),
        ("its cgroup leaf was not confirmed retired", |stage| {
            record(stage, OWNER, Some(&ended()));
            witnesses(stage, SealBoundary::Vm, false);
        }),
        ("its jail stages were not confirmed unmounted", |stage| {
            record(stage, OWNER, Some(&ended()));
            // The drain witness taken, and the leaf of its run never claimed.
            let dir = File::open(stage).unwrap();
            drop(LeafDrain::arm(stage, &run(), SealBoundary::Jail).unwrap());
            drop(FilteredDrain::arm(stage, &run()).unwrap());
            drop(Pending::take(&dir, &run()).unwrap());
        }),
        ("its adapter is not recorded", |stage| {
            std::fs::remove_file(stage.join(OWNER)).unwrap();
        }),
        ("its run has no staging folder", |stage| {
            std::fs::remove_dir_all(stage).unwrap();
        }),
    ];
    for (why, setup) in cases {
        let case = Case::new();
        let stage = case.left();
        setup(&stage);
        let error = refusal(&case);
        let delete = format!(
            "delete `~/.iii/sandbox/workers/{SEALS}/{}`",
            super::super::vm_id("key")
        );
        assert!(error.contains(why) && error.contains(&delete), "{error}");
        assert!(case.claim().exists());
    }
}

/// After a host crash, the new boot of this machine ends every process and
/// leaf of the last. Another kernel that shares the state folder (another
/// machine) proves nothing.
#[test]
fn a_claim_of_an_earlier_boot_of_this_machine_is_released() {
    for this_machine in [true, false] {
        let case = Case::new();
        let stage = case.left();
        let mut owner = Identity::of(std::process::id()).unwrap();
        let known = owner.machine.is_some();
        owner.boot = "an earlier boot".into();
        if !this_machine {
            owner.machine = Some("another machine".into());
        }
        record(&stage, OWNER, Some(&owner));
        drop(Helper::expect(&stage, BOOT).unwrap());
        witnesses(&stage, SealBoundary::Vm, false);
        if this_machine && known {
            drop(case.reserve(&case.manager()).unwrap());
            assert!(!stage.exists());
        } else {
            let error = refusal(&case);
            assert!(
                error.contains("its adapter process cannot be checked"),
                "{error}"
            );
            assert!(stage.exists());
        }
    }
}

/// A jail run whose boot owner completed its drain witness: no stage left.
#[test]
fn a_jail_claim_with_its_stages_unmounted_is_released() {
    let case = Case::new();
    let stage = case.left();
    record(&stage, OWNER, Some(&ended()));
    record(&stage, BOOT, Some(&ended()));
    witnesses_drained(&stage, SealBoundary::Jail, true, Some(Ok(())));
    drop(case.reserve(&case.manager()).unwrap());
    assert!(!stage.exists());
}

/// Smoke case 47 on the jail, a kill of Compose's unit: the launcher died
/// before its unmount receipt, so the boot owner wrote that failure, then
/// retired the leaf. With the adapter, the folder proxy and the boot owner
/// gone, a new adapter releases the claim and removes the staging folder.
#[test]
fn a_jail_claim_whose_launcher_was_killed_is_released() {
    let case = Case::new();
    let stage = case.left();
    record(&stage, OWNER, Some(&ended()));
    record(&stage, PROXY, Some(&ended()));
    record(&stage, BOOT, Some(&ended()));
    witnesses_drained(
        &stage,
        SealBoundary::Jail,
        true,
        Some(Err(Failure::Unmount)),
    );
    std::fs::create_dir(stage.join("jail-grant-stage")).unwrap();
    let vms = case.manager();
    let next = case.reserve(&vms).unwrap();
    assert!(!stage.exists(), "the staging folder stays");
    drop(next);
    assert!(!case.claim().exists());
}

/// The soak on the jail: the adapter alone was killed during the sealed
/// start, after the boot owner took the drain witness. The boot owner then
/// stopped the start and retired the leaf, with the witness still taken.
/// With the adapter, the folder proxy and the boot owner gone, a new adapter
/// releases the claim and removes the staging folder; with the leaf not
/// retired (a boot owner killed too), the claim stays.
#[test]
fn a_jail_claim_whose_start_was_cut_is_released() {
    for retired in [true, false] {
        let case = Case::new();
        let stage = case.left();
        record(&stage, OWNER, Some(&ended()));
        record(&stage, PROXY, Some(&ended()));
        record(&stage, BOOT, Some(&ended()));
        witnesses(&stage, SealBoundary::Jail, retired);
        std::fs::create_dir(stage.join("jail-grant-stage")).unwrap();
        if !retired {
            let error = refusal(&case);
            assert!(
                error.contains("its cgroup leaf was not confirmed retired"),
                "{error}"
            );
            assert!(stage.exists() && case.claim().exists());
            continue;
        }
        let vms = case.manager();
        let next = case.reserve(&vms).unwrap();
        assert!(!stage.exists(), "the staging folder stays");
        drop(next);
        assert!(!case.claim().exists());
    }
}

/// The same witnesses keep the claim while the adapter, the folder proxy or
/// the boot owner of the run runs.
#[test]
fn a_jail_claim_whose_start_was_cut_is_kept_while_a_process_of_its_run_runs() {
    for alive in [OWNER, PROXY, BOOT] {
        let case = Case::new();
        let stage = case.left();
        let mut running = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        for name in [OWNER, PROXY, BOOT] {
            let who = if name == alive {
                Identity::of(running.id()).unwrap()
            } else {
                ended()
            };
            record(&stage, name, Some(&who));
        }
        witnesses(&stage, SealBoundary::Jail, true);
        let error = refusal(&case);
        let named = match alive {
            OWNER => format!("the adapter process {} that holds it", running.id()),
            _ => format!("a process of its run (pid {}) still runs", running.id()),
        };
        assert!(error.contains(&named), "{alive}: {error}");
        assert!(stage.exists() && case.claim().exists());
        running.kill().unwrap();
        running.wait().unwrap();
        drop(case.reserve(&case.manager()).unwrap());
        assert!(!stage.exists(), "{alive}");
    }
}

/// The same failed drain keeps the claim while a process of the run runs,
/// or when the leaf was not retired after it.
#[test]
fn a_jail_claim_whose_launcher_was_killed_is_kept_until_the_end_is_proved() {
    for alive in [OWNER, PROXY, BOOT] {
        let case = Case::new();
        let stage = case.left();
        let mut running = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        for name in [OWNER, PROXY, BOOT] {
            let who = if name == alive {
                Identity::of(running.id()).unwrap()
            } else {
                ended()
            };
            record(&stage, name, Some(&who));
        }
        witnesses_drained(
            &stage,
            SealBoundary::Jail,
            true,
            Some(Err(Failure::Unmount)),
        );
        let error = refusal(&case);
        let named = match alive {
            OWNER => format!("the adapter process {} that holds it", running.id()),
            _ => format!("a process of its run (pid {}) still runs", running.id()),
        };
        assert!(error.contains(&named), "{alive}: {error}");
        assert!(stage.exists() && case.claim().exists());
        running.kill().unwrap();
        running.wait().unwrap();
        drop(case.reserve(&case.manager()).unwrap());
        assert!(!stage.exists(), "{alive}");
    }
    let case = Case::new();
    let stage = case.left();
    record(&stage, OWNER, Some(&ended()));
    record(&stage, BOOT, Some(&ended()));
    witnesses_drained(
        &stage,
        SealBoundary::Jail,
        false,
        Some(Err(Failure::Unmount)),
    );
    let error = refusal(&case);
    assert!(
        error.contains("its cgroup leaf was not confirmed retired"),
        "{error}"
    );
    assert!(stage.exists() && case.claim().exists());
}

/// The start of another key releases the ended run's claim, so the overlap
/// with that claim's writable file is gone too.
#[test]
fn another_keys_start_releases_an_ended_claim() {
    let case = Case::new();
    let stage = case.left();
    let vms = case.manager();
    let error = case.reserve_key(&vms, "other").err().unwrap().to_string();
    assert!(error.contains("same object or overlapping"), "{error}");
    record(&stage, OWNER, Some(&ended()));
    drop(case.reserve_key(&vms, "other").unwrap());
    assert!(!stage.exists() && !case.claim().exists());
}

#[test]
fn an_identity_is_one_process_of_one_boot() {
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let who = Identity::of(child.id()).unwrap();
    assert_eq!(who.life(), Life::Alive);
    // The pid of another process: another start time.
    let reused = Identity {
        start: who.start + 1,
        ..who.clone()
    };
    assert_eq!(reused.life(), Life::Gone);
    let other = Identity {
        pidns: who.pidns + 1,
        ..who.clone()
    };
    assert_eq!(other.life(), Life::Unknown);
    let earlier = Identity {
        boot: "an earlier boot".into(),
        ..who.clone()
    };
    let rebooted = match who.machine {
        Some(_) => Life::Rebooted,
        None => Life::Unknown,
    };
    assert_eq!(earlier.life(), rebooted);
    let elsewhere = Identity {
        machine: Some("another machine".into()),
        ..earlier.clone()
    };
    assert_eq!(elsewhere.life(), Life::Unknown);
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(who.life(), Life::Gone);
}
