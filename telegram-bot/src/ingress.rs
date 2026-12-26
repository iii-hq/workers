//! Telegram update ingress supervisor — polling loop or webhook route.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use iii_sdk::ObserverHandle;
use iii_sdk::errors::Error;
use serde_json::json;
use tokio::time::{Duration, sleep, timeout};
use tokio_util::sync::CancellationToken;

use crate::channel::{is_not_taken, not_taken};
use crate::clients::{state, telegram};
use crate::config::{PollingConfig, UpdatesAdapter, WorkerConfig};
use crate::deps::{Deps, STATE_SCOPE};
use crate::functions::{self, webhook};
use crate::inbound::now_ms;
use crate::types::TelegramUpdate;

/// How long the webhook route may stay `pending` before `setWebhook` runs
/// anyway.
const ROUTE_READY_WAIT: Duration = Duration::from_secs(10);

/// How many updates one `getUpdates` gives, and so how far past an update that
/// waits the poller can see.
const BATCH: usize = 100;

/// Where the state keeps the updates handled past one that waits.
const HANDLED_KEY: &str = "poll:handled";

/// Start ingress for the initial config (called once at boot).
pub async fn start(deps: &Arc<Deps>) {
    let cfg = deps.cfg().await;
    apply_updates_adapter(deps, None, &cfg).await;
}

/// React to a config reload. `prev` is `None` on first boot (handled by [`start`]).
pub async fn apply_config_change(deps: &Arc<Deps>, prev: &WorkerConfig, next: &WorkerConfig) {
    if !ingress_changed(prev, next) {
        return;
    }
    apply_updates_adapter(deps, Some(prev), next).await;
}

fn ingress_changed(prev: &WorkerConfig, next: &WorkerConfig) -> bool {
    match (&prev.updates, &next.updates) {
        (UpdatesAdapter::Polling(_), UpdatesAdapter::Polling(_)) => false,
        (UpdatesAdapter::Webhook(a), UpdatesAdapter::Webhook(b)) => a != b,
        _ => true,
    }
}

async fn apply_updates_adapter(deps: &Arc<Deps>, _prev: Option<&WorkerConfig>, cfg: &WorkerConfig) {
    stop_poller(deps).await;

    match cfg.resolve_updates() {
        UpdatesAdapter::Polling(polling) => {
            // Stop Telegram POSTing *before* removing the route, so there is
            // no window where the route is gone but updates still arrive.
            if let Err(e) = telegram::delete_webhook(deps).await {
                tracing::warn!(error = %e, "deleteWebhook failed (may already be unset)");
            }
            dispose_webhook_route(deps).await;
            start_poller(deps.clone(), polling).await;
            tracing::info!("updates adapter: polling");
        }
        UpdatesAdapter::Webhook(webhook) => {
            let Some(url) = webhook.endpoint_url() else {
                tracing::warn!("updates adapter: webhook (base_url not set; ingress inactive)");
                return;
            };
            // The route must exist before Telegram is told to POST to it,
            // otherwise early updates hit an unserved path. If the http worker
            // refuses the route, leave it unset so the next reload retries and
            // skip setWebhook.
            if let Err(e) = ensure_webhook_route(deps).await {
                tracing::error!(error = %e, "webhook http route refused; skipping setWebhook");
                return;
            }
            match telegram::set_webhook(deps, &url, webhook.secret.as_deref()).await {
                Ok(()) => tracing::info!(url = %url, "updates adapter: webhook registered"),
                Err(e) => tracing::error!(error = %e, "setWebhook failed"),
            }
        }
    }
}

/// Observe `http::on-request` with the webhook ingress route if it is not
/// already held, retaining the [`ObserverHandle`] in [`Deps`]. Idempotent: a
/// second call while the route is held (e.g. a webhook→webhook URL change) is
/// a no-op, so the http worker never sees a duplicate route.
///
/// Waits up to [`ROUTE_READY_WAIT`] for the route to become active. A route
/// the http worker refuses (`HTTP_ROUTE_CONFLICT`) is disposed and returned as
/// the error; a route still `pending` (the http worker is not running) is kept
/// and serves once the http worker registers.
async fn ensure_webhook_route(deps: &Arc<Deps>) -> Result<(), Error> {
    let mut guard = deps.runtime.webhook_route.lock().await;
    if guard.is_some() {
        return Ok(());
    }
    let route = functions::observe_webhook_route(&deps.iii);
    let ready = timeout(ROUTE_READY_WAIT, route.ready()).await;
    match ready {
        Ok(Ok(())) => tracing::info!(
            api_path = crate::config::WEBHOOK_API_PATH,
            "webhook http route active"
        ),
        Ok(Err(e)) => {
            dispose(route).await;
            return Err(e);
        }
        Err(_) => tracing::warn!(
            api_path = crate::config::WEBHOOK_API_PATH,
            "webhook http route pending (is the http worker running?)"
        ),
    }
    *guard = Some(route);
    Ok(())
}

