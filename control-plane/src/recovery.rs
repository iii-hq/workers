//! Snapshots on request (a gap, a new instance, a forced call) and, in the
//! recovery part of this module, what a snapshot says about what is missing.

use std::sync::Arc;

use iii_activity::now_ms;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::ctx::Ctx;
use crate::engine_provider::EngineProvider;
use crate::providers::{self, Discovery};
use crate::store::rows;

/// Takes the provider's `since_ms` for an incremental snapshot.
pub fn since_of(ctx: &Ctx, namespace: &str, provider: &str) -> Option<i64> {
    ctx.store
        .with_conn(|c| rows::provider_get(c, namespace, provider))
        .ok()
        .flatten()
        .and_then(|rec| rec.last_event_at.max(rec.last_snapshot_at))
}

/// Serves the resync asks: one snapshot per provider, providers in parallel.
pub async fn run_resync(ctx: Arc<Ctx>, mut asks: UnboundedReceiver<(String, String)>) {
    while let Some((namespace, provider)) = asks.recv().await {
        ctx.resync_started(&namespace, &provider);
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let since = since_of(&ctx, &namespace, &provider);
            match snapshot_and_reconcile(&ctx, &namespace, &provider, since).await {
                Ok(run) => tracing::debug!(%provider, applied = run.applied, "snapshot merged"),
                Err(error) => {
                    tracing::warn!(%provider, %error, "snapshot failed");
                    let _ = now_ms();
                }
            }
        });
    }
}

/// A snapshot of one provider and what it says about what is missing.
pub async fn snapshot_and_reconcile(
    ctx: &Arc<Ctx>,
    namespace: &str,
    provider: &str,
    since_ms: Option<i64>,
) -> Result<providers::SnapshotRun, String> {
    providers::snapshot(ctx, namespace, provider, since_ms).await
}

/// Phases 3 to 9 of the start (§4.6): discover and observe, snapshots in
/// parallel, merge, the internal provider.
pub async fn startup(ctx: &Arc<Ctx>, discovery: &Arc<Discovery>, internal: &Arc<EngineProvider>) {
    let found = discovery.run_once(ctx, false).await;
    let snapshots = found.iter().map(|provider| {
        let ctx = ctx.clone();
        let (namespace, name) = (provider.namespace.clone(), provider.provider.clone());
        async move {
            let since = since_of(&ctx, &namespace, &name);
            if let Err(error) = snapshot_and_reconcile(&ctx, &namespace, &name, since).await {
                tracing::warn!(provider = %name, %error, "startup snapshot failed");
            }
        }
    });
    futures_join_all(snapshots).await;
    internal.refresh(ctx).await;
}

async fn futures_join_all<F: std::future::Future<Output = ()> + Send + 'static>(
    futures: impl Iterator<Item = F>,
) {
    let handles: Vec<_> = futures.map(tokio::spawn).collect();
    for handle in handles {
        let _ = handle.await;
    }
}

/// The only periodic read of state (§4.6): a snapshot of every connected
/// provider every `reconcile.safety_interval_s`.
pub async fn safety_loop(ctx: Arc<Ctx>, discovery: Arc<Discovery>, internal: Arc<EngineProvider>) {
    let _ = &discovery;
    loop {
        let seconds = crate::config::current(&ctx.policy)
            .reconcile
            .safety_interval_s
            .max(1);
        tokio::time::sleep(std::time::Duration::from_secs(u64::from(seconds))).await;
        let started = std::time::Instant::now();
        let connected: Vec<_> = ctx
            .store
            .with_conn(rows::providers_all)
            .unwrap_or_default()
            .into_iter()
            .filter(|p| {
                p.status == "connected"
                    && !providers::INTERNAL_PROVIDERS.contains(&p.provider.as_str())
            })
            .collect();
        for provider in connected {
            let since = since_of(&ctx, &provider.namespace, &provider.provider);
            if let Err(error) =
                snapshot_and_reconcile(&ctx, &provider.namespace, &provider.provider, since).await
            {
                tracing::warn!(provider = %provider.provider, %error, "safety snapshot failed");
            }
        }
        internal.refresh(&ctx).await;
        crate::attention::expire_approvals(&ctx).await;
        ctx.record_reconcile(now_ms(), started.elapsed().as_millis() as u64);
    }
}
