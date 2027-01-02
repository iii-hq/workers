extern crate provider_shim as provider_opencode_go;
macro_rules! engine_or_skip {
    () => {
        spawn_engine().await.expect("an engine")
    };
}
#[path = "../../../../../provider-opencode-go/tests/integration.rs"]
mod suite;
