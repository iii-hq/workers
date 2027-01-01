//! What a call did, as a sentence for the person who reads what an agent does:
//! "Made the view Release 2.4, 8 widgets". It is a line of a transcript, so it
//! has no full stop, and it is told by this worker because nobody else knows
//! the size that was there before, or the title of what is gone.

use std::cmp::Ordering;

use serde_json::Value;

use crate::dashboard::change::Record;
use crate::dashboard::model::{PAGE, View};
use crate::dashboard::said::{Telling, text};
use crate::dashboard::words::line;

pub const NOTHING: &str = "Changed nothing";
pub const NOBODY_LOOKS: &str = "No device shows the Dashboard now";
/// Characters of a sentence, without that it was taken back.
const MOST: usize = 160;
const SIZES: [&str; 4] = ["S", "M", "L", "XL"];

/// The ops of one kind on one view.
struct Deed<'a> {
    verb: &'a str,
    view: &'a str,
    ops: Vec<&'a Value>,
}

fn widgets(count: usize) -> String {
    match count {
        1 => "1 widget".to_string(),
        count => format!("{count} widgets"),
    }
}

/// That somebody looked at `view`.
pub fn looked(view: Option<&View>) -> String {
    match view {
        None => "Looked at the Dashboard, which has no view".to_string(),
        Some(view) => format!("Looked at {}", counted(view)),
    }
}

/// That something was pointed at: the widgets of `there`, else `view`, which was
/// opened. Neither: what was lit was put out.
pub fn pointed(
    telling: &Telling<'_>,
    view: Option<&View>,
    there: Option<&View>,
    widgets: Option<&[String]>,
) -> String {
    let did = match (widgets, view) {
        (Some([first, others @ ..]), _) => {
            let of = there.map_or("", |view| &view.id);
            let first = telling.called(first, of, &Value::Null);
            match others.len() {
                0 => format!("Pointed at {first}"),
                more => format!("Pointed at {first} and {more} more"),
            }
        }
        (_, Some(view)) => format!("Opened {}", view.name),
        (_, None) => "Stopped pointing".to_string(),
    };
    line(&did, MOST)
}

/// `record`, which `telling` tells: what was meant by it, in one sentence, and
/// of things that have nothing to do with each other the first.
pub fn of(telling: &Telling<'_>, record: &Record) -> String {
    line(&whole(telling, record), MOST)
}

fn whole(telling: &Telling<'_>, record: &Record) -> String {
    let deeds = deeds(record);
    let Some(first) = deeds.first() else {
        return NOTHING.to_string();
    };
    let more = deeds.len() - 1;
    let arranges = |deed: &Deed| ["move", "resize"].contains(&deed.verb);
    let in_it = |deed: &Deed| !deed.verb.ends_with("_view") && deed.view == first.view;
    if more > 0 && deeds.iter().all(in_it) {
        return match deeds.iter().all(arranges) {
            true => format!("Rearranged {}", name(telling, first.view)),
            false => format!("Changed {}", with_count(telling, first.view)),
        };
    }
    let first = sentence(telling, record, first);
    match more {
        0 => first,
        1 => format!("{first}, and 1 more change"),
        more => format!("{first}, and {more} more changes"),
    }
}

/// That the change of which `did` tells was taken back, whole or not. Taking an
/// undo back does the change again.
pub fn undid(did: Option<&str>, whole: bool) -> String {
    let Some(did) = did else {
        return "Undid an earlier change".to_string();
    };
    let inside = |before: &str, after: &str| {
        let inside = did.strip_prefix(before)?.strip_suffix(after)?;
        Some(inside.to_string())
    };
    if let Some(first) = inside("Undid “", "”").or_else(|| inside("Undid part of “", "”")) {
        return format!("Did “{first}” again");
    }
    let first = inside("Did “", "” again").unwrap_or_else(|| did.to_string());
    match whole {
        true => format!("Undid “{first}”"),
        false => format!("Undid part of “{first}”"),
    }
}

