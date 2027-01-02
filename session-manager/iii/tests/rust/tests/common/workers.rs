//! The worker that the scenarios with an engine call: the program in iii, for as long as the tests run.

use std::path::PathBuf;
use std::sync::Arc;

use iii_sdk::IIIClient;
use tokio::sync::OnceCell;

use super::program::Program;

pub struct Shared {
    pub data_dir: PathBuf,
    _program: Program,
}
static SHARED: OnceCell<Arc<Shared>> = OnceCell::const_new();

pub async fn register_all(_: &Arc<IIIClient>) -> Arc<Shared> {
    let start = || async {
        let data_dir = tempfile::tempdir().expect("a folder").keep();
        let _program = Program::start("default", &data_dir, &Default::default(), None).await;
        Arc::new(Shared { data_dir, _program })
    };
    SHARED.get_or_init(start).await.clone()
}
pub fn shared() -> Option<Arc<Shared>> {
    SHARED.get().cloned()
}

pub const LAST_REGISTERED: &str = "session::set-active-leaf";
pub async fn wait_until_routable(_: &IIIClient, _: &str) -> Result<(), String> {
    Ok(()) // a program that started answers
}
