extern crate provider_shim as provider_deepseek;
macro_rules! engine_or_skip {
    () => {
        spawn_engine().await.expect("an engine")
    };
}
#[path = "../../../../../provider-deepseek/tests/integration.rs"]
mod suite;
