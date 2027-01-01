//! What a page is told to fill in, and the lines of a thread. Against
//! `tests/fixtures/demo-gh.py`.

use serde_json::{Value, json};

use super::can::Of;
use super::can_tests::{day, item, opened};
use super::read::ReadResponse;
use super::read_tests::{PULL, action};
use crate::reads::demo::Day;

/// The fields that an action needs, and what goes into each.
fn of<'a>(got: &'a ReadResponse, name: &str) -> Vec<(&'a str, Option<Of>)> {
    let needs = action(got, name).needs.iter().flatten();
    needs.map(|need| (need.field.as_str(), need.of)).collect()
}

/// A page fills in what it knows no field of: each says what goes there.
#[tokio::test]
async fn what_is_no_text_says_so() {
    let day = Day::new().await;
    let got = opened(&day, PULL).await;
    let of = |name: &str| of(&got, name);
    assert_eq!(
        of("review"),
        [("event", None), ("comments", Some(Of::LineComments))]
    );
    assert_eq!(of("approve")[1], ("comments", Some(Of::LineComments)));
    assert_eq!(
        of("milestone"),
        [
            ("milestone", Some(Of::Milestone)),
            ("remove_milestone", Some(Of::Boolean))
        ]
    );
    assert_eq!(of("react")[1], ("on", Some(Of::Boolean)));
    for (name, wants) in [
        ("labels", Of::Labels),
        ("reviewers", Of::People),
        ("assignees", Of::People),
    ] {
        assert!(of(name).iter().all(|(_, of)| *of == Some(wants)), "{name}");
    }
    // Comments on lines need no other word; asking for changes does.
    let choices = action(&got, "review").choices.iter().flatten();
    let words: Vec<bool> = choices
        .map(|choice| choice.needs.as_ref().unwrap()[0].required)
        .collect();
    assert_eq!(words, [false, true]);
}

/// Of a thread there are the lines it is on, or the ones it was written on.
#[tokio::test]
async fn a_thread_says_which_lines_it_is_on() {
    let day = day(|state| {
        let threads = item(state, 482)["threads"].as_array_mut().unwrap();
        let first = threads[0].clone();
        let with = |more: Value| {
            let mut thread = first.clone();
            thread.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            thread
        };
        *threads = vec![
            with(json!({ "line": 46, "startLine": 44 })),
            with(json!({ "line": 46, "startLine": 40, "startDiffSide": "LEFT" })),
            with(json!({ "line": 9, "diffSide": "LEFT" })),
            with(json!({ "line": null, "isOutdated": true, "originalLine": 30, "originalStartLine": 28, "startDiffSide": "RIGHT" })),
            with(json!({ "line": 1, "originalLine": 1, "subjectType": "FILE" })),
        ];
    })
    .await;
    let got = opened(&day, PULL).await;
    let on = got.talk.iter().filter_map(|t| t.on.as_ref());
    let on: Vec<Value> = on
        .map(|on| {
            let mut on = serde_json::to_value(on).unwrap();
            let own = on.as_object_mut().unwrap();
            assert_eq!(own.remove("path"), Some(json!("inventory/src/sync.ts")));
            assert!(own.remove("head_sha").is_some());
            assert_eq!(own.remove("version"), Some(json!("main")));
            on
        })
        .collect();
    assert_eq!(
        on,
        [
            json!({ "new_line": 46, "start_new_line": 44 }),
            json!({ "new_line": 46, "start_old_line": 40 }),
            json!({ "old_line": 9 }),
            json!({ "new_line": 30, "start_new_line": 28, "outdated": true }),
            json!({}),
        ]
    );
}
