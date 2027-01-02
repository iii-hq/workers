//! The Dashboard in words, for a model: what is there, and all it takes to
//! change it without another question. The lines are ours: whatever somebody
//! else wrote goes into one through [`line`].

use serde_json::Value;

use crate::dashboard::catalog::Catalog;
use crate::dashboard::model::{Board, Item, View};
use crate::dashboard::presence::Looking;
use crate::dashboard::words::{line, unquoted};

/// Bytes in the whole text.
const MAX_TEXT: usize = 6 * 1024;
/// Bytes kept free for the line that says what does not fit.
const LEFT: usize = 100;
/// Characters of a widget's settings, and of one of them: what is longer is
/// cut.
const MAX_SETTINGS: usize = 400;
const MAX_SETTING: usize = 150;
/// Characters of any name, title or id.
const MAX_NAME: usize = 64;
/// Characters of a widget's kind.
const MAX_KIND: usize = 128;

/// What `cockpit::dashboard::look` says of `view`, or that the Dashboard is
/// empty, and `now` at the end: a board of any size leaves room for it.
pub fn text(
    board: &Board,
    view: Option<&View>,
    looking: &[Looking],
    catalog: &Catalog,
    now: &str,
) -> String {
    let mut text = Text {
        said: String::new(),
        most: MAX_TEXT.saturating_sub(now.len()),
        full: false,
    };
    describe(&mut text, board, view, looking, catalog);
    if !now.is_empty() {
        text.said += "\n";
        text.said += now;
    }
    text.said
}

fn describe(
    text: &mut Text,
    board: &Board,
    view: Option<&View>,
    looking: &[Looking],
    catalog: &Catalog,
) {
    text.part([format!("The Dashboard, revision {}.", board.rev)]);
    text.part(who(board, looking));
    let Some(view) = view else {
        text.part(["It has no views yet: add one with add_view.".to_string()]);
        return;
    };
    text.part(views(board, view));
    text.part(
        std::iter::once(match view.items.len() {
            _ if view.page().is_some() => format!(
                "\"{}\" is a page that an agent made and the person keeps. It takes no widgets.",
                name(&view.name)
            ),
            0 => format!("\"{}\" has no widgets yet.", name(&view.name)),
            _ => format!(
                "\"{}\", its widgets in reading order (id | widget | size | settings | fed by):",
                name(&view.name)
            ),
        })
        .chain(
            view.items
                .iter()
                .enumerate()
                .map(|(at, item)| format!("{}. {}", at + 1, widget(item, catalog))),
        ),
    );
}

/// Paragraphs, up to `most` bytes: the first that does not fit says how many of
/// its lines are left, and is the last.
struct Text {
    said: String,
    most: usize,
    full: bool,
}

impl Text {
    fn part(&mut self, lines: impl IntoIterator<Item = String>) {
        let lines: Vec<String> = lines.into_iter().collect();
        if lines.is_empty() || self.full {
            return;
        }
        if !self.said.is_empty() {
            self.said += "\n";
        }
        for (at, line) in lines.iter().enumerate() {
            if self.said.len() + line.len() + LEFT > self.most {
                let left = lines.len() - at;
                self.full = true;
                self.said += &format!(
                    "… and {left} more that do not fit here; cockpit::dashboard::get has all.\n"
                );
                return;
            }
            self.said += line;
            self.said += "\n";
        }
    }
}

fn who(board: &Board, looking: &[Looking]) -> Vec<String> {
    if looking.is_empty() {
        return vec!["No device shows the Dashboard now.".to_string()];
    }
    let each = looking.iter().enumerate().map(|(at, device)| {
        let form = name(device.form.as_deref().unwrap_or("device"));
        let shows = device.view.as_deref().and_then(|id| board.view(id));
        let shows = shows.map_or_else(
            || "the Dashboard".to_string(),
            |view| format!("\"{}\"", name(&view.name)),
        );
        let last = if at == 0 && looking.len() > 1 {
            ", the one looking last"
        } else {
            ""
        };
        format!(
            "{} ({form}, id {}) shows {shows}{last}.",
            name(&device.name),
            name(&device.id)
        )
    });
    each.collect()
}

fn views(board: &Board, open: &View) -> Vec<String> {
    let each = board.views.iter().map(|view| {
        let count = match view.items.len() {
            _ if view.page().is_some() => "a page".to_string(),
            1 => "1 widget".to_string(),
            count => format!("{count} widgets"),
        };
        let mut said = vec![count];
        if let Some(on) = view.on.as_ref() {
            said.push(format!("only on {}", name(&on.join(" and "))));
        }
        if let Some(opens) = view.opens.as_ref() {
            said.push(format!(
                "opens by itself from {} to {}",
                opens.from, opens.to
            ));
        }
        if view.temp.is_some() {
            said.push("temporary".to_string());
        }
        if view.id == open.id {
            said.push("described below".to_string());
        }
        let (named, id) = (name(&view.name), name(&view.id));
        format!("- {named} (id {id}): {}", said.join(", "))
    });
    std::iter::once("Views, in order:".to_string())
        .chain(each)
        .collect()
}

fn widget(item: &Item, catalog: &Catalog) -> String {
    let kind = unquoted(&item.kind, MAX_KIND);
    let what = match catalog.title(&item.kind) {
        Some(title) => format!("{} ({kind})", name(&title)),
        None => format!("{kind} (its worker is not here now)"),
    };
    let params = item.params.as_ref().filter(|params| !params.is_empty());
    let settings = params.map_or_else(
        || "as it comes".to_string(),
        |params| {
            let each = params.iter().map(|(key, value)| {
                let value = line(&plain(value), MAX_SETTING);
                format!("{}: {value}", name(key))
            });
            line(&each.collect::<Vec<_>>().join("; "), MAX_SETTINGS)
        },
    );
    let worker = catalog.worker(&item.kind);
    let worker = worker.map_or_else(|| "the iii app".to_string(), |worker| name(&worker));
    let (id, size) = (name(&item.id), name(&item.size));
    format!("{id} | {what} | {size} | {settings} | {worker}")
}

fn name(text: &str) -> String {
    unquoted(text, MAX_NAME)
}

fn plain(value: &Value) -> String {
    match value {
        Value::String(text) if text.is_empty() => "\"\"".to_string(),
        Value::String(text) => text.replace('"', "’"),
        Value::Array(all) => all.iter().map(plain).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}
