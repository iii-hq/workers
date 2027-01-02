extern crate provider_shim as provider_openrouter;
macro_rules! engine_or_skip {
    () => {
        spawn_engine().await.expect("an engine")
    };
}
#[path = "../../../../../provider-openrouter/tests/integration.rs"]
mod suite;
