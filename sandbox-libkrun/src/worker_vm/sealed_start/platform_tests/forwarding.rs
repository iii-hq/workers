// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use crate::sealed::start_failure::{StartCode, StartRefusal};
use serde_json::Value;

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Reply {
    Ready(WorkerStartSealedResponse),
    Refused(StartRefusal),
}

// Called only after the verifier's start frame. Cancellation while awaiting the
// manager is transport loss; cancellation during positive output must be silent.
pub(super) async fn forward_start(
    ctrl: &mut AsyncStream,
    admin: &mut AsyncStream,
    delivery: &mut AsyncStream,
    req: &WorkerStartSealedRequest,
    pending: &mut Option<StartCode>,
) -> Result<WorkerStartSealedResponse> {
    *pending = Some(StartCode::ManagerTransport);
    send_frame(admin, req)
        .await
        .map_err(|_| anyhow::anyhow!("manager transport failed"))?;
    let reply = read_frame::<Reply>(delivery)
        .await
        .map_err(|_| anyhow::anyhow!("invalid manager response"))?;
    let ready = match reply {
        Reply::Ready(r) => r,
        Reply::Refused(StartRefusal::StartFailed { code }) => {
            *pending = Some(code);
            anyhow::bail!("manager refused start");
        }
    };
    let boundary = if cfg!(target_arch = "x86_64") {
        SealBoundary::Vm
    } else {
        SealBoundary::Jail
    };
    if ready.boundary != boundary
        || ready.run.vm_id != vm_id(&req.state_key)
        || ready.run.seal_id != req.seal.seal_id
    {
        *pending = Some(StartCode::ReceiptMismatch);
        anyhow::bail!("manager receipt mismatch");
    }
    *pending = None;
    transmit(
        ctrl,
        json!({"stage":"started", "boundary":ready.boundary, "run":ready.run}),
    )
    .await?;
    Ok(ready)
}

/// The manager's last `Error: ` line (its `main` result), else its last
/// line: one bounded, printable line, so a failed run names the manager's own
/// reason, for example its `sealed-stop/*` stage.
pub(super) fn last_line(said: &[u8]) -> String {
    let said = String::from_utf8_lossy(said);
    let lines = || said.lines().rev().map(str::trim);
    printable(
        lines()
            .find(|l| l.starts_with("Error: "))
            .or_else(|| lines().find(|l| !l.is_empty()))
            .unwrap_or("no stderr"),
        200,
    )
}

/// For a refused start: the first two lines of the boot owner or the exact
/// file owner (`iii ...: `), which the manager reduces to a code, else the
/// manager's last line.
pub(super) fn start_detail(said: &[u8]) -> String {
    let text = String::from_utf8_lossy(said);
    let own: Vec<_> = text
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("iii jail: ") || l.starts_with("iii exact files: "))
        .take(2)
        .collect();
    if own.is_empty() {
        last_line(said)
    } else {
        printable(&own.join(" | "), 250)
    }
}

/// The worker console lines under `home` (`console.log` records): the boot
/// owner's stderr goes there, not to the manager's stderr.
pub(super) fn console_lines(home: &std::path::Path) -> Vec<u8> {
    let mut out = Vec::new();
    let mut dirs = vec![(home.to_path_buf(), 0)];
    while let Some((dir, depth)) = dirs.pop() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && depth < 8 {
                dirs.push((entry.path(), depth + 1));
            } else if kind.is_file() && entry.file_name() == "console.log" {
                let text = fs::read_to_string(entry.path()).unwrap_or_default();
                for record in text.lines() {
                    if let Some(line) = serde_json::from_str::<Value>(record)
                        .ok()
                        .and_then(|r| r["line"].as_str().map(str::to_owned))
                    {
                        out.extend_from_slice(line.as_bytes());
                        out.push(b'\n');
                    }
                }
            }
        }
    }
    out
}

