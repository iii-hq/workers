//! What a person calls this worker's functions.

#[tokio::test]
async fn every_public_function_has_a_title() {
    let functions = iii_function_titles::registered(async |iii| iii_usage::boot::start(iii)).await;
    assert!(functions.contains_key("usage::report"), "{functions:?}");
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
}
