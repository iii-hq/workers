//! What holds for any board and any ops: thousands of them, the same at every
//! run.

use std::collections::BTreeSet;

use iii_home::kinds::Kinds;
use iii_home::model::{Board, By, Who};
use iii_home::reduce::{
    MAX_ALL_TEMP, MAX_BYTES, MAX_ITEMS, MAX_NAME, MAX_TEMP, MAX_VIEWS, Putting, RESERVED, Reduced,
    Refused, reduce,
};
use iii_home::refusal::LAST_VIEW;
use serde_json::{Map, Value, json};

const CALLS: usize = 3_000;
/// Calls on one board, before the next starts empty.
const ON_ONE: usize = 150;
const NOW: u64 = 1_800_000_000_000;
const HOUR: u64 = 60 * 60 * 1000;

/// splitmix64.
struct Chance(u64);

impl Chance {
    fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        usize::try_from((z ^ (z >> 31)) % most as u64).unwrap()
    }

    fn one_in(&mut self, many: usize) -> bool {
        self.below(many) == 0
    }

    fn of<'a, T>(&mut self, all: &'a [T]) -> &'a T {
        &all[self.below(all.len())]
    }

    fn json(&mut self, all: &str) -> Value {
        let all: Vec<Value> = serde_json::from_str(all).unwrap();
        self.of(&all).clone()
    }
}

/// Each op, how often it comes, and what it needs and can have.
const OPS: [(&str, usize, &str, &str); 9] = [
    ("add", 6, "view kind", "size params id place"),
    ("remove", 2, "view id", ""),
    ("move", 3, "view id", "to_view place"),
    ("resize", 2, "view id size", ""),
    ("params", 3, "view id params", "merge"),
    (
        "add_view",
        6,
        "name",
        "id items copy on opens temp temp place",
    ),
    ("set_view", 4, "view", "name on opens temp"),
    ("remove_view", 1, "view", ""),
    ("move_view", 2, "view", "place"),
];

