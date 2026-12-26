// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The inert child speaks the real boot protocol on its inherited endpoints. A separate
//! test-only socket holds the fake gate and can close control without exiting the child.
//! Nothing mounts, executes a workload, or connects to the network.

use super::*;
use crate::sealed::control;
use crate::wire::{SealMount, SealMountKind, WorkerSeal, scoped_auth_token};
use crate::worker_vm::mount_claims::fixture;
use std::os::fd::{FromRawFd, OwnedFd};
use tokio::io::AsyncWriteExt;
use tokio::net::{UnixListener, UnixStream};

mod folders;
mod mixed;
mod reclaim;

const TOKEN: &str = "private-fixture-project-authority";
const CHILD: &str = "worker_vm::sealed_start::tests::trusted_child";
const LIMIT: Duration = Duration::from_secs(10);

#[tokio::test]
async fn trusted_child() {
    let Some(peer) = std::env::var_os("PRIVATE_TEST_PEER") else {
        return;
    };
    let fd = |key| std::env::var(key).unwrap().parse::<i32>().unwrap();
    // SAFETY: only this test's command builder passes these two inherited, uniquely
    // owned socketpair ends; adopt them once before any further child can spawn.
    let ends = unsafe {
        handoff::Endpoints::from_boot_fds(
            OwnedFd::from_raw_fd(fd("PRIVATE_CTL")),
            OwnedFd::from_raw_fd(fd("PRIVATE_MOUNTS")),
        )
    }
    .unwrap();
    let plan = BootPlan::read_frame(tokio::io::stdin()).await.unwrap();
    // SAFETY: one exact re-exec of this inert fixture owns the inherited
    // read end. No child inherits a duplicate; do not mutate libtest's env.
    let pipe = unsafe { OwnedFd::from_raw_fd(fd(crate::daemon_exit::LIFELINE_FD_ENV)) };
    let mut life = tokio::net::unix::pipe::Receiver::from_owned_fd(pipe).unwrap();
    let mut byte = [0u8; 1];
    // Like the real boot owner, end on lifeline EOF (the manager's stop) and
    // on nothing else.
    let stopped = async move { assert_eq!(life.read(&mut byte).await.unwrap(), 0) };
    // Like the real boot owner: its workload's own end exits 0, a stop exits 1.
    let exit = |by_itself: bool| {
        if !by_itself {
            std::process::exit(1);
        }
    };
    if !plan.folders.is_empty() && plan.selected == SealBoundary::Jail {
        let withhold = plan.workload.env.contains_key(WITHHOLD)
            || std::env::var_os("PRIVATE_TEST_WITHHOLD_DRAIN").is_some();
        let refused = plan.workload.env.contains_key(REFUSAL);
        let slow = plan.workload.env.contains_key(SLOW_RETIRE);
        let scratch = plan.workload.scratch.clone();
        let run = plan.run.clone();
        let mounted = crate::cli::sealed_jail::drain::inert_completion(&scratch, &run).unwrap();
        let leaf = crate::cli::sealed_jail::drain::LeafOwner::claim(
            &std::fs::File::open(&scratch).unwrap(),
            &run,
            plan.selected,
        )
        .unwrap();
        let by_itself = tokio::select! {
            () = inert_boot(plan, ends, peer.into(), None) => true,
            () = stopped => false,
        };
        if slow {
            std::thread::sleep(Duration::from_millis(500));
        }
        leaf.finish(Ok(())).unwrap();
        // A refusal drains by the boot owner's rule: withheld stands for a
        // helper that ran; the inert launcher is reaped and retired.
        let whole = if refused {
            crate::cli::sealed_jail::drain::failed_install_whole(withhold, true, || true)
        } else {
            !withhold
        };
        if whole {
            mounted().unwrap();
        }
        return exit(by_itself);
    }
    // A VM's exact files: like the real boot owner (`sealed_vm::install`),
    // the end proof before this copy of the lanes (the view) closes.
    let proof = (plan.selected == SealBoundary::Vm && !plan.mediated_files.is_empty()).then(|| {
        Box::new(
            crate::cli::sealed_jail::drain::inert_completion(&plan.workload.scratch, &plan.run)
                .unwrap(),
        ) as Proof
    });
    let by_itself = tokio::select! {
        () = inert_boot(plan, ends, peer.into(), proof) => true,
        () = stopped => false,
    };
    exit(by_itself);
}

/// The boot owner's end proof for a VM's exact files.
type Proof = Box<dyn FnOnce() -> io::Result<()> + Send>;
/// In the request's env: the inert boot refuses as `GuestCommandLine` does,
/// after the lanes reached it and before any VMM.
const REFUSAL: &str = "INERT_GUEST_COMMAND_LINE";
/// In the request's env: a jail boot with folders never writes its drain
/// witness, so the manager's stop stays unconfirmed.
const WITHHOLD: &str = "INERT_WITHHOLD_DRAIN";
/// In the request's env: a jail boot with folders takes 500 ms from its end
/// to its leaf's retire, as a jail's ordered end can.
const SLOW_RETIRE: &str = "INERT_SLOW_RETIRE";

async fn inert_boot(
    plan: BootPlan,
    ends: handoff::Endpoints,
    peer: PathBuf,
    mut proof: Option<Proof>,
) {
    assert!(
        !String::from_utf8(serde_json::to_vec(&plan).unwrap())
            .unwrap()
            .contains(TOKEN)
    );
    assert!(std::env::var_os("III_SANDBOX_WORKER_TOKEN").is_none());
    let mut peer = UnixStream::connect(peer).await.unwrap();
    // A run with folders: hold the proxy's TreeFs stream like the view, for
    // as long as this boot runs.
    let (pins, mut view) = match handoff::receive_grants(
        ends.mounts,
        &plan.run,
        &plan.folders,
        plan.mediated_files.clone(),
        plan.selected,
    )
    .unwrap()
    {
        handoff::ReceivedGrants::Files(pins) => (pins, None),
        handoff::ReceivedGrants::Mediated(grants) => (Vec::new(), Some(grants)),
    };
    peer.write_u8(pins.len() as u8).await.unwrap();
    for pin in &pins {
        peer.write_u8(u8::from(pin.slot().read_only)).await.unwrap();
        assert_eq!(pin.slot().kind, SealMountKind::File);
        assert!(pin.file().metadata().unwrap().is_file());
    }
    // A refusal: the proof, then the lanes close, then the typed failure.
    let refused = plan.workload.env.contains_key(REFUSAL);
    if refused {
        if let Some(proof) = proof.take() {
            proof().unwrap();
        }
        drop(view.take());
    }
    ends.control.set_nonblocking(true).unwrap();
    let io = UnixStream::from_std(ends.control).unwrap();
    let run = (&plan.run).try_into().unwrap();
    let result = control::install_and_release(io, run, |journal| async move {
        if refused {
            return Err(control::StartupFailure::GuestCommandLine.into());
        }
        let installed = control::Installed {
            network_installed: true,
            mounts_installed: true,
            boundary_hardened: true,
            boundary: plan.selected,
        };
        Ok((installed, move || async move {
            peer.write_u8(b'G')
                .await
                .map_err(|_| control::Error::Disconnected)?;
            if peer.read_u8().await.ok() != Some(b'R') {
                return Err(control::StartupFailure::ReleaseUnconfirmed.into());
            }
            journal.record_refusal("fixture.invalid", 443);
            Ok(peer)
        }))
    })
    .await;
    if let Ok((released, mut peer)) = result {
        let (end, ended) = tokio::sync::oneshot::channel();
        let mut end = Some(end);
        let mut forward = std::pin::pin!(released.forward_until(async move {
            ended.await.unwrap_or(Err(control::Error::Disconnected))
        }));
        loop {
            let byte = tokio::select! {
                _ = &mut forward => None,
                b = peer.read_u8() => b.ok(),
            };
            match byte {
                // 'V': the view ends (the VMM, or the jail's view helper), while
                // the boot owner still runs, as it does before it retires its leaf.
                Some(b'V') => drop(view.take()),
                // 'P': the VMM ends (any status) and the boot owner reaps it,
                // so it writes its proof, then closes its copy of the lanes,
                // and still runs.
                Some(b'P') => {
                    proof.take().expect("an exact files proof")().unwrap();
                    drop(view.take());
                }
                // 'N': the boot owner exits non-zero after its VMM ended by
                // itself: 1 after a memory-limit kill (a signal keeps no
                // code); a workload's own code is passed on instead.
                Some(b'N') => std::process::exit(1),
                // 'E' or 'C': the workload ends by itself with code 0 or 3. The boot
                // owner sends its last page and end record, then exits with that
                // code; with no record, 1 for an exit 0.
                Some(own @ (b'E' | b'C')) => {
                    let ended = if own == b'E' {
                        if let Some(proof) = proof.take() {
                            proof().unwrap();
                        }
                        Ok(())
                    } else {
                        Err(control::Error::Ended(std::num::NonZeroU8::new(3)))
                    };
                    let _ = end.take().expect("one end").send(ended);
                    match (&mut forward).await {
                        Ok(()) => return,
                        Err(control::Error::Ended(code)) => {
                            std::process::exit(code.map_or(1, |code| code.get().into()))
                        }
                        Err(_) => break,
                    }
                }
                // 'M': the memory watchdog ends the run (P42). The boot owner
                // sends its last page and its typed end record, then exits 1.
                Some(b'M') => {
                    let over = crate::sealed::limits::MemoryOver {
                        footprint: 800 << 20,
                        limit: 768 << 20,
                    };
                    let _ = end
                        .take()
                        .expect("one end")
                        .send(Err(control::Error::MemoryOver(over)));
                    match (&mut forward).await {
                        Err(control::Error::MemoryOver(_)) => {
                            std::process::exit(control::MEMORY_OVER_EXIT.into())
                        }
                        _ => break,
                    }
                }
                _ => break,
            }
        }
    }
    // In particular control EOF is NOT positive wait: only the manager's exact-child
    // shutdown can now release the ledger, scratch and FD ownership.
    std::future::pending::<()>().await;
}

