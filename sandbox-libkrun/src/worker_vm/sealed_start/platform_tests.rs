// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Explicit evidence gate: scripts/qualify-managed.sh. Neither ordinary VM/jail
//! startup nor the inert-child manager tests exercise this combination.
use super::*;
use crate::cli::erofs::{tree::*, write_erofs};
use crate::wire::SealDestination;
use anyhow::{Context, Result, ensure};
use std::fs;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::time::timeout;

const GATEWAY: &str = "100.96.0.1";

// An actual content-addressed EROFS build of a one-file binary package. No
// host shell, cache, extracted OCI image, or synthetic readiness record.
fn request(root: &Path, allow: u16, deny: u16) -> Result<WorkerStartSealedRequest> {
    let source = root.join("source");
    let build = root.join("build");
    fs::create_dir(&source)?;
    fs::create_dir(&build)?;
    let executable = "sealed-peer";
    let peer = source.join(executable);
    fs::copy(
        std::env::var_os("SEALED_TEST_PEER").context("missing static fixture")?,
        &peer,
    )?;
    let mut tree = FileTree::new();
    tree.insert(
        b"workspace/sealed-peer",
        TreeNode::RegularFile(RegularFileNode {
            id: RegularFileId::new(),
            metadata: InodeMetadata {
                mode: 0o755,
                ..Default::default()
            },
            xattrs: vec![],
            data: FileData::Memory(fs::read(peer)?),
            nlink: 1,
        }),
    )?;
    let image = build.join(IMAGE_FILE);
    write_erofs(&tree, &image)?;
    let build_id = format!("sha256:{}", hex::encode(Sha256::digest(fs::read(image)?)));
    fs::write(build.join(IMAGE_ID_FILE), &build_id)?;
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/worker_seal.json"))?;
    let mut req: WorkerStartSealedRequest = serde_json::from_value(fixture["start"].clone())?;
    req.auth = uuid::Uuid::new_v4().to_string();
    req.seal.seal_id = uuid::Uuid::new_v4()
        .simple()
        .to_string()
        .try_into()
        .unwrap();
    req.source = WorkerSource::Binary {
        package: req.worker_name.clone(),
        host_path: source.to_str().unwrap().into(),
        executable: executable.into(),
    };
    req.build = Some(WorkerBuildRef {
        build_id,
        build_dir: build.to_str().unwrap().into(),
    });
    req.seal.mounts.clear();
    req.seal.network = vec![SealDestination {
        host: GATEWAY.to_string().try_into().unwrap(),
        port: allow.try_into()?,
    }];
    req.env = [
        ("ALLOW_PORT".into(), allow.to_string()),
        ("DENY_PORT".into(), deny.to_string()),
    ]
    .into();
    req.engine_url = format!("ws://127.0.0.1:{allow}");
    Ok(req)
}

// current_exe() in libtest is not the adapter. Only substitute the executable;
// retain the private inherited endpoints and run the actual __sealed-boot CLI.
fn adapter(ends: handoff::BootEndpoints) -> io::Result<Command> {
    let path = std::env::var_os("SEALED_TEST_ADAPTER")
        .ok_or_else(|| io::Error::other("missing same-build adapter"))?;
    let mut cmd = Command::new(path);
    let (control, mounts) = ends.attach_to_boot(&mut cmd)?;
    cmd.env_clear().args([
        "__sealed-boot",
        "--control-fd",
        &control.to_string(),
        "--mounts-fd",
        &mounts.to_string(),
    ]);
    Ok(cmd)
}

