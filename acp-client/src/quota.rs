//! A used-up usage limit: how the harness takes it, and how the person reads
//! it.

use crate::report::{Failure, FailureDetails};
use crate::rpc::RpcError;
use crate::uploads::civil_from_days;

/// The harness's code for a turn that ended on a used-up limit.
pub(crate) const USAGE_LIMIT_CODE: &str = "llm.usage_limit";

const MINUTE_MS: u64 = 60_000;

/// The words a turn of `agent` fails with at its limit, and what it reports.
/// Without a time for the reset both leave it out.
pub(crate) fn used_up(agent: &str, resets_at_ms: Option<u64>) -> (String, Failure) {
    let reset = resets_at_ms
        .map(|at| format!(" It resets on {}.", minute(at)))
        .unwrap_or_default();
    let failure = Failure {
        code: USAGE_LIMIT_CODE.to_string(),
        retryable: false,
        details: Some(FailureDetails {
            usage_limit: true,
            resets_at_ms,
        }),
    };
    (format!("{agent}'s usage limit is reached.{reset}"), failure)
}

/// What a turn fails with whose agent told of a limit in its error's `data`,
/// as iii's own adapters do: `usage_limit`, false where trying again helps,
/// and `resets_at_ms` when that is known. The words stay the agent's.
pub(crate) fn told(error: &RpcError) -> Option<(String, Option<Failure>)> {
    let RpcError::Remote {
        message,
        data: Some(data),
        ..
    } = error
    else {
        return None;
    };
    let usage_limit = data["usage_limit"].as_bool()?;
    let resets_at_ms = data["resets_at_ms"].as_u64();
    let reset = resets_at_ms.map(|at| format!(" It resets on {}.", minute(at)));
    let failure = usage_limit.then(|| Failure {
        code: USAGE_LIMIT_CODE.to_string(),
        retryable: false,
        details: Some(FailureDetails {
            usage_limit,
            resets_at_ms,
        }),
    });
    let words = message.trim();
    let words = match reset {
        Some(reset) => format!("{}{reset}", sentence(words)),
        None => words.to_string(),
    };
    Some((words, failure))
}

/// `words` with an end, so that another sentence can follow.
pub(crate) fn sentence(words: &str) -> String {
    match words.ends_with(['.', '!', '?', '…']) {
        true => words.to_string(),
        false => format!("{words}."),
    }
}

/// The first full minute that isn't before `ms`: `2026-11-09 at 01:05 UTC`.
fn minute(ms: u64) -> String {
    let minutes = ms.div_ceil(MINUTE_MS);
    let (year, month, day) = civil_from_days((minutes / (24 * 60)) as i64);
    let (hour, minute) = (minutes / 60 % 24, minutes % 60);
    format!("{year:04}-{month:02}-{day:02} at {hour:02}:{minute:02} UTC")
}

/// An RFC 3339 time (`2026-10-06T18:00:00Z`) in milliseconds since the epoch.
pub(crate) fn rfc3339_ms(text: &str) -> Option<u64> {
    let number = |from: usize, to: usize| -> Option<i64> {
        let part = text.get(from..to)?;
        let digits = part.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| part.parse().ok())?
    };
    let bytes = text.as_bytes();
    let marked = |at: usize, marks: &[u8]| bytes.get(at).is_some_and(|b| marks.contains(b));
    if !(marked(4, b"-")
        && marked(7, b"-")
        && marked(10, b"Tt ")
        && marked(13, b":")
        && marked(16, b":"))
    {
        return None;
    }
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut rest = 19;
    let mut millis = 0;
    if marked(rest, b".") {
        let digits = bytes[rest + 1..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        let kept = digits.min(3);
        millis = number(rest + 1, rest + 1 + kept)? * 10_i64.pow(3 - kept as u32);
        rest += 1 + digits;
    }
    let offset_minutes = match text.get(rest..)? {
        "Z" | "z" => 0,
        zone if zone.len() == 6 && marked(rest, b"+-") && marked(rest + 3, b":") => {
            let ahead = number(rest + 1, rest + 3)? * 60 + number(rest + 4, rest + 6)?;
            if marked(rest, b"-") { -ahead } else { ahead }
        }
        _ => return None,
    };
    let seconds = days_from_civil(year, month, day) * 86_400
        + hour * 3600
        + (minute - offset_minutes) * 60
        + second;
    u64::try_from(seconds * 1000 + millis).ok()
}