struct Fixture {
    tmp: tempfile::TempDir,
    root: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let tmp = fixture::area();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("src")).unwrap();
        for file in ["a", "b"] {
            std::fs::write(root.join(file), b"ordinary file").unwrap();
        }
        std::fs::write(root.join("src/iii.worker.yaml"), "name: fixture\nruntime:\n  base_image: docker.io/iiidev/python:latest\nscripts:\n  install: ''\n  start: 'true'\n").unwrap();
        Self { tmp, root }
    }
    fn manager(&self) -> Arc<WorkerVms> {
        Arc::new(self.vms())
    }
    /// The manager; in an `isolated` child, with that child's synthetic
    /// home, whose image cache the staging reads (round 4: never `$HOME`).
    fn vms(&self) -> WorkerVms {
        let vms = WorkerVms::new(
            self.root.join("manager"),
            Some(TOKEN.into()),
            vec![self.root.clone()],
        );
        match std::env::var_os("PRIVATE_MANAGER_CASE").and(std::env::var_os("HOME")) {
            Some(home) => vms.with_home(home.into()),
            None => vms,
        }
    }
    fn req(
        &self,
        key: &str,
        grant: Option<(&str, bool)>,
        scoped: bool,
    ) -> WorkerStartSealedRequest {
        WorkerStartSealedRequest {
            auth: if scoped {
                scoped_auth_token(TOKEN, key)
            } else {
                TOKEN.into()
            },
            state_key: key.into(),
            worker_name: "fixture".into(),
            source: WorkerSource::Local {
                host_path: self.root.join("src").to_str().unwrap().into(),
                run_override: Some("true".into()),
            },
            env: Default::default(),
            engine_url: "ws://localhost:1".into(),
            build: None,
            seal: WorkerSeal {
                seal_id: "c".repeat(32).try_into().unwrap(),
                network: vec![],
                mounts: grant
                    .into_iter()
                    .map(|(name, read_only)| SealMount {
                        host_path: self.root.join(name).to_str().unwrap().into(),
                        guest_path: "/grant".into(),
                        kind: SealMountKind::File,
                        read_only,
                    })
                    .collect(),
            },
        }
    }
    fn listener(&self, name: &str) -> UnixListener {
        UnixListener::bind(self.tmp.path().join(name)).unwrap()
    }
}

/// R7 rev 3: any host folder, read-only or writable, but only a project
/// token grants a writable one. Both refusals come before selection.
#[tokio::test]
async fn a_writable_folder_needs_project_authority_before_selection() {
    let f = Fixture::new();
    let notes = f.root.join("private-folder-label");
    std::fs::create_dir(&notes).unwrap();
    std::fs::write(notes.join("january"), b"note").unwrap();
    let vms = f.manager();
    for (scoped, read_only, authenticated) in [
        (false, true, false),
        (true, false, true),
        (true, false, false),
    ] {
        let mut req = f.req("notes", Some(("private-folder-label", read_only)), scoped);
        req.seal.mounts[0].kind = SealMountKind::Directory;
        // A writable folder beside a read-only file is still refused.
        let mut file = req.seal.mounts[0].clone();
        (file.kind, file.read_only, file.guest_path) =
            (SealMountKind::File, true, "/data/a".into());
        file.host_path = f.root.join("a").to_str().unwrap().into();
        req.seal.mounts.push(file);
        if !authenticated {
            req.auth = "not-authorized".into();
        }
        let error = vms
            .start_sealed_with(
                req,
                || panic!("backend selected before grant admission"),
                |_| panic!("boot descriptors created before grant admission"),
            )
            .await
            .unwrap_err();
        match authenticated {
            false => assert!(matches!(error, SandboxError::Unauthorized)),
            true => assert!(matches!(error, SandboxError::ScopeRefused(_)), "{error}"),
        }
        assert!(!error.to_string().contains("private-folder-label"));
        assert!(!error.to_string().contains(TOKEN));
        assert!(vms.slot(&vm_id("notes")).is_err());
        assert!(!vms.base.exists());
    }
}

fn nofile() -> libc::rlimit {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes one rlimit we own.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
        0
    );
    limit
}

/// Only a jail host refuses for groups; a VM host never does.
#[test]
fn only_a_jail_host_refuses_for_groups() {
    let blocking = || Some("the jail refuses the adapter's supplementary groups 4".into());
    assert!(jail_groups(Some(SealBoundary::Vm), blocking).is_ok());
    assert!(jail_groups(None, blocking).is_ok());
    assert!(jail_groups(Some(SealBoundary::Jail), || None).is_ok());
    let refused = jail_groups(Some(SealBoundary::Jail), blocking).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "boot failed: the jail refuses the adapter's supplementary groups 4"
    );
}

/// The jail's group rule refuses before any admission, pin or selection
/// (the jail README); without it the same start reaches admission.
#[tokio::test]
async fn blocking_groups_refuse_a_jail_start_before_any_admission() {
    if !isolated("blocking_groups_refuse_a_jail_start_before_any_admission") {
        return;
    }
    use crate::cli::sealed_jail::groups::TEST_GROUPS;
    use crate::sealed::start_failure::StartCode;
    *TEST_HOST.lock().unwrap() = Some(SealBoundary::Jail);
    let mut low = nofile();
    low.rlim_cur = low.rlim_max.min(512);
    // SAFETY: setrlimit reads one rlimit we own; this process runs one test.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &low) }, 0);
    let f = Fixture::new();
    let vms = f.manager();
    // Admission raises the limit, then refuses this missing folder.
    let mut req = f.req("groups", Some(("missing-folder", false)), false);
    req.seal.mounts[0].kind = SealMountKind::Directory;
    *TEST_GROUPS.lock().unwrap() = Some(vec![4_242_424]);
    let (process, refused) = vms.tracked_start(
        req.clone(),
        || panic!("selected before the group check"),
        |_| panic!("boot descriptors created before the group check"),
    );
    let refused = refused.await.unwrap_err();
    assert!(
        matches!(&refused, SandboxError::BootFailed(m)
            if m.starts_with("the jail refuses the adapter's supplementary groups 4242424; ")),
        "{refused}"
    );
    assert_eq!(process.start_hint(), StartCode::BoundarySelection);
    assert_eq!(nofile().rlim_cur, low.rlim_cur, "no descriptor reserved");
    assert!(vms.slot(&vm_id("groups")).is_err());
    *TEST_GROUPS.lock().unwrap() = None;
    let admitted = vms
        .start_sealed_with(
            req,
            || Ok(SealBoundary::Jail),
            |_| panic!("boot descriptors created for a refused folder"),
        )
        .await
        .unwrap_err();
    assert!(
        admitted
            .to_string()
            .contains("missing-folder does not exist"),
        "{admitted}"
    );
    assert!(nofile().rlim_cur > low.rlim_cur || low.rlim_cur == low.rlim_max);
}

