//! What a person is told when a talk cannot begin, or breaks.
//!
//! Their service's own words are never in it: they may repeat what was said.

use crate::problem::{Problem, Service, WayOut};
use crate::router::code_in;

/// The provider that talks when the settings name none.
pub const PROVIDER: &str = "openai";

/// A provider that can talk, by the name the router gives it.
pub fn service(id: &str, name: Option<&str>) -> Service {
    let ours = id == PROVIDER;
    let name = name.filter(|name| !name.is_empty() && *name != id);
    Service {
        id: id.to_string(),
        name: name.unwrap_or(if ours { "OpenAI" } else { id }).to_string(),
        url: ours.then(|| "https://platform.openai.com/settings/organization/api-keys".into()),
    }
}

/// Why it does not talk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// No worker of it is on the engine, or one from before it could.
    NoProvider,
    NoKey,
    KeyRefused,
    /// The key works, and may not use the model.
    NoModel,
    NoCredit,
    TooMany,
    Offline,
    /// Nobody said whether it can.
    Unknown,
    /// The link broke, and another did not open.
    Lost,
    /// The engine sent a talk that was open what the service or its provider
    /// does not take.
    Broke,
    /// Its safety filter.
    Refused,
    Failed,
}

pub fn problem(service: Service, why: Why) -> Problem {
    use WayOut::{Account, Again, Install, Key};
    let name = &service.name;
    let (code, message, ways_out): (_, _, &[WayOut]) = match why {
        Why::NoProvider => (
            "talk_no_provider",
            format!("Talking needs the {name} provider on this engine, up to date."),
            &[Install],
        ),
        Why::NoKey => (
            "talk_no_key",
            format!("{name} has no key yet. Add one to talk: a ChatGPT plan does not serve."),
            &[Key],
        ),
        Why::KeyRefused => (
            "talk_key_refused",
            format!("{name} did not accept your key. Check it, or type another."),
            &[Key, Account],
        ),
        Why::NoModel => (
            "talk_no_model",
            format!(
                "Your {name} key can't use the model that talks. Allow it in your account, or use another key."
            ),
            &[Account, Key],
        ),
        Why::NoCredit => (
            "talk_no_credit",
            format!("Your {name} account has no credits left for this."),
            &[Account, Again],
        ),
        Why::TooMany => (
            "talk_rate_limited",
            format!(
                "{name} is getting too many requests from your account. Wait a little and try again."
            ),
            &[Again],
        ),
        Why::Offline => (
            "talk_offline",
            format!("The engine could not reach {name}. Check its connection and try again."),
            &[Again],
        ),
        Why::Unknown => (
            "talk_unknown",
            format!("{name} did not say whether you can talk now. Try again."),
            &[Again],
        ),
        Why::Lost => (
            "talk_lost",
            format!("The connection to {name} was lost. What was said is in the side chat."),
            &[Again],
        ),
        Why::Broke => (
            "talk_broke",
            format!(
                "The engine sent {name} something it does not take, and the talk ended. What was said is in the side chat."
            ),
            &[Again],
        ),
        Why::Refused => (
            "talk_refused",
            format!(
                "{name} ended the talk by its safety rules. What was said is in the side chat."
            ),
            &[Again],
        ),
        Why::Failed => (
            "talk_failed",
            format!("{name} could not talk now. Try again."),
            &[Again],
        ),
    };
    let ways_out = ways_out
        .iter()
        .copied()
        .filter(|way| *way != Account || service.url.is_some())
        .collect();
    Problem {
        service: Some(service),
        ways_out,
        ..Problem::new(code, message, &[])
    }
}

/// Why, by the code in an error of `router::talk`.
pub fn why(error: &str) -> Why {
    match code_in(error) {
        Some("provider/not_configured" | "provider/config" | "router/not_configured") => Why::NoKey,
        Some("provider/auth_expired" | "router/provider_auth_expired") => Why::KeyRefused,
        Some("provider/model_not_found" | "provider/permission_denied") => Why::NoModel,
        Some("provider/quota_exceeded") => Why::NoCredit,
        Some("provider/rate_limited" | "router/provider_rate_limited") => Why::TooMany,
        Some("provider/upstream_transient" | "provider/upstream") => Why::Offline,
        Some(
            "router/no_speech_provider" | "router/unknown_provider" | "router/provider_unavailable",
        ) => Why::NoProvider,
        // No router, or one of before.
        None if error.contains("function_not_found") => Why::NoProvider,
        _ => Why::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_failure_names_its_way_out_and_repeats_nothing_of_the_service() {
        for (error, code, way) in [
            (
                "provider/not_configured: no key",
                "talk_no_key",
                WayOut::Key,
            ),
            (
                "provider/auth_expired: sk-1 is wrong",
                "talk_key_refused",
                WayOut::Key,
            ),
            (
                "x: provider/model_not_found: no gpt",
                "talk_no_model",
                WayOut::Account,
            ),
            (
                "provider/quota_exceeded: pay",
                "talk_no_credit",
                WayOut::Account,
            ),
            (
                "router/no_speech_provider: none",
                "talk_no_provider",
                WayOut::Install,
            ),
            (
                "function_not_found: router::talk",
                "talk_no_provider",
                WayOut::Install,
            ),
            (
                "provider/upstream_transient: late",
                "talk_offline",
                WayOut::Again,
            ),
            // Before a talk opened: nothing was said, and none ended.
            ("provider/invalid_input: x", "talk_failed", WayOut::Again),
            ("boom sk-1", "talk_failed", WayOut::Again),
        ] {
            let told = problem(service("openai", None), why(error));
            assert_eq!(told.code, code, "{error}");
            assert_eq!(told.ways_out[0], way, "{error}");
            assert!(told.message.contains("OpenAI") && !told.message.contains("sk-1"));
        }
        // A button that opens nothing is no way out.
        let told = problem(service("other", Some("Other")), Why::NoModel);
        assert_eq!(told.ways_out, [WayOut::Key]);
        assert!(told.message.contains("Other"));
    }
}