/// What a key of an op is, right more often than wrong.
fn value(chance: &mut Chance, key: &str, op: &str, board: &Board) -> Value {
    let view = board.views.get(chance.below(board.views.len().max(1)));
    let view = view.filter(|_| !chance.one_in(20));
    let item = |chance: &mut Chance| {
        let items = board.views.iter().flat_map(|view| &view.items);
        let ids: Vec<_> = items.map(|item| item.id.clone()).collect();
        (!ids.is_empty()).then(|| chance.of(&ids).clone())
    };
    let views = ["view", "to_view", "copy"].contains(&key) || op == "move_view";
    match key {
        "view" | "to_view" | "copy" | "before" | "after" if views || op == "add_view" => {
            let view = view.map(|view| match chance.one_in(2) {
                true => view.id.clone(),
                false => view.name.to_uppercase(),
            });
            json!(view.unwrap_or("Nowhere".to_string()))
        }
        "id" if op == "add_view" => chance.json(r#"["v1", "v2", "v3", "v4", " v5", ""]"#),
        "id" if op == "add" || op == "items" => chance.json(r#"["w1", "w2", "w3", "chat", ""]"#),
        "id" | "before" | "after" => json!(item(chance).unwrap_or("nobody".to_string())),
        "at" => match chance.one_in(2) {
            true => json!(chance.below(12)),
            false => chance.json("[0, 1, 2.0, 1.5, -1, null, 18446744073709551615]"),
        },
        "kind" => chance.json(
            r#"["chat", "tmux", "folders", "agents", "acme/orders", "acme/orders", "acme/jobs", "é/ü", "later", ""]"#,
        ),
        "size" => chance.json(r#"["S", "M", "L", "XL", "XXL", "", null]"#),
        "params" => match chance.one_in(50) {
            true => json!({ "long": "é".repeat(chance.below(5_000)) }),
            false => chance.json(
                r#"[{}, {"a": 1}, {"a": null, "b": [1, {"c": 0.1}]}, {"b": "two"}, null, 5]"#,
            ),
        },
        "merge" => chance.json("[true, true, false, null]"),
        "name" => chance.json(
            r#"["Today", "today", "Work", "Work 2", " Leo ", "İstanbul", "i̇stanbul", "🙂", "Forty characters are the most there are.", "Forty-one characters are more than it is.", "Tab\there", ""]"#,
        ),
        "on" => chance.json(
            r#"[["phone"], ["computer", "phone"], ["watch"], ["a", "b", "c", "d", "e", "f", "g", "h", "i"], [], null]"#,
        ),
        "opens" => chance.json(
            r#"[{"from": "08:00", "to": "10:30"}, {"from": "22:00", "to": "06:00"}, {"from": "8", "to": "9"}, null]"#,
        ),
        "temp" if op == "set_view" => json!(!chance.one_in(4)).as_bool().map_or(json!(null), |no| json!(!no)),
        "temp" => {
            let until = NOW + chance.below(60) as u64 * HOUR;
            let own = json!({ "device": format!("d{}", chance.below(12)), "until": until });
            match chance.below(6) {
                0 => json!(true),
                1 => json!(false),
                2 => json!({ "device": "d".repeat(65) }),
                _ => own,
            }
        }
        "items" => {
            let items = (0..chance.below(5)).map(|_| {
                object(chance, "items", "kind", "size params id", board)
            });
            Value::Array(items.collect())
        }
        _ => unreachable!("{key}"),
    }
}

/// An op or a widget that has the keys of `needs` and some of `can`, and now
/// and then one that it does not take.
fn object(chance: &mut Chance, op: &str, needs: &str, can: &str, board: &Board) -> Value {
    let mut made = Map::new();
    let mut some: Vec<&str> = needs.split_whitespace().collect();
    some.extend(can.split_whitespace().filter(|_| chance.one_in(3)));
    for key in some {
        let key = match key {
            "place" => *chance.of(&["at", "before", "after"]),
            key => key,
        };
        made.insert(key.into(), value(chance, key, op, board));
    }
    if chance.one_in(12) {
        let key = match chance.one_in(3) {
            true => "later",
            false => chance.of(&RESERVED),
        };
        let odd = match chance.one_in(20) {
            true => json!("x".repeat(chance.below(12_000))),
            false => chance.json(r#"[null, 1, 1.5, "zz", true, [1, 2], {"q": 1}]"#),
        };
        made.insert(key.into(), odd);
    }
    Value::Object(made)
}

fn op(chance: &mut Chance, board: &Board) -> Value {
    let all: usize = OPS.iter().map(|(_, often, ..)| often).sum();
    let mut nth = chance.below(all);
    let (name, _, needs, can) = OPS
        .iter()
        .find(|(_, often, ..)| {
            let is = nth < *often;
            nth = nth.saturating_sub(*often);
            is
        })
        .unwrap();
    let mut op = object(chance, name, needs, can, board);
    op["op"] = json!(name);
    // A widget and the view it is in, but for one in five.
    let views = board.views.iter().filter(|view| !view.items.is_empty());
    let views: Vec<_> = views.collect();
    if needs.starts_with("view id") && !views.is_empty() && !chance.one_in(5) {
        let view = chance.of(&views);
        op["view"] = json!(view.id);
        op["id"] = json!(chance.of(&view.items).id);
    }
    op
}

struct Call<'a> {
    strict: bool,
    undo: bool,
    now: u64,
    device: Option<&'a str>,
}

impl Call<'_> {
    fn on(&self, board: &Board, ops: &[Value], ids: &mut u64) -> Result<Reduced, Refused> {
        let how = Putting {
            strict: self.strict,
            undo: self.undo,
            now: self.now,
            by: &By {
                kind: Who::Person,
                device: None,
                session_id: None,
                harness: None,
            },
            device: self.device,
            kinds: &Kinds::default(),
            new_id: &mut || {
                *ids += 1;
                format!("g{ids:07}")
            },
        };
        reduce(board, ops, how)
    }
}

/// What every board is.
fn whole(board: &Board) {
    assert_eq!(
        serde_json::from_value::<Board>(json!(board)).unwrap(),
        *board,
        "what is stored is what there is"
    );
    let own = |ids: Vec<&str>| {
        let all = ids.len();
        assert_eq!(ids.into_iter().collect::<BTreeSet<_>>().len(), all);
    };
    let extras = |extra: &Map<String, Value>| {
        assert!(!extra.keys().any(|key| RESERVED.contains(&key.as_str())));
        assert!(!extra.values().any(Value::is_null));
        json!(extra).to_string().len()
    };
    let views = &board.views;
    own(views.iter().map(|view| view.id.as_str()).collect());
    let names: Vec<_> = views.iter().map(|view| view.name.to_lowercase()).collect();
    own(names.iter().map(String::as_str).collect());
    let temps: Vec<_> = views.iter().filter_map(|view| view.temp.as_ref()).collect();
    assert!(views.len() - temps.len() <= MAX_VIEWS && temps.len() <= MAX_ALL_TEMP);
    for view in views {
        assert!((1..=MAX_NAME).contains(&view.name.chars().count()));
        assert!(view.items.len() <= MAX_ITEMS);
        assert!(extras(&view.extra) <= MAX_BYTES);
        own(view.items.iter().map(|item| item.id.as_str()).collect());
        for item in &view.items {
            let params = item.params.as_ref();
            let params = params.map_or(0, |params| json!(params).to_string().len());
            // An empty object counts for nothing, and is two characters.
            assert!(params + extras(&item.extra) <= MAX_BYTES + 2);
            assert!(item.kind.contains('/') || item.id == item.kind);
        }
        if let Some(temp) = &view.temp {
            let own = temps.iter().filter(|own| own.device == temp.device);
            assert!(own.count() <= MAX_TEMP);
            assert!(temp.device.chars().count() <= 64);
        }
    }
}

/// A board as it was, but for when its views last changed.
fn undated(board: &Board) -> Board {
    let mut board = board.clone();
    for view in &mut board.views {
        view.updated_at = 0;
    }
    board
}

/// How many are temporary, or are not.
fn count(board: &Board, temp: bool) -> usize {
    let views = board.views.iter();
    views.filter(|view| view.temp.is_some() == temp).count()
}

#[test]
fn whatever_is_done_can_be_done_again_and_taken_back() {
    let mut chance = Chance(20_261_226);
    let mut board = Board::default();
    let mut most = [0; 3];
    let (mut ids, mut done, mut lasts) = (0, 0, 0);
    for nth in 0..CALLS {
        if nth % ON_ONE == 0 {
            board = Board::default();
        }
        let mut ops: Vec<_> = (0..=chance.below(6))
            .map(|_| op(&mut chance, &board))
            .collect();
        // More of each than there can be.
        if chance.one_in(60) {
            let view = value(&mut chance, "view", "add", &board);
            for nth in 0..=MAX_ITEMS {
                ops.push(json!({ "op": "add", "view": view, "kind": "acme/orders" }));
                if nth <= MAX_VIEWS {
                    let temp = json!({ "device": format!("t{nth}") });
                    ops.push(json!({ "op": "add_view", "name": "Night" }));
                    ops.push(json!({ "op": "add_view", "name": "Why", "temp": temp }));
                }
            }
        }
        let device = format!("d{}", chance.below(12));
        let call = Call {
            strict: chance.one_in(3),
            undo: false,
            // The clock goes on, and back now and then.
            now: NOW + chance.below(48) as u64 * HOUR,
            device: (!chance.one_in(4)).then_some(&device),
        };
        let said = || format!("call {nth}: {} on {}", json!(ops), json!(board));
        let first = ids;
        let Ok(made) = call.on(&board, &ops, &mut ids) else {
            assert!(call.strict, "{}", said());
            continue;
        };
        whole(&made.board);
        done += made.ops.len();

        let lenient = Call {
            strict: false,
            ..call
        };
        if call.strict {
            let same = lenient.on(&board, &ops, &mut { first }).unwrap();
            assert_eq!(same, made, "{}", said());
        }
        // What was done, on the board it was done on: another device's way.
        let mut none = ids;
        let again = lenient.on(&board, &made.ops, &mut none).unwrap();
        assert_eq!(again.skipped, [], "{}", said());
        assert_eq!((&again.board, &again.ops), (&made.board, &made.ops));
        assert_eq!(none, ids, "it gives no ids: {}", said());

        // Back, and there again. A temporary view whose time is over gets
        // another day, so this is an undo said before any is.
        let undo = Call {
            undo: true,
            now: NOW - HOUR,
            device: None,
            strict: false,
        };
        let back = undo.on(&made.board, &made.undo, &mut none).unwrap();
        whole(&back.board);
        let last = |skipped: &Refused| skipped.why.code == LAST_VIEW;
        if back.skipped.iter().any(last) {
            // Home had no view that stays, and keeps the one it got.
            assert_eq!(count(&board, false), 0, "{}", said());
            lasts += 1;
        } else {
            assert_eq!(back.skipped, [], "{}", said());
            assert_eq!(undated(&back.board), undated(&board), "{}", said());
            let there = undo.on(&back.board, &back.undo, &mut none).unwrap();
            assert_eq!(there.skipped, [], "{}", said());
            assert_eq!(undated(&there.board), undated(&made.board), "{}", said());
        }
        let temps = count(&made.board, true);
        let items = made.board.views.iter().map(|view| view.items.len());
        let sizes = [
            made.board.views.len() - temps,
            temps,
            items.max().unwrap_or(0),
        ];
        for (most, size) in most.iter_mut().zip(sizes) {
            *most = size.max(*most);
        }
        board = made.board;
    }
    // The calls do what they say, and get to where the limits are.
    assert!(done > CALLS && lasts > 0, "{done} ops, {lasts} last views");
    assert_eq!(most, [MAX_VIEWS, MAX_ALL_TEMP, MAX_ITEMS]);
}
