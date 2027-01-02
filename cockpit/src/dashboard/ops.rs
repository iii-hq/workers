//! The ops as whoever calls `cockpit::dashboard::apply` reads them: the schema
//! of what [`crate::dashboard::reduce`] does.

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::dashboard::model::Opens;

/// One change of the Dashboard. `view` is a view's id or name, also of one that
/// an earlier op of the same call added. At most one of `at` (an index from 0),
/// `before` and `after` (an id) says where; without them, the end.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    /// Puts a widget in a view.
    Add {
        view: String,
        /// From cockpit::dashboard::widgets, like `chat` or `system/machine`.
        kind: String,
        /// `S`, `M`, `L` or `XL`, of those it comes in. Left out: its own.
        size: Option<String>,
        /// Its settings, as cockpit::dashboard::widgets with `kind` lists them.
        params: Option<Map<String, Value>>,
        /// Leave it out: the answer has the one it got.
        id: Option<String>,
        at: Option<u64>,
        before: Option<String>,
        after: Option<String>,
    },
    /// Takes a widget off.
    Remove { view: String, id: String },
    /// Moves a widget in its view, or to another.
    Move {
        view: String,
        id: String,
        to_view: Option<String>,
        at: Option<u64>,
        before: Option<String>,
        after: Option<String>,
    },
    Resize {
        view: String,
        id: String,
        /// `S`, `M`, `L` or `XL`, of those it comes in.
        size: String,
    },
    /// Sets a widget's settings.
    Params {
        view: String,
        id: String,
        /// All of them, or with `merge` only those to change; `null` takes them
        /// away.
        params: Option<Map<String, Value>>,
        merge: Option<bool>,
    },
    /// Makes a view.
    AddView {
        /// 1 to 40 characters. A second "Today" becomes "Today 2".
        name: String,
        /// Its widgets, in reading order.
        items: Option<Vec<NewItem>>,
        /// Instead of `items`: the view to start as a copy of.
        copy: Option<String>,
        /// Where it shows: `computer`, `phone`. Left out: everywhere.
        on: Option<Vec<String>>,
        /// The hours at which it is the view that opens by itself.
        opens: Option<Opens>,
        /// `true` for a view that answers a question: one device shows it, and
        /// it goes after a day. It is the device looking at the Dashboard;
        /// `{device}` names another.
        temp: Option<Value>,
        /// Leave it out: the answer has the one it got.
        id: Option<String>,
        at: Option<u64>,
        before: Option<String>,
        after: Option<String>,
    },
    /// Changes a view. What is left out stays; `null` takes `on` or `opens`
    /// away.
    SetView {
        view: String,
        name: Option<String>,
        on: Option<Vec<String>>,
        opens: Option<Opens>,
        /// `false` keeps a temporary view.
        temp: Option<bool>,
    },
    /// Deletes a view and what is in it. Only when the person asks for it.
    RemoveView { view: String },
    /// Moves a view among the tabs.
    MoveView {
        view: String,
        at: Option<u64>,
        before: Option<String>,
        after: Option<String>,
    },
}

/// A widget of a new view.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct NewItem {
    /// From cockpit::dashboard::widgets, like `chat` or `system/machine`.
    pub kind: String,
    /// `S`, `M`, `L` or `XL`, of those it comes in. Left out: its own.
    pub size: Option<String>,
    /// Its settings, as cockpit::dashboard::widgets with `kind` lists them.
    pub params: Option<Map<String, Value>>,
}
