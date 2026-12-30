//! `widget::feed`: the calls a widget observes. The app observes this function
//! for the widget's script, with the pass and the function the script named; the
//! worker observes that one for as long as the app does, and passes on what each
//! call of it gave back.
//!
//! The function is private and has a match: an event is one call of it, made for
//! one observer.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::protocol::Capture;
use iii_sdk::{
    AddedHook, CallAction, CallRequest, IIIClient, Match, ObserveRejection, Observed, Observer,
    ObserverHandle, ObserverOptions, RegisterFunction, RemovedHook, Source,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::broker::codes;
use crate::functions::{About, Spec};
use crate::lists::never;
use crate::others::Decision;
use crate::shelf::Widget;
use crate::worker::Worker;

pub const FEED: &str = "widget::feed";
/// Where what is observed for a widget comes in.
const ON_EVENT: &str = "widgets::on-event";
/// In front of the id of the app's observer, the id of ours.
const OURS: &str = "widget-feed-";

/// Observers of one widget in one place, and of all.
const EACH: usize = 8;
const ALL: usize = 500;
/// Events of one observer that wait. One more is dropped.
const WAITING: usize = 64;
/// At most 20 a second.
const APART: Duration = Duration::from_millis(50);
/// In bytes. A larger one is dropped: the widget reads it when it needs it.
const LARGEST: usize = 64 << 10;
/// How long a function that isn't there yet holds the answer back.
const SOON: Duration = Duration::from_secs(5);

const FEED_ABOUT: About = About {
    id: FEED,
    title: "Something a widget observes happened",
    says: "Internal: what a widget that an agent wrote observes. The iii app observes it for the widget's script \
with { pass, fn, args?, filters? }: the pass is the app's own, the rest is what the script gave. One call for each \
event of `fn`, with what that call gave back. Private: only the widgets worker calls it.",
    agents: false,
};

const ON_EVENT_ABOUT: About = About {
    id: ON_EVENT,
    title: "Pass an event on to a widget",
    says: "Internal: takes the events of the functions that widgets observe. Only iii's own deliveries are taken.",
    agents: false,
};

/// What the app observes `widget::feed` with.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FeedArgs {
    /// From widgets::open. Never from the script.
    pub pass: String,
    /// The function to observe, one of the widget's `observes`.
    pub r#fn: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<Value>,
}

/// One event, for one observer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Feeding {
    pub observer: String,
    pub event: Value,
}

/// What the app gets of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Fed {
    /// What the call of the function gave back.
    pub event: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Taken {
    taken: bool,
}

pub fn specs() -> [Spec; 2] {
    [
        Spec::new::<Feeding, Fed>(FEED_ABOUT),
        Spec::new::<Observed, Taken>(ON_EVENT_ABOUT),
    ]
}

struct Feed {
    widget_id: String,
    pass: String,
    source: ObserverHandle,
    events: mpsc::Sender<Value>,
}

/// The observers there are, by the ids the engine gave the app's.
#[derive(Clone)]
pub struct Feeds {
    iii: Arc<IIIClient>,
    worker: Arc<Worker>,
    open: Arc<Mutex<HashMap<String, Feed>>>,
}

/// Registers `widget::feed`, its hooks first: they see every observer.
pub fn register(iii: &Arc<IIIClient>, worker: &Arc<Worker>) -> Feeds {
    let feeds = Feeds {
        iii: iii.clone(),
        worker: worker.clone(),
        open: Arc::default(),
    };
    let [feed, on_event] = specs();
    let taking = feeds.clone();
    iii.register_function(
        ON_EVENT,
        RegisterFunction::new(move |observed: Observed| {
            let taken = taking.take(observed);
            Ok::<_, Error>(Taken { taken })
        })
        .description(ON_EVENT_ABOUT.says)
        .metadata(json!({ "title": ON_EVENT_ABOUT.title, "internal": true }))
        .request_format(json!(on_event.request_schema))
        .response_format(json!(on_event.response_schema)),
    );
    iii.on_observer_added_for(FEED, feeds.clone());
    iii.on_observer_removed_for(FEED, feeds.clone());
    iii.on_observation_match_for(
        FEED,
        Match::predicate(|observer, call| call.input["observer"] == observer.id()),
    );
    iii.register_function(
        FEED,
        RegisterFunction::new(|feeding: Feeding| {
            Ok::<_, Error>(Fed {
                event: feeding.event,
            })
        })
        .description(FEED_ABOUT.says)
        .metadata(json!({ "title": FEED_ABOUT.title, "internal": true }))
        .args_format::<FeedArgs>()
        .request_format(json!(feed.request_schema))
        .response_format(json!(feed.response_schema))
        .private(),
    );
    feeds
}

fn no(code: &str, message: impl Into<String>) -> ObserveRejection {
    ObserveRejection::new(code, message)
}

