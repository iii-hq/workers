//! `cockpit::dashboard::apply` says of its ops what the reducer takes.

use cockpit::dashboard::kinds::Kinds;
use cockpit::dashboard::model::{Board, By, Who};
use cockpit::dashboard::ops::Op;
use cockpit::dashboard::reduce::{Putting, reduce};
use serde_json::{Value, json};

/// The keys the reducer names when an op has one that it does not take.
fn takes(name: &str) -> Vec<String> {
    let by = By {
        kind: Who::Agent,
        device: None,
        session_id: None,
        harness: None,
    };
    let how = Putting {
        strict: true,
        undo: false,
        now: 0,
        by: &by,
        device: None,
        kinds: &Kinds::with([]),
        new_id: &mut || unreachable!(),
    };
    let ops = [json!({ "op": name, "nonsense": 1 })];
    let refused = reduce(&Board::default(), &ops, how).unwrap_err();
    let said = refused.why.message;
    let (_, keys) = said.split_once("it takes ").expect(&said);
    let keys = keys.replace(" and ", ", ");
    keys.split(", ").map(str::to_string).collect()
}

#[test]
fn each_op_has_the_keys_the_reducer_takes() {
    let schema = json!(schemars::schema_for!(Op));
    let ops = schema["oneOf"].as_array().unwrap();
    assert_eq!(ops.len(), 9);
    for op in ops {
        let name = op["properties"]["op"]["enum"][0].as_str().unwrap();
        let keys = op["properties"].as_object().unwrap().keys();
        let mut keys: Vec<_> = keys.filter(|key| *key != "op").cloned().collect();
        let mut takes = takes(name);
        keys.sort_unstable();
        takes.sort_unstable();
        assert_eq!(keys, takes, "{name}");
        assert!(op["description"].is_string() || name == "resize", "{name}");
    }
}

/// What the reducer does when strict, the schema lets through.
#[test]
fn every_op_of_the_fixtures_that_is_done_reads_by_the_schema() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("fixtures/ops.json")).unwrap();
    let done = |case: &&Value| {
        case["strict"] == true && case["undo"] != true && case["result"]["error"].is_null()
    };
    let mut read = 0;
    for case in cases.iter().filter(done) {
        for op in case["ops"].as_array().unwrap() {
            let parsed = serde_json::from_value::<Op>(op.clone());
            assert!(parsed.is_ok(), "{}: {op}: {parsed:?}", case["name"]);
            read += 1;
        }
    }
    assert!(read > 40, "{read}");
}