fn printable(line: &str, max: usize) -> String {
    line.chars()
        .map(|c| {
            if c == ' ' || c.is_ascii_graphic() {
                c
            } else {
                '?'
            }
        })
        .take(max)
        .collect()
}

/// None only for exit code 0; otherwise the exit and the manager's last line.
pub(super) fn manager_failure(status: std::process::ExitStatus, said: &[u8]) -> Option<String> {
    (status.code() != Some(0)).then(|| format!("{status}: {}", last_line(said)))
}

#[test]
fn only_normal_exits_can_finish_a_session() {
    use std::{os::unix::process::ExitStatusExt, process::ExitStatus};
    assert_eq!(manager_failure(ExitStatus::from_raw(0), b"warning\n"), None);
    assert_eq!(
        manager_failure(
            ExitStatus::from_raw(1 << 8),
            b"x\nError: sealed-stop/cgroup-witness\n\n"
        ),
        Some("exit status: 1: Error: sealed-stop/cgroup-witness".into())
    );
    assert_eq!(
        manager_failure(ExitStatus::from_raw(libc::SIGKILL), b""),
        Some("signal: 9 (SIGKILL): no stderr".into())
    );
    assert_eq!(
        last_line(b"Error: sealed-stop/issuer-drain\n\nCaused by:\n    inner\n"),
        "Error: sealed-stop/issuer-drain"
    );
    let noisy = [b"a\x1b[31m\tb\r\xff".as_slice(), &[b'z'; 300]].concat();
    assert_eq!(last_line(&noisy), format!("a?[31m?b??{}", "z".repeat(190)));
    let said = b"iii jail: install failed: stage\nError: VM boot failed\n";
    assert_eq!(start_detail(said), "iii jail: install failed: stage");
    let said = b"iii exact files: peer lost: a\niii exact files: peer lost: b\nc\niii jail: d\n";
    assert_eq!(
        start_detail(said),
        "iii exact files: peer lost: a | iii exact files: peer lost: b"
    );
    assert_eq!(start_detail(b"Error: refused\n"), "Error: refused");
    let home = tempfile::tempdir().unwrap();
    let vm = home.path().join("a/b");
    fs::create_dir_all(&vm).unwrap();
    fs::write(
        vm.join("console.log"),
        "{\"stream\":\"stderr\",\"line\":\"iii jail: x\",\"ts_ms\":1}\nnot json\n",
    )
    .unwrap();
    assert_eq!(console_lines(home.path()), b"iii jail: x\n");
}

// Every stage a waiter can report (the supervisors and the jail drain codes
// they forward) reaches the harness error: Process::wait turns it into a boot
// error, the manager into io::Error::other, and its anyhow main prints
// `Error: {:?}` as its last line, after any line of the boot owner, which
// shares its stderr.
#[test]
fn every_stop_stage_is_the_managers_last_line() {
    let sources = [
        include_str!("../process.rs"),
        include_str!("../../sealed_start.rs"),
        include_str!("../../../cli/sealed_jail/drain.rs"),
    ];
    let stages: std::collections::BTreeSet<_> = sources
        .iter()
        .flat_map(|s| s.split('"'))
        .filter(|s| s.starts_with("sealed-stop/"))
        .collect();
    assert!(stages.len() >= 15, "{stages:?}");
    for stage in stages {
        let error = anyhow::Error::from(std::io::Error::other(super::super::boot_error(stage)));
        let said = format!("Error: sealed boot parent disconnected\nError: {error:?}\n");
        assert_eq!(
            manager_failure(
                std::os::unix::process::ExitStatusExt::from_raw(1 << 8),
                said.as_bytes()
            ),
            Some(format!("exit status: 1: Error: VM boot failed: {stage}"))
        );
    }
}

