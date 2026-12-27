//! What a write says when it gets through only some of its steps.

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
