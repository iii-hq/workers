//! Where the providers behind memory's model calls run, as llm-router reports
//! it. Local-only mode trusts nothing else: a provider that does not say is
//! treated as remote.

use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const EMBED_PROVIDERS_FN: &str = "router::embed::providers";

/// Where a provider runs the requests it gets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Locality {
    /// On this machine.
    Local,
    /// Somewhere else.
    Remote,
    /// The router cannot tell. Treat it as remote.
    #[default]
    Unknown,
}

impl Locality {
    /// The `locality` of a router row; absent (an older router) or unread is
    /// `Unknown`.
    pub(crate) fn of(value: &Value) -> Self {
        Self::deserialize(value).unwrap_or_default()
    }

    /// Completes "`<provider>` ..." for a provider local-only mode refuses.
    pub(crate) fn why_not_local(self) -> &'static str {
        match self {
            Self::Local => "runs on this machine",
            Self::Remote => "is a remote provider",
            Self::Unknown => "does not say where it runs",
        }
    }
}

/// One provider that can embed, a row of `router::embed::providers`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct EmbedProvider {
    pub id: String,
    pub display_name: String,
    pub registered: bool,
    pub configured: bool,
    #[serde(default)]
    pub locality: Locality,
}

/// The reply of `router::embed::providers`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub(crate) struct EmbedProviders {
    pub providers: Vec<EmbedProvider>,
    #[serde(default)]
    pub automatic: Option<String>,
    #[serde(default)]
    pub waiting: Vec<String>,
}

/// The providers that can embed now and the one an automatic pick reaches. A
/// router that answers this also honours `local_only` on `router::embed`; an
/// older one would ignore the field and call a remote provider.
pub(crate) async fn embed_providers(
    iii: &IIIClient,
    local_only: bool,
    timeout_ms: u64,
) -> Result<EmbedProviders, String> {
    let reply = iii
        .call(CallRequest {
            function_id: EMBED_PROVIDERS_FN.into(),
            payload: json!({ "local_only": local_only }),
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
        .map_err(|e| match &e {
            Error::Remote { code, .. } if code == "function_not_found" => {
                "llm-router does not say which providers embed; start or update it".to_string()
            }
            _ => format!("{EMBED_PROVIDERS_FN}: {e}"),
        })?;
    serde_json::from_value(reply).map_err(|e| format!("{EMBED_PROVIDERS_FN}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locality_the_router_does_not_report_is_unknown() {
        for (value, want) in [
            (json!("local"), Locality::Local),
            (json!("remote"), Locality::Remote),
            (json!("unknown"), Locality::Unknown),
            (json!("lan"), Locality::Unknown),
            (Value::Null, Locality::Unknown),
        ] {
            assert_eq!(Locality::of(&value), want, "{value}");
        }
    }
}
