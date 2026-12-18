// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Smoke case 47: kill -9 of the adapter while a sealed VM run with a
//! writable exact file runs. The boot owner ends on its lifeline's EOF; the
//! claim and the staging folder stay. A new adapter on the same state folder
//! releases both once the run's processes are gone, and the key starts again.
use super::*;

const CASE: &str = "reclaim::a_claim_left_by_a_killed_adapter_is_released_for_the_next_start";
/// In the re-exec that is the killed adapter: the fixture root and the gate.
const ROOT: &str = "PRIVATE_KILLED_ADAPTER_ROOT";
const GATE: &str = "PRIVATE_KILLED_ADAPTER_GATE";

#[tokio::test]
async fn a_claim_left_by_a_killed_adapter_is_released_for_the_next_start() {
    if !isolated(CASE) {
        return;
    }
    if let (Some(root), Some(gate)) = (std::env::var_os(ROOT), std::env::var_os(GATE)) {
        return killed_adapter(root.into(), gate.into()).await;
    }
    tokio::time::timeout(LIMIT * 2, async {
        let f = Fixture::new();
        let listener = f.listener("gate");
        let gate = listener.local_addr().unwrap();
        let mut adapter = std::process::Command::new(std::env::current_exe().unwrap())
            .env_clear()
            .envs(std::env::vars_os().filter(|(k, _)| {
                let k = k.to_string_lossy();
                k == "HOME" || k == "PRIVATE_MANAGER_CASE" || k.starts_with("XDG_")
            }))
            .env(ROOT, &f.root)
            .env(GATE, gate.as_pathname().unwrap())
            .args([
                "--exact",
                &format!("worker_vm::sealed_start::tests::{CASE}"),
                "--nocapture",
            ])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut peer = at_gate(&listener, &[]).await;
        peer.write_u8(b'R').await.unwrap();
        while !f.root.join("started").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        adapter.kill().unwrap();
        adapter.wait().unwrap();
        // The boot owner ends on its lifeline's EOF: the gate closes.
        assert!(peer.read_u8().await.is_err());
        let vms = f.manager();
        let stages = || {
            std::fs::read_dir(&vms.base)
                .unwrap()
                .flatten()
                .filter(|e| {
                    e.file_name()
                        .as_encoded_bytes()
                        .starts_with(b".sealed-stage-")
                })
                .map(|e| e.path())
                .collect::<Vec<_>>()
        };
        let claim = vms
            .base
            .join(crate::worker_vm::mount_claims::SEALS)
            .join(vm_id("killed"));
        assert!(claim.exists());
        let [left] = &stages()[..] else {
            panic!("one staging folder left");
        };
        // The gate closed with the boot owner's descriptors; it ends just after.
        if let Ok(record) = std::fs::read(left.join(".sealed-boot-v1")) {
            let pid = serde_json::from_slice::<serde_json::Value>(&record).unwrap()["pid"]
                .as_u64()
                .unwrap();
            while std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .is_ok_and(|s| !matches!(s.rsplit_once(") "), Some((_, r)) if r.starts_with('Z')))
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        let req = exact_req(&f, "killed");
        let mut start = launch_on(&vms, &req, &listener, SealBoundary::Vm);
        let mut peer =
            gate_while(&listener, &[], &mut start, |e: &SandboxError| e.to_string()).await;
        peer.write_u8(b'R').await.unwrap();
        let run = start.await.unwrap().unwrap().run;
        assert!(!left.exists(), "the ended run's staging folder stays");
        assert_eq!(stages().len(), 1);
        stop(&vms, &run).await;
        assert!(stages().is_empty() && !claim.exists());
    })
    .await
    .unwrap();
}

/// The adapter that is killed: it starts the run, says so, and waits.
async fn killed_adapter(root: PathBuf, gate: PathBuf) {
    let f = Fixture {
        tmp: fixture::area(),
        root,
    };
    let vms = f.manager();
    vms.start_sealed_with(
        exact_req(&f, "killed"),
        || Ok(SealBoundary::Vm),
        move |ends| inert_command(ends, &gate),
    )
    .await
    .unwrap();
    std::fs::write(f.root.join("started"), b"").unwrap();
    std::future::pending::<()>().await;
}
