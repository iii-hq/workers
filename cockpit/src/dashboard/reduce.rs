//! The reducer: a board and a list of ops, to the board they make. Pure, and
//! the same in the iii app's devices: `tests/dashboard/fixtures/ops.json` holds the
//! cases every one of them runs.
//!
//! *Strictly* (an agent), one op that cannot be done refuses them all.
//! *Leniently* (a device, an undo), such an op is skipped and the rest is
//! done; kinds and sizes nobody here knows are stored as they came, and a
//! place beside a widget or a view that is gone is the end.

use std::collections::HashSet;

use serde_json::{Map, Value, json};

use crate::dashboard::kinds::{Kinds, is_built_in};
use crate::dashboard::model::{Board, By, Item, Opens, PAGE, SAW, Temp, View, Who};
use crate::dashboard::refusal::{
    BAD_PARAMS, LAST_VIEW, LIMIT, PERSON_ONLY, Refusal, UNKNOWN_VIEW, UNKNOWN_WIDGET, bad_op,
    joined, quoted,
};

/// Views, the temporary ones apart.
pub const MAX_VIEWS: usize = 24;
/// Temporary views of one device.
pub const MAX_TEMP: usize = 3;
/// Temporary views of all of them.
pub const MAX_ALL_TEMP: usize = 24;
/// Widgets in a view.
pub const MAX_ITEMS: usize = 60;
/// Characters in a view's name.
pub const MAX_NAME: usize = 40;
/// Bytes of a widget's settings and the keys nobody knows of it, as JSON, and
/// of those of a view.
pub const MAX_BYTES: usize = 8 * 1024;
/// Ops in one call.
pub const MAX_OPS: usize = 200;
/// How long a temporary view stays.
pub const TEMP_MS: u64 = 24 * 60 * 60 * 1000;

const MAX_ID: usize = 64;
const MAX_KIND: usize = 128;
const MAX_SIZE: usize = 16;
/// Kinds of screen that a view shows on.
const MAX_ON: usize = 8;
/// Functions that a page on the Dashboard may call and observe, and the
/// characters of one: more than `widgets` takes.
const MAX_SAW: usize = 64;
const MAX_FUNCTION: usize = 200;

/// How ops are put on a board, and what they may read besides it.
pub struct Putting<'a> {
    pub strict: bool,
    /// They are an undo's: a view comes back with who made it and when, and a
    /// view that was kept becomes temporary again.
    pub undo: bool,
    /// Milliseconds since 1970.
    pub now: u64,
    pub by: &'a By,
    /// The device a temporary view is for when the op names none.
    pub device: Option<&'a str>,
    pub kinds: &'a Kinds,
    /// A new id, 8 characters of `[a-z0-9]`.
    pub new_id: &'a mut dyn FnMut() -> String,
}

/// What the ops did.
#[derive(Debug, Clone, PartialEq)]
pub struct Reduced {
    /// With the `rev` it had: a call is one revision, whatever its ops.
    pub board: Board,
    /// What was done, normalised: ids filled in, `view` an id, the place
    /// `at`. What changed nothing is not here, unless an undo took it back: it
    /// did so all the same.
    pub ops: Vec<Value>,
    /// The ops that take it back.
    pub undo: Vec<Value>,
    pub skipped: Vec<Refused>,
}

/// An op that was not done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// Its place in the call.
    pub index: usize,
    pub why: Refusal,
}

/// Puts `ops` on `board`.
pub fn reduce(board: &Board, ops: &[Value], how: Putting) -> Result<Reduced, Refused> {
    let mut doing = Doing {
        board: board.clone(),
        how,
        ops: Vec::new(),
        undo: Vec::new(),
    };
    let mut skipped = Vec::new();
    // Views that an undo could not take a widget out of. They stay: the widget
    // was there before them.
    let mut stay: Vec<(&Value, Refusal)> = Vec::new();
    for (index, op) in ops.iter().enumerate() {
        let gone =
            |(view, _): &&(&Value, Refusal)| op["op"] == "remove_view" && op["view"] == **view;
        let done = match stay.iter().find(gone) {
            Some((_, why)) => Err(why.clone()),
            None => doing.op(op),
        };
        if let Err(why) = done {
            if doing.how.undo && op["to_view"].is_string() {
                stay.push((&op["view"], why.clone()));
            }
            let refused = Refused { index, why };
            if doing.how.strict {
                return Err(refused);
            }
            skipped.push(refused);
        }
    }
    let now = doing.how.now;
    let mut after = doing.board;
    for view in &mut after.views {
        if board.view(&view.id).is_none_or(|before| before != view) {
            view.updated_at = now;
        }
    }
    Ok(Reduced {
        board: after,
        ops: doing.ops,
        undo: doing.undo,
        skipped,
    })
}

type Op = Map<String, Value>;

/// The keys that say where something goes.
const PLACE: [&str; 3] = ["at", "before", "after"];

/// Each op and the keys it takes.
const OPS: [(&str, &[&str]); 9] = [
    (
        "add",
        &[
            "view", "kind", "size", "params", "id", "at", "before", "after",
        ],
    ),
    ("remove", &["view", "id"]),
    ("move", &["view", "id", "to_view", "at", "before", "after"]),
    ("resize", &["view", "id", "size"]),
    ("params", &["view", "id", "params", "merge"]),
    (
        "add_view",
        &[
            "id", "name", "items", "copy", "on", "opens", "temp", "at", "before", "after",
        ],
    ),
    ("set_view", &["view", "name", "on", "opens", "temp"]),
    ("remove_view", &["view"]),
    ("move_view", &["view", "at", "before", "after"]),
];

