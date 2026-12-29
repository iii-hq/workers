//! Keeps the lines of the WebSocket library below `info` out of this worker's
//! log. A directive in the `EnvFilter` would not do: a more exact one in
//! `RUST_LOG` would win.
use tracing::level_filters::LevelFilter;
use tracing::{Metadata, Subscriber};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};
use tracing_subscriber::{EnvFilter, Registry, fmt};

struct NoLibraryLines;

impl<S: Subscriber> Layer<S> for NoLibraryLines {
    /// Asked with the library's own target for a line of the `log` crate too.
    fn enabled(&self, metadata: &Metadata<'_>, _: Context<'_, S>) -> bool {
        let library = ["tungstenite", "tokio_tungstenite"]
            .iter()
            .any(|name| metadata.target().starts_with(name));
        !library || *metadata.level() <= LevelFilter::INFO
    }
}

/// Lines as `filter` asks for them, without the library's.
pub fn subscriber<W>(filter: EnvFilter, writer: W) -> impl Subscriber + Send + Sync
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    Registry::default()
        .with(filter)
        .with(NoLibraryLines)
        .with(fmt::layer().with_writer(writer))
}
