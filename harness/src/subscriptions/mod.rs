//! Agent-facing observers (harness.md § Subscriptions).
//!
//! The agent OBSERVES by calling `harness::observe`, which the harness
//! INTERCEPTS (see [`crate::functions::observe::invoke`]) to build a durable
//! binding on any observable function (`state::on-changed`, `cron::on-tick`,
//! `harness::on-timer`, or any other worker's function) and create ONE
//! observer aimed at the delivery hop (`harness::observer::deliver`, metadata
//! `__binding`). A delivery either injects a `user`-role notification into
//! the owning session — starting (idle) or steering (running) a turn — or
//! dispatches a plain, policy-checked function call. A binding never starts
//! an agent. Nothing parks: notifications are non-blocking; only approval
//! holds park.
//!
//! There is no harness-owned emit: iii delivers every call of a function to
//! its observers, so "emitting" is just calling whatever already produces the
//! event — e.g. for an ad-hoc signal, observe `state::on-changed` filtered on
//! a key and have the signaller call the existing `state::set`.

use crate::functions::observer_deliver::PUBLISH_FN;

pub mod fired;

/// Internal `session::on-deleted` observer id.
pub const ON_SESSION_DELETED_ID: &str = "harness::on-session-deleted";
pub const ON_SESSION_DELETED_DESC: &str =
    "Internal: drop a deleted session's observers. Not called directly.";

/// Internal `session::on-settled-changed` observer id.
pub const ON_SESSION_SETTLED_ID: &str = "harness::on-session-settled";
pub const ON_SESSION_SETTLED_DESC: &str = "Internal: open a settled conversation again in which something still waits for the person. Not called directly.";

/// Functions the agent may NOT observe, in any shape: the harness's own
/// functions (turn events, hook points, internal handlers) — all but
/// `harness::on-timer`, the deadline agents set for themselves. A session
/// notified of its own turn ending would notify itself forever, and a child's
/// end reaches its parent through the harness-owned child report
/// (`harness::child-report`, which this rule also keeps agents from
/// observing) — never through an observer on its turns. The agent's post-turn validator is observed through its
/// own path before this rule applies.
pub fn is_forbidden_source(function_id: &str) -> bool {
    function_id.starts_with("harness::") && function_id != crate::timer::ON_TIMER_FN
}

/// Whether an observer of `function_id` hears what others asked of it and what
/// they got: any function but an event. It goes by the name: a worker's events are
/// called `W::on-<event>` and exist to be observed, as `publish` does. Of the
/// harness's own there are only the timer and its child reports.
pub fn hears_others_calls(function_id: &str) -> bool {
    let name = function_id.rsplit("::").next().unwrap_or(function_id);
    !(name.starts_with("on-") || function_id == PUBLISH_FN || function_id.starts_with("harness::"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forbids_harness_functions_but_the_timer() {
        assert!(is_forbidden_source("harness::on-turn-completed"));
        assert!(is_forbidden_source("harness::hook::on-pre-generate"));
        assert!(is_forbidden_source("harness::notify_agent"));
        assert!(is_forbidden_source("harness::child-report"));
        assert!(!is_forbidden_source("harness::on-timer"));
        assert!(!is_forbidden_source("cron::on-tick"));
        assert!(!is_forbidden_source("publish"));
        assert!(!is_forbidden_source("approval::on-pending-resolved"));
    }

    #[test]
    fn an_event_is_nobodys_call() {
        for event in [
            "cron::on-tick",
            "whatsapp::cloud::on-events",
            "laptop::state::on-changed",
            crate::timer::ON_TIMER_FN,
            "harness::child-report",
            "publish",
        ] {
            assert!(!hears_others_calls(event), "{event}");
        }
        for function in [
            "session::messages-tail",
            "database::query",
            "on-call::list",
            "x::publish",
        ] {
            assert!(hears_others_calls(function), "{function}");
        }
    }
}
