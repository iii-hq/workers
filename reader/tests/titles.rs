//! What a person calls this worker's functions, and that there are no others.
use std::sync::Arc;

use reader::config::Live;
use reader::worker::Reader;
use reader::{configuration, functions};

#[tokio::test]
async fn every_public_function_has_a_title() {
    let functions = iii_function_titles::registered(async |iii| {
        let live = Arc::new(Live::default());
        functions::register(&iii, &Reader::new(iii.clone(), live.clone()));
        configuration::follow(&iii, live)
    })
    .await;
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
    let registered: Vec<&str> = functions.keys().map(String::as_str).collect();
    assert_eq!(
        registered,
        [
            configuration::RELOAD_FN_ID,
            functions::STATUS,
            functions::WEB_FETCH
        ]
    );
    assert_eq!(functions[functions::WEB_FETCH]["internal"], true);
}
