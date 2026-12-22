//! Shared handler dependencies: the engine client, the hot-swappable
//! store and config cells, and the event emitter. One struct for
//! functions, hooks, and extraction so a `data_dir` reload swaps the
//! store under every path at once.

use std::sync::Arc;

use iii_sdk::IIIClient;

use crate::config::WorkerConfig;
use crate::configuration::{ConfigCell, StoreCell};
use crate::events::Emitter;
use crate::store::Store;

/// Each router lookup of [`Deps::capture_config`]: the pre-generate hook waits
/// for it inside a 3 s harness timeout.
const HELD_TIMEOUT_MS: u64 = 500;

#[derive(Clone)]
pub struct Deps {
    pub hook_binding: Arc<crate::hook_binding::HookBinding>,
    pub iii: Arc<IIIClient>,
    pub store: StoreCell,
    pub config: ConfigCell,
    pub emitter: Arc<Emitter>,
    /// The kanban board's closed tickets: their lines are given to no turn.
    pub closed_tickets: crate::resolved::ClosedTickets,
}

impl Deps {
    /// Cheap refcount bump of the live store; never hold across a reload.
    pub async fn store(&self) -> Arc<Store> {
        self.store.read().await.clone()
    }

    pub async fn config(&self) -> Arc<WorkerConfig> {
        self.config.read().await.clone()
    }

    /// The configuration as capture reads it: extraction is off while
    /// local-only mode holds it back (no chat model runs on this machine), so
    /// a turn finished meanwhile is stepped past and never sent later. A
    /// router that does not answer holds nothing: the pass fails and retries.
    pub async fn capture_config(&self) -> Arc<WorkerConfig> {
        let cfg = self.config().await;
        if !(cfg.local_only && cfg.extraction_enabled) {
            return cfg;
        }
        match crate::extract::resolve_model(&self.iii, &cfg, HELD_TIMEOUT_MS).await {
            Err(crate::extract::NoModel::Held(_)) => Arc::new(WorkerConfig {
                extraction_enabled: false,
                ..WorkerConfig::clone(&cfg)
            }),
            _ => cfg,
        }
    }
}

/// Deps over a store in `dir` and no engine: with embeddings off in `cfg`,
/// nothing reaches the client.
#[cfg(test)]
pub(crate) fn offline_deps(dir: &std::path::Path, cfg: WorkerConfig) -> Deps {
    let iii = Arc::new(IIIClient::new("ws://127.0.0.1:1"));
    let store = Store::open(dir.to_path_buf()).unwrap();
    Deps {
        hook_binding: Arc::default(),
        emitter: Arc::new(Emitter::new(iii.clone())),
        iii,
        store: Arc::new(tokio::sync::RwLock::new(Arc::new(store))),
        config: Arc::new(tokio::sync::RwLock::new(Arc::new(cfg))),
        closed_tickets: Default::default(),
    }
}
