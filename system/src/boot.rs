//! Boot: the sampler and its loop, the observed-only streams and theirs,
//! the functions, the System page, the widgets this machine can show and the
//! console's section.

use std::sync::Arc;

use iii_native_ui::NativeUiHandle;
use iii_sdk::IIIClient;
use iii_sdk::runtime::FunctionRef;
use tokio::task::JoinHandle;

use crate::config::Config;
use crate::native_ui::Hardware;
use crate::platform::Probe;
use crate::sampler::{Shared, State};
use crate::streams::{Scanning, Streams};
use crate::{functions, native_ui, ui};

/// A running worker.
pub struct BootHandle {
    pub sampler: Arc<Shared>,
    pub streams: Arc<Streams>,
    functions: Vec<FunctionRef>,
    native_ui: NativeUiHandle,
    task: JoinHandle<()>,
    streams_task: JoinHandle<()>,
    iii: Arc<IIIClient>,
}

impl BootHandle {
    /// Stops the loops, unregisters the functions and clears the hooks.
    pub async fn shutdown(&self) {
        self.task.abort();
        self.streams_task.abort();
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

/// Registers the functions and the page, and starts the sampler's and the
/// streams' loops on the current tokio runtime. `url` is the engine's
/// address this worker connected to (`system::on-workers` finds the
/// engine's process by its port).
pub fn start(iii: Arc<IIIClient>, config: Config, url: &str) -> BootHandle {
    start_with(iii, config, Probe::new(), Scanning::new(url))
}

pub fn start_with(
    iii: Arc<IIIClient>,
    config: Config,
    probe: Probe,
    scanning: Scanning,
) -> BootHandle {
    let mut state = State::new(config, probe);
    state.discover(std::time::Instant::now());
    let hardware = Hardware::of(state.devices(), scanning.containers_supported());
    tracing::info!(?hardware, "widgets for this machine");
    let sampler = Shared::new(state);
    let streams = Streams::new();
    let functions = functions::register(&iii, sampler.clone(), streams.clone());
    let native_ui = native_ui::register(&iii, &hardware);
    ui::register(&iii);
    let task = tokio::spawn(sampler.clone().run((*iii).clone()));
    let streams_task = tokio::spawn(streams.clone().run((*iii).clone(), scanning));
    BootHandle {
        sampler,
        streams,
        functions,
        native_ui,
        task,
        streams_task,
        iii,
    }
}
