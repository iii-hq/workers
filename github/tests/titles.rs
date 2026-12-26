//! What a person calls this worker's functions.

use github::config::Config;
use github::configuration;
use github::events::{ON_CALLED_FN, register_on_called};

async fn registered() -> iii_function_titles::Functions {
    iii_function_titles::registered(async |iii| {
        let cell = configuration::config_cell(Config::default());
        github::token::install(&iii);
        configuration::observe_config_changes(&iii, cell.clone());
        let called = register_on_called(&iii);
        github::functions::register_all(&iii, &cell, &called);
        github::reads::register_all(&iii, &cell);
        github::webhooks::register(&iii, &cell).await;
        github::ui::register(&iii);
        github::native_ui::register(&iii)
    })
    .await
}

#[tokio::test]
async fn every_public_function_has_a_title() {
    let registered = registered().await;
    assert!(registered.contains_key(ON_CALLED_FN), "{registered:?}");
    assert_eq!(iii_function_titles::problems(&registered), [""; 0]);
}

/// What an agent may call without asking, no more and no less. For those that
/// run gh, `repo_host.rs` sees that they write nothing to GitHub.
#[tokio::test]
async fn what_only_reads_is_marked_and_nothing_else() {
    let mut reads: Vec<&str> = include_str!("../iii-permissions.yaml")
        .lines()
        .filter_map(|line| line.strip_prefix("  - "))
        .filter(|id| id.starts_with("github::"))
        .collect();
    reads.sort_unstable();
    let registered = registered().await;
    let marked: Vec<&String> = registered
        .iter()
        .filter(|(_, metadata)| metadata["read_only"] == true)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(marked, reads);
}

/// Most reads are reported by the event too, so a binding that reads on each
/// event has to leave them out: `a2ui` holds it to what stands here.
#[tokio::test]
async fn the_event_says_which_filters_a_query_needs() {
    let registered = registered().await;
    assert_eq!(
        registered[ON_CALLED_FN]["query_filters"],
        serde_json::json!({ "input.wrote": { "$eq": true } })
    );
}
