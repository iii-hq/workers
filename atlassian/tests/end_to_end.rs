//! The worker as the program it is, on an engine with the real `secrets`. There is no Atlassian here: no setting can
//! lead the program to a stand-in, so this checks everything up to its door. `support/live.rs` says what it needs.
mod support;

use atlassian::error::codes;
use atlassian::functions::ids;
use iii_sdk::Error;
use serde_json::{Value, json};
use support::live::{Live, call};

const TOKEN: &str = "ATATT-made-up-token";

fn refused(answer: Result<Value, Error>) -> (String, String) {
    match answer {
        Err(Error::Remote { code, message, .. }) => (code, message),
        other => panic!("not refused: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_site_is_set_up_and_a_call_gets_as_far_as_its_token() {
    let Some(mut live) = Live::start().await else {
        return;
    };
    live.worker("secrets", &[]);
    live.run(env!("CARGO_BIN_EXE_atlassian").as_ref(), &[]);
    let person = live.client("iii-cli:call");
    live.until(&person, "secrets::list", |_| true).await;
    let empty = |status: &Value| status["sites"] == json!([]);
    live.until(&person, ids::STATUS, empty).await;
    let (code, _) = refused(call(&person, ids::GET, json!({ "issue": "WEB-1" })).await);
    assert_eq!(code, codes::UNKNOWN_SITE);

    // A token in the settings is refused, and stands in no answer.
    let set = |token: &str| {
        let site = json!({ "address": "example.atlassian.net", "email": "ana@example.com", "token": token });
        json!({ "id": "atlassian", "value": { "sites": { "example": site } } })
    };
    call(&person, "configuration::set", set(TOKEN))
        .await
        .unwrap();
    let has_problem = |status: &Value| status["settings_problem"].is_string();
    let status = live.until(&person, ids::STATUS, has_problem).await;
    assert!(!status.to_string().contains(TOKEN), "{status}");

    // Nobody has stored the token yet.
    call(
        &person,
        "configuration::set",
        set("secret://ATLASSIAN_TOKEN"),
    )
    .await
    .unwrap();
    let is_missing = |status: &Value| status["sites"][0]["error"]["code"] == codes::TOKEN_MISSING;
    live.until(&person, ids::STATUS, is_missing).await;
    let (code, message) = refused(call(&person, ids::GET, json!({ "issue": "WEB-1" })).await);
    assert_eq!(code, codes::TOKEN_MISSING);
    assert!(message.contains("store it"), "{message}");

    // Stored, and not for this worker.
    let manager = live.home().join(".config/iii/secrets/manager.token");
    let secret = json!({
        "name": "ATLASSIAN_TOKEN", "value": TOKEN, "consumers": ["somebody-else"],
        "manager_token": std::fs::read_to_string(manager).unwrap().trim(),
    });
    call(&person, "secrets::set", secret).await.unwrap();
    let (code, message) = refused(call(&person, ids::GET, json!({ "issue": "WEB-1" })).await);
    assert_eq!(code, codes::TOKEN_MISSING);
    assert!(message.contains("consumer"), "{message}");

    // What doesn't hold is refused before any token is asked for.
    for (id, payload) in [
        (ids::GET, json!({ "issue": "../WEB-1" })),
        (ids::GET, json!({})),
        (ids::UPDATE, json!({ "issue": "WEB-1" })),
        (
            ids::COMMENT,
            json!({ "issue": "WEB-1", "body": "x", "visibility": { "kind": "role", "name": "Developers" } }),
        ),
    ] {
        let (code, message) = refused(call(&person, id, payload).await);
        assert_eq!(code, codes::INVALID_REQUEST, "{id}: {message}");
    }
    let log = std::fs::read_to_string(live.log()).unwrap();
    assert!(
        !log.contains(TOKEN) && !log.contains("ana@example.com"),
        "{log}"
    );
}
