//! Bridge to the `configuration` worker (docs/sops/configuration.md).

use std::sync::Arc;

use iii_config_client::{EntrySpec, Reload};
use iii_sdk::IIIClient;
use serde_json::{Value, json};

use crate::config::{CONFIG_ID, IdentityConfig};
use crate::functions::Ctx;

pub const RELOAD_FN: &str = "identity::on-config-change";

/// The entry of this instance; the form stays [`CONFIG_ID`]'s.
pub fn config_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        std::env::var("III_CONFIG_NAME")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| CONFIG_ID.to_string())
    })
}

fn schema() -> Value {
    let mut schema = json!(schemars::schema_for!(IdentityConfig));
    schema["properties"]["provider"]["pattern"] = "^[a-z0-9-]{0,64}$".into();
    schema
}

pub async fn register(iii: &IIIClient, seed: Option<Value>) -> Result<(), String> {
    let spec = EntrySpec {
        id: config_id(),
        form_id: CONFIG_ID,
        name: "Identity",
        description: "Where people of a team come from, and which workers they reach.",
        schema: schema(),
        default_value: IdentityConfig::default().to_json(),
    };
    iii_config_client::ensure(iii, &spec, seed).await
}

pub async fn fetch(iii: &IIIClient) -> Result<IdentityConfig, String> {
    match iii_config_client::fetch(iii, config_id()).await? {
        Some(value) => IdentityConfig::from_json(&value),
        None => Ok(IdentityConfig::default()),
    }
}

/// Take up every change of the entry; one that cannot work is said and left.
pub fn observe(ctx: &Arc<Ctx>) -> Reload {
    let ctx = ctx.clone();
    iii_config_client::on_change(
        &ctx.iii.clone(),
        config_id(),
        RELOAD_FN,
        "Internal: re-read the identity configuration after an operator change.",
        move || {
            let ctx = ctx.clone();
            async move {
                match fetch(&ctx.iii).await {
                    Ok(next) => ctx.apply(next),
                    Err(error) => {
                        tracing::error!(error, "identity keeps the settings it has");
                    }
                }
            }
        },
    )
}
