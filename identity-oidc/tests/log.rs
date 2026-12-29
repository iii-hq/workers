//! No `RUST_LOG` gets the WebSocket library's lines below `info` into this
//! worker's log. In a file of its own, because a program has one logger.
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::util::SubscriberInitExt;

#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Lines {
    type Writer = Self;
    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

#[test]
fn no_filter_lets_the_library_into_the_log() {
    let lines = Lines::default();
    let filter = EnvFilter::new(
        "trace,tungstenite=trace,tungstenite::protocol=trace,tungstenite::protocol::frame=trace,\
         tokio_tungstenite=trace,tokio_tungstenite::compat=trace",
    );
    identity_oidc::log::subscriber(filter, lines.clone())
        .try_init()
        .unwrap();

    // The library writes through the `log` crate.
    log::trace!(target: "tungstenite::protocol", "LIBRARY-1");
    log::debug!(target: "tungstenite::protocol::frame", "LIBRARY-2");
    log::trace!(target: "tokio_tungstenite::compat", "LIBRARY-3");
    tracing::trace!(target: "tungstenite::protocol", "LIBRARY-4");
    tracing::debug!(target: "tokio_tungstenite", "LIBRARY-5");
    // The rest comes through, so the filter above was in force.
    log::warn!(target: "tungstenite::protocol", "kept-1");
    log::trace!(target: "another", "kept-2");
    tracing::trace!(target: "identity", "kept-3");

    let text = String::from_utf8(lines.0.lock().unwrap().clone()).unwrap();
    assert!(!text.contains("LIBRARY"), "{text}");
    for kept in ["kept-1", "kept-2", "kept-3"] {
        assert!(text.contains(kept), "{kept} is missing: {text}");
    }
}
