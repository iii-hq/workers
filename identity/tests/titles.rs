//! What a person calls this worker's functions (`src/api.rs`).
use std::sync::Arc;

use identity::api::ids;
use identity::functions::{Ctx, register};
use identity::manager::ManagerToken;

#[tokio::test]
async fn every_public_function_has_a_title() {
    let home = tempfile::tempdir().unwrap();
    let functions = iii_function_titles::registered(async |iii| {
        let ctx = Ctx::new(
            Err("no settings".into()),
            ManagerToken::default(),
            Arc::new(iii.clone()),
            home.path(),
        )
        .unwrap();
        register(&iii, &Arc::new(ctx));
    })
    .await;
    for id in [
        ids::ADMIT,
        ids::PEOPLE_CREATE,
        ids::PEOPLE_LIST,
        ids::PEOPLE_SET,
        ids::STATUS,
        ids::WHO,
    ] {
        assert!(functions.contains_key(id), "{id}: {functions:?}");
    }
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
}
