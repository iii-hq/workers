//! Every function of the worker, listed once: [`every`] registers them on the
//! engine, and gives `tests/schemas.rs` their schemas.

pub mod agents;
pub mod arrange;
pub mod block;
pub mod boards;
pub mod canvases;
mod disk;
pub mod export;
pub mod files;
mod handing;
pub mod list;
pub mod looks;
pub mod notes;
pub mod pictures;
mod places;
pub mod rounds;
pub mod settings;
mod taking;
pub mod view;

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use schemars::schema::{InstanceType, RootSchema, SchemaObject};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::caller::{Caller, SAYS};
use crate::error::{Res, bad, codes, refuse};
use crate::worker::Worker;

pub const FILE: &str = "canvas::file";

/// What a person alone does. The gate denies them to agents by
/// `iii-permissions.yaml`, and this worker to any call that says it is an
/// agent's, whichever way it came.
pub const PERSONS: [&str; 7] = [
    "canvas::delete",
    "canvas::settings",
    "canvas::hand",
    "canvas::notes::edit",
    "canvas::notes::remove",
    "canvas::notes::send",
    "canvas::pictures",
];

/// Where the functions are written down.
pub trait Book {
    /// `title` is what a person calls it, and `about` is for agents.
    fn function<Req, Resp, Fut>(
        &mut self,
        id: &'static str,
        title: &'static str,
        about: &'static str,
        serve: fn(Arc<Worker>, Req) -> Fut,
    ) where
        Req: DeserializeOwned + JsonSchema + Send + 'static,
        Resp: Serialize + JsonSchema + Send + 'static,
        Fut: Future<Output = Res<Resp>> + Send + 'static;
}

/// All of them, in the order a person would look for one.
pub fn every(book: &mut impl Book) {
    canvases::write_down(book);
    list::write_down(book);
    arrange::write_down(book);
    boards::write_down(book);
    looks::write_down(book);
    rounds::write_down(book);
    notes::write_down(book);
    agents::write_down(book);
    export::write_down(book);
    files::write_down(book);
    pictures::write_down(book);
    settings::write_down(book);
}

struct Engine<'a> {
    iii: &'a IIIClient,
    worker: &'a Arc<Worker>,
}

impl Book for Engine<'_> {
    fn function<Req, Resp, Fut>(
        &mut self,
        id: &'static str,
        title: &'static str,
        about: &'static str,
        serve: fn(Arc<Worker>, Req) -> Fut,
    ) where
        Req: DeserializeOwned + JsonSchema + Send + 'static,
        Resp: Serialize + JsonSchema + Send + 'static,
        Fut: Future<Output = Res<Resp>> + Send + 'static,
    {
        let worker = self.worker.clone();
        let handler = move |payload: Value| {
            let answer = answer(id, worker.clone(), serve, payload);
            async move { answer.await.map_err(Error::from) }
        };
        self.iii.register_function(
            id,
            RegisterFunction::new_async(handler)
                .description(about)
                .metadata(json!({ "title": title }))
                .request_format(json!(asks::<Req>(id)))
                .response_format(json!(schema_of::<Resp>())),
        );
    }
}

/// Serves one call: what came over the wire, and what goes back.
pub async fn answer<Req, Resp, Fut>(
    id: &str,
    worker: Arc<Worker>,
    serve: fn(Arc<Worker>, Req) -> Fut,
    mut payload: Value,
) -> Res<Value>
where
    Req: DeserializeOwned + JsonSchema,
    Resp: Serialize,
    Fut: Future<Output = Res<Resp>>,
{
    let caller = Caller::of_call(&payload)?;
    if caller.agent && PERSONS.contains(&id) {
        return Err(refuse(
            codes::FORBIDDEN,
            format!("{id} is for a person to do: ask them"),
        ));
    }
    if id != FILE
        && let Some(fields) = payload.as_object_mut()
    {
        fields.remove(SAYS);
    }
    let answer = caller.serve(serve(worker, read(id, payload)?)).await?;
    serde_json::to_value(answer).map_err(|error| refuse(codes::BROKEN, error.to_string()))
}

pub fn register(iii: &IIIClient, worker: &Arc<Worker>) {
    every(&mut Engine { iii, worker });
}

