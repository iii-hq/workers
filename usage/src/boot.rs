//! Boot sequence: the functions, and the task that reads the engine's counts.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::IIIClient;
use iii_sdk::runtime::FunctionRef;
use tokio::task::JoinHandle;

use crate::engine::{Engine, Live};
use crate::functions;
use crate::keeper::{Keeper, now_ms};

/// For the last reading, when the worker stops.
const LAST: Duration = Duration::from_secs(2);

pub struct BootHandle {
    functions: Vec<FunctionRef>,
    keeper: Arc<Keeper>,
    tending: JoinHandle<()>,
}

impl BootHandle {
    /// Reads the engine's counts once more, so that a stop loses as little as
    /// it can.
    pub async fn shutdown(&self) {
        for function in &self.functions {
            function.unregister();
        }
        self.tending.abort();
        let _ = tokio::time::timeout(LAST, self.keeper.read(now_ms())).await;
    }
}

pub fn start(iii: Arc<IIIClient>) -> BootHandle {
    let engine: Arc<dyn Engine> = Arc::new(Live(iii.clone()));
    let keeper = Keeper::new(engine.clone());
    let functions = functions::register(&iii, &engine, &keeper);
    crate::ui::register(&iii);
    let tends = keeper.clone();
    BootHandle {
        functions,
        keeper,
        tending: tokio::spawn(async move { tends.tend().await }),
    }
}

/// Resolves with the error that stopped `iii` for good: the engine refused
/// this worker's registration, as it admits one live worker of a name. The SDK
/// does not connect again after it, so the process should exit.
pub async fn refused(iii: &IIIClient) -> iii_sdk::Error {
    loop {
        if let Some(error) = iii.fatal_error() {
            return error;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}
