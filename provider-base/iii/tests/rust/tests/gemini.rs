extern crate provider_shim as provider_gemini;
macro_rules! engine_or_skip {
    () => {
        spawn_engine().await.expect("an engine")
    };
}
#[path = "../../../../../provider-gemini/tests/integration.rs"]
mod suite;
