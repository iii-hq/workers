//! The board: an engine's Dashboard as its devices keep it. The worker keeps
//! what it does not know (a kind, a size, a key) as it came.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The format of the board.
pub const VERSION: u32 = 1;

/// Everything the Dashboard shows: its views, in the order of the tabs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Board {
    /// The format, 1.
    pub v: u32,
    /// Goes up by one with each change.
    pub rev: u64,
    pub views: Vec<View>,
}

impl Default for Board {
    fn default() -> Self {
        Self {
            v: VERSION,
            rev: 0,
            views: Vec::new(),
        }
    }
}

impl Board {
    pub fn view(&self, id: &str) -> Option<&View> {
        self.views.iter().find(|view| view.id == id)
    }

    /// The view a person or an agent means by `named`: its id, its name, or
    /// its name without regard to case.
    pub fn find(&self, named: &str) -> Option<usize> {
        let named = named.trim();
        let by = |same: &dyn Fn(&View) -> bool| self.views.iter().position(same);
        by(&|view| view.id == named)
            .or_else(|| by(&|view| view.name == named))
            .or_else(|| by(&|view| view.name.to_lowercase() == named.to_lowercase()))
    }

    /// The first view kept that a device of `form` shows; when it shows none,
    /// the first kept. `None`: nothing is kept but temporary views.
    pub fn first_on(&self, form: Option<&str>) -> Option<&View> {
        let mut kept = self.views.iter().filter(|view| view.temp.is_none());
        let first = kept.clone().next();
        kept.find(|view| view.shows_on(form)).or(first)
    }

    pub fn order(&self) -> Vec<String> {
        self.views.iter().map(|view| view.id.clone()).collect()
    }
}

/// One tab of the Dashboard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct View {
    pub id: String,
    pub name: String,
    /// Its widgets, in reading order. The order is the only position there
    /// is: each screen packs them in it.
    pub items: Vec<Item>,
    /// Where it shows: `computer`, `phone`. Absent: everywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Vec<String>>,
    /// The hours at which it is the view that opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opens: Option<Opens>,
    /// A temporary view: only one device shows it, until its time comes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temp: Option<Temp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_by: Option<By>,
    /// Milliseconds since 1970.
    pub created_at: u64,
    /// Milliseconds since 1970: when it or its widgets last changed.
    pub updated_at: u64,
    /// Keys of a newer version, kept as they came.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A view that one page fills, in place of widgets, has it here:
/// `widgets/<id>`, a page that the worker `widgets` keeps. Only the person puts
/// one there. It is a key that an app which draws no pages keeps as it came.
pub const PAGE: &str = "page";
/// What the page may do, as the person saw it: `{calls, observes}`, a list of
/// functions each. A later version of it that has more waits for them.
pub const SAW: &str = "saw";

impl View {
    /// The page that fills it.
    pub fn page(&self) -> Option<&str> {
        self.extra.get(PAGE)?.as_str()
    }

    pub fn item(&self, id: &str) -> Option<usize> {
        self.items.iter().position(|item| item.id == id)
    }

    /// Whether every device of `form` shows it: a temporary one is a single
    /// device's. A device that does not say its form shows what all of them do.
    pub fn shows_on(&self, form: Option<&str>) -> bool {
        let on = |on: &Vec<String>| form.is_some_and(|form| on.iter().any(|shown| shown == form));
        self.temp.is_none() && self.on.as_ref().is_none_or(on)
    }
}

/// One widget of a view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Item {
    /// Unique in its view. A built-in's is its kind.
    pub id: String,
    /// A built-in's key (`chat`) or a worker's widget (`system/machine`).
    pub kind: String,
    /// `S`, `M`, `L` or `XL`.
    pub size: String,
    /// Its settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Map<String, Value>>,
    /// Keys of a newer version, kept as they came.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Hours of the day by the device's clock. `from` after `to` crosses
/// midnight.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Opens {
    /// `HH:MM`.
    pub from: String,
    /// `HH:MM`.
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Temp {
    /// The id of the device that shows it.
    pub device: String,
    /// Milliseconds since 1970: when it goes.
    pub until: u64,
}

/// Who did something, as the engine says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct By {
    pub kind: Who,
    /// The device it was done on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceName>,
    /// The chat of the agent that did it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The harness that chat runs in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    /// One of the person's apps, and nothing else.
    Person,
    Agent,
    /// Any other: a worker's own call, a caller nobody knows, or a temporary
    /// view whose time came.
    Worker,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeviceName {
    pub id: String,
    /// What the person calls it.
    pub name: String,
}
