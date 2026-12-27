//! The adapter over tmux, without an engine: tmux's shapes in, the
//! facade's out. The fixtures are checked against tmux's own golden
//! schemas, so a change of tmux's wire shows here. What needs calls is in
//! `tests/accounts_engine.rs`.

use serde_json::{Value, json};

use super::calls::{CallError, refusal};
use super::tmux::*;
use super::wire::*;
use super::{HarnessError, Offered, owner_error};

const NOW: u64 = 1_766_300_000_000;

fn tmux_schema(function_id: &str, side: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tmux/tests/golden/schemas")
        .join(format!("{}.json", function_id.replace("::", ".")));
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    golden[side].clone()
}

#[track_caller]
fn assert_is_tmuxs(function_id: &str, side: &str, value: &Value) {
    let schema = tmux_schema(function_id, side);
    let schema = jsonschema::JSONSchema::compile(&schema).unwrap();
    if let Err(errors) = schema.validate(value) {
        let errors: Vec<String> = errors.map(|error| error.to_string()).collect();
        panic!("not {function_id}'s {side}: {errors:?}");
    }
}

fn list_fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../tests/fixtures/accounts/tmux.accounts.list.json"
    ))
    .unwrap()
}

fn usage_fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../tests/fixtures/accounts/tmux.usage.read.json"
    ))
    .unwrap()
}

pub(super) fn snapshot(value: Value) -> Snapshot {
    assert_is_tmuxs(LIST_ID, "response_schema", &value);
    serde_json::from_value(value).unwrap()
}

fn frame() -> FamilyFrame {
    FamilyFrame {
        runs: vec!["iii".into(), "claude-code".into(), "tmux".into()],
        revision: 7,
        windows: true,
        sign_in: true,
    }
}

fn family(value: Value) -> Family {
    claude_family(
        &snapshot(value),
        &frame(),
        |id| u64::from(id == "personal") * 3,
        NOW,
    )
}

fn code_of(error: &HarnessError) -> Value {
    serde_json::from_str(&error.to_string()).unwrap()
}

// Prevents: tmux's words (`global`, `is_default`, `panes`, `logins`) on the
// facade's wire, or an account or window lost on the way (contract §2.1).
#[test]
fn tmuxs_list_becomes_the_claude_code_family() {
    let family = serde_json::to_value(family(list_fixture())).unwrap();
    assert_eq!(family["id"], "claude-code");
    assert_eq!(family["owner"], "tmux");
    assert_eq!(family["state"], "ready");
    assert_eq!(family["default"], "default");
    assert_eq!(family["sign_in"], json!(["paste_code"]));
    assert_eq!(
        family["can"],
        json!({ "add": true, "set_default": true, "update": true, "remove": true,
            "sign_out": false, "rules": true, "usage": true,
            "pin": ["conversation", "project", "window"] })
    );
    let far = 4_102_444_800_000_u64;
    assert_eq!(
        family["accounts"][0],
        json!({
            "id": "default", "name": "Studio", "color": "blue", "builtin": true,
            "email": "ana@studio.example", "organization": "Acme Studio", "plan": "max",
            "tier": "max_20x", "state": "ok",
            "usage": { "as_of_ms": NOW, "windows": [
                { "kind": "five_hour", "used_percent": 38.0, "resets_at_ms": far },
                { "kind": "week", "used_percent": 61.5, "resets_at_ms": far },
                { "kind": "week", "model": "Opus", "used_percent": 12.0, "resets_at_ms": far },
            ], "extra": { "enabled": true, "used_percent": 4.0 } },
            "used_by": { "conversations": 0, "windows": 2 },
            "folder": "~/.claude", "shared": [],
        })
    );
    let personal = &family["accounts"][1];
    assert_eq!(personal["builtin"], false);
    assert_eq!(personal["state"], "at_limit");
    assert_eq!(personal["token_expired"], true);
    assert_eq!(
        personal["used_by"],
        json!({ "conversations": 3, "windows": 1 })
    );
    assert_eq!(personal["usage"]["error"]["code"], "rate_limited");
    let client = &family["accounts"][2];
    assert_eq!(client["state"], "signed_out");
    assert_eq!(client["usage"], Value::Null);
    assert_eq!(client.get("email"), None);
    assert_eq!(
        family["sign_ins"],
        json!([{ "login_id": "login-client", "account": "client", "shape": "paste_code",
            "state": "waiting", "expires_at_ms": far }])
    );
    assert_eq!(family["switch"]["delay_s"], 0);
    assert_eq!(family["switch"]["history"].as_array().unwrap().len(), 1);
    assert_eq!(family["rules"]["at"], "week_90");
    assert_eq!(family["runs_as_root"], false);
}

