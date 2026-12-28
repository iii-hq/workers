//! The functions on the engine.
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde_json::{Value, json};

use crate::contract::{Reply, Request};
use crate::status::Status;
use crate::worker::Reader;

pub const WEB_FETCH: &str = "reader::web::fetch";
pub const STATUS: &str = "reader::status";

/// `reader::status` takes nothing.
#[derive(JsonSchema)]
pub struct Nothing {}

pub fn register(iii: &IIIClient, reader: &Arc<Reader>) {
    let own = reader.clone();
    iii.register_function(
        WEB_FETCH,
        // Read here and not by the SDK, whose errors quote the payload.
        RegisterFunction::new_async(move |payload: Value| {
            let reader = own.clone();
            async move { Ok::<Reply, Error>(reader.web_fetch(payload).await) }
        })
        .description("Internal: the page reader web::fetch asks when web's page_reader setting names this worker. Answers the text of a PDF or an office file, `timeout` while it is still reading, a failure with its own code, or {pass: true} for a link web reads as well by itself. Call web::fetch instead.")
        .request_format(schema::<Request>())
        .metadata(json!({ "internal": true })),
    );
    let own = reader.clone();
    iii.register_function(
        STATUS,
        RegisterFunction::new_async(move |_: Value| {
            let reader = own.clone();
            async move { Ok::<Status, Error>(reader.status().await) }
        })
        .description("Which kinds of links the page reader behind web::fetch can read now (pdf, document), and which worker to add for the other.")
        .request_format(schema::<Nothing>())
        .metadata(json!({ "title": "See which links can be read" })),
    );
}

fn schema<T: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).expect("a schema serializes")
}
