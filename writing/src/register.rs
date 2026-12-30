//! The functions this worker offers.
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde_json::{Value, json};

use crate::ask;
use crate::configuration::SharedConfig;
use crate::draft::{self, DraftRequest, DraftResponse};
use crate::kinds::{self, KindsRequest, KindsResponse, Registry};
use crate::title::{self, TitleRequest, TitleResponse};

pub const TITLE_ID: &str = "writing::title";
const TITLE_DESC: &str = "Write a title for any text with the small writing model. Needs no \
conversation and stores nothing. With previous_title, the text is a conversation and the title is \
kept when it still fits. The error code says what to do: writing/no_model, nothing could \
write now, try again later; writing/bad_answer, the model gave no usable title, keep your own; \
writing/invalid_request, the call is wrong. Can take up to 100 seconds.";

pub const DRAFT_ID: &str = "writing::draft";
const DRAFT_DESC: &str = "Write a draft of a short text, such as a commit message or an email, \
from its material with the small writing model, in the person's style. kind is an id from \
writing::kinds; any other word needs instructions that say what to write. With previous and \
change, make a draft shorter or write it again. Sends and stores nothing. The error codes are \
those of writing::title, and writing/unknown_kind when no running worker brings the kind, or its \
writing_kind is invalid. Can take up to 105 seconds.";

pub const KINDS_ID: &str = "writing::kinds";
const KINDS_DESC: &str = "List the kinds of text writing::draft knows: those of the running \
workers, and those that only have saved settings (running: false). asks names every model that \
may get a text of a kind in scope, in order. Also names the model the \
person chose (model_chosen: true and chosen_model: null means that it can't be told now which), \
and the one that writes while none is chosen. refused names the writing_kind declarations that don't count, and \
why. complete: false means that the engine didn't answer and the list may be old.";

pub fn register(iii: &Arc<IIIClient>, config: SharedConfig) {
    let registry = Arc::new(Registry::default());

    let (engine, settings) = (iii.clone(), config.clone());
    let write_title = RegisterFunction::new_async(move |payload: Value| {
        let (engine, settings) = (engine.clone(), settings.clone());
        async move {
            let request = title::parse(payload)?;
            let config = settings.read().await.clone();
            let written = title::write(engine.as_ref(), &config, &request, now_ms()).await?;
            tracing::info!(kind = %request.kind, model = %written.model, "wrote a title");
            Ok::<TitleResponse, Error>(written)
        }
    });
    iii.register_function(
        TITLE_ID,
        write_title
            .request_format(schema::<TitleRequest>())
            .description(TITLE_DESC)
            .metadata(json!({ "title": "Write a title for a text" })),
    );

    let (engine, settings, known) = (iii.clone(), config.clone(), registry.clone());
    let write_draft = RegisterFunction::new_async(move |payload: Value| {
        let (engine, settings, known) = (engine.clone(), settings.clone(), known.clone());
        async move {
            let request = draft::parse(payload)?;
            let config = settings.read().await.clone();
            let written =
                draft::write(engine.as_ref(), &known, &config, &request, now_ms()).await?;
            tracing::info!(kind = %request.kind, model = %written.model, "wrote a draft");
            Ok::<DraftResponse, Error>(written)
        }
    });
    iii.register_function(
        DRAFT_ID,
        write_draft
            .request_format(schema::<DraftRequest>())
            .description(DRAFT_DESC)
            .metadata(json!({ "title": "Write a draft of a text" })),
    );

    let engine = iii.clone();
    let list_kinds = RegisterFunction::new_async(move |request: KindsRequest| {
        let (engine, settings, known) = (engine.clone(), config.clone(), registry.clone());
        async move {
            let config = settings.read().await.clone();
            let (listed, models) = tokio::join!(
                known.shown(engine.as_ref()),
                ask::named_models(engine.as_ref(), &config),
            );
            let scope = request.scope.unwrap_or_default();
            Ok::<KindsResponse, Error>(kinds::list(listed, &config, &scope, models))
        }
    });
    iii.register_function(
        KINDS_ID,
        list_kinds
            .description(KINDS_DESC)
            .metadata(json!({ "title": "List the kinds of text" })),
    );
}

/// A function that takes a raw `Value`, to answer a wrong call with its own
/// error code, still has to say what it expects.
fn schema<Request: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(Request)).expect("the request schema serializes")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}