/// The keys of a view that its ops do not write.
const OF_A_VIEW: [&str; 3] = ["made_by", "created_at", "updated_at"];

/// The keys that mean something, in the board or in an op. On a view or a
/// widget none is ever one "that nobody knows": it would be kept beside the
/// field it is named after, and read back in its place.
pub const RESERVED: [&str; 23] = [
    "v",
    "rev",
    "views",
    "id",
    "name",
    "items",
    "on",
    "opens",
    "temp",
    "made_by",
    "created_at",
    "updated_at",
    "kind",
    "size",
    "params",
    "op",
    "view",
    "to_view",
    "merge",
    "copy",
    "at",
    "before",
    "after",
];

/// What a widget of a new view takes.
const OF_AN_ITEM: [&str; 4] = ["kind", "size", "params", "id"];

struct Doing<'a> {
    board: Board,
    how: Putting<'a>,
    ops: Vec<Value>,
    undo: Vec<Value>,
}

impl Doing<'_> {
    fn op(&mut self, op: &Value) -> Result<(), Refusal> {
        let op = op.as_object().ok_or_else(|| {
            bad_op(
                "an op is an object, like {\"op\":\"remove\",\"view\":\"Today\",\"id\":\"chat\"}",
            )
        })?;
        let name = op.get("op").and_then(Value::as_str).unwrap_or_default();
        let Some((name, keys)) = OPS.iter().find(|(known, _)| *known == name) else {
            let names = joined(OPS.iter().map(|(name, _)| name.to_string()));
            return Err(bad_op(format!(
                "there is no op \"{name}\"; the ops are {names}"
            )));
        };
        let of_a_page = name.ends_with("_view") && (op.contains_key(PAGE) || op.contains_key(SAW));
        if of_a_page && !self.how.undo && self.how.by.kind != Who::Person {
            return Err(Refusal::new(
                PERSON_ONLY,
                "only the person keeps a page on the Dashboard, with Keep above it in the iii app; they can ask for it there",
            ));
        }
        if self.how.strict
            && let Some(key) = op
                .keys()
                .find(|key| *key != "op" && !keys.contains(&key.as_str()))
        {
            let keys = joined(keys.iter().map(|key| key.to_string()));
            return Err(bad_op(format!("{name} has no \"{key}\"; it takes {keys}")));
        }
        match *name {
            "add" => self.add(op),
            "remove" => self.remove(op),
            "move" => self.move_item(op),
            "resize" => self.resize(op),
            "params" => self.params(op),
            "add_view" => self.add_view(op),
            "set_view" => self.set_view(op),
            "remove_view" => self.remove_view(op),
            _ => self.move_view(op),
        }
    }

    /// Notes what was done, and what takes it back before all the rest.
    fn did(&mut self, op: Value, back: Value) {
        self.ops.push(op);
        self.undo.insert(0, back);
    }

    // ---- widgets ------------------------------------------------------------

    fn add(&mut self, op: &Op) -> Result<(), Refusal> {
        let at_view = self.view(op, "view")?;
        let view = &self.board.views[at_view];
        self.takes_widgets(view)?;
        let order: Vec<_> = view.items.iter().map(|item| item.id.clone()).collect();
        let place = self.place(op, &order, "widget")?;
        room(view.items.len() + 1, &view.name)?;
        let taken = order.into_iter().collect();
        let item = item(op, &taken, &mut self.how).map_err(|why| match why {
            Wrong::Taken(id) => bad_op(format!(
                "\"{id}\" is in \"{}\" already; move or resize it instead of adding it",
                view.name
            )),
            Wrong::Else(why) => why,
        })?;
        let (view, id) = (view.id.clone(), item.id.clone());
        let done = added(&view, &item, place);
        self.board.views[at_view].items.insert(place, item);
        self.did(done, json!({ "op": "remove", "view": view, "id": id }));
        Ok(())
    }

    fn remove(&mut self, op: &Op) -> Result<(), Refusal> {
        let (at_view, at) = self.item(op)?;
        let view = &mut self.board.views[at_view];
        let item = view.items.remove(at);
        let (view, id) = (view.id.clone(), &item.id);
        let done = json!({ "op": "remove", "view": view, "id": id });
        self.did(done, added(&view, &item, at));
        Ok(())
    }

    fn move_item(&mut self, op: &Op) -> Result<(), Refusal> {
        let (from, was_at) = self.item(op)?;
        let to = match op.get("to_view") {
            Some(_) => self.view(op, "to_view")?,
            None => from,
        };
        let id = self.board.views[from].items[was_at].id.clone();
        let target = &self.board.views[to];
        if to != from {
            self.takes_widgets(target)?;
        }
        let others: Vec<_> = target
            .items
            .iter()
            .filter(|item| to != from || item.id != id)
            .map(|item| item.id.clone())
            .collect();
        let at = self.place(op, &others, "widget")?;
        if to == from && at == was_at && !self.how.undo {
            return Ok(());
        }
        if to != from {
            if others.contains(&id) {
                let name = &target.name;
                return Err(bad_op(format!("\"{id}\" is in \"{name}\" already")));
            }
            room(others.len() + 1, &target.name)?;
        }
        let (from_id, to_id) = (self.board.views[from].id.clone(), target.id.clone());
        let item = self.board.views[from].items.remove(was_at);
        self.board.views[to].items.insert(at, item);
        let moved = |view: &str, to_view: &str, at: usize| match view == to_view {
            true => json!({ "op": "move", "view": view, "id": id, "at": at }),
            false => {
                json!({ "op": "move", "view": view, "id": id, "to_view": to_view, "at": at })
            }
        };
        let (done, back) = (moved(&from_id, &to_id, at), moved(&to_id, &from_id, was_at));
        self.did(done, back);
        Ok(())
    }

    fn resize(&mut self, op: &Op) -> Result<(), Refusal> {
        let (at_view, at) = self.item(op)?;
        let kind = &self.board.views[at_view].items[at].kind;
        let size = size(op, kind, &self.how)?
            .ok_or_else(|| bad_op("resize needs the size: S, M, L or XL"))?;
        let view = &mut self.board.views[at_view];
        let item = &mut view.items[at];
        if item.size == size {
            return Ok(());
        }
        let was = std::mem::replace(&mut item.size, size.clone());
        let sized =
            |size: &str| json!({ "op": "resize", "view": view.id, "id": item.id, "size": size });
        let (done, back) = (sized(&size), sized(&was));
        self.did(done, back);
        Ok(())
    }

    fn params(&mut self, op: &Op) -> Result<(), Refusal> {
        let (at_view, at) = self.item(op)?;
        let view = &mut self.board.views[at_view];
        let item = &mut view.items[at];
        let given = match op.get("params") {
            Some(Value::Object(params)) => Some(params),
            Some(Value::Null) => None,
            _ => return Err(Refusal::new(BAD_PARAMS, "params is an object of settings")),
        };
        let merge = flag(op, "merge")?;
        if self.how.strict
            && let Some(given) = given
        {
            // Merged, a null takes its key away: it is no value to check.
            let set = given.iter().filter(|(_, value)| !merge || !value.is_null());
            let set = set
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            let shape = self.how.kinds.known(&item.kind)?;
            shape.takes_params(&item.kind, &item.size, &set)?;
        }
        let params = match given {
            None => None,
            Some(given) if merge => {
                let mut merged = item.params.clone().unwrap_or_default();
                for (key, value) in given {
                    match value {
                        Value::Null => merged.remove(key),
                        value => merged.insert(key.clone(), value.clone()),
                    };
                }
                (item.params.is_some() || !merged.is_empty()).then_some(merged)
            }
            Some(given) => Some(settings(given)),
        };
        light(&item.kind, params.as_ref(), &item.extra)?;
        if item.params == params {
            return Ok(());
        }
        let was = std::mem::replace(&mut item.params, params.clone());
        let set = |params: Option<Op>| json!({ "op": "params", "view": view.id, "id": item.id, "params": params });
        let (done, back) = (set(params), set(was));
        self.did(done, back);
        Ok(())
    }

    // ---- views --------------------------------------------------------------

    fn add_view(&mut self, op: &Op) -> Result<(), Refusal> {
        let id = match op.get("id") {
            None | Some(Value::Null) => self.unused_id(|board, id| board.view(id).is_some()),
            Some(id) => {
                // A view is looked for without the spaces around its name.
                let id = text(id, MAX_ID).filter(|id| id.trim() == id);
                let id = id.ok_or_else(|| bad_op("a view's id is a text of 1 to 64 characters"))?;
                if self.board.view(&id).is_some() {
                    return Err(bad_op(format!(
                        "there is a view with the id \"{id}\" already"
                    )));
                }
                id
            }
        };
        let name = self
            .name(op, None)?
            .ok_or_else(|| bad_op("add_view needs a name"))?;
        let temp = self.temp(op)?;
        let lasting = self.board.views.iter().filter(|view| view.temp.is_none());
        if temp.is_none() {
            views(lasting.count() + 1)?;
        }
        let items = self.items(op, &name)?;
        let on = on(op, self.how.strict)?.flatten();
        let opens = opens(op)?.flatten();
        let mut extra = extra(op);
        extra.retain(|_, value| !value.is_null());
        if !self.how.undo {
            page(&extra, &items)?;
        }
        light_view(&name, &extra)?;
        let order = self.board.order();
        let mut at = self.place(op, &order, "view")?;
        if let Some(temp) = &temp {
            self.room_for_temp(&temp.device)?;
            let before = order[..at].iter();
            at = before.filter(|id| self.board.view(id).is_some()).count();
        }

        let kept = |key: &str| self.how.undo.then(|| op.get(key)).flatten();
        let made_by = kept("made_by").and_then(|by| serde_json::from_value(by.clone()).ok());
        let created_at = kept("created_at").and_then(Value::as_u64);
        // Later than every other temporary one, whatever the clock says: it
        // tells which came first.
        let temps = self.board.views.iter().filter(|view| view.temp.is_some());
        let latest = temps.map(|view| view.created_at.saturating_add(1)).max();
        let latest = latest.filter(|_| temp.is_some()).unwrap_or_default();
        let view = View {
            id: id.clone(),
            name,
            items,
            on,
            opens,
            temp,
            made_by: Some(made_by.unwrap_or_else(|| self.how.by.clone())),
            created_at: created_at.unwrap_or(self.how.now.max(latest)),
            updated_at: self.how.now,
            extra,
        };
        let mut done = view_added(&view, at);
        for key in OF_A_VIEW {
            done.remove(key);
        }
        self.board.views.insert(at, view);
        self.did(
            Value::Object(done),
            json!({ "op": "remove_view", "view": id }),
        );
        Ok(())
    }

    fn set_view(&mut self, op: &Op) -> Result<(), Refusal> {
        let mut at = self.view(op, "view")?;
        let mut view = self.board.views[at].clone();
        if let Some(name) = self.name(op, Some(&view.id))? {
            view.name = name;
        }
        if let Some(on) = on(op, self.how.strict)? {
            view.on = on;
        }
        if let Some(opens) = opens(op)? {
            view.opens = opens;
        }
        match op.get("temp") {
            None | Some(Value::Null) => {}
            Some(Value::Bool(false)) => {
                if view.temp.take().is_some() {
                    let lasting = self.board.views.iter().filter(|view| view.temp.is_none());
                    views(lasting.count() + 1)?;
                }
            }
            Some(_) if self.how.undo => {
                view.temp = self.temp(op)?;
                self.not_the_last(at)?;
            }
            Some(_) => {
                return Err(bad_op(
                    "temp of set_view is only false: it keeps a temporary view. To make one, add_view with temp",
                ));
            }
        }
        if op.contains_key(PAGE) && !self.how.undo {
            return Err(bad_op("a view is a page from the start: add_view makes it"));
        }
        for (key, value) in extra(op) {
            match value {
                Value::Null => view.extra.remove(&key),
                value => view.extra.insert(key, value),
            };
        }
        if op.contains_key(SAW) && !self.how.undo {
            page(&view.extra, &view.items)?;
        }
        if view.extra != self.board.views[at].extra {
            light_view(&view.name, &view.extra)?;
        }
        if let Some(temp) = view.temp.as_ref()
            && self.board.views[at].temp.is_none()
        {
            self.room_for_temp(&temp.device)?;
            at = find_view(&self.board, &view.id)?;
        }

        // Both ways, only what is not as it was, or what an undo takes back.
        let was = std::mem::replace(&mut self.board.views[at], view);
        let view = &self.board.views[at];
        let all = |view: &View| {
            let mut keys = view_added(view, 0);
            keys.retain(|key, _| !["op", "id", "items", "at"].contains(&key.as_str()));
            keys
        };
        let (before, after) = (all(&was), all(view));
        let asked = |key: &String| self.how.undo && op.contains_key(key);
        let keys = before.keys().chain(after.keys());
        let keys = keys.filter(|key| before.get(*key) != after.get(*key) || asked(key));
        let keys: Vec<_> = keys.collect();
        let set = |all: &Op| {
            let mut op = json!({ "op": "set_view", "view": view.id });
            for key in &keys {
                op[*key] = match all.get(*key) {
                    Some(value) => value.clone(),
                    None if *key == "temp" => json!(false),
                    None => Value::Null,
                };
            }
            op
        };
        if !keys.is_empty() {
            let (done, back) = (set(&after), set(&before));
            self.did(done, back);
        }
        Ok(())
    }

    fn remove_view(&mut self, op: &Op) -> Result<(), Refusal> {
        let at = self.view(op, "view")?;
        self.not_the_last(at)?;
        let id = self.board.views[at].id.clone();
        self.take_view(&id);
        Ok(())
    }

    /// Nothing goes beside the page that fills a view, unless an undo brings
    /// it back.
    fn takes_widgets(&self, view: &View) -> Result<(), Refusal> {
        match view.page() {
            Some(_) if !self.how.undo => Err(bad_op(format!(
                "\"{}\" is a page and takes no widgets: use another view",
                view.name
            ))),
            _ => Ok(()),
        }
    }

    /// Whether another view stays when the one `at` does not: the Dashboard
    /// keeps one, the temporary ones apart.
    fn not_the_last(&self, at: usize) -> Result<(), Refusal> {
        let view = &self.board.views[at];
        let lasting = |view: &&View| view.temp.is_none();
        if !lasting(&view) || self.board.views.iter().filter(lasting).count() > 1 {
            return Ok(());
        }
        let message = format!(
            "\"{}\" is the last view, and the Dashboard keeps one. Take its widgets off instead, or add another view first",
            view.name
        );
        Err(Refusal::new(LAST_VIEW, message))
    }

    /// Makes room for one more temporary view, of `device`: the first that
    /// came goes, as if an op had removed it. An undo takes nobody's place.
    fn room_for_temp(&mut self, device: &str) -> Result<(), Refusal> {
        loop {
            let of = |view: &&View| view.temp.as_ref().is_some_and(|temp| temp.device == device);
            let temps = self.board.views.iter().filter(|view| view.temp.is_some());
            let (all, own) = (temps.clone().count(), temps.clone().filter(of).count());
            let first = |view: &&View| view.created_at;
            let first = match () {
                () if own >= MAX_TEMP => temps.filter(of).min_by_key(first),
                () if all >= MAX_ALL_TEMP => temps.min_by_key(first),
                () => None,
            };
            let Some(first) = first.map(|view| view.id.clone()) else {
                return Ok(());
            };
            if self.how.undo {
                let message = "later temporary views took the place of the one that was there";
                return Err(Refusal::new(LIMIT, message));
            }
            self.take_view(&first);
        }
    }

    fn take_view(&mut self, id: &str) {
        let Some(at) = self.board.views.iter().position(|view| view.id == id) else {
            return;
        };
        let view = self.board.views.remove(at);
        let done = json!({ "op": "remove_view", "view": view.id });
        self.did(done, Value::Object(view_added(&view, at)));
    }

    fn move_view(&mut self, op: &Op) -> Result<(), Refusal> {
        let was_at = self.view(op, "view")?;
        let id = self.board.views[was_at].id.clone();
        let mut others = self.board.order();
        others.remove(was_at);
        let at = self.place(op, &others, "view")?;
        if at == was_at && !self.how.undo {
            return Ok(());
        }
        let view = self.board.views.remove(was_at);
        self.board.views.insert(at, view);
        let moved = |at: usize| json!({ "op": "move_view", "view": id, "at": at });
        self.did(moved(at), moved(was_at));
        Ok(())
    }

    // ---- what an op says ----------------------------------------------------

    /// The view that `key` of the op names.
    fn view(&self, op: &Op, key: &str) -> Result<usize, Refusal> {
        let named = op.get(key).and_then(Value::as_str);
        let named = named.ok_or_else(|| bad_op(format!("{key} is a view's id or name")))?;
        find_view(&self.board, named)
    }

    /// The view and the widget the op names.
    fn item(&self, op: &Op) -> Result<(usize, usize), Refusal> {
        let at_view = self.view(op, "view")?;
        let view = &self.board.views[at_view];
        let id = op.get("id").and_then(Value::as_str);
        let id = id.ok_or_else(|| bad_op("id is the id of a widget in the view"))?;
        let at = view.item(id).ok_or_else(|| unknown_widget(view, id))?;
        Ok((at_view, at))
    }

    /// Where the op puts something among `others`: an index, never past the
    /// end. The end, when it does not say.
    fn place(&self, op: &Op, others: &[String], what: &str) -> Result<usize, Refusal> {
        let said: Vec<_> = PLACE
            .iter()
            .filter_map(|key| Some((*key, op.get(*key).filter(|value| !value.is_null())?)))
            .collect();
        let (key, value) = match said.as_slice() {
            [] => return Ok(others.len()),
            [one] => *one,
            _ => return Err(bad_op("say one of at, before and after")),
        };
        if key == "at" {
            let at = value.as_u64().or_else(|| {
                let at = value.as_f64().filter(|at| at.fract() == 0.0 && *at >= 0.0);
                at.map(|at| at as u64)
            });
            let at = at.ok_or_else(|| bad_op("at is a place in the order, from 0"))?;
            return Ok(others.len().min(usize::try_from(at).unwrap_or(usize::MAX)));
        }
        let anchor = value
            .as_str()
            .ok_or_else(|| bad_op(format!("{key} is the id of a {what}")))?;
        let found = match what {
            "view" => {
                let view = self.board.find(anchor).map(|at| &self.board.views[at].id);
                view.and_then(|view| others.iter().position(|other| other == view))
            }
            _ => others.iter().position(|other| other == anchor),
        };
        match found {
            Some(at) => Ok(at + usize::from(key == "after")),
            None if !self.how.strict => Ok(others.len()),
            None if what == "view" => Err(unknown_view(&self.board, anchor)),
            None => {
                let ids = quoted(others.iter().map(String::as_str));
                let message =
                    format!("there is no other widget \"{anchor}\" to go {key}; there is {ids}");
                Err(Refusal::new(UNKNOWN_WIDGET, message))
            }
        }
    }

    /// The name the op gives a view, made its own: a second "Today" is
    /// "Today 2". `own` is the view that has the name already.
    fn name(&self, op: &Op, own: Option<&str>) -> Result<Option<String>, Refusal> {
        let Some(name) = op.get("name").filter(|name| !name.is_null()) else {
            return Ok(None);
        };
        let name = name.as_str().map(str::trim).unwrap_or_default();
        if name.is_empty() || name.chars().any(char::is_control) {
            return Err(bad_op("a view's name is a line of 1 to 40 characters"));
        }
        if name.chars().count() > MAX_NAME {
            let message =
                format!("a view's name has up to {MAX_NAME} characters; \"{name}\" has more");
            return Err(Refusal::new(LIMIT, message));
        }
        Ok(Some(self.board.free_name(name, own)))
    }

    /// The op's `temp`: `true`, or `{device?, until?}`.
    fn temp(&self, op: &Op) -> Result<Option<Temp>, Refusal> {
        let temp = match op.get("temp") {
            None | Some(Value::Null | Value::Bool(false)) => return Ok(None),
            Some(temp @ (Value::Bool(true) | Value::Object(_))) => temp,
            Some(_) => return Err(bad_op("temp is true, or {device} to say whose")),
        };
        let device = temp
            .get("device")
            .and_then(Value::as_str)
            .or(self.how.device);
        let device = device.filter(|device| !device.is_empty()).ok_or_else(|| {
            bad_op("nobody is looking at the Dashboard, so a temporary view has no device to show it: name one, temp: {device}, or make an ordinary view, without temp")
        })?;
        let device = line(device, MAX_ID)
            .ok_or_else(|| bad_op("a device's id is a text of 1 to 64 characters"))?;
        let latest = self.how.now + TEMP_MS;
        let until = temp.get("until").and_then(Value::as_u64);
        let until = until
            .filter(|until| *until > self.how.now)
            .unwrap_or(latest);
        // What an undo brings back has the time it had, longer than a day when
        // the clock went back.
        let until = match self.how.undo {
            true => until,
            false => until.min(latest),
        };
        Ok(Some(Temp { device, until }))
    }

    /// The widgets that a new view called `name` starts with.
    fn items(&mut self, op: &Op, name: &str) -> Result<Vec<Item>, Refusal> {
        let given = op.get("items").filter(|items| !items.is_null());
        let copy = op.get("copy").filter(|copy| !copy.is_null());
        let wanted: Vec<Value> = match (given, copy) {
            (None, None) => Vec::new(),
            (Some(_), Some(_)) => return Err(bad_op("say one of items and copy")),
            (Some(Value::Array(items)), None) => items.clone(),
            (Some(_), None) => return Err(bad_op("items is a list of {kind, size?, params?}")),
            (None, Some(_)) => {
                let from = self.view(op, "copy")?;
                let from = &self.board.views[from];
                if from.page().is_some() {
                    return Err(bad_op(format!(
                        "\"{}\" is a page and has no widgets to copy",
                        from.name
                    )));
                }
                let items = from.items.iter().cloned();
                let copied = items.map(|mut item| {
                    item.id.clear();
                    let mut item = json!(item);
                    item["id"] = Value::Null;
                    item
                });
                copied.collect()
            }
        };
        // What a view has may be of a worker that is gone, and is copied all
        // the same.
        let strict = self.how.strict;
        self.how.strict = strict && copy.is_none();
        let items = self.make_items(&wanted, name);
        self.how.strict = strict;
        items
    }

    /// Refuses as soon as there are too many, however long the list is.
    fn make_items(&mut self, wanted: &[Value], name: &str) -> Result<Vec<Item>, Refusal> {
        let mut made: Vec<Item> = Vec::new();
        let mut taken = HashSet::new();
        for (at, wanted) in wanted.iter().enumerate() {
            let result = match wanted.as_object() {
                Some(wanted) => self.new_item(wanted, &taken),
                None => Err(Wrong::Else(bad_op("a widget is {kind, size?, params?}"))),
            };
            match result {
                Ok(item) => {
                    room(made.len() + 1, name)?;
                    taken.insert(item.id.clone());
                    made.push(item);
                }
                // As the app reads a saved Dashboard: what is no widget, or is
                // there already, is not in it.
                Err(_) if !self.how.strict => {}
                Err(Wrong::Taken(id)) => {
                    return Err(bad_op(format!(
                        "items[{at}]: \"{id}\" is in the list already"
                    )));
                }
                Err(Wrong::Else(why)) => {
                    let message = format!("items[{at}]: {}", why.message);
                    return Err(Refusal { message, ..why });
                }
            }
        }
        Ok(made)
    }

    fn new_item(&mut self, wanted: &Op, taken: &HashSet<String>) -> Result<Item, Wrong> {
        let mut keys = wanted.keys();
        let odd = keys.find(|key| !OF_AN_ITEM.contains(&key.as_str()));
        if let Some(key) = odd.filter(|_| self.how.strict) {
            let keys = joined(OF_AN_ITEM.map(str::to_string));
            let message = format!("a widget has no \"{key}\"; it takes {keys}");
            return Err(bad_op(message).into());
        }
        item(wanted, taken, &mut self.how)
    }

    fn unused_id(&mut self, taken: impl Fn(&Board, &str) -> bool) -> String {
        loop {
            let id = (self.how.new_id)();
            if !taken(&self.board, &id) {
                return id;
            }
        }
    }
}

