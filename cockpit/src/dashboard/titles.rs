//! What a person calls each function, in the iii app and in the registry: the
//! `title` of its metadata. Its description is for agents.

use serde_json::{Value, json};

use crate::dashboard::functions::{
    APPLY_FN, GET_FN, HERE_FN, IMPORT_FN, LOOK_FN, ON_CHANGED_FN, ON_SHOW_FN, SHOW_FN, UNDO_FN,
    WIDGETS_FN,
};
use crate::dashboard::{chat, context};

const TITLES: [(&str, &str); 19] = [
    (GET_FN, "Read the Dashboard"),
    (LOOK_FN, "Look at the Dashboard"),
    (WIDGETS_FN, "Find widgets for the Dashboard"),
    (APPLY_FN, "Change the Dashboard"),
    (UNDO_FN, "Undo a change of the Dashboard"),
    (SHOW_FN, "Point at something on the Dashboard"),
    (IMPORT_FN, "Bring a device's Dashboard here"),
    (HERE_FN, "Say which device shows the Dashboard"),
    (ON_CHANGED_FN, "The Dashboard changed"),
    (ON_SHOW_FN, "A widget or a view was pointed at"),
    (chat::GET_FN, "Read who runs the Dashboard's chat"),
    (chat::SET_FN, "Choose who runs the Dashboard's chat"),
    (chat::FRESH_FN, "Start a new chat on the Dashboard"),
    (chat::HARNESSES_FN, "See who can run the Dashboard's chat"),
    (chat::TALK_FN, "Talk with the Dashboard's chat"),
    (chat::ON_CHANGED_FN, "The Dashboard's chat changed"),
    (context::GET_FN, "Read what shows beside a conversation"),
    (context::SET_FN, "Choose what shows beside a conversation"),
    (
        context::ON_CHANGED_FN,
        "What shows beside a conversation changed",
    ),
];

/// The metadata `function_id` registers with. `tests/titles.rs` fails for one
/// that has no title here.
pub fn metadata(function_id: &str) -> Value {
    match TITLES.iter().find(|(id, _)| *id == function_id) {
        Some((_, title)) => json!({ "title": title }),
        None => json!({}),
    }
}
