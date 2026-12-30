//! Bridge to the `configuration` worker through the shared
//! `iii-config-client` crate: register the `kanban` entry (seeding only when
//! nothing is stored yet), fetch the authoritative value, and hot-apply each
//! `configuration::on-updated` update of it into the live [`crate::store::ConfigCell`].

use std::sync::Arc;

use iii_config_client::{EntrySpec, Reload};
use iii_sdk::CallRequest;
use serde_json::{Value, json};

use crate::config::{self, CONFIG_DESCRIPTION, CONFIG_ID, CONFIG_NAME, KanbanConfig};
use crate::functions::Ctx;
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

const TIMEOUT_MS: u64 = 5_000;

pub const RELOAD_FN_ID: &str = "kanban::on-config-change";

/// Keep the Kanban form family stable while using the Compose-assigned entry ID.
fn entry_spec(id: &'static str) -> EntrySpec {
    EntrySpec {
        id,
        form_id: CONFIG_ID,
        name: CONFIG_NAME,
        description: CONFIG_DESCRIPTION,
        schema: config::schema(),
        default_value: KanbanConfig::default().to_json(),
    }
}

/// Register the schema every boot; `seed` (a `--config` value) or the built-in
/// default becomes `initial_value` only when nothing is stored yet.
pub async fn register(ctx: &Ctx, seed: Option<Value>) -> Result<(), String> {
    let seed = seed.map(|value| config::normalize(&value).to_json());
    iii_config_client::ensure(&ctx.iii, &entry_spec(ctx.config_id), seed).await
}

/// The live value, repaired by [`config::normalize`]; the built-in default
/// when nothing is stored.
pub async fn fetch(ctx: &Ctx) -> Result<KanbanConfig, String> {
    Ok(iii_config_client::fetch(&ctx.iii, ctx.config_id)
        .await?
        .map(|value| config::normalize(&value))
        .unwrap_or_default())
}

/// Read the live value and put it in force, one at a time, so that an older one
/// never takes the place of a newer. The projects whose number of agents it
/// changes keep since when, right before: nobody reads the new number without.
/// The team board it names, if any, is followed ([`crate::remote`]).
pub async fn refresh(ctx: &Arc<Ctx>) -> Result<(), String> {
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = ONE_AT_A_TIME.lock().await;
    let next = fetch(ctx).await?;
    limits::keep(ctx, &config_snapshot(&ctx.config), &next).await;
    let remote = next.remote.clone();
    *ctx.config.write().unwrap_or_else(|p| p.into_inner()) = next;
    ctx.remote.apply(ctx, remote);
    // A new key prefix here can be what it waits for.
    ctx.remote.retry();
    Ok(())
}

/// [`refresh`], and tell the pages (`config.updated` on `kanban::on-change`).
async fn reload(ctx: &Arc<Ctx>) {
    match refresh(ctx).await {
        Ok(()) => {
            let board_file = config_snapshot(&ctx.config).board_file();
            tracing::info!(board_file = %board_file.display(), "kanban configuration reloaded");
            events::announce_reload(ctx).await;
        }
        Err(error) => {
            tracing::error!(error = %error, "kanban configuration reload failed; keeping previous config");
        }
    }
}

/// Change fields of the stored entry for a person, and take them up before
/// returning. The value is read raw: its `${VAR}` placeholders stay.
pub async fn change(
    ctx: &Arc<Ctx>,
    edit: impl FnOnce(&mut serde_json::Map<String, Value>),
) -> Result<(), String> {
    let call = async |function_id: &str, payload: Value| {
        ctx.iii
            .call(
                CallRequest {
                    function_id: function_id.to_string(),
                    payload,
                    action: None,
                    timeout_ms: Some(TIMEOUT_MS),
                }
                .namespace("default"),
            )
            .await
            .map_err(|error| format!("{function_id}: {error}"))
    };
    let stored = call(
        "configuration::get",
        json!({ "id": ctx.config_id, "raw": true }),
    )
    .await?;
    let mut value = match stored.get("value").cloned() {
        Some(Value::Object(value)) => value,
        _ => KanbanConfig::default()
            .to_json()
            .as_object()
            .cloned()
            .unwrap_or_default(),
    };
    edit(&mut value);
    call(
        "configuration::set",
        json!({ "id": ctx.config_id, "value": value }),
    )
    .await?;
    reload(ctx).await;
    Ok(())
}

/// Observe `configuration::on-updated` for the entry → [`reload`]. Call
/// `.run()` on the returned handle once right after to close the boot gap.
pub fn observe_reload(ctx: &Arc<Ctx>) -> Reload {
    let ctx = ctx.clone();
    iii_config_client::on_change(
        &ctx.iii.clone(),
        ctx.config_id,
        RELOAD_FN_ID,
        "Internal: re-read the kanban configuration after an operator change.",
        move || {
            let ctx = ctx.clone();
            async move { reload(&ctx).await }
        },
    )
}