impl Board {
    /// `name`, or `name 2`, `name 3`… when another view has it.
    pub fn free_name(&self, name: &str, own: Option<&str>) -> String {
        let others = self
            .views
            .iter()
            .filter(|view| Some(view.id.as_str()) != own);
        let taken: Vec<_> = others.map(|view| view.name.to_lowercase()).collect();
        let mut free = name.to_string();
        let mut nth = 2;
        while taken.contains(&free.to_lowercase()) {
            let ending = format!(" {nth}");
            let room = MAX_NAME - ending.chars().count();
            let start: String = name.chars().take(room).collect();
            free = format!("{}{ending}", start.trim_end());
            nth += 1;
        }
        free
    }
}

/// The view `named` means, or the refusal that says which there are.
pub fn find_view(board: &Board, named: &str) -> Result<usize, Refusal> {
    board.find(named).ok_or_else(|| unknown_view(board, named))
}

fn unknown_view(board: &Board, named: &str) -> Refusal {
    let message = match board.views.as_slice() {
        [] => "The Dashboard has no views yet; add one with add_view".to_string(),
        views => format!(
            "there is no view \"{named}\"; there is {}",
            quoted(views.iter().map(|view| view.name.as_str()))
        ),
    };
    Refusal::new(UNKNOWN_VIEW, message)
}

