//! The functions this worker offers.
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use serde_json::{Value, json};

use crate::configuration::SharedConfig;
use crate::title::{self, TitleRequest, TitleResponse};

pub const TITLE_ID: &str = "writing::title";
const TITLE_DESC: &str = "Write a title for any text with the small writing model. Needs no \
conversation and stores nothing. The error code says what to do: writing/no_model, nothing could \
write now, try again later; writing/bad_answer, the model gave no usable title, keep your own; \
writing/invalid_request, the call is wrong. Can take up to 100 seconds.";

pub fn register(iii: &Arc<IIIClient>, config: SharedConfig) {
    let engine = iii.clone();
    let registration = RegisterFunction::new_async(move |payload: Value| {
        let (engine, config) = (engine.clone(), config.clone());
        async move {
            let request = title::parse(payload)?;
            let config = config.read().await.clone();
            let written = title::write(engine.as_ref(), &config, &request, now_ms()).await?;
            tracing::info!(kind = %request.kind, model = %written.model, "wrote a title");
            Ok::<TitleResponse, Error>(written)
        }
    });
    iii.register_function(
        TITLE_ID,
        registration
            .request_format(
                serde_json::to_value(schemars::schema_for!(TitleRequest))
                    .expect("the request schema serializes"),
            )
            .description(TITLE_DESC)
            .metadata(json!({ "title": "Write a title for a text" })),
    );
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}
