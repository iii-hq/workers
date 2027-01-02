//! `widget::feed`: the calls a widget observes. The app observes this function
//! for the widget's script, with the pass and the function the script named; for as
//! long as it does, the worker observes that one through the harness
//! (`harness::outside::feed`), and passes on what each call of it gave back.
//!
//! The harness observes the source and not this worker, because only there is it
//! known whose each call was: what another conversation's agent was answered is a
//! call of the source too. It also asks the rules of the conversation, at first and
//! as the events come. This worker says what a widget may ask for at all.
//!
//! What is pushed to the widget ([`DATA`]) is this worker's own, and comes from no
//! other.
//!
//! The function is private and has a match: an event is one call of it, made for
//! one observer.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::protocol::Capture;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{
    AddedHook, CallAction, CallRequest, IIIClient, Match, ObserveRejection, Observed, Observer,
    ObserverHandle, ObserverOptions, ObserverState, RegisterFunction, RemovedHook, Source,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{broadcast::error::RecvError, mpsc};

use crate::widgets::broker::{At, DATA, No, codes, not_put_away, seen};
use crate::widgets::error::{Refusal, codes::NOT_FOUND};
use crate::widgets::functions::{About, Spec};
use crate::widgets::lists::{does_more, never, not_told};
use crate::widgets::shelf::Widget;
use crate::widgets::worker::Worker;

pub const FEED: &str = "widget::feed";
/// The harness, observing for a conversation while none of its turns does.
const HARNESS: &str = "harness::outside::feed";
/// Where what is observed for a widget comes in.
const ON_EVENT: &str = "cockpit::widgets::on-event";
/// In front of the id of the app's observer, the id of ours.
const OURS: &str = "widget-feed-";

/// Observers of one widget in one place, and of all.
const EACH: usize = 8;
const ALL: usize = 500;
/// Events of one observer that wait. One more is dropped.
const WAITING: usize = 64;
/// At most 20 a second.
const APART: Duration = Duration::from_millis(50);
/// How long a harness that doesn't answer holds the app's answer back, and that of
/// every other observer that comes meanwhile. A no that comes later ends it.
const SOON: Duration = Duration::from_secs(2);
/// Our observer of what session-manager says of a conversation that was archived.
const ARCHIVED: &str = "widgets-conversation-archived";
const ON_META: &str = "session::on-meta-updated";
/// Our observer of what the Dashboard says of a change of it.
const HOME: &str = "widgets-dashboard-changed";
const ON_HOME: &str = "cockpit::dashboard::on-changed";
/// How long a conversation that is there and not archived counts as that, while
/// nobody says that one was archived.
const KNOWN: Duration = Duration::from_secs(3);

