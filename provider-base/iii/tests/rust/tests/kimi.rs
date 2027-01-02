extern crate provider_shim as provider_kimi;
macro_rules! engine_or_skip {
    () => {
        spawn_engine().await.expect("an engine")
    };
}
#[path = "../../../../../provider-kimi/tests/integration.rs"]
mod suite;
