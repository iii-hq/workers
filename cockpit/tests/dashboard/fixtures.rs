//! The cases the iii app's devices run too: `tests/dashboard/fixtures/ops.json` of the
//! reducer, `sync.json` of what a device does with what it hears. After a
//! change of the rules or a new case, `HOME_FIXTURES=write cargo test --test
//! fixtures` writes what the code does into each `result`: read the difference
//! before keeping it.

use std::path::{Path, PathBuf};

use crate::common::device::{Change, Device, Heard};
use cockpit::dashboard::kinds::{Kinds, Shape};
use cockpit::dashboard::model::{Board, By};
use cockpit::dashboard::reduce::{Putting, Reduced, Refused, reduce};
use serde::Deserialize;
use serde_json::{Map, Value, json};

#[derive(Deserialize, Clone)]
struct Case {
    name: String,
    board: Board,
    ops: Vec<Value>,
    strict: bool,
    /// The ops are an undo's.
    #[serde(default)]
    undo: bool,
    now: u64,
    by: By,
    /// The device a `temp: true` is for.
    #[serde(default)]
    device: Option<String>,
    /// The workers' widgets there are, beside the built-ins.
    #[serde(default)]
    kinds: Map<String, Value>,
    /// The ids `new_id` gives, in order.
    #[serde(default)]
    ids: Vec<String>,
}

fn path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/dashboard/fixtures")
        .join(name)
}

