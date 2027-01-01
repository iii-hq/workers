//! Who an issue is assigned to, over the real `github` binary and a fake `gh`
//! that sends the whole list when it is told to add one, as the real one does.

#![cfg(unix)]

use serde_json::{Value, json};

#[path = "support/day.rs"]
mod day;
use day::{Day, on};

const EDIT: &str = "github::issue::edit";

fn logins(item: &Value) -> Vec<&str> {
    let all = item["card"]["assignees"].as_array().unwrap().iter();
    all.map(|p| p["login"].as_str().unwrap()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whom_somebody_assigned_meanwhile_stays() {
    let day = Day::new().await;
    assert_eq!(logins(&day.item(478).await), ["ana"]);
    day.change(478, json!({ "meanwhile": ["mira"] }));
    let more =
        json!({ "add_assignees": ["leo"], "remove_assignees": ["@me"], "milestone": "January" });
    let done = day.call(EDIT, on(478, more)).await;
    assert!(done["output"].as_str().unwrap().ends_with("/issues/478"));
    let item = day.item(478).await;
    assert_eq!(logins(&item), ["mira", "leo"]);
    assert_eq!(item["milestone"]["title"], "January");
    assert_eq!(
        day.runs("--add-assignee") + day.runs("--remove-assignee"),
        0
    );

    // People alone need no `gh issue edit`.
    let edits = day.runs("edit");
    let back = json!({ "add_assignees": ["@me"] });
    let done = day.call(EDIT, on(478, back)).await;
    assert!(done["output"].as_str().unwrap().ends_with("/issues/478"));
    assert_eq!(day.runs("edit"), edits);
    assert_eq!(logins(&day.item(478).await), ["mira", "leo", "ana"]);

    // Only gh knows who this is, and this one doesn't.
    let copilot = json!({ "add_assignees": ["@copilot"] });
    let (_, words) = day.refused(EDIT, on(478, copilot)).await;
    assert!(words.contains("'@copilot' not found"), "{words}");
}

/// Nobody who was not reached is told to be done.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_became_of_each_name_is_said() {
    let day = Day::new().await;
    let edit = |more: Value| day.refused(EDIT, on(478, more));
    day.change(478, json!({ "assignees": ["ana", "mira"] }));
    let (code, words) =
        edit(json!({ "add_assignees": ["zoe"], "remove_assignees": ["mira"] })).await;
    assert_eq!(code, "not_assigned");
    assert!(
        words.starts_with("GitHub did not assign zoe:") && words.ends_with("Nobody was taken off."),
        "{words}"
    );
    assert!(!words.contains("are assigned"), "{words}");
    assert_eq!(logins(&day.item(478).await), ["ana", "mira"]);

    let (_, words) = edit(json!({ "add_assignees": ["leo", "zoe"] })).await;
    assert!(
        words.ends_with("The others to assign are assigned."),
        "{words}"
    );
    assert_eq!(logins(&day.item(478).await), ["ana", "mira", "leo"]);

    // GitHub says nothing about whom it did not take off either.
    day.change(478, json!({ "stays": ["mira"] }));
    let (code, words) = edit(json!({ "remove_assignees": ["mira", "leo"] })).await;
    assert_eq!(code, "not_assigned");
    assert!(
        words.starts_with("GitHub did not take off mira:"),
        "{words}"
    );
    assert_eq!(logins(&day.item(478).await), ["ana", "mira"]);

    let half =
        json!({ "title": "Sold twice", "add_assignees": ["leo"], "remove_assignees": ["mira"] });
    let (code, words) = edit(half).await;
    assert_eq!(code, "half_done");
    assert!(
        words.starts_with("acme/shop#478 is changed, and leo assigned."),
        "{words}"
    );
    let item = day.item(478).await;
    assert_eq!(item["card"]["title"], "Sold twice");
    assert_eq!(logins(&item), ["ana", "mira", "leo"]);

    // gh sends labels apart from the rest, and says only what failed.
    let (_, words) = edit(json!({ "add_labels": ["nope"], "milestone": "January" })).await;
    assert!(
        words.ends_with("Some of it may be done: read it first."),
        "{words}"
    );
    let (_, words) = edit(json!({ "add_labels": ["nope"] })).await;
    assert!(!words.contains("may be done"), "{words}");
}
