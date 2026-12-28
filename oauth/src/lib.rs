//! `oauth`: signs in to OAuth providers, keeps the tokens fresh, and hands a short-lived access token to the workers a
//! token names.
//!
//! Workers ask `auth::get_token`. A person signs in and out on a page of iii or in the terminal. The settings say which
//! providers and tokens there are and who may read each; the `secrets` worker keeps one secret for each token.
pub mod api;
pub mod bound;
pub mod callers;
pub mod config;
pub mod configuration;
pub mod error;
pub mod flight;
pub mod functions;
pub mod pages;
pub mod provider;
pub mod secret;
pub mod sign_in;
pub mod store;
pub mod tokens;
pub mod worker;

/// Crates that print requests, answers or whole engine frames below INFO: held there whatever `RUST_LOG` says.
const QUIET: [&str; 5] = ["reqwest", "hyper", "h2", "tungstenite", "tokio_tungstenite"];

/// `RUST_LOG` without what would undo [`QUIET`]: a longer target beats a shorter one, and a span filter beats both, so
/// only plain `target=level` text for other crates stays.
pub fn log_directives(rust_log: Option<&str>) -> String {
    let harmless = |directive: &&str| {
        let target = directive.split('=').next().unwrap_or("");
        !directive.is_empty()
            && directive
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '=' | '-'))
            && !QUIET
                .iter()
                .any(|quiet| target == *quiet || target.starts_with(&format!("{quiet}:")))
    };
    let mut kept: Vec<String> = rust_log
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(harmless)
        .map(str::to_owned)
        .collect();
    if kept.is_empty() {
        kept.push("info".to_owned());
    }
    kept.extend(QUIET.iter().map(|quiet| format!("{quiet}=info")));
    kept.join(",")
}

/// The SDK records what every handler gets and answers as span events, and masks a few key names only. Tokens, links
/// and codes go through this worker's handlers, so it records none of it.
///
/// # Safety
/// The entire process must be single-threaded.
pub unsafe fn disable_trace_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o8_rust_log_cannot_make_requests_show() {
        let quiet = "reqwest=info,hyper=info,h2=info,tungstenite=info,tokio_tungstenite=info";
        assert_eq!(log_directives(None), format!("info,{quiet}"));
        assert_eq!(
            log_directives(Some("debug,reqwest=trace,hyper::proto=trace,oauth=trace")),
            format!("debug,oauth=trace,{quiet}")
        );
        assert_eq!(
            log_directives(Some("trace,[{id}]=trace,h2:=trace")),
            format!("trace,{quiet}")
        );
        for input in [None, Some("debug,oauth=trace"), Some("[x")] {
            tracing_subscriber::EnvFilter::try_new(log_directives(input)).unwrap();
        }
    }
}
