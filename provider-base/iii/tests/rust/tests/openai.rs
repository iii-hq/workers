extern crate provider_shim as provider_openai;
macro_rules! engine_or_skip {
    () => {
        spawn_engine().await.expect("an engine")
    };
}
#[path = "../../../../../provider-openai/tests/integration.rs"]
mod suite;
