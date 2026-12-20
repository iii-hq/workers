//! "Needs you" in the channels (company view §1.7): the control plane decides
//! when to deliver, what goes (the closed list of `ChannelItem`) and who may
//! answer; a channel worker only carries it and says who answered.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use iii_sdk::IIIClient;
use tokio::sync::Notify;

use crate::ctx::Ctx;

/// The items whose state changed since the channels last looked.
#[derive(Default)]
pub struct State {
    changed: Mutex<BTreeSet<String>>,
    kick: Notify,
}

impl State {
    /// An attention item was set or cleared.
    pub fn item_changed(&self, item_id: &str) {
        self.changed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(item_id.to_owned());
        self.kick.notify_one();
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.changed.lock().unwrap_or_else(|e| e.into_inner()))
            .into_iter()
            .collect()
    }
}

/// Delivers and withdraws, one change at a time, as items change.
pub async fn run(ctx: Arc<Ctx>) {
    loop {
        ctx.channels.kick.notified().await;
        for _item in ctx.channels.take() {}
    }
}

/// `control-plane::channels::*`.
pub fn register(_iii: &IIIClient, _ctx: &Arc<Ctx>) {}