pub fn unknown_widget(view: &View, id: &str) -> Refusal {
    let ids = quoted(view.items.iter().map(|item| item.id.as_str()));
    let message = format!(
        "there is no widget \"{id}\" in \"{}\"; there is {ids}",
        view.name
    );
    Refusal::new(UNKNOWN_WIDGET, message)
}

/// A text of 1 to `most` characters on one line.
fn text(value: &Value, most: usize) -> Option<String> {
    line(value.as_str()?, most)
}

fn line(text: &str, most: usize) -> Option<String> {
    let fits = !text.is_empty() && text.chars().count() <= most;
    (fits && !text.chars().any(char::is_control)).then(|| text.to_string())
}

fn flag(op: &Op, key: &str) -> Result<bool, Refusal> {
    match op.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(_) => Err(bad_op(format!("{key} is true or false"))),
    }
}

fn room(items: usize, view: &str) -> Result<(), Refusal> {
    if items <= MAX_ITEMS {
        return Ok(());
    }
    let message =
        format!("\"{view}\" would have more than {MAX_ITEMS} widgets, the most there can be");
    Err(Refusal::new(LIMIT, message))
}

fn views(count: usize) -> Result<(), Refusal> {
    if count <= MAX_VIEWS {
        return Ok(());
    }
    let message =
        format!("The Dashboard has {MAX_VIEWS} views, the most there can be; remove one first");
    Err(Refusal::new(LIMIT, message))
}