/// Remove the webhook ingress route if one is held. `take()` + `dispose()` is
/// mandatory — dropping an [`ObserverHandle`] does not dispose the observer,
/// so the route would stay live.
async fn dispose_webhook_route(deps: &Arc<Deps>) {
    let handle = deps.runtime.webhook_route.lock().await.take();
    if let Some(route) = handle {
        dispose(route).await;
        tracing::info!("webhook http route removed");
    }
}

async fn dispose(route: ObserverHandle) {
    if let Err(e) = route.dispose().await {
        tracing::warn!(error = %e, observer_id = route.id(), "webhook route dispose failed");
    }
}

async fn start_poller(deps: Arc<Deps>, _polling: PollingConfig) {
    let cancel = CancellationToken::new();
    let child_cancel = cancel.clone();
    let deps_for_task = deps.clone();
    let handle = tokio::spawn(async move {
        run_poller(deps_for_task, child_cancel).await;
    });

    let mut guard = deps.runtime.poller_cancel.lock().await;
    *guard = Some(cancel);
    drop(guard);

    let mut handle_guard = deps.runtime.poller_handle.lock().await;
    *handle_guard = Some(handle);
}

/// Stop the background poller and remove the webhook route on shutdown, so a
/// graceful restart starts from a clean slate rather than relying on engine-side
/// cleanup of a disconnected worker's observers.
pub async fn shutdown(deps: &Arc<Deps>) {
    stop_poller(deps).await;
    dispose_webhook_route(deps).await;
}

async fn stop_poller(deps: &Arc<Deps>) {
    let cancel = deps.runtime.poller_cancel.lock().await.take();
    if let Some(token) = cancel {
        token.cancel();
    }
    let handle = deps.runtime.poller_handle.lock().await.take();
    if let Some(h) = handle {
        let _ = h.await;
    }
}

/// Passing an update's id to `getUpdates` confirms it and everything before
/// it, so the offset stops at the first update nobody took (D-83). The ones
/// after it are handled once and remembered here, a restart included.
#[derive(Default)]
struct Handled {
    /// `None` until read from the state.
    ids: Option<BTreeSet<i64>>,
    stored: bool,
}

/// Two updates that must be handled in order: the messages of one chat. A press
/// or a reply to a message is an answer of its own, and holds nothing.
fn lane(update: &TelegramUpdate) -> Option<i64> {
    let message = update.message.as_ref()?;
    message
        .reply_to_message
        .is_none()
        .then_some(message.chat.id)
}

impl Handled {
    async fn load(&mut self, deps: &Deps) -> Result<&mut BTreeSet<i64>, Error> {
        if self.ids.is_none() {
            let timeout = deps.cfg().await.timeout_ms;
            let kept = state::get(&deps.iii, STATE_SCOPE, HANDLED_KEY, Some(timeout))
                .await
                .map_err(not_taken)?;
            self.stored = kept.is_array();
            self.ids = Some(serde_json::from_value(kept).unwrap_or_default());
        }
        Ok(self.ids.get_or_insert_default())
    }

