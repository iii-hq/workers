//! An agent's answer that its account's limit is used up. Three signs are read, never
//! the words alone: ACP's "Quota exceeded" error
//! (<https://agentclientprotocol.com/rfds/quotas-and-limits>), Codex's own name for it,
//! which codex-acp sends before it knows that error, and Qwen Code's. An agent that only
//! says it, or answers a plain "too many requests", fails its turn like any other error.
//!
//! Each is a usage limit only with the time it resets. Codex says the same of a missing
//! plan, an empty balance and an API key's spend cap, with no time, and waiting fixes
//! none of those.

use std::time::SystemTime;

use serde_json::Value;

use crate::report::{Failure, FailureDetails};
use crate::rpc::RpcError;

mod times;

/// Still marked unstable in ACP's schema. An agent may send it without
/// advertising the `quota` capability.
pub const QUOTA_EXCEEDED: i64 = -32003;

/// Codex's name for it (`CodexErrorInfo`), in `data.codexErrorInfo`.
const CODEX_LIMIT: &str = "usageLimitExceeded";

/// The harness's code for a turn that ended on a used-up limit.
pub const USAGE_LIMIT_CODE: &str = "llm.usage_limit";

/// The words a turn fails with when its prompt failed with `error`, and what
/// it reports when that is a usage limit that resets; nothing for any other
/// error. `zone`: the agent's own `TZ`, which its times in words are in.
pub fn exceeded(error: &RpcError, zone: Option<&str>) -> Option<(String, Option<Failure>)> {
    let RpcError::Remote {
        code,
        message,
        data,
    } = error
    else {
        return None;
    };
    let data = data.as_ref();
    let text = |key: &str| data?.get(key)?.as_str();
    let codex = text("codexErrorInfo") == Some(CODEX_LIMIT);
    // codex-acp 2.13.0 puts Codex's sentence there, and "Internal error" in front.
    let codexs = text("message").filter(|said| codex && !said.trim().is_empty());
    let message = codexs.unwrap_or(message);
    let resets_at_ms = if *code == QUOTA_EXCEEDED || codex {
        let named = text("resetsAt").and_then(times::rfc3339_ms);
        // The agent doesn't inherit the worker's `TZ`. In another zone its words are
        // another time than they seem, so they name none.
        let ours = std::env::var("TZ").ok();
        named.or_else(|| {
            let same = zone == ours.as_deref();
            same.then(|| times::codex_ms(message, SystemTime::now()))?
        })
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// An agent in the worker's own time zone.
    fn exceeded(error: &RpcError) -> Option<(String, Option<Failure>)> {
        super::exceeded(error, std::env::var("TZ").ok().as_deref())
    }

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

    #[cfg(unix)]
    #[test]
    fn codexs_limit_resets_when_its_sentence_says() {
        let words = "You've hit your usage limit. Try again at Dec 27th, 2026 6:49 AM.";
        let named = json!({"message": words, "codexErrorInfo": CODEX_LIMIT});
        for error in [
            // codex-acp 2.13.0 and 2.18.0.
            remote(-32603, "Internal error", Some(named)),
            remote(QUOTA_EXCEEDED, words, None),
        ] {
            let (said, failure) = exceeded(&error).unwrap();
            let failure = failure.expect("it resets");
            assert_eq!(
                (said.as_str(), failure.code.as_str()),
                (words, USAGE_LIMIT_CODE)
            );
            let resets_at_ms = failure.details.unwrap().resets_at_ms;
            assert_eq!(
                Some(resets_at_ms),
                times::codex_ms(words, SystemTime::now())
            );
        }
        // Its clock isn't the worker's: the words stay, without a time.
        let elsewhere = super::exceeded(&remote(QUOTA_EXCEEDED, words, None), Some("Mars/Base"));
        assert_eq!(elsewhere, Some((words.to_string(), None)));
        // No plan, or no credits: nothing resets.
        let later = "You've hit your usage limit. Upgrade to Plus or try again later.";
        let named = json!({"message": later, "codexErrorInfo": CODEX_LIMIT});
        let said = exceeded(&remote(-32603, "Internal error", Some(named)));
        assert_eq!(said, Some((later.to_string(), None)));
        // The same words with another name are another error.
        let named = json!({"message": words, "codexErrorInfo": "serverOverloaded"});
        assert_eq!(exceeded(&remote(-32603, words, Some(named))), None);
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
            // Only words.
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
}
