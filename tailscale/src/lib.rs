pub mod api;
pub mod config;
pub mod configuration;
pub mod egress;
pub mod functions;
pub mod guard;
pub mod manifest;
pub mod ui;

/// How long the worker waits for its engine connection to close once its routes are stopped.
pub const ENGINE_GOODBYE: std::time::Duration = std::time::Duration::from_secs(1);

/// The longest the worker takes to exit after a stop signal: [`egress::SHUTDOWN_BOUND`] for its
/// routes, then [`ENGINE_GOODBYE`]. Six seconds, inside a supervisor's usual ten.
pub const STOP_BOUND: std::time::Duration = egress::SHUTDOWN_BOUND.saturating_add(ENGINE_GOODBYE);
