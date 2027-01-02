use device_contract::FUNCTIONS;
use serde_json::{Value, json};

#[test]
fn only_refusals_of_this_function_are_read() {
    let cases: Value = serde_json::from_str(include_str!("../fixtures/cases.json")).unwrap();
    for case in cases["wire_errors"].as_array().unwrap() {
        let id = case["function_id"].as_str().unwrap();
        let function = FUNCTIONS.iter().find(|f| f.id == id).unwrap();
        let wire = &case["wire"];
        let read = function.read_refusal(
            wire["code"].as_str().unwrap(),
            wire["message"].as_str().unwrap(),
        );
        assert_eq!(json!(read), case["read"], "{}", case["name"]);
    }
}
