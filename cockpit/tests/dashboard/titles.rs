//! What a person calls this worker's functions (`src/titles.rs`).

#[tokio::test]
async fn every_public_function_has_a_title() {
    let functions =
        iii_function_titles::registered(async |iii| cockpit::dashboard::boot::start(iii)).await;
    assert!(
        functions.contains_key("cockpit::dashboard::on-changed"),
        "{functions:?}"
    );
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
}
