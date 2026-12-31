//! `harness::outside::feed` — what is observed for a conversation while none of
//! its turns observes it: a widget its agent wrote shows a thing as it changes.
//! The worker that runs the widget observes this function; the harness observes
//! the source, and passes each event on.
//!
//! It is held here, and not by that worker, for two reasons. Every call the harness
//! makes for any conversation leaves on one connection, so what another
//! conversation's agent was answered is an event of the source too: only here is it
//! known whose each call was ([`heard_by`], one rule for this and for what agents
//! observe), and what isn't this conversation's never leaves the harness. And a
//! source that delivers by itself sends its event bare, which [`delivered`] reads.
//!
//! It is judged as the agent's own `harness::observe` is in a turn, and again while
//! it goes on: rules made tighter, or a conversation deleted, end it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::protocol::observe_codes;
use iii_sdk::{
    AddedHook, CallAction, CallRequest, Match, ObserveRejection, Observer, ObserverHandle,
    ObserverOptions, ObserverState, RegisterFunction, RemovedHook,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::{No, check, hooked, observation, observing, record_of};
use crate::bindings::SourceSpec;
use crate::deps::Deps;
use crate::functions::observe::OBSERVE_ID;
use crate::functions::observer_deliver::{DeliverInput, Origin, delivered, heard_by};
use crate::types::turn::TurnRecord;

pub const FEED_ID: &str = "harness::outside::feed";
/// Where the events of the sources come in.
pub const ON_EVENT_ID: &str = "harness::outside::on-event";
const FEED_DESC: &str = "Internal: what a worker observes for a conversation while no turn does (a widget the agent \
wrote), by the rules of the agent's own harness::observe. Observe it with { session_id, by, function_id, args?, \
filters? }: one call for each event of `function_id` that this conversation may hear, with the event. It ends in \
`error`, with a code of harness::outside::call, when the rules say no later on. Private: only the harness calls it.";
const ON_EVENT_DESC: &str = "Internal: takes the events of what is observed for conversations outside their turns. \
Only the engine's own deliveries are taken.";

/// In front of the id of the worker's observer, the id of ours.
const OURS: &str = "outside-feed-";
/// Observers at once, of every conversation.
const ALL: usize = 1_000;
/// Events of one observer that wait. One more is dropped.
const WAITING: usize = 64;
/// In bytes. A larger event is dropped.
const LARGEST: usize = 64 << 10;
/// How long a source that isn't there yet holds the answer back, and with it every
/// other one asked for meanwhile: the hooks of a function run one at a time. What it
/// says later is said by `on_state_change`.
const SOON: Duration = Duration::from_millis(500);
/// How long what the rules said is good for.
const JUDGED_FOR: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FeedArgs {
    pub session_id: String,
    /// What observes, by one name for one thing at one version
    /// (`widget:<id>@<version>`).
    pub by: String,
    /// The function to observe.
    pub function_id: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub args: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub filters: Value,
}

/// One event, for one observer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Feeding {
    pub observer: String,
    pub event: Value,
}

/// What the observer gets of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Fed {
    pub event: Value,
}

struct Heard {
    event: Value,
    origin: Option<Origin>,
}

struct Feed {
    source: ObserverHandle,
    heard: mpsc::Sender<Heard>,
}

/// What is observed now, by the ids of the workers' observers.
#[derive(Clone)]
pub(crate) struct Feeds {
    deps: Arc<Deps>,
    open: Arc<Mutex<HashMap<String, Feed>>>,
    judged_for: Duration,
}

/// Registers the two functions, the hooks first: they see every observer.
pub(crate) fn register(deps: &Arc<Deps>) {
    register_judging_every(deps, JUDGED_FOR);
}

