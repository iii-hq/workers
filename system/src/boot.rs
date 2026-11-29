//! Boot: the sampler and its loop, the functions, the System page.

use std::sync::Arc;

use iii_native_ui::NativeUiHandle;
use iii_sdk::IIIClient;
use iii_sdk::runtime::FunctionRef;
use tokio::task::JoinHandle;

use crate::config::Config;
use crate::platform::Probe;
use crate::sampler::{Shared, State};
use crate::{functions, native_ui};

/// A running worker.
pub struct BootHandle {
    pub sampler: Arc<Shared>,
    functions: Vec<FunctionRef>,
    native_ui: NativeUiHandle,
    task: JoinHandle<()>,
    iii: Arc<IIIClient>,
}

impl BootHandle {
    /// Stops the loop, unregisters the functions and clears the hooks.
    pub async fn shutdown(&self) {
        self.task.abort();
        for function in &self.functions {
            function.unregister();
        }
        self.native_ui.unregister();
        functions::clear_hooks(&self.iii);
    }
}

/// Resolves with the error that stopped `iii` for good: the engine refused
/// this worker's registration. It admits one live worker per worker name
/// and namespace, so a second `system` gets `WORKER_NAMESPACE_CONFLICT`;
/// the SDK does not reconnect after it, so the process should exit.
pub async fn refused(iii: &IIIClient) -> iii_sdk::Error {
    loop {
        if let Some(err) = iii.fatal_error() {
            return err;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

/// Registers the functions and the page, and starts the sampler loop on the
/// current tokio runtime.
pub fn start(iii: Arc<IIIClient>, config: Config) -> BootHandle {
    start_with(iii, config, Probe::new())
}

pub fn start_with(iii: Arc<IIIClient>, config: Config, probe: Probe) -> BootHandle {
    let sampler = Shared::new(State::new(config, probe));
    let functions = functions::register(&iii, sampler.clone());
    let native_ui = native_ui::register(&iii);
    let task = tokio::spawn(sampler.clone().run((*iii).clone()));
    BootHandle {
        sampler,
        functions,
        native_ui,
        task,
        iii,
    }
}
