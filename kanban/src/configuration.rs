//! Bridge to the `configuration` worker through the shared
//! `iii-config-client` crate: register the `kanban` entry (seeding only when
//! nothing is stored yet), fetch the authoritative value, and hot-apply each
//! `configuration::on-updated` update of it into the live [`ConfigCell`].

use std::sync::Arc;

use iii_config_client::{EntrySpec, Reload};
use iii_sdk::IIIClient;
use serde_json::Value;

use crate::config::{self, CONFIG_DESCRIPTION, CONFIG_ID, CONFIG_NAME, KanbanConfig};
use crate::events;
use crate::functions::Ctx;
use crate::store::ConfigCell;

/// Process-stable entry identity; the form family remains CONFIG_ID.
pub fn config_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        std::env::var("III_CONFIG_NAME")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| CONFIG_ID.to_string())
    })
    .as_str()
}

pub const RELOAD_FN_ID: &str = "kanban::on-config-change";

/// Keep the Kanban form family stable while using the Compose-assigned entry ID.
fn entry_spec() -> EntrySpec {
    EntrySpec {
        id: config_id(),
        form_id: CONFIG_ID,
        name: CONFIG_NAME,
        description: CONFIG_DESCRIPTION,
        schema: config::schema(),
        default_value: KanbanConfig::default().to_json(),
    }
}

/// Register the schema every boot; `seed` (a `--config` value) or the built-in
/// default becomes `initial_value` only when nothing is stored yet.
pub async fn register(iii: &IIIClient, seed: Option<Value>) -> Result<(), String> {
    let seed = seed.map(|value| config::normalize(&value).to_json());
    iii_config_client::ensure(iii, &entry_spec(), seed).await
}

/// The live value, repaired by [`config::normalize`]; the built-in default
/// when nothing is stored.
pub async fn fetch(iii: &IIIClient) -> Result<KanbanConfig, String> {
    Ok(iii_config_client::fetch(iii, config_id())
        .await?
        .map(|value| config::normalize(&value))
        .unwrap_or_default())
}

fn swap(cell: &ConfigCell, next: KanbanConfig) {
    *cell.write().unwrap_or_else(|p| p.into_inner()) = next;
}

/// Observe `configuration::on-updated` for the entry → refetch → swap the
/// cell → follow its team board, if any ([`crate::remote`]) → tell the pages
/// (`config.updated` on `kanban::on-change`). Call `.run()` on the returned
/// handle once right after to close the boot gap.
pub fn observe_reload(ctx: &Arc<Ctx>) -> Reload {
    let ctx = ctx.clone();
    iii_config_client::on_change(
        &ctx.iii.clone(),
        config_id(),
        RELOAD_FN_ID,
        "Internal: re-read the kanban configuration after an operator change.",
        move || {
            let ctx = ctx.clone();
            async move {
                match fetch(&ctx.iii).await {
                    Ok(next) => {
                        let board_file = next.board_file();
                        let remote = next.remote.clone();
                        if remote.is_some() && !next.dispatch.is_empty() {
                            tracing::warn!(
                                "dispatch rules run where the board is; the ones here are not used"
                            );
                        }
                        swap(&ctx.config, next);
                        ctx.remote.apply(&ctx, remote);
                        tracing::info!(board_file = %board_file.display(), "kanban configuration reloaded");
                        events::emit_config_updated(&ctx.iii).await;
                    }
                    Err(error) => {
                        tracing::error!(error = %error, "kanban configuration reload failed; keeping previous config");
                    }
                }
            }
        },
    )
}