/// The bytes of `object` as JSON: UTF-8, without spaces. None when it is empty.
fn bytes(object: &Op) -> usize {
    match object.is_empty() {
        true => 0,
        false => serde_json::to_string(object).map_or(usize::MAX, |json| json.len()),
    }
}

fn light(kind: &str, params: Option<&Op>, extra: &Op) -> Result<(), Refusal> {
    let bytes = params.map_or(0, bytes).saturating_add(bytes(extra));
    if bytes <= MAX_BYTES {
        return Ok(());
    }
    let message = format!("the settings of {kind} take {bytes} bytes; {MAX_BYTES} is the most");
    Err(Refusal::new(LIMIT, message))
}

fn light_view(name: &str, extra: &Op) -> Result<(), Refusal> {
    let bytes = bytes(extra);
    if bytes <= MAX_BYTES {
        return Ok(());
    }
    let message = format!(
        "the keys nobody here knows of \"{name}\" take {bytes} bytes; {MAX_BYTES} is the most"
    );
    Err(Refusal::new(LIMIT, message))
}

/// Whether `extra`, of a view with `items`, says well that it is a page, when it
/// says so.
fn page(extra: &Op, items: &[Item]) -> Result<(), Refusal> {
    let Some(page) = extra.get(PAGE) else {
        return match extra.contains_key(SAW) {
            true => Err(bad_op("only a page has functions that the person saw")),
            false => Ok(()),
        };
    };
    let page = text(page, MAX_KIND).filter(|page| {
        let parts = page.split_once('/');
        parts.is_some_and(|(worker, id)| !worker.is_empty() && !id.is_empty())
    });
    if page.is_none() {
        return Err(bad_op(
            "page is a worker and its page, like \"widgets/w_1\"",
        ));
    }
    if !items.is_empty() {
        return Err(bad_op("a view is a page or has widgets, not both"));
    }
    let lists = |saw: &Value| {
        let lists = ["calls", "observes"].map(|key| saw[key].as_array());
        let [Some(calls), Some(observes)] = lists else {
            return false;
        };
        let mut all = calls.iter().chain(observes);
        calls.len() + observes.len() <= MAX_SAW && all.all(|id| text(id, MAX_FUNCTION).is_some())
    };
    match extra.get(SAW).is_some_and(lists) {
        true => Ok(()),
        false => Err(bad_op(
            "a page needs saw, {calls, observes}: the functions of each that the person saw",
        )),
    }
}