// `cleanup` yields the manager's failure, if any (see `manager_failure`).
pub(super) async fn finish(
    ctrl: &mut AsyncStream,
    deadline: Clock,
    pending: Option<StartCode>,
    cleanup: impl std::future::Future<Output = Result<Option<String>>>,
    session: Result<Value>,
) -> Result<()> {
    let failure = timeout_at(deadline, cleanup).await??;
    ensure!(Clock::now() < deadline, "cleanup deadline expired");
    if let Some(code) = pending {
        timeout_at(
            deadline,
            transmit(ctrl, json!(StartRefusal::StartFailed { code })),
        )
        .await??;
        anyhow::bail!("sealed start failed");
    }
    // The manager's failure first and the session's own error as its cause, so
    // the first lines of a failed run name both. Neither sends a receipt.
    let session = match (session, failure) {
        (Err(e), Some(m)) => return Err(e.context(format!("manager teardown failed: {m}"))),
        (Ok(_), Some(m)) => anyhow::bail!("manager teardown failed: {m}"),
        (session, None) => session,
    };
    timeout_at(deadline, async {
        transmit(ctrl, session?).await?;
        expect(ctrl, json!({"stage":"verified"})).await
    })
    .await?
}

#[tokio::test]
async fn forwarding_after_cleanup() -> Result<()> {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../tests/fixtures/worker_seal.json"))?;
    let req: WorkerStartSealedRequest = serde_json::from_value(fixture["start"].clone())?;
    let mut ready = fixture["ready"].clone();
    ready["boundary"] = json!(if cfg!(target_arch = "x86_64") {
        SealBoundary::Vm
    } else {
        SealBoundary::Jail
    });
    ready["run"]["vm_id"] = json!(vm_id(&req.state_key));
    ready["run"]["seal_id"] = json!(req.seal.seal_id);
    let mut wrong = ready.clone();
    wrong["run"]["vm_id"] = json!("different");
    let mut mixed = ready.clone();
    mixed["stage"] = json!("start-failed");
    mixed["code"] = json!(11);
    // Simulate a broken positive write, not a manager refusal. The writer
    // disarms first: even if it wrote only part of a frame there is no retry.
    let (mut ctrl, mut base) = AsyncStream::pair()?;
    ctrl.shutdown().await?;
    let (mut admin, _input) = AsyncStream::pair()?;
    let (mut output, mut delivery) = AsyncStream::pair()?;
    send_frame(&mut output, &ready).await?;
    let mut pending = None;
    let failed = forward_start(&mut ctrl, &mut admin, &mut delivery, &req, &mut pending).await;
    assert!(failed.is_err());
    assert!(pending.is_none());
    assert_eq!(base.read(&mut [0]).await?, 0);

    for (reply, expected) in [
        (Some(json!({"stage":"start-failed","code":11})), Some(11)),
        (Some(mixed), Some(14)),
        (Some(json!({"stage":"start-failed","code":25})), Some(14)),
        (None, Some(14)),
        (Some(wrong), Some(15)),
        (Some(ready.clone()), None),
    ] {
        let (mut ctrl, mut base) = AsyncStream::pair()?;
        let (mut admin, _input) = AsyncStream::pair()?;
        let (mut output, mut delivery) = AsyncStream::pair()?;
        if let Some(v) = reply {
            send_frame(&mut output, &v).await?;
        }
        drop(output);
        let mut pending = None;
        let result = forward_start(&mut ctrl, &mut admin, &mut delivery, &req, &mut pending).await;
        assert_eq!(result.is_err(), expected.is_some());
        if expected.is_none() {
            assert_eq!(
                receive::<Value>(&mut base).await?,
                json!({"stage":"started","boundary":ready["boundary"],"run":ready["run"]})
            );
        }
        let cleanup = async {
            assert_eq!(
                base.try_read(&mut [0]).unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            Ok(Some("exit status: 1".into())) // terminal nonzero, including a failure after readiness
        };
        assert!(
            finish(
                &mut ctrl,
                Clock::now() + Duration::from_secs(1),
                pending,
                cleanup,
                Err(anyhow::anyhow!("session failed"))
            )
            .await
            .is_err()
        );
        drop(ctrl);
        if let Some(n) = expected {
            assert_eq!(
                receive::<Value>(&mut base).await?,
                json!({"stage":"start-failed","code":n})
            );
        }
        assert_eq!(base.read(&mut [0]).await?, 0);
    }
    Ok(())
}

#[tokio::test]
async fn lost_evidence_or_unconfirmed_cleanup_fails_closed() -> Result<()> {
    let deadline = Clock::now() + Duration::from_secs(1);
    let (mut ctrl, mut base) = AsyncStream::pair()?;
    let refused = Some(StartCode::ManagerTransport);
    assert!(
        finish(
            &mut ctrl,
            deadline,
            refused,
            async { anyhow::bail!("wait failed") },
            Err(anyhow::anyhow!("failed"))
        )
        .await
        .is_err()
    );
    drop(ctrl);
    assert_eq!(base.read(&mut [0]).await?, 0);

    let (mut ctrl, mut base) = AsyncStream::pair()?;
    let expired = Clock::now();
    assert!(
        finish(
            &mut ctrl,
            expired,
            refused,
            std::future::pending(),
            Err(anyhow::anyhow!("failed"))
        )
        .await
        .is_err()
    );
    drop(ctrl);
    assert_eq!(base.read(&mut [0]).await?, 0);

    let (mut ctrl, base) = AsyncStream::pair()?;
    drop(base);
    let cleaned = std::cell::Cell::new(false);
    let cleanup = async {
        cleaned.set(true);
        Ok(Some("exit status: 1".into()))
    };
    assert!(
        finish(
            &mut ctrl,
            deadline,
            refused,
            cleanup,
            Err(anyhow::anyhow!("failed"))
        )
        .await
        .is_err()
    );
    assert!(cleaned.get());
    Ok(())
}

// R7 run 49629100227: the manager failed after a stop and the harness printed
// only "manager teardown failed". The order is the same here: the session
// lost its receipt, then the manager exited nonzero with its reason.
#[tokio::test]
async fn a_failed_teardown_names_the_managers_reason_and_the_session_error() -> Result<()> {
    let deadline = Clock::now() + Duration::from_secs(1);
    let stage = "exit status: 1: Error: VM boot failed: sealed-stop/cgroup-witness";
    let (mut ctrl, mut base) = AsyncStream::pair()?;
    let err = finish(
        &mut ctrl,
        deadline,
        None,
        async { Ok(Some(stage.to_string())) },
        Err(anyhow::anyhow!("early eof").context("stop status unread")),
    )
    .await
    .unwrap_err();
    assert_eq!(err.to_string(), format!("manager teardown failed: {stage}"));
    assert_eq!(
        err.chain().map(ToString::to_string).collect::<Vec<_>>()[1..],
        ["stop status unread", "early eof"]
    );
    let shown = format!("{err:?}");
    assert!(shown.starts_with(&format!("manager teardown failed: {stage}\n\nCaused by:\n")));
    // A completed session with a failed manager sends no receipt either.
    let err = finish(
        &mut ctrl,
        deadline,
        None,
        async { Ok(Some(stage.to_string())) },
        Ok(json!({"stage":"stopped"})),
    )
    .await
    .unwrap_err();
    assert_eq!(err.to_string(), format!("manager teardown failed: {stage}"));
    // Without a manager failure the session error is reported unchanged.
    let err = finish(
        &mut ctrl,
        deadline,
        None,
        async { Ok(None) },
        Err(anyhow::anyhow!("early eof")),
    )
    .await
    .unwrap_err();
    assert_eq!(format!("{err:?}"), "early eof");
    drop(ctrl);
    assert_eq!(base.read(&mut [0]).await?, 0);
    Ok(())
}
