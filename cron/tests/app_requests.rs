//! What the iii app sends is what this worker takes. The requests in
//! `fixtures/app-requests.json` are the ones the app's tests see it send
//! (`native-ui/test/agents.test.ts`); here they go through the worker's own
//! parser and checks, as `create` and `update` read them.

use chrono::Utc;
use iii_cron::definition::Definition;
use iii_cron::manage::{create_request, update_request};
use serde_json::{Value, json};

const ID: &str = "0123456789abcdef0123456789abcdef";

fn requests() -> Value {
    serde_json::from_str(include_str!("fixtures/app-requests.json")).expect("the fixture")
}

fn made(create: &Value) -> Definition {
    let request = create_request(create.clone()).unwrap_or_else(|e| panic!("{e}: {create}"));
    let (wanted, by) = request.wanted(None, || None).unwrap();
    Definition::new(ID.to_string(), wanted, by, Utc::now())
        .unwrap_or_else(|refusal| panic!("{}: {}: {create}", refusal.code, refusal.message))
}

#[test]
fn the_worker_takes_what_the_app_creates() {
    let requests = requests();
    for name in ["create_agent", "create_function"] {
        made(&requests[name]);
    }
}

#[test]
fn the_worker_takes_what_the_app_changes() {
    let requests = requests();
    let before = made(&requests["create_agent"]);
    let mut update = requests["update_agent"].clone();
    update["id"] = json!(ID);
    let request = update_request(update.clone()).unwrap_or_else(|e| panic!("{e}: {update}"));
    before
        .changed(request.wanted(None).unwrap(), 0, Utc::now())
        .unwrap_or_else(|refusal| panic!("{}: {}: {update}", refusal.code, refusal.message));
}

#[test]
fn what_the_app_must_not_send_is_refused_here_too() {
    let mut without = requests()["create_agent"].clone();
    without["target"]["agent"]
        .as_object_mut()
        .unwrap()
        .remove("profile");
    let request = create_request(without).unwrap();
    let (wanted, by) = request.wanted(None, || None).unwrap();
    let refused = Definition::new(ID.to_string(), wanted, by, Utc::now()).unwrap_err();
    assert_eq!(refused.code, "INVALID_TARGET");
}
