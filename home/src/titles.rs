//! What a person calls each function, in the iii app and in the registry: the
//! `title` of its metadata. Its description is for agents.

use serde_json::{Value, json};

use crate::functions::{
    APPLY_FN, GET_FN, HERE_FN, IMPORT_FN, LOOK_FN, ON_CHANGED_FN, ON_SHOW_FN, SHOW_FN, UNDO_FN,
    WIDGETS_FN,
};

const TITLES: [(&str, &str); 10] = [
    (GET_FN, "Read Home"),
    (LOOK_FN, "Look at Home"),
    (WIDGETS_FN, "Find widgets for Home"),
    (APPLY_FN, "Change Home"),
    (UNDO_FN, "Undo a change of Home"),
    (SHOW_FN, "Point at something on Home"),
    (IMPORT_FN, "Bring a device's Home here"),
    (HERE_FN, "Say which device shows Home"),
    (ON_CHANGED_FN, "Home changed"),
    (ON_SHOW_FN, "Something on Home was pointed at"),
];

/// The metadata `function_id` registers with. `tests/titles.rs` fails for one
/// that has no title here.
pub fn metadata(function_id: &str) -> Value {
    match TITLES.iter().find(|(id, _)| *id == function_id) {
        Some((_, title)) => json!({ "title": title }),
        None => json!({}),
    }
}