/// The request, or where it is wrong and what goes there.
fn read<Req: DeserializeOwned + JsonSchema>(id: &str, mut payload: Value) -> Res<Req> {
    match &mut payload {
        Value::Null => payload = json!({}),
        // The engine's own marks, such as `_caller_worker_id`.
        Value::Object(fields) => fields.retain(|name, _| !name.starts_with('_')),
        _ => {}
    }
    serde_path_to_error::deserialize(payload).map_err(|error| {
        let place = error.path().to_string();
        let why: String = error.inner().to_string().chars().take(300).collect();
        // As serde says it, a number has the name of a Rust type.
        let why = why
            .replace("expected u32", "expected a whole number, 0 or more")
            .replace("expected u64", "expected a whole number, 0 or more")
            .replace("expected usize", "expected a whole number, 0 or more")
            .replace("expected i32", "expected a whole number");
        let missing = why.strip_prefix("missing field `");
        let missing = missing.and_then(|rest| rest.split('`').next());
        let meant = match (place.as_str(), missing) {
            (".", Some(field)) => about::<Req>(field),
            _ => None,
        };
        let why = match place.as_str() {
            "." => why,
            place => format!("`{place}`: {why}"),
        };
        let meant = meant.map(|meant| format!(" ({meant})")).unwrap_or_default();
        bad(format!(
            "{why}{meant}. engine::functions::info with {{\"function_id\": \"{id}\"}} says all it takes"
        ))
    })
}

/// The first sentence of what a field is for.
fn about<Req: JsonSchema>(field: &str) -> Option<String> {
    let schema = schema_of::<Req>().schema;
    let field = schema.object?.properties.remove(field)?;
    let about = field.into_object().metadata?.description?;
    let first = about.split(". ").next()?.trim_end_matches('.');
    Some(first.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn schema_of<T: JsonSchema>() -> RootSchema {
    schemars::r#gen::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>()
}

/// What a function takes. Each one an agent may call takes its conversation.
fn asks<Req: JsonSchema>(id: &str) -> RootSchema {
    let mut schema = schema_of::<Req>();
    if id != FILE && !PERSONS.contains(&id) {
        let mut session = SchemaObject {
            instance_type: Some(vec![InstanceType::String, InstanceType::Null].into()),
            ..SchemaObject::default()
        };
        let about = session.metadata();
        about.default = Some(Value::Null);
        about.description = Some(
            "Your conversation, only if you run outside iii: what `printenv III_SESSION_ID` prints, written out."
                .to_string(),
        );
        let fields = &mut schema.schema.object().properties;
        fields.insert(SAYS.to_string(), session.into());
    }
    schema
}

/// A function as callers see it.
pub struct Spec {
    pub function_id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub request_schema: RootSchema,
    pub response_schema: RootSchema,
}

#[derive(Default)]
struct Catalog(Vec<Spec>);

impl Book for Catalog {
    fn function<Req, Resp, Fut>(
        &mut self,
        function_id: &'static str,
        title: &'static str,
        description: &'static str,
        _: fn(Arc<Worker>, Req) -> Fut,
    ) where
        Req: DeserializeOwned + JsonSchema + Send + 'static,
        Resp: Serialize + JsonSchema + Send + 'static,
        Fut: Future<Output = Res<Resp>> + Send + 'static,
    {
        self.0.push(Spec {
            function_id,
            title,
            description,
            request_schema: asks::<Req>(function_id),
            response_schema: schema_of::<Resp>(),
        });
    }
}

/// What this worker serves, its events included.
pub fn catalog() -> Vec<Spec> {
    let mut catalog = Catalog::default();
    every(&mut catalog);
    catalog.0.extend(crate::events::specs());
    catalog.0
}

pub(crate) fn event_schema<T: JsonSchema>() -> RootSchema {
    schema_of::<T>()
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Deserialize, JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct Ask {
        #[serde(default)]
        edits: Vec<Edit>,
        /// The round to go back to. To undo one, the one before.
        round: u32,
    }

    #[derive(Debug, Deserialize, JsonSchema)]
    struct Edit {
        #[allow(dead_code)]
        old: String,
    }

    #[test]
    fn a_request_says_where_it_is_wrong() {
        let read = |payload: Value| read::<Ask>("canvas::ask", payload);
        let good = read(json!({ "round": 2, "_caller_worker_id": "x" })).unwrap();
        assert!(good.edits.is_empty() && good.round == 2);
        let wrong = |payload: Value| read(payload).unwrap_err().message;
        let more =
            ". engine::functions::info with {\"function_id\": \"canvas::ask\"} says all it takes";
        assert_eq!(
            wrong(json!({ "edits": [{}] })),
            format!("`edits[0]`: missing field `old`{more}")
        );
        // What is missing is said, and no Rust.
        assert_eq!(
            wrong(Value::Null),
            format!("missing field `round` (The round to go back to){more}")
        );
        assert_eq!(
            wrong(json!({ "round": -1 })),
            format!(
                "`round`: invalid value: integer `-1`, expected a whole number, 0 or more{more}"
            )
        );
        assert!(wrong(json!({ "edit": [] })).contains("unknown field `edit`"));
        assert!(wrong(json!({ "edits": "x".repeat(9_000) })).len() < 500);
        assert!(wrong(json!("text")).contains("invalid type"));
    }
}
