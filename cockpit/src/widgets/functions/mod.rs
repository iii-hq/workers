//! Every function of the worker, listed once: [`every`] registers them on the
//! engine, and gives `tests/schemas.rs` their schemas.

pub mod agents;
pub mod app;

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use schemars::schema::RootSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::widgets::caller::{Caller, SAYS};
use crate::widgets::error::{Res, bad, codes, refuse};
use crate::widgets::worker::Worker;

/// A function as callers see it.
#[derive(Debug, Clone, Copy)]
pub struct About {
    pub id: &'static str,
    /// What a person calls it.
    pub title: &'static str,
    /// For whoever writes a call of it: an agent, or an app's author.
    pub says: &'static str,
    /// Agents may call it. The gate denies them the others by
    /// `iii-permissions.yaml`, and this worker any call that says it is an
    /// agent's, whichever way it came.
    pub agents: bool,
}

/// Where the functions are written down.
pub trait Book {
    fn function<Req, Resp, Fut>(
        &mut self,
        about: About,
        serve: fn(Arc<Worker>, Caller, Req) -> Fut,
    ) where
        Req: DeserializeOwned + JsonSchema + Send + 'static,
        Resp: Serialize + JsonSchema + Send + 'static,
        Fut: Future<Output = Res<Resp>> + Send + 'static;
}

/// All of them, in the order somebody would look for one.
pub fn every(book: &mut impl Book) {
    agents::write_down(book);
    app::write_down(book);
}

struct Engine<'a> {
    iii: &'a IIIClient,
    worker: &'a Arc<Worker>,
    registered: Vec<FunctionRef>,
}

impl Book for Engine<'_> {
    fn function<Req, Resp, Fut>(&mut self, about: About, serve: fn(Arc<Worker>, Caller, Req) -> Fut)
    where
        Req: DeserializeOwned + JsonSchema + Send + 'static,
        Resp: Serialize + JsonSchema + Send + 'static,
        Fut: Future<Output = Res<Resp>> + Send + 'static,
    {
        let worker = self.worker.clone();
        let handler = move |payload: Value| {
            let answer = answer(about, worker.clone(), serve, payload);
            async move { answer.await.map_err(Error::from) }
        };
        let function = self.iii.register_function(
            about.id,
            RegisterFunction::new_async(handler)
                .description(about.says)
                .metadata(metadata(&about))
                .request_format(json!(schema_of::<Req>()))
                .response_format(json!(schema_of::<Resp>())),
        );
        self.registered.push(function);
    }
}

fn metadata(about: &About) -> Value {
    let mut metadata = json!({ "title": about.title });
    if !about.agents {
        metadata["internal"] = json!(true);
    }
    // The harnesses fill it in for the scripts that an agent starts, which don't
    // know their conversation.
    if about.id == agents::PUSH {
        metadata["caller_session_field"] = json!(SAYS);
    }
    metadata
}

/// Serves one call: what came over the wire, and what goes back.
async fn answer<Req, Resp, Fut>(
    about: About,
    worker: Arc<Worker>,
    serve: fn(Arc<Worker>, Caller, Req) -> Fut,
    payload: Value,
) -> Res<Value>
where
    Req: DeserializeOwned,
    Resp: Serialize,
    Fut: Future<Output = Res<Resp>>,
{
    let caller = Caller::of_call(&payload)?;
    if caller.agent && !about.agents {
        let why = format!("{} is for the iii app to call", about.id);
        return Err(refuse(codes::FORBIDDEN, why));
    }
    if !caller.agent {
        worker.is_the_persons().await?;
    }
    let answer = serve(worker, caller, read(about.id, payload)?).await?;
    serde_json::to_value(answer).map_err(|error| refuse(codes::DISK, error.to_string()))
}

pub fn register(iii: &IIIClient, worker: &Arc<Worker>) -> Vec<FunctionRef> {
    let mut engine = Engine {
        iii,
        worker,
        registered: Vec::new(),
    };
    every(&mut engine);
    engine.registered
}

/// The request, or where it is wrong.
fn read<Req: DeserializeOwned>(id: &str, mut payload: Value) -> Res<Req> {
    match &mut payload {
        Value::Null => payload = json!({}),
        // The engine's own marks, such as `_caller_worker_id`.
        Value::Object(fields) => fields.retain(|name, _| !name.starts_with('_')),
        _ => {}
    }
    serde_path_to_error::deserialize(payload).map_err(|error| {
        let place: String = error.path().to_string().chars().take(80).collect();
        let why: String = error.inner().to_string().chars().take(300).collect();
        let why = why.replace("expected u32", "expected a whole number, 0 or more");
        let why = match place.as_str() {
            "." => why,
            place => format!("`{place}`: {why}"),
        };
        bad(format!(
            "{why}. engine::functions::info with {{\"function_id\": \"{id}\"}} says all it takes"
        ))
    })
}

fn schema_of<T: JsonSchema>() -> RootSchema {
    schemars::r#gen::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>()
}

/// A function with its schemas.
pub struct Spec {
    pub about: About,
    pub request_schema: RootSchema,
    pub response_schema: RootSchema,
}

impl Spec {
    pub fn new<Req: JsonSchema, Resp: JsonSchema>(about: About) -> Self {
        Self {
            about,
            request_schema: schema_of::<Req>(),
            response_schema: schema_of::<Resp>(),
        }
    }
}

#[derive(Default)]
struct Catalog(Vec<Spec>);

impl Book for Catalog {
    fn function<Req, Resp, Fut>(&mut self, about: About, _: fn(Arc<Worker>, Caller, Req) -> Fut)
    where
        Req: DeserializeOwned + JsonSchema + Send + 'static,
        Resp: Serialize + JsonSchema + Send + 'static,
        Fut: Future<Output = Res<Resp>> + Send + 'static,
    {
        self.0.push(Spec::new::<Req, Resp>(about));
    }
}

/// What this worker serves.
pub fn catalog() -> Vec<Spec> {
    let mut catalog = Catalog::default();
    every(&mut catalog);
    catalog.0.extend(crate::widgets::events::specs());
    catalog.0.extend(crate::widgets::feed::specs());
    catalog.0.push(crate::widgets::bundles::spec());
    catalog.0
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Ask {
        version: u32,
    }

    #[test]
    fn a_request_says_where_it_is_wrong() {
        let read = |payload: Value| read::<Ask>("widgets::ask", payload);
        let good = read(json!({ "version": 2, "_caller_worker_id": "x" })).unwrap();
        assert_eq!(good.version, 2);
        let wrong = |payload: Value| read(payload).unwrap_err().message;
        assert!(wrong(Value::Null).starts_with("missing field `version`. engine::functions::info"));
        assert!(wrong(json!({ "version": -1 })).contains("`version`: invalid value"));
        assert!(wrong(json!({ "version": 1, "more": 1 })).contains("unknown field `more`"));
        assert!(wrong(json!({ "x".repeat(9_000): 1 })).len() < 500);
    }
}
