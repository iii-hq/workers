//! Log-filter construction for the worker binary.
//!
//! chromiumoxide 0.9.1's protocol bindings lag the system Chromium, so events
//! carrying enum values added since (e.g. DOM.pseudoElementAdded with
//! `overscroll-backdrop` on Chrome 151) fail its untagged-enum deserialize and
//! its handler WARN-spams "WS Invalid message" on every such frame — dozens
//! per page load. The frames are dropped either way (`ignore_invalid_messages`
//! defaults on; command responses can't fail this way, only events), so the
//! WARN carries no signal an operator can act on. Demote that module to
//! `error` unless the operator's RUST_LOG addresses chromiumoxide explicitly.
//!
//! ponytail: known ceiling — a Network.loadingFailed carrying one of the
//! Chrome-151 corsError values is still silently dropped before our listener;
//! recovering it needs chromiumoxide regenerated against the newer protocol
//! (no such release yet; 0.9.1 is current).

use tracing::{Level, Metadata};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::{FilterFn, filter_fn};

/// The connections to the browser and to the engine. The log has none of their
/// messages: a cookie or a code can be in one.
const WITH_MESSAGES: [&str; 4] = [
    "chromiumoxide::conn",
    "tungstenite",
    "tokio_tungstenite",
    "async_tungstenite",
];

/// Goes over the filter below, and nothing in RUST_LOG goes over this.
pub fn no_messages() -> FilterFn {
    filter_fn(is_no_message as fn(&Metadata<'_>) -> bool)
}

fn is_no_message(metadata: &Metadata<'_>) -> bool {
    *metadata.level() <= Level::INFO
        || !WITH_MESSAGES.iter().any(|module| {
            let rest = metadata.target().strip_prefix(module);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
        })
}

/// The worker's env filter: RUST_LOG (default `info`), with
/// `chromiumoxide::handler` demoted to `error` unless RUST_LOG mentions
/// chromiumoxide — an explicit operator directive always wins.
pub fn env_filter(rust_log: Option<&str>) -> EnvFilter {
    let mut filter = match rust_log {
        Some(directives) => EnvFilter::new(directives),
        None => EnvFilter::new("info"),
    };
    if rust_log.is_none_or(|directives| !directives.contains("chromiumoxide")) {
        filter = filter.add_directive(
            "chromiumoxide::handler=error"
                .parse()
                .expect("static directive parses"),
        );
    }
    filter
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::{Arc, Mutex};
    use tracing_subscriber::layer::SubscriberExt;

    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl Write for Buffer {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn captured(filter: EnvFilter) -> String {
        let buffer = Buffer::default();
        let writer = buffer.clone();
        let subscriber = tracing_subscriber::registry()
            .with(filter)
            .with(
                tracing_subscriber::fmt::layer()
                    .with_writer(move || writer.clone())
                    .with_ansi(false),
            )
            .with(no_messages());
        tracing::subscriber::with_default(subscriber, || {
            tracing::trace!(target: "chromiumoxide::conn", "Sending made-up-value");
            tracing::debug!(target: "chromiumoxide::conn::raw_ws::parse_errors", "made-up-value");
            tracing::trace!(target: "tungstenite::protocol::frame", "writing made-up-value");
            tracing::trace!(target: "tungstenite", "made-up-value");
            tracing::info!(target: "chromiumoxide::conn", "conn info passes");
            tracing::trace!(target: "chromiumoxide::connected", "another module passes");
            tracing::warn!(target: "chromiumoxide::handler", "WS Invalid message");
            tracing::error!(target: "chromiumoxide::handler", "WS Connection error");
            tracing::warn!(target: "browser::session", "worker warn passes");
        });
        let bytes = buffer.0.lock().unwrap().clone();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn default_filter_drops_the_invalid_message_spam_but_keeps_errors() {
        let out = captured(env_filter(None));
        assert!(
            !out.contains("WS Invalid message"),
            "spam not dropped:\n{out}"
        );
        assert!(
            out.contains("WS Connection error"),
            "real errors lost:\n{out}"
        );
        assert!(
            out.contains("worker warn passes"),
            "worker warns lost:\n{out}"
        );
    }

    #[test]
    fn no_setting_puts_messages_into_the_log() {
        for directives in [
            "trace",
            "chromiumoxide=trace",
            "info,chromiumoxide::conn=trace,tungstenite::protocol::frame=trace",
            "chromiumoxide::conn::raw_ws::parse_errors=debug,tungstenite=trace",
        ] {
            let out = captured(env_filter(Some(directives)));
            assert!(!out.contains("made-up-value"), "{directives}:\n{out}");
        }
        let out = captured(env_filter(Some("trace")));
        assert!(out.contains("conn info passes"), "{out}");
        assert!(out.contains("another module passes"), "{out}");
    }

    #[test]
    fn explicit_chromiumoxide_directive_in_rust_log_wins() {
        let out = captured(env_filter(Some("info,chromiumoxide=warn")));
        assert!(
            out.contains("WS Invalid message"),
            "operator's explicit directive was overridden:\n{out}"
        );
    }
}
