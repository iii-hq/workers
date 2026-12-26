//! `tailscale::keys::*` against a stand-in API: a key's value never comes back.

mod stand_in;

use std::time::Duration;

use serde_json::{Value, json};
use stand_in::{World, hook_token, world};
use tailscale::functions::keys::{self, CreateInput, KeyInput, KeyType, ListInput};
use wiremock::matchers::{body_json, method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

const VALUE: &str = "tskey-auth-k123-VALUE";
const MAY_EXIST: &str = "the key may have been created";

fn auth_key(name: &str) -> CreateInput {
    CreateInput {
        store_as: name.into(),
        key_type: KeyType::Auth,
        description: Some("hub".into()),
        reusable: false,
        ephemeral: false,
        preauthorized: true,
        tags: vec!["tag:hub".into()],
        scopes: vec![],
        expiry_seconds: Some(3600),
        consumers: vec![],
    }
}

fn oauth_client(name: &str) -> CreateInput {
    CreateInput {
        key_type: KeyType::Client,
        preauthorized: false,
        scopes: vec!["devices:core".into()],
        expiry_seconds: None,
        ..auth_key(name)
    }
}

fn key_id(id: &str) -> KeyInput {
    KeyInput { key_id: id.into() }
}

fn new_key() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "id": "k123",
        "keyType": "auth",
        "key": VALUE,
        "created": "2026-12-08T10:00:00Z",
        "expires": "2026-12-08T11:00:00Z",
        "capabilities": {"devices": {"create": {"preauthorized": true, "tags": ["tag:hub"]}}},
    }))
}

/// Answers `POST /keys` with `answer`, and expects exactly `times` of them.
async fn on_create(w: &World, answer: ResponseTemplate, times: u64) {
    Mock::given(method("POST"))
        .and(path("/api/v2/tailnet/-/keys"))
        .respond_with(answer)
        .expect(times)
        .mount(&w.server)
        .await;
}

fn stored(w: &World, name: &str) -> Option<(String, Vec<String>)> {
    w.engine.lock().unwrap().secrets.get(name).cloned()
}

#[tokio::test]
async fn a_new_key_is_stored_and_only_its_reference_returned() {
    let w = world(hook_token(), |_| {}).await;
    Mock::given(method("POST"))
        .and(path("/api/v2/tailnet/-/keys"))
        .and(body_json(json!({
            "keyType": "auth",
            "description": "hub",
            "expirySeconds": 3600,
            "capabilities": {"devices": {"create": {
                "reusable": false, "ephemeral": false, "preauthorized": true, "tags": ["tag:hub"],
            }}},
        })))
        .respond_with(new_key())
        .expect(1)
        .mount(&w.server)
        .await;

    let created = keys::create(&w.api, auth_key("HUB_AUTH_KEY"))
        .await
        .unwrap();
    assert_eq!(created.secret, "secret://HUB_AUTH_KEY");
    assert_eq!(created.key.id, "k123");
    assert_eq!(created.key.preauthorized, Some(true));
    assert!(!serde_json::to_string(&created).unwrap().contains("VALUE"));
    assert_eq!(
        stored(&w, "HUB_AUTH_KEY").unwrap(),
        (VALUE.to_string(), vec!["tailscale".to_string()])
    );
}

#[tokio::test]
async fn a_new_oauth_client_is_stored_the_same_way() {
    let w = world(hook_token(), |_| {}).await;
    Mock::given(method("POST"))
        .and(path("/api/v2/tailnet/-/keys"))
        .and(body_json(json!({
            "keyType": "client",
            "description": "hub",
            "scopes": ["devices:core"],
            "tags": ["tag:hub"],
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "c1", "keyType": "client", "key": "tskey-client-c1-VALUE",
            "scopes": ["devices:core"], "tags": ["tag:hub"],
        })))
        .expect(1)
        .mount(&w.server)
        .await;
    let created = keys::create(&w.api, oauth_client("HUB_CLIENT"))
        .await
        .unwrap();
    assert_eq!(created.key.key_type.as_deref(), Some("client"));
    assert_eq!(created.key.tags, ["tag:hub"]);
    assert_eq!(created.key.reusable, None);
    assert!(!serde_json::to_string(&created).unwrap().contains("VALUE"));
    assert_eq!(stored(&w, "HUB_CLIENT").unwrap().0, "tskey-client-c1-VALUE");
}

