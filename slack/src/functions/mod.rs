//! Slack Web API exposed as `slack::*` iii functions.
//!
//! Most methods are thin passthroughs: a typed request struct (so the console
//! renders a form and the agent gets typed params) is serialized straight into
//! the Slack API params and POSTed by [`crate::clients::slack`]. The
//! [`slack_method!`] macro generates one registration fn per method. Methods
//! that need bespoke logic (file upload, user-token search, config status, the
//! generic escape hatch) are written by hand.

pub mod admin;
pub mod assistant;
pub mod bindings;
pub mod call;
pub mod chat;
pub mod conversations;
pub mod download;
pub mod events;
pub mod files;
pub mod interactions;
pub mod notify;
pub mod pins;
pub mod reactions;
pub mod read;
pub mod search;
pub mod users;
pub mod views;

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{Capture, IIIClient, Observed, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::deps::Deps;

/// JSON Schema (as a `Value`) for a type, with the `$schema` key stripped — used
/// to attach typed request/response schemas to raw-`Value` HTTP handlers (which
/// would otherwise publish the permissive AnyValue schema) via
/// `RegisterFunction::request_format`/`response_format`.
pub(crate) fn schema_value<T: JsonSchema>() -> serde_json::Value {
    let root = schemars::r#gen::SchemaGenerator::default().into_root_schema_for::<T>();
    let mut v = serde_json::to_value(root).expect("schema serializes");
    if let Some(obj) = v.as_object_mut() {
        obj.remove("$schema");
    }
    v
}

/// Register a typed async function with the engine. Shared by hand-written
/// handlers and the [`slack_method!`] macro.
/// `needs_human` becomes the function's `metadata.needs_human`: whether a person
/// must allow each call of it an agent makes. `None` leaves it undecided.
pub(crate) fn register<Req, Resp, F, Fut>(
    iii: &Arc<IIIClient>,
    deps: &Arc<Deps>,
    id: &str,
    description: &str,
    needs_human: Option<bool>,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, Error>> + Send + 'static,
{
    let deps = deps.clone();
    let mut function = RegisterFunction::new_async(move |req: Req| {
        let deps = deps.clone();
        let handler = handler.clone();
        async move { handler(deps, req).await }
    })
    .description(description);
    if let Some(needs_human) = needs_human {
        function = function.metadata(json!({ "needs_human": needs_human }));
    }
    iii.register_function(id, function);
}

/// The event a `capture: [output]` observer target receives: the output of
/// the observed call, carried in its Observed envelope. An envelope without
/// an output (the call returned nothing) is an error naming the function.
pub fn observed_output<T>(event: Observed<Value, T>) -> Result<T, Error> {
    event.output.ok_or_else(|| {
        Error::Handler(format!(
            "observed call of {} carried no output",
            event.function_id
        ))
    })
}

/// The source of an event observer: `source`'s calls matching `filters`,
/// captured as their output.
pub fn event_source(source: &str, filters: Option<Value>) -> Source {
    let src = Source::function(source).capture([Capture::Output]);
    match filters {
        Some(filters) => src.filters(filters),
        None => src,
    }
}

/// [`register`] for an observer target: the request is the Observed
/// envelope and `handler` gets the event in its `output`.
pub(crate) fn register_observed<Req, Resp, F, Fut>(
    iii: &Arc<IIIClient>,
    deps: &Arc<Deps>,
    id: &str,
    description: &str,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, Error>> + Send + 'static,
{
    register(
        iii,
        deps,
        id,
        description,
        None,
        move |deps, event: Observed<Value, Req>| {
            let handler = handler.clone();
            async move { handler(deps, observed_output(event)?).await }
        },
    );
}

// A typed function's request: the Slack method's own parameters plus the fields
// that choose how the call is sent, which never reach Slack. The schema keeps
// the method's own name (`{T}`), with these fields merged in. (Plain comments:
// a doc comment here would become every typed function's schema description.)
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(rename = "{T}")]
pub struct Routed<T> {
    /// Send with the configured user token (`xoxp-`) and act as that person
    /// instead of the bot. Default false. With no `bot_token` configured, every
    /// call uses the user token. (Slack's own `as_user` parameter, where a method
    /// has one, passes through to Slack unchanged.)
    #[serde(default)]
    pub use_user_token: bool,
    /// The configured Slack workspace to call (a name from `workspaces`, or
    /// `default`). Absent means the default workspace.
    #[serde(default)]
    pub workspace: Option<String>,
    #[serde(flatten)]
    pub params: T,
}

impl<T> Routed<T> {
    pub fn route(&self) -> crate::clients::slack::Route {
        crate::clients::slack::Route {
            workspace: self.workspace.clone(),
            use_user_token: self.use_user_token,
        }
    }
}

// A function whose request has no `use_user_token` (it always uses one token) but may
// name a workspace, which never reaches Slack.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(rename = "{T}")]
pub struct InWorkspace<T> {
    /// The configured Slack workspace to call (a name from `workspaces`, or
    /// `default`). Absent means the default workspace.
    #[serde(default)]
    pub workspace: Option<String>,
    #[serde(flatten)]
    pub params: T,
}

/// Generate a passthrough registration fn: serialize `$req` into Slack params,
/// POST `$method` with the token the request chooses (see [`Routed`]), return the
/// full Slack payload. `needs_human` is the mark [`register`] takes.
#[macro_export]
macro_rules! slack_method {
    ($fname:ident, $id:expr, $method:expr, $desc:expr, $req:ty, needs_human: $needs_human:expr) => {
        pub fn $fname(
            iii: &::std::sync::Arc<::iii_sdk::IIIClient>,
            deps: &::std::sync::Arc<$crate::deps::Deps>,
        ) {
            $crate::functions::register::<
                $crate::functions::Routed<$req>,
                $crate::response::SlackResponse,
                _,
                _,
            >(
                iii,
                deps,
                $id,
                $desc,
                Some($needs_human),
                |d, req: $crate::functions::Routed<$req>| async move {
                    $crate::functions::passthrough(&d, $method, req).await
                },
            );
        }
    };
}

pub fn register_all(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    chat::register(iii, deps);
    conversations::register(iii, deps);
    reactions::register(iii, deps);
    files::register(iii, deps);
    users::register(iii, deps);
    views::register(iii, deps);
    pins::register(iii, deps);
    search::register(iii, deps);
    assistant::register(iii, deps);
    admin::register(iii, deps);
    call::register(iii, deps);
    // Bridge functions (harmless when the harness stack is absent; their
    // observers stay pending until the sibling workers register).
    crate::usage::register(iii, deps);
    notify::register(iii, deps);
    events::register(iii, deps);
    interactions::register(iii, deps);
    bindings::register(iii, deps);
    tracing::info!("all slack functions registered");
}

/// The body of every [`slack_method!`] function: the method's own params go to
/// Slack, sent as the request's route chooses.
pub async fn passthrough<T: Serialize>(
    deps: &Deps,
    method: &str,
    req: Routed<T>,
) -> Result<crate::response::SlackResponse, Error> {
    let params = serde_json::to_value(&req.params)
        .map_err(|e| Error::Handler(format!("serialize {method}: {e}")))?;
    let value = crate::clients::slack::call_routed(deps, method, params, &req.route()).await?;
    Ok(crate::response::SlackResponse::from_value(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routing_fields_never_reach_slack() {
        let req: Routed<chat::PostMessageReq> = serde_json::from_value(json!({
            "channel": "C1", "text": "hi", "use_user_token": true, "unfurl_links": false,
            "workspace": "acme", "as_user": true
        }))
        .unwrap();
        assert_eq!(
            req.route(),
            crate::clients::slack::Route {
                workspace: Some("acme".into()),
                use_user_token: true
            }
        );
        // Slack's own `as_user` is a method parameter: it passes through.
        assert_eq!(
            serde_json::to_value(&req.params).unwrap(),
            json!({ "channel": "C1", "text": "hi", "unfurl_links": false, "as_user": true })
        );
        let plain: Routed<users::InfoReq> =
            serde_json::from_value(json!({ "user": "U1" })).unwrap();
        assert_eq!(plain.route(), crate::clients::slack::Route::default());
        let search: InWorkspace<search::MessagesReq> = serde_json::from_value(
            json!({ "query": "q", "workspace": "gov", "sort": "timestamp" }),
        )
        .unwrap();
        assert_eq!(search.workspace.as_deref(), Some("gov"));
        assert_eq!(
            serde_json::to_value(&search.params).unwrap(),
            json!({ "query": "q", "sort": "timestamp" })
        );
        assert_eq!(
            serde_json::to_value(&plain.params).unwrap(),
            json!({ "user": "U1" })
        );
    }

    #[test]
    fn a_routed_schema_keeps_the_method_name_and_adds_use_user_token() {
        let schema = schema_value::<Routed<chat::PostMessageReq>>();
        assert_eq!(schema["title"], "PostMessageReq");
        assert_eq!(schema["properties"]["use_user_token"]["type"], "boolean");
        assert_eq!(
            schema["properties"]["workspace"]["type"],
            json!(["string", "null"])
        );
        assert_eq!(schema["required"], json!(["channel"]));
    }
}