pub(crate) fn register_judging_every(deps: &Arc<Deps>, judged_for: Duration) {
    let feeds = Feeds {
        deps: deps.clone(),
        open: Arc::default(),
        judged_for,
    };
    let iii = &deps.iii;
    let hearing = feeds.clone();
    iii.register_function(
        ON_EVENT_ID,
        RegisterFunction::new(move |input: DeliverInput| {
            hearing.hears(input.0);
            // A source that waits for its observers to take a message reads this as
            // a yes: looking on holds nothing back.
            Ok::<_, Error>(Value::Null)
        })
        .description(ON_EVENT_DESC)
        .metadata(json!({ "internal": true })),
    );
    iii.on_observer_added_for(FEED_ID, feeds.clone());
    iii.on_observer_removed_for(FEED_ID, feeds);
    iii.on_observation_match_for(
        FEED_ID,
        Match::predicate(|observer, call| call.input["observer"] == observer.id()),
    );
    iii.register_function(
        FEED_ID,
        RegisterFunction::new(|feeding: Feeding| {
            Ok::<_, Error>(Fed {
                event: feeding.event,
            })
        })
        .description(FEED_DESC)
        .metadata(json!({ "internal": true }))
        .args_format::<FeedArgs>()
        .private(),
    );
}

/// The conversation as it is, and the source it observes by itself.
async fn allowed(deps: &Deps, args: &FeedArgs) -> Result<(TurnRecord, SourceSpec), No> {
    let away = |error: crate::error::HarnessError| No::new("gate_away", error.to_string());
    let record = record_of(deps, &args.session_id).await.map_err(away)??;
    let said = observation(&args.function_id, &args.args, &args.filters);
    match observing(deps, &record, &said).await? {
        (true, source) => Ok((record, source)),
        (false, _) => Err(No::new(
            "would_ask",
            format!(
                "The person has to allow observing {} in this conversation, and nobody asks them for a widget.",
                args.function_id
            ),
        )),
    }
}

fn refused(No(code, why): No) -> ObserveRejection {
    ObserveRejection::new(code, why)
}

fn coded(error: Error) -> ObserveRejection {
    match error {
        Error::Remote { code, message, .. } => ObserveRejection::new(code, message),
        other => ObserveRejection::from(other),
    }
}

/// An event as the code of a widget reads it, or `None` when it hears nothing of it.
/// Each one passes here, once, and leaves no other way.
///
/// So this is where a private value is cut out of it (`secrets::form::scrub`), by the
/// rule of what agents observe in the conversation `args.session_id`. A filter is an
/// answer as well: a call that `args.filters` match only by what is cut is no event.
async fn heard_here(deps: &Deps, args: &FeedArgs, heard: Heard) -> Option<Value> {
    let Heard { event, origin } = heard;
    if let Some(origin) = &origin
        && heard_by(deps, origin, &args.session_id).await.is_err()
    {
        return None;
    }
    Some(event)
}

/// What a source said when it refused, or stopped, in the words a widget reads: as
/// [`heard_here`], for a worker quotes what it likes.
async fn told_here(_deps: &Deps, _args: &FeedArgs, reason: ObserveRejection) -> ObserveRejection {
    reason
}

