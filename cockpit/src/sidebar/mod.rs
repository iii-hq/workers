//! The iii app's side bar: one list for the engine, the same on every device, of
//! the places of the app and the pages of workers that the person keeps at hand.
//! This worker keeps the list; how a device draws it is the app's.

pub mod keeper;
pub mod list;
pub mod names;
mod said;

use std::sync::Arc;

use iii_sdk::IIIClient;
use iii_sdk::runtime::FunctionRef;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::dashboard::functions::{Home, itself};
use crate::dashboard::keeper::{Whose, print};
use crate::dashboard::model::{DeviceName, Who};
use crate::dashboard::presence::Device;
use crate::dashboard::refusal::{FORBIDDEN, LIMIT, Refusal, STATE_UNAVAILABLE, bad_op};
use crate::dashboard::served::{Names as Ids, Served};
use crate::dashboard::words::line;
use keeper::{Asked, Asking};
use list::{Bringing, Done, Entry, List, Skipped, Step};
use names::Names;

pub const GET_FN: &str = "cockpit::sidebar::get";
pub const APPLY_FN: &str = "cockpit::sidebar::apply";
pub const UNDO_FN: &str = "cockpit::sidebar::undo";
pub const IMPORT_FN: &str = "cockpit::sidebar::import";
pub const ON_CHANGED_FN: &str = "cockpit::sidebar::on-changed";

const GET_DESCRIPTION: &str = "What stands on the iii app's side bar, the same on every device: { rev, items: [{ item, by? }] }, from the \
     top. An `item` is a place of the app (`chat`, `dashboard`, `ide`, `tmux`, `storage`, `agents`, `workers`), or \
     `worker:<ns>` for the page of a worker. `items` is null while no device has brought its bar.";
const APPLY_DESCRIPTION: &str = "Changes the iii app's side bar on every device at once: { ops: [{ op: \"add\", item: \"kanban\" }] }. \
     The ops are add, remove and move, and each `item` is a place, or a worker by its name. One call for one \
     intention, with all its ops: they are done together or not at all, and cockpit::sidebar::undo takes the call back \
     whole. Only for the person and for an agent that they ask: the bar is theirs, so change it when they ask for it. \
     The Chat never leaves it, and only the person takes the Dashboard off. Answers { rev, items, change: { id, did, \
     by }, skipped }, and `did` is what to tell the person.";
const UNDO_DESCRIPTION: &str = "Takes back a change of the iii app's side bar: the one with `change_id` (the `change.id` that \
     cockpit::sidebar::apply answered), or the last one that your conversation made. What somebody changed after it \
     stays as they left it, and `skipped` says so. Undoing an undo does the change again. The last 50 changes can be \
     taken back.";
const IMPORT_DESCRIPTION: &str = "For the iii app: brings the side bar that a device had, once. The first device's is the list, in its \
     order; what another has and the list lacks comes to the end. Answers { rev, items, skipped }.";
const ON_CHANGED_DESCRIPTION: &str = "The iii app's side bar changed: observe it. Each event has the whole bar, as cockpit::sidebar::get \
     answers, and the change that made it, as cockpit::sidebar::apply does. Show the `items` of the highest `rev` and count \
     on no more: an event may be missing, so `rev` may jump, and the last may come again with the same `rev`. After your \
     connection was lost, read cockpit::sidebar::get. Only the cockpit worker calls it.";

/// What calls them not: §1 of who may.
const INSTEAD: &str = "is for the person, and for an agent that they ask. A worker, an observer, or a step of a script or a pipe \
     does not arrange their side bar";
/// Ops in a call, and items that a device brings.
const MOST_OPS: usize = 200;
/// The one thing that `from` says.
const GET_STARTED: &str = "get-started";

// ---- what they take and answer ----------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetRequest {}

/// `cockpit::sidebar::get`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Bar {
    /// Goes up with each change. 0 while there is no list.
    rev: u64,
    /// From the top. Null while no device has brought its bar.
    items: Option<Vec<Entry>>,
}

/// One change of the bar. An item is a place of the app (`chat`, `dashboard`,
/// `ide`, `tmux`, `storage`, `agents`, `workers`), a worker's name, the prefix of
/// its functions, or `worker:<ns>`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    /// Puts an item on the bar. An agent adds only what the engine has now, with
    /// a page of its own.
    Add {
        item: String,
        /// The item it is to stand before. Left out: the end.
        before: Option<String>,
    },
    /// Takes an item off. It does not come back by itself.
    Remove { item: String },
    /// Puts an item in another place.
    Move {
        item: String,
        /// The item it is to stand before; null is the end.
        #[serde(default, deserialize_with = "given")]
        #[schemars(with = "Option<String>")]
        before: Option<Option<String>>,
    },
}

