//! What the iii app calls each function of this worker.

use std::sync::Arc;

use iii_chat_server::door::{self, Door};
use iii_chat_server::service::Service;

#[tokio::test]
async fn every_public_function_has_a_title() {
    let folder = tempfile::tempdir().unwrap();
    let service = Arc::new(Service::open(folder.path(), 1024).unwrap());
    let functions = iii_function_titles::registered(async |iii| {
        let door = Door::new(iii, service, false);
        door::register(&door);
        door
    })
    .await;
    assert!(functions.contains_key(door::STATUS));
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
}
