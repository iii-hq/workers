// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Smoke case 47: kill -9 of the adapter while a sealed VM run with a
//! writable exact file runs. The boot owner ends on its lifeline's EOF; the
//! claim and the staging folder stay. A new adapter on the same state folder
//! releases both once the run's processes are gone, and the key starts again.
//! Soak S4: a graceful adapter exit never kills the boot owner before it
//! retires its leaf.
use super::*;

const CASE: &str = "reclaim::a_claim_left_by_a_killed_adapter_is_released_for_the_next_start";
const GRACEFUL: &str = "reclaim::a_graceful_adapter_exit_lets_the_boot_owner_retire_its_leaf";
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
            whole_end(&serde_json::from_slice(&record).unwrap()).await;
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

/// Soak S4: at a graceful exit the adapter's SDK drops its runtime, where the
/// sealed start and the run's waiter run, while the run is live. The boot
/// owner sees its lifeline end and retires its leaf (here 500 ms later, as a
/// jail's ordered end can); the drop never kills it before that.
#[tokio::test]
async fn a_graceful_adapter_exit_lets_the_boot_owner_retire_its_leaf() {
    if !isolated(GRACEFUL) {
        return;
    }
    tokio::time::timeout(LIMIT * 2, async {
        let f = Fixture::new();
        std::fs::create_dir(f.root.join("notes")).unwrap();
        let vms = f.manager();
        let listener = f.listener("gate");
        let gate = listener.local_addr().unwrap();
        let gate = gate.as_pathname().unwrap().to_owned();
        let mut req = f.req("graceful", None, false);
        req.seal.mounts = vec![SealMount {
            host_path: f.root.join("notes").to_str().unwrap().into(),
            guest_path: "/notes".into(),
            kind: SealMountKind::Directory,
            read_only: true,
        }];
        req.env.insert(SLOW_RETIRE.into(), "1".into());
        // The SDK's runtime: on a thread of its own, as `iii-connection`.
        let (started, ready) = tokio::sync::oneshot::channel();
        let (exit, exiting) = std::sync::mpsc::channel::<()>();
        // The SDK's connection thread has an 8 MiB stack.
        let sdk = std::thread::Builder::new().stack_size(8 << 20).spawn({
            let vms = vms.clone();
            move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                let start = vms.start_sealed_with(
                    req,
                    || Ok(SealBoundary::Jail),
                    move |ends| inert_command(ends, &gate),
                );
                let run = runtime.block_on(start).map(|r| r.run);
                let _ = started.send(run.map_err(|e| e.to_string()));
                let _ = exiting.recv();
                drop(runtime);
            }
        });
        let sdk = sdk.unwrap();
        let mut ready = ready;
        let mut peer = tokio::select! {
            run = &mut ready => panic!("the start ended before its gate: {run:?}"),
            peer = at_gate(&listener, &[]) => peer,
        };
        peer.write_u8(b'R').await.unwrap();
        ready.await.unwrap().unwrap();
        exit.send(()).unwrap();
        tokio::task::spawn_blocking(move || sdk.join().unwrap())
            .await
            .unwrap();
        let stages: Vec<_> = std::fs::read_dir(&vms.base)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .as_encoded_bytes()
                    .starts_with(b".sealed-stage-")
            })
            .map(|e| e.path())
            .collect();
        let [stage] = &stages[..] else {
            panic!("one staging folder: {stages:?}");
        };
        let boot = std::fs::read(stage.join(".sealed-boot-v1")).unwrap();
        whole_end(&serde_json::from_slice(&boot).unwrap()).await;
        let leaf = std::fs::read(stage.join(".sealed-leaf-drain-v1")).unwrap();
        assert_eq!(
            leaf[0], 1,
            "the boot owner was killed before it retired its leaf"
        );
        drop(peer);
    })
    .await
    .unwrap();
}

/// Waits until the recorded process has ended as a whole: reaped, its pid
/// another process's, or a zombie with no other thread. The fake boot owner
/// exits from a test thread: its main thread can be a zombie while the
/// exiting thread still holds the run's files.
async fn whole_end(who: &serde_json::Value) {
    let (pid, start) = (who["pid"].as_u64().unwrap(), who["start"].as_u64().unwrap());
    let deadline = tokio::time::Instant::now() + LIMIT;
    loop {
        let stat = match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Err(e)
                if e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH) =>
            {
                return;
            }
            stat => stat.unwrap(),
        };
        // `state` is field 3 and `starttime` field 22, after the last `)`.
        let (_, rest) = stat.rsplit_once(") ").unwrap();
        let fields = rest.split_whitespace().collect::<Vec<_>>();
        let threads = std::fs::read_dir(format!("/proc/{pid}/task")).map_or(0, Iterator::count);
        if fields[19].parse::<u64>().unwrap() != start || (fields[0] == "Z" && threads <= 1) {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the boot owner (pid {pid}) did not end in {LIMIT:?}: state {}, {threads} threads",
            fields[0]
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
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