/// Why a widget could not be made.
enum Wrong {
    /// The view has one with this id.
    Taken(String),
    Else(Refusal),
}

impl From<Refusal> for Wrong {
    fn from(why: Refusal) -> Self {
        Self::Else(why)
    }
}

/// The widget that `wanted` describes, for a view that has the ids `taken`.
fn item(wanted: &Op, taken: &HashSet<String>, how: &mut Putting) -> Result<Item, Wrong> {
    let kind = wanted.get("kind").and_then(|kind| text(kind, MAX_KIND));
    let kind = kind.ok_or_else(|| {
        bad_op("a widget needs its kind, like \"chat\" or \"system/machine\"; cockpit::dashboard::widgets lists them")
    })?;
    if how.strict {
        how.kinds.known(&kind)?;
    }
    let id = match wanted.get("id").filter(|id| !id.is_null()) {
        _ if is_built_in(&kind) => kind.clone(),
        None => loop {
            let id = (how.new_id)();
            if !taken.contains(&id) && how.kinds.get(&id).is_none() {
                break id;
            }
        },
        Some(id) => text(id, MAX_ID)
            .filter(|id| how.kinds.get(id).is_none())
            .ok_or_else(|| {
                bad_op(format!(
                    "{id} cannot be the id of a {kind}; leave it out to get one"
                ))
            })?,
    };
    if taken.contains(&id) {
        return Err(Wrong::Taken(id));
    }
    let size = match size(wanted, &kind, how)? {
        Some(size) => size,
        None => how.kinds.default_size(&kind),
    };
    let given = match wanted.get("params") {
        Some(Value::Object(params)) => Some(params),
        Some(Value::Null) | None => None,
        Some(_) if !how.strict => None,
        Some(_) => return Err(Refusal::new(BAD_PARAMS, "params is an object of settings").into()),
    };
    let params = given.map(settings);
    let mut extra = extra(wanted);
    extra.retain(|_, value| !value.is_null());
    light(&kind, params.as_ref(), &extra)?;
    if how.strict
        && let Some(given) = given
    {
        how.kinds.known(&kind)?.takes_params(&kind, &size, given)?;
    }
    Ok(Item {
        id,
        kind,
        size,
        params,
        extra,
    })
}