impl Feeds {
    fn open(&self) -> MutexGuard<'_, HashMap<String, Feed>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn begins(&self, observer: &Observer) -> Result<(), ObserveRejection> {
        let args: FeedArgs = observer.args()?;
        check(&args.session_id, Some(&args.by), &args.function_id)
            .map_err(|e| ObserveRejection::new(observe_codes::INVALID_ARGS, e.to_string()))?;
        let asked = Instant::now();
        let (record, source) = allowed(&self.deps, &args).await.map_err(refused)?;
        let said = observation(&args.function_id, &args.args, &args.filters);
        let namespace = crate::clients::engine::resolve_namespace(OBSERVE_ID, None);
        let call_id = crate::ids::new_call_id();
        let left = hooked(&self.deps, &record, &call_id, OBSERVE_ID, &namespace, &said);
        if left.await.map_err(refused)? != said {
            let why = "A hook changes what is observed, which only a turn can follow.";
            return Err(ObserveRejection::new("not_allowed", why));
        }
        // The engine asks again after it was away.
        self.ends(observer.id()).await;
        let handle = {
            let mut open = self.open();
            if open.len() >= ALL {
                let why = "Too many things are observed outside turns.";
                return Err(ObserveRejection::new("too_many", why));
            }
            let options = ObserverOptions::default().id(format!("{OURS}{}", observer.id()));
            let iii = &self.deps.iii;
            let handle = iii.observe_with(source.to_source(), ON_EVENT_ID, options);
            let (heard, waiting) = mpsc::channel(WAITING);
            tokio::spawn(
                self.clone()
                    .passes_on(observer.clone(), args.clone(), asked, waiting),
            );
            let source = handle.clone();
            open.insert(observer.id().to_string(), Feed { source, heard });
            handle
        };
        // The source may refuse it later as well: its settings changed.
        let (told, deps, of) = (observer.clone(), self.deps.clone(), args.clone());
        let rt = tokio::runtime::Handle::current();
        handle.on_state_change(move |state, reason| {
            if let (ObserverState::Error, Some(reason)) = (state, reason) {
                let (told, deps, of) = (told.clone(), deps.clone(), of.clone());
                let reason = ObserveRejection::new(reason.code.as_str(), reason.message.as_str());
                rt.spawn(async move {
                    let reason = told_here(&deps, &of, reason).await;
                    told.reject(reason.code, reason.message);
                });
            }
        });
        // A source that isn't here now may come: it is waited for.
        match tokio::time::timeout(SOON, handle.ready()).await {
            Ok(Ok(())) | Err(_) => Ok(()),
            Ok(Err(error)) => {
                self.ends(observer.id()).await;
                Err(told_here(&self.deps, &args, coded(error)).await)
            }
        }
    }

    async fn ends(&self, observer: &str) {
        let feed = self.open().remove(observer);
        if let Some(feed) = feed {
            let _ = feed.source.dispose().await;
        }
    }

    /// An event of a source, by iii's delivery or as the source itself sends it.
    fn hears(&self, input: Value) {
        // Anybody can call a function; only the engine says through which observer.
        let activation = iii_sdk::current_invocation().and_then(|call| call.activation);
        let Some(ours) = activation.map(|activation| activation.observer_id) else {
            return;
        };
        let Some(observer) = ours.strip_prefix(OURS) else {
            return;
        };
        let (_, event, origin) = delivered(input, Some(&json!({ "__binding": ours })));
        if event.to_string().len() > LARGEST {
            tracing::warn!(observer, "an event too large to pass on was dropped");
            return;
        }
        if let Some(feed) = self.open().get(observer) {
            let _ = feed.heard.try_send(Heard { event, origin });
        }
    }

    /// The events of one observer, in their order. `judged`: when the rules were
    /// asked last.
    async fn passes_on(
        self,
        observer: Observer,
        args: FeedArgs,
        mut judged: Instant,
        mut heard: mpsc::Receiver<Heard>,
    ) {
        let deps = &self.deps;
        while let Some(heard) = heard.recv().await {
            if judged.elapsed() >= self.judged_for {
                let asked = Instant::now();
                match allowed(deps, &args).await {
                    Ok(_) => judged = asked,
                    // Nobody says yes now. Whoever does may be back for the next one.
                    Err(No("gate_away", why)) => {
                        tracing::warn!(by = %args.by, function_id = %args.function_id, "an event was not passed on: {why}");
                        continue;
                    }
                    Err(No(code, why)) => {
                        observer.reject(code, why);
                        return;
                    }
                }
            }
            let Some(event) = heard_here(deps, &args, heard).await else {
                continue;
            };
            let feeding = Feeding {
                observer: observer.id().to_string(),
                event,
            };
            let call = CallRequest {
                action: Some(CallAction::Void),
                ..CallRequest::new(FEED_ID, json!(feeding))
            };
            if let Err(error) = deps.iii.call(call).await {
                tracing::warn!(by = %args.by, %error, "an event was not passed on");
            }
        }
    }
}

impl AddedHook for Feeds {
    async fn on_added(&self, observer: Observer) -> Result<(), ObserveRejection> {
        self.begins(&observer).await
    }
}

impl RemovedHook for Feeds {
    async fn on_removed(&self, observer: Observer) {
        self.ends(observer.id()).await;
    }
}
