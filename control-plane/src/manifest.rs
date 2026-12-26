//! `--manifest`: the functions this worker registers, with their schemas.
//! Kept to the identity and the policy schema; the engine shows the full list
//! once the worker runs.

use serde_json::{Value, json};

use crate::config::PolicyConfig;

pub fn build_manifest() -> Value {
    json!({
        "name": "control-plane",
        "version": env!("CARGO_PKG_VERSION"),
        "configuration": { "id": crate::config::CONFIG_ID, "schema": PolicyConfig::json_schema() },
    })
}
