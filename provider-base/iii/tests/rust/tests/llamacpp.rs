extern crate provider_shim as provider_llamacpp;
macro_rules! engine_or_skip {
    () => {
        spawn_engine().await.expect("an engine")
    };
}
#[path = "../../../../../provider-llamacpp/tests/integration.rs"]
mod suite;
