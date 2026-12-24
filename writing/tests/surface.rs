//! What other workers see of this one.
use serde_json::json;
use writing::title::{TitleRequest, TitleResponse};
use writing::{WritingConfig, configuration};

#[tokio::test]
async fn every_public_function_has_a_title() {
    let functions = iii_function_titles::registered(async |iii| {
        writing::register(&iii, configuration::new_cell(WritingConfig::default()));
    })
    .await;
    assert!(functions.contains_key("writing::title"), "{functions:?}");
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
}

#[test]
fn the_contract_other_workers_build_against() {
    let request = serde_json::to_value(schemars::schema_for!(TitleRequest)).unwrap();
    assert_eq!(request["required"], json!(["kind", "text"]));
    let response = serde_json::to_value(schemars::schema_for!(TitleResponse)).unwrap();
    assert_eq!(response["required"], json!(["model", "title"]));
}
