//! What a person calls this worker's functions.

use iii_queue::config::QueueConfig;

#[tokio::test]
async fn every_public_function_has_a_title() {
    let functions = iii_function_titles::registered(async |iii| {
        iii_queue::boot::start(iii, QueueConfig::default())
            .await
            .unwrap()
    })
    .await;
    assert!(functions.contains_key("queue::on-message"), "{functions:?}");
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
}
