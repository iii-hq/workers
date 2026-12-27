//! What the iii app calls each function of this worker.

use iii_chat_client::chat::Chat;
use iii_chat_client::config::ChatClientConfig;

#[tokio::test]
async fn every_public_function_has_a_title() {
    let functions = iii_function_titles::registered(async |iii| {
        let chat = Chat::new(iii, ChatClientConfig::default());
        iii_chat_client::start(&chat);
        chat
    })
    .await;
    assert!(functions.contains_key("chat-client::message::send"));
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
}
