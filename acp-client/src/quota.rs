//! ACP's "Quota exceeded" error: the account an agent runs on can't pay for
//! the prompt (<https://agentclientprotocol.com/rfds/quotas-and-limits>). Qwen
//! Code says the same in a field of its own. Those two are the only signs read
//! here: an agent that only says it in words, or answers a plain "too many
//! requests", fails its turn like any other error.
//!
//! Either is a usage limit only with the time it resets. codex-acp sends the
//! code for a missing plan, an empty balance and an API key's spend cap too,
//! with no reset, and waiting fixes none of those.

use serde_json::Value;

use crate::report::{Failure, FailureDetails};
use crate::rpc::RpcError;

/// Still marked unstable in ACP's schema. An agent may send it without
/// advertising the `quota` capability.
pub const QUOTA_EXCEEDED: i64 = -32003;

/// The harness's code for a turn that ended on a used-up limit.
pub const USAGE_LIMIT_CODE: &str = "llm.usage_limit";

/// The words a turn fails with when its prompt failed with `error`, and what
/// it reports when that is a usage limit that resets; nothing for any other
/// error.
pub fn exceeded(error: &RpcError) -> Option<(String, Option<Failure>)> {
    let RpcError::Remote {
        code,
        message,
        data,
    } = error
    else {
        return None;
    };
    let data = data.as_ref();
    let resets_at_ms = if *code == QUOTA_EXCEEDED {
        data.and_then(|data| data.get("resetsAt"))
            .and_then(Value::as_str)
            .and_then(rfc3339_ms)
    } else {
        qwen_reset(data?)?
    };
    let failure = resets_at_ms.map(|resets_at_ms| Failure {
        code: USAGE_LIMIT_CODE.to_string(),
        retryable: false,
        details: Some(FailureDetails {
            usage_limit: true,
            resets_at_ms,
        }),
    });
    // Only the sentence: the data is ids and a time, not for a person.
    let words = match message.trim() {
        "" => "The agent's account has no quota left.",
        sentence => sentence,
    };
    Some((words.to_string(), failure))
}

/// The reset in a Qwen Code error whose `data.subscriptionQuota` says the
/// subscription's credits are used up, if it names one (`resetAt`, unix
/// seconds); nothing when the error isn't that. Qwen Code sets the field only
/// for its subscription's own answer, never for a rate limit.
fn qwen_reset(data: &Value) -> Option<Option<u64>> {
    let quota = data.get("subscriptionQuota")?;
    if quota.get("type").and_then(Value::as_str) != Some("subscription_quota") {
        return None;
    }
    let seconds = quota.get("resetAt").and_then(Value::as_u64);
    Some(
        seconds
            .filter(|at| *at > 0)
            .and_then(|at| at.checked_mul(1000)),
    )
}

/// An RFC 3339 time (`2026-10-06T18:00:00Z`) in milliseconds since the epoch.
fn rfc3339_ms(text: &str) -> Option<u64> {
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

    fn remote(code: i64, message: &str, data: Option<Value>) -> RpcError {
        RpcError::Remote {
            code,
            message: message.into(),
            data,
        }
    }

    #[test]
    fn quota_exceeded_is_a_used_up_limit_with_its_reset() {
        let data =
            json!({"poolId": "plan", "meterId": "primary", "resetsAt": "2026-10-06T18:00:00Z"});
        let (words, failure) =
            exceeded(&remote(QUOTA_EXCEEDED, "5-hour limit reached", Some(data))).unwrap();
        assert_eq!(
            serde_json::to_value(failure).unwrap(),
            json!({"code": "llm.usage_limit", "retryable": false,
                "details": {"usage_limit": true, "resets_at_ms": 1_791_309_600_000_u64}})
        );
        assert_eq!(words, "5-hour limit reached");
    }

    #[test]
    fn without_a_readable_reset_only_the_words_are_left() {
        for data in [
            None,
            Some(Value::Null),
            Some(json!("soon")),
            Some(json!({"poolId": "plan"})),
            Some(json!({"resetsAt": null})),
            Some(json!({"resetsAt": 1_791_309_600})),
            Some(json!({"resetsAt": "tomorrow"})),
        ] {
            // A missing plan or an empty balance looks like this.
            let said = exceeded(&remote(QUOTA_EXCEEDED, "used up", data.clone()));
            assert_eq!(said, Some(("used up".to_string(), None)), "{data:?}");
        }
        let (words, _) = exceeded(&remote(QUOTA_EXCEEDED, " ", None)).unwrap();
        assert_eq!(words, "The agent's account has no quota left.");
    }

    #[test]
    fn qwen_codes_used_up_credits_are_a_limit() {
        let words = "You've used up your weekly credits.";
        let used_up = |quota: Value| {
            let data = json!({"details": words, "subscriptionQuota": quota});
            exceeded(&remote(-32603, words, Some(data)))
        };
        let quota =
            json!({"type": "subscription_quota", "memberType": "plus", "resetAt": 1_791_309_600});
        let (said, failure) = used_up(quota).unwrap();
        let failure = failure.unwrap();
        assert_eq!(failure.code, USAGE_LIMIT_CODE);
        assert_eq!(failure.details.unwrap().resets_at_ms, 1_791_309_600_000);
        assert_eq!(said, words);
        for reset in [json!(null), json!(0), json!(-5), json!("soon")] {
            let quota = json!({"type": "subscription_quota", "resetAt": reset});
            assert_eq!(used_up(quota), Some((words.to_string(), None)), "{reset}");
        }
        for quota in [json!(null), json!({}), json!({"type": "other"})] {
            assert_eq!(used_up(quota.clone()), None, "{quota}");
        }
    }

    #[test]
    fn no_other_error_is_a_limit_whatever_it_says() {
        for error in [
            // What codex-acp before 2.14.0 sends on version 2.
            remote(-32603, "You've hit your usage limit.", None),
            // What Gemini CLI sends for a busy moment and a used-up day alike.
            remote(429, "Rate limit exceeded. Try again later.", None),
            // Goose's empty prepaid balance: a bill, not a limit that resets.
            remote(
                -32603,
                "Please add credits.",
                Some(json!({"reason": "credits_exhausted"})),
            ),
            // ACP's "Overloaded", and its sign-in.
            remote(-32004, "Overloaded", None),
            remote(RpcError::AUTH_REQUIRED, "Authentication required", None),
            RpcError::Closed,
        ] {
            assert_eq!(exceeded(&error), None, "{error:?}");
        }
    }

    #[test]
    fn rfc3339_times_are_read_with_fractions_and_offsets() {
        for (text, ms) in [
            ("1970-01-01T00:00:00Z", 0),
            ("2000-02-29T23:59:59Z", 951_868_799_000),
            ("2026-10-06T18:00:00Z", 1_791_309_600_000),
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
            "2026-10-06",
            "2026-10-06T18:00:00",
            "2026-10-06T18:00:00.Z",
            "2026-10-06T18:00Z",
            "2026-13-06T18:00:00Z",
            "2026-10-06T25:00:00Z",
            "2026-10-06T18:00:00+2:00",
            "2026-10-06T18:00:00Zulu",
            "+026-10-06T18:00:00Z",
            "1969-12-31T23:59:59Z",
            "zwölf Uhr, wie immer",
        ] {
            assert_eq!(rfc3339_ms(text), None, "{text}");
        }
    }
}
