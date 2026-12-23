//! What every provider does before its own `main`: what it is asked about, the
//! caller's content, stays out of the engine's traces and of its own log.
use std::future::Future;
use tracing::Level;
use tracing_subscriber::filter::{EnvFilter, filter_fn};
use tracing_subscriber::prelude::*;

/// Runs `main` on a multi-thread runtime, with the log started.
///
/// - iii-sdk records every handler's input and output on its span: off,
///   whatever `III_DISABLE_TRACE_PAYLOADS` says. The spans keep their names,
///   times and errors.
/// - The log has what `RUST_LOG` asks for, `info` without it, but for the
///   WebSocket library's `trace`: whole messages.
///
/// # Safety
/// The process has no other thread yet: call it first in `main`.
pub unsafe fn run<T>(main: impl Future<Output = T>) -> std::io::Result<T> {
    // SAFETY: the caller guarantees that this thread is the only one.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let no_messages =
        filter_fn(|m| *m.level() != Level::TRACE || !m.target().starts_with("tungstenite"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .finish()
        .with(no_messages)
        .init();
    Ok(tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(main))
}
