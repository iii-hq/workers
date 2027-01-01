//! `cockpit::widgets::on-change`: that a widget was written again, or removed.
//! It says which, and nothing of what is in it: the app opens it again.

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{
    AddedHook, CallAction, CallRequest, IIIClient, ObserveRejection, Observer, RegisterFunction,
    RemovedHook,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use crate::widgets::functions::{About, Spec};
use crate::widgets::worker::{App, Worker};

pub const ON_CHANGE: &str = "cockpit::widgets::on-change";

const ABOUT: About = About {
    id: ON_CHANGE,
    title: "A widget changed",
    says: "One call each time a widget is written or removed. Observe it and filter on input.widget_id or \
input.session_id, then open the widget again. An app that draws widgets observes it for as long as it is connected, \
with args { draws, pages }. Private: only the cockpit worker calls it.",
    agents: false,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Changed {
    pub widget_id: String,
    pub session_id: String,
    /// The one it is at now, or was at when it was removed.
    pub version: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
}

/// What an app that draws widgets says of itself as it observes this.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Watching {
    /// The latest catalogue of `@iii-dev/native-ui` that it draws.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draws: Option<u32>,
    /// It opens a widget as a page, beside its conversation.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pages: bool,
}

/// The harness observes for an agent, and for what an agent wrote. Neither has
/// anything to do with the widgets of other conversations, whose ids are told here.
const FOR_AN_AGENT: &str = "harness::";

/// The apps there are, so that an agent knows whether anybody sees a widget.
struct Apps(Arc<Worker>);

impl AddedHook for Apps {
    async fn on_added(&self, observer: Observer) -> Result<(), ObserveRejection> {
        if observer.target().starts_with(FOR_AN_AGENT) {
            let why = "This tells an app of the widgets of every conversation. cockpit::widgets::list has yours.";
            return Err(ObserveRejection::new("not_allowed", why));
        }
        let watching = observer.args::<Option<Watching>>()?.unwrap_or_default();
        if let Some(draws) = watching.draws {
            let pages = watching.pages;
            self.0.app_came(observer.id(), App { draws, pages });
        }
        Ok(())
    }
}

impl RemovedHook for Apps {
    async fn on_removed(&self, observer: Observer) {
        self.0.app_left(observer.id());
    }
}

pub fn specs() -> [Spec; 1] {
    [Spec::new::<Changed, Changed>(ABOUT)]
}

/// Registers it. The future, which does not end, tells of everything that
/// changes from now on.
pub fn register(
    iii: &Arc<IIIClient>,
    worker: &Arc<Worker>,
) -> (FunctionRef, impl Future<Output = ()> + Send + use<>) {
    let [spec] = specs();
    // Its hooks first: they see every observer.
    iii.on_observer_added_for(ON_CHANGE, Apps(worker.clone()));
    iii.on_observer_removed_for(ON_CHANGE, Apps(worker.clone()));
    let function = iii.register_function(
        ON_CHANGE,
        RegisterFunction::new(|event: Value| Ok::<_, Error>(event))
            .description(ABOUT.says)
            .metadata(json!({ "title": ABOUT.title }))
            .args_format::<Watching>()
            .request_format(json!(spec.request_schema))
            .response_format(json!(spec.response_schema))
            .private(),
    );
    let (iii, mut changes) = (iii.clone(), worker.changes());
    let registered = function.clone();
    let tell = async move {
        loop {
            let changed = match changes.recv().await {
                Ok(changed) => changed,
                Err(RecvError::Lagged(missed)) => {
                    tracing::warn!(missed, "changes of widgets weren't told");
                    continue;
                }
                Err(RecvError::Closed) => return,
            };
            if !function.is_observed() {
                continue;
            }
            let call = CallRequest {
                action: Some(CallAction::Void),
                ..CallRequest::new(ON_CHANGE, json!(changed))
            };
            if let Err(error) = iii.call(call).await {
                tracing::warn!(%error, "a change of a widget wasn't told");
            }
        }
    };
    (registered, tell)
}
