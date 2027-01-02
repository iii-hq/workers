extern crate self as provider_zai;
use provider_shim::register;
const PROVIDER_ID: &str = "zai";
/// What the suite expects the catalog to be.
#[path = "../../../../../provider-zai/src/curated.rs"]
mod curated;
#[path = "../../../../../provider-zai/src/reasoning.rs"]
mod reasoning;
macro_rules! engine_or_skip {
    () => {
        spawn_engine().await.expect("an engine")
    };
}
#[path = "../../../../../provider-zai/tests/integration.rs"]
mod suite;
