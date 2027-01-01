//! Keep one observer of the calls that can open an item.

use std::collections::BTreeSet;
use std::sync::Arc;

use iii_sdk::{Capture, IIIClient, Source};
use serde_json::{Value, json};

use super::{LEGACY, ON_RESULT_ID, SHELL_FUNCTIONS};
use crate::deps::Deps;
use crate::observers::{Kept, keep};

fn filters(creators: &BTreeSet<String>) -> Value {
    let mut ids: BTreeSet<&str> = LEGACY.into_iter().chain(SHELL_FUNCTIONS).collect();
    ids.extend(creators.iter().map(String::as_str));
    json!({ "input.message.function_id": { "$in": ids } })
}

fn observe(iii: Arc<IIIClient>, filters: Value) -> Kept {
    keep(move || {
        iii.observe(
            Source::function("session::on-message-added")
                .filters(filters.clone())
                .capture([Capture::Output]),
            ON_RESULT_ID,
        )
    })
}

pub(super) async fn start(deps: &Arc<Deps>) {
    let mut changes = crate::discovery::subscribe_changes();
    let mut creators = deps.functions().await.creators.clone();
    let mut current = filters(&creators);
    let mut observer = observe(deps.iii.clone(), current.clone());
    let deps = Arc::downgrade(deps);
    tokio::spawn(async move {
        while changes.changed().await.is_ok() {
            let Some(deps) = deps.upgrade() else { break };
            let next = deps.functions().await.creators.clone();
            if creators == next {
                continue;
            }
            creators = next;
            let updated = filters(&creators);
            if updated != current {
                current = updated;
                let new = observe(deps.iii.clone(), current.clone());
                let old = std::mem::replace(&mut observer, new);
                tokio::spawn(async move {
                    if let Err(error) = old.dispose().await {
                        tracing::warn!(%error, "could not remove the old linked items observer");
                    }
                });
            }
        }
    });
}