#[tokio::test]
#[ignore = "explicit authorized runner only; use scripts/qualify-managed.sh"]
async fn selected_managed_lifecycle() -> Result<()> {
    let expected = match std::env::consts::ARCH {
        "x86_64" => SealBoundary::Vm,
        "aarch64" => SealBoundary::Jail,
        _ => anyhow::bail!("no evidence lane for this architecture"),
    };
    ensure!(
        select()? == expected,
        "runner cannot select its expected managed boundary"
    );
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let allow = TcpListener::bind("127.0.0.1:0").await?;
    // Keep the unlisted endpoint listening: a missing service isn't a refusal.
    let deny = std::net::TcpListener::bind("127.0.0.1:0")?;
    deny.set_nonblocking(true)?;
    let deny_port = deny.local_addr()?.port();
    let req = request(&root, allow.local_addr()?.port(), deny_port)?;
    let vms = WorkerVms::new(
        root.join("manager"),
        Some(req.auth.clone()),
        vec![root.clone()],
    );
    let receipt = timeout(
        Duration::from_secs(60),
        vms.start_sealed_with(req.clone(), select, adapter),
    )
    .await??;
    let run = receipt.run;
    let vm = booted(&run.vm_id, vms.lookup(&run.vm_id, run.instance.get())?)?;
    let query = || WorkerSealEventsRequest {
        auth: req.auth.clone(),
        state_key: req.state_key.clone(),
        run: run.clone(),
        after: 0,
    };
    // Preserve the connection until stop. In particular, never let a failed
    // traffic assertion skip the exact-child shutdown below.
    let evidence = timeout(Duration::from_secs(25), async {
        ensure!(
            receipt.boundary == expected
                && run.vm_id == vm_id(&req.state_key)
                && run.seal_id == req.seal.seal_id,
            "receipt does not match this start"
        );
        let (mut socket, _) = allow.accept().await?;
        let challenge = uuid::Uuid::new_v4();
        socket.write_all(challenge.as_bytes()).await?;
        let mut reply = [0; 16];
        socket.read_exact(&mut reply).await?;
        ensure!(
            &reply == challenge.as_bytes(),
            "missing workload reply on granted endpoint"
        );
        let page = vms.seal_events(query()).await?;
        ensure!(
            page.run == run
                && page
                    .events
                    .iter()
                    .any(|e| e.host.as_str() == GATEWAY && e.port.get() == deny_port),
            "missing per-run refusal for the unlisted endpoint"
        );
        ensure!(
            !vm.reaped.load(Ordering::SeqCst),
            "instance exited before stop"
        );
        Ok::<_, anyhow::Error>(socket)
    })
    .await;
    let stopped = timeout(
        Duration::from_secs(10),
        vms.stop(WorkerStopRequest {
            auth: req.auth.clone(),
            vm_id: run.vm_id.clone(),
            instance: run.instance.get(),
            grace_ms: 0,
        }),
    )
    .await??;
    ensure!(
        stopped.vm_id == run.vm_id
            && stopped.instance == run.instance.get()
            && matches!(stopped.state, State::Stopped)
            && vm.reaped.load(Ordering::SeqCst)
            && (stopped.exit_code.is_some() || stopped.signal.is_some()),
        "exact boot child was not stopped and reaped"
    );
    ensure!(
        vms.seal_events(query()).await.is_err(),
        "stale receipt still live after stop"
    );
    let mut connection = evidence.context("workload traffic timed out")??;
    let end = timeout(Duration::from_secs(3), connection.read(&mut [0])).await?;
    ensure!(
        matches!(end, Ok(0)) || matches!(end, Err(e) if e.kind() == io::ErrorKind::ConnectionReset),
        "managed service connection survived stop"
    );
    ensure!(
        matches!(deny.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock),
        "unlisted listener received a connection"
    );
    Ok(())
}

// Client of the real one-run private manager. No SCM_RIGHTS, provider controls,
// issuer nonce, or asserted identity on this side. Only ordinary FHR1 JSON
// supervisor messages; a missing start/stop receipt is always a failure.
async fn send_frame(s: &mut tokio::net::UnixStream, msg: &impl serde::Serialize) -> Result<()> {
    let body = serde_json::to_vec(msg)?;
    ensure!(
        (1..=4096).contains(&body.len()),
        "private request too large"
    );
    s.write_all(b"FHR1").await?;
    s.write_u32(body.len() as u32).await?;
    s.write_all(&body).await?;
    Ok(())
}

