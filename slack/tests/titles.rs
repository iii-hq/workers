//! What a person calls the functions that announce and follow messages. The
//! older functions have no titles yet.

use std::sync::Arc;

use slack::WorkerConfig;
use slack::deps::Deps;
use tokio::sync::RwLock;

const TITLED: [&str; 5] = [
    "slack::on-message",
    "slack::message::on-event",
    "slack::message::watch",
    "slack::message::unwatch",
    "slack::message::watch-status",
];

#[tokio::test]
async fn every_new_function_has_a_title() {
    let registered = iii_function_titles::registered(async |iii| {
        let config = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
        let deps = Arc::new(Deps::new(iii.clone(), config));
        slack::functions::register_all(&iii, &deps);
    })
    .await;
    let mut titled = registered.clone();
    titled.retain(|id, _| TITLED.contains(&id.as_str()));
    assert_eq!(titled.len(), TITLED.len(), "{registered:?}");
    assert_eq!(iii_function_titles::problems(&titled), [""; 0]);
}
