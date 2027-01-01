//! What a person calls this worker's functions (`src/titles.rs`).

#[tokio::test]
async fn every_public_function_has_a_title() {
    let functions = crate::common::every_function().await;
    assert!(
        functions.contains_key("cockpit::dashboard::on-changed"),
        "{functions:?}"
    );
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
}
