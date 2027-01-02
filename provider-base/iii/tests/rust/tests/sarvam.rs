extern crate self as provider_sarvam;
use provider_shim::register;
const PROVIDER_ID: &str = "sarvam";
/// What the suite expects the catalog to be.
#[path = "../../../../../provider-sarvam/src/curated.rs"]
mod curated;
macro_rules! engine_or_skip {
    () => {
        spawn_engine().await.expect("an engine")
    };
}
#[path = "../../../../../provider-sarvam/tests/integration.rs"]
mod suite;