impl Feeds {
    fn open(&self) -> MutexGuard<'_, HashMap<String, Feed>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The widget, when it may observe what `args` names.
    async fn allowed(&self, args: &FeedArgs) -> Result<Widget, ObserveRejection> {
        let away = |refusal: crate::error::Refusal| no(codes::GATE_AWAY, refusal.message);
        let widget = self.worker.behind(&args.pass).await.map_err(away)?;
        let widget = widget.map_err(|refused| no(refused.code, refused.why))?;
        let id = &args.r#fn;
        if !widget.observes.contains(id) {
            let why = format!("'{id}' isn't in the widget's `observes`.");
            return Err(no(codes::NOT_LISTED, why));
        }
        if let Some(why) = never(id, true) {
            return Err(no("not_allowed", format!("'{id}' was refused: {why}.")));
        }
        let judged = self.worker.others().judge(&widget.session_id, id, true);
        let judged = judged.await.map_err(away)?;
        match judged.decision {
            Decision::Allow => Ok(widget),
            // Nobody is asked about observing.
            Decision::Ask | Decision::Deny => Err(no(
                &judged.code.unwrap_or("not_allowed".to_string()),
                judged.reason.unwrap_or_default(),
            )),
        }
    }

    async fn begin(&self, observer: &str, args: FeedArgs) -> Result<(), ObserveRejection> {
        let widget = self.allowed(&args).await?;
        // The engine asks again after it was away.
        self.end(observer).await;
        {
            let open = self.open();
            let of_pass = open.values().filter(|feed| feed.pass == args.pass).count();
            if of_pass >= EACH || open.len() >= ALL {
                return Err(no(
                    codes::TOO_OFTEN,
                    "This widget observes too many things.",
                ));
            }
        }
        let mut source = Source::function(&args.r#fn).capture([Capture::Output]);
        if let Some(args) = args.args {
            source = source.args(args);
        }
        if let Some(filters) = args.filters {
            source = source.filters(filters);
        }
        let options = ObserverOptions::default().id(format!("{OURS}{observer}"));
        let handle = self.iii.observe_with(source, ON_EVENT, options);
        let (events, waiting) = mpsc::channel(WAITING);
        tokio::spawn(pass_on(self.iii.clone(), observer.to_string(), waiting));
        let feed = Feed {
            widget_id: widget.id,
            pass: args.pass,
            source: handle.clone(),
            events,
        };
        self.open().insert(observer.to_string(), feed);
        // A function that isn't here now may come: the widget waits for it.
        match tokio::time::timeout(SOON, handle.ready()).await {
            Ok(Ok(())) | Err(_) => Ok(()),
            Ok(Err(error)) => {
                self.end(observer).await;
                Err(ObserveRejection::from(error))
            }
        }
    }

    async fn end(&self, observer: &str) {
        let feed = self.open().remove(observer);
        if let Some(feed) = feed {
            let _ = feed.source.dispose().await;
        }
    }

    /// The widget was written again or removed: what it observed ends.
    pub async fn end_all(&self, widget_id: &str) {
        let its: Vec<String> = {
            let open = self.open();
            let its = open.iter().filter(|(_, feed)| feed.widget_id == widget_id);
            its.map(|(id, _)| id.clone()).collect()
        };
        for observer in its {
            self.end(&observer).await;
        }
    }

    /// An event of a function that some widget observes.
    fn take(&self, observed: Observed) -> bool {
        // Anybody can call a function; only iii delivers an activation.
        let activation = iii_sdk::current_invocation().and_then(|call| call.activation);
        if activation.is_none_or(|activation| activation.observer_id != observed.observer_id) {
            return false;
        }
        let Some(observer) = observed.observer_id.strip_prefix(OURS) else {
            return false;
        };
        let event = observed.output.unwrap_or_default();
        if event.to_string().len() > LARGEST {
            tracing::warn!(function_id = %observed.function_id, "an event too large for a widget was dropped");
            return false;
        }
        let open = self.open();
        let feed = open.get(observer);
        feed.is_some_and(|feed| feed.events.try_send(event).is_ok())
    }
}

/// The events of one observer, in their order and not too close together.
async fn pass_on(iii: Arc<IIIClient>, observer: String, mut events: mpsc::Receiver<Value>) {
    while let Some(event) = events.recv().await {
        let feeding = Feeding {
            observer: observer.clone(),
            event,
        };
        let call = CallRequest {
            action: Some(CallAction::Void),
            ..CallRequest::new(FEED, json!(feeding))
        };
        if let Err(error) = iii.call(call).await {
            tracing::warn!(%error, "an event wasn't passed on to a widget");
        }
        tokio::time::sleep(APART).await;
    }
}

impl AddedHook for Feeds {
    async fn on_added(&self, observer: Observer) -> Result<(), ObserveRejection> {
        let args: FeedArgs = observer.args()?;
        self.begin(observer.id(), args).await
    }
}

impl RemovedHook for Feeds {
    async fn on_removed(&self, observer: Observer) {
        self.end(observer.id()).await;
    }
}
