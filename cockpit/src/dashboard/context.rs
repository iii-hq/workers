//! What the person chose for the Context, the pane beside a conversation in
//! the iii app: which of the workers' widgets show there, which are folded to
//! their one line, and in which order. One choice for every conversation, and
//! the same on every device.
//!
//! Which widgets there are, this worker doesn't look at: they come and go
//! with the workers and with what each knows of a conversation, and what was
//! chosen for one that is away is still there when it comes back. One the
//! person never touched has no choice here, and the app decides.
//!
//! One record, written as the board is: if it is what it was, and on disk
//! before anybody hears of it. Only the person's apps change it.

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};

use iii_sdk::runtime::FunctionRef;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::Mutex;

use crate::dashboard::bus::{Bus, Event};
use crate::dashboard::records::{CONTEXT, Records, Unavailable};
use crate::dashboard::refusal::{BAD_CHOICE, Refusal, STALE, STATE_UNAVAILABLE};
use crate::dashboard::served::Served;

pub const GET_FN: &str = "cockpit::context::get";
pub const SET_FN: &str = "cockpit::context::set";
pub const ON_CHANGED_FN: &str = "cockpit::context::on-changed";

const GET_DESCRIPTION: &str = "For the iii app: what the person chose for the workers' widgets beside a conversation, one \
     choice on every device. Answers { rev, widgets: { \"<ns>/<widget>\": { shown?, open? } }, order }; a widget that is \
     not there has no choice of theirs.";
const SET_DESCRIPTION: &str = "For the iii app: the person shows, hides, folds or opens a widget beside a conversation, or \
     puts them in another order. What is left out stays, and null takes a choice back. Answers all of it, as \
     cockpit::context::get does.";
const ON_CHANGED_DESCRIPTION: &str = "The person chose something else for the widgets beside a conversation: observe it. \
     It has all of it, as cockpit::context::get answers. Only the cockpit worker calls it.";
const PERSONS: &str = "What shows beside a conversation is the person's to choose, there";

/// Of the stored record.
const VERSION: u32 = 1;
/// How often a change is made again on what somebody else wrote meanwhile, or
/// on an answer that was lost.
const TRIES: usize = 5;
/// Widgets with a choice, and places in the order. A person has a few.
const MOST: usize = 200;
/// Characters of `<ns>/<widget>`.
const MAX_KEY: usize = 100;

// ---- the choice -------------------------------------------------------------

/// What was chosen for one widget.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Chosen {
    /// Whether it is there when it has something to show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<bool>,
    /// Whether it is whole, or only its line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<bool>,
    /// Keys of a newer version, kept as they came.
    #[serde(flatten)]
    #[schemars(skip)]
    extra: Map<String, Value>,
}

/// All of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Choice {
    v: u32,
    /// Goes up with each change.
    pub rev: u64,
    /// By `<ns>/<widget>`.
    #[serde(default)]
    pub widgets: BTreeMap<String, Chosen>,
    /// `<ns>/<widget>`, from the top: those that are not in it come after.
    #[serde(default)]
    pub order: Vec<String>,
    /// Keys of a newer version, kept as they came.
    #[serde(flatten)]
    #[schemars(skip)]
    extra: Map<String, Value>,
}

impl Choice {
    fn new(rev: u64) -> Self {
        Self {
            v: VERSION,
            rev,
            widgets: BTreeMap::new(),
            order: Vec::new(),
            extra: Map::new(),
        }
    }

    fn read(raw: &Value) -> Result<Self, Unavailable> {
        if raw.is_null() {
            return Ok(Self::new(0));
        }
        if raw["v"].as_u64().is_some_and(|v| v > VERSION.into()) {
            let why = "a newer cockpit worker wrote it: update this one";
            return Err(Unavailable::nothing_done(why));
        }
        Self::deserialize(raw).or_else(|why| {
            tracing::error!(%why, "what was chosen for the Context cannot be read: it starts again");
            Ok(Self::new(raw["rev"].as_u64().unwrap_or(0)))
        })
    }
}

// ---- what they take ---------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetRequest {}

/// A field that is there and null, apart from one that isn't.
pub(crate) fn given<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(deserializer).map(Some)
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct SetRequest {
    /// `<ns>/<widget>`, for `shown` and `open`.
    pub widget: Option<String>,
    /// Whether it is there; null takes the choice back.
    #[serde(default, deserialize_with = "given")]
    #[schemars(with = "Option<bool>")]
    pub shown: Option<Option<bool>>,
    /// Whether it is whole, or only its line; null takes the choice back.
    #[serde(default, deserialize_with = "given")]
    #[schemars(with = "Option<bool>")]
    pub open: Option<Option<bool>>,
    /// The widgets from the top, whole.
    pub order: Option<Vec<String>>,
    /// Refuses the change when the choice is at another revision.
    pub if_rev: Option<u64>,
}

fn bad(message: impl Into<String>) -> Refusal {
    Refusal::new(BAD_CHOICE, message)
}

/// `key`, when it can name a worker's widget.
fn widget(key: &str) -> Result<String, Refusal> {
    let key = key.trim();
    if key.split_once('/').is_some_and(|(ns, _)| ns == "widget") {
        return Err(bad(
            "this one is an agent's, and is in the Context of its own conversation: the iii app chooses it with \
             cockpit::widgets::context",
        ));
    }
    let named = key.split_once('/').is_some_and(|(ns, id)| {
        let plain = |c: char| !c.is_whitespace() && !c.is_control() && c != '/';
        !ns.is_empty() && !id.is_empty() && ns.chars().chain(id.chars()).all(plain)
    });
    match named && key.chars().count() <= MAX_KEY {
        true => Ok(key.to_string()),
        false => Err(bad(
            "a widget is \"<ns>/<widget>\", as the worker declares it: \"kanban/project\"",
        )),
    }
}

