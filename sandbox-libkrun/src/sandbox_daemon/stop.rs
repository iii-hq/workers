use crate::sandbox_daemon::{
    errors::SandboxError, overlay::remove_sandbox, registry::SandboxRegistry,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use uuid::Uuid;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StopRequest {
    pub sandbox_id: String,
    /// Block until the VM is fully reaped before returning.
    #[serde(default)]
    pub wait: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StopResponse {
    pub sandbox_id: String,
    pub stopped: bool,
}

/// How long a stop with `wait` waits for the one that came first: less than the default timeout
/// of a call, 30 s.
const OTHER_STOP: Duration = Duration::from_secs(25);

#[async_trait::async_trait]
pub trait VmStopper: Send + Sync + 'static {
    async fn stop(&self, vm_pid: u32) -> Result<(), SandboxError>;
}

pub async fn handle_stop<S: VmStopper>(
    req: StopRequest,
    registry: &SandboxRegistry,
    stopper: &S,
) -> Result<StopResponse, SandboxError> {
    let id = Uuid::parse_str(&req.sandbox_id).map_err(|_| {
        SandboxError::InvalidRequest(format!(
            "sandbox_id is not a valid UUID: {}",
            req.sandbox_id
        ))
    })?;
    let state = registry.get(id).await?;
    if state.stopped {
        // Another stop ends this sandbox, and its directory can still be there.
        let removed = async {
            while registry.get(id).await.is_ok() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        if req.wait {
            let _ = tokio::time::timeout(OTHER_STOP, removed).await;
        }
        return Ok(StopResponse {
            sandbox_id: id.to_string(),
            stopped: true,
        });
    }
    if let Some(pid) = state.vm_pid {
        stopper.stop(pid).await?;
    }
    registry.mark_stopped(id).await;
    remove_sandbox(id).await;
    registry.remove(id).await;
    Ok(StopResponse {
        sandbox_id: id.to_string(),
        stopped: true,
    })
}

/// Stop every live sandbox and remove its directory, for a graceful exit: the
/// lifeline ends the VMs anyway, but only this cleans `overlay::sandbox_root`.
pub async fn stop_all<S: VmStopper>(registry: &SandboxRegistry, stopper: &S) {
    let states = registry.list().await;
    futures::future::join_all(states.into_iter().map(|state| async move {
        if let Some(pid) = state.vm_pid {
            let _ = stopper.stop(pid).await;
        }
        remove_sandbox(state.id).await;
        registry.remove(state.id).await;
    }))
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox_daemon::overlay::OverlayLayout;
    use crate::sandbox_daemon::registry::SandboxState;

    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct FakeStopper {
        called: Arc<AtomicBool>,
    }
    #[async_trait::async_trait]
    impl VmStopper for FakeStopper {
        async fn stop(&self, _pid: u32) -> Result<(), SandboxError> {
            self.called.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    fn state(id: Uuid) -> SandboxState {
        let mut s = crate::sandbox_daemon::registry::sandbox_state_for_test(id);
        s.vm_pid = Some(1234);
        s
    }

    /// A second stop with `wait` ends only after the first one removed the sandbox.
    #[tokio::test(start_paused = true)]
    async fn a_second_stop_with_wait_waits_for_the_first() {
        let reg = SandboxRegistry::new();
        let id = Uuid::new_v4();
        reg.insert(state(id)).await;
        reg.mark_stopped(id).await;
        let stopper = FakeStopper {
            called: Arc::new(AtomicBool::new(false)),
        };
        let again = |wait| {
            let sandbox_id = id.to_string();
            handle_stop(StopRequest { sandbox_id, wait }, &reg, &stopper)
        };
        assert!(again(false).await.unwrap().stopped);
        let removed = AtomicBool::new(false);
        let (answer, ()) = tokio::join!(
            async {
                let answer = again(true).await;
                (answer, removed.load(Ordering::SeqCst))
            },
            async {
                tokio::time::sleep(Duration::from_secs(5)).await;
                removed.store(true, Ordering::SeqCst);
                reg.remove(id).await;
            }
        );
        assert!(answer.0.unwrap().stopped);
        assert!(answer.1, "it ended before the sandbox was removed");
    }

    /// A graceful exit stops every sandbox and leaves no dir behind.
    #[tokio::test]
    async fn stop_all_stops_every_sandbox_and_removes_its_dir() {
        let reg = SandboxRegistry::new();
        let ids = [Uuid::new_v4(), Uuid::new_v4()];
        for id in ids {
            OverlayLayout::for_sandbox(id).ensure_dirs().unwrap();
            reg.insert(state(id)).await;
        }
        let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let stopper = FlakyStopper {
            fail_once: AtomicBool::new(false),
            call_count: calls.clone(),
        };

        stop_all(&reg, &stopper).await;

        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(reg.count().await, 0);
        for id in ids {
            assert!(!OverlayLayout::for_sandbox(id).base().exists());
        }
    }

    #[tokio::test]
    async fn stop_happy_path_marks_and_calls_stopper() {
        let reg = SandboxRegistry::new();
        let id = Uuid::new_v4();
        reg.insert(state(id)).await;
        let called = Arc::new(AtomicBool::new(false));
        let stopper = FakeStopper {
            called: called.clone(),
        };
        let resp = handle_stop(
            StopRequest {
                sandbox_id: id.to_string(),
                wait: true,
            },
            &reg,
            &stopper,
        )
        .await
        .unwrap();
        assert!(resp.stopped);
        assert!(called.load(Ordering::SeqCst));
        assert!(reg.get(id).await.is_err());
    }

    struct FlakyStopper {
        fail_once: AtomicBool,
        call_count: Arc<std::sync::atomic::AtomicU32>,
    }
    #[async_trait::async_trait]
    impl VmStopper for FlakyStopper {
        async fn stop(&self, _pid: u32) -> Result<(), SandboxError> {
            self.call_count.fetch_add(1, Ordering::SeqCst);
            if self.fail_once.swap(false, Ordering::SeqCst) {
                return Err(SandboxError::BootFailed("transient stop failure".into()));
            }
            Ok(())
        }
    }

    #[tokio::test]
    async fn stop_error_preserves_state_and_retry_converges() {
        let reg = SandboxRegistry::new();
        let id = Uuid::new_v4();
        reg.insert(state(id)).await;
        let call_count = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let stopper = FlakyStopper {
            fail_once: AtomicBool::new(true),
            call_count: call_count.clone(),
        };

        let err = handle_stop(
            StopRequest {
                sandbox_id: id.to_string(),
                wait: true,
            },
            &reg,
            &stopper,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, SandboxError::BootFailed(_)));
        let after_fail = reg
            .get(id)
            .await
            .expect("entry must remain after failed stop");
        assert!(
            !after_fail.stopped,
            "stopped flag must not be set when stopper.stop returned Err"
        );

        let resp = handle_stop(
            StopRequest {
                sandbox_id: id.to_string(),
                wait: true,
            },
            &reg,
            &stopper,
        )
        .await
        .unwrap();
        assert!(resp.stopped);
        assert_eq!(
            call_count.load(Ordering::SeqCst),
            2,
            "retry must invoke stopper again"
        );
        assert!(
            reg.get(id).await.is_err(),
            "registry entry must be removed after successful retry"
        );
    }

    #[tokio::test]
    async fn stop_nonexistent_returns_s002() {
        let reg = SandboxRegistry::new();
        let stopper = FakeStopper {
            called: Arc::new(AtomicBool::new(false)),
        };
        let err = handle_stop(
            StopRequest {
                sandbox_id: Uuid::new_v4().to_string(),
                wait: false,
            },
            &reg,
            &stopper,
        )
        .await
        .unwrap_err();
        assert_eq!(err.code().as_str(), "S002");
    }
}
