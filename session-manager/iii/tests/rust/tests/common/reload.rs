//! A change of the adapter of a running worker, which the worker in iii takes up at its next start only.

use std::sync::Arc;

use iii_sdk::IIIClient;
use serde_json::Value;

pub struct ReloadableInstance;
impl ReloadableInstance {
    pub fn start(_: &Arc<IIIClient>) -> Self {
        Self
    }
    pub async fn store_session(&self, _: &str, _: Value) {}
    pub async fn change_to_empty_dir(&mut self) {
        panic!("not there yet: the adapter changes at the next start")
    }
}
