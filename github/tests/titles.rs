//! What a person calls this worker's functions.

use github::config::Config;
use github::configuration;
use github::events::{ON_CALLED_FN, register_on_called};

#[tokio::test]
async fn every_public_function_has_a_title() {
    let registered = iii_function_titles::registered(async |iii| {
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
    .await;
    assert!(registered.contains_key(ON_CALLED_FN), "{registered:?}");
    assert_eq!(iii_function_titles::problems(&registered), [""; 0]);

    let creators: Vec<_> = registered
        .iter()
        .filter(|(_, metadata)| metadata["linked_items"]["creates"] == true)
        .map(|(id, _)| id.as_str())
        .collect();
    assert_eq!(
        creators,
        [
            "github::issue::create",
            "github::pr::create",
            "github::pr::revert"
        ]
    );
}
