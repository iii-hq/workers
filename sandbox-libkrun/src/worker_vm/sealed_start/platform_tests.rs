// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Candidate drivers for the base-owned R7 verifier. No standalone evidence mode.
mod evidence;
mod forwarding;
use super::*;
use crate::cli::erofs::{tree::*, write_erofs};
use crate::wire::{SealDestination, SealMount, SealMountKind};
use anyhow::{Context, Result, ensure};
use evidence::*;
use forwarding::*;
use serde_json::json;
use std::fs;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream as AsyncStream;
use tokio::time::{Instant as Clock, timeout_at};

const GATEWAY: &str = "100.96.0.1";
/// The live project: the publishers and, on a folder lane, the workspace.
const LIVE_PROJECT: &str = "/iii-note-project";
/// The start request can carry 1024 mounts; every other frame stays small.
const REQUEST_LIMIT: usize = 1 << 20;
/// `many-files`: `f<i>` at `/data/f<i>`, read-write when `i % RW_EVERY == 0`.
const MANY_FILES: usize = 1024;
const RW_EVERY: usize = 64;

// An actual content-addressed EROFS build of a one-file binary package. No
// host shell, cache, extracted OCI image, or synthetic readiness record.
fn request(root: &Path, prep: &Prepare, token: &str) -> Result<WorkerStartSealedRequest> {
    let (allow, deny) = (prep.allow_port, prep.deny_port);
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
    req.auth = token.into();
    req.state_key = prep.state_key.clone();
    req.seal.seal_id = prep
        .seal_id
        .clone()
        .try_into()
        .map_err(anyhow::Error::msg)?;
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

async fn send_frame(s: &mut tokio::net::UnixStream, msg: &impl serde::Serialize) -> Result<()> {
    let body = serde_json::to_vec(msg)?;
    ensure!(
        (1..=REQUEST_LIMIT).contains(&body.len()),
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

#[cfg(any(
    all(target_arch = "x86_64", feature = "integration-vm"),
    all(target_arch = "aarch64", feature = "integration-jail")
))]
#[tokio::test]
#[ignore = "requires base-owned R7 live verifier"]
async fn selected_managed_live_folder() -> Result<()> {
    drive(Scenario::LiveFolder).await
}

#[cfg(all(target_arch = "x86_64", feature = "integration-vm"))]
#[tokio::test]
#[ignore = "requires base-owned R7 exact verifier"]
async fn selected_managed_exact_files() -> Result<()> {
    drive(Scenario::ExactFiles).await
}

/// A and B both read-only on the jail: the mediated read-only lane.
#[cfg(all(target_arch = "aarch64", feature = "integration-jail"))]
#[tokio::test]
#[ignore = "requires base-owned R7 exact verifier"]
async fn selected_managed_exact_ro() -> Result<()> {
    drive(Scenario::ExactRo).await
}

/// A read-only and B read-write on the jail: the mediated read-write lane.
#[cfg(all(target_arch = "aarch64", feature = "integration-jail"))]
#[tokio::test]
#[ignore = "requires base-owned R7 exact verifier"]
async fn selected_managed_exact_rw() -> Result<()> {
    drive(Scenario::ExactRw).await
}

/// Two live folders, A read-only and B read-write, in one run.
#[cfg(any(
    all(target_arch = "x86_64", feature = "integration-vm"),
    all(target_arch = "aarch64", feature = "integration-jail")
))]
#[tokio::test]
#[ignore = "requires base-owned R7 N-mounts verifier"]
async fn selected_managed_mixed() -> Result<()> {
    drive(Scenario::Mixed).await
}

/// 32 live folders (the cap), each with its own notes.
#[cfg(any(
    all(target_arch = "x86_64", feature = "integration-vm"),
    all(target_arch = "aarch64", feature = "integration-jail")
))]
#[tokio::test]
#[ignore = "requires base-owned R7 N-mounts verifier"]
async fn selected_managed_multi_folder() -> Result<()> {
    drive(Scenario::MultiFolder).await
}

/// 1024 exact files (the cap), every 64th read-write.
#[cfg(any(
    all(target_arch = "x86_64", feature = "integration-vm"),
    all(target_arch = "aarch64", feature = "integration-jail")
))]
#[tokio::test]
#[ignore = "requires base-owned R7 N-mounts verifier"]
async fn selected_managed_many_files() -> Result<()> {
    drive(Scenario::ManyFiles).await
}

fn file_mount(root: &Path, name: &str, guest_path: String, read_only: bool) -> Result<SealMount> {
    Ok(SealMount {
        host_path: root.join(name).to_str().context("invalid project")?.into(),
        guest_path,
        kind: SealMountKind::File,
        read_only,
    })
}

