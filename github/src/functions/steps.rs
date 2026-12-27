//! What a write says when it gets through only some of its steps, or when
//! nobody knows whether it got through.

use iii_sdk::errors::Error;

use crate::reads::gh::failure;

/// The error of a write that got through its first step and not its second.
pub(crate) const HALF_DONE: &str = "half_done";

/// Whether GitHub, or gh, never said how a write ended. A connection that broke
/// is told in Go's words, most often with the address: `Post "https://…": EOF`.
/// When none was made (`dial tcp`) nothing was sent, and a status of 400 to 499
/// is an answer: no. `gh api` writes a status as `HTTP 502`, the commands that
/// write, such as `gh pr comment`, as `status code: 502`, with the body after it.
fn is_unknown(code: &str, why: &str) -> bool {
    let words = [
        "\"https://",
        "EOF",
        "stream error",
        // The connection was cut while the answer was read.
        "read tcp",
        "HTTP 50",
        "status code: 50",
        // GraphQL's own words for a query it gave up on.
        "Something went wrong while executing your query",
        KILLED,
    ];
    let answered = ["dial tcp", "HTTP 4", "status code: 4"]
        .iter()
        .any(|word| why.contains(word));
    code == "timeout" || (!answered && words.iter().any(|word| why.contains(word)))
}

/// What `expect_ok` says of a gh that did not end by itself.
pub(super) const KILLED: &str = "gh was killed before exiting";

/// The error of a write, told apart from a refusal when nobody knows how it
/// ended: whoever takes it for one sends the same comment twice. The code
/// comes first in the words too, since the SDK of pages passes on only those.
pub(crate) fn unsure(error: Error) -> Error {
    let (code, why) = match &error {
        Error::Remote { code, message, .. } => (code.as_str(), message.as_str()),
        Error::Handler(why) => ("", why.as_str()),
        _ => return error,
    };
    // Any other code is an answer; `half_done` says itself what isn't known.
    if !matches!(code, "" | "github_error" | "timeout") || !is_unknown(code, why) {
        return error;
    }
    // The newer writes have it in front of the words already.
    let why = why.strip_prefix(&format!("{code}: ")).unwrap_or(why);
    let code = if code == "timeout" {
        "timeout"
    } else {
        UNAVAILABLE
    };
    let why = why.trim_end_matches(['.', ':', ' ', '\n']);
    let next = "It may have happened or not: read it before you try again.";
    failure(code, format!("{code}: {why}. {next}"))
}

/// The error of a look right before a write. Without an answer nothing was
/// sent, and that is certain: `offline` is no code of a write that may have
/// happened.
pub(crate) fn unsent(error: Error) -> Error {
    match &error {
        Error::Remote { code, message, .. } if is_unknown(code, message) => {
            let why = message.trim_end_matches(['.', ':', ' ', '\n']);
            failure("offline", format!("{why}. Nothing was sent."))
        }
        _ => error,
    }
}

/// The code of a write that GitHub never answered.
const UNAVAILABLE: &str = "unavailable";

/// What is done stays done: it comes first, then what is missing and why.
pub(crate) fn half_done(done: &str, left: &str, error: Error) -> Error {
    let (code, why) = match error {
        Error::Remote { code, message, .. } => (code, message),
        other => (String::new(), other.to_string()),
    };
    let how = if is_unknown(&code, &why) {
        "may have happened or not"
    } else {
        "failed"
    };
    failure(HALF_DONE, format!("{done}. The rest, {left}, {how}: {why}"))
}

/// The same error with one more sentence.
pub(crate) fn adding(error: Error, more: &str) -> Error {
    let with = |why: String| format!("{}. {more}", why.trim_end().trim_end_matches('.'));
    match error {
        Error::Handler(why) => Error::Handler(with(why)),
        Error::Remote {
            code,
            message,
            stacktrace,
        } => Error::Remote {
            code,
            message: with(message),
            stacktrace,
        },
        other => other,
    }
}