/// A field that is there and null, apart from one that is not there.
fn given<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::deserialize(deserializer).map(Some)
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ApplyRequest {
    /// 1 to 200, done in order.
    #[schemars(with = "Vec<Op>")]
    ops: Vec<Value>,
    /// What it is for, in a few words.
    note: Option<String>,
    /// Up to 64 characters of your own that name this change, and no other. The
    /// same call sent again with the same one is done once, for as long as the
    /// change is one of the last 50. A call that changed nothing is not kept.
    change_id: Option<String>,
    /// Refuses the change when the bar is at another revision.
    if_rev: Option<u64>,
    /// Your conversation, if you are an agent that runs outside iii: what
    /// `printenv III_SESSION_ID` prints.
    session_id: Option<String>,
    /// For the iii app. `get-started`: the items come from there and not from
    /// the person's hand, so one that somebody took off is passed over, and
    /// `skipped` says which.
    from: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UndoRequest {
    /// The change to take back. Left out: the last one of your conversation, or
    /// of the device that asks, that was not undone yet.
    change_id: Option<String>,
    /// Your conversation, if you are an agent that runs outside iii.
    session_id: Option<String>,
}

/// What a call that changes the bar answers.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Answer {
    /// The bar's revision now.
    pub rev: u64,
    /// The bar now, from the top.
    pub items: Vec<Entry>,
    pub change: Done,
    /// What was passed over: of an apply with `from`, what somebody had taken
    /// off; of an undo, what was changed since.
    pub skipped: Vec<Skipped>,
}

/// An item as a device brings it.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct Own {
    /// As the app keeps it: `chat`, `worker:kanban`.
    item: String,
    /// It stands there only because somebody new begins with it: nobody chose
    /// it, so it does not join a list that there is.
    #[serde(default)]
    default: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImportRequest {
    device: Device,
    /// The bar as the device has it, from the top.
    items: Vec<Own>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Imported {
    pub rev: u64,
    /// The bar now, from the top: what the device shows from here on.
    pub items: Vec<Entry>,
    /// What did not come: what somebody had taken off, what there was no room
    /// for, and what is no item.
    pub skipped: Vec<Skipped>,
}

/// `cockpit::sidebar::on-changed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Changed {
    /// The bar's revision after the change. It may be more than one above that of
    /// the event before.
    pub rev: u64,
    /// All of the bar after it, from the top.
    pub items: Vec<Entry>,
    pub change: Done,
}

// ---- what they do -----------------------------------------------------------

async fn get(home: Arc<Home>, _request: GetRequest) -> Result<Bar, Refusal> {
    let list = home.sidebar.list().await?;
    Ok(Bar {
        rev: list.as_ref().map_or(0, |list| list.rev),
        items: list.map(|list| list.items.clone()),
    })
}

/// Who changes the bar. Without a word for it in the request, a person's device
/// is the one that the app said over the same connection, and until it did the
/// connection itself.
async fn asking(home: &Home, function_id: &str, said: Option<&str>) -> Result<Asking, Refusal> {
    let Some((caller, app)) = home.callers.arranging(said).await? else {
        let message = format!("{function_id} {INSTEAD}");
        return Err(Refusal::new(FORBIDDEN, message));
    };
    let device = app.as_ref().and_then(|app| home.callers.device_of(app));
    let by = home.callers.by(&caller, device).await;
    let connection = app.map(|app| Whose::Device(format!("connection:{app}")));
    let own = Whose::of(&by).into_iter().chain(connection);
    Ok(Asking {
        own: own.collect(),
        by,
    })
}

async fn apply(home: Arc<Home>, request: ApplyRequest) -> Result<Answer, Refusal> {
    let asking = asking(&home, APPLY_FN, request.session_id.as_deref()).await?;
    let by_itself = match request.from.as_deref() {
        None => false,
        Some(GET_STARTED) => true,
        Some(_) => {
            return Err(bad_op(format!(
                "`from` is only \"{GET_STARTED}\", or left out"
            )));
        }
    };
    if request.ops.is_empty() {
        return Err(bad_op(
            "ops is empty: there is nothing to do. One is { op: \"add\", item: \"kanban\" }",
        ));
    }
    if request.ops.len() > MOST_OPS {
        let message = format!(
            "{} ops in one call; {MOST_OPS} is the most",
            request.ops.len()
        );
        return Err(Refusal::new(LIMIT, message));
    }
    let sent = print(&[request.ops.as_slice(), &[json!(by_itself)]].concat());
    let ops = request.ops.into_iter().enumerate().map(|(index, op)| {
        serde_json::from_value::<Op>(op).map_err(|wrong| bad_op(format!("ops[{index}]: {wrong}")))
    });
    let ops = ops.collect::<Result<Vec<_>, _>>()?;
    // A person's app knows what it shows; an agent adds what there is.
    let checks = asking.by.kind != Who::Person;
    let adds = || ops.iter().any(|op| matches!(op, Op::Add { .. }));
    let names = match checks && adds() || !ops.iter().all(Op::is_exact) {
        true => Names::read(home.bus.as_ref()).await,
        false => None,
    };
    let steps = |list: &List| {
        let steps = ops.iter().enumerate().map(|(index, op)| {
            op.step(list, names.as_ref(), checks)
                .map_err(|why| Refusal {
                    message: format!("ops[{index}]: {}", why.message),
                    ..why
                })
        });
        steps.collect::<Result<Vec<_>, _>>()
    };
    let asked = Asked {
        asking,
        steps,
        sent,
        change_id: request.change_id,
        note: request.note,
        if_rev: request.if_rev,
        by_itself,
    };
    home.sidebar.apply(asked).await
}

