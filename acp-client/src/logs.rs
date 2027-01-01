//! What `RUST_LOG` may turn on: anything but the messages and headers that
//! the libraries under this worker print below INFO.

/// Pinned at INFO whatever `RUST_LOG` says.
const CAPPED: [&str; 5] = ["tungstenite", "tokio_tungstenite", "hyper", "reqwest", "h2"];

/// The `EnvFilter` directives for `RUST_LOG`. The longest target that fits
/// wins there, and a span or field filter turns on every event inside the
/// span, so of the person's directives only plain `target=level` ones for
/// other targets stay.
pub fn directives(rust_log: Option<&str>) -> String {
    let capped = |target: &str| {
        let mut all = CAPPED.iter();
        all.any(|t| target == *t || target.starts_with(&format!("{t}:")))
    };
    let mut kept: Vec<String> = rust_log
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|one| {
            let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '=' | '-');
            let target = one.split('=').next().unwrap_or_default();
            !one.is_empty() && one.chars().all(plain) && !capped(target)
        })
        .map(str::to_string)
        .collect();
    if kept.is_empty() {
        kept.push("info".into());
    }
    kept.extend(CAPPED.iter().map(|target| format!("{target}=info")));
    kept.join(",")
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    use tracing_subscriber::EnvFilter;

    use super::*;

    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<Vec<u8>>>);

    impl Write for Lines {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// What is written of one event of each library and one of this worker's.
    fn written(rust_log: Option<&str>) -> String {
        let lines = Lines::default();
        let writer = lines.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter(EnvFilter::new(directives(rust_log)))
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let span = tracing::info_span!(target: "acp_client", "turn");
            let _in_it = span.enter();
            tracing::trace!(target: "tungstenite::protocol", "a value");
            tracing::trace!(target: "tokio_tungstenite", "a value");
            tracing::debug!(target: "hyper::proto::h1", "a value");
            tracing::debug!(target: "reqwest::connect", "a value");
            tracing::trace!(target: "h2::codec", "a value");
            tracing::debug!(target: "acp_client::turn", "its own");
        });
        let bytes = lines.0.lock().unwrap().clone();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn values_and_headers_stay_out_of_the_logs_at_every_level() {
        for (rust_log, own) in [
            (None, false),
            (Some(""), false),
            (Some("tungstenite=trace"), false),
            (Some("trace"), true),
            (Some("TRACE"), true),
            (Some("trace,tungstenite::protocol=trace,h2:=trace"), true),
            (
                Some("acp_client=debug, tokio_tungstenite , hyper::proto=trace"),
                true,
            ),
            (Some("debug,[turn]=trace,[{id}]=trace"), true),
        ] {
            let written = written(rust_log);
            assert!(!written.contains("a value"), "{rust_log:?}: {written}");
            assert_eq!(written.contains("its own"), own, "{rust_log:?}: {written}");
        }
    }

    #[test]
    fn another_crate_with_a_longer_name_is_not_meant() {
        assert!(directives(Some("hyper_util=debug")).starts_with("hyper_util=debug,"));
    }
}