#[tokio::test]
async fn nothing_is_created_from_a_request_that_cannot_be_kept_or_honoured() {
    let w = world(hook_token(), |_| {}).await;
    w.engine
        .lock()
        .unwrap()
        .secrets
        .insert("TAKEN".into(), ("old".into(), vec!["tailscale".into()]));
    let cases = [
        (auth_key("TAKEN"), "secret_exists:"),
        (auth_key("9 bad name"), "invalid_request:"),
        (
            CreateInput {
                tags: vec!["hub".into()],
                ..auth_key("A")
            },
            "invalid_request:",
        ),
        (
            CreateInput {
                scopes: vec!["all".into()],
                ..auth_key("A")
            },
            "invalid_request:",
        ),
        (
            CreateInput {
                scopes: vec![],
                ..oauth_client("A")
            },
            "invalid_request:",
        ),
        (
            CreateInput {
                expiry_seconds: Some(3600),
                ..oauth_client("A")
            },
            "invalid_request:",
        ),
        (
            CreateInput {
                consumers: vec!["two words".into()],
                ..auth_key("A")
            },
            "invalid_request:",
        ),
        (
            CreateInput {
                consumers: (0..64).map(|n| format!("worker-{n}")).collect(),
                ..auth_key("A")
            },
            "invalid_request:",
        ),
    ];
    for (input, code) in cases {
        let error = keys::create(&w.api, input).await.unwrap_err();
        assert!(error.starts_with(code), "{error}");
    }
    assert!(w.server.received_requests().await.unwrap().is_empty());
    assert_eq!(stored(&w, "TAKEN").unwrap().0, "old");
    assert!(stored(&w, "A").is_none());
}

