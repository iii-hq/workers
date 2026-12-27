//! Everything between a connection and a worker that serves.
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::IIIClient;

use crate::config::DEFAULT_DATA_DIR;
use crate::functions::{self, Ctx};
use crate::manager::ManagerToken;
use crate::{IdentityError, configuration};

const RETRY: Duration = Duration::from_secs(15);

pub async fn start(iii: Arc<IIIClient>, manager: ManagerToken) -> anyhow::Result<Arc<Ctx>> {
    configuration::register(&iii)
        .await
        .map_err(anyhow::Error::msg)?;
    if let Err(IdentityError { message, .. }) = manager.prepare() {
        tracing::error!(
            message,
            "nobody can be turned off or on until this is fixed"
        );
    }
    let ctx = Arc::new(Ctx::new(
        configuration::fetch(&iii).await,
        manager,
        Arc::new(iii.clone()),
        &iii_worker_paths::project_path(DEFAULT_DATA_DIR),
    )?);
    functions::register(&iii, &ctx);
    functions::follow_connections(&iii, &ctx);
    let reload = configuration::follow(&iii, ctx.clone());
    reload.run().await;
    // Nobody gets in while the settings can't be read, and no event says when
    // they can be again.
    let waiting = ctx.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(RETRY).await;
            waiting.tidy();
            if waiting.unread() {
                reload.run().await;
            }
        }
    });
    Ok(ctx)
}