    /// Handles what the batch brings and gives the next offset and whether
    /// something waits.
    async fn batch(
        &mut self,
        deps: &Deps,
        offset: i64,
        updates: Vec<TelegramUpdate>,
    ) -> Result<(i64, bool), Error> {
        let full = updates.len() >= BATCH;
        let handled = self.load(deps).await?;
        let last = updates.last().map_or(offset, |u| u.update_id);
        let (mut waiting, mut lanes) = (BTreeSet::new(), HashSet::new());
        let mut changed = false;
        for update in updates {
            let (id, lane) = (update.update_id, lane(&update));
            if handled.contains(&id) {
                continue;
            }
            if lane.is_some_and(|chat| lanes.contains(&chat)) {
                waiting.insert(id);
                continue;
            }
            match webhook::process_update_with_tracing(deps, update).await {
                Err(e) if is_not_taken(&e) => {
                    tracing::warn!(error = %e, update_id = id, "nobody took this update; Telegram keeps it");
                    waiting.insert(id);
                    lanes.extend(lane);
                    continue;
                }
                Err(e) => tracing::warn!(error = %e, "failed to process polled update"),
                Ok(()) => {}
            }
            handled.insert(id);
            changed = true;
        }
        // Behind a full batch there may be more, which only the offset shows.
        if full && let Some(id) = waiting.pop_first() {
            tracing::error!(
                update_id = id,
                "giving up on an update: {BATCH} are waiting"
            );
            deps.runtime.read_since.store(now_ms(), Ordering::Relaxed);
        }
        let next = waiting
            .first()
            .copied()
            .unwrap_or_else(|| advance_offset(offset, last));
        handled.retain(|id| *id >= next);
        let keep = json!(handled);
        let empty = handled.is_empty();
        if (changed && !empty) || (empty && self.stored) {
            let timeout = Some(deps.cfg().await.timeout_ms);
            let saved = if empty {
                state::delete(&deps.iii, STATE_SCOPE, HANDLED_KEY, timeout).await
            } else {
                state::set(&deps.iii, STATE_SCOPE, HANDLED_KEY, keep, timeout).await
            };
            match saved {
                Ok(_) => self.stored = !empty,
                Err(e) => tracing::warn!(error = %e, "could not keep the handled updates"),
            }
        }
        Ok((next, !waiting.is_empty()))
    }
}

async fn run_poller(deps: Arc<Deps>, cancel: CancellationToken) {
    let mut handled = Handled::default();
    let mut backoff_secs = 1u64;
    // An update that waits comes back at once: the wait is on this side, and
    // short, for the other chats go through it too.
    let mut retry_secs = 1u64;
    loop {
        if cancel.is_cancelled() {
            return;
        }

        let cfg = deps.cfg().await;
        let UpdatesAdapter::Polling(polling) = cfg.resolve_updates() else {
            return;
        };

        let offset = deps.runtime.poll_offset.load(Ordering::Relaxed);
        let timeout = polling.timeout_seconds.min(50);

        match telegram::get_updates_with_cancel(&deps, offset, timeout, Some(&cancel)).await {
            Ok(updates) => {
                if cancel.is_cancelled() {
                    return;
                }
                backoff_secs = 1;
                if updates.is_empty() {
                    continue;
                }
                let (next, waits) =
                    handled
                        .batch(&deps, offset, updates)
                        .await
                        .unwrap_or_else(|e| {
                            tracing::warn!(error = %e, "updates wait for the state");
                            (offset, true)
                        });
                deps.runtime.poll_offset.store(next, Ordering::Relaxed);
                if !waits {
                    retry_secs = 1;
                    continue;
                }
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = sleep(Duration::from_secs(retry_secs)) => {}
                }
                retry_secs = (retry_secs * 2).min(5);
            }
            Err(e) if e.to_string().contains("cancelled") => return,
            Err(e) => {
                tracing::warn!(error = %e, backoff_secs, "getUpdates failed");
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = sleep(Duration::from_secs(backoff_secs)) => {}
                }
                backoff_secs = (backoff_secs * 2).min(30);
            }
        }
    }
}

/// Advance offset after processing a batch (unit-tested).
pub fn advance_offset(current: i64, last_update_id: i64) -> i64 {
    last_update_id.saturating_add(1).max(current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{PollingConfig, WebhookConfig};

    #[test]
    fn advance_offset_moves_past_last_id() {
        assert_eq!(advance_offset(0, 42), 43);
        assert_eq!(advance_offset(50, 42), 50);
    }

    #[test]
    fn polling_timeout_change_does_not_restart_ingress() {
        let prev = WorkerConfig {
            bot_token: "t".into(),
            updates: UpdatesAdapter::Polling(PollingConfig {
                timeout_seconds: 50,
            }),
            ..WorkerConfig::default()
        };
        let next = WorkerConfig {
            updates: UpdatesAdapter::Polling(PollingConfig {
                timeout_seconds: 30,
            }),
            ..prev.clone()
        };
        assert!(!ingress_changed(&prev, &next));
    }

    #[test]
    fn adapter_swap_restarts_ingress() {
        let prev = WorkerConfig {
            bot_token: "t".into(),
            updates: UpdatesAdapter::Polling(PollingConfig::default()),
            ..WorkerConfig::default()
        };
        let next = WorkerConfig {
            updates: UpdatesAdapter::Webhook(WebhookConfig {
                base_url: "https://x".into(),
                secret: None,
            }),
            ..prev.clone()
        };
        assert!(ingress_changed(&prev, &next));
    }
}
