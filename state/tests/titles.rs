//! What a person calls this worker's functions.

use iii_state::config::StateConfig;
use serde_json::json;

#[tokio::test]
async fn every_public_function_has_a_title() {
    let in_memory = json!({ "name": "kv", "config": { "store_method": "in_memory" } });
    let config = StateConfig {
        adapter: Some(serde_json::from_value(in_memory).unwrap()),
        ..StateConfig::default()
    };
    let functions = iii_function_titles::registered(async |iii| {
        iii_state::boot::start(iii, config).await.unwrap()
    })
    .await;
    assert!(functions.contains_key("state::on-changed"), "{functions:?}");
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
}