fn deeds(record: &Record) -> Vec<Deed<'_>> {
    let ops = &record.changed.ops;
    let made = |op: &&Value| text(op, "op") == "add_view";
    let views: Vec<_> = ops.iter().filter(made).map(|op| text(op, "id")).collect();
    let passing = ops.iter().filter(made).any(|op| !op["temp"].is_null());
    let passed = |id: &str| {
        let mut back = record.back.iter().filter(made);
        back.any(|op| text(op, "id") == id && !op["temp"].is_null())
    };
    let mut deeds: Vec<Deed> = Vec::new();
    for op in ops {
        let (verb, view) = match text(op, "op") {
            "add_view" => ("add_view", text(op, "id")),
            "move" if op["to_view"].is_string() => ("bring", text(op, "to_view")),
            verb => (verb, text(op, "view")),
        };
        // What fills a view is part of making it, and so is the temporary view
        // that made room for this one.
        let fills = verb != "add_view" && views.contains(&view);
        if fills || verb == "remove_view" && passing && passed(view) {
            continue;
        }
        let same = |deed: &&mut Deed| (deed.verb, deed.view) == (verb, view);
        match deeds.iter_mut().find(same) {
            Some(deed) => deed.ops.push(op),
            None => deeds.push(Deed {
                verb,
                view,
                ops: vec![op],
            }),
        }
    }
    deeds
}

fn sentence(telling: &Telling<'_>, record: &Record, deed: &Deed<'_>) -> String {
    let view = || name(telling, deed.view);
    // What takes `op` back, that says its `key`.
    let back = |op: &Value, key: &str| {
        let same = |back: &Value| ["id", "view"].iter().all(|key| back[key] == op[key]);
        let of = |back: &&Value| same(back) && back[key].is_string();
        record.back.iter().rfind(of)
    };
    let mut ids: Vec<_> = deed.ops.iter().map(|op| text(op, "id")).collect();
    ids.sort_unstable();
    ids.dedup();
    let what = || match (ids.len(), deed.ops.as_slice()) {
        (1, [op, ..]) => telling.called(text(op, "id"), text(op, "view"), op),
        (count, _) => widgets(count),
    };
    match deed.verb {
        "add_view" if deed.ops.iter().any(|op| op[PAGE].is_string()) => {
            format!("Kept the page {}", view())
        }
        "add_view" => format!("Made the view {}", with_count(telling, deed.view)),
        "remove_view" => format!("Removed the view {}", view()),
        "move_view" => format!("Moved the view {}", view()),
        "set_view" => set(telling, record, deed),
        "add" => format!("Added {} to {}", what(), view()),
        "remove" => format!("Removed {} from {}", what(), view()),
        "bring" => format!("Moved {} to {}", what(), view()),
        "move" if ids.len() > 1 => format!("Rearranged {}", view()),
        "move" => format!("Moved {}", what()),
        "resize" => {
            let rank = |size: &Value| SIZES.iter().position(|known| size == known);
            let grew = deed.ops.iter().map(|op| {
                let before = rank(&back(op, "size")?["size"])?;
                Some(rank(&op["size"])?.cmp(&before))
            });
            let grew: Vec<_> = grew.collect();
            let all = |how| grew.iter().all(|grew| *grew == Some(how));
            match () {
                () if all(Ordering::Greater) => format!("Made {} bigger", what()),
                () if all(Ordering::Less) => format!("Made {} smaller", what()),
                () => format!("Changed the size of {}", what()),
            }
        }
        "params" => format!("Changed the settings of {}", what()),
        _ => format!("Changed {}", view()),
    }
}

/// What was set of a view.
fn set(telling: &Telling<'_>, record: &Record, deed: &Deed<'_>) -> String {
    let view = name(telling, deed.view);
    let has = |key: &str| deed.ops.iter().any(|op| op.get(key).is_some());
    let keys = ["name", "on", "opens", "temp"].map(|key| (key, has(key)));
    let mut set = keys.iter().filter(|(_, has)| *has).map(|(key, _)| *key);
    match (set.next(), set.next()) {
        (Some("name"), None) => {
            let was = |back: &&Value| back["view"] == deed.view && back["name"].is_string();
            let was = record.back.iter().rfind(was).map(|back| text(back, "name"));
            match was {
                Some(was) => format!("Renamed {was} to {view}"),
                None => format!("Renamed a view to {view}"),
            }
        }
        (Some("on"), None) => format!("Changed where {view} shows"),
        (Some("opens"), None) => format!("Changed the hours of {view}"),
        (Some("temp"), None) => format!("Kept the view {view}"),
        _ => format!("Changed the view {view}"),
    }
}

fn name(telling: &Telling<'_>, view: &str) -> String {
    telling.name(view).unwrap_or("a view").to_string()
}

/// A view and how much there is in it now.
fn with_count(telling: &Telling<'_>, view: &str) -> String {
    let there = telling.board.view(view);
    there.map_or_else(|| name(telling, view), counted)
}

fn counted(view: &View) -> String {
    match view.items.len() {
        0 => view.name.clone(),
        count => format!("{}, {}", view.name, widgets(count)),
    }
}
