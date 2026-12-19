//! Start order (ARCHITECTURE §4.6, the part this version implements): open the
//! database, load the configuration, register the functions and the console
//! page, clean the old worker's state. Provider discovery comes with the next
//! phase; until then the worker is `ready` with an empty inventory.

use std::path::Path;
use std::sync::{Arc, RwLock};

use iii_sdk::IIIClient;

use crate::config::{self, PolicyConfig, SharedPolicy};
use crate::ctx::Ctx;
use crate::store::Store;
use crate::types::RunState;

pub struct Booted {
    pub ctx: Arc<Ctx>,
    _reload: iii_config_client::Reload,
}

/// Resolves with the error that stopped `iii` for good (the engine refused the
/// registration: another instance holds this worker name). The process should exit.
pub async fn refused(iii: &IIIClient) -> iii_sdk::Error {
    loop {
        if let Some(error) = iii.fatal_error() {
            return error;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

pub async fn start(iii: Arc<IIIClient>, data_dir: &Path) -> anyhow::Result<Booted> {
    let store = Store::open(data_dir)?;
    tracing::info!(path = %store.path().display(), machine_id = %store.machine_id()?, "control-plane database ready");

    // The functions answer from the first moment (`status` is the reference
    // of the callers' checks); the configuration, which may wait for the
    // `configuration` worker, is read after them.
    let policy: SharedPolicy = Arc::new(RwLock::new(PolicyConfig::default()));
    let ctx = Arc::new(Ctx::new(store, policy.clone()));
    crate::functions::register_all(&iii, &ctx);
    crate::ui::register(&iii);

    match config::load(&iii).await {
        Ok(loaded) => *policy.write().unwrap_or_else(|e| e.into_inner()) = loaded,
        Err(error) => {
            tracing::error!(%error, "could not read the control-plane configuration; using the defaults")
        }
    }
    let reload = config::bind_reload(&iii, policy.clone());
    reload.run().await;

    // Never blocks the start: the old state is only garbage.
    let legacy = ctx.clone();
    let engine = iii.clone();
    tokio::spawn(async move { crate::legacy::cleanup(&engine, &legacy.store).await });

    ctx.set_state(RunState::Ready);
    Ok(Booted {
        ctx,
        _reload: reload,
    })
}