async fn read_frame<T: serde::de::DeserializeOwned>(s: &mut tokio::net::UnixStream) -> Result<T> {
    let mut magic = [0; 4];
    s.read_exact(&mut magic).await?;
    let len = s.read_u32().await? as usize;
    ensure!(
        magic == *b"FHR1" && (1..=4096).contains(&len),
        "invalid manager response"
    );
    let mut body = vec![0; len];
    s.read_exact(&mut body).await?;
    Ok(serde_json::from_slice(&body)?)
}

#[tokio::test]
#[ignore = "only on an explicitly provisioned runner: scripts/qualify-managed.sh ARCH --live-folder"]
async fn selected_managed_live_folder() -> Result<()> {
    use std::os::{fd::OwnedFd, unix::net::UnixStream};
    use std::process::Stdio;
    use tokio::net::UnixStream as AsyncStream;

    // These are *not* mount instructions. Only the production owner may establish
    // placement under the runner's dedicated preprovisioned project mount.
    let project = Path::new("/iii-note-project");
    let home = tempfile::tempdir()?;
    let token = uuid::Uuid::new_v4().to_string();
    let (admin, input) = UnixStream::pair()?;
    let (delivery, output) = UnixStream::pair()?;
    admin.set_nonblocking(true)?;
    delivery.set_nonblocking(true)?;
    let mut admin = AsyncStream::from_std(admin)?;
    let mut delivery = AsyncStream::from_std(delivery)?;
    let mut cmd = Command::new(
        std::env::var_os("SEALED_TEST_ADAPTER").context("missing same-build adapter")?,
    );
    cmd.arg("__folder-host")
        .env_clear()
        .env("HOME", home.path())
        .env("III_SANDBOX_HOST_ROOTS", project)
        .env("III_SANDBOX_WORKER_TOKEN", &token)
        .stdin(Stdio::from(OwnedFd::from(input)))
        .stdout(Stdio::from(OwnedFd::from(output)))
        .kill_on_drop(true);
    let mut manager = cmd.spawn()?;
    drop(cmd);
    let evidence = timeout(Duration::from_secs(85), async {
        send_frame(&mut admin, &serde_json::json!({"mode":"private-mounted-manager-v1"})).await?;
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Placement { managed_folder: PathBuf }
        let Placement { managed_folder: notes } = read_frame(&mut delivery).await.context("provider did not deploy an attested mounted publisher")?;
        ensure!(notes.parent() == Some(project) && notes.file_name().is_some(), "unexpected publisher placement");
        ensure!(fs::read_dir(&notes)?.next().is_none(), "qualification needs fresh disposable provider state");
        // All ordinary files outside the managed folder belong to this disposable
        // fixture; do not create or replace the project's own .iii directory.
        let fixture = tempfile::Builder::new().prefix("sealed-canary-").tempdir_in(project)?;
        let label = fixture.path().file_name().and_then(|s| s.to_str()).context("invalid disposable fixture label")?;
        let protected = uuid::Uuid::new_v4();
        fs::create_dir(fixture.path().join(".iii"))?;
        let marker = fixture.path().join(".iii/protected-marker");
        fs::write(&marker, protected.as_bytes())?;
        let allow = TcpListener::bind("127.0.0.1:0").await?;
        let deny = std::net::TcpListener::bind("127.0.0.1:0")?;
        let mut req = request(fixture.path(), allow.local_addr()?.port(), deny.local_addr()?.port())?;
        req.auth = token.clone();
        req.env.insert("LIVE_NOTES".into(), label.into());
        req.seal.mounts.push(crate::wire::SealMount {
            host_path: notes.to_str().context("non-UTF-8 publisher label")?.into(),
            guest_path: "/notas".into(), kind: crate::wire::SealMountKind::Directory, read_only: true,
        });
        let january = uuid::Uuid::new_v4();
        std::io::Write::write_all(&mut File::create_new(notes.join("janeiro.csv"))?, january.as_bytes())?;
        send_frame(&mut admin, &req).await?;
        let receipt: WorkerStartSealedResponse = read_frame(&mut delivery).await.context("no managed start receipt for the mounted grant")?;
        let run = receipt.run;
        let boundary = match std::env::consts::ARCH {
            "x86_64" => SealBoundary::Vm,
            "aarch64" => SealBoundary::Jail,
            _ => anyhow::bail!("no live evidence lane for this architecture"),
        };
        ensure!(receipt.boundary == boundary && run.vm_id == vm_id(&req.state_key) && run.seal_id == req.seal.seal_id, "wrong start receipt");
        eprintln!("live-folder: verified exact-instance ready receipt");
        let (mut socket, _) = allow.accept().await?;
        let challenge = uuid::Uuid::new_v4();
        socket.write_all(challenge.as_bytes()).await?;
        let mut reply = [0;16];
        socket.read_exact(&mut reply).await?;
        ensure!(&reply == challenge.as_bytes(), "missing workload reply");
        socket.read_exact(&mut reply).await?;
        ensure!(&reply == january.as_bytes(), "missing pre-creation witness");
        let february = uuid::Uuid::new_v4();
        std::io::Write::write_all(&mut File::create_new(notes.join("fevereiro.csv"))?, february.as_bytes())?;
        ensure!(matches!(File::create_new(notes.join(".iii")), Err(e) if matches!(e.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::NotFound)), "publisher accepted a reserved note name");
        socket.write_all(b"N").await?;
        socket.read_exact(&mut reply).await?;
        ensure!(&reply == february.as_bytes(), "missing post-creation witness");
        ensure!(fs::read(notes.join("fevereiro.csv"))? == february.as_bytes());
        ensure!(matches!(fs::metadata(notes.join("from-guest.csv")), Err(e) if e.kind() == io::ErrorKind::NotFound));
        eprintln!("live-folder: same-instance read and read-only checks passed; requesting exact-instance stop");
        send_frame(&mut admin, &WorkerStopRequest {auth: token, vm_id: run.vm_id.clone(), instance: run.instance.get(), grace_ms: 0}).await?;
        let stopped: crate::wire::WorkerStatus = read_frame(&mut delivery).await.context("no stop/reap receipt")?;
        ensure!(stopped.vm_id == run.vm_id && stopped.instance == run.instance.get() && matches!(stopped.state, State::Stopped) && (stopped.exit_code.is_some() || stopped.signal.is_some()), "exact instance stop unconfirmed");
        eprintln!("live-folder: verified exact-instance stopped receipt");
        let end = socket.read(&mut [0]).await;
        ensure!(matches!(end, Ok(0)) || matches!(end, Err(e) if e.kind() == io::ErrorKind::ConnectionReset), "workload connection survived stop");
        ensure!(fs::read(&marker)? == protected.as_bytes());
        Ok::<_, anyhow::Error>(notes)
    }).await;
    drop(admin);
    drop(delivery);
    // On any error, first let the real manager cancel, drain, and reap its
    // issuer via the lifeline. An exit code alone is not a successful test.
    let status = match timeout(Duration::from_secs(15), manager.wait()).await {
        Ok(s) => s?,
        Err(_) => {
            manager.kill().await?;
            anyhow::bail!("private manager teardown timed out");
        }
    };
    let notes = evidence.context("live directory qualification timed out")??;
    ensure!(status.success(), "manager did not confirm clean teardown");
    match File::open(&notes) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Ok(dir) if dir.metadata()?.is_dir() => {
            use crate::folder_host::PinId;
            ensure!(
                PinId::from_pin(&dir)?.mount == PinId::from_pin(&File::open(project)?)?.mount,
                "publisher remained mounted"
            );
            ensure!(
                matches!(fs::metadata(notes.join("janeiro.csv")), Err(e) if e.kind() == io::ErrorKind::NotFound)
            );
        }
        _ => anyhow::bail!("publisher removal not confirmed"),
    }
    Ok(())
}
