//! Boot sequence: builtin guard → build adapter → register
//! `state::on-changed` → restore persisted private-namespace claims →
//! register the state::* functions.

use std::sync::Arc;

use iii_sdk::{CallRequest, IIIClient};
use tokio::sync::RwLock;

use crate::adapters::{self, StateAdapter};
use crate::config::StateConfig;
use crate::functions::{self, ConfigCell, StateCtx};
use crate::on_changed::{self, ChangeEmitter, SdkChangeEmitter};

const LIST_WORKERS_FUNCTION_ID: &str = "engine::workers::list";
const BUILTIN_III_STATE_WORKER_ID: &str = "iii-state";

pub type ApplyLock = Arc<tokio::sync::Mutex<()>>;

pub struct BootHandle {
    pub ctx: Arc<StateCtx>,
    pub config: ConfigCell,
    pub apply_lock: ApplyLock,
}

impl BootHandle {
    pub async fn shutdown(&self) {
        // Flush pending dirty entries before destroy: the save loop's cadence
        // means a stop right after a write would otherwise lose up to one save
        // window. Only a hard kill (SIGKILL) can still lose that window.
        if let Err(err) = self.ctx.adapter.flush().await {
            tracing::warn!(error = ?err, "state adapter flush on shutdown failed");
        }
        let _ = self.ctx.adapter.destroy().await;
    }
}

pub async fn start(iii: Arc<IIIClient>, config: StateConfig) -> anyhow::Result<BootHandle> {
    guard_against_builtin_state(&iii).await?;

    let config = config.normalized();
    let adapter: Arc<dyn StateAdapter> = adapters::build_adapter(&config).await?;

    // The change events: a private function whose handler returns the
    // event, called after every committed write.
    let on_changed: Arc<dyn ChangeEmitter> = Arc::new(SdkChangeEmitter {
        iii: iii.clone(),
        function: on_changed::register(&iii),
    });

    // Private namespaces are CLAIMED at runtime (`state::claim-namespace`),
    // not configured: this starts empty and is refilled from the persisted
    // ledger below.
    let private = Arc::new(functions::PrivateNamespaces::default());
    let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(config)));
    let ctx = Arc::new(StateCtx {
        adapter,
        config: cell.clone(),
        on_changed,
        private,
    });
    // Restore namespaces claimed by earlier runs BEFORE the public state::*
    // functions exist: after a restart no call can reach a persisted private
    // scope while its reservation is still missing. An unreadable claims
    // ledger fails the boot instead of silently serving private scopes.
    functions::restore_persisted_claims(&iii, &ctx).await?;
    functions::register_functions(&iii, ctx.clone());

    // Injectable console UI: content function + one `ade::ui::asset`
    // observer per asset. The observers stay pending until an ADE worker
    // hosts the function; the content function is registered first so it
    // exists whenever the console calls it.
    crate::ui::register(&iii);

    // The native app for the iii app: one function serving its bundle, with
    // the descriptor the app lists workers by.
    crate::native_ui::register(&iii);

    Ok(BootHandle {
        ctx,
        config: cell,
        apply_lock: Arc::new(tokio::sync::Mutex::new(())),
    })
}

async fn guard_against_builtin_state(iii: &Arc<IIIClient>) -> anyhow::Result<()> {
    let workers_list = iii
        .call(CallRequest {
            function_id: LIST_WORKERS_FUNCTION_ID.to_string(),
            payload: serde_json::json!({}),
            action: None,
            timeout_ms: Some(5000),
        })
        .await
        .map_err(|e| anyhow::anyhow!("failed to query {LIST_WORKERS_FUNCTION_ID}: {e}"))?;

    if builtin_iii_state_active(&workers_list) {
        anyhow::bail!(
            "cannot start the state worker: the built-in iii-state worker is active and owns the \
             state::* functions. Remove iii-state from the engine \
             config (a config.yaml that doesn't list it won't run it), then start this worker. \
             If the builtin used a file_based kv store, point this worker's adapter at the same \
             file_path — the on-disk format is identical."
        );
    }
    Ok(())
}

fn builtin_iii_state_active(workers_list: &serde_json::Value) -> bool {
    workers_list
        .get("workers")
        .and_then(|w| w.as_array())
        .is_some_and(|workers| {
            workers.iter().any(|worker| {
                worker.get("id").and_then(|v| v.as_str()) == Some(BUILTIN_III_STATE_WORKER_ID)
                    || worker.get("name").and_then(|v| v.as_str())
                        == Some(BUILTIN_III_STATE_WORKER_ID)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_builtin_by_id() {
        let v = serde_json::json!({"workers": [{"id": "iii-state"}]});
        assert!(builtin_iii_state_active(&v));
    }

    #[test]
    fn detects_builtin_by_name() {
        let v = serde_json::json!({"workers": [{"id": "x", "name": "iii-state"}]});
        assert!(builtin_iii_state_active(&v));
    }

    #[test]
    fn absent_builtin_passes() {
        let v = serde_json::json!({"workers": [{"id": "iii-http"}]});
        assert!(!builtin_iii_state_active(&v));
    }

    #[test]
    fn empty_list_passes() {
        assert!(!builtin_iii_state_active(
            &serde_json::json!({"workers": []})
        ));
    }

    #[test]
    fn missing_key_passes() {
        assert!(!builtin_iii_state_active(&serde_json::json!({})));
    }
}