// Prevents: a sign-in link in what agents read.
#[test]
fn no_family_carries_a_sign_in_link() {
    let text = serde_json::to_string(&family(list_fixture())).unwrap();
    for secret in ["secret-link", "https://", "\"url\"", "user_code"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}

// Prevents: a family drawn as ready with nobody signed in, or with no
// Claude Code on the computer.
#[test]
fn the_family_says_what_it_lacks() {
    let mut value = list_fixture();
    for account in value["accounts"].as_array_mut().unwrap() {
        account["signed_in"] = json!(false);
    }
    assert_eq!(family(value.clone()).state, FamilyState::SignIn);
    value["available"] = json!(false);
    let family = family(value);
    assert_eq!(family.state, FamilyState::Install);
    assert!(family.detail.is_some());
    assert_eq!(family.can, Can::default());
    let without = claude_without_tmux(&frame());
    assert_eq!(without.state, FamilyState::Install);
    assert_eq!(without.can, Can::default());
    let failing = claude_failing(&frame(), "owner_unavailable", "No answer.");
    assert_eq!(failing.state, FamilyState::Unavailable);
    assert_eq!(failing.error.unwrap().code, "owner_unavailable");
}

// Prevents: "sign in again" hidden behind a limit, or a limit that already
// reset still shown (D111's order).
#[test]
fn the_first_state_that_applies_is_the_accounts() {
    let full = |reset: Option<u64>, passed: bool| {
        let limit: Limit = serde_json::from_value(json!({
            "used_percent": 100.0, "resets_at_ms": reset, "reset_since_read": passed
        }))
        .unwrap();
        claude_usage(&ClaudeUsage {
            week: Some(limit),
            ..ClaudeUsage::default()
        })
    };
    let ahead = full(Some(NOW + 1), false);
    fn state(signed_in: bool, refused: bool, usage: &AccountUsage) -> AccountState {
        account_state(signed_in, refused, Some(usage), NOW)
    }
    assert_eq!(state(false, true, &ahead), AccountState::SignedOut);
    assert_eq!(state(true, true, &ahead), AccountState::NeedsSignIn);
    assert_eq!(state(true, false, &ahead), AccountState::AtLimit);
    assert_eq!(
        state(true, false, &full(Some(NOW), false)),
        AccountState::Ok
    );
    assert_eq!(
        state(true, false, &full(Some(NOW + 1), true)),
        AccountState::Ok
    );
    assert_eq!(state(true, false, &full(None, false)), AccountState::Ok);
    // A model's own week never puts the whole account at its limit.
    let model = claude_usage(&ClaudeUsage {
        week_opus: Some(Limit {
            used_percent: 100.0,
            resets_at_ms: Some(NOW + 1),
            reset_since_read: false,
        }),
        ..ClaudeUsage::default()
    });
    assert_eq!(model.windows[0].model.as_deref(), Some("Opus"));
    assert_eq!(state(true, false, &model), AccountState::Ok);
}

#[test]
fn codex_is_a_family_of_one_with_its_usage() {
    let value = usage_fixture();
    assert_is_tmuxs(USAGE_READ_ID, "response_schema", &value);
    let usage: UsageSnapshot = serde_json::from_value(value).unwrap();
    let family = codex_family(&usage.codex.unwrap(), &frame(), NOW);
    let family = serde_json::to_value(family).unwrap();
    assert_eq!(family["id"], "codex");
    assert_eq!(family["multi"], false);
    assert_eq!(family["default"], "default");
    assert_eq!(family["can"]["usage"], true);
    assert_eq!(family["can"]["pin"], json!([]));
    let usage = &family["accounts"][0]["usage"];
    assert_eq!(usage["plan"], "plus");
    assert_eq!(
        usage["credits"],
        json!({ "balance": "12.50", "unlimited": false })
    );
    assert_eq!(usage["windows"].as_array().unwrap().len(), 2);

    // tmux couldn't say: the family says why, with nothing to read or do.
    let failing = codex_failing(&frame(), "owner_unavailable", "Try again.");
    let failing = serde_json::to_value(failing).unwrap();
    assert_eq!(failing["id"], "codex");
    assert_eq!(failing["state"], "unavailable");
    assert_eq!(
        failing["error"],
        json!({ "code": "owner_unavailable", "message": "Try again." })
    );
    assert_eq!(failing["accounts"], json!([]));
    assert_eq!(failing["can"]["usage"], false);
}

#[test]
fn an_unknown_usage_error_reads_as_unreadable() {
    let usage = claude_usage(&ClaudeUsage {
        error: Some("something_new".into()),
        ..ClaudeUsage::default()
    });
    assert_eq!(usage.error.unwrap().code, UsageErrorCode::Unreadable);
}

// Prevents: a code clients branch on lost in the SDK's wrapping, or a
// plain sentence with no code at all (contract §1.2, P47).
#[test]
fn tmuxs_errors_reach_the_client_with_a_code() {
    let blocked = refusal(
        "handler error: {\"code\":\"blocked\",\"message\":\"Close it.\",\"blocked_by\":[\"%4\"]}",
    );
    let error = code_of(&owner_error(GLOBAL_ID, blocked));
    assert_eq!(
        error,
        json!({ "code": "blocked", "message": "Close it.", "blocked_by": ["%4"] })
    );
    let sentence = refusal("handler error: There is already an account named \"Studio\".");
    let error = code_of(&owner_error(ADD_ID, sentence));
    assert_eq!(error["code"], "failed");
    assert_eq!(
        error["message"],
        "There is already an account named \"Studio\"."
    );
    // Braces that are no error object stay a sentence.
    assert_eq!(
        refusal("bad {json}"),
        CallError::Sentence("bad {json}".into())
    );
    for error in [
        CallError::Absent,
        CallError::Timeout,
        CallError::Bus("reset".into()),
    ] {
        let error = code_of(&owner_error(LIST_ID, error));
        assert_eq!(error["code"], "owner_unavailable");
        assert_eq!(error["retry"], true);
    }
}

// Prevents: a person told to try again, for ever, on a tmux too old to sign
// in, or offered it.
#[test]
fn a_tmux_too_old_is_told_from_none() {
    let registry = |ids: &[&str]| {
        let mut snapshot = crate::discovery::snapshot_of(Vec::new());
        snapshot.internal_ids = ids.iter().map(|id| id.to_string()).collect();
        snapshot
    };
    let lacks = |ids: &[&str]| Offered::of(&registry(ids)).lacks(LOGIN_START_ID);
    assert!(lacks(&[LIST_ID]));
    assert!(!lacks(&[LIST_ID, LOGIN_START_ID]));
    // No tmux, or one that joined after the registry was read.
    assert!(!lacks(&[]));

    let old = FamilyFrame {
        sign_in: false,
        ..frame()
    };
    let family = claude_family(&snapshot(list_fixture()), &old, |_| 0, NOW);
    assert!(family.sign_in.is_empty());
    assert!(!family.can.add);
    assert!(family.can.set_default);
}

// Prevents: a payload tmux refuses, or "the default account, even in a
// pinned project" lost on the way to it (D113).
#[test]
fn a_window_pin_is_tmuxs_pane_account() {
    let payloads = [
        (
            None,
            json!({ "pane": "%5", "account": "global", "over_project": false }),
        ),
        (
            Some("global"),
            json!({ "pane": "%5", "account": "global", "over_project": true }),
        ),
        (
            Some("personal"),
            json!({ "pane": "%5", "account": "personal" }),
        ),
    ];
    for (account, expected) in payloads {
        let payload = pane_account_payload("%5", account);
        assert_eq!(payload, expected);
        assert_is_tmuxs(PANE_ACCOUNT_ID, "request_schema", &payload);
    }
}

#[test]
fn pinned_panes_are_read_from_the_sessions() {
    let pane = |id: &str, claude: Value| json!({ "id": id, "cwd": "/srv/acme", "claude": claude });
    let sessions = json!({ "sessions": [{ "name": "acme", "windows": [{ "name": "api", "panes": [
        pane("%1", json!({ "account": "personal", "follow": "pinned" })),
        pane("%2", json!({ "account": "personal", "follow": "global" })),
        pane("%3", json!({ "account": null, "follow": "pinned" })),
        // Its project is the pin.
        pane(
            "%5",
            json!({ "account": "client", "follow": "pinned", "pinned_by": "project",
                "project_id": "prj_acme" }),
        ),
        { "id": "%4" },
    ] }] }] });
    assert_eq!(
        window_pins(&sessions),
        [WindowPin {
            pane: "%1".into(),
            name: "api".into(),
            folder: Some("/srv/acme".into()),
            session: Some("acme".into()),
            account: "personal".into(),
        }]
    );
    assert!(has_pane(&sessions, "%4"));
    assert!(!has_pane(&sessions, "%9"));
}

// Prevents: `null` (remove the pin) read as a forgotten field, or the other
// way round.
#[test]
fn a_pins_null_is_not_a_missing_account() {
    let read = |value: Value| serde_json::from_value::<PinRequest>(value).unwrap().account;
    let target = json!({ "project": "prj_1" });
    assert_eq!(
        read(json!({ "harness": "claude-code", "target": target })),
        None
    );
    assert_eq!(
        read(json!({ "harness": "claude-code", "target": target, "account": null })),
        Some(None)
    );
}

// Prevents: what the person typed kept in iii's traces, which mask a call's
// fields by their names.
#[test]
fn a_trace_masks_what_the_person_typed() {
    let schema = crate::surface::schema_value::<SignInInputRequest>();
    assert_eq!(
        schema["required"],
        json!(["harness", "login_id", "secret_value"])
    );
    assert_eq!(schema["properties"].get("value"), None);
    let payload = json!({ "harness": "claude-code", "login_id": "l", "secret_value": "demo#x" });
    let traced = iii_helpers::observability::redact(&payload);
    assert_eq!(traced["login_id"], "l");
    assert!(!traced.to_string().contains("demo#x"), "{traced}");
}

// Prevents: a sign-in's link or code, or a typed value, printed by a log's
// `{:?}`: those types have no `Debug` (D105).
#[test]
fn types_with_secrets_have_no_debug() {
    trait Probe {
        const DEBUG: bool = false;
    }
    impl<T> Probe for T {}
    struct Is<T>(std::marker::PhantomData<T>);
    #[allow(dead_code)]
    impl<T: std::fmt::Debug> Is<T> {
        const DEBUG: bool = true;
    }
    const {
        assert!(<Is<Account>>::DEBUG);
        assert!(!<Is<SignIn>>::DEBUG);
        assert!(!<Is<SignInInputRequest>>::DEBUG);
        assert!(!<Is<TmuxLogin>>::DEBUG);
        assert!(!<Is<Snapshot>>::DEBUG);
        assert!(!<Is<TmuxOverview>>::DEBUG);
        assert!(!<Is<LoginStarted>>::DEBUG);
    }
}

#[test]
fn only_a_question_about_a_chat_is_answered_with_one() {
    let list = |chat| {
        let list = ListResponse {
            contract: CONTRACT,
            harnesses: Vec::new(),
            chat,
        };
        serde_json::to_value(list).unwrap()
    };
    assert_eq!(list(None), json!({ "contract": 1, "harnesses": [] }));
    assert_eq!(list(Some(None))["chat"], Value::Null);
    assert!(list(Some(None)).as_object().unwrap().contains_key("chat"));
    let studio = ChatAccount {
        family: "codex".into(),
        account_id: "studio".into(),
    };
    assert_eq!(
        list(Some(Some(studio)))["chat"],
        json!({ "family": "codex", "account_id": "studio" })
    );
}
