//! The `identity` entry in the `configuration` worker: declared once, read at
//! the start and again whenever it changes.
use std::sync::Arc;

use iii_config_client::{EntrySpec, Reload};
use iii_sdk::IIIClient;

use crate::config::{CONFIG_DESCRIPTION, CONFIG_ID, CONFIG_NAME, IdentityConfig};
use crate::functions::Ctx;

pub const RELOAD_FN_ID: &str = "identity::on-config-change";

/// `III_CONFIG_NAME` when Compose assigns one.
fn config_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        std::env::var("III_CONFIG_NAME")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| CONFIG_ID.to_owned())
    })
}

pub async fn register(iii: &IIIClient) -> Result<(), String> {
    let spec = EntrySpec {
        id: config_id(),
        form_id: CONFIG_ID,
        name: CONFIG_NAME,
        description: CONFIG_DESCRIPTION,
        schema: IdentityConfig::schema(),
        default_value: IdentityConfig::default().to_json(),
    };
    iii_config_client::ensure(iii, &spec, None).await
}

pub async fn fetch(iii: &IIIClient) -> Result<IdentityConfig, String> {
    match iii_config_client::fetch(iii, config_id()).await? {
        Some(value) => IdentityConfig::from_json(&value),
        None => Ok(IdentityConfig::default()),
    }
}

/// Run the returned handle once at the start, for a change made before the
/// observer was there.
pub fn follow(iii: &Arc<IIIClient>, ctx: Arc<Ctx>) -> Reload {
    let engine = iii.clone();
    iii_config_client::on_change(
        iii,
        config_id(),
        RELOAD_FN_ID,
        "Internal: read the identity settings again after a change.",
        move || {
            let (engine, ctx) = (engine.clone(), ctx.clone());
            async move { ctx.apply(fetch(&engine).await) }
        },
    )
}
