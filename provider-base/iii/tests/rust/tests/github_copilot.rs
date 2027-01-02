extern crate provider_shim as provider_github_copilot;
macro_rules! engine_or_skip {
    () => {
        spawn_engine().await.expect("an engine")
    };
}
#[path = "../../../../../provider-github-copilot/tests/integration.rs"]
mod suite;