// Never use the operator's image cache. Each scenario re-execs itself once, with an
// empty home and one synthetic EROFS lower. The real staging code snapshots the source
// and looks up this artifact; only platform selection and the boot executable are fakes.
fn isolated(name: &str) -> bool {
    if std::env::var("PRIVATE_MANAGER_CASE").as_deref() == Ok(name) {
        // Only this exact case runs in the fresh child; never change libtest's shared umask.
        nix::sys::stat::umask(nix::sys::stat::Mode::from_bits_truncate(0o077));
        return true;
    }
    let home = fixture::area();
    let cache = home.path().join(".iii/cache");
    let slug = oci::rootfs_slug_for_image("docker.io/iiidev/python:latest");
    fixture::directory(cache.join(&slug));
    std::fs::write(
        cache.join(format!("{slug}.digest")),
        format!("sha256:{}\n", "a".repeat(64)),
    )
    .unwrap();
    crate::cli::erofs::write_erofs(
        &crate::cli::erofs::tree::FileTree::new(),
        &cache.join(format!("{slug}.erofs")),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    for suffix in ["digest", "erofs"] {
        std::fs::set_permissions(
            cache.join(format!("{slug}.{suffix}")),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .env_clear()
        .env("HOME", home.path())
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_DATA_HOME", home.path().join("data"))
        .env("PRIVATE_MANAGER_CASE", name)
        .args([
            "--exact",
            &format!("{}::{name}", module_path!().split_once("::").unwrap().1),
            "--nocapture",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

fn launch(
    vms: &Arc<WorkerVms>,
    req: &WorkerStartSealedRequest,
    peer: &UnixListener,
) -> tokio::task::JoinHandle<Result<WorkerStartSealedResponse, SandboxError>> {
    launch_on(vms, req, peer, SealBoundary::Jail)
}

fn launch_on(
    vms: &Arc<WorkerVms>,
    req: &WorkerStartSealedRequest,
    peer: &UnixListener,
    boundary: SealBoundary,
) -> tokio::task::JoinHandle<Result<WorkerStartSealedResponse, SandboxError>> {
    let (vms, req, peer) = (
        vms.clone(),
        req.clone(),
        peer.local_addr().unwrap().as_pathname().unwrap().to_owned(),
    );
    tokio::spawn(async move {
        vms.start_sealed_with(
            req,
            move || Ok(boundary),
            move |ends| inert_command(ends, &peer),
        )
        .await
    })
}

fn inert_command(ends: handoff::BootEndpoints, peer: &Path) -> io::Result<Command> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.env_clear()
        .args(["--exact", CHILD])
        .env("PRIVATE_TEST_PEER", peer);
    let (c, m) = ends.attach_to_boot(&mut cmd)?;
    cmd.env("PRIVATE_CTL", c.to_string())
        .env("PRIVATE_MOUNTS", m.to_string());
    Ok(cmd)
}

async fn at_gate(listener: &UnixListener, modes: &[u8]) -> UnixStream {
    let (mut peer, _) = listener.accept().await.unwrap();
    assert_eq!(peer.read_u8().await.unwrap() as usize, modes.len());
    for mode in modes {
        assert_eq!(peer.read_u8().await.unwrap(), *mode);
    }
    assert_eq!(peer.read_u8().await.unwrap(), b'G');
    peer
}
// A completed start cannot subsequently connect. Report only the stable category, not
// the request, filesystem labels, or arbitrary backend error text.
async fn gate_while<T, E, K: std::fmt::Debug>(
    listener: &UnixListener,
    modes: &[u8],
    task: &mut tokio::task::JoinHandle<Result<T, E>>,
    category: impl FnOnce(&E) -> K,
) -> UnixStream {
    tokio::select! {
        result = task => match result {
            Ok(Err(e)) => panic!("inert start failed before gate: {:?}", category(&e)),
            Ok(Ok(_)) => panic!("inert start returned success before gate"),
            Err(e) => panic!("inert start task ended before gate (panic: {})", e.is_panic()),
        },
        peer = at_gate(listener, modes) => peer,
    }
}

fn query(req: &WorkerStartSealedRequest, run: &SealRun) -> WorkerSealEventsRequest {
    WorkerSealEventsRequest {
        auth: req.auth.clone(),
        state_key: req.state_key.clone(),
        run: run.clone(),
        after: 0,
    }
}
async fn stop(vms: &WorkerVms, run: &SealRun) {
    vms.stop(WorkerStopRequest {
        auth: TOKEN.into(),
        vm_id: run.vm_id.clone(),
        instance: run.instance.get(),
        grace_ms: 0,
    })
    .await
    .unwrap();
}

/// Rev 3.4, the managed route (no provisioned placement, like `from_env`):
/// exact files, read-only or read-write, are admitted by the host folder
/// rules on both boundaries and reach the boot child; a scoped token never
/// gets a writable one. Then one mixed run: two folders and two files.
#[tokio::test]
async fn exact_files_on_the_managed_route_reach_the_boot_child() {
    use std::sync::atomic::AtomicUsize;
    if !isolated("exact_files_on_the_managed_route_reach_the_boot_child") {
        return;
    }
    let f = Fixture::new();
    let vms = f.manager();
    assert!(!vms.has_exact_project());
    let start = |req: WorkerStartSealedRequest, boundary: SealBoundary| {
        let (selected, reached) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (s, r) = (selected.clone(), reached.clone());
        let vms = vms.clone();
        async move {
            let error = vms
                .start_sealed_with(
                    req,
                    move || {
                        s.fetch_add(1, Ordering::SeqCst);
                        Ok(boundary)
                    },
                    move |_| {
                        r.fetch_add(1, Ordering::SeqCst);
                        Err(io::Error::other("no boot child in this test"))
                    },
                )
                .await
                .unwrap_err();
            (
                error,
                selected.load(Ordering::SeqCst),
                reached.load(Ordering::SeqCst),
            )
        }
    };
    let cases = [(true, false), (true, true), (false, false), (false, true)];
    for (i, boundary) in [SealBoundary::Vm, SealBoundary::Jail]
        .into_iter()
        .enumerate()
    {
        for (j, (read_only, scoped)) in cases.into_iter().enumerate() {
            let key = format!("files{i}{j}");
            let req = f.req(&key, Some(("a", read_only)), scoped);
            let (error, selected, reached) = start(req, boundary).await;
            if scoped && !read_only {
                assert!(matches!(error, SandboxError::ScopeRefused(_)), "{error}");
                assert_eq!((selected, reached), (0, 0));
            } else {
                assert_eq!((selected, reached), (1, 1), "{error}");
            }
            assert!(vms.slot(&vm_id(&key)).is_err());
        }
    }
    // A mixed run: a read-only and a writable folder, a read-only and a
    // writable file.
    for dir in ["notes", "drafts"] {
        std::fs::create_dir(f.root.join(dir)).unwrap();
    }
    let mut req = f.req("mixed", None, false);
    for (i, (name, kind, read_only)) in [
        ("notes", SealMountKind::Directory, true),
        ("drafts", SealMountKind::Directory, false),
        ("a", SealMountKind::File, true),
        ("b", SealMountKind::File, false),
    ]
    .into_iter()
    .enumerate()
    {
        req.seal.mounts.push(SealMount {
            host_path: f.root.join(name).to_str().unwrap().into(),
            guest_path: format!("/data/{i}"),
            kind,
            read_only,
        });
    }
    let (error, selected, reached) = start(req, SealBoundary::Vm).await;
    assert_eq!((selected, reached), (1, 1), "{error}");
    // Rev 3.4: a writable folder must not hold an exact file of the run; a
    // read-only one may.
    std::fs::write(f.root.join("drafts/c"), b"c").unwrap();
    std::fs::write(f.root.join("notes/c"), b"c").unwrap();
    for (key, outer, read_only) in [("nested-rw", "drafts", false), ("nested-ro", "notes", true)] {
        let mut req = f.req(key, None, false);
        for (i, (name, kind, read_only)) in [
            (outer.to_string(), SealMountKind::Directory, read_only),
            (format!("{outer}/c"), SealMountKind::File, true),
        ]
        .into_iter()
        .enumerate()
        {
            req.seal.mounts.push(SealMount {
                host_path: f.root.join(name).to_str().unwrap().into(),
                guest_path: format!("/data/{i}"),
                kind,
                read_only,
            });
        }
        let (error, selected, reached) = start(req, SealBoundary::Jail).await;
        if read_only {
            assert_eq!((selected, reached), (1, 1), "{error}");
        } else {
            assert!(
                error
                    .to_string()
                    .contains("a writable folder must not contain another grant"),
                "{error}"
            );
            assert_eq!((selected, reached), (1, 0));
        }
    }
}

/// The host changes a file after its pin and before the locks: a file with a
/// write grant that lost its name refuses the start and is named. SQLite
/// deletes its journal at a commit; the guest would undo that commit from it.
#[tokio::test]
async fn a_writable_exact_file_that_lost_its_name_refuses_the_start() {
    use tokio::sync::oneshot;
    if !isolated("a_writable_exact_file_that_lost_its_name_refuses_the_start") {
        return;
    }
    const NO_CHILD: &str = "no boot child in this test";
    let f = Fixture::new();
    let vms = f.manager();
    let names = ["orders.db", "orders.db-journal", "notes"];
    let path = |name: &str| f.root.join(name);
    let delete = |name: &str| std::fs::remove_file(path(name)).unwrap();
    let replace = |name: &str| {
        std::fs::write(path("new"), b"another file").unwrap();
        std::fs::rename(path("new"), path(name)).unwrap();
    };
    let write = |name: &str| std::fs::write(path(name), b"in place").unwrap();
    type Change<'a> = &'a dyn Fn(&str);
    let cases: [(Change, bool, bool); 5] = [
        (&delete, false, true),
        (&replace, false, true),
        (&write, false, false),
        (&delete, true, false),
        (&replace, true, false),
    ];
    let mut n = 0;
    for boundary in [SealBoundary::Vm, SealBoundary::Jail] {
        for (case, (change, read_only, refused)) in cases.into_iter().enumerate() {
            for name in names {
                std::fs::write(path("orders.db"), b"SQLite format 3\0 and pages").unwrap();
                std::fs::write(path("orders.db-journal"), b"").unwrap();
                std::fs::write(path("notes"), b"not a database").unwrap();
                n += 1;
                let mut req = f.req(&format!("change{n}"), None, false);
                req.seal.mounts = names
                    .map(|name| SealMount {
                        host_path: path(name).to_str().unwrap().into(),
                        guest_path: format!("/data/{name}"),
                        kind: SealMountKind::File,
                        read_only,
                    })
                    .into();
                let (entered, staging) = oneshot::channel();
                let (finish, resume) = oneshot::channel();
                let (process, start) = vms.tracked_start(
                    req,
                    move || Ok(boundary),
                    |_| Err(io::Error::other(NO_CHILD)),
                );
                *process.staging_gate.lock().unwrap() = Some((entered, resume));
                staging.await.unwrap();
                change(name);
                finish.send(()).unwrap();
                let error = start.await.unwrap_err();
                let text = error.to_string();
                if refused {
                    assert!(matches!(error, SandboxError::SourceRejected(_)), "{text}");
                    let named = format!("exact file {} was deleted", path(name).display());
                    assert!(text.contains(&named), "{case} {name}: {text}");
                } else {
                    assert!(text.contains(NO_CHILD), "{case} {name}: {text}");
                }
            }
        }
    }
}

/// The jail's gate: any set of regular files, in either mode (Linux only),
/// and never a directory (the file-grant check refuses those first).
#[test]
fn the_jail_mediates_regular_files_in_either_mode_only() {
    let grant = |kind, read_only| SealMount {
        host_path: "/h".into(),
        guest_path: "/g".into(),
        kind,
        read_only,
    };
    let file = |ro| grant(SealMountKind::File, ro);
    let linux = cfg!(target_os = "linux");
    assert_eq!(super::jail_mediates(&[file(true), file(false)]), linux);
    assert_eq!(super::jail_mediates(&[file(false)]), linux);
    for set in [
        vec![grant(SealMountKind::Directory, true)],
        vec![file(false), grant(SealMountKind::Directory, true)],
    ] {
        assert!(!super::jail_mediates(&set));
    }
}

#[test]
fn the_jail_refusal_of_exact_files_is_the_managers_s305() {
    use crate::sandbox_daemon::errors::SandboxErrorCode;
    use crate::sealed::{control, supervisor};
    let failure = |f| supervisor::Error::Control(control::Error::Startup(f));
    let refused = start_error(failure(control::StartupFailure::ExactFilesNeedVm), &[]);
    assert!(
        matches!(&refused, SandboxError::BoundaryUnavailable(r) if r == EXACT_FILES_NEED_VM),
        "{refused}"
    );
    assert_eq!(refused.code(), SandboxErrorCode::S305);
    let other = start_error(failure(control::StartupFailure::JailUnsupported), &[]);
    assert!(matches!(other, SandboxError::BootFailed(_)), "{other}");
}

/// The boot owner starts with a cleared environment: only the dev key the
/// daemon signs with reaches it, so a dev adapter self-signs the VMM as it
/// does the jail (whose children inherit the environment).
#[test]
fn the_boot_owner_gets_only_the_dev_key() {
    #[cfg(target_os = "linux")]
    crate::sealed::door::set_test_readiness(
        iii_door::Role::Vmm,
        Some(crate::sealed::door::DoorReadiness::NotNeeded),
    );
    let envs = |dev_key| {
        let (_, ends) = handoff::private_pair().unwrap();
        let cmd = boot_command_with(ends, dev_key).unwrap();
        assert!(format!("{:?}", cmd.as_std()).starts_with("env -i "));
        cmd.as_std()
            .get_envs()
            .map(|(k, v)| (k.to_owned(), v.map(ToOwned::to_owned)))
            .collect::<Vec<_>>()
    };
    let key = "III_DEV_SIGNING_KEY";
    assert_eq!(
        envs(Some((key, "/home/u/key".into()))),
        [(key.into(), Some("/home/u/key".into()))]
    );
    assert_eq!(envs(None), []);
    #[cfg(target_os = "linux")]
    crate::sealed::door::set_test_readiness(iii_door::Role::Vmm, None);
}

/// Every failed start forgets the jail's cached probe (and the door's
/// readiness), so the next `adapter::info` sees a door that now refuses.
#[test]
fn a_failed_start_forgets_the_jail_probe() {
    use crate::sandbox_daemon::jail::PROBE_FORGOTTEN;
    use crate::sealed::{control, supervisor};
    let forgotten = || PROBE_FORGOTTEN.with(std::cell::Cell::get);
    for failure in [
        control::StartupFailure::JailUnsupported,
        control::StartupFailure::ExactFilesNeedVm,
        control::StartupFailure::RootStep(control::RootStepReason::Absent),
    ] {
        let before = forgotten();
        let _ = start_error(
            supervisor::Error::Control(control::Error::Startup(failure)),
            &[],
        );
        assert_eq!(forgotten(), before + 1, "{failure:?}");
    }
}

/// The boot owner sends only the place of the destination: the text has the
/// host of the request, and the reason.
#[test]
fn a_refused_destination_names_its_host_and_reason() {
    use crate::sandbox_daemon::errors::SandboxErrorCode;
    use crate::sealed::{control, supervisor};
    use iii_network::seal::DestinationFault;
    let network: Vec<crate::wire::SealDestination> = serde_json::from_value(serde_json::json!([
        { "host": "a.test", "port": 80 }, { "host": "b.test", "port": 443 }
    ]))
    .unwrap();
    let text = |index, fault| {
        let failure = control::StartupFailure::Destination { index, fault };
        let e = supervisor::Error::Control(control::Error::Startup(failure));
        let refused = start_error(e, &network);
        assert_eq!(refused.code(), SandboxErrorCode::S300);
        refused.to_string()
    };
    for (fault, why) in [
        (DestinationFault::Temporary, "temporary failure"),
        (DestinationFault::Resolver, "resolver failed"),
        (DestinationFault::Timeout, "did not answer in time"),
        (DestinationFault::Loopback, "loopback address"),
        (DestinationFault::NotUnicast, "not a unicast address"),
        (DestinationFault::OnlyIpv6, "only IPv6"),
    ] {
        let text = text(1, fault);
        assert!(text.contains(" b.test: ") && text.contains(why), "{text}");
        assert!(!text.contains("a.test"), "{text}");
    }
    // A place that the request does not have still gives the reason.
    assert!(text(2, DestinationFault::Loopback).contains("destination 2 refused: its address is"));
}

/// A group drop that failed at launch is S300 with the preflight's text.
#[test]
fn a_failed_group_drop_is_the_preflights_s300() {
    use crate::cli::sealed_jail::groups::{DROP_REMEDY, REMEDY};
    use crate::sandbox_daemon::errors::SandboxErrorCode;
    use crate::sealed::{control, supervisor};
    let failed = start_error(
        supervisor::Error::Control(control::Error::Startup(control::StartupFailure::GroupsDrop)),
        &[],
    );
    assert_eq!(failed.code(), SandboxErrorCode::S300);
    assert!(
        matches!(&failed, SandboxError::BootFailed(m)
            if m.starts_with("the jail ") && m.ends_with(&format!("{REMEDY}; {DROP_REMEDY}"))),
        "{failed}"
    );
}

#[tokio::test]
async fn reserved_boot_to_notices_and_one_start_per_key() {
    if !isolated("reserved_boot_to_notices_and_one_start_per_key") {
        return;
    }
    tokio::time::timeout(LIMIT, async {
        let f = Fixture::new();
        let vms = f.manager();
        let mut notices = vms.subscribe_seal_breaches();
        let listener = f.listener("gate");
        let mut live = Vec::new();
        for (key, scoped) in [("project", false), ("scoped", true)] {
            let req = f.req(key, None, scoped);
            let mut start = launch(&vms, &req, &listener);
            let mut peer = gate_while(&listener, &[], &mut start, SandboxError::code).await;
            let id = vm_id(key);
            let instance = vms.slot(&id).unwrap().instance().try_into().unwrap();
            let run = SealRun {
                vm_id: id,
                instance,
                seal_id: req.seal.seal_id.clone(),
            };
            assert!(!start.is_finished());
            assert!(matches!(
                vms.slot(&run.vm_id).unwrap().status(&run.vm_id).state,
                State::Preparing
            ));
            assert!(vms.seal_events(query(&req, &run)).await.is_err());
            assert!(launch(&vms, &req, &listener).await.unwrap().is_err());
            assert!(
                launch(&f.manager(), &req, &listener)
                    .await
                    .unwrap()
                    .is_err()
            );
            peer.write_u8(b'R').await.unwrap();
            let receipt = start.await.unwrap().unwrap();
            assert_eq!(receipt.run, run);
            assert_eq!(receipt.boundary, SealBoundary::Jail);
            assert_eq!(notices.recv().await.unwrap().run, run);
            let page = vms.seal_events(query(&req, &run)).await.unwrap();
            assert_eq!(page.events.len(), 1);
            assert_eq!(page.events[0].host.as_str(), "fixture.invalid");
            let mut wrong = query(&req, &run);
            wrong.state_key = "different".into();
            assert!(vms.seal_events(wrong).await.is_err());
            live.push((peer, run));
        }
        for (_peer, run) in live {
            stop(&vms, &run).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn failure_and_cancellation_reap_before_reuse_and_replay_is_rejected() {
    if !isolated("failure_and_cancellation_reap_before_reuse_and_replay_is_rejected") {
        return;
    }
    tokio::time::timeout(Duration::from_secs(20), async {
        let f = Fixture::new();
        let vms = f.manager();
        let listener = f.listener("gate");
        let req = f.req("k", None, true);
        let mut failed = launch(&vms, &req, &listener);
        let mut peer = gate_while(&listener, &[], &mut failed, SandboxError::code).await;
        peer.write_u8(b'F').await.unwrap();
        let error = failed.await.unwrap().unwrap_err();
        assert!(
            matches!(error, SandboxError::BootFailed(ref reason)
            if reason == &control::StartupFailure::ReleaseUnconfirmed.to_string()),
            "{error}"
        );
        let mut cancelled = launch(&vms, &req, &listener);
        let _pending = gate_while(&listener, &[], &mut cancelled, SandboxError::code).await;
        let vm = booted("k", vms.slot(&vm_id("k")).unwrap()).unwrap();
        let mut ended = vm.ended.subscribe();
        cancelled.abort();
        assert!(cancelled.await.unwrap_err().is_cancelled());
        ended.wait_for(Option::is_some).await.unwrap();
        let mut started = launch(&vms, &req, &listener);
        let mut peer = gate_while(&listener, &[], &mut started, SandboxError::code).await;
        peer.write_u8(b'R').await.unwrap();
        let old = started.await.unwrap().unwrap().run;
        let vm = booted("k", vms.slot(&old.vm_id).unwrap()).unwrap();
        let mut ended = vm.ended.subscribe();
        // Control loss after release, while the inert child itself stays alive.
        peer.write_u8(b'X').await.unwrap();
        ended.wait_for(Option::is_some).await.unwrap();
        assert!(vms.seal_events(query(&req, &old)).await.is_err());
        assert!(!std::fs::read_dir(&vms.base).unwrap().flatten().any(|e| {
            e.file_name()
                .as_encoded_bytes()
                .starts_with(b".sealed-stage-")
        }));
        vms.destroy(WorkerDestroyRequest {
            auth: TOKEN.into(),
            state_key: "k".into(),
            prune: true,
        })
        .unwrap();
        drop(vms);
        let restarted = f.manager();
        assert!(restarted.seal_events(query(&req, &old)).await.is_err());
        let mut started = launch(&restarted, &req, &listener);
        let mut peer = gate_while(&listener, &[], &mut started, SandboxError::code).await;
        peer.write_u8(b'R').await.unwrap();
        let new = started.await.unwrap().unwrap().run;
        assert!(new.instance > old.instance);
        assert_eq!(new.seal_id, old.seal_id);
        assert!(restarted.seal_events(query(&req, &old)).await.is_err());
        stop(&restarted, &new).await;
        let ended_vm = booted("k", restarted.slot(&new.vm_id).unwrap()).unwrap();
        assert!(ended_vm.console.lock().unwrap().file.is_none());
        let ordinary = restarted
            .launch("k", Command::new("/bin/true"), Vec::new(), None, false)
            .unwrap();
        let not_a_seal = SealRun {
            instance: ordinary.instance.try_into().unwrap(),
            ..new
        };
        assert!(
            restarted
                .seal_events(query(&req, &not_a_seal))
                .await
                .is_err()
        );
        stop(&restarted, &not_a_seal).await;
    })
    .await
    .unwrap();
}

/// The supervisor read the run's one refusal (a hint, after its ingest).
async fn received(notices: &mut tokio::sync::broadcast::Receiver<WorkerSealBreach>, run: &SealRun) {
    while notices.recv().await.unwrap().run != *run {}
}

/// After the confirmed reap of a stop, the run's final page: every event read
/// to EOF, under the same authorization as a live page. A run that ended by
/// itself in order has one too: its code, 0 too, after the boot owner's end
/// record of it. A lost control stream, or a code without that record, has
/// none.
#[tokio::test]
async fn seal_events_after_reap_answers_the_final_page() {
    if !isolated("seal_events_after_reap_answers_the_final_page") {
        return;
    }
    tokio::time::timeout(LIMIT, async {
        let f = Fixture::new();
        let vms = f.manager();
        let listener = f.listener("gate");
        let mut notices = vms.subscribe_seal_breaches();
        for (key, end) in [
            ("stopped", None),
            ("exited", Some(b'E')),
            ("crashed", Some(b'C')),
            ("unrecorded", Some(b'N')),
            ("lost", Some(b'X')),
        ] {
            let req = f.req(key, None, false);
            let mut start = launch(&vms, &req, &listener);
            let mut peer = gate_while(&listener, &[], &mut start, SandboxError::code).await;
            peer.write_u8(b'R').await.unwrap();
            let run = start.await.unwrap().unwrap().run;
            let vm = booted(key, vms.slot(&run.vm_id).unwrap()).unwrap();
            received(&mut notices, &run).await;
            let live = vms.seal_events(query(&req, &run)).await.unwrap();
            assert_eq!((live.events.len(), live.next), (1, 1), "{key}");
            match end {
                None => stop(&vms, &run).await,
                Some(byte) => {
                    // A poll that lands after the run's own end and before its
                    // reap waits for the reap; it never reads as a lost run.
                    let process = vm.sealed.as_ref().unwrap();
                    peer.write_u8(byte).await.unwrap();
                    while process.live().is_ok() {
                        tokio::task::yield_now().await;
                    }
                }
            }
            let page = vms.seal_events(query(&req, &run)).await;
            assert!(
                vm.ended.borrow().is_some(),
                "{key}: answered before the reap"
            );
            let code = vm.ended.borrow().and_then(|e| e.exit_code);
            if matches!(key, "lost" | "unrecorded") {
                assert!(page.is_err(), "{key}");
                continue;
            }
            if key == "crashed" {
                assert_eq!(code, Some(3), "{key}: the workload's own code");
            }
            let page = page.unwrap_or_else(|e| panic!("{key}: {e}"));
            assert_eq!(
                (page.events.len(), page.next, page.dropped),
                (1, 1, 0),
                "{key}"
            );
            assert_eq!(page.events[0].host.as_str(), "fixture.invalid");
            let mut tail = query(&req, &run);
            tail.after = page.next;
            let tail = vms.seal_events(tail).await.unwrap();
            assert!(tail.events.is_empty() && tail.next == 1);
            let mut scoped = query(&req, &run);
            scoped.auth = scoped_auth_token(TOKEN, key);
            assert!(vms.seal_events(scoped).await.is_ok());
            let mut wrong = query(&req, &run);
            wrong.auth = scoped_auth_token(TOKEN, "other");
            assert!(vms.seal_events(wrong).await.is_err());
        }
    })
    .await
    .unwrap();
}

/// Smoke case a41: the memory watchdog's end reaches `worker::status` as a
/// typed end reason, not only as the boot owner's exit code 1. Its final page
/// stays. A run that ends by itself in another way has none.
#[tokio::test]
async fn a_memory_watchdog_end_is_a_typed_end_reason() {
    if !isolated("a_memory_watchdog_end_is_a_typed_end_reason") {
        return;
    }
    tokio::time::timeout(LIMIT, async {
        let f = Fixture::new();
        let vms = f.manager();
        let listener = f.listener("gate");
        let mut notices = vms.subscribe_seal_breaches();
        for (key, byte) in [("watched", b'M'), ("crashed", b'C')] {
            let req = f.req(key, None, false);
            let mut start = launch(&vms, &req, &listener);
            let mut peer = gate_while(&listener, &[], &mut start, SandboxError::code).await;
            peer.write_u8(b'R').await.unwrap();
            let run = start.await.unwrap().unwrap().run;
            let vm = booted(key, vms.slot(&run.vm_id).unwrap()).unwrap();
            received(&mut notices, &run).await;
            peer.write_u8(byte).await.unwrap();
            vm.ended
                .subscribe()
                .wait_for(Option::is_some)
                .await
                .unwrap();
            // The status as Compose reads it, the first time it sees the end.
            let status =
                serde_json::to_value(vms.slot(&run.vm_id).unwrap().status(&run.vm_id)).unwrap();
            assert_eq!(status["state"], "exited", "{key}: {status}");
            if key == "crashed" {
                assert_eq!(status["exit_code"], 3, "{key}");
                assert!(status.get("end_reason").is_none(), "{key}: {status}");
                continue;
            }
            assert_eq!(status["exit_code"], 1, "{key}");
            assert_eq!(
                status["end_reason"]["code"], "FX_SEAL_MEMORY_LIMIT",
                "{key}: {status}"
            );
            let text = status["end_reason"]["message"].as_str().unwrap_or_default();
            assert!(
                text.starts_with(
                    "the sealed VM used 800 MiB of host memory, over its limit of 768 MiB"
                ),
                "{key}: {text}"
            );
            let page = vms.seal_events(query(&req, &run)).await.unwrap();
            assert_eq!((page.events.len(), page.next), (1, 1), "{key}");
        }
    })
    .await
    .unwrap();
}

/// A live fake folder proxy of this process (a zombie has no command line).
fn proxy_running() -> bool {
    let me = std::process::id().to_string();
    std::fs::read_dir("/proc").unwrap().flatten().any(|entry| {
        let path = entry.path();
        let parent = std::fs::read_to_string(path.join("stat"))
            .ok()
            .and_then(|stat| {
                let (_, rest) = stat.rsplit_once(") ")?;
                rest.split(' ').nth(1).map(str::to_owned)
            });
        parent.as_deref() == Some(me.as_str())
            && std::fs::read(path.join("cmdline"))
                .is_ok_and(|c| String::from_utf8_lossy(&c).contains("fake_proxy_served"))
    })
}

/// Rev 3.3: a run with folders ends in order, by itself or by a stop, on
/// the VM and the jail. The view closes the stream, the proxy exits 0: no
/// provider loss, so the run keeps its final page and its receipt.
#[tokio::test]
async fn a_run_with_folders_keeps_its_final_page() {
    if !isolated("a_run_with_folders_keeps_its_final_page") {
        return;
    }
    tokio::time::timeout(LIMIT, async {
        let f = Fixture::new();
        for dir in ["notes", "drafts"] {
            std::fs::create_dir(f.root.join(dir)).unwrap();
        }
        let vms = f.manager();
        let listener = f.listener("gate");
        let mut notices = vms.subscribe_seal_breaches();
        for boundary in [SealBoundary::Vm, SealBoundary::Jail] {
            for by_itself in [false, true] {
                let key = format!("{boundary:?}-{by_itself}").to_lowercase();
                let mut req = f.req(&key, None, false);
                req.seal.mounts = [(true, "notes"), (false, "drafts")]
                    .into_iter()
                    .map(|(read_only, dir)| SealMount {
                        host_path: f.root.join(dir).to_str().unwrap().into(),
                        guest_path: format!("/{dir}"),
                        kind: SealMountKind::Directory,
                        read_only,
                    })
                    .collect();
                let mut start = launch_on(&vms, &req, &listener, boundary);
                let mut peer = gate_while(&listener, &[], &mut start, SandboxError::code).await;
                peer.write_u8(b'R').await.unwrap();
                let run = start.await.unwrap().unwrap().run;
                let vm = booted(&key, vms.slot(&run.vm_id).unwrap()).unwrap();
                let process = vm.sealed.as_ref().unwrap();
                received(&mut notices, &run).await;
                if by_itself {
                    // The view ends first; the proxy exits 0 in a live run.
                    peer.write_u8(b'V').await.unwrap();
                    while proxy_running() {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                    assert!(process.live().is_ok(), "{key}: the proxy's end was a loss");
                    peer.write_u8(b'E').await.unwrap();
                    while process.live().is_ok() {
                        tokio::task::yield_now().await;
                    }
                } else {
                    stop(&vms, &run).await;
                }
                let page = vms
                    .seal_events(query(&req, &run))
                    .await
                    .unwrap_or_else(|e| panic!("{key}: {e}"));
                assert_eq!((page.events.len(), page.next), (1, 1), "{key}");
                assert!(vm.ended.borrow().is_some(), "{key}");
                assert!(process.wait().await.is_ok(), "{key}: a provider loss");
            }
        }
    })
    .await
    .unwrap();
}

/// A service thread of an exact-file owner in this process.
fn exact_owner_running() -> bool {
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .flatten()
        .any(|task| {
            std::fs::read_to_string(task.path().join("comm"))
                .is_ok_and(|comm| comm.trim_end() == "sealed-exact-fi")
        })
}

/// A VM run with a read-only and a writable exact file.
fn exact_req(f: &Fixture, key: &str) -> WorkerStartSealedRequest {
    let mut req = f.req(key, None, false);
    req.seal.mounts = [("a", true), ("b", false)]
        .into_iter()
        .map(|(name, read_only)| SealMount {
            host_path: f.root.join(name).to_str().unwrap().into(),
            guest_path: format!("/data/{name}"),
            kind: SealMountKind::File,
            read_only,
        })
        .collect();
    req
}

/// A VM run with exact files ends in order, by itself or by a stop. The
/// boot owner writes its end proof before its copy of the lanes closes, so
/// the lanes' end is no provider loss: the run keeps its final page.
#[tokio::test]
async fn a_vm_run_with_exact_files_keeps_its_final_page() {
    if !isolated("a_vm_run_with_exact_files_keeps_its_final_page") {
        return;
    }
    tokio::time::timeout(LIMIT, async {
        let f = Fixture::new();
        let vms = f.manager();
        let listener = f.listener("gate");
        let mut notices = vms.subscribe_seal_breaches();
        for by_itself in [false, true] {
            let key = format!("files-{by_itself}");
            let req = exact_req(&f, &key);
            let mut start = launch_on(&vms, &req, &listener, SealBoundary::Vm);
            let mut peer = gate_while(&listener, &[], &mut start, SandboxError::code).await;
            peer.write_u8(b'R').await.unwrap();
            let run = start.await.unwrap().unwrap().run;
            let vm = booted(&key, vms.slot(&run.vm_id).unwrap()).unwrap();
            let process = vm.sealed.as_ref().unwrap();
            received(&mut notices, &run).await;
            assert!(process.live().is_ok(), "{key}");
            if by_itself {
                // As on the VM: the lanes end first, then the boot owner.
                peer.write_u8(b'P').await.unwrap();
                while exact_owner_running() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                assert!(process.live().is_ok(), "{key}: the lanes' end was a loss");
                peer.write_u8(b'E').await.unwrap();
                while process.live().is_ok() {
                    tokio::task::yield_now().await;
                }
            } else {
                stop(&vms, &run).await;
            }
            let page = vms
                .seal_events(query(&req, &run))
                .await
                .unwrap_or_else(|e| panic!("{key}: {e}"));
            assert_eq!((page.events.len(), page.next), (1, 1), "{key}");
            assert!(vm.ended.borrow().is_some(), "{key}");
            assert!(process.wait().await.is_ok(), "{key}: a provider loss");
        }
    })
    .await
    .unwrap();
}

/// A refusal before the VMM (the guest command line) with exact files keeps
/// its typed reason: the boot owner's proof comes before the lanes close, so
/// the start never reads as a lifeline loss.
#[tokio::test]
async fn a_guest_command_line_refusal_with_exact_files_keeps_its_reason() {
    if !isolated("a_guest_command_line_refusal_with_exact_files_keeps_its_reason") {
        return;
    }
    tokio::time::timeout(LIMIT, async {
        let f = Fixture::new();
        let vms = f.manager();
        let listener = f.listener("gate");
        for round in 0..4 {
            let mut req = exact_req(&f, &format!("refused{round}"));
            req.env.insert(REFUSAL.into(), "1".into());
            let mut start = launch_on(&vms, &req, &listener, SealBoundary::Vm);
            let mut peer = tokio::select! {
                result = &mut start => panic!("start ended before the boot: {:?}", result.map(|r| r.map(|_| ()))),
                peer = listener.accept() => peer.unwrap().0,
            };
            // Mediated: no raw pins reach the boot.
            assert_eq!(peer.read_u8().await.unwrap(), 0);
            let error = start.await.unwrap().unwrap_err();
            assert!(
                matches!(&error, SandboxError::BoundaryUnavailable(r)
                    if r == crate::sealed::control::GUEST_COMMAND_LINE),
                "round {round}: {error}"
            );
        }
    })
    .await
    .unwrap();
}

/// C4 (try-9): a jail boot with a folder fails, then its drain is
/// unconfirmed. The start reports the boot's refusal first, with its code
/// (S305); the stop's stage follows it.
#[tokio::test]
async fn a_failed_jail_boot_with_an_unconfirmed_drain_reports_the_boot_error_first() {
    if !isolated("a_failed_jail_boot_with_an_unconfirmed_drain_reports_the_boot_error_first") {
        return;
    }
    tokio::time::timeout(LIMIT, async {
        let f = Fixture::new();
        std::fs::create_dir(f.root.join("notes")).unwrap();
        let vms = f.manager();
        let listener = f.listener("gate");
        let mut req = f.req("refused", None, false);
        req.seal.mounts = vec![SealMount {
            host_path: f.root.join("notes").to_str().unwrap().into(),
            guest_path: "/notes".into(),
            kind: SealMountKind::Directory,
            read_only: true,
        }];
        req.env.insert(REFUSAL.into(), "1".into());
        req.env.insert(WITHHOLD.into(), "1".into());
        let mut start = launch_on(&vms, &req, &listener, SealBoundary::Jail);
        let mut peer = tokio::select! {
            result = &mut start => panic!("start ended before the boot: {:?}", result.map(|r| r.map(|_| ()))),
            peer = listener.accept() => peer.unwrap().0,
        };
        assert_eq!(peer.read_u8().await.unwrap(), 0);
        let error = start.await.unwrap().unwrap_err();
        let first = format!(
            "{}; then: sealed-stop/filtered-witness",
            control::GUEST_COMMAND_LINE
        );
        assert!(
            matches!(&error, SandboxError::BoundaryUnavailable(r) if r.starts_with(&first)),
            "{error}"
        );
    })
    .await
    .unwrap();
}

/// A refused jail boot with a writable folder, drained by the boot owner's
/// rule (`failed_install_whole`): with no stage helper the witness is
/// positive, the slot and the generation record are freed, and the next start
/// of the key boots, after a restart and in the same process. With a helper
/// that ran the key stays held: the stale record after a restart, S502 here.
#[tokio::test]
async fn a_refused_jail_boot_frees_its_key_only_with_a_positive_witness() {
    if !isolated("a_refused_jail_boot_frees_its_key_only_with_a_positive_witness") {
        return;
    }
    tokio::time::timeout(LIMIT, async {
        let f = Fixture::new();
        std::fs::create_dir(f.root.join("notes")).unwrap();
        let vms = f.manager();
        let listener = f.listener("gate");
        for withheld in [false, true] {
            let key = format!("refused-{withheld}");
            let mut req = f.req(&key, None, false);
            req.seal.mounts = vec![SealMount {
                host_path: f.root.join("notes").to_str().unwrap().into(),
                guest_path: "/notes".into(),
                kind: SealMountKind::Directory,
                read_only: false,
            }];
            let mut refused = req.clone();
            refused.env.insert(REFUSAL.into(), "1".into());
            if withheld {
                refused.env.insert(WITHHOLD.into(), "1".into());
            }
            let mut start = launch_on(&vms, &refused, &listener, SealBoundary::Jail);
            let mut peer = tokio::select! {
                result = &mut start => panic!("{key}: start ended before the boot: {:?}", result.map(|r| r.map(|_| ()))),
                peer = listener.accept() => peer.unwrap().0,
            };
            assert_eq!(peer.read_u8().await.unwrap(), 0);
            let error = start.await.unwrap().unwrap_err();
            assert!(
                error.to_string().contains(control::GUEST_COMMAND_LINE),
                "{key}: {error}"
            );
            let vm = booted(&key, vms.slot(&vm_id(&key)).unwrap()).unwrap();
            let record = vms
                .base
                .join(crate::worker_vm::mount_claims::SEALS)
                .join(vm_id(&key));
            assert_eq!(vm.ended.borrow().is_some(), !withheld, "{key}: {error}");
            assert_eq!(record.exists(), withheld, "{key}");
            // After a restart: the generation record alone decides.
            let restarted = f.manager();
            let mut next = launch_on(&restarted, &req, &listener, SealBoundary::Jail);
            if withheld {
                let stale = next.await.unwrap().unwrap_err();
                assert!(
                    stale.to_string().contains("already has a write generation"),
                    "{key}: {stale}"
                );
            } else {
                let mut peer = gate_while(&listener, &[], &mut next, SandboxError::code).await;
                peer.write_u8(b'R').await.unwrap();
                let run = next.await.unwrap().unwrap().run;
                stop(&restarted, &run).await;
            }
            // In the same process: the slot alone decides.
            let mut next = launch_on(&vms, &req, &listener, SealBoundary::Jail);
            if withheld {
                let busy = next.await.unwrap().unwrap_err();
                assert!(matches!(busy, SandboxError::StateBusy { .. }), "{key}: {busy}");
                continue;
            }
            let mut peer = gate_while(&listener, &[], &mut next, SandboxError::code).await;
            peer.write_u8(b'R').await.unwrap();
            let run = next.await.unwrap().unwrap().run;
            stop(&vms, &run).await;
        }
    })
    .await
    .unwrap();
}

/// A crash of the VM's exact-file peer before the proof (the lanes end while
/// the boot owner still runs) is still a provider loss: no final page.
#[tokio::test]
async fn a_vm_exact_peer_lost_before_the_proof_is_a_provider_loss() {
    if !isolated("a_vm_exact_peer_lost_before_the_proof_is_a_provider_loss") {
        return;
    }
    tokio::time::timeout(LIMIT, async {
        let f = Fixture::new();
        let vms = f.manager();
        let listener = f.listener("gate");
        let mut notices = vms.subscribe_seal_breaches();
        let req = exact_req(&f, "lost");
        let mut start = launch_on(&vms, &req, &listener, SealBoundary::Vm);
        let mut peer = gate_while(&listener, &[], &mut start, SandboxError::code).await;
        peer.write_u8(b'R').await.unwrap();
        let run = start.await.unwrap().unwrap().run;
        let vm = booted("lost", vms.slot(&run.vm_id).unwrap()).unwrap();
        let process = vm.sealed.as_ref().unwrap();
        received(&mut notices, &run).await;
        assert!(process.live().is_ok());
        peer.write_u8(b'V').await.unwrap();
        process.provider_lost().await;
        assert!(vms.seal_events(query(&req, &run)).await.is_err());
        assert_eq!(
            process.wait().await.unwrap_err().to_string(),
            boot_error("sealed-stop/provider-lost").to_string()
        );
        assert!(vm.ended.borrow().is_some());
    })
    .await
    .unwrap();
}

/// The manager's side of smoke cases 45, 46 and 41 (the boot owner's rule is
/// `sealed_vm::linux::end_exact`): a VM run with exact files whose workload
/// ends by itself with a non-zero code, or whose VMM the memory limit kills.
/// The boot owner reaps the VMM, writes its proof, closes its lanes and exits
/// non-zero (here 1). That is no provider loss: the stop is confirmed and the
/// key is free. A non-zero exit still has no final page.
#[tokio::test]
async fn a_vm_exact_run_whose_vmm_failed_frees_its_key() {
    if !isolated("a_vm_exact_run_whose_vmm_failed_frees_its_key") {
        return;
    }
    tokio::time::timeout(LIMIT, async {
        let f = Fixture::new();
        let vms = f.manager();
        let listener = f.listener("gate");
        let mut notices = vms.subscribe_seal_breaches();
        let req = exact_req(&f, "failed");
        let mut start = launch_on(&vms, &req, &listener, SealBoundary::Vm);
        let mut peer = gate_while(&listener, &[], &mut start, SandboxError::code).await;
        peer.write_u8(b'R').await.unwrap();
        let run = start.await.unwrap().unwrap().run;
        let vm = booted("failed", vms.slot(&run.vm_id).unwrap()).unwrap();
        let process = vm.sealed.as_ref().unwrap();
        received(&mut notices, &run).await;
        peer.write_u8(b'P').await.unwrap();
        while exact_owner_running() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(process.live().is_ok(), "the lanes' end was a loss");
        peer.write_u8(b'N').await.unwrap();
        assert!(process.wait().await.is_ok(), "a provider loss");
        assert_eq!(vm.ended.borrow().as_ref().unwrap().exit_code, Some(1));
        assert!(vms.seal_events(query(&req, &run)).await.is_err());
        // Compose's stop of the ended run is confirmed.
        stop(&vms, &run).await;
        // The key is free: the next start of it runs.
        let mut next = launch_on(&vms, &req, &listener, SealBoundary::Vm);
        let mut peer = gate_while(&listener, &[], &mut next, SandboxError::code).await;
        peer.write_u8(b'R').await.unwrap();
        let run = next.await.unwrap().unwrap().run;
        stop(&vms, &run).await;
    })
    .await
    .unwrap();
}

/// A poll in flight when the run ends by itself is routed to the final page:
/// the run ended in order, so the answer is never S300.
#[tokio::test]
async fn a_poll_racing_the_runs_own_end_gets_its_final_page() {
    if !isolated("a_poll_racing_the_runs_own_end_gets_its_final_page") {
        return;
    }
    tokio::time::timeout(LIMIT, async {
        let f = Fixture::new();
        let vms = f.manager();
        let listener = f.listener("gate");
        let mut notices = vms.subscribe_seal_breaches();
        for round in 0..8 {
            let key = format!("race{round}");
            let req = f.req(&key, None, false);
            let mut start = launch(&vms, &req, &listener);
            let mut peer = gate_while(&listener, &[], &mut start, SandboxError::code).await;
            peer.write_u8(b'R').await.unwrap();
            let run = start.await.unwrap().unwrap().run;
            received(&mut notices, &run).await;
            let polls: Vec<_> = (0..4)
                .map(|_| {
                    let (vms, request) = (vms.clone(), query(&req, &run));
                    tokio::spawn(async move { vms.seal_events(request).await })
                })
                .collect();
            peer.write_u8(b'E').await.unwrap();
            for poll in polls {
                let page = poll.await.unwrap().unwrap_or_else(|e| panic!("{key}: {e}"));
                assert_eq!((page.events.len(), page.next), (1, 1), "{key}");
            }
            let page = vms.seal_events(query(&req, &run)).await.unwrap();
            assert_eq!(page.next, 1, "{key}");
        }
    })
    .await
    .unwrap();
}

/// The next start of the key replaces the final page: the old run reads as
/// another instance, the new one is live.
#[tokio::test]
async fn a_new_start_replaces_the_final_page() {
    if !isolated("a_new_start_replaces_the_final_page") {
        return;
    }
    tokio::time::timeout(LIMIT, async {
        let f = Fixture::new();
        let vms = f.manager();
        let listener = f.listener("gate");
        let mut notices = vms.subscribe_seal_breaches();
        let req = f.req("k", None, false);
        let mut start = launch(&vms, &req, &listener);
        let mut peer = gate_while(&listener, &[], &mut start, SandboxError::code).await;
        peer.write_u8(b'R').await.unwrap();
        let old = start.await.unwrap().unwrap().run;
        received(&mut notices, &old).await;
        stop(&vms, &old).await;
        assert!(vms.seal_events(query(&req, &old)).await.is_ok());
        let mut start = launch(&vms, &req, &listener);
        let mut peer = gate_while(&listener, &[], &mut start, SandboxError::code).await;
        assert!(vms.seal_events(query(&req, &old)).await.is_err());
        peer.write_u8(b'R').await.unwrap();
        let new = start.await.unwrap().unwrap().run;
        received(&mut notices, &new).await;
        assert!(new.instance > old.instance);
        assert!(matches!(
            vms.seal_events(query(&req, &old)).await,
            Err(SandboxError::InstanceMismatch { .. })
        ));
        assert_eq!(vms.seal_events(query(&req, &new)).await.unwrap().next, 1);
        stop(&vms, &new).await;
    })
    .await
    .unwrap();
}

/// The route leases every run, the project token's too: one that nothing
/// follows stops after the grace, in order, with its final page.
#[tokio::test]
async fn a_project_token_sealed_run_is_leased() {
    if !isolated("a_project_token_sealed_run_is_leased") {
        return;
    }
    tokio::time::timeout(LIMIT, async {
        let f = Fixture::new();
        let mut vms = f.vms();
        vms.lease_grace = Duration::from_secs(1);
        let vms = Arc::new(vms);
        let listener = f.listener("gate");
        let mut notices = vms.subscribe_seal_breaches();
        let req = f.req("leased", None, false);
        let mut start = launch(&vms, &req, &listener);
        let mut peer = gate_while(&listener, &[], &mut start, SandboxError::code).await;
        peer.write_u8(b'R').await.unwrap();
        let run = start.await.unwrap().unwrap().run;
        let vm = booted("leased", vms.slot(&run.vm_id).unwrap()).unwrap();
        assert!(vm.leased.load(Ordering::SeqCst));
        received(&mut notices, &run).await;
        vm.ended
            .subscribe()
            .wait_for(Option::is_some)
            .await
            .unwrap();
        let status = vms.slot(&run.vm_id).unwrap().status(&run.vm_id);
        assert!(matches!(status.state, State::Stopped), "{status:?}");
        assert_eq!(vms.seal_events(query(&req, &run)).await.unwrap().next, 1);
    })
    .await
    .unwrap();
}

/// A jail in place of the VM keeps the VM's first failed check, and one
/// readiness gives both `adapter::info` fields from it: `seal_vm_unavailable`
/// beside a selected jail, nothing beside a VM, and only `seal_unavailable`
/// when neither runs. The jail and the cgroup are checked only when needed.
#[test]
fn a_jail_backend_keeps_why_the_vm_is_not_used() {
    const DOOR: &str = "root step needed again: the door does not trust this adapter's key";
    let jail = backend_from(
        Some(DOOR.into()),
        || None,
        || unreachable!("no cgroup check"),
    )
    .unwrap();
    assert_eq!(
        jail,
        Backend {
            selected: SealBoundary::Jail,
            vm: Some(DOOR.into()),
        }
    );
    assert_eq!(split(Ok(jail)), (None, Some(DOOR.into())));

    let vm = backend_from(None, || unreachable!("no jail check"), || unreachable!()).unwrap();
    assert_eq!(
        vm,
        Backend {
            selected: SealBoundary::Vm,
            vm: None,
        }
    );
    assert_eq!(split(Ok(vm)), (None, None));

    let neither = backend_from(
        Some("missing KVM device".into()),
        || Some("refuses to run as root".into()),
        || None,
    )
    .unwrap_err();
    assert_eq!(
        (neither.vm.as_str(), neither.jail.as_str(), neither.cgroup),
        ("missing KVM device", "refuses to run as root", None)
    );
    let why = vec!["vm: missing KVM device".to_string()];
    assert_eq!(split(Err(why.clone())), (Some(why), None));
    // This host: the VM's reason only beside a selected jail.
    let (unavailable, vm) = unavailable_and_vm();
    if vm.is_some() {
        assert_eq!(unavailable, None);
    }
}

/// The reasons are pure: the mode lines first, then one line per backend
/// and the delegated cgroup; never empty while anything stops a start, and
/// never a host path.
#[test]
fn reasons_name_each_cause_once_and_no_host_path() {
    assert!(reasons(false, false, None).is_empty());
    assert_eq!(reasons(true, false, None), [MODE_OFF]);
    assert_eq!(reasons(false, true, None), [NO_INIT]);
    assert_eq!(reasons(true, true, None), [MODE_OFF, NO_INIT]);
    let own = Missing {
        vm: "missing KVM device".into(),
        jail: "refuses to run as root".into(),
        cgroup: None,
    };
    assert_eq!(
        reasons(false, false, Some(&own)),
        ["vm: missing KVM device", "jail: refuses to run as root"]
    );
    let cgroup = "delegation is not on cgroup v2".to_string();
    let shared = Missing {
        vm: cgroup.clone(),
        jail: cgroup.clone(),
        cgroup: Some(cgroup),
    };
    assert_eq!(
        reasons(false, true, Some(&shared)),
        [
            NO_INIT,
            "vm: needs the delegated cgroup (see cgroup)",
            "jail: needs the delegated cgroup (see cgroup)",
            "cgroup: delegation is not on cgroup v2",
        ]
    );
    for mode_off in [false, true] {
        for no_init in [false, true] {
            for backend in [None, Some(&own), Some(&shared)] {
                let why = reasons(mode_off, no_init, backend);
                assert_eq!(why.is_empty(), !mode_off && !no_init && backend.is_none());
                assert!(
                    why.iter()
                        .all(|l| !l.contains("/sys/") && !l.contains("/proc/"))
                );
            }
        }
    }
    // This host's own reasons, whatever they are.
    for line in unavailable().into_iter().flatten() {
        assert!(
            !line.contains("/sys/") && !line.contains("/proc/"),
            "{line}"
        );
    }
}

/// `adapter::info` and a sealed start read one source: outside the overlay
/// mode a start without `build` is refused before any backend, with the
/// reasons that info shows.
#[tokio::test]
async fn a_sealed_start_refuses_where_info_says_worker_seal_is_unavailable() {
    match select() {
        Ok(_) => assert!(unavailable().is_none()),
        Err(e) => assert!(
            e.to_string().contains(&unavailable().unwrap().join("; ")),
            "{e}"
        ),
    }
    if crate::cli::overlay::overlay_active() {
        return; // A real start here would boot a backend.
    }
    let f = Fixture::new();
    let vms = f.manager();
    let error = vms
        .start_sealed(f.req("legacy", None, false))
        .await
        .unwrap_err();
    assert!(
        matches!(error, SandboxError::BoundaryUnavailable(_)),
        "{error}"
    );
    assert!(
        error
            .to_string()
            .contains("worker.seal needs the overlay rootfs mode"),
        "{error}"
    );
    assert!(vms.slot(&vm_id("legacy")).is_err());
}