impl Op {
    /// Whether the engine has nothing to say of what it names.
    fn is_exact(&self) -> bool {
        let (item, before) = match self {
            Op::Add { item, before } => (item, before.as_ref()),
            Op::Move { item, before } => (item, before.as_ref().and_then(Option::as_ref)),
            Op::Remove { item } => (item, None),
        };
        [Some(item), before]
            .into_iter()
            .flatten()
            .all(|said| names::is_exact(said))
    }

    /// It, with the keys of what it names on `list`. With `checks`, it adds only
    /// what the engine has.
    fn step(&self, list: &List, names: Option<&Names>, checks: bool) -> Result<Step, Refusal> {
        let key = |said: &String| names::key(said, |key| list.has(key), names);
        let before = |said: Option<&String>| said.map(key).transpose();
        Ok(match self {
            Op::Add { item, before: to } => {
                let item = key(item)?;
                // One that is there already is refused for that.
                if checks && !list.has(&item) {
                    names::is_there(&item, names)?;
                }
                let before = before(to.as_ref())?;
                Step::Add { item, before }
            }
            Op::Remove { item } => Step::Remove { item: key(item)? },
            Op::Move { item, before: to } => {
                let to = to.as_ref().ok_or_else(|| {
                    bad_op(
                        "a move says `before`: the item it is to stand before, or null for the end",
                    )
                })?;
                let item = key(item)?;
                let before = before(to.as_ref())?;
                Step::Move { item, before }
            }
        })
    }
}

async fn undo(home: Arc<Home>, request: UndoRequest) -> Result<Answer, Refusal> {
    let asking = asking(&home, UNDO_FN, request.session_id.as_deref()).await?;
    let target = request.change_id.as_deref();
    home.sidebar.undo(target, asking).await
}

async fn import(home: Arc<Home>, request: ImportRequest) -> Result<Imported, Refusal> {
    let instead = "To put something on the side bar call cockpit::sidebar::apply";
    let caller = home.person(IMPORT_FN, instead).await?;
    let device = DeviceName::from(itself(request.device)?);
    home.callers.runs_on(device.clone()).await;
    if request.items.len() > MOST_OPS {
        let message = format!("{} items; {MOST_OPS} is the most", request.items.len());
        return Err(Refusal::new(LIMIT, message));
    }
    // Apps bring keys, and the engine is asked only about a word that is none: a
    // bar is brought once, so what it means is not left to chance.
    let exact = request.items.iter().all(|own| names::is_exact(&own.item));
    let names = match exact {
        true => None,
        false => Names::read(home.bus.as_ref()).await,
    };
    let mut bringing = Vec::new();
    let mut unread = Vec::new();
    for (index, own) in request.items.iter().enumerate() {
        match names::key(&own.item, |_| false, names.as_ref()) {
            Ok(item) => bringing.push(Bringing {
                index,
                item,
                default: own.default,
            }),
            Err(why) if why.code == STATE_UNAVAILABLE => return Err(why),
            // Settings, which an older phone has on its bar.
            Err(why) => {
                let item = line(&own.item, names::MAX_SAID);
                unread.push(Skipped::new(Some(index), &item, &why, None));
            }
        }
    }
    let by = home.callers.by(&caller, Some(device.clone())).await;
    let own = Whose::of(&by).into_iter().collect();
    let asking = Asking { by, own };
    home.sidebar
        .import(device, &bringing, &unread, asking)
        .await
}

