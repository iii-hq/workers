//! What an error step of Antigravity's says. Its text comes from the model's
//! server, in one of three forms: Go's (`reason:QUOTA_EXHAUSTED`), the
//! answer's JSON (`"reason": "QUOTA_EXHAUSTED"`), or only a sentence.

use crate::permission::single_line;
use crate::quota;

/// Go's units of a duration, `ms` before `m`.
const UNITS: [(&str, f64); 8] = [
    ("ns", 1e-6),
    ("us", 1e-3),
    ("µs", 1e-3),
    ("μs", 1e-3),
    ("ms", 1.0),
    ("s", 1e3),
    ("m", 60e3),
    ("h", 3_600e3),
];
/// No limit takes longer to reset.
const LONGEST_MS: f64 = 366.0 * 24.0 * 3_600e3;

/// The most of a server's sentence that shows.
const SENTENCE_CHARS: usize = 300;

/// When the quota resets: the time the server names, else the time from now
/// that it names. The time after which it would take another request
/// (`retryDelay`) is none, and neither is one that has passed.
pub(super) fn reset(text: &str, now_ms: u64) -> Option<u64> {
    let at = values(text, "quotaResetTimeStamp").find_map(quota::rfc3339_ms);
    let after = || {
        values(text, "quotaResetDelay")
            .find_map(duration_ms)
            .or_else(|| resets_in(text))
    };
    at.or_else(|| Some(now_ms + after()?))
        .filter(|at| *at > now_ms)
}

/// Whether the quota is used up: the error says so, or is of a spent resource
/// and no other reason, such as too many at once. That needs its reset beside
/// it, or the prompt `refused`.
pub(super) fn is_limit(text: &str, refused: bool, now_ms: u64) -> bool {
    let mut reasons = values(text, "reason").peekable();
    match reasons.peek() {
        Some(_) => reasons.any(|reason| reason == "QUOTA_EXHAUSTED"),
        None => text.contains("RESOURCE_EXHAUSTED") && (refused || reset(text, now_ms).is_some()),
    }
}

/// The server's sentence: `Error 400, Message: …, Status: …` or
/// `INVALID_ARGUMENT (code 400): …`. Nothing else in the step is for a person.
pub(super) fn sentence(text: &str) -> Option<String> {
    let go = || {
        let (_, rest) = text.split_once(", Message: ")?;
        Some(rest.split_once(", Status: ")?.0)
    };
    let status = || {
        let (_, rest) = text.split_once(" (code ")?;
        let (code, rest) = rest.split_once("): ")?;
        let is_code = code.len() == 3 && code.bytes().all(|b| b.is_ascii_digit());
        rest.split(char::is_control).next().filter(|_| is_code)
    };
    let sentence = single_line(go().or_else(status)?, SENTENCE_CHARS);
    (!sentence.is_empty()).then_some(sentence)
}

/// The values of `key`, in Go's form and in JSON.
fn values<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    text.match_indices(key).filter_map(move |(at, _)| {
        let rest = &text[at + key.len()..];
        let rest = rest.strip_prefix('"').unwrap_or(rest).trim_start();
        let rest = rest.strip_prefix(':')?.trim_start();
        let rest = rest.strip_prefix('"').unwrap_or(rest);
        rest.split(|c: char| c.is_whitespace() || "]},\"".contains(c))
            .next()
    })
}

/// `… Resets in 4m42s.`
fn resets_in(text: &str) -> Option<u64> {
    let (_, rest) = text.split_once("Resets in ")?;
    let word = rest
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | 'µ' | 'μ')))
        .next()?;
    duration_ms(word.strip_suffix('.').unwrap_or(word))
}

