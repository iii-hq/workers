//! `fixtures/`: each message of the contract, read and written as it is. The
//! facade tests against the same files.

use std::collections::BTreeSet;
use std::path::Path;

use iii_harness_accounts::wire::{
    AccountState, DescribeResponse, ListRequest, ListResponse, OwnerEvent, Refusal, Retry,
    RetryHint, SignIn, SignInInputRequest, SignInStartRequest, SignInState, SignInStatusRequest,
    UsageReadResponse,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

fn folder() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

fn fixture(name: &str) -> Value {
    let file = folder().join(format!("{name}.json"));
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

fn read<T: DeserializeOwned>(name: &str) -> T {
    serde_json::from_value(fixture(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

/// Read as `T` and written again, with nothing lost or added.
fn same<T: DeserializeOwned + Serialize>(name: &str) {
    let written = serde_json::to_value(read::<T>(name)).unwrap();
    assert_eq!(written, fixture(name), "{name}");
}

#[test]
fn every_message_is_read_and_written_as_it_is() {
    let mut checked = BTreeSet::new();
    let mut check = |names: &[&str], same: fn(&str)| {
        for name in names {
            same(name);
            checked.insert(format!("{name}.json"));
        }
    };
    check(&["describe"], same::<DescribeResponse>);
    check(&["list_codex", "list_antigravity"], same::<ListResponse>);
    check(&["usage_read"], same::<UsageReadResponse>);
    check(
        &[
            "sign_in_starting",
            "sign_in_waiting_device",
            "sign_in_waiting_paste",
            "sign_in_checking",
            "sign_in_done",
            "sign_in_failed",
            "sign_in_expired",
            "sign_in_cancelled",
        ],
        same::<SignIn>,
    );
    check(&["event_sign_in", "event_usage"], same::<OwnerEvent>);
    check(
        &[
            "error_invalid_code",
            "error_shape_unavailable",
            "error_busy",
        ],
        same::<Refusal>,
    );
    check(
        &["request_start_new", "request_start_again"],
        same::<SignInStartRequest>,
    );
    check(&["request_status"], same::<SignInStatusRequest>);
    checked.insert("request_input.json".into());
    let there: BTreeSet<String> = std::fs::read_dir(folder())
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(checked, there);
}

#[test]
fn a_value_is_written_under_a_name_the_traces_mask() {
    let request: SignInInputRequest = read("request_input");
    assert_eq!(request.value, "demo-code");
    let written = serde_json::to_value(&request).unwrap();
    assert_eq!(written["secret_value"], "demo-code");
    assert!(written.get("value").is_none());
    let again: SignInInputRequest = serde_json::from_value(written).unwrap();
    assert_eq!(again.value, "demo-code");
    // What clients are told is still the contract's name.
    let schema = serde_json::to_value(schemars::schema_for!(SignInInputRequest)).unwrap();
    assert!(schema["properties"].get("value").is_some(), "{schema}");
    assert!(
        schema["properties"].get("secret_value").is_none(),
        "{schema}"
    );
}

#[test]
fn an_error_is_read_out_of_the_sdks_words() {
    let refusal: Refusal = read("error_invalid_code");
    assert_eq!(refusal.retry, Some(Retry::How(RetryHint::Input)));
    let wrapped = format!("invocation_failed: handler error: {refusal}");
    assert_eq!(Refusal::read(&wrapped), Some(refusal));
    assert_eq!(Refusal::read("no object"), None);
    assert_eq!(Refusal::read("} {"), None);
}

#[test]
fn an_event_has_no_room_for_a_link_or_a_code() {
    let mut event = fixture("event_sign_in");
    event["url"] = json!("https://a.example");
    assert!(serde_json::from_value::<OwnerEvent>(event).is_err());
}

#[test]
fn what_people_read_from() {
    let family = read::<ListResponse>("list_codex").harnesses.remove(0);
    assert_eq!(family.accounts[1].state, AccountState::AtLimit);
    assert_eq!(family.sign_ins[0].state, SignInState::Waiting);
    let of_family: ListRequest = serde_json::from_value(json!({ "family": "codex" })).unwrap();
    assert_eq!(of_family.harness.as_deref(), Some("codex"));
}
