//! The functions on the engine.
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde_json::{Value, json};

use crate::config::Live;
use crate::connection::Atlassian;
use crate::status::{self, Status};

pub const STATUS: &str = "atlassian::status";

pub struct Ctx {
    pub live: Arc<Live>,
    pub atlassian: Atlassian,
}

/// `atlassian::status` takes nothing.
#[derive(JsonSchema)]
pub struct Nothing {}

pub fn register(iii: &IIIClient, ctx: &Arc<Ctx>) {
    let own = ctx.clone();
    iii.register_function(
        STATUS,
        RegisterFunction::new_async(move |_: Value| {
            let ctx = own.clone();
            async move { Ok::<Status, Error>(status::status(&ctx.live, &ctx.atlassian).await) }
        })
        .description("The Atlassian sites in the settings, and whether each one's API token works now. For one that doesn't, what is wrong and what the person can do. Asks each site once.")
        .request_format(schema::<Nothing>())
        .metadata(json!({ "title": "See which sites work" })),
    );
}

fn schema<T: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).expect("a schema serializes")
}
