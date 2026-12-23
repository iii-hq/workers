//! What a person calls each function, in the iii app and in the registry: the
//! `title` of its metadata. Its description is for agents.

use serde_json::{Value, json};

use crate::agents::AGENTS_FN;
use crate::keeper::{ON_RUN_FN, ON_SCHEDULE_CHANGED_FN};
use crate::manage::{
    CREATE_FN, DELETE_FN, GET_FN, PAUSE_FN, RESUME_FN, RUN_FN, RUNS_LIST_FN, SKIP_FN, UPDATE_FN,
};
use crate::on_tick::ON_TICK_FN;
use crate::schedules::{FIRES_FN, LIST_FN, OPTIONS_FN, PREVIEW_FN};

const TITLES: [(&str, &str); 17] = [
    (LIST_FN, "See every schedule, the next one first"),
    (GET_FN, "See one schedule in full"),
    (CREATE_FN, "Schedule a function or an agent"),
    (UPDATE_FN, "Change a saved schedule"),
    (PAUSE_FN, "Pause a saved schedule"),
    (RESUME_FN, "Resume a paused schedule"),
    (SKIP_FN, "Skip only the next run"),
    (RUN_FN, "Run a saved schedule now"),
    (DELETE_FN, "Delete a saved schedule and its history"),
    (RUNS_LIST_FN, "See what a schedule did, newest first"),
    (FIRES_FN, "See what runs between two dates"),
    (PREVIEW_FN, "See when a new schedule would run"),
    (AGENTS_FN, "List agents and models for a schedule"),
    (OPTIONS_FN, "List the schedules a widget can show"),
    (ON_TICK_FN, "A scheduled time came"),
    (ON_RUN_FN, "A run started, ended or didn't happen"),
    (
        ON_SCHEDULE_CHANGED_FN,
        "A schedule was made, changed or deleted",
    ),
];

/// The metadata `function_id` registers with. `tests/titles.rs` fails for one
/// that has no title here. The case with no title has no line of its own: a
/// line that no case can run makes a function `unknown` in interface.json.
pub fn metadata(function_id: &str) -> Value {
    let title = TITLES.iter().find(|(id, _)| *id == function_id);
    title.map_or(json!({}), |(_, title)| json!({ "title": title }))
}
