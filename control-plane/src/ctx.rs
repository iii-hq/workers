//! What every function handler shares.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, RwLock};

use iii_sdk::{CallAction, CallRequest, IIIClient};
use tokio::sync::mpsc;

use crate::config::SharedPolicy;
use crate::ingest::{Applied, Emit};
use crate::resources::Resources;
use crate::store::Store;
use crate::types::RunState;

pub struct Ctx {
    pub store: Store,
    pub policy: SharedPolicy,
    pub iii: Arc<IIIClient>,
    /// What the last resource sample said.
    pub resources: Resources,
    /// What the federation keeps between announcements.
    pub federation: crate::federation::State,
    /// Items the channels have not looked at yet (company view §1.7).
    pub channels: crate::channels::State,
    /// What the chat through iii cloud keeps (company view §3).
    pub chat: crate::federation::chat::State,
    /// The person's other machines, as iii cloud last counted them.
    pub others: crate::federation::others::State,
    /// What the messages addressed to the person keep in memory.
    pub messages: crate::messages::State,
    /// The first line of the answers on the "Just started" list.
    pub started: crate::started::State,
    /// The items being answered from here, for the history to say who did it.
    pub answering: crate::attention::Answering,
    /// The approvals and questions being looked at, for what they say besides their line.
    pub asked: crate::attention::asked::State,
    state: RwLock<RunState>,
    /// `(finished at in ms, how long it took in ms)` of the last reconciliation.
    reconcile: Mutex<Option<(i64, u64)>>,
    /// Providers that need a snapshot (a gap, a new instance, a request).
    resync: mpsc::UnboundedSender<(String, String)>,
    pending: Mutex<HashSet<(String, String)>>,
    /// The harness's projects, until it says they changed.
    projects: Mutex<Option<Vec<serde_json::Value>>>,
}

/// How long events ahead of a gap may wait for the ones in between.
const GAP_GRACE: std::time::Duration = std::time::Duration::from_millis(1500);

impl Ctx {
    /// The receiver is consumed by [`crate::recovery::run_resync`].
    pub fn new(
        store: Store,
        policy: SharedPolicy,
        iii: Arc<IIIClient>,
    ) -> (Self, mpsc::UnboundedReceiver<(String, String)>) {
        let (resync, receiver) = mpsc::unbounded_channel();
        (
            Self {
                store,
                policy,
                iii,
                resources: Resources::default(),
                federation: crate::federation::State::default(),
                channels: crate::channels::State::default(),
                chat: crate::federation::chat::State::default(),
                others: crate::federation::others::State::default(),
                messages: crate::messages::State::default(),
                started: crate::started::State::default(),
                answering: crate::attention::Answering::default(),
                asked: crate::attention::asked::State::default(),
                state: RwLock::new(RunState::Starting),
                reconcile: Mutex::new(None),
                resync,
                pending: Mutex::new(HashSet::new()),
                projects: Mutex::new(None),
            },
            receiver,
        )
    }

    pub fn state(&self) -> RunState {
        *self.state.read().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_state(&self, state: RunState) {
        *self.state.write().unwrap_or_else(|e| e.into_inner()) = state;
    }

    pub fn last_reconcile(&self) -> Option<(i64, u64)> {
        *self.reconcile.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn record_reconcile(&self, at: i64, took_ms: u64) {
        *self.reconcile.lock().unwrap_or_else(|e| e.into_inner()) = Some((at, took_ms));
    }

    pub fn projects_cache(&self) -> Option<Vec<serde_json::Value>> {
        self.projects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_projects_cache(&self, projects: Vec<serde_json::Value>) {
        *self.projects.lock().unwrap_or_else(|e| e.into_inner()) = Some(projects);
    }

    pub fn clear_projects_cache(&self) {
        *self.projects.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Asks for a snapshot of one provider; repeated asks while one is
    /// waiting count once.
    pub fn request_resync(&self, namespace: &str, provider: &str) {
        let key = (namespace.to_owned(), provider.to_owned());
        let fresh = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        if fresh {
            let _ = self.resync.send(key);
        }
    }

    /// Called by the resync task when it starts a provider: later asks queue again.
    pub fn resync_started(&self, namespace: &str, provider: &str) {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(namespace.to_owned(), provider.to_owned()));
    }

    /// Sends what an applied change implies, only to what somebody observes,
    /// after the commit; and asks for the snapshot a gap needs.
    pub async fn publish(self: &Arc<Self>, namespace: &str, provider: &str, applied: Applied) {
        if applied.resync {
            self.request_resync(namespace, provider);
        }
        if applied.gap {
            self.check_gap_later(namespace, provider);
        }
        if let Some((item, said)) = &applied.answered {
            crate::attention::answered_there(self, item, *said).await;
        }
        let asked = crate::attention::asked::new_in(&applied.emits);
        self.send(applied.emits).await;
        // After it was told: the request never waits for what is learnt of it.
        for item in asked {
            crate::attention::asked::look(self, item);
        }
        self.followed(&applied.touched).await;
    }

    /// Events came ahead of a gap. Reordering fills it in a moment; one that
    /// stays means events were lost, and a snapshot repairs them.
    fn check_gap_later(self: &Arc<Self>, namespace: &str, provider: &str) {
        let (ctx, namespace, provider) = (self.clone(), namespace.to_owned(), provider.to_owned());
        tokio::spawn(async move {
            tokio::time::sleep(GAP_GRACE).await;
            let stays = ctx
                .store
                .with_conn(|c| crate::store::rows::provider_get(c, &namespace, &provider))
                .ok()
                .flatten()
                .is_some_and(|p| !p.beyond.is_empty());
            if stays {
                ctx.request_resync(&namespace, &provider);
            }
        });
    }

    /// What follows a commit that wrote `touched`: the items derived from the
    /// activities, the queue of admission, and the limits the policies watch.
    pub async fn followed(self: &Arc<Self>, touched: &[String]) {
        if touched.is_empty() {
            return;
        }
        crate::attention::scan(self, touched).await;
        crate::admission::promote(self).await;
        crate::policies::evaluate(self).await;
    }

    pub async fn send(&self, emits: Vec<Emit>) {
        // What the view shows may have changed (resource numbers alone do not count).
        let moved = emits.iter().any(|e| {
            !matches!(
                e.function,
                crate::resources::sample::SAMPLED
                    | crate::resources::sample::PRESSURE
                    | crate::federation::CHANGED
            )
        });
        if moved
            && self
                .policy
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .federation
                .sharing
        {
            self.federation.kick();
        }
        if emits.iter().any(|e| e.function == crate::ingest::FINISHED) {
            self.started.kick();
        }
        for emit in &emits {
            if emit.function == crate::ingest::ATTENTION
                && let Some(item) = emit.payload["item_id"].as_str()
            {
                self.channels.item_changed(item);
                self.chat.item_changed(item);
            }
        }
        for emit in emits {
            if !self.iii.is_observed(emit.function) {
                continue;
            }
            let request = CallRequest {
                function_id: emit.function.to_owned(),
                payload: emit.payload,
                action: Some(CallAction::Void),
                timeout_ms: None,
            };
            if let Err(error) = self.iii.call(request).await {
                tracing::warn!(function_id = emit.function, %error, "event call failed");
            }
        }
    }
}
