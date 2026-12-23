//! `fixtures/`: each message of the contract, read and written as it is. The
//! facade tests against the same files.

use std::collections::BTreeSet;
use std::path::Path;

use iii_harness_accounts::wire::{
    AccountState, ChangedEvent, DescribeResponse, ListResponse, OwnerEvent, Refusal, Retry,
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
    check(&["request_input"], same::<SignInInputRequest>);
    let there: BTreeSet<String> = std::fs::read_dir(folder())
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(checked, there);
}

#[test]
fn a_value_has_a_name_the_traces_mask() {
    let request: SignInInputRequest = read("request_input");
    assert_eq!(request.secret_value, "demo-code");
    let mut unmasked = fixture("request_input");
    unmasked["value"] = unmasked["secret_value"].take();
    assert!(serde_json::from_value::<SignInInputRequest>(unmasked).is_err());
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

/// `name` as a later version might say it: more in every object of it.
fn later(name: &str) -> Value {
    fn more(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                fields.values_mut().for_each(more);
                fields.insert("later".into(), json!({"added": [1]}));
            }
            Value::Array(items) => items.iter_mut().for_each(more),
            _ => {}
        }
    }
    let mut value = fixture(name);
    more(&mut value);
    value
}

#[test]
fn what_a_later_peer_adds_is_no_reason_not_to_hear_it() {
    fn read<T: DeserializeOwned + Serialize>(name: &str) {
        let read = serde_json::from_value::<T>(later(name));
        assert!(read.is_ok(), "{name}: {}", read.err().unwrap());
    }
    read::<DescribeResponse>("describe");
    read::<ListResponse>("list_codex");
    read::<ListResponse>("list_antigravity");
    read::<UsageReadResponse>("usage_read");
    read::<SignIn>("sign_in_waiting_device");
    read::<SignIn>("sign_in_done");
    read::<SignIn>("sign_in_failed");
    read::<Refusal>("error_shape_unavailable");
    // News only means "read it again": one that isn't heard is a list that
    // stays old.
    for name in ["event_sign_in", "event_usage"] {
        let event: OwnerEvent = serde_json::from_value(later(name)).unwrap();
        assert_eq!(serde_json::to_value(event).unwrap(), fixture(name));
    }
    let changed = json!({"revision": 1, "harness": "codex", "change": "accounts", "later": 1});
    assert!(serde_json::from_value::<ChangedEvent>(changed).is_ok());
}

#[test]
fn an_event_has_no_room_for_a_link_or_a_code() {
    let mut event = fixture("event_sign_in");
    event["url"] = json!("https://a.example");
    // Whoever passes it on leaves that out.
    let event: OwnerEvent = serde_json::from_value(event).unwrap();
    assert_eq!(
        serde_json::to_value(event).unwrap(),
        fixture("event_sign_in")
    );
}

#[test]
fn what_people_read_from() {
    let family = read::<ListResponse>("list_codex").harnesses.remove(0);
    assert_eq!(family.accounts[1].state, AccountState::AtLimit);
    assert_eq!(family.sign_ins[0].state, SignInState::Waiting);
}