/// Go's `4m42s` or `3600.5s`, rounded up to a millisecond.
fn duration_ms(text: &str) -> Option<u64> {
    let (mut rest, mut ms) = (text, 0.0);
    while !rest.is_empty() {
        let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
        let (amount, unit) = rest.split_at(end);
        let amount: f64 = amount.parse().ok()?;
        let (name, each) = UNITS.iter().find(|(name, _)| unit.starts_with(*name))?;
        ms += amount * each;
        rest = &unit[name.len()..];
    }
    (ms > 0.0 && ms <= LONGEST_MS).then(|| ms.ceil() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_790_000_000_000;

    /// An error in Go's form, as T3 Code's tests have it.
    fn go(metadata: &str) -> String {
        format!(
            "Error 429, Message: Quota exhausted for test model., Status: RESOURCE_EXHAUSTED, Details: [map[@type:type.googleapis.com/google.rpc.RetryInfo retryDelay:42s] map[@type:type.googleapis.com/google.rpc.ErrorInfo domain:googleapis.com metadata:map[{metadata}] reason:QUOTA_EXHAUSTED]]"
        )
    }

    #[test]
    fn a_reset_is_the_quotas_own_and_ahead() {
        let json = "RESOURCE_EXHAUSTED (code 429): Quota exhausted.\u{1a}HTTP 429\n\n{\"error\": {\"details\": [{\"metadata\": {\n  \"quotaResetTimeStamp\": \"2026-11-09T01:05:00Z\",\n \"quotaResetDelay\": \"3600s\"}}]}}";
        let sentence = "Individual quota reached. Resets in 4m42s.";
        for (text, at) in [
            (
                go("quotaResetDelay:3600s quotaResetTimeStamp:2026-11-09T01:05:00Z"),
                Some(1_794_186_300_000),
            ),
            (json.into(), Some(1_794_186_300_000)),
            (
                go("quotaResetDelay:3600s quotaResetTimeStamp:soon"),
                Some(NOW + 3_600_000),
            ),
            (sentence.into(), Some(NOW + 282_000)),
            (format!("{sentence}\u{1a}more"), Some(NOW + 282_000)),
            // Only when to try again, a time that has passed, and none.
            (go(""), None),
            (go("quotaResetTimeStamp:2020-11-09T01:05:00Z"), None),
            ("Your limit will reset in 1 hour.".into(), None),
        ] {
            assert_eq!(reset(&text, NOW), at, "{text}");
        }
    }

    #[test]
    fn only_a_used_up_quota_is_the_limit() {
        let limit = |text: &str| is_limit(text, false, NOW);
        let refused = |text: &str| is_limit(text, true, NOW);
        assert!(limit(&go("")));
        assert!(limit("{\"reason\": \"QUOTA_EXHAUSTED\"}"));
        assert!(limit(
            "RESOURCE_EXHAUSTED (code 429): Individual quota reached. Resets in 4m42s."
        ));
        // Too many at once, and nothing that says when it is over.
        let often = go("quotaResetDelay:3s")
            .replace("reason:QUOTA_EXHAUSTED", "reason:RATE_LIMIT_EXCEEDED");
        assert!(!limit(&often) && !refused(&often));
        let spent = "RESOURCE_EXHAUSTED (code 429): Resource has been exhausted.";
        assert!(!limit(spent) && refused(spent));
        let invalid = "INVALID_ARGUMENT (code 400): Resets in 4m42s.";
        assert!(!limit(invalid) && !refused(invalid));
    }

    #[test]
    fn a_servers_sentence_is_cut_out_of_its_error() {
        for (text, says) in [
            (go("").as_str(), Some("Quota exhausted for test model.")),
            (
                "\u{12}7NOT_FOUND (code 404): Requested entity was not found.\u{1a}HTTP 404",
                Some("Requested entity was not found."),
            ),
            ("request failed: stream idle timeout", None),
            ("a call (code here): not a status", None),
        ] {
            assert_eq!(sentence(text).as_deref(), says, "{text}");
        }
    }

    #[test]
    fn a_duration_is_read_whole_or_not_at_all() {
        for (text, ms) in [
            ("42s", 42_000),
            ("1h0m0.5s", 3_600_500),
            ("1500µs", 2),
            ("250ms", 250),
        ] {
            assert_eq!(duration_ms(text), Some(ms), "{text}");
        }
        for text in [
            "", "0s", "4", "4m42", "4x", "soon", ".s", "4m42s.2", "99999h",
        ] {
            assert_eq!(duration_ms(text), None, "{text}");
        }
    }
}