#[tokio::test]
async fn other_consumers_take_the_manager_token_before_a_key_is_created() {
    const TOKEN: &str = "made-up-manager-token-0123456789abcdef";
    let shared = || CreateInput {
        consumers: vec!["installer".into()],
        ..auth_key("HUB_AUTH_KEY")
    };
    let folder = std::env::temp_dir().join(format!("tailscale-keys-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("manager.token");
    let status =
        |file: &std::path::Path| json!({"manager": {"token_source": "file", "token_file": file}});

    let w = world(hook_token(), |_| {}).await;
    on_create(&w, new_key(), 1).await;
    {
        let mut engine = w.engine.lock().unwrap();
        engine.manager_token = Some(TOKEN.into());
        engine.secrets_status = status(&file);
    }
    // The token file is not there yet.
    let error = keys::create(&w.api, shared()).await.unwrap_err();
    assert!(error.starts_with("secret_forbidden:"), "{error}");
    assert!(w.server.received_requests().await.unwrap().is_empty());

    std::fs::write(&file, TOKEN).unwrap();
    let created = keys::create(&w.api, shared()).await;
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(created.unwrap().secret, "secret://HUB_AUTH_KEY");
    assert_eq!(
        stored(&w, "HUB_AUTH_KEY").unwrap().1,
        ["tailscale", "installer"]
    );
}

#[tokio::test]
async fn nothing_is_created_while_secrets_cannot_store_it() {
    let w = world(hook_token(), |_| {}).await;
    w.engine.lock().unwrap().no_secrets_worker = true;
    let error = keys::create(&w.api, auth_key("A")).await.unwrap_err();
    assert!(error.starts_with("secret_unavailable:"), "{error}");
    w.engine.lock().unwrap().no_secrets_worker = false;
    for key in [
        json!({"ok": false, "reason": "missing"}),
        json!({"ok": false}),
    ] {
        w.engine.lock().unwrap().secrets_status = json!({ "key": key });
        let error = keys::create(&w.api, auth_key("A")).await.unwrap_err();
        assert!(error.starts_with("secret_unavailable:"), "{error}");
    }
    assert!(w.server.received_requests().await.unwrap().is_empty());

    // An empty vault has no key file yet: the first value creates it.
    on_create(&w, new_key(), 1).await;
    w.engine.lock().unwrap().secrets_status =
        json!({"key": {"ok": false, "reason": "no_master_key"}});
    keys::create(&w.api, auth_key("A")).await.unwrap();
    assert_eq!(stored(&w, "A").unwrap().0, VALUE);
}

#[tokio::test]
async fn a_secrets_worker_without_a_manager_token_still_shares() {
    let w = world(hook_token(), |_| {}).await;
    on_create(&w, new_key(), 1).await;
    w.engine.lock().unwrap().secrets_status = json!({ "count": 0 });
    let input = CreateInput {
        consumers: vec!["installer".into()],
        ..auth_key("HUB_AUTH_KEY")
    };
    keys::create(&w.api, input).await.unwrap();
    assert_eq!(
        stored(&w, "HUB_AUTH_KEY").unwrap().1,
        ["tailscale", "installer"]
    );
}

#[tokio::test]
async fn an_answer_that_leaves_the_outcome_open_says_so_and_is_not_repeated() {
    let broken = format!(r#"{{"id": "k123", "key": "{VALUE}""#);
    for (what, answer) in [
        (
            "malformed",
            ResponseTemplate::new(200).set_body_raw(broken, "application/json"),
        ),
        ("empty", ResponseTemplate::new(200)),
        ("5xx", ResponseTemplate::new(502)),
        ("timeout", new_key().set_delay(Duration::from_secs(5))),
    ] {
        let w = world(hook_token(), |api| api.timeout_ms = 1_000).await;
        on_create(&w, answer, 1).await;
        let error = keys::create(&w.api, auth_key("HUB_AUTH_KEY"))
            .await
            .unwrap_err();
        assert!(error.contains(MAY_EXIST), "{what}: {error}");
        assert!(!error.contains("VALUE"), "{what}: {error}");
        assert!(stored(&w, "HUB_AUTH_KEY").is_none(), "{what}");
    }
}

#[tokio::test]
async fn a_refusal_does_not_claim_a_key_may_exist() {
    let w = world(hook_token(), |_| {}).await;
    let refusal = ResponseTemplate::new(403).set_body_json(json!({"message": "missing scope"}));
    on_create(&w, refusal, 1).await;
    let error = keys::create(&w.api, auth_key("HUB_AUTH_KEY"))
        .await
        .unwrap_err();
    assert!(error.starts_with("forbidden:"), "{error}");
    assert!(!error.contains(MAY_EXIST), "{error}");
}

#[tokio::test]
async fn a_request_that_never_left_does_not_claim_a_key_may_exist() {
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let w = world(hook_token(), |api| {
        api.base_url = format!("http://{closed}")
    })
    .await;
    let error = keys::create(&w.api, auth_key("HUB_AUTH_KEY"))
        .await
        .unwrap_err();
    assert!(error.starts_with("unavailable:"), "{error}");
    assert!(!error.contains(MAY_EXIST), "{error}");
}

#[tokio::test]
async fn a_key_whose_value_is_not_kept_is_named() {
    let without_value = ResponseTemplate::new(200).set_body_json(json!({ "id": "k123" }));
    let store_error = Some(format!("remote error (TIMEOUT): {VALUE}"));
    for (answer, store_error) in [(without_value, None), (new_key(), store_error)] {
        let w = world(hook_token(), |_| {}).await;
        on_create(&w, answer, 1).await;
        w.engine.lock().unwrap().store_error = store_error;
        let error = keys::create(&w.api, auth_key("HUB_AUTH_KEY"))
            .await
            .unwrap_err();
        assert!(error.contains("k123"), "{error}");
        assert!(error.contains("keys::delete"), "{error}");
        assert!(!error.contains("VALUE"), "{error}");
    }
}

#[tokio::test]
async fn a_name_taken_while_the_key_was_created_is_not_taken_for_the_key() {
    for (readers, code) in [
        (vec!["other"], "secret_forbidden:"),
        (vec!["other", "tailscale"], "secret_exists:"),
    ] {
        let w = world(hook_token(), |_| {}).await;
        on_create(&w, new_key(), 1).await;
        w.engine.lock().unwrap().name_race = Some(readers.into_iter().map(Into::into).collect());
        let error = keys::create(&w.api, auth_key("HUB_AUTH_KEY"))
            .await
            .unwrap_err();
        assert!(error.starts_with(code), "{error}");
        assert!(error.contains("the new key was not kept"), "{error}");
        assert!(error.contains("k123"), "{error}");
        assert!(!error.contains("VALUE"), "{error}");
        assert_eq!(stored(&w, "HUB_AUTH_KEY").unwrap().0, "theirs");
    }
}

#[tokio::test]
async fn when_the_store_answer_is_lost_what_is_stored_decides() {
    for (taken_by, code) in [
        (None, None),
        (
            Some(vec!["other", "tailscale"]),
            Some(("secret_exists:", "the new key was not kept")),
        ),
        // A refusal to read it proves nothing: right after a reconnect the secrets worker
        // does not know this worker yet.
        (
            Some(vec!["other"]),
            Some(("secret_unavailable:", "holds the new key is unknown")),
        ),
    ] {
        let w = world(hook_token(), |_| {}).await;
        on_create(&w, new_key(), 1).await;
        {
            let mut engine = w.engine.lock().unwrap();
            engine.answer_lost = Some("invocation timed out".into());
            engine.name_race = taken_by.map(|by| by.into_iter().map(Into::into).collect());
        }
        let created = keys::create(&w.api, auth_key("HUB_AUTH_KEY")).await;
        match code {
            None => assert_eq!(created.unwrap().secret, "secret://HUB_AUTH_KEY"),
            Some((code, says)) => {
                let error = created.unwrap_err();
                assert!(error.starts_with(code), "{error}");
                assert!(error.contains(says), "{error}");
                assert!(error.contains("k123"), "{error}");
                assert!(
                    !error.contains("theirs") && !error.contains("VALUE"),
                    "{error}"
                );
            }
        }
    }
}

#[tokio::test]
async fn an_answer_that_breaks_off_is_judged_by_its_status() {
    use std::io::{Read, Write};
    for (status, may_exist) in [(200, true), (403, false)] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut chunk = [0; 4096];
            // The body is JSON and comes last.
            while !request.ends_with(b"}") {
                let read = stream.read(&mut chunk).unwrap();
                assert_ne!(read, 0, "the request broke off");
                request.extend_from_slice(&chunk[..read]);
            }
            let head = "Content-Type: application/json\r\nContent-Length: 100";
            write!(stream, "HTTP/1.1 {status} X\r\n{head}\r\n\r\n{{").unwrap();
        });
        let w = world(hook_token(), |api| {
            api.base_url = format!("http://{address}")
        })
        .await;
        let error = keys::create(&w.api, auth_key("HUB_AUTH_KEY"))
            .await
            .unwrap_err();
        assert!(error.contains("answer failed"), "{status}: {error}");
        assert_eq!(error.contains(MAY_EXIST), may_exist, "{status}: {error}");
    }
}

