//! `widget::native-ui`: the scripts of the widgets, by their hash. The same
//! shape of a function by which every worker serves its screens
//! (`crates/native-ui`), with many bundles and no screen of its own: an app that
//! knows no widgets of agents ignores it, and one that does lists none.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::widgets::error::not_found;
use crate::widgets::functions::{About, Spec};
use crate::widgets::shelf::Version;
use crate::widgets::worker::Worker;
use iii_widget_compiler::sdk::TABLE;

pub const NATIVE_UI: &str = "widget::native-ui";

const ABOUT: About = About {
    id: NATIVE_UI,
    title: "Get a widget's script",
    says: "Internal: the script of a widget that an agent wrote, by the path cockpit::widgets::open gives.",
    agents: false,
};

/// A script, as a descriptor names one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Bundle {
    /// What widget::native-ui takes.
    pub path: String,
    /// sha256 of the script, in hex: what the app checks, and by which it keeps
    /// one script and one VM.
    pub hash: String,
    /// In bytes.
    pub size: usize,
}

impl Bundle {
    pub fn of(version: &Version) -> Self {
        Self {
            path: format!("widget/{}.js", version.hash),
            hash: version.hash.clone(),
            size: version.size,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BundleRequest {
    pub path: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct BundleResponse {
    pub content: String,
    pub hash: String,
    pub size: usize,
}

pub fn spec() -> Spec {
    Spec::new::<BundleRequest, BundleResponse>(ABOUT)
}

pub fn register(iii: &IIIClient, worker: &Arc<Worker>) -> FunctionRef {
    let spec = spec();
    let worker = worker.clone();
    let serve = move |asked: BundleRequest| {
        let worker = worker.clone();
        async move {
            let hash = asked.path.strip_prefix("widget/");
            let hash = hash.and_then(|name| name.strip_suffix(".js"));
            let hash = hash.ok_or_else(|| not_found("a path is widget/<hash>.js"))?;
            let hash = hash.to_string();
            let of = hash.clone();
            let content = worker.shelf(move |shelf| shelf.bundle(&of)).await?;
            Ok::<_, Error>(BundleResponse {
                size: content.len(),
                content,
                hash,
            })
        }
    };
    iii.register_function(
        NATIVE_UI,
        RegisterFunction::new_async(serve)
            .description(ABOUT.says)
            .metadata(json!({
                "title": ABOUT.title,
                "internal": true,
                // The least that any of the bundles needs. What each needs is
                // said with it, in cockpit::widgets::open.
                "native_ui": { "v": 1, "catalog": TABLE.since.least, "bundles": "many" },
            }))
            .request_format(json!(spec.request_schema))
            .response_format(json!(spec.response_schema)),
    )
}
