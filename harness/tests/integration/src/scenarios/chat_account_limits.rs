//! INT-083 — `harness::accounts::list { session_id }` names the account a chat
//! runs on, and follows its pin.
//!
//! A stand-in for the tmux worker lists two Claude Code accounts with a
//! reading each: `work`, the global, and `personal`. The chat's one turn runs
//! on `work`. Then the probe asks the harness which account the chat runs on,
//! pins the chat to `personal` (`harness::accounts::pin`), asks again, pins it
//! to `work`, and asks once more: each answer names the account the chat's
//! next turn takes, beside both readings, so a client that shows it can't show
//! the other's.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const ID: &str = "INT-083";
const MESSAGE: &str = "Say hello.";
const REPLY: &str = "Hello.";
const GLOBAL: &str = "work";
const OTHER: &str = "personal";
const LIST: &str = "harness::accounts::list";
const PIN: &str = "harness::accounts::pin";
const RESETS_AT_MS: u64 = 4_102_444_800_000;
/// The week's share each account has used.
const USED: [(&str, f64); 2] = [(GLOBAL, 61.5), (OTHER, 12.5)];

/// `tmux::accounts::list`, as the tmux worker answers it.
fn tmux_accounts() -> Value {
    let account = |(id, week): (&str, f64)| {
        let limit = |used_percent: f64| {
            json!({ "used_percent": used_percent, "resets_at_ms": RESETS_AT_MS,
                    "reset_since_read": false })
        };
        json!({
            "id": id, "name": id, "color": "blue", "dir": format!("/int-083/{id}"),
            "dir_display": format!("~/{id}"), "is_default": id == GLOBAL,
            "email": null, "organization": null, "plan": "max", "tier": null,
            "signed_in": true, "token_expired": false, "shared": [], "panes": 0,
            "usage": { "five_hour": limit(20.5), "week": limit(week), "week_opus": null,
                       "week_sonnet": null, "week_models": [], "extra": null,
                       "as_of_ms": 1_766_300_000_000_u64, "error": null }
        })
    };
    json!({
        "available": true, "managed": true, "global": GLOBAL, "runs_as_root": false,
        "accounts": USED.map(account),
        "rules": { "mode": "suggest", "at": "week_90", "five_hour": false,
                   "back_after_reset": false, "order": [] },
        "suggestion": null, "last_switch": null, "global_history": [],
        "pending_global": null, "switch_delay_s": 0, "logins": []
    })
}

/// The chat runs on `account`; both accounts are listed with their readings.
fn runs_on(account: &str) -> Value {
    let listed = USED.map(|(id, used_percent)| {
        json!({ "id": id, "usage": { "windows": [
            { "kind": "five_hour" },
            { "kind": "week", "used_percent": used_percent }
        ] } })
    });
    json!({
        "chat": { "family": "claude-code", "account_id": account },
        "harnesses": [{ "id": "claude-code", "default": GLOBAL, "accounts": listed }]
    })
}

pub(super) fn scenario() -> ScenarioFixture {
    let ask = json!({ "harness": "claude-code", "session_id": "{{session_id}}" });
    let pin = |account: Value| {
        json!({ "harness": "claude-code", "target": { "conversation": "{{session_id}}" },
                "account": account })
    };
    Scenario::new(
        ID,
        "chat-account-limits",
        "harness::accounts::list with a session_id names the account the chat's next turn takes, \
         beside the readings of both accounts, and follows the chat's pin.",
        ScenarioDriver::Direct,
        Model::claude_code("claude-opus-4-8"),
    )
    .stand_in_function("tmux::accounts::list", tmux_accounts())
    // The turn's: the probe's own reads and pins start none in the chat.
    .expect_traces(1)
    .send(Send::message(MESSAGE).idempotency_key("{{run_id}}:integration-083"))
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex("(?s).+")
                    .messages_exact([Message::user(MESSAGE)])
                    .without_tools()
                    .provider_options_subset(json!({ "claude-code": { "account": GLOBAL } })),
            )
            .respond(Response::text(REPLY, 8, 2)),
    )
    .probe_after_matching(1, LIST, ask.clone(), runs_on(GLOBAL))
    .probe_after_matching(
        1,
        PIN,
        pin(json!(OTHER)),
        json!({ "effective": { "account": OTHER, "source": "conversation" } }),
    )
    .probe_after_matching(1, LIST, ask.clone(), runs_on(OTHER))
    .probe_after_matching(
        1,
        PIN,
        pin(json!(GLOBAL)),
        json!({ "effective": { "account": GLOBAL, "source": "conversation" } }),
    )
    .probe_after_matching(1, LIST, ask, runs_on(GLOBAL))
    // A chat nobody knows runs on none, and that is an answer.
    .probe_after_matching(
        1,
        LIST,
        json!({ "session_id": "{{run_id}}-unknown" }),
        json!({ "contract": 1, "chat": null }),
    )
    .verify(|run| {
        run.expect_assistant_texts([REPLY])?;
        anyhow::ensure!(
            run.status["account"] == json!({ "id": GLOBAL, "source": "global" }),
            "the turn did not run on the global account: {}",
            run.status
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_before_and_after_each_pin() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.stand_in_functions.len(), 1);
        assert_eq!(fixture.expected_turn_statuses, ["completed"]);
        let asked: Vec<_> = fixture
            .probe_actions
            .iter()
            .map(|action| action.function_id.as_str())
            .collect();
        assert_eq!(asked, [LIST, PIN, LIST, PIN, LIST, LIST]);
        assert!(
            fixture
                .probe_actions
                .iter()
                .all(|action| action.expected_output.is_some())
        );
    }
}
