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
use schemars::schema::RootSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::error::{Res, bad, codes, refuse};
use crate::worker::Worker;

pub const FILE: &str = "canvas::file";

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
            let answer = answer(worker.clone(), serve, payload);
            async move { answer.await.map_err(Error::from) }
        };
        self.iii.register_function(
            id,
            RegisterFunction::new_async(handler)
                .description(about)
                .metadata(json!({ "title": title }))
                .request_format(json!(schema_of::<Req>()))
                .response_format(json!(schema_of::<Resp>())),
        );
    }
}

/// Serves one call: what came over the wire, and what goes back.
pub async fn answer<Req, Resp, Fut>(
    worker: Arc<Worker>,
    serve: fn(Arc<Worker>, Req) -> Fut,
    payload: Value,
) -> Res<Value>
where
    Req: DeserializeOwned,
    Resp: Serialize,
    Fut: Future<Output = Res<Resp>>,
{
    let answer = serve(worker, read(payload)?).await?;
    serde_json::to_value(answer).map_err(|error| refuse(codes::BROKEN, error.to_string()))
}

pub fn register(iii: &IIIClient, worker: &Arc<Worker>) {
    every(&mut Engine { iii, worker });
}

/// The request, or where it is wrong.
fn read<Req: DeserializeOwned>(mut payload: Value) -> Res<Req> {
    match &mut payload {
        Value::Null => payload = json!({}),
        // The engine's own marks, such as `_caller_worker_id`.
        Value::Object(fields) => fields.retain(|name, _| !name.starts_with('_')),
        _ => {}
    }
    serde_path_to_error::deserialize(payload).map_err(|error| {
        let place = error.path().to_string();
        let why: String = error.inner().to_string().chars().take(300).collect();
        bad(match place.as_str() {
            "." => why,
            place => format!("`{place}`: {why}"),
        })
    })
}

fn schema_of<T: JsonSchema>() -> RootSchema {
    schemars::r#gen::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>()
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
            request_schema: schema_of::<Req>(),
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

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Ask {
        #[serde(default)]
        edits: Vec<Edit>,
    }

    #[derive(Debug, Deserialize)]
    struct Edit {
        #[allow(dead_code)]
        old: String,
    }

    #[test]
    fn a_request_says_where_it_is_wrong() {
        assert!(read::<Ask>(Value::Null).unwrap().edits.is_empty());
        assert!(read::<Ask>(json!({ "_caller_worker_id": "x" })).is_ok());
        let wrong = |payload: Value| read::<Ask>(payload).unwrap_err().message;
        assert_eq!(
            wrong(json!({ "edits": [{}] })),
            "`edits[0]`: missing field `old`"
        );
        assert!(wrong(json!({ "edit": [] })).contains("unknown field `edit`"));
        assert!(wrong(json!({ "edits": "x".repeat(9_000) })).len() < 400);
        assert!(wrong(json!("text")).contains("invalid type"));
    }
}
