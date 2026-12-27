//! What somebody who opens the empty chat could ask of the Home in front of
//! them. Each promises no more than the board knows: that a queue is there, and
//! not that it is behind.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::kinds::Kinds;
use crate::model::{Item, View};
use crate::table::TABLE;
use crate::words::line;

/// Those that ask, before the one that changes Home.
const ASK: usize = 2;
/// Characters of a setting in a sentence.
const MAX_VALUE: usize = 40;
/// When the widgets have none.
const ANYWHERE: [&str; ASK] = ["What waits for me?", "What happened since yesterday?"];
const MAKE: &str = "Make a view for what I'm working on";

/// Something to ask, whole: a tap writes it, and the person sends it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Idea {
    pub text: String,
}

/// Three, about what `view` shows. The last changes Home.
pub fn of(view: Option<&View>, kinds: &Kinds) -> Vec<Idea> {
    let items = view.map_or(&[][..], |view| &view.items);
    let there: Vec<_> = items
        .iter()
        .filter(|item| kinds.get(&item.kind).is_some())
        .collect();

    let mut asks: Vec<(&str, String)> = Vec::new();
    for item in &there {
        let of = item.kind.split('/').next().unwrap_or_default();
        if let Some(text) = asked(item, kinds)
            && asks.iter().all(|(_, known)| *known != text)
        {
            asks.push((of, text));
        }
    }
    let mut texts: Vec<String> = Vec::new();
    if let Some((first, text)) = asks.first() {
        texts.push(text.clone());
        // Rather of another worker.
        let other = asks.iter().find(|(of, _)| of != first).or(asks.get(1));
        texts.extend(other.map(|(_, text)| text.clone()));
    }
    for text in ANYWHERE {
        if texts.len() < ASK && texts.iter().all(|known| known != text) {
            texts.push(text.to_string());
        }
    }
    let make = there.iter().find_map(|item| known(&item.kind)?.1);
    texts.push(make.unwrap_or(MAKE).to_string());
    texts.into_iter().map(|text| Idea { text }).collect()
}

/// What the table has for a kind: what it makes one ask, and the view to make
/// of it.
fn known(kind: &str) -> Option<(&'static [String], Option<&'static str>)> {
    if let Some(known) = TABLE.declared.get(kind) {
        return Some((&known.ideas, known.make.as_deref()));
    }
    let own = TABLE.built_in.iter().find(|widget| widget.kind == kind)?;
    Some((&own.ideas, own.make.as_deref()))
}

/// The first of the sentences of its kind whose settings it has.
fn asked(item: &Item, kinds: &Kinds) -> Option<String> {
    let (ideas, _) = known(&item.kind)?;
    ideas.iter().find_map(|idea| {
        let Some((before, rest)) = idea.split_once('{') else {
            return Some(idea.clone());
        };
        let (key, after) = rest.split_once('}')?;
        let set = item.params.as_ref()?.get(key)?.as_str()?;
        // What it has by itself names nothing: "any".
        let params = kinds.get(&item.kind).map(|shape| &shape.params)?;
        let param = params.iter().find(|param| param["key"] == key)?;
        let value = line(set, MAX_VALUE);
        let named = !value.is_empty() && param["default"] != set;
        named.then(|| format!("{before}{value}{after}"))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::kinds::Shape;

    fn texts(items: Value) -> Vec<String> {
        let view = json!({ "id": "v", "name": "Today", "items": items, "created_at": 1,
            "updated_at": 1 });
        let view: View = serde_json::from_value(view).unwrap();
        let any = json!({ "key": "queue", "kind": "from", "default": "any" });
        let scope = json!({ "key": "scope", "kind": "from", "default": "" });
        let kinds = [
            ("queue/live", vec![any.clone()]),
            ("queue/wait", vec![any]),
            ("state/live", vec![scope]),
            ("system/machine", vec![]),
            ("system/gpu", vec![]),
            ("github/release", vec![]),
            ("acme/tides", vec![]),
        ];
        let kinds = kinds.map(|(kind, params)| {
            let shape = Shape {
                params,
                ..Shape::default()
            };
            (kind.to_string(), shape)
        });
        let of = of(Some(&view), &Kinds::with(kinds));
        of.into_iter().map(|idea| idea.text).collect()
    }

    fn widget(kind: &str, params: Value) -> Value {
        json!({ "id": kind, "kind": kind, "size": "M", "params": params })
    }

    #[test]
    fn a_board_gives_what_a_person_would_ask_with_it_in_sight() {
        let shop = json!([
            widget("queue/live", json!({ "queue": "inventory.sync" })),
            widget("queue/live", json!({ "queue": "mail" })),
            widget("state/live", json!({ "scope": "orders" })),
            widget("github/release", json!({})),
        ]);
        assert_eq!(
            texts(shop),
            [
                "Is inventory.sync behind, and why?",
                "What changed in orders today?",
                "Make a view for the next release"
            ]
        );
        // One worker's alone gives two of its own.
        let machine = json!([
            widget("system/machine", json!({})),
            widget("system/gpu", json!({}))
        ]);
        assert_eq!(
            texts(machine),
            [
                "What is using this machine?",
                "What is using the GPU?",
                MAKE
            ]
        );
    }

    #[test]
    fn what_is_not_chosen_or_not_known_is_not_named() {
        let any = json!([widget("queue/live", json!({ "queue": "any" }))]);
        assert_eq!(texts(any)[0], "Is any queue behind, and why?");
        // Without a scope there is nothing to ask of it, nor of a widget nobody
        // wrote a line for, nor of one whose worker is not here.
        let nothing = json!([
            widget("state/live", json!({ "scope": "" })),
            widget("acme/tides", json!({})),
            widget("sentinel/problem", json!({}))
        ]);
        let anywhere = ["What waits for me?", "What happened since yesterday?", MAKE];
        assert_eq!(texts(nothing), anywhere);
        assert_eq!(texts(json!([])), anywhere);
        // Not twice.
        let any = |kind| widget(kind, json!({ "queue": "any" }));
        let queues = texts(json!([any("queue/live"), any("queue/wait")]));
        assert_eq!(queues[..2], ["Is any queue behind, and why?", ANYWHERE[0]]);
        let chat = texts(json!([widget("chat", json!({}))]));
        assert_eq!(chat[..2], ANYWHERE);
        assert_eq!(chat[2], "Make a view of all that waits for me");
        // A name is one line, whatever it is.
        let long = json!([widget("state/live", json!({ "scope": "a\nb ".repeat(40) }))]);
        assert!(texts(long)[0].starts_with("What changed in a b a b"));
    }

    #[test]
    fn every_line_of_the_table_is_a_question_or_makes_a_view() {
        let own = TABLE.built_in.iter().map(|widget| widget.kind.as_str());
        for kind in own.chain(TABLE.declared.keys().map(String::as_str)) {
            let (ideas, make) = known(kind).unwrap();
            for idea in ideas {
                assert!(idea.ends_with('?') && idea.len() <= 80, "{kind}: {idea}");
            }
            // The last needs nothing.
            assert!(
                ideas.last().is_none_or(|idea| !idea.contains('{')) || kind == "state/live",
                "{kind}"
            );
            assert!(
                make.is_none_or(|make| make.starts_with("Make a view ") && make.len() <= 60),
                "{kind}"
            );
        }
    }
}
