//! What the iii app hears of the widgets. `cockpit::widgets::on-change`: that one
//! was written again, or removed. It says which, and nothing of what is in it: the
//! app opens it again. `cockpit::widgets::on-push`: what was pushed to one, for what
//! the app says of it in its own words.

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
use tokio::sync::broadcast::{Receiver, error::RecvError};

use crate::widgets::functions::{About, Spec};
use crate::widgets::pushed::Told;
use crate::widgets::shelf::now_ms;
use crate::widgets::worker::{App, Worker};

pub const ON_CHANGE: &str = "cockpit::widgets::on-change";

const ABOUT: About = About {
    id: ON_CHANGE,
    title: "A widget changed",
    says: "One call each time a widget is written or removed. Observe it and filter on input.widget_id or \
input.session_id, then open the widget again; with `context: true` read the list again instead. An app that draws \
widgets observes it for as long as it is connected, with args { draws, pages, context }. Private: only the cockpit \
worker calls it.",
    agents: false,
};

pub const ON_PUSH: &str = "cockpit::widgets::on-push";

const PUSH_ABOUT: About = About {
    id: ON_PUSH,
    title: "Something was pushed to a widget",
    says: "For the iii app: one call a second at most for each widget that something is pushed to, with the last of \
all of it but its `data`. Observe it and filter on input.session_id. Private: only the cockpit worker calls it.",
    agents: false,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Heard {
    pub widget_id: String,
    pub session_id: String,
    pub pushed: Told,
    /// This worker's clock, for the age of it.
    pub now_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Changed {
    pub widget_id: String,
    pub session_id: String,
    /// The one it is at now, or was at when it was removed.
    pub version: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// Only what the list says of it in the Context is another: what is drawn goes
    /// on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub context: bool,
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
    /// It has widgets in the Context, drawn or in words.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub context: bool,
}

/// The harness observes for an agent, and for what an agent wrote. Neither has
/// anything to do with the widgets of other conversations, whose ids are told here,
/// and a push starts nothing.
fn not_for_an_agent(observer: &Observer) -> Result<(), ObserveRejection> {
    if observer.target().starts_with("harness::") {
        let why = "This tells an app of the widgets of every conversation. cockpit::widgets::list has yours.";
        return Err(ObserveRejection::new("not_allowed", why));
    }
    Ok(())
}

struct TheApps;

impl AddedHook for TheApps {
    async fn on_added(&self, observer: Observer) -> Result<(), ObserveRejection> {
        not_for_an_agent(&observer)
    }
}

/// The apps there are, so that an agent knows whether anybody sees a widget.
struct Apps(Arc<Worker>);

impl AddedHook for Apps {
    async fn on_added(&self, observer: Observer) -> Result<(), ObserveRejection> {
        not_for_an_agent(&observer)?;
        let watching = observer.args::<Option<Watching>>()?.unwrap_or_default();
        if let Some(draws) = watching.draws {
            let app = App {
                draws,
                pages: watching.pages,
                context: watching.context,
            };
            self.0.app_came(observer.id(), app);
        }
        Ok(())
    }
}

impl RemovedHook for Apps {
    async fn on_removed(&self, observer: Observer) {
        self.0.app_left(observer.id());
    }
}

pub fn specs() -> [Spec; 2] {
    [
        Spec::new::<Changed, Changed>(ABOUT),
        Spec::new::<Heard, Heard>(PUSH_ABOUT),
    ]
}

/// Registers them. The future, which does not end, tells of everything that
/// changes or is pushed from now on.
pub fn register(
    iii: &Arc<IIIClient>,
    worker: &Arc<Worker>,
) -> ([FunctionRef; 2], impl Future<Output = ()> + Send + use<>) {
    let [spec, push] = specs();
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
    iii.on_observer_added_for(ON_PUSH, TheApps);
    let on_push = iii.register_function(
        ON_PUSH,
        RegisterFunction::new(|event: Value| Ok::<_, Error>(event))
            .description(PUSH_ABOUT.says)
            .metadata(json!({ "title": PUSH_ABOUT.title, "internal": true }))
            .request_format(json!(push.request_schema))
            .response_format(json!(push.response_schema))
            .private(),
    );
    let registered = [function.clone(), on_push.clone()];
    let changes = pass_on(iii.clone(), function, worker.changes(), |changed| {
        json!(changed)
    });
    let pushes = pass_on(iii.clone(), on_push, worker.news(), |news| {
        json!(Heard {
            pushed: news.pushed.told(),
            widget_id: news.widget_id,
            session_id: news.session_id,
            now_ms: now_ms(),
        })
    });
    let tell = async move {
        tokio::join!(changes, pushes);
    };
    (registered, tell)
}

/// Calls `function` with each thing that comes, while somebody observes it.
async fn pass_on<T: Clone>(
    iii: Arc<IIIClient>,
    function: FunctionRef,
    mut comes: Receiver<T>,
    event: impl Fn(T) -> Value,
) {
    loop {
        let one = match comes.recv().await {
            Ok(one) => one,
            Err(RecvError::Lagged(missed)) => {
                tracing::warn!(function = %function.id, missed, "some of it wasn't told");
                continue;
            }
            Err(RecvError::Closed) => return,
        };
        if !function.is_observed() {
            continue;
        }
        let call = CallRequest {
            action: Some(CallAction::Void),
            ..CallRequest::new(&function.id, event(one))
        };
        if let Err(error) = iii.call(call).await {
            tracing::warn!(function = %function.id, %error, "it wasn't told");
        }
    }
}