/// The settings that `given` has, as they are kept: one that is null is none.
fn settings(given: &Op) -> Op {
    let mut settings = given.clone();
    settings.retain(|_, value| !value.is_null());
    settings
}

/// The size an op gives, checked when strict. `None` when it gives none.
fn size(op: &Op, kind: &str, how: &Putting) -> Result<Option<String>, Refusal> {
    let Some(size) = op.get("size").filter(|size| !size.is_null()) else {
        return Ok(None);
    };
    let size = text(size, MAX_SIZE).ok_or_else(|| bad_op("a size is S, M, L or XL"))?;
    if how.strict {
        how.kinds.known(kind)?.takes_size(kind, &size)?;
    }
    Ok(Some(size))
}

/// `on` as the op has it: `Some(None)` when it takes it away.
fn on(op: &Op, strict: bool) -> Result<Option<Option<Vec<String>>>, Refusal> {
    let wrong =
        || bad_op("on is a list of \"computer\" and \"phone\"; leave it out for everywhere");
    let on = match op.get("on") {
        None => return Ok(None),
        Some(Value::Null) => return Ok(Some(None)),
        Some(Value::Array(on)) if !on.is_empty() => on,
        Some(_) => return Err(wrong()),
    };
    let mut names: Vec<String> = Vec::new();
    for name in on {
        let name = text(name, MAX_SIZE).ok_or_else(wrong)?;
        if strict && !["computer", "phone"].contains(&name.as_str()) {
            return Err(wrong());
        }
        if !names.contains(&name) {
            names.push(name);
        }
        if names.len() > MAX_ON {
            return Err(wrong());
        }
    }
    Ok(Some(Some(names)))
}