fn cases(name: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(path(name)).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn run(case: &Case) -> Result<Reduced, Refused> {
    let mut ids = case.ids.iter().cloned();
    let declared = case.kinds.iter().map(|(kind, shape)| {
        let shape: Shape = serde_json::from_value(shape.clone()).unwrap();
        (kind.clone(), shape)
    });
    reduce(
        &case.board,
        &case.ops,
        Putting {
            strict: case.strict,
            undo: case.undo,
            now: case.now,
            by: &case.by,
            device: case.device.as_deref(),
            kinds: &Kinds::with(declared),
            new_id: &mut || ids.next().expect("the case gives too few ids"),
        },
    )
}

fn result(done: &Result<Reduced, Refused>) -> Value {
    let refused = |refused: &Refused| json!({ "index": refused.index, "code": refused.why.code });
    match done {
        Ok(done) => json!({
            "board": done.board,
            "ops": done.ops,
            "undo": done.undo,
            "skipped": done.skipped.iter().map(refused).collect::<Vec<_>>(),
        }),
        Err(why) => json!({ "error": refused(why) }),
    }
}

/// A list with an element a line.
fn lines(values: &Value, indent: &str) -> String {
    let values = values.as_array().unwrap();
    let lines = values.iter().map(|value| format!("\n{indent}  {value}"));
    format!("[{}]", lines.collect::<Vec<_>>().join(","))
}

/// `value` with a view, an op or a change a line. `keys` come first.
fn spread(value: &Value, keys: &[&str], indent: &str) -> String {
    let object = value.as_object().unwrap();
    let rest = object
        .keys()
        .map(String::as_str)
        .filter(|key| !keys.contains(key));
    let keys = keys
        .iter()
        .copied()
        .filter(|key| object.contains_key(*key))
        .chain(rest);
    let inner = format!("{indent}  ");
    let fields = keys.map(|key| {
        let value = &object[key];
        let written = match key {
            "views" | "ops" | "undo" | "pending" if value.is_array() => lines(value, &inner),
            "board" | "base" | "shown" | "result" | "event" | "answer" | "input" => {
                spread(value, &["error", "v", "rev", "base", "pending"], &inner)
            }
            _ => value.to_string(),
        };
        format!("\n{inner}\"{key}\": {written}")
    });
    format!("{{{}\n{indent}}}", fields.collect::<Vec<_>>().join(","))
}

/// Runs every case of the file, and compares or writes its result.
fn check(name: &str, run: impl Fn(&Value) -> Value) {
    let mut cases = cases(name);
    let write = std::env::var("HOME_FIXTURES").is_ok_and(|how| how == "write");
    let mut wrong = Vec::new();
    for case in &mut cases {
        let got = run(case);
        if write {
            case["result"] = got;
        } else if case["result"] != got {
            let (name, want) = (&case["name"], &case["result"]);
            wrong.push(format!("{name}\n  want {want}\n  got  {got}"));
        }
    }
    if write {
        let first = [
            "name", "strict", "undo", "now", "by", "device", "kinds", "ids", "board",
        ];
        let first = [
            &first[..],
            &["base", "pending", "held", "shown", "input", "ops"],
        ]
        .concat();
        let cases = cases.iter().map(|case| spread(case, &first, ""));
        let text = format!("[{}]\n", cases.collect::<Vec<_>>().join(", "));
        std::fs::write(path(name), text).unwrap();
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_case_of_the_reducer() {
    check("ops.json", |case| {
        let case: Case = serde_json::from_value(case.clone()).unwrap();
        result(&run(&case))
    });
}

/// What a device does with an edit of its own, an event, an answer, a refusal
/// or a whole board.
#[test]
fn every_case_of_a_device() {
    check("sync.json", |case| {
        let by: By = serde_json::from_value(case["by"].clone()).unwrap();
        let mut device = Device {
            base: serde_json::from_value(case["base"].clone()).unwrap(),
            pending: serde_json::from_value(case["pending"].clone()).unwrap(),
        };
        let input = case["input"].as_object().unwrap();
        let (what, said) = input.iter().next().unwrap();
        let mut held = case["held"] == true;
        let ask = match what.as_str() {
            "edit" => {
                held = false;
                device.edit(serde_json::from_value::<Change>(said.clone()).unwrap());
                false
            }
            "event" => device.hear(&serde_json::from_value::<Heard>(said.clone()).unwrap()),
            "answer" => {
                let mut heard = said.clone();
                heard["change_id"] = said["change"]["id"].clone();
                device.hear(&serde_json::from_value(heard).unwrap())
            }
            "refused" => {
                let text = |key: &str| said[key].as_str().unwrap();
                device.refused(text("change_id"), text("code"));
                false
            }
            "got" => {
                let board = serde_json::from_value(said["board"].clone()).unwrap();
                device.board(board, said["asked_at"].as_u64().unwrap())
            }
            other => panic!("no input {other}"),
        };
        let shown = match held {
            true => case["shown"].clone(),
            false => json!(device.shown(&by, case["now"].as_u64().unwrap())),
        };
        json!({ "base": device.base, "pending": device.pending, "shown": shown, "ask": ask })
    });
}

#[test]
fn the_names_of_the_cases_are_their_own() {
    for file in ["ops.json", "sync.json"] {
        let cases = cases(file);
        let mut names: Vec<_> = cases.iter().map(|case| case["name"].to_string()).collect();
        let all = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), all);
    }
}

/// A board without the times of its views' last changes.
fn undated(mut board: Board) -> Board {
    for view in &mut board.views {
        view.updated_at = 0;
    }
    board
}

/// What the ops of a case did, put on its board again, does the same; and
/// `undo` takes it back.
#[test]
fn done_ops_repeat_and_undo() {
    for case in cases("ops.json") {
        let case: Case = serde_json::from_value(case).unwrap();
        let Ok(done) = run(&case) else { continue };
        let again = |board: &Board, ops: &[Value], undo: bool| {
            let case = Case {
                board: board.clone(),
                ops: ops.to_vec(),
                strict: false,
                undo,
                ..case.clone()
            };
            run(&case).unwrap()
        };
        let same = again(&case.board, &done.ops, case.undo);
        assert_eq!(same.skipped, [], "{}: again", case.name);
        assert_eq!(same.ops, done.ops, "{}: again", case.name);
        if !case.undo {
            assert_eq!(same.board, done.board, "{}: again", case.name);
        }
        // The Dashboard keeps one view: the first one ever does not go.
        if case.board.views.is_empty() {
            continue;
        }
        let back = again(&done.board, &done.undo, true);
        assert_eq!(back.skipped, [], "{}: back", case.name);
        assert_eq!(
            undated(back.board),
            undated(case.board.clone()),
            "{}: back",
            case.name
        );
    }
}
