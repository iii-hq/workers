extern crate provider_shim as provider_xai;
macro_rules! engine_or_skip {
    () => {
        spawn_engine().await.expect("an engine")
    };
}
#[path = "../../../../../provider-xai/tests/integration.rs"]
mod suite;