/// `opens` as the op has it: `Some(None)` when it takes it away.
fn opens(op: &Op) -> Result<Option<Option<Opens>>, Refusal> {
    let opens = match op.get("opens") {
        None => return Ok(None),
        Some(Value::Null) => return Ok(Some(None)),
        Some(opens) => opens,
    };
    let hour = |key: &str| {
        let hour = opens[key].as_str()?;
        let (hours, minutes) = hour.split_once(':')?;
        let two = |part: &str| part.len() == 2 && part.bytes().all(|digit| digit.is_ascii_digit());
        let fits = two(hours) && two(minutes) && hours < "24" && minutes < "60";
        fits.then(|| hour.to_string())
    };
    match (hour("from"), hour("to")) {
        (Some(from), Some(to)) if from != to => Ok(Some(Some(Opens { from, to }))),
        _ => Err(bad_op(
            "opens is {from, to}, two different hours like \"08:00\" and \"10:30\"",
        )),
    }
}

/// The keys of an op, or of a widget in one, that nobody here knows: they are
/// what it adds, or changes.
fn extra(op: &Op) -> Op {
    let mut extra = op.clone();
    extra.retain(|key, _| !RESERVED.contains(&key.as_str()));
    extra
}

/// The op that puts `item` at `at`.
fn added(view: &str, item: &Item, at: usize) -> Value {
    let mut op = json!(item);
    op["op"] = json!("add");
    op["view"] = json!(view);
    op["at"] = json!(at);
    op
}

/// The op that puts `view` at `at`, with all that is in it.
fn view_added(view: &View, at: usize) -> Op {
    let mut op = match json!(view) {
        Value::Object(view) => view,
        _ => Map::new(),
    };
    op.remove("updated_at");
    op.insert("op".into(), json!("add_view"));
    op.insert("at".into(), json!(at));
    op
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field that comes later, of the board or of an op, is reserved too.
    #[test]
    fn no_field_has_the_name_of_a_key_nobody_knows() {
        let schema = json!(schemars::schema_for!(Board));
        let parts = [
            &schema,
            &schema["definitions"]["View"],
            &schema["definitions"]["Item"],
        ];
        let fields = parts.map(|part| part["properties"].as_object().expect("fields"));
        let fields = fields.iter().flat_map(|part| part.keys());
        let keys = OPS.iter().flat_map(|(_, keys)| *keys).copied();
        let mut all: Vec<_> = fields.map(String::as_str).chain(keys).collect();
        all.push("op");
        all.sort_unstable();
        all.dedup();
        let mut reserved = RESERVED.to_vec();
        reserved.sort_unstable();
        assert_eq!(reserved, all);
    }
}
