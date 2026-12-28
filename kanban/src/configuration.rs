//! Bridge to the `configuration` worker through the shared
//! `iii-config-client` crate: register the `kanban` entry (seeding only when
//! nothing is stored yet), fetch the authoritative value, and hot-apply each
//! `configuration::on-updated` update of it into the live [`crate::store::ConfigCell`].

use std::sync::Arc;

use iii_config_client::{EntrySpec, Reload};
use iii_sdk::IIIClient;
use iii_sdk::fx::{Call, Fx};
use serde_json::Value;

use crate::config::{self, CONFIG_DESCRIPTION, CONFIG_ID, CONFIG_NAME, KanbanConfig};
use crate::functions::Ctx;
use crate::fx::{ConfigurationEnsure, ConfigurationGet, ConfigurationRegister};
use crate::store::config_snapshot;
use crate::{events, limits};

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
    iii_config_client::ensure(iii, &entry_spec(), seed)
        .fx::<Call<ConfigurationEnsure>>()
        .fx::<Call<ConfigurationGet>>()
        .fx::<Call<ConfigurationRegister>>()
        .await
}

/// The live value, repaired by [`config::normalize`]; the built-in default
/// when nothing is stored.
pub async fn fetch(iii: &IIIClient) -> Result<KanbanConfig, String> {
    Ok(iii_config_client::fetch(iii, config_id())
        .fx::<Call<ConfigurationGet>>()
        .await?
        .map(|value| config::normalize(&value))
        .unwrap_or_default())
}

/// Read the live value and put it in force, one at a time, so that an older one
/// never takes the place of a newer. The projects whose number of agents it
/// changes keep since when, right before: nobody reads the new number without.
pub async fn refresh(ctx: &Ctx) -> Result<(), String> {
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = ONE_AT_A_TIME.lock().await;
    let next = fetch(&ctx.iii).await?;
    limits::keep_noted(ctx, &config_snapshot(&ctx.config), &next).await;
    *ctx.config.write().unwrap_or_else(|p| p.into_inner()) = next;
    Ok(())
}

/// Observe `configuration::on-updated` for the entry → [`refresh`] → tell the
/// pages (`config.updated` on `kanban::on-change`). Call `.run()` on the
/// returned handle once right after to close the boot gap.
pub fn observe_reload(ctx: &Arc<Ctx>) -> Reload {
    let owner = ctx.clone();
    iii_config_client::on_change(
        &ctx.iii,
        config_id(),
        RELOAD_FN_ID,
        "Internal: re-read the kanban configuration after an operator change.",
        move || {
            let ctx = owner.clone();
            async move {
                match refresh(&ctx).await {
                    Ok(()) => {
                        let board_file = config_snapshot(&ctx.config).board_file();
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
