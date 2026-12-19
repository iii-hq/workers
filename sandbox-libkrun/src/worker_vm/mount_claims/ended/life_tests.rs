// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Reclaim by process identity, on Linux and macOS (P47, P48): the records
//! of a run's staging folder against real processes. A `sleep` stands for the
//! adapter, the folder proxy, the boot owner and the VMM. macOS has no cgroup
//! witness: there the VMM record is the drain proof. The Linux witnesses are
//! in `tests.rs`.

use super::*;
use crate::sealed::staging::record::VmmRecord;
use std::os::unix::fs::PermissionsExt;
use std::process::{Child, Command};

/// A process of the run, which a test kills like `kill -9`.
fn running() -> Child {
    Command::new("sleep").arg("60").spawn().unwrap()
}

/// `kill -9` and reap.
fn kill9(mut child: Child) {
    child.kill().unwrap();
    child.wait().unwrap();
}

/// A base folder with one run's staging folder (0700) of `generation`.
fn stage() -> (tempfile::TempDir, PathBuf, Uuid) {
    let base = tempfile::tempdir().unwrap();
    let generation = Uuid::new_v4();
    // The adapter takes it by its canonical path (no `/var` link on macOS).
    let path = base
        .path()
        .canonicalize()
        .unwrap()
        .join(stage_name(generation));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .unwrap();
    (base, path, generation)
}

/// `pid` as the record `name` of `stage`.
fn record(stage: &Path, name: &str, pid: u32) {
    let helper = Helper::expect(stage, name).unwrap();
    helper.record(pid).unwrap();
}

fn over(base: &tempfile::TempDir, generation: Uuid) -> Result<PathBuf, Held> {
    run_over(&base.path().canonicalize().unwrap(), "vm", generation)
}

#[test]
fn the_vmm_record_has_the_name_and_format_of_every_record() {
    assert_eq!(VMM, crate::sealed::staging::record::VMM);
    let (_base, stage, _) = stage();
    let vmm = running();
    let record = VmmRecord::expect(&stage).unwrap();
    // Empty until the spawn is recorded: no identity yet.
    let dir = File::open(&stage).unwrap();
    assert!(matches!(recorded(&dir, VMM), Ok(Some(None))));
    record.spawned(vmm.id()).unwrap();
    let Ok(Some(Some(who))) = recorded(&dir, VMM) else {
        panic!("no VMM identity")
    };
    assert_eq!(who, Identity::of(vmm.id()).unwrap());
    assert_eq!(who.life(), Life::Alive);
    // One record per run.
    assert!(VmmRecord::expect(&stage).is_err());
    kill9(vmm);
    assert_eq!(who.life(), Life::Gone);
}

/// The VMM record refuses a staging folder that is not the adapter's alone.
#[test]
fn the_vmm_record_needs_a_private_staging_folder() {
    let (_base, stage, _) = stage();
    std::fs::set_permissions(&stage, std::fs::Permissions::from_mode(0o750)).unwrap();
    assert!(VmmRecord::expect(&stage).is_err());
    assert!(VmmRecord::expect(Path::new("relative")).is_err());
}

/// The crash matrix (design ms09) on the records: `kill -9` of the adapter,
/// the boot owner, the folder proxy or the VMM, in any order; the claim is
/// released only when all four are gone.
#[test]
fn a_run_is_over_only_when_every_recorded_process_is_gone() {
    for last in [OWNER, PROXY, BOOT, VMM] {
        let (base, stage, generation) = stage();
        let mut alive = Vec::new();
        for name in [OWNER, PROXY, BOOT, VMM] {
            let process = running();
            if name == VMM {
                let record = VmmRecord::expect(&stage).unwrap();
                record.spawned(process.id()).unwrap();
            } else {
                record(&stage, name, process.id());
            }
            alive.push((name, process));
        }
        // Every process but `last` ends.
        let (_, survivor) = alive
            .iter()
            .position(|(n, _)| *n == last)
            .map(|i| alive.remove(i))
            .unwrap();
        for (_, process) in alive {
            kill9(process);
        }
        let pid = survivor.id();
        let held = over(&base, generation).unwrap_err();
        let expected = if last == OWNER {
            Held::Owner(pid)
        } else {
            Held::Helper(pid)
        };
        assert_eq!(held, expected, "{last}");
        kill9(survivor);
        assert_eq!(over(&base, generation).unwrap(), stage, "{last}");
    }
}

/// A boot owner that died between its VMM record and the VMM's identity
/// (an empty record) keeps the claim: the end is not proved.
#[test]
fn an_empty_vmm_record_keeps_the_claim() {
    let (base, stage, generation) = stage();
    let owner = running();
    record(&stage, OWNER, owner.id());
    drop(VmmRecord::expect(&stage).unwrap());
    kill9(owner);
    assert_eq!(
        over(&base, generation).unwrap_err(),
        Held::Unproved("a helper of its run was not recorded")
    );
}

/// A record whose pid now names another process (another start time)
/// counts as gone; the same pid and start is the same process.
#[test]
fn a_reused_pid_with_another_start_is_gone() {
    let child = running();
    let who = Identity::of(child.id()).unwrap();
    assert_eq!(who.life(), Life::Alive);
    for start in [who.start + 1, who.start.saturating_sub(1)] {
        let reused = Identity {
            start,
            ..who.clone()
        };
        assert_eq!(reused.life(), Life::Gone, "{start}");
    }
    // This test process as the "reused" pid: a live process, another start.
    let me = Identity::of(std::process::id()).unwrap();
    let other = Identity {
        pid: std::process::id(),
        start: who.start,
        ..me.clone()
    };
    assert_eq!(other.life(), Life::Gone);
    assert_eq!(me.life(), Life::Alive);
    kill9(child);
    assert_eq!(who.life(), Life::Gone);
}

/// Another boot of this machine ends every process of the last; another
/// machine proves nothing.
#[test]
fn another_boot_is_rebooted_only_on_this_machine() {
    let me = Identity::of(std::process::id()).unwrap();
    let earlier = Identity {
        boot: "an earlier boot".into(),
        ..me.clone()
    };
    let expected = if me.machine.is_some() {
        Life::Rebooted
    } else {
        Life::Unknown
    };
    assert_eq!(earlier.life(), expected);
    let elsewhere = Identity {
        machine: Some("another machine".into()),
        ..earlier
    };
    assert_eq!(elsewhere.life(), Life::Unknown);
}

/// The adapter's own record: the staging folder and this process in it.
#[test]
fn the_adapter_records_itself_in_a_new_staging_folder() {
    let base = tempfile::tempdir().unwrap();
    let path = base
        .path()
        .canonicalize()
        .unwrap()
        .join(stage_name(Uuid::new_v4()));
    make_stage(&path).unwrap();
    let dir = File::open(&path).unwrap();
    let Ok(Some(Some(owner))) = recorded(&dir, OWNER) else {
        panic!("the adapter is not recorded")
    };
    assert_eq!(owner.pid(), std::process::id());
    assert_eq!(owner.life(), Life::Alive);
}

/// A spawn that failed (no VMM): the boot owner forgets the empty record,
/// and the run's end is proved by the other records as usual.
#[test]
fn a_forgotten_vmm_record_does_not_hold_the_claim() {
    let (base, stage, generation) = stage();
    let owner = running();
    record(&stage, OWNER, owner.id());
    VmmRecord::expect(&stage).unwrap().forget().unwrap();
    assert!(!stage.join(VMM).exists());
    kill9(owner);
    assert_eq!(over(&base, generation).unwrap(), stage);
}
