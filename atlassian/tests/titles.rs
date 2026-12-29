//! What a person calls this worker's functions, and that there are no others.
use std::sync::Arc;

use atlassian::config::Live;
use atlassian::configuration;
use atlassian::connection::{Atlassian, Places, Timing};
use atlassian::functions::{self, Ctx, ids};

#[tokio::test]
async fn every_public_function_has_a_title() {
    let functions = iii_function_titles::registered(async |iii| {
        let live = Arc::new(Live::default());
        let atlassian = Atlassian::new(iii.clone(), Places::atlassian(), Timing::default());
        let ctx = Ctx {
            live: live.clone(),
            atlassian,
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
        configuration::RELOAD_FN_ID,
    ];
    expected.sort_unstable();
    assert_eq!(registered, expected);
}