/// The publisher placements the manager reports, in guest order, as the
/// verifier's `names`. Each is a distinct direct child of the live project.
fn folder_mounts(
    req: &mut WorkerStartSealedRequest,
    placements: &[PathBuf],
) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for (i, notes) in placements.iter().enumerate() {
        ensure!(notes.parent() == Some(Path::new(LIVE_PROJECT)));
        let name = notes
            .file_name()
            .and_then(|n| n.to_str())
            .context("invalid publisher name")?;
        ensure!(hex_label(name, "notes-", 32) && !names.iter().any(|n| n == name));
        let guest_path = if placements.len() == 1 && i == 0 {
            "/notas".into()
        } else {
            format!("/notas/{i}")
        };
        req.seal.mounts.push(SealMount {
            host_path: notes.to_str().context("invalid publisher")?.into(),
            guest_path,
            kind: SealMountKind::Directory,
            read_only: true,
        });
        names.push(name.to_string());
    }
    Ok(names)
}

async fn drive(scenario: Scenario) -> Result<()> {
    let folders = scenario.folders();
    let (mut ctrl, exact) = inherited(scenario.exact())?;
    let prep: Prepare = receive(&mut ctrl).await?;
    prep.validate(scenario)?;
    // The workspace is in the live project when the run has a folder.
    let project = match &exact {
        Some((root, _)) if folders == 0 => root.clone(),
        _ => PathBuf::from(LIVE_PROJECT),
    };
    let workspace = project.join(&prep.label);
    ensure!(workspace.canonicalize()? == workspace && fs::symlink_metadata(&workspace)?.is_dir());
    let home = if exact.is_some() {
        tempfile::tempdir_in("/iii-note-state")?
    } else {
        tempfile::tempdir()?
    };
    let token = uuid::Uuid::new_v4().to_string();
    let mut req = request(&workspace, &prep, &token)?;
    let (admin, input) = UnixStream::pair()?;
    let (delivery, output) = UnixStream::pair()?;
    let mut admin = asynchronous(admin)?;
    let mut delivery = asynchronous(delivery)?;
    let mut manager =
        Command::new(std::env::var_os("SEALED_TEST_ADAPTER").context("missing adapter")?)
            .arg("__folder-host")
            .env_clear()
            .env("HOME", home.path())
            .env("III_SANDBOX_HOST_ROOTS", &project)
            .env("III_SANDBOX_WORKER_TOKEN", &token)
            .stdin(OwnedFd::from(input))
            .stdout(OwnedFd::from(output))
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
    // Copy the manager's stderr to this test's stderr (the job log), and keep
    // its last 4 KiB, so its own failure reason can reach this test's error
    // (see `manager_failure`).
    let said = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let reader = manager.stderr.take().map(|mut pipe| {
        let said = said.clone();
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut log = tokio::io::stderr();
            let mut chunk = [0; 1024];
            while let Ok(n @ 1..) = pipe.read(&mut chunk).await {
                let _ = log.write_all(&chunk[..n]).await;
                let mut said = said
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                said.extend_from_slice(&chunk[..n]);
                let excess = said.len().saturating_sub(4096);
                said.drain(..excess);
            }
        })
    });
    let start = Clock::now();
    let deadline = start + Duration::from_secs(105);
    let mut pending = None;
    let session = timeout_at(start + Duration::from_secs(90), async {
        match scenario {
            Scenario::LiveFolder => {
                send_frame(&mut admin, &json!({"mode":"private-mounted-manager-v1"})).await?;
                #[derive(serde::Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Placement {
                    managed_folder: PathBuf,
                }
                let notes = read_frame::<Placement>(&mut delivery).await?.managed_folder;
                let [name] = <[_; 1]>::try_from(folder_mounts(&mut req, &[notes])?).unwrap();
                req.env.insert("LIVE_NOTES".into(), prep.label.clone());
                transmit(&mut ctrl, json!({"stage":"placement","name":name})).await?;
            }
            Scenario::ExactFiles | Scenario::ExactRo | Scenario::ExactRw | Scenario::ManyFiles => {
                let (root, fd) = exact.as_ref().context("missing exact project")?;
                send_frame(&mut admin, &json!({"mode":"private-exact-manager-v1"})).await?;
                handoff::packet::send(&admin, b"P", &[fd.as_raw_fd()])?;
                ensure!(read_frame::<serde_json::Value>(&mut delivery).await? == json!({"exact_project":true}));
                if scenario == Scenario::ManyFiles {
                    for i in 0..MANY_FILES {
                        let name = format!("f{i}");
                        let mount = file_mount(root, &name, format!("/data/{name}"), i % RW_EVERY != 0)?;
                        req.seal.mounts.push(mount);
                    }
                    req.env.insert("MANY_FILES".into(), MANY_FILES.to_string());
                } else {
                    let read_only = scenario == Scenario::ExactRo;
                    for (name, read_only) in [("a", true), ("b", read_only)] {
                        req.seal.mounts.push(file_mount(root, name, format!("/data/{name}"), read_only)?);
                    }
                    // The peer's flow (.github/r7-ci/peer.c): `rw` adds the jail's refusal checks on B.
                    let peer = match scenario {
                        Scenario::ExactRo => "ro",
                        Scenario::ExactRw => "rw",
                        _ => "1",
                    };
                    req.env.insert("EXACT_FILES".into(), peer.into());
                }
                transmit(&mut ctrl, json!({"stage":"placement"})).await?;
            }
            Scenario::Mixed | Scenario::MultiFolder => {
                let exact_root = exact.as_ref().map(|(root, _)| root);
                send_frame(
                    &mut admin,
                    &json!({"mode":"private-grants-manager-v1","folders":folders,"exact_root":exact_root}),
                )
                .await?;
                if let Some((_, fd)) = &exact {
                    handoff::packet::send(&admin, b"P", &[fd.as_raw_fd()])?;
                }
                #[derive(serde::Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Granted {
                    managed_folders: Vec<PathBuf>,
                    exact_project: bool,
                }
                let granted = read_frame::<Granted>(&mut delivery).await?;
                ensure!(granted.exact_project == exact.is_some() && granted.managed_folders.len() == folders);
                let names = folder_mounts(&mut req, &granted.managed_folders)?;
                if let Some((root, _)) = &exact {
                    for (name, read_only) in [("a", true), ("b", false)] {
                        req.seal.mounts.push(file_mount(root, name, format!("/data/{name}"), read_only)?);
                    }
                    // The VM's exact lane, or the jail's read-write lane, on A and B.
                    let peer = if cfg!(target_arch = "x86_64") { "1" } else { "rw" };
                    req.env.insert("EXACT_FILES".into(), peer.into());
                }
                req.env.insert("LIVE_NOTES".into(), prep.label.clone());
                req.env.insert("LIVE_FOLDERS".into(), folders.to_string());
                transmit(&mut ctrl, json!({"stage":"placement","names":names})).await?;
            }
        }
        expect(&mut ctrl,json!({"stage":"start"})).await?;
        let r = forward_start(&mut ctrl, &mut admin, &mut delivery, &req, &mut pending).await?;
        let run = r.run;
        expect(&mut ctrl,json!({"stage":"stop","vm_id":run.vm_id,"instance":run.instance})).await?;
        send_frame(&mut admin,&WorkerStopRequest{auth:token,vm_id:run.vm_id.clone(),instance:run.instance.get(),grace_ms:0}).await?;
        let s:crate::wire::WorkerStatus=read_frame(&mut delivery).await?;
        ensure!(s.vm_id==run.vm_id && s.instance==run.instance.get() && matches!(s.state,State::Stopped) && (s.exit_code.is_some() ^ s.signal.is_some()));
        Ok::<_,anyhow::Error>(json!({"stage":"stopped","vm_id":s.vm_id,"instance":s.instance,"state":s.state,"exit_code":s.exit_code,"signal":s.signal}))
    }).await;
    drop(admin);
    drop(delivery);
    let cleanup = async {
        let graceful =
            (Clock::now() + Duration::from_secs(15)).min(deadline - Duration::from_secs(2));
        let status = match timeout_at(graceful, manager.wait()).await {
            Ok(status) => Some(status?),
            Err(_) => {
                manager.start_kill()?;
                manager.wait().await?;
                None
            }
        };
        // A descendant may hold the pipe; take what arrived within 2 s.
        if let Some(reader) = reader {
            let _ = timeout_at(Clock::now() + Duration::from_secs(2), reader).await;
        }
        let said = said
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(match status {
            Some(status) => manager_failure(status, &said),
            None => Some(format!("teardown timed out: {}", last_line(&said))),
        })
    };
    let refused = pending.is_some();
    let result = finish(
        &mut ctrl,
        deadline,
        pending,
        cleanup,
        session.map_err(anyhow::Error::from).and_then(|r| r),
    )
    .await;
    if refused {
        // A refused start names the boot owner's or the manager's own reason.
        let mut text = console_lines(home.path());
        text.extend_from_slice(
            &said
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        return result.map_err(|e| anyhow::anyhow!("{e}; {}", start_detail(&text)));
    }
    result
}
