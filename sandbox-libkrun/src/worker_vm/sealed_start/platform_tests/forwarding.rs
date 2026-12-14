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

pub(super) fn normal_exit(status: std::process::ExitStatus) -> Result<bool> {
    Ok(status.code().context("manager did not exit normally")? == 0)
}

#[test]
fn only_normal_exits_can_finish_a_session() {
    use std::{os::unix::process::ExitStatusExt, process::ExitStatus};
    assert!(normal_exit(ExitStatus::from_raw(0)).unwrap());
    assert!(!normal_exit(ExitStatus::from_raw(1 << 8)).unwrap());
    assert!(normal_exit(ExitStatus::from_raw(libc::SIGKILL)).is_err());
}

pub(super) async fn finish(
    ctrl: &mut AsyncStream,
    deadline: Clock,
    pending: Option<StartCode>,
    cleanup: impl std::future::Future<Output = Result<bool>>,
    session: Result<Value>,
) -> Result<()> {
    let success = timeout_at(deadline, cleanup).await??;
    ensure!(Clock::now() < deadline, "cleanup deadline expired");
    if let Some(code) = pending {
        timeout_at(
            deadline,
            transmit(ctrl, json!(StartRefusal::StartFailed { code })),
        )
        .await??;
        anyhow::bail!("sealed start failed");
    }
    ensure!(success, "manager teardown failed");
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
            Ok(false) // terminal nonzero, including a failure after readiness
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
        Ok(false)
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