const FEED_ABOUT: About = About {
    id: FEED,
    title: "Something a widget observes happened",
    says: "Internal: what a widget that an agent wrote observes. The iii app observes it for the widget's script \
with { pass, fn, args?, filters? }: the pass is the app's own, the rest is what the script gave. One call for each \
event of `fn`, with what that call gave back. Private: only the cockpit worker calls it.",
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
    /// From cockpit::widgets::open. Never from the script.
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

/// Whose the events of one observer are. Not by the app's pass: one that nobody
/// uses is forgotten, and a quiet night ends no observer.
struct Theirs {
    widget_id: String,
    function: String,
    at: At,
    session_id: String,
    /// When the conversation was last known to be there and not archived, and how
    /// many had been archived by then.
    known: Instant,
    archived: u64,
}

struct Feed {
    widget_id: String,
    pass: String,
    /// None: what is pushed to the widget.
    source: Option<ObserverHandle>,
    events: mpsc::Sender<Value>,
}

/// The observers there are, by the ids the engine gave the app's.
#[derive(Clone)]
pub struct Feeds {
    iii: Arc<IIIClient>,
    worker: Arc<Worker>,
    open: Arc<Mutex<HashMap<String, Feed>>>,
    /// Counts the conversations that were archived. One takes those it started
    /// with it, so each is a reason to look at all of them again.
    archived: Arc<AtomicU64>,
}

/// Registers `widget::feed`, its hooks first: they see every observer.
pub fn register(iii: &Arc<IIIClient>, worker: &Arc<Worker>) -> (Feeds, [FunctionRef; 2]) {
    let feeds = Feeds {
        iii: iii.clone(),
        worker: worker.clone(),
        open: Arc::default(),
        archived: Arc::default(),
    };
    let [feed, on_event] = specs();
    let taking = feeds.clone();
    let on_event = iii.register_function(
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
    let feed = iii.register_function(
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
    (feeds, [on_event, feed])
}

fn no(code: &str, message: impl Into<String>) -> ObserveRejection {
    ObserveRejection::new(code, message)
}

fn rejection(refused: No) -> ObserveRejection {
    no(refused.code, refused.why)
}

impl Feeds {
    fn open(&self) -> MutexGuard<'_, HashMap<String, Feed>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the person keeps on the Dashboard is read again at each change of it,
    /// and when its functions are back.
    pub fn hears_of_the_dashboard(&self) -> ObserverHandle {
        let source = Source::function(ON_HOME).capture([]);
        let options = ObserverOptions::default().id(HOME);
        let handle = self.iii.observe_with(source, ON_EVENT, options);
        let worker = self.worker.clone();
        handle.on_state_change(move |state, _| {
            if matches!(state, ObserverState::Active) {
                worker.dashboard_changed();
            }
        });
        handle
    }

    /// What was archived is heard of as it happens. It waits by itself for a
    /// session-manager that isn't here yet.
    pub fn hears_of_archives(&self) -> ObserverHandle {
        let source = Source::function(ON_META)
            .filters(json!({ "input.metadata.archived_at": { "$exists": true } }))
            .capture([]);
        let options = ObserverOptions::default().id(ARCHIVED);
        self.iii.observe_with(source, ON_EVENT, options)
    }

    /// The widget and where it is drawn, when it may observe what `args` names.
    async fn allowed(&self, args: &FeedArgs) -> Result<(Widget, At), ObserveRejection> {
        let away = |refusal: Refusal| no(codes::GATE_AWAY, refusal.message);
        let widget = self.worker.behind(&args.pass).await.map_err(away)?;
        let (widget, at) = widget.map_err(rejection)?;
        if args.r#fn != DATA {
            self.listed(&widget, args).await?;
        }
        seen(&widget, at, &args.r#fn, true).map_err(rejection)?;
        let others = self.worker.others();
        let there = not_put_away(others.as_ref(), &widget.session_id, at, true).await;
        there.map_err(rejection).map(|()| (widget, at))
    }

    /// Whether the widget says that it observes this, and may.
    async fn listed(&self, widget: &Widget, args: &FeedArgs) -> Result<(), ObserveRejection> {
        let id = &args.r#fn;
        if !widget.observes.contains(id) {
            let why = format!("'{id}' isn't in the widget's `observes`.");
            return Err(no(codes::NOT_LISTED, why));
        }
        // Also what was listed by a worker that knew less.
        let others = self.worker.others();
        let away = |refusal: Refusal| no(codes::GATE_AWAY, refusal.message);
        let ids = std::slice::from_ref(id);
        let why = match never(id, true) {
            Some(why) => Some(why),
            None => {
                let known = others.functions(ids).await.map_err(away)?;
                let more = args
                    .args
                    .as_ref()
                    .and_then(|given| does_more(id, known.get(id), given));
                let more = more.map(|name| format!("with `{name}` it does more than tell"));
                not_told(id, known.get(id)).or(more)
            }
        };
        match why {
            Some(why) => Err(no("not_allowed", format!("'{id}' was refused: {why}."))),
            None => Ok(()),
        }
    }

    async fn begin(&self, observer: &Observer, args: FeedArgs) -> Result<(), ObserveRejection> {
        let (known, archived) = (Instant::now(), self.archived.load(Ordering::SeqCst));
        let (widget, at) = self.allowed(&args).await?;
        // The engine asks again after it was away.
        self.end(observer.id()).await;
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
        let source = (args.r#fn != DATA).then(|| {
            let mut asked = json!({
                "session_id": widget.session_id, "by": widget.name(), "function_id": args.r#fn,
            });
            for (name, given) in [("args", args.args), ("filters", args.filters)] {
                if let Some(given) = given {
                    asked[name] = given;
                }
            }
            let source = Source::function(HARNESS)
                .args(asked)
                .capture([Capture::Output]);
            let options = ObserverOptions::default().id(format!("{OURS}{}", observer.id()));
            self.iii.observe_with(source, ON_EVENT, options)
        });
        let (events, waiting) = mpsc::channel(WAITING);
        let theirs = Theirs {
            widget_id: widget.id.clone(),
            function: args.r#fn,
            at,
            session_id: widget.session_id,
            known,
            archived,
        };
        tokio::spawn(self.clone().pass_on(observer.clone(), theirs, waiting));
        let feed = Feed {
            widget_id: widget.id,
            pass: args.pass,
            source: source.clone(),
            events,
        };
        self.open().insert(observer.id().to_string(), feed);
        let Some(handle) = source else {
            return Ok(());
        };
        // The rules of the conversation may say no later on as well.
        let told = observer.clone();
        handle.on_state_change(move |state, reason| {
            if let (ObserverState::Error, Some(reason)) = (state, reason) {
                told.reject(reason.code.as_str(), reason.message.as_str());
            }
        });
        // A harness that isn't here now may come: the widget waits for it.
        match tokio::time::timeout(SOON, handle.ready()).await {
            Ok(Ok(())) | Err(_) => Ok(()),
            Ok(Err(error)) => {
                self.end(observer.id()).await;
                Err(match error {
                    Error::Remote { code, message, .. } => no(&code, message),
                    other => ObserveRejection::from(other),
                })
            }
        }
    }

    async fn end(&self, observer: &str) {
        let feed = self.open().remove(observer);
        if let Some(source) = feed.and_then(|feed| feed.source) {
            let _ = source.dispose().await;
        }
    }

    /// Passes on to each widget what is pushed to it. Does not end.
    pub async fn hear_of_pushes(self) {
        let mut news = self.worker.news();
        loop {
            let to = match news.recv().await {
                Ok(news) => Some(news.widget_id),
                // To whom they were isn't known: each gets what it has now.
                Err(RecvError::Lagged(_)) => None,
                Err(RecvError::Closed) => return,
            };
            let open = self.open();
            let pushed = open.values().filter(|feed| feed.source.is_none());
            for feed in pushed.filter(|feed| to.as_ref().is_none_or(|to| *to == feed.widget_id)) {
                if let Some(last) = self.worker.pushed(&feed.widget_id) {
                    let _ = feed.events.try_send(json!(last.whole()));
                }
            }
        }
    }

    /// The widget was written again or removed: what it observed ends.
    pub async fn end_all(&self, widget_id: &str) {
        self.end_those(|feed| feed.widget_id == widget_id).await;
    }

    /// Nothing is observed for any widget any more.
    pub async fn end_every(&self) {
        self.end_those(|_| true).await;
    }

    async fn end_those(&self, which: impl Fn(&Feed) -> bool) {
        let its: Vec<String> = {
            let open = self.open();
            let its = open.iter().filter(|(_, feed)| which(feed));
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
        if observed.observer_id == ARCHIVED {
            self.archived.fetch_add(1, Ordering::SeqCst);
            return true;
        }
        if observed.observer_id == HOME {
            self.worker.dashboard_changed();
            return true;
        }
        let Some(observer) = observed.observer_id.strip_prefix(OURS) else {
            return false;
        };
        let Some(event) = observed.output.and_then(|mut told| {
            let told = told.as_object_mut()?;
            told.remove("event")
        }) else {
            return false;
        };
        let open = self.open();
        let feed = open.get(observer);
        feed.is_some_and(|feed| feed.events.try_send(event).is_ok())
    }

    /// Why the person doesn't have these events on the Dashboard any more.
    async fn taken_off(&self, theirs: &Theirs) -> Option<ObserveRejection> {
        match self.worker.get(&theirs.widget_id).await {
            Ok(widget) => seen(&widget, theirs.at, &theirs.function, true)
                .err()
                .map(rejection),
            Err(refusal) if refusal.code == NOT_FOUND => Some(no(NOT_FOUND, refusal.message)),
            Err(_) => None,
        }
    }

    /// The events of one observer, in their order and not too close together.
    async fn pass_on(
        self,
        observer: Observer,
        mut theirs: Theirs,
        mut events: mpsc::Receiver<Value>,
    ) {
        'events: while let Some(mut event) = events.recv().await {
            let mut old = theirs.known.elapsed() >= KNOWN;
            loop {
                // Its observer ended, and what waits behind this is for nobody either.
                if events.is_closed() {
                    return;
                }
                let (known, archived) = (Instant::now(), self.archived.load(Ordering::SeqCst));
                if !old && theirs.archived == archived {
                    break;
                }
                let others = self.worker.others().as_ref();
                match not_put_away(others, &theirs.session_id, theirs.at, true).await {
                    Ok(()) => (theirs.known, theirs.archived, old) = (known, archived, false),
                    Err(refused) if refused.code == codes::GATE_AWAY => {
                        // It may be back for the next one. After what was pushed last
                        // there is none.
                        if theirs.function != DATA {
                            continue 'events;
                        }
                        tokio::time::sleep(KNOWN).await;
                    }
                    Err(refused) => {
                        observer.reject(refused.code, refused.why);
                        return;
                    }
                }
            }
            if theirs.at == At::Dashboard
                && let Some(refused) = self.taken_off(&theirs).await
            {
                observer.reject(refused.code, refused.message);
                return;
            }
            if theirs.function == DATA {
                // Read after the queue is empty: what comes from here on is one more.
                while events.try_recv().is_ok() {}
                if let Some(last) = self.worker.pushed(&theirs.widget_id) {
                    event = json!(last.whole());
                }
            }
            let feeding = Feeding {
                observer: observer.id().to_string(),
                event,
            };
            let call = CallRequest {
                action: Some(CallAction::Void),
                ..CallRequest::new(FEED, json!(feeding))
            };
            if let Err(error) = self.iii.call(call).await {
                tracing::warn!(%error, "an event wasn't passed on to a widget");
            }
            tokio::time::sleep(APART).await;
        }
    }
}

impl AddedHook for Feeds {
    async fn on_added(&self, observer: Observer) -> Result<(), ObserveRejection> {
        let args: FeedArgs = observer.args()?;
        self.begin(&observer, args).await
    }
}

impl RemovedHook for Feeds {
    async fn on_removed(&self, observer: Observer) {
        self.end(observer.id()).await;
    }
}
