//! What a person calls this worker's functions, and that there are no others.
mod support;

use std::sync::Arc;

use oauth::api::ids;
use oauth::callers::Callers;
use oauth::config::Live;
use oauth::configuration;
use oauth::functions::{self, Ctx};
use oauth::provider::{ProviderClient, REQUEST_TIMEOUT};
use oauth::worker::Worker;
use support::MemoryVault;

#[tokio::test]
async fn every_public_function_has_a_title() {
    let functions = iii_function_titles::registered(async |iii| {
        let live = Arc::new(Live::default());
        let worker = Worker::new(
            live.clone(),
            Arc::new(MemoryVault::default()),
            ProviderClient::new(REQUEST_TIMEOUT),
            Arc::new(|_: &str| {}),
        );
        let ctx = Ctx::new(worker, Callers::new(iii.clone(), None));
        functions::register(&iii, &ctx);
        functions::serve_pages(&iii, &ctx);
        configuration::follow(&iii, live)
    })
    .await;
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
    let mut known: Vec<&str> = ids::UNOBSERVABLE.to_vec();
    known.extend([ids::ON_CHANGED, configuration::RELOAD_FN_ID]);
    known.sort_unstable();
    let registered: Vec<&str> = functions.keys().map(String::as_str).collect();
    assert_eq!(registered, known);
}
