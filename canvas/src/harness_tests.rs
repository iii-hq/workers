use super::*;

fn models() -> Value {
    json!({
        "providers": [
            { "id": "acme", "default_model": "big-1", "configured": false },
            { "id": "studio", "default_model": "mid-2", "configured": true, "available": true },
        ],
        "models": [
            { "id": "big-1", "provider": "acme" },
            { "id": "mid-2", "provider": "studio" },
            { "id": "big-1", "provider": "studio" },
        ],
    })
}

fn picked(id: &str, group: &str) -> (Option<String>, Option<String>) {
    (Some(id.to_string()), Some(group.to_string()))
}

#[test]
fn a_new_conversation_starts_on_a_model_it_can_use() {
    assert_eq!(choose(&models(), None).unwrap(), picked("mid-2", "studio"));
    // One of a group that says none of its own to begin with.
    let mut some = models();
    some["providers"][1]["default_model"] = Value::Null;
    assert_eq!(choose(&some, None).unwrap(), picked("mid-2", "studio"));
    // A harness that lists none picks its own.
    assert_eq!(choose(&json!({}), None).unwrap(), (None, None));
}

#[test]
fn a_model_is_named_alone_or_with_its_group() {
    let named = |name: &str| choose(&models(), Some(name));
    assert_eq!(named("big-1").unwrap(), picked("big-1", "acme"));
    assert_eq!(named("studio::big-1").unwrap(), picked("big-1", "studio"));
    for none in ["small-9", "acme::mid-2", "", "::"] {
        assert_eq!(named(none).unwrap_err().code, codes::NOT_FOUND, "{none:?}");
    }
}

fn new(harness: &str, account: Option<&str>) -> New {
    New {
        harness: harness.to_string(),
        account: account.map(str::to_string),
        model: None,
        folder: "/work/acme".to_string(),
        title: "Checkout".to_string(),
    }
}

#[test]
fn a_new_conversation_is_held_to_its_folder_and_may_call_what_the_app_lets_it() {
    let ask = beginning(&new("iii", None), None, picked("mid-2", "studio"), "Hello");
    let scope = json!({ "root": "/work/acme" });
    assert_eq!(ask["session"]["metadata"]["fs_scope"], scope);
    assert_eq!(ask["options"]["metadata"]["fs_scope"], scope);
    assert_eq!(ask["session"]["metadata"]["model"], "studio::mid-2");
    assert_eq!(
        (&ask["model"], &ask["provider"]),
        (&json!("mid-2"), &json!("studio"))
    );
    assert_eq!(ask["options"]["functions"]["allow"], json!(["*"]));
    let deny = ask["options"]["functions"]["deny"].as_array().unwrap();
    assert!(deny.contains(&json!("approval::*")), "{deny:?}");
    // One that picks its own model isn't told of one.
    let ask = beginning(&new("acp-painter", None), None, (None, None), "Hello");
    assert!(ask.get("model").is_none() && ask.get("provider").is_none());
}

#[test]
fn the_account_goes_where_its_harness_reads_it() {
    let of = |family| beginning(&new("x", Some("studio")), family, (None, None), "Hello");
    let of = |family| of(family)["session"]["metadata"].clone();
    assert_eq!(of(Some("claude-code"))["claude_account"], "studio");
    assert_eq!(of(Some("codex"))["accounts"], json!({ "codex": "studio" }));
    let none = of(None);
    assert!(none.get("accounts").is_none() && none.get("claude_account").is_none());
}

#[test]
fn a_harness_that_cant_begin_says_why() {
    let of = |row: Value| harness(&row, &[]).unwrap();
    assert_eq!(
        of(json!({ "id": "iii", "name": "iii", "state": "ready" })).trouble,
        None
    );
    let out = of(json!({ "id": "p", "name": "Painter", "state": "sign_in" }));
    assert_eq!(out.trouble.as_deref(), Some("Sign in to Painter first."));
    let out = of(json!({ "id": "p", "state": "install", "detail": "Run its installer" }));
    assert_eq!(
        (out.name.as_str(), out.trouble.as_deref()),
        ("p", Some("Run its installer"))
    );
    assert!(harness(&json!({ "name": "nameless" }), &[]).is_none());
}

#[test]
fn an_account_that_is_signed_out_isnt_offered() {
    let families = [
        json!({ "id": "claude-code", "default": "studio", "accounts": [
        { "id": "personal", "name": "Personal", "state": "needs_sign_in" },
        { "id": "studio", "name": "Studio", "state": "ready" },
        { "id": "client" },
    ] }),
    ];
    let row = json!({ "id": "claude-code", "state": "ready", "account_family": "claude-code" });
    let accounts = harness(&row, &families).unwrap().accounts;
    let said: Vec<_> = accounts
        .iter()
        .map(|account| (account.id.as_str(), account.name.as_str(), account.default))
        .collect();
    assert_eq!(
        said,
        [("studio", "Studio", true), ("client", "client", false)]
    );
}

#[test]
fn what_is_missing_is_told_apart_from_what_was_refused() {
    let remote = |code: &str, message: &str| Error::Remote {
        code: code.to_string(),
        message: message.to_string(),
        stacktrace: None,
    };
    let of = |error| understand("session::get", &error);
    let gone = of(remote(
        "function_not_found",
        "Function session::get not found",
    ));
    assert_eq!(gone.code, codes::OFFLINE);
    assert!(gone.message.contains("session-manager"), "{}", gone.message);
    let lacks = remote(
        "invocation_failed",
        "handler error: harness/dependency: the router isn't there",
    );
    let lacks = understand("harness::send", &lacks);
    assert_eq!(lacks.code, codes::OFFLINE);
    assert_eq!(lacks.message, "harness refused: the router isn't there");
    let refused = of(remote(
        "invocation_failed",
        "handler error: no such session\nand a long story",
    ));
    assert_eq!(
        (refused.code, refused.message.as_str()),
        (codes::FORBIDDEN, "session-manager refused: no such session")
    );
}