/// Registers them. They have no id of before, and do not wait for an older `home`
/// to leave: it never had a side bar.
pub fn register(iii: &IIIClient, home: &Arc<Home>) -> Vec<FunctionRef> {
    let served = Served {
        iii,
        home,
        names: Ids::Now,
    };
    vec![
        served.at_once(GET_FN, GET_DESCRIPTION, get),
        served.at_once(APPLY_FN, APPLY_DESCRIPTION, apply),
        served.at_once(UNDO_FN, UNDO_DESCRIPTION, undo),
        served.at_once(IMPORT_FN, IMPORT_DESCRIPTION, import),
        served.event::<Changed>(ON_CHANGED_FN, ON_CHANGED_DESCRIPTION),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dashboard::model::By;
    use crate::dashboard::refusal::{ALREADY_THERE, BAD_OP, NO_PAGE, UNKNOWN_WORKER};
    use list::{How, Made};

    fn by(kind: Who) -> By {
        By {
            kind,
            device: None,
            session_id: None,
            harness: None,
        }
    }

    fn bar() -> List {
        let items = ["chat", "worker:kanban", "worker:away"]
            .into_iter()
            .enumerate();
        let bringing = items.map(|(index, item)| Bringing {
            index,
            item: item.to_string(),
            default: false,
        });
        let made = Made {
            id: "first".to_string(),
            did: None,
            by: by(Who::Person),
            at: 0,
            note: None,
            undo_of: None,
            skipped: Vec::new(),
            asked: None,
            whose: None,
            quiet: true,
        };
        List::first(&bringing.collect::<Vec<_>>(), made)
    }

    /// What `op` comes to for an agent, or for the person.
    fn does(op: Value, agent: bool) -> Result<String, Refusal> {
        let app = json!({ "native_ui": { "app": { "title": "It" } } });
        let names = Names::of(&json!([
            { "function_id": "kanban::native-ui", "worker_name": "kanban", "metadata": app },
            { "function_id": "cron::native-ui", "worker_name": "cron", "metadata": app },
            { "function_id": "queue::list", "worker_name": "queue" },
        ]));
        let op: Op = serde_json::from_value(op).map_err(|wrong| bad_op(wrong.to_string()))?;
        let bar = bar();
        let step = op.step(&bar, Some(&names), agent)?;
        let who = by(if agent { Who::Agent } else { Who::Person });
        let how = How {
            by: &who,
            by_itself: false,
            now: 0,
        };
        let (draft, _) = bar.arranged(&[step], &how)?;
        let items = draft.items.iter().map(|entry| entry.item.as_str());
        Ok(items.collect::<Vec<_>>().join(" "))
    }

    #[test]
    fn an_op_is_read_as_it_is_written() {
        for (op, is) in [
            (
                json!({ "op": "add", "item": "cron" }),
                "chat worker:kanban worker:away worker:cron",
            ),
            (
                json!({ "op": "add", "item": "cron", "before": "Kanban" }),
                "chat worker:cron worker:kanban worker:away",
            ),
            (
                json!({ "op": "add", "item": "home", "before": null }),
                "chat worker:kanban worker:away dashboard",
            ),
            (
                json!({ "op": "remove", "item": "away" }),
                "chat worker:kanban",
            ),
            (
                json!({ "op": "move", "item": "worker:away", "before": "chat" }),
                "worker:away chat worker:kanban",
            ),
            (
                json!({ "op": "move", "item": "chat", "before": null }),
                "worker:kanban worker:away chat",
            ),
        ] {
            for agent in [true, false] {
                assert_eq!(does(op.clone(), agent).as_deref(), Ok(is), "{op}");
            }
        }
    }

    #[test]
    fn what_is_no_op_is_refused_with_what_it_lacks() {
        for (op, code, words) in [
            (
                json!({ "op": "move", "item": "chat" }),
                BAD_OP,
                "null for the end",
            ),
            (json!({ "op": "put", "item": "chat" }), BAD_OP, "`add`"),
            (json!({ "op": "add" }), BAD_OP, "`item`"),
            (
                json!({ "op": "add", "item": "cron", "after": "chat" }),
                BAD_OP,
                "`after`",
            ),
            (
                json!({ "op": "remove", "item": "cron" }),
                BAD_OP,
                "not on the side bar",
            ),
            (
                json!({ "op": "add", "item": "kanban" }),
                ALREADY_THERE,
                "a move",
            ),
            (
                json!({ "op": "add", "item": "worker:away" }),
                ALREADY_THERE,
                "already",
            ),
            (json!({ "op": "add", "item": "queue" }), NO_PAGE, "no page"),
            (
                json!({ "op": "add", "item": "mail" }),
                UNKNOWN_WORKER,
                "nearest",
            ),
        ] {
            for agent in [true, false] {
                let refused = does(op.clone(), agent).unwrap_err();
                assert_eq!(refused.code, code, "{op}: {}", refused.message);
                assert!(refused.message.contains(words), "{}", refused.message);
            }
        }
        // An app knows the key of what it shows, whose worker may be away now.
        for item in ["worker:mail", "worker:queue", "tmux"] {
            let op = json!({ "op": "add", "item": item });
            assert!(does(op.clone(), false).is_ok(), "{item}");
            assert!(does(op, true).is_err(), "{item}");
        }
    }
}