#[tokio::test]
async fn listing_and_get_never_show_a_value() {
    let w = world(hook_token(), |_| {}).await;
    let client =
        json!({"id": "k2", "keyType": "client", "scopes": ["devices:core"], "secret": "LEAK2"});
    Mock::given(method("GET"))
        .and(path("/api/v2/tailnet/-/keys"))
        .and(query_param("all", "true"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "keys": [
                {"id": "k1", "keyType": "auth", "description": "a", "key": "tskey-auth-LEAK"},
                client,
                {"id": "k3"},
            ]
        })))
        .mount(&w.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/tailnet/-/keys/k2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(client))
        .mount(&w.server)
        .await;
    let listed = keys::list(&w.api, ListInput { all: true }).await.unwrap();
    assert_eq!(listed.keys.len(), 3);
    assert_eq!(listed.keys[1].scopes, ["devices:core"]);
    // What the API leaves out is unknown, not a default.
    assert_eq!(listed.keys[2].key_type, None);
    assert_eq!(listed.keys[2].reusable, None);
    assert_eq!(listed.keys[2].invalid, None);
    let got = keys::get(&w.api, key_id("k2")).await.unwrap();
    assert_eq!(got.key_type.as_deref(), Some("client"));
    let shown: Value = json!([listed, got]);
    assert!(!shown.to_string().contains("LEAK"), "{shown}");
}

