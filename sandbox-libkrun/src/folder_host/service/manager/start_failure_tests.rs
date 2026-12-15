// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;

#[tokio::test]
async fn unauthorized_real_sessions_never_issue_ready() {
    let base = tempfile::tempdir().unwrap();
    let manager = WorkerVms::new(base.path().into(), Some("trusted".into()), vec![]);
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tests/fixtures/worker_seal.json")).unwrap();
    let mut req: WorkerStartSealedRequest =
        serde_json::from_value(fixture["start"].clone()).unwrap();
    req.auth = "wrong".into();
    for mounted in [false, true] {
        let (_admin, parent) = Socket::pair().unwrap();
        let (mut delivery, output) = Socket::pair().unwrap();
        let result = if mounted {
            manager
                .private_folder_session(req.clone(), Path::new("/fixture/notes"), parent, output)
                .await
        } else {
            manager
                .private_exact_session(req.clone(), parent, output)
                .await
        };
        assert!(result.is_err());
        let mut bytes = Vec::new();
        delivery.read_to_end(&mut bytes).await.unwrap();
        if mounted {
            assert!(bytes.is_empty(), "preflight does not disclose a reason");
        } else {
            assert_eq!(
                bytes,
                packet(&StartRefusal::StartFailed {
                    code: StartCode::Authorization
                })
                .unwrap()
            );
        }
    }
}

#[tokio::test]
async fn wait_precedes_report_and_cleanup_failure_survives_delivery() {
    for interrupt in [false, true] {
        let (mut admin, parent) = Socket::pair().unwrap();
        let (mut delivery, output) = Socket::pair().unwrap();
        let (release, gate) = tokio::sync::oneshot::channel::<()>();
        let wait = async {
            gate.await.unwrap();
            Err(io::ErrorKind::Interrupted.into())
        };
        let finish = after_wait(wait, Some(StartCode::Staging), parent, output);
        tokio::pin!(finish);
        assert!(futures::poll!(&mut finish).is_pending());
        assert!(
            matches!(delivery.try_read(&mut [0]), Err(e) if e.kind() == io::ErrorKind::WouldBlock)
        );
        if interrupt {
            admin.shutdown().await.unwrap();
        }
        release.send(()).unwrap();
        assert_eq!(finish.await.unwrap_err().kind(), io::ErrorKind::Interrupted);
        let mut bytes = Vec::new();
        delivery.read_to_end(&mut bytes).await.unwrap();
        if interrupt {
            assert!(bytes.is_empty());
        } else {
            assert_eq!(
                bytes,
                packet(&StartRefusal::StartFailed {
                    code: StartCode::Staging
                })
                .unwrap()
            );
        }
    }
}
