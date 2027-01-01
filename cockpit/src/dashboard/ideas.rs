//! What somebody who opens the empty chat could ask of the Dashboard in front
//! of them. Each promises no more than the board knows: that a queue is there,
//! and not that it is behind.

use std::cmp::Reverse;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::dashboard::kinds::Kinds;
use crate::dashboard::model::{Item, View};
use crate::dashboard::table::TABLE;
use crate::dashboard::words::line;

/// Those that ask, before the one that changes the Dashboard.
const ASK: usize = 2;
/// Characters of a setting in a sentence.
const MAX_VALUE: usize = 40;
/// When the widgets have none.
const ANYWHERE: [&str; ASK] = [
    "What is waiting for me?",
    "What has happened since yesterday?",
];
const MAKE: &str = "Make a view for what I'm working on";

/// Something to ask, whole: a tap writes it, and the person sends it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Idea {
    pub text: String,
}

/// What the table has for a kind.
struct Known {
    asks: &'static [String],
    /// What it makes one ask. The last names nothing, so the kinds with the same
    /// last one are about the same.
    ideas: &'static [String],
    /// The view it makes one want.
    make: Option<&'static str>,
}

/// What some widgets of a view are about.
struct Topic {
    about: &'static str,
    /// How much of the view they take.
    room: usize,
    /// What the largest of them makes one ask, and its own room.
    text: String,
    largest: usize,
    make: Option<&'static str>,
}

/// Three, about what `open`, one of `views`, shows: of what takes the most of
/// it first. The last changes the Dashboard.
pub fn of(views: &[View], open: Option<&View>, kinds: &Kinds) -> Vec<Idea> {
    let topics = topics(open.map_or(&[], |view| &view.items), kinds);
    let (asks, others) = topics.split_at(topics.len().min(ASK));
    let mut texts: Vec<_> = asks.iter().map(|topic| topic.text.as_str()).collect();
    for text in ANYWHERE {
        if texts.len() < ASK && !texts.contains(&text) {
            texts.push(text);
        }
    }

    // Nothing that is there, a view that passes on another device aside, and
    // nothing that says what is asked already.
    let stays = |view: &&View| view.temp.is_none() || open.is_some_and(|open| open.id == view.id);
    let there = |make: &str| views.iter().filter(stays).any(|view| is_it(view, make));
    let asked = |make: &str| asks.iter().any(|topic| topic.make == Some(make));
    let mut makes = others.iter().filter_map(|topic| topic.make);
    let make = makes.find(|make| !asked(make) && !there(make));
    texts.push(make.unwrap_or(MAKE));
    let texts = texts.into_iter().map(str::to_string);
    texts.map(|text| Idea { text }).collect()
}

/// What `items` are about, what takes the most room first and then in their
/// order.
fn topics(items: &[Item], kinds: &Kinds) -> Vec<Topic> {
    let mut topics: Vec<Topic> = Vec::new();
    // Those whose worker is here.
    for item in items.iter().filter(|item| kinds.get(&item.kind).is_some()) {
        let Some(Known { ideas, make, .. }) = known(&item.kind) else {
            continue;
        };
        let (Some(about), Some(text)) = (ideas.last(), asked(item, ideas, kinds)) else {
            continue;
        };
        let room = room(item);
        match topics.iter_mut().find(|topic| topic.about == about) {
            Some(topic) => {
                topic.room += room;
                if room > topic.largest {
                    (topic.text, topic.largest) = (text, room);
                }
            }
            None => topics.push(Topic {
                about,
                room,
                text,
                largest: room,
                make,
            }),
        }
    }
    topics.sort_by_key(|topic| Reverse(topic.room));
    topics
}

/// How many of the smallest widgets fit in it.
fn room(item: &Item) -> usize {
    match item.size.as_str() {
        "M" => 2,
        "L" => 4,
        "XL" => 8,
        _ => 1,
    }
}

/// Whether `view` is what `make` would make: it has a widget that makes one want
/// it, and most of its room is for what answers the same question first.
fn is_it(view: &View, make: &str) -> bool {
    let each = view.items.iter();
    let each: Vec<_> = each.map(|item| (room(item), known(&item.kind))).collect();
    let mut known = each.iter().filter_map(|(_, known)| known.as_ref());
    let wants = known.find(|known| known.make == Some(make));
    let Some(question) = wants.and_then(|known| known.asks.first()) else {
        return false;
    };
    let answers = |known: &Known| known.asks.first() == Some(question);
    let of_it = each
        .iter()
        .filter(|(_, known)| known.as_ref().is_some_and(answers));
    let of_it: usize = of_it.map(|(room, _)| room).sum();
    let all: usize = each.iter().map(|(room, _)| room).sum();
    of_it * 2 > all
}