#[tokio::test]
async fn an_answer_without_keys_is_an_error_not_an_empty_list() {
    for body in [
        None,
        Some(json!({})),
        Some(json!({ "keys": null })),
        Some(json!({ "keys": [{}] })),
    ] {
        let w = world(hook_token(), |_| {}).await;
        let answer = match &body {
            Some(body) => ResponseTemplate::new(200).set_body_json(body),
            None => ResponseTemplate::new(200),
        };
        Mock::given(method("GET"))
            .respond_with(answer)
            .mount(&w.server)
            .await;
        let listed = keys::list(&w.api, ListInput { all: true }).await;
        let error = listed.unwrap_err();
        assert!(error.starts_with("api_error:"), "{body:?}: {error}");
        let error = keys::get(&w.api, key_id("k1")).await.unwrap_err();
        assert!(error.starts_with("api_error:"), "{body:?}: {error}");
    }
}

#[tokio::test]
async fn no_keys_is_an_empty_list() {
    let w = world(hook_token(), |_| {}).await;
    Mock::given(method("GET"))
        .and(path("/api/v2/tailnet/-/keys"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "keys": [] })))
        .mount(&w.server)
        .await;
    let listed = keys::list(&w.api, ListInput { all: true }).await.unwrap();
    assert!(listed.keys.is_empty());
}

#[tokio::test]
async fn a_refused_value_is_not_repeated() {
    let w = world(hook_token(), |_| {}).await;
    let refused = "not usable/here";
    let errors = [
        keys::get(&w.api, key_id(refused)).await.unwrap_err(),
        keys::delete(&w.api, key_id(refused)).await.unwrap_err(),
        keys::create(&w.api, auth_key(refused)).await.unwrap_err(),
        keys::create(
            &w.api,
            CreateInput {
                tags: vec![refused.into()],
                ..auth_key("A")
            },
        )
        .await
        .unwrap_err(),
        keys::create(
            &w.api,
            CreateInput {
                consumers: vec![refused.into()],
                ..auth_key("A")
            },
        )
        .await
        .unwrap_err(),
    ];
    for error in errors {
        assert!(error.starts_with("invalid_request:"), "{error}");
        assert!(!error.contains(refused), "{error}");
    }
}

#[tokio::test]
async fn delete_names_the_key() {
    let w = world(hook_token(), |_| {}).await;
    Mock::given(method("DELETE"))
        .and(path("/api/v2/tailnet/-/keys/k1"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&w.server)
        .await;
    let deleted = keys::delete(&w.api, key_id("k1")).await.unwrap();
    assert!(deleted.deleted);
    assert_eq!(deleted.key_id, "k1");
}

#[tokio::test]
async fn a_key_given_in_another_field_is_refused_without_repeating_it() {
    let w = world(hook_token(), |_| {}).await;
    let mut errors = vec![
        keys::get(&w.api, key_id(VALUE)).await.unwrap_err(),
        keys::delete(&w.api, key_id(VALUE)).await.unwrap_err(),
    ];
    let pasted = || vec![VALUE.to_string()];
    for input in [
        auth_key(VALUE),
        CreateInput {
            description: Some(format!("for {VALUE}")),
            ..auth_key("A")
        },
        CreateInput {
            tags: pasted(),
            ..auth_key("A")
        },
        CreateInput {
            scopes: pasted(),
            ..oauth_client("A")
        },
        CreateInput {
            consumers: pasted(),
            ..auth_key("A")
        },
    ] {
        errors.push(keys::create(&w.api, input).await.unwrap_err());
    }
    for error in errors {
        assert!(
            error.contains("not the key") || error.contains("a key's value"),
            "{error}"
        );
        assert!(!error.contains("VALUE"), "{error}");
    }
    assert!(w.server.received_requests().await.unwrap().is_empty());
}
