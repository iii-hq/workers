//! `reader`: the page reader behind `web::fetch`.
//!
//! `web` asks `reader::web::fetch` about a link before it fetches it as usual. The reader gets the bytes through
//! `web::fetch`, sees what they are, and hands them to the worker that can read them: `pdf` or `document`. It keeps the
//! text for the next windows. Every other link is passed: `web` reads it by itself. The contract is in `web/README.md`,
//! "Page readers", and `web/contracts/page-reader`.
//!
//! The reader opens no connection of its own, reads no file format itself, and writes nothing to disk.
pub mod calls;
pub mod config;
pub mod configuration;
pub mod contract;
pub mod failure;
pub mod functions;
pub mod kinds;
pub mod read;
pub mod shelf;
pub mod status;
pub mod text;
pub mod windows;
pub mod worker;

/// Crates that print whole messages below INFO, links and texts among them.
const QUIET: [&str; 2] = ["tungstenite", "tokio_tungstenite"];

/// `RUST_LOG`, with [`QUIET`] held at INFO. A longer target beats a shorter one and a span filter beats both, so only
/// plain `target=level` text for crates that don't begin like one of them stays.
pub fn log_directives(rust_log: Option<&str>) -> String {
    let harmless = |directive: &&str| {
        let target = directive.split('=').next().unwrap_or("");
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '=' | '-');
        !directive.is_empty()
            && directive.chars().all(plain)
            && !QUIET.iter().any(|quiet| target.starts_with(quiet))
    };
    let given = rust_log.unwrap_or("").split(',').map(str::trim);
    let mut kept: Vec<String> = given.filter(harmless).map(str::to_owned).collect();
    if kept.is_empty() {
        kept.push("info".to_owned());
    }
    kept.extend(QUIET.iter().map(|quiet| format!("{quiet}=info")));
    kept.join(",")
}

/// The SDK records what every handler gets and answers as span events. Links and texts go through this worker's
/// handlers, so it records none of it.
///
/// # Safety
/// The entire process must be single-threaded.
pub unsafe fn disable_trace_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::{Arc, Mutex};

    use super::*;

    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Log {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// What is logged with this `RUST_LOG` of a line of tungstenite's and one of this worker's.
    fn logged(rust_log: &str) -> String {
        let log = Log::default();
        let writer = log.clone();
        let filter = tracing_subscriber::EnvFilter::try_new(log_directives(Some(rust_log)));
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter(filter.unwrap())
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            tracing::trace!(target: "tungstenite::protocol", "a whole message");
            tracing::info!(target: "reader", "a line of its own");
        });
        let bytes = log.0.lock().unwrap().clone();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn no_rust_log_brings_whole_messages_back() {
        for rust_log in [
            "",
            "trace",
            "tungstenite::protocol=trace",
            "trace,tungstenite::protocol=trace",
            "info, tungstenite::protocol=trace",
            "[{x}]=trace",
        ] {
            let log = logged(rust_log);
            assert!(!log.contains("a whole message"), "{rust_log}: {log}");
            assert!(log.contains("a line of its own"), "{rust_log}: {log}");
        }
        let own = log_directives(Some("debug,reader=trace,tokio_tungstenite::compat=trace"));
        assert!(
            own.starts_with("debug,reader=trace,tungstenite=info"),
            "{own}"
        );
    }
}
