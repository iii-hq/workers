//! What a person calls each function, in the iii app and in the registry: the
//! `title` of its metadata. Its description is for agents.

use serde_json::{Value, json};

use crate::dashboard::functions::{
    APPLY_FN, GET_FN, HERE_FN, IMPORT_FN, LOOK_FN, ON_CHANGED_FN, ON_SHOW_FN, SHOW_FN, UNDO_FN,
    WIDGETS_FN,
};
use crate::dashboard::{chat, context};
use crate::{open, sidebar};

const TITLES: [(&str, &str); 27] = [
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
    (open::OPEN_FN, "Ask the iii app to open something"),
    (open::HERE_FN, "Say which device has the app in front"),
    (open::ON_OPEN_FN, "The iii app was asked to open something"),
    (sidebar::GET_FN, "Read the side bar"),
    (sidebar::APPLY_FN, "Change the side bar"),
    (sidebar::UNDO_FN, "Undo a change of the side bar"),
    (sidebar::IMPORT_FN, "Bring a device's side bar here"),
    (sidebar::ON_CHANGED_FN, "The side bar changed"),
];

/// Those whose `session_id` is the caller's own conversation. Who runs an agent
/// with a shell of its own reads this, and `iii call` then sends it by itself.
const OF_THE_CALLER: [&str; 6] = [
    APPLY_FN,
    UNDO_FN,
    SHOW_FN,
    open::OPEN_FN,
    sidebar::APPLY_FN,
    sidebar::UNDO_FN,
];

/// The metadata `function_id` registers with. `tests/titles.rs` fails for one
/// that has no title here.
pub fn metadata(function_id: &str) -> Value {
    let title = TITLES.iter().find(|(id, _)| *id == function_id);
    let mut metadata = title.map_or_else(|| json!({}), |(_, title)| json!({ "title": title }));
    if OF_THE_CALLER.contains(&function_id) {
        metadata["caller_session_field"] = json!("session_id");
    }
    metadata
}
