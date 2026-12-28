//! Why a link was not read. Every text here is fixed, apart from numbers and a worker's name: none carries a link, a
//! text or another worker's message.
use iii_sdk::Error;

/// A code (at most 64 characters) and a sentence (at most 256), as the contract wants them. The code `timeout` is
/// not among them: it says that a read goes on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
}

impl Failure {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid_request() -> Self {
        Self::new(
            "invalid_request",
            "The request doesn't match the page reader contract.",
        )
    }

    pub fn internal() -> Self {
        Self::new("internal", "The reader could not finish this read.")
    }

    /// The worker isn't there. Says which one to add.
    pub fn missing(worker: &str) -> Self {
        let what = match worker {
            "pdf" => "PDF files",
            "document" => "office files",
            _ => "links",
        };
        Self::new(
            "worker_missing",
            format!(
                "The {worker} worker is missing. Add it to read {what}: iii call compose::add worker={worker}"
            ),
        )
    }

    /// The answer has another shape than the function promises.
    pub fn odd_answer(worker: &str) -> Self {
        Self::new(
            "odd_answer",
            format!("The {worker} worker answered in a form the reader doesn't know."),
        )
    }

    pub fn no_text(why: impl Into<String>) -> Self {
        Self::new("no_text", why)
    }

    /// What a failed call of a worker's function means.
    pub fn of_call(worker: &str, error: &Error) -> Self {
        match error {
            Error::Timeout => return Self::slow(worker),
            Error::NotConnected | Error::WebSocket(_) => return Self::gone(worker),
            Error::Remote { code, .. } => match code.to_ascii_lowercase().as_str() {
                "function_not_found" => return Self::missing(worker),
                "invocation_stopped" => return Self::gone(worker),
                "timeout" => return Self::slow(worker),
                _ => {}
            },
            _ => {}
        }
        match worker {
            "web" => Self::new("fetch_failed", "web could not fetch this link."),
            _ => Self::new(
                "unreadable",
                format!(
                    "The {worker} worker could not read this file. It may be damaged or locked with a password."
                ),
            ),
        }
    }

    fn slow(worker: &str) -> Self {
        Self::new(
            "took_too_long",
            format!("The {worker} worker took too long with this link."),
        )
    }

    fn gone(worker: &str) -> Self {
        Self::new(
            "worker_gone",
            format!("iii or the {worker} worker went away during the read. Try again."),
        )
    }

    /// `web::fetch` reached no site. Its code is one of a fixed list, its message isn't passed on.
    pub fn not_fetched(code: &str) -> Self {
        Self::new(
            "fetch_failed",
            match code {
                "blocked_host" => "web doesn't go to this address.",
                "timeout" => "The site didn't answer in time.",
                "too_many_redirects" => "The link redirects too often.",
                _ => "web could not reach the site.",
            },
        )
    }

    /// The site itself refused, by its status. `None` for a status that isn't a refusal.
    pub fn refusal(status: u16) -> Option<Self> {
        let (code, what) = match status {
            401 => ("sign_in_required", "wants a sign-in"),
            404 | 410 => ("not_found", "has no such page"),
            400..=499 => ("refused", "refused the request"),
            500..=599 => ("site_error", "failed"),
            _ => return None,
        };
        Some(Self::new(
            code,
            format!("The site {what} (status {status})."),
        ))
    }

    /// Larger than one of the two limits: the reader's own, or else web's.
    pub fn too_large(got: usize, limit: u64) -> Self {
        let which = if got as u64 >= limit {
            format!("the reader's max_download_bytes ({limit})")
        } else {
            format!("web's max_response_bytes ({got})")
        };
        Self::new("too_large", format!("This file is larger than {which}."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(code: &str) -> Error {
        Error::Remote {
            code: code.into(),
            message: "about https://example.org/private".into(),
            stacktrace: None,
        }
    }

    #[test]
    fn r10_a_missing_worker_is_named_with_the_command_that_adds_it() {
        for worker in ["pdf", "document"] {
            let failure = Failure::of_call(worker, &remote("function_not_found"));
            assert_eq!(failure.code, "worker_missing");
            assert!(
                failure
                    .message
                    .ends_with(&format!("compose::add worker={worker}"))
            );
        }
    }

    #[test]
    fn r13_another_workers_message_never_shows() {
        for worker in ["web", "pdf", "document"] {
            for code in ["invocation_failed", "function_not_found", "TIMEOUT", "x"] {
                let failure = Failure::of_call(worker, &remote(code));
                assert!(!failure.message.contains("example.org"));
                assert!(failure.message.chars().count() <= 256 && failure.code.len() <= 64);
                assert_ne!(failure.code, "timeout", "that one says a read goes on");
            }
        }
        assert!(
            !Failure::not_fetched("https://example.org")
                .message
                .contains("example")
        );
    }

    #[test]
    fn r6_refusals_have_codes_of_their_own() {
        let code = |status| Failure::refusal(status).map(|failure| failure.code);
        assert_eq!(code(401), Some("sign_in_required"));
        assert_eq!(code(403), Some("refused"));
        assert_eq!(code(404), Some("not_found"));
        assert_eq!(code(503), Some("site_error"));
        assert_eq!((code(200), code(304)), (None, None));
    }

    #[test]
    fn r11_the_limit_that_was_met_is_named() {
        assert!(Failure::too_large(9, 9).message.contains("(9)"));
        assert!(
            Failure::too_large(9, 9)
                .message
                .contains("max_download_bytes")
        );
        assert!(
            Failure::too_large(5, 9)
                .message
                .contains("max_response_bytes")
        );
    }

    #[test]
    fn r16_a_worker_that_went_away_is_said() {
        let gone = [remote("invocation_stopped"), Error::NotConnected];
        assert!(
            gone.iter()
                .all(|error| Failure::of_call("pdf", error).code == "worker_gone")
        );
    }
}