// ---- what they do -----------------------------------------------------------

pub struct Contexts {
    bus: Arc<dyn Bus>,
    records: Records,
    /// One change at a time.
    changing: Mutex<()>,
    /// As read or written last: what is answered while State is away.
    last: RwLock<Option<Choice>>,
}

fn unavailable(error: Unavailable) -> Refusal {
    let message = match error.perhaps_done {
        true => format!(
            "nobody knows whether what shows beside a conversation was changed: {}. Look again",
            error.why
        ),
        false => format!(
            "what shows beside a conversation cannot be read or changed now: {}. Nothing was changed",
            error.why
        ),
    };
    Refusal::new(STATE_UNAVAILABLE, message)
}

impl Contexts {
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        Self {
            records: Records::new(bus.clone()),
            bus,
            changing: Mutex::default(),
            last: RwLock::default(),
        }
    }

    fn remember(&self, choice: &Choice) {
        let mut last = self.last.write().unwrap_or_else(PoisonError::into_inner);
        *last = Some(choice.clone());
    }

    pub async fn get(&self) -> Result<Choice, Refusal> {
        match self.records.get(CONTEXT).await {
            Ok(raw) => {
                let choice = Choice::read(&raw).map_err(unavailable)?;
                self.remember(&choice);
                Ok(choice)
            }
            Err(away) => {
                let last = self.last.read().unwrap_or_else(PoisonError::into_inner);
                last.clone().ok_or_else(|| unavailable(away))
            }
        }
    }

    pub async fn set(&self, request: SetRequest) -> Result<Choice, Refusal> {
        let chosen = request.widget.as_deref().map(widget).transpose()?;
        if chosen.is_none() && (request.shown.is_some() || request.open.is_some()) {
            return Err(bad("`shown` and `open` are of a `widget`: say which"));
        }
        let order = match &request.order {
            Some(order) => {
                let mut whole: Vec<String> = Vec::new();
                for key in order {
                    let key = widget(key)?;
                    if !whole.contains(&key) {
                        whole.push(key);
                    }
                }
                Some(whole)
            }
            None => None,
        };
        let make = |own: &Choice| {
            let mut next = own.clone();
            if let Some(key) = &chosen {
                let mut one = next.widgets.remove(key).unwrap_or_default();
                one.shown = request.shown.unwrap_or(one.shown);
                one.open = request.open.unwrap_or(one.open);
                if one != Chosen::default() {
                    next.widgets.insert(key.clone(), one);
                }
            }
            if let Some(order) = &order {
                next.order.clone_from(order);
            }
            match next.widgets.len().max(next.order.len()) > MOST {
                true => Err(bad(format!("at most {MOST} widgets have a choice here"))),
                false => Ok(next),
            }
        };
        self.change(request.if_rev, make).await
    }

    /// Changes what is stored, one change at a time, and tells who observes.
    async fn change(
        &self,
        if_rev: Option<u64>,
        make: impl Fn(&Choice) -> Result<Choice, Refusal>,
    ) -> Result<Choice, Refusal> {
        let _one = self.changing.lock().await;
        for _ in 0..TRIES {
            let raw = self.records.get(CONTEXT).await.map_err(unavailable)?;
            let own = Choice::read(&raw).map_err(unavailable)?;
            if if_rev.is_some_and(|rev| rev != own.rev) {
                let message = format!("the choice is at revision {}: look again", own.rev);
                return Err(Refusal::new(STALE, message));
            }
            let mut next = make(&own)?;
            if next == own {
                self.remember(&own);
                return Ok(own);
            }
            next.rev = own.rev.saturating_add(1);
            if !self.write(&raw, &json!(next)).await? {
                continue;
            }
            self.remember(&next);
            self.bus.emit(Event {
                function_id: ON_CHANGED_FN,
                event: json!(next),
                waits: true,
            });
            return Ok(next);
        }
        let busy = "other devices change it all the time";
        Err(unavailable(Unavailable::nothing_done(busy)))
    }

    /// `false`: somebody else wrote meanwhile. A write whose answer was lost is
    /// made again: once there, it is there.
    async fn write(&self, there: &Value, value: &Value) -> Result<bool, Refusal> {
        let mut lost = None;
        for _ in 0..TRIES {
            match self.records.swap(CONTEXT, there, value).await {
                Ok(swap) => return Ok(swap.stored(value)),
                Err(error) if error.perhaps_done => lost = Some(error),
                Err(error) => return Err(unavailable(lost.unwrap_or(error))),
            }
        }
        Err(unavailable(lost.expect("it was lost each time")))
    }
}

pub(crate) fn register(served: Served<'_>) -> Vec<FunctionRef> {
    vec![
        served.function(
            GET_FN,
            GET_DESCRIPTION,
            |home, _request: GetRequest| async move { home.contexts.get().await },
        ),
        served.function(SET_FN, SET_DESCRIPTION, |home, request| async move {
            home.person(SET_FN, PERSONS).await?;
            home.contexts.set(request).await
        }),
        served.event::<Choice>(ON_CHANGED_FN, ON_CHANGED_DESCRIPTION),
    ]
}
