//! `github::items::on-change`: these items changed, read them again.
//!
//! It is called at once after a write through this worker, and when the worker
//! sees a change at GitHub. It looks only while something observes it, and by
//! asking the question that a list of the same repositories asks: with a page
//! open the two are one request. It is no watch, and observes none: a page that
//! observes it takes no news from a chat.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use chrono::Utc;
use iii_sdk::errors::Error;
use iii_sdk::{
    CallAction, CallRequest, IIIClient, Match, ObserveRejection, Observer, RegisterFunction,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio::sync::broadcast::Receiver;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::time::Instant;

use super::change::{Change, changes};
use super::format::{Kind, id_of};
use super::looks::Looks;
use super::me::{Host, me};
use super::names;
use super::problems::moment;
use crate::config::Config;
use crate::configuration::ConfigCell;
use crate::reads::kept::Order;

pub const ON_CHANGE_FN: &str = "github::items::on-change";
pub const ON_CHANGE_DESC: &str = "These pull requests and issues changed: read them again with github::items::read, or the list they are in. Called at once after a write through this worker (by: worker), and when the worker sees a change at GitHub (by: service), for which it looks every two to four minutes while something observes this. Args: `places` for some repositories only, else what concerns the signed-in account; `kinds` for one of the two. `items` has the ids of what is open and changed, was closed or is new; it is empty when a write did not say which. Several changes can come one after another, and one can come twice: wait a moment, then read once. For a page or a list. To follow one thing until it is done, watch it with github::pr::watch or github::issue::watch instead. Only the github worker calls it.";

/// The least between two looks, and between two tellings of checks alone.
pub(super) const LEAST: Duration = Duration::from_secs(120);
/// What one look at the watches found comes within this.
const TOGETHER: Duration = Duration::from_secs(1);

/// Who made a change known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum By {
    /// A write through this worker.
    Worker,
    /// A look at GitHub.
    Service,
}

/// A repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct At {
    /// Such as `github.com`.
    pub host: String,
    /// `owner/name`.
    pub scope: String,
}

impl At {
    /// A repository, by its name of now first and then by those it was asked
    /// for by before.
    pub(super) fn all(host: &str, scope: &str) -> Vec<Self> {
        let names = names::all(host, scope).into_iter();
        let at = |scope| Self {
            host: host.to_string(),
            scope,
        };
        names.map(at).collect()
    }
}

/// Items that changed. It carries ids and nothing that somebody wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ItemsChanged {
    /// The same when it is delivered again.
    pub event_id: String,
    /// When it was known (RFC 3339).
    pub at: String,
    /// The `id` of each. Empty when it is not known which of a repository.
    pub items: Vec<String>,
    /// Where they are. Empty when a write did not say it. A repository that was
    /// renamed is there by both names.
    pub places: Vec<At>,
    pub by: By,
}

/// Which changes an observer hears of; without a field, all.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub struct OnChangeArgs {
    /// Only these repositories.
    pub places: Option<Vec<At>>,
    /// Only pull requests, or only issues.
    pub kinds: Option<Vec<Kind>>,
}

impl OnChangeArgs {
    pub(super) fn wants(&self, event: &ItemsChanged) -> bool {
        let place = |at: &At| {
            let is = |b: &At| {
                at.host.eq_ignore_ascii_case(&b.host) && at.scope.eq_ignore_ascii_case(&b.scope)
            };
            event.places.iter().any(is)
        };
        let kind = |kind: &Kind| {
            let of = |id: &String| id.split_once(':').is_some_and(|(k, _)| k == kind.name());
            event.items.iter().any(of)
        };
        let places = self.places.as_ref();
        let kinds = self.kinds.as_ref();
        // One that does not say where or what may be about any.
        (event.places.is_empty() || places.is_none_or(|all| all.iter().any(place)))
            && (event.items.is_empty() || kinds.is_none_or(|all| all.iter().any(kind)))
    }
}

/// Register the event and start what raises it.
pub async fn register(iii: &Arc<IIIClient>, cell: &ConfigCell) {
    let came = Arc::new(Notify::new());
    let added = came.clone();
    iii.on_observer_added_for(ON_CHANGE_FN, move |obs: Observer| {
        let added = added.clone();
        async move {
            obs.args::<OnChangeArgs>()?;
            // Until it is accepted a look finds nobody who observes.
            tokio::spawn(async move {
                if obs.accepted().await.is_ok() {
                    added.notify_one();
                }
            });
            Ok::<_, ObserveRejection>(())
        }
    });
    iii.on_observation_match_for(
        ON_CHANGE_FN,
        Match::predicate(|obs, call| {
            let event = serde_json::from_value::<ItemsChanged>(call.input.clone());
            let args = obs.args::<OnChangeArgs>();
            args.is_ok_and(|args| event.is_ok_and(|event| args.wants(&event)))
        }),
    );
    iii.register_function(
        ON_CHANGE_FN,
        RegisterFunction::new(|event: ItemsChanged| Ok::<_, Error>(event))
            .description(ON_CHANGE_DESC)
            .metadata(crate::titles::metadata(ON_CHANGE_FN))
            .args_format::<OnChangeArgs>()
            .private(),
    );
    let teller = Teller {
        iii: iii.clone(),
        cell: cell.clone(),
    };
    let (told, mut batches) = unbounded_channel::<Vec<Change>>();
    tokio::spawn(gather(changes(), told));
    let (seen, mut events) = unbounded_channel();
    tokio::spawn(teller.clone().look(came, seen));
    let looker = teller.clone();
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            looker.emit(event).await;
        }
    });
    tokio::spawn(async move {
        while let Some(batch) = batches.recv().await {
            teller.tell(&batch).await;
        }
    });
}

