//! Home in words, for a model: what is there, and all it takes to change it
//! without another question.

use serde_json::Value;

use crate::catalog::Catalog;
use crate::model::{Board, Item, View};
use crate::presence::Looking;

/// Bytes in the whole text.
const MAX_TEXT: usize = 6 * 1024;
/// Bytes kept free for the line that says what does not fit.
const LEFT: usize = 100;
/// Bytes of a widget's settings, and of one of them: what is longer is cut.
const MAX_SETTINGS: usize = 400;
const MAX_SETTING: usize = 150;

/// What `home::look` says of `view`, or that Home is empty.
pub fn text(board: &Board, view: Option<&View>, looking: &[Looking], catalog: &Catalog) -> String {
    let mut text = Text::default();
    text.part([format!("Home, revision {}.", board.rev)]);
    text.part(who(board, looking));
    let Some(view) = view else {
        text.part(["It has no views yet: add one with add_view.".to_string()]);
        return text.0;
    };
    text.part(views(board, view));
    text.part(
        std::iter::once(match view.items.len() {
            0 => format!("\"{}\" has no widgets yet.", view.name),
            _ => format!(
                "\"{}\", its widgets in reading order (id | widget | size | settings | fed by):",
                view.name
            ),
        })
        .chain(
            view.items
                .iter()
                .enumerate()
                .map(|(at, item)| format!("{}. {}", at + 1, widget(item, catalog))),
        ),
    );
    text.0
}

/// Paragraphs, up to [`MAX_TEXT`]: one that does not fit says how many of its
/// lines are left.
#[derive(Default)]
struct Text(String);

impl Text {
    fn part(&mut self, lines: impl IntoIterator<Item = String>) {
        let lines: Vec<String> = lines.into_iter().collect();
        if lines.is_empty() {
            return;
        }
        if !self.0.is_empty() {
            self.0 += "\n";
        }
        for (at, line) in lines.iter().enumerate() {
            if self.0.len() + line.len() + LEFT > MAX_TEXT {
                let left = lines.len() - at;
                self.0 += &format!("… and {left} more that do not fit here; home::get has all.\n");
                return;
            }
            self.0 += line;
            self.0 += "\n";
        }
    }
}

fn who(board: &Board, looking: &[Looking]) -> Vec<String> {
    if looking.is_empty() {
        return vec!["No device shows Home now.".to_string()];
    }
    let each = looking.iter().enumerate().map(|(at, device)| {
        let form = device.form.as_deref().unwrap_or("device");
        let shows = device.view.as_deref().and_then(|id| board.view(id));
        let shows = shows.map_or_else(|| "Home".to_string(), |view| format!("\"{}\"", view.name));
        let last = if at == 0 && looking.len() > 1 {
            ", the one looking last"
        } else {
            ""
        };
        format!(
            "{} ({form}, id {}) shows {shows}{last}.",
            named(device),
            device.id
        )
    });
    each.collect()
}

fn named(device: &Looking) -> &str {
    match device.name.trim() {
        "" => "A device",
        name => name,
    }
}

fn views(board: &Board, open: &View) -> Vec<String> {
    let each = board.views.iter().map(|view| {
        let count = match view.items.len() {
            1 => "1 widget".to_string(),
            count => format!("{count} widgets"),
        };
        let mut said = vec![count];
        if let Some(on) = view.on.as_ref() {
            said.push(format!("only on {}", on.join(" and ")));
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
        format!("- {} (id {}): {}", view.name, view.id, said.join(", "))
    });
    std::iter::once("Views, in order:".to_string())
        .chain(each)
        .collect()
}

fn widget(item: &Item, catalog: &Catalog) -> String {
    let title = catalog.title(&item.kind);
    let what = match title {
        Some(title) => format!("{title} ({})", item.kind),
        None => format!("{} (its worker is not here now)", item.kind),
    };
    let params = item.params.as_ref().filter(|params| !params.is_empty());
    let settings = params.map_or_else(
        || "as it comes".to_string(),
        |params| {
            let each = params
                .iter()
                .map(|(key, value)| format!("{key}: {}", cut(&plain(value), MAX_SETTING)));
            cut(&each.collect::<Vec<_>>().join("; "), MAX_SETTINGS)
        },
    );
    let worker = catalog.worker(&item.kind);
    let worker = worker.as_deref().unwrap_or("the iii app");
    format!(
        "{} | {what} | {} | {settings} | {worker}",
        item.id, item.size
    )
}

fn plain(value: &Value) -> String {
    match value {
        Value::String(text) if text.is_empty() => "\"\"".to_string(),
        Value::String(text) => text.split_whitespace().collect::<Vec<_>>().join(" "),
        Value::Array(all) => all.iter().map(plain).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

/// The start of `text`, of up to `most` bytes.
fn cut(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_string();
    }
    let ends = text.char_indices().map(|(at, _)| at);
    let end = ends.take_while(|at| *at <= most).last().unwrap_or(0);
    format!("{}…", &text[..end])
}
