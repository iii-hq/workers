//! `atlassian`: Jira for iii, as the person whose API token it has.
//!
//! Every request goes through [`connection::Atlassian`], which alone knows where a token may go: the site's own address
//! or Atlassian's gateway. No address out of an answer is ever called.
pub mod config;
pub mod configuration;
pub mod connection;
pub mod error;
pub mod events;
pub mod functions;
pub mod jira;
pub mod secret;
pub mod status;
pub mod text;
pub mod vault;

/// Crates that print whole messages, requests or headers below INFO.
const QUIET: [&str; 6] = [
    "tungstenite",
    "tokio_tungstenite",
    "hyper",
    "h2",
    "reqwest",
    "rustls",
];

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

/// The SDK records what every handler gets and answers as span events. Other people's issues go through this worker's
/// handlers and tokens through its calls, so it records none of it.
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
            tracing::info!(target: "atlassian", "a line of its own");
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
        let own = log_directives(Some("debug,atlassian=trace,hyper_util::client=trace"));
        assert!(
            own.starts_with("debug,atlassian=trace,tungstenite=info"),
            "{own}"
        );
    }
}
