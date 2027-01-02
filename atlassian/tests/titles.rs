//! What a person calls this worker's functions, and that there are no others.
use std::sync::Arc;

use atlassian::config::Live;
use atlassian::configuration;
use atlassian::connection::{Atlassian, Places, Timing};
use atlassian::events::{Events, ON_CHANGED};
use atlassian::functions::{self, Ctx, ids};

#[tokio::test]
async fn every_public_function_has_a_title() {
    let functions = iii_function_titles::registered(async |iii| {
        let live = Arc::new(Live::default());
        let atlassian = Atlassian::new(iii.clone(), Places::atlassian(), Timing::default());
        let ctx = Ctx {
            live: live.clone(),
            atlassian,
            events: Events::new(iii.clone()),
        };
        functions::register(&iii, &Arc::new(ctx));
        configuration::follow(&iii, live)
    })
    .await;
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
    let registered: Vec<&str> = functions.keys().map(String::as_str).collect();
    let mut expected = vec![
        ids::STATUS,
        ids::SEARCH,
        ids::GET,
        ids::COMMENTS,
        ids::PEOPLE,
        ids::PROJECTS,
        ids::FIELDS,
        ids::BOARDS,
        ids::SPRINTS,
        ids::CREATE,
        ids::UPDATE,
        ids::TRANSITION,
        ids::COMMENT,
        ids::CHANGE_COMMENT,
        ids::ADD_TO_SPRINT,
        configuration::RELOAD_FN_ID,
        ON_CHANGED,
    ];
    expected.sort_unstable();
    assert_eq!(registered, expected);
}

/// Whatever others see asks: no write is allowed for good, and every read is.
#[test]
fn only_reads_run_without_asking() {
    let rules = include_str!("../iii-permissions.yaml");
    let allowed = |id: &str| rules.lines().any(|line| line.trim() == format!("- {id}"));
    for id in [
        ids::CREATE,
        ids::UPDATE,
        ids::TRANSITION,
        ids::COMMENT,
        ids::CHANGE_COMMENT,
        ids::ADD_TO_SPRINT,
    ] {
        assert!(!allowed(id), "{id}");
    }
    assert!(!rules.contains('*'));
    for id in [
        ids::STATUS,
        ids::SEARCH,
        ids::GET,
        ids::COMMENTS,
        ids::PEOPLE,
        ids::PROJECTS,
        ids::FIELDS,
        ids::BOARDS,
        ids::SPRINTS,
    ] {
        assert!(allowed(id), "{id}");
    }
}