/// The error of a step, with what was done before it.
pub(crate) fn after(before: Option<&str>, step: &str, error: Error) -> Error {
    match before {
        Some(before) => half_done(before, step, error),
        None => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(error: Error) -> (String, String) {
        match error {
            Error::Remote { code, message, .. } => (code, message),
            other => panic!("{other}"),
        }
    }

    #[test]
    fn half_of_it_says_which_half() {
        let of = |code: &'static str, why: &str| {
            said(half_done("It is closed", "the comment", failure(code, why)))
        };
        for (code, why) in [
            ("forbidden", "Issue is locked"),
            // It never got there.
            (
                "offline",
                "Post \"https://api.github.com/graphql\": dial tcp 192.0.2.1:443: connect: connection refused",
            ),
        ] {
            let words = format!("It is closed. The rest, the comment, failed: {why}");
            assert_eq!(of(code, why), (HALF_DONE.to_string(), words));
        }
        for (code, why) in [
            ("timeout", "gh timed out after 30000 ms"),
            ("github_error", "gh: HTTP 502"),
            (
                "github_error",
                "Post \"https://api.github.com/repos/o/r/issues/7/comments\": EOF",
            ),
            // While the answer was read.
            ("github_error", "unexpected EOF"),
        ] {
            let (_, words) = of(code, why);
            assert!(words.contains("may have happened or not"), "{words}");
        }
    }

    #[test]
    fn a_write_without_an_answer_is_no_refusal() {
        let broke =
            "github::pr::comment: gh exited 1: Post \"https://api.github.com/graphql\": EOF";
        for (error, code) in [
            (Error::Handler(broke.into()), "unavailable"),
            (
                Error::Handler(format!("github::pr::comment: {KILLED}: ")),
                "unavailable",
            ),
            (failure("github_error", "gh: HTTP 502"), "unavailable"),
            (
                failure("github_error", "github_error: gh: HTTP 502"),
                "unavailable",
            ),
            // As `gh pr comment` and the other commands that write say it.
            (
                Error::Handler(
                    "gh exited 1: non-200 OK status code: 502 Bad Gateway body: \"<html>\"".into(),
                ),
                "unavailable",
            ),
            (
                Error::Handler(
                    "gh exited 1: read tcp 192.0.2.7:1->192.0.2.1:443: read: connection reset by peer".into(),
                ),
                "unavailable",
            ),
            (failure("timeout", "gh timed out after 30000 ms"), "timeout"),
            // Already told with its code.
            (failure("timeout", "timeout: gh timed out"), "timeout"),
        ] {
            let (got, words) = said(unsure(error));
            assert_eq!(got, code, "{words}");
            assert_eq!(words.matches(&format!("{code}: ")).count(), 1, "{words}");
            assert!(words.contains("may have happened or not"), "{words}");
            assert!(!words.contains("github_error"), "{words}");
        }
    }

    #[test]
    fn a_look_without_an_answer_sent_nothing() {
        for (code, why) in [
            ("timeout", "gh timed out after 30000 ms"),
            ("github_error", "gh: HTTP 502"),
        ] {
            let (code, words) = said(unsure(unsent(failure(code, why))));
            assert_eq!(code, "offline");
            assert_eq!(words, format!("{why}. Nothing was sent."));
        }
        let (code, words) = said(unsent(failure("forbidden", "Issue is locked")));
        assert_eq!(
            (code.as_str(), words.as_str()),
            ("forbidden", "Issue is locked")
        );
    }

    #[test]
    fn a_refusal_stays_as_it_is() {
        for (code, why) in [
            ("forbidden", "Issue is locked"),
            (
                "offline",
                "Post \"https://api.github.com/graphql\": dial tcp 192.0.2.1:443: connect: connection refused",
            ),
            ("github_error", "gh: Validation Failed (HTTP 422)"),
            (
                HALF_DONE,
                "It is closed. The rest, the comment, may have happened or not: unexpected EOF",
            ),
        ] {
            let same = (code.to_string(), why.to_string());
            assert_eq!(said(unsure(failure(code, why))), same);
        }
        for no in [
            "github::pr::merge: gh exited 1: Pull request is not mergeable",
            // The body that gh quotes has an address in it.
            "gh exited 1: non-200 OK status code: 403 Forbidden body: \"{\\\"documentation_url\\\": \\\"https://docs.github.com/rest\\\", \\\"message\\\": \\\"You have exceeded a secondary rate limit.\\\"}\"",
        ] {
            let Error::Handler(words) = unsure(Error::Handler(no.into())) else {
                panic!("another error");
            };
            assert_eq!(words, no);
        }
    }

    #[test]
    fn an_error_takes_one_more_sentence() {
        let (code, words) = said(adding(failure("not_assigned", "Not zoe."), "Nobody else."));
        assert_eq!(
            (code.as_str(), words.as_str()),
            ("not_assigned", "Not zoe. Nobody else.")
        );
        let Error::Handler(words) = adding(Error::Handler("gh exited 1".into()), "Read it.") else {
            panic!("another error");
        };
        assert_eq!(words, "gh exited 1. Read it.");
    }
}
