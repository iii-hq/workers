//! What a person calls each function, in the iii app and in the registry: the
//! `title` of its metadata. Its description is for agents.

use serde_json::{Value, json};

use crate::functions::{
    CHAT_SET_FN, CLOSE_FN, LIST_FN, ON_CHANGED_FN, ON_SETTINGS_CHANGED_FN, ON_WAYS_CHANGED_FN,
    PRESENT_FN, SEND_FN, SETTINGS_GET_FN, SETTINGS_QUESTIONS_FN, SETTINGS_SET_FN, SHOWN_FN,
    WAYS_LIST_FN, WAYS_QUIET_FN, WAYS_SET_FN, WAYS_TEST_FN, WITHDRAW_FN,
};

const TITLES: [(&str, &str); 17] = [
    (SEND_FN, "Send you a notification"),
    (WITHDRAW_FN, "Take a notification back"),
    (LIST_FN, "Read open notifications"),
    (SETTINGS_GET_FN, "Read notification settings"),
    (SETTINGS_SET_FN, "Change notification settings"),
    (SETTINGS_QUESTIONS_FN, "Silence a chat's questions too"),
    (CHAT_SET_FN, "Switch a chat's notifications"),
    (PRESENT_FN, "Say that a device is there"),
    (SHOWN_FN, "Say that a notification was shown"),
    (CLOSE_FN, "Close a notification"),
    (WAYS_LIST_FN, "Read the ways to reach you"),
    (WAYS_SET_FN, "Switch a way to reach you"),
    (WAYS_QUIET_FN, "Set quiet hours"),
    (WAYS_TEST_FN, "Send a test to your way"),
    (ON_WAYS_CHANGED_FN, "The way to reach you changed"),
    (ON_CHANGED_FN, "A notification changed"),
    (ON_SETTINGS_CHANGED_FN, "Notification settings changed"),
];

/// The metadata `function_id` registers with. `tests/titles.rs` fails for one
/// that has no title here.
pub fn metadata(function_id: &str) -> Value {
    match TITLES.iter().find(|(id, _)| *id == function_id) {
        Some((_, title)) => json!({ "title": title }),
        None => json!({}),
    }
}