/// Changes of nothing but checks, on their way out. A watch looks at them every
/// half a minute, and each telling makes every page read its list again: with
/// ten watched pull requests in CI that would be each time. So they are told
/// together, every two minutes at most.
#[derive(Default)]
pub(super) struct Checks {
    waits: Vec<Change>,
    /// When they are told. Nothing when nothing waits.
    pub due: Option<Instant>,
    told: Option<Instant>,
}

impl Checks {
    pub fn add(&mut self, change: Change, now: Instant) {
        let after = self.told.map_or(now, |told| told + LEAST);
        self.due.get_or_insert(after.max(now + TOGETHER));
        match self.waits.iter_mut().find(|c| c.place == change.place) {
            None => self.waits.push(change),
            Some(same) => {
                let new = |item: &(Kind, u64)| !same.items.contains(item);
                let new: Vec<(Kind, u64)> = change.items.into_iter().filter(new).collect();
                same.items.extend(new);
            }
        }
    }

    pub fn take(&mut self, now: Instant) -> Vec<Change> {
        (self.due, self.told) = (None, Some(now));
        std::mem::take(&mut self.waits)
    }
}

/// Changes in the order in which they are told: each at once, and those of
/// nothing but checks together.
pub(super) async fn gather(mut changed: Receiver<Change>, told: UnboundedSender<Vec<Change>>) {
    let mut checks = Checks::default();
    loop {
        let due = checks.due;
        let heard = tokio::select! {
            heard = changed.recv() => heard,
            () = tokio::time::sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                let _ = told.send(checks.take(Instant::now()));
                continue;
            }
        };
        match heard {
            Ok(change) if change.checks => checks.add(change, Instant::now()),
            Ok(change) => {
                let _ = told.send(vec![change]);
            }
            // Too many at once, and some are gone: everybody reads again.
            Err(RecvError::Lagged(_)) => {
                let _ = told.send(vec![Change::unknown()]);
            }
            Err(RecvError::Closed) => return,
        }
    }
}

#[derive(Clone)]
struct Teller {
    iii: Arc<IIIClient>,
    cell: ConfigCell,
}

impl Teller {
    async fn tell(&self, changes: &[Change]) {
        if changes.iter().any(|change| !change.wrote) {
            // A watch saw it before the lists did.
            super::forget_before(Order::next());
        }
        if !self.iii.is_observed(ON_CHANGE_FN) {
            return;
        }
        let cfg = self.cell.read().await.clone();
        for change in changes {
            let event = event(&cfg, change).await;
            self.emit(event).await;
        }
    }

    async fn emit(&self, event: ItemsChanged) {
        let input = match serde_json::to_value(&event) {
            Ok(input) => input,
            Err(e) => {
                tracing::warn!(error = %e, "{ON_CHANGE_FN}: the event does not serialize");
                return;
            }
        };
        let request = CallRequest {
            action: Some(CallAction::Void),
            ..CallRequest::new(ON_CHANGE_FN, input)
        };
        if let Err(e) = self.iii.call(request).await {
            tracing::warn!(error = %e, "{ON_CHANGE_FN} could not be called");
        }
    }

    async fn look(self, came: Arc<Notify>, told: UnboundedSender<ItemsChanged>) {
        let mut looks = Looks::default();
        loop {
            let mut wait = LEAST;
            if self.iii.is_observed(ON_CHANGE_FN) {
                let observers = self.iii.observers(ON_CHANGE_FN);
                let args = observers.iter().filter_map(|obs| obs.args().ok());
                let args: Vec<OnChangeArgs> = args.collect();
                let cfg = self.cell.read().await.clone();
                wait = looks.round(&cfg, &args, &told).await;
            } else {
                // Whoever comes next starts from where it stands then.
                looks = Looks::default();
            }
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = came.notified() => {}
            }
        }
    }
}

/// The event for a change that this worker heard of.
pub(super) async fn event(cfg: &Config, change: &Change) -> ItemsChanged {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let own = Host {
        told: None,
        name: me(cfg, None).await.ok().map(|me| me.host.clone()),
    };
    let places = change.place.as_ref().map(|(host, scope)| {
        let host = host.clone().unwrap_or_else(|| own.asked(None).name);
        At::all(&host, scope)
    });
    let places = places.unwrap_or_default();
    let ids = places.iter().flat_map(|at| {
        let ids = change.items.iter();
        ids.map(move |(kind, number)| id_of(*kind, &at.host, &at.scope, *number))
    });
    let now = Utc::now();
    let one = COUNT.fetch_add(1, Ordering::Relaxed);
    ItemsChanged {
        event_id: format!("{}:{one}", now.timestamp_micros()),
        at: moment(now),
        items: ids.collect(),
        by: if change.wrote {
            By::Worker
        } else {
            By::Service
        },
        places,
    }
}
