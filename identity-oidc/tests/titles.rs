//! What a person calls this worker's functions.
use std::sync::Arc;

use identity_oidc::functions::{Ctx, SIGN_IN_ID, TOKEN_ID, VERIFY_ID, register};

#[tokio::test]
async fn every_public_function_has_a_title() {
    let functions = iii_function_titles::registered(async |iii| {
        let ctx = Ctx::new(Err("no settings".into()), "ties.json".into()).unwrap();
        register(&iii, &Arc::new(ctx));
    })
    .await;
    for id in [VERIFY_ID, TOKEN_ID, SIGN_IN_ID] {
        assert!(functions.contains_key(id), "{id}: {functions:?}");
    }
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
}