/// The day counted from 1970-01-01 (Howard Hinnant's `days_from_civil`); the
/// other way round is `uploads::civil_from_days`.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_limit_an_adapter_tells_of_keeps_its_words() {
        let error = |data: serde_json::Value| RpcError::Remote {
            code: -32603,
            message: "Usage limit exceeded".into(),
            data: Some(data),
        };
        let used = json!({"usage_limit": true, "resets_at_ms": 1_794_186_300_000_u64});
        let (words, failure) = told(&error(used)).unwrap();
        assert!(
            words.starts_with("Usage limit exceeded. It resets on 2026-11-09 at"),
            "{words}"
        );
        let failure = failure.unwrap();
        assert_eq!(
            (failure.code.as_str(), failure.retryable),
            (USAGE_LIMIT_CODE, false)
        );
        assert_eq!(
            failure.details.unwrap().resets_at_ms,
            Some(1_794_186_300_000)
        );
        // Busy for now: no used-up limit, and no JSON in the words.
        let busy = told(&error(json!({"usage_limit": false}))).unwrap();
        assert_eq!(busy, ("Usage limit exceeded".to_string(), None));
        assert_eq!(told(&error(json!({"details": "x"}))), None);
    }

    #[test]
    fn a_used_up_limit_names_its_reset_only_when_it_is_known() {
        let (words, failure) = used_up("Fake", Some(1_794_186_300_000));
        assert_eq!(
            words,
            "Fake's usage limit is reached. It resets on 2026-11-09 at 01:05 UTC."
        );
        assert_eq!(
            serde_json::to_value(failure).unwrap(),
            json!({"code": "llm.usage_limit", "retryable": false,
                "details": {"usage_limit": true, "resets_at_ms": 1_794_186_300_000_u64}})
        );
        let (words, failure) = used_up("Fake", None);
        assert_eq!(words, "Fake's usage limit is reached.");
        assert_eq!(
            serde_json::to_value(failure).unwrap()["details"],
            json!({"usage_limit": true})
        );
        // Never a minute that is too early.
        assert_eq!(minute(1_794_186_300_001), "2026-11-09 at 01:06 UTC");
    }

    #[test]
    fn rfc3339_times_are_read_with_fractions_and_offsets() {
        for (text, ms) in [
            ("1970-01-01T00:00:00Z", 0),
            ("2000-02-29T23:59:59Z", 951_868_799_000),
            ("2026-10-06t18:00:00z", 1_791_309_600_000),
            ("2026-10-06T18:00:00.5Z", 1_791_309_600_500),
            ("2026-10-06T18:00:00.123456Z", 1_791_309_600_123),
            ("2026-10-06T20:00:00+02:00", 1_791_309_600_000),
            ("2026-10-06T12:30:00-05:30", 1_791_309_600_000),
        ] {
            assert_eq!(rfc3339_ms(text), Some(ms), "{text}");
        }
        for text in [
            "",
            "soon",
            "2026-10-06",
            "2026-10-06T18:00:00",
            "2026-10-06T18:00:00.Z",
            "2026-13-06T18:00:00Z",
            "2026-10-06T25:00:00Z",
            "2026-10-06T18:00:00+2:00",
            "2026-10-06T18:00:00Zulu",
            "1969-12-31T23:59:59Z",
            "zwölf Uhr, wie immer",
        ] {
            assert_eq!(rfc3339_ms(text), None, "{text}");
        }
    }
}
