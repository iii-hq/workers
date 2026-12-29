//! What a person calls this worker's functions.

use std::sync::Arc;

use iii_identity::config::IdentityConfig;
use iii_identity::functions::{self, Ctx};

#[tokio::test]
async fn every_public_function_has_a_title() {
    let registered = iii_function_titles::registered(async |iii| {
        functions::register_events(&iii);
        functions::register_all(&Arc::new(Ctx::new(iii.clone(), IdentityConfig::default())));
    })
    .await;
    assert!(
        registered.contains_key("identity::verify"),
        "{registered:?}"
    );
    assert_eq!(iii_function_titles::problems(&registered), [""; 0]);
}