fn known(kind: &str) -> Option<Known> {
    if let Some(known) = TABLE.declared.get(kind) {
        return Some(Known {
            asks: &known.asks,
            ideas: &known.ideas,
            make: known.make.as_deref(),
        });
    }
    let own = TABLE.built_in.iter().find(|widget| widget.kind == kind)?;
    Some(Known {
        asks: &own.asks,
        ideas: &own.ideas,
        make: own.make.as_deref(),
    })
}

/// The first of `ideas`, those of its kind, whose settings it has.
fn asked(item: &Item, ideas: &[String], kinds: &Kinds) -> Option<String> {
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
    use crate::dashboard::kinds::Shape;

    fn kinds() -> Kinds {
        let from =
            |key: &str, default: &str| json!({ "key": key, "kind": "from", "default": default });
        let set = [
            ("queue/live", from("queue", "any")),
            ("queue/wait", from("queue", "any")),
            ("state/live", from("scope", "")),
            ("github/release", from("repo", "any")),
        ];
        let set = set.map(|(kind, param)| (kind, vec![param]));
        let plain = [
            "queue/needs",
            "cron/next",
            "cron/day",
            "github/agents",
            "github/built",
            "github/next",
            "github/stopped",
            "github/waiting",
            "sentinel/need",
            "system/machine",
            "system/gpu",
            "acme/tides",
        ];
        let plain = plain.map(|kind| (kind, vec![]));
        Kinds::with(set.into_iter().chain(plain).map(|(kind, params)| {
            let shape = Shape {
                params,
                ..Shape::default()
            };
            (kind.to_string(), shape)
        }))
    }

    fn view(id: &str, items: Value) -> View {
        let view = json!({ "id": id, "name": id, "items": items, "created_at": 1,
            "updated_at": 1 });
        serde_json::from_value(view).unwrap()
    }

    /// With the first of `views` open.
    fn on(views: &[View]) -> Vec<String> {
        let of = of(views, views.first(), &kinds());
        of.into_iter().map(|idea| idea.text).collect()
    }

    fn texts(items: Value) -> Vec<String> {
        on(&[view("open", items)])
    }

    fn sized(kind: &str, size: &str, params: Value) -> Value {
        json!({ "id": kind, "kind": kind, "size": size, "params": params })
    }

    fn widget(kind: &str, params: Value) -> Value {
        sized(kind, "M", params)
    }

    /// Of these kinds and sizes, as they come.
    fn plain<const N: usize>(widgets: [(&str, &str); N]) -> Value {
        let widgets = widgets.map(|(kind, size)| sized(kind, size, json!({})));
        widgets.into_iter().collect()
    }

    const TONIGHT: &str = "What runs tonight?";
    const RELEASE: &str = "What is left for the next release?";
    const FOR_RELEASE: &str = "Make a view for the next release";
    const FOR_ME: &str = "Make a view of everything waiting for me";

    #[test]
    fn a_board_gives_what_a_person_would_ask_with_it_in_sight() {
        let shop = json!([
            widget("queue/live", json!({ "queue": "inventory.sync" })),
            widget("queue/live", json!({ "queue": "mail" })),
            widget("state/live", json!({ "scope": "orders" })),
            sized("github/release", "S", json!({ "repo": "acme/shop" })),
        ]);
        // Two queues are one thing to ask about.
        assert_eq!(
            texts(shop),
            [
                "Is the inventory.sync queue behind, and why?",
                "What changed in orders today?",
                FOR_RELEASE
            ]
        );
        let machine = plain([("system/machine", "M"), ("system/gpu", "M")]);
        assert_eq!(
            texts(machine),
            [
                "What is keeping this machine busy?",
                "What is using the GPU?",
                MAKE
            ]
        );
    }

    #[test]
    fn what_takes_the_most_of_the_view_goes_first() {
        // By size: a small one that comes first is not what the view is for.
        let release = plain([
            ("cron/next", "S"),
            ("github/release", "L"),
            ("github/agents", "M"),
        ]);
        assert_eq!(
            texts(release)[..2],
            [
                RELEASE,
                "Which of the agents' pull requests are ready to merge?"
            ]
        );
        // By count: three small ones about the same are more than one of theirs.
        let night = plain([
            ("system/gpu", "M"),
            ("cron/next", "S"),
            ("cron/day", "S"),
            ("cron/next", "S"),
        ]);
        assert_eq!(texts(night)[..2], [TONIGHT, "What is using the GPU?"]);
        // Of as much, in the view's order.
        let even = [("cron/next", "S"), ("chat", "S"), ("system/gpu", "S")];
        assert_eq!(texts(plain(even))[..2], [TONIGHT, ANYWHERE[0]]);
        // The largest of them says which one.
        let queue = |size: &str, queue: &str| sized("queue/live", size, json!({ "queue": queue }));
        let queues = texts(json!([queue("M", "mail"), queue("L", "inventory.sync")]));
        assert_eq!(queues[0], "Is the inventory.sync queue behind, and why?");
    }

    #[test]
    fn the_view_to_make_is_not_what_is_asked_already() {
        let two = [("chat", "L"), ("tmux", "S"), ("github/release", "S")];
        assert_eq!(
            texts(plain(two)),
            [
                ANYWHERE[0],
                "What are the agents in tmux doing?",
                FOR_RELEASE
            ]
        );
        // As the first or as the second, by that widget or by one of another
        // worker that wants the same.
        for (first, second) in [("chat", "engine"), ("engine", "chat")] {
            let next = [(first, "L"), (second, "M"), ("github/next", "S")];
            assert_eq!(texts(plain(next))[2], MAKE, "{first}");
        }
        assert_eq!(texts(plain([("chat", "M")]))[2], MAKE);
    }

    #[test]
    fn a_view_that_is_there_is_not_offered() {
        let today = || {
            let today = [
                ("engine", "L"),
                ("tmux", "L"),
                ("github/release", "M"),
                ("chat", "S"),
            ];
            view("today", plain(today))
        };
        let release = view(
            "release",
            plain([
                ("github/release", "L"),
                ("cron/next", "S"),
                ("github/built", "M"),
                ("chat", "M"),
            ]),
        );
        let waits = view(
            "waits",
            plain([("chat", "M"), ("queue/needs", "M"), ("engine", "M")]),
        );
        // One release widget among others makes no view for the release.
        assert_eq!(on(&[today()])[2], FOR_RELEASE);
        // The next one's then, and else what anybody could make.
        assert_eq!(on(&[today(), release.clone()])[2], FOR_ME);
        assert_eq!(on(&[today(), release.clone(), waits.clone()])[2], MAKE);
        // The open one counts: it has the release as its third.
        let open = view(
            "open",
            plain([
                ("github/stopped", "L"),
                ("github/agents", "L"),
                ("github/release", "M"),
                ("chat", "S"),
            ]),
        );
        assert_eq!(on(std::slice::from_ref(&open))[2], FOR_ME);
        // Half is not most.
        let half = view("half", plain([("github/release", "L"), ("engine", "L")]));
        assert_eq!(on(&[today(), half])[2], FOR_RELEASE);

        // One that passes will be gone, unless it is the one in sight.
        let passes = |view: View| View {
            temp: serde_json::from_value(json!({ "device": "phone", "until": 9 })).unwrap(),
            ..view
        };
        assert_eq!(on(&[today(), passes(release)])[2], FOR_RELEASE);
        assert_eq!(on(&[passes(open)])[2], FOR_ME);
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
        let anywhere = [ANYWHERE[0], ANYWHERE[1], MAKE];
        assert_eq!(texts(nothing), anywhere);
        assert_eq!(texts(json!([])), anywhere);
        assert_eq!(on(&[]), anywhere);
        // Not twice.
        let any = |kind| widget(kind, json!({ "queue": "any" }));
        let queues = texts(json!([any("queue/live"), any("queue/wait")]));
        assert_eq!(queues[..2], ["Is any queue behind, and why?", ANYWHERE[0]]);
        let chat = texts(json!([widget("chat", json!({}))]));
        assert_eq!(chat[..2], ANYWHERE);
        // A name is one line, whatever it is.
        let long = json!([widget("state/live", json!({ "scope": "a\nb ".repeat(40) }))]);
        assert!(texts(long)[0].starts_with("What changed in a b a b"));
    }

    #[test]
    fn every_line_of_the_table_is_a_question_or_makes_a_view() {
        let own = TABLE.built_in.iter().map(|widget| widget.kind.as_str());
        let all = || own.clone().chain(TABLE.declared.keys().map(String::as_str));
        for kind in all() {
            let Known { ideas, make, .. } = known(kind).unwrap();
            for idea in ideas {
                assert!(idea.ends_with('?') && idea.len() <= 80, "{kind}: {idea}");
            }
            // The last needs nothing.
            assert!(
                ideas.last().is_none_or(|idea| !idea.contains('{')) || kind == "state/live",
                "{kind}"
            );
            let Some(make) = make else { continue };
            assert!(
                make.starts_with("Make a view ") && make.len() <= 60,
                "{kind}"
            );
            // What wants a view asks something, and those that want the same one
            // answer the same question.
            let asks = |kind: &str| known(kind).unwrap().asks.first();
            let same = |other: &&str| known(other).unwrap().make == Some(make);
            assert!(!ideas.is_empty() && asks(kind).is_some(), "{kind}");
            assert!(
                all().filter(same).all(|other| asks(other) == asks(kind)),
                "{kind}"
            );
        }
    }
}
