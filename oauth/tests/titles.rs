//! What a person calls this worker's functions, and that there are no others.
mod support;

use std::sync::Arc;

use oauth::api::ids;
use oauth::callers::Callers;
use oauth::config::{HandsOut, Live};
use oauth::configuration;
use oauth::functions::{self, Ctx};
use oauth::provider::{ProviderClient, REQUEST_TIMEOUT};
use oauth::worker::Worker;
use support::MemoryVault;

async fn registered(hands_out: HandsOut) -> Vec<String> {
    let functions = iii_function_titles::registered(async |iii| {
        let live = Arc::new(Live::new(hands_out));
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
    functions.into_keys().collect()
}

fn known() -> Vec<&'static str> {
    let mut known = ids::UNOBSERVABLE.to_vec();
    known.extend([ids::ON_CHANGED, configuration::RELOAD_FN_ID]);
    known.sort_unstable();
    known
}

#[tokio::test]
async fn every_public_function_has_a_title() {
    assert_eq!(registered(HandsOut::All).await, known());
}

#[tokio::test]
async fn with_id_tokens_only_one_function_is_left_to_another_worker() {
    let mut others = known();
    others.retain(|id| *id != ids::GET_TOKEN);
    assert_eq!(registered(HandsOut::IdTokens).await, others);
}
