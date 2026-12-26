//! The cloud client and `connect`, against wiremock.

mod support;

use std::sync::Arc;

use iii_cloud::cloud::Req;
use iii_cloud::connect::{connect, device_name};
use iii_cloud::error::CloudError;
use iii_cloud::types::*;
use serde_json::json;
use support::live::{as_agent, as_person};
use support::{Fake, Harness, harness};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str =
    "iii_0123456789abcdef_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const TEAM: &str = "11111111-1111-4111-8111-111111111111";
const ENV: &str = "22222222-2222-4222-8222-222222222222";

fn env_body() -> serde_json::Value {
    json!({"id": ENV, "project_id": "p", "name": "production", "production": true, "branch": "main", "manifest": "worker-compose.yaml", "url": null, "settings": {}})
}

async fn key_connected(server: &MockServer) -> support::Harness {
    Mock::given(method("GET"))
        .and(path("/api/v1/keys/self"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"team_id": TEAM, "environment_id": ENV, "project_id": "p", "permissions": ["read", "deploy"]})))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/environments/{ENV}")))
        .and(header("authorization", format!("Bearer {KEY}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(env_body()))
        .mount(server)
        .await;
    let h = harness(
        &server.uri(),
        Arc::new(Fake::default()).with_secret("MY_KEY", KEY),
    );
    let conn = connect(
        &h.ctx,
        ConnectRequest::ApiKey {
            secret: "MY_KEY".into(),
            team_id: None,
            environment_id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(conn.status, ConnStatus::Connected);
    h
}

#[tokio::test]
async fn a_key_connects_with_the_secret_name_alone_and_the_cloud_tells_the_ids() {
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    let conn = h.ctx.conn().await;
    let key = conn.api_key.unwrap();
    assert_eq!(
        (
            key.team_id.as_str(),
            key.environment_id.as_str(),
            key.secret.as_str()
        ),
        (TEAM, ENV, "MY_KEY")
    );
    assert_eq!(conn.method, Some(Method::ApiKey));
    // The key is in no record: the store holds the secret's name only.
    let state = std::fs::read_to_string(h.ctx.store.dir().join("state.json")).unwrap();
    assert!(!state.contains(KEY));
    assert_eq!(h.fake.kinds(), vec!["connection:true"]);
}

#[tokio::test]
async fn an_older_cloud_without_keys_self_falls_back_to_the_ids_sent() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/keys/self"))
        .respond_with(
            ResponseTemplate::new(404).set_body_json(json!({"code": "NOT_FOUND", "message": "no"})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/environments/{ENV}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(env_body()))
        .mount(&server)
        .await;
    let h = harness(
        &server.uri(),
        Arc::new(Fake::default()).with_secret("MY_KEY", KEY),
    );
    // No ids: the browser is the way.
    let err = connect(
        &h.ctx,
        ConnectRequest::ApiKey {
            secret: "MY_KEY".into(),
            team_id: None,
            environment_id: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "KEY_SIGN_IN_UNAVAILABLE");
    let conn = connect(
        &h.ctx,
        ConnectRequest::ApiKey {
            secret: "MY_KEY".into(),
            team_id: Some(TEAM.into()),
            environment_id: Some(ENV.into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(conn.api_key.unwrap().environment_id, ENV);
}

#[tokio::test]
async fn an_older_cloud_that_refuses_the_route_with_a_401_also_falls_back() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/keys/self"))
        .respond_with(ResponseTemplate::new(401).set_body_json(
            json!({"code": "UNAUTHENTICATED", "message": "This API key can't call this route."}),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/environments/{ENV}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(env_body()))
        .mount(&server)
        .await;
    let h = harness(
        &server.uri(),
        Arc::new(Fake::default()).with_secret("MY_KEY", KEY),
    );
    let conn = connect(
        &h.ctx,
        ConnectRequest::ApiKey {
            secret: "MY_KEY".into(),
            team_id: Some(TEAM.into()),
            environment_id: Some(ENV.into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(conn.status, ConnStatus::Connected);
}

#[tokio::test]
async fn a_rejected_key_and_a_wrong_environment_have_their_own_codes() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/keys/self"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"code": "UNAUTHENTICATED", "message": "Bad key."})),
        )
        .mount(&server)
        .await;
    let h = harness(
        &server.uri(),
        Arc::new(Fake::default()).with_secret("MY_KEY", KEY),
    );
    let err = connect(
        &h.ctx,
        ConnectRequest::ApiKey {
            secret: "MY_KEY".into(),
            team_id: None,
            environment_id: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "KEY_REJECTED");

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/keys/self"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/environments/{ENV}")))
        .respond_with(
            ResponseTemplate::new(404).set_body_json(json!({"code": "NOT_FOUND", "message": "x"})),
        )
        .mount(&server)
        .await;
    let h = harness(
        &server.uri(),
        Arc::new(Fake::default()).with_secret("MY_KEY", KEY),
    );
    let err = connect(
        &h.ctx,
        ConnectRequest::ApiKey {
            secret: "MY_KEY".into(),
            team_id: Some(TEAM.into()),
            environment_id: Some(ENV.into()),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "KEY_WRONG_ENVIRONMENT");
}

#[tokio::test]
async fn a_cloud_without_keys_self_says_key_sign_in_is_unavailable_and_ids_still_work() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/keys/self"))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_json(json!({"code": "NOT_FOUND", "message": "No such API endpoint."})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/environments/{ENV}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(env_body()))
        .mount(&server)
        .await;
    let fake = Arc::new(Fake::default()).with_secret("MY_KEY", KEY);
    let h = harness(&server.uri(), fake.clone());
    let req = |ids: bool| ConnectRequest::ApiKey {
        secret: "MY_KEY".into(),
        team_id: ids.then(|| TEAM.into()),
        environment_id: ids.then(|| ENV.into()),
    };
    let err = connect(&h.ctx, req(false)).await.unwrap_err();
    assert_eq!(err.code, "KEY_SIGN_IN_UNAVAILABLE");
    assert_eq!(
        err.fix.as_deref(),
        Some(
            "call iii-cloud::connect with method browser, or send team_id and environment_id with the key"
        )
    );
    // With the ids the old path still connects, and nothing is deleted.
    let conn = connect(&h.ctx, req(true)).await.unwrap();
    assert_eq!(conn.status, ConnStatus::Connected);
    // The worker never touches the vault's secrets: only the page deletes what it stored.
    assert!(
        fake.calls
            .lock()
            .unwrap()
            .iter()
            .all(|(f, _)| f != "secrets::delete")
    );
}

#[tokio::test]
async fn writes_carry_an_idempotency_key_and_if_match_and_the_auth_header() {
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    Mock::given(method("POST"))
        .and(path("/api/v1/thing"))
        .and(header("authorization", format!("Bearer {KEY}").as_str()))
        .and(header("if-match", "fp1"))
        .and(header("idempotency-key", "idem-1"))
        .and(body_json(json!({"a": 1})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"ok": true})))
        .expect(1)
        .mount(&server)
        .await;
    let mut req = Req::post("/thing", json!({"a": 1}));
    req.if_match = Some("fp1".into());
    req.idempotency_key = Some("idem-1".into());
    assert_eq!(h.ctx.call(&req).await.unwrap(), json!({"ok": true}));
    // Without a key given, a v4 UUID is sent.
    Mock::given(method("POST"))
        .and(path("/api/v1/other"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    h.ctx.call(&Req::post("/other", json!({}))).await.unwrap();
    let sent = server.received_requests().await.unwrap();
    let other = sent
        .iter()
        .find(|r| r.url.path() == "/api/v1/other")
        .unwrap();
    let key = other
        .headers
        .get("idempotency-key")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(uuid_like(key), "{key}");
}

fn uuid_like(s: &str) -> bool {
    s.len() == 36 && s.matches('-').count() == 4
}

/// An answer without an end doesn't fill this worker's memory.
#[tokio::test]
async fn an_answer_longer_than_is_worth_keeping_is_refused() {
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    for (route, len) in [("large", 8 << 20), ("larger", 64 << 20)] {
        Mock::given(method("GET"))
            .and(path(format!("/api/v1/{route}")))
            .respond_with(ResponseTemplate::new(200).set_body_json("x".repeat(len)))
            .mount(&server)
            .await;
    }
    let told = h.ctx.call(&Req::get("/large")).await.unwrap();
    assert_eq!(told.as_str().unwrap().len(), 8 << 20);
    let e = h.ctx.call(&Req::get("/larger")).await.unwrap_err();
    assert_eq!(
        (e.message.as_str(), e.status),
        (iii_cloud::cloud::TOO_LONG, Some(200))
    );
}

#[tokio::test]
async fn the_error_envelope_becomes_cloud_error_with_status_and_fix() {
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/v1/boom"))
        .respond_with(ResponseTemplate::new(422).set_body_json(
            json!({"code": "VALIDATION_FAILED", "message": "Nope.", "fix": "Do this."}),
        ))
        .mount(&server)
        .await;
    let err = h.ctx.call(&Req::get("/boom")).await.unwrap_err();
    assert_eq!(err.code, "CLOUD_ERROR");
    assert_eq!(err.status, Some(422));
    assert_eq!(err.fix.as_deref(), Some("Do this."));
    assert!(err.message.contains("VALIDATION_FAILED"));
}

#[tokio::test]
async fn a_401_on_a_key_expires_the_connection_and_a_route_refusal_does_not() {
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/session-only"))
        .respond_with(ResponseTemplate::new(401).set_body_json(
            json!({"code": "UNAUTHENTICATED", "message": "This API key can't call this route."}),
        ))
        .mount(&server)
        .await;
    let mut put = Req::post("/session-only", json!({}));
    put.verb = Some(reqwest::Method::PUT);
    let err = h.ctx.call(&put).await.unwrap_err();
    assert_eq!(err.code, "NEEDS_BROWSER_SIGN_IN");
    assert_eq!(h.ctx.conn().await.status, ConnStatus::Connected);

    // The key is revoked: the route and the environment it was connected to both say 401.
    server.reset().await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/environments/{ENV}")))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"code": "UNAUTHENTICATED", "message": "Revoked."})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/revoked"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"code": "UNAUTHENTICATED", "message": "Revoked."})),
        )
        .mount(&server)
        .await;
    let err = h.ctx.call(&Req::get("/revoked")).await.unwrap_err();
    assert_eq!(err.code, "KEY_REJECTED");
    let conn = h.ctx.conn().await;
    assert_eq!(conn.status, ConnStatus::Expired);
    assert_eq!(conn.error.unwrap().code, "KEY_REJECTED");
    assert_eq!(h.fake.kinds(), vec!["connection:true", "connection:true"]);
    // Later calls say not connected.
    assert_eq!(
        h.ctx.call(&Req::get("/revoked")).await.unwrap_err().code,
        "NOT_CONNECTED"
    );
}

#[tokio::test]
async fn a_401_on_a_session_expires_it_as_not_connected() {
    let server = MockServer::start().await;
    let h = harness(
        &server.uri(),
        Arc::new(Fake::default()).with_secret("IIICLOUD_SESSION", "iiia_tok"),
    );
    let mut conn = Connection::signed_out(&server.uri());
    conn.status = ConnStatus::Connected;
    conn.method = Some(Method::Browser);
    h.ctx.set_connection(conn);
    Mock::given(method("GET"))
        .and(path("/api/v1/me"))
        .and(header("authorization", "Bearer iiia_tok"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"code": "UNAUTHENTICATED", "message": "Expired."})),
        )
        .mount(&server)
        .await;
    let err = h.ctx.call(&Req::get("/me")).await.unwrap_err();
    assert_eq!(err.code, "NOT_CONNECTED");
    assert_eq!(h.ctx.conn().await.status, ConnStatus::Expired);
}

/// A device removed in iii cloud: the machine finds out when someone looks at
/// its status, not only when it next needs iii cloud, and asks once a keep-alive.
#[tokio::test]
async fn a_removed_device_reads_as_signed_out_when_someone_looks() {
    let server = MockServer::start().await;
    let h = harness(
        &server.uri(),
        Arc::new(Fake::default()).with_secret("IIICLOUD_SESSION", "iiia_tok"),
    );
    let mut conn = Connection::signed_out(&server.uri());
    conn.status = ConnStatus::Connected;
    conn.method = Some(Method::Browser);
    h.ctx.set_connection(conn);
    Mock::given(method("GET"))
        .and(path("/api/v1/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "u1"})))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    let read = || iii_cloud::status::status(&h.ctx, StatusRequest::default());
    assert_eq!(
        read().await.unwrap().connection.status,
        ConnStatus::Connected
    );
    // Asked again at once: no second question.
    assert_eq!(
        read().await.unwrap().connection.status,
        ConnStatus::Connected
    );
    server.verify().await;
    // The person removes the device in iii cloud; a keep-alive later, a look finds it.
    Mock::given(method("GET"))
        .and(path("/api/v1/me"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"code": "UNAUTHENTICATED", "message": "Revoked."})),
        )
        .mount(&server)
        .await;
    tokio::time::sleep(h.ctx.secs(iii_cloud::fleet::KEEPALIVE_S + 1)).await;
    assert_eq!(read().await.unwrap().connection.status, ConnStatus::Expired);
}

/// Two engines on one host sign in as two devices with different names: the
/// name the machine shares under, not only the host's.
#[tokio::test]
async fn the_device_is_named_after_the_machine() {
    let server = MockServer::start().await;
    let fake = Arc::new(Fake::default());
    fake.on("control-plane::federation::get", |_| {
        Ok(json!({ "sharing": false, "machine_name": "Máquina A" }))
    });
    let h = harness(&server.uri(), fake);
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/device"))
        .and(body_json(
            json!({"name": "iii-cloud worker on Máquina A", "platform": "worker"}),
        ))
        .respond_with(device_start())
        .expect(1)
        .mount(&server)
        .await;
    let _ = connect(&h.ctx, ConnectRequest::Browser {}).await;
    server.verify().await;
}

// -------------------------------------------------------------- device flow

async fn wait_for(h: &support::Harness, want: ConnStatus) -> Connection {
    for _ in 0..300 {
        let c = h.ctx.conn().await;
        if c.status == want {
            return c;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!(
        "connection never became {want:?}: {:?}",
        h.ctx.conn().await.error
    );
}

fn device_start() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"device_code": "dc", "user_code": "ABCD-1234", "verification_uri": "https://cloud.test/device", "verification_uri_complete": "https://cloud.test/device?code=ABCD-1234", "expires_in": 600, "interval": 5}))
}

#[tokio::test]
async fn the_browser_flow_waits_backs_off_and_stores_the_token_only_in_the_vault() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path("/api/v1/auth/device")).and(body_json(json!({"name": device_name(&std::env::var("HOSTNAME").ok().or_else(|| std::fs::read_to_string("/proc/sys/kernel/hostname").ok().map(|h| h.trim().to_string())).unwrap_or_else(|| "this machine".into())), "platform": "worker"}))).respond_with(device_start()).mount(&server).await;
    // pending, then a 429, then the token.
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/device/token"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(json!({"code": "AUTHORIZATION_PENDING", "message": "wait"})),
        )
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/device/token"))
        .respond_with(
            ResponseTemplate::new(429)
                .set_body_json(json!({"code": "RATE_LIMITED", "message": "slow"})),
        )
        .up_to_n_times(1)
        .with_priority(2)
        .mount(&server)
        .await;
    Mock::given(method("POST")).and(path("/api/v1/auth/device/token")).and(body_json(json!({"device_code": "dc"}))).respond_with(ResponseTemplate::new(200).set_body_json(json!({"token": "iiia_secrettoken", "session_id": "s", "expires_at": "2027-02-01T00:00:00Z", "user": {"id": "u1", "email": "ada@example.test", "name": "Ada"}}))).with_priority(3).mount(&server).await;
    Mock::given(method("GET")).and(path("/api/v1/me")).and(header("authorization", "Bearer iiia_secrettoken")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"user": {"id": "u1", "email": "ada@example.test", "name": "Ada"}, "teams": [{"id": TEAM, "name": "Acme", "slug": "acme", "personal": false, "role": "owner"}]}))).mount(&server).await;
    let fake = Arc::new(Fake::default()).with_secret("IIICLOUD_SESSION", "old-token");
    let h = harness(&server.uri(), fake);
    let waiting = connect(&h.ctx, ConnectRequest::Browser {}).await.unwrap();
    assert_eq!(waiting.status, ConnStatus::Waiting);
    let device = waiting.device.unwrap();
    assert_eq!(device.user_code, "ABCD-1234");
    // The worker never builds a link with the code in it.
    assert_eq!(device.verification_uri, "https://cloud.test/device");
    let conn = wait_for(&h, ConnStatus::Connected).await;
    assert_eq!(conn.user.unwrap().email, "ada@example.test");
    assert_eq!(conn.teams[0].slug, "acme");
    assert_eq!(conn.expires_at.as_deref(), Some("2027-02-01T00:00:00Z"));
    assert!(conn.device.is_none());
    // Compare-and-set replaced the old value.
    assert_eq!(
        h.fake
            .secrets
            .lock()
            .unwrap()
            .get("IIICLOUD_SESSION")
            .unwrap(),
        "iiia_secrettoken"
    );
    // No record, event or file carries the token.
    let state = std::fs::read_to_string(h.ctx.store.dir().join("state.json")).unwrap();
    let events = serde_json::to_string(&*h.fake.events.lock().unwrap()).unwrap();
    assert!(!state.contains("iiia_secrettoken") && !events.contains("iiia_secrettoken"));
    assert_eq!(h.fake.kinds(), vec!["connection:false", "connection:true"]);
}

/// Signed in over the one before, who didn't sign out: what was read of a log for that one is forgotten.
#[tokio::test]
async fn another_sign_in_keeps_nothing_of_the_one_before() {
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    let signed = || h.ctx.crashes.lock().unwrap().signed;
    let first = signed();
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/device"))
        .respond_with(device_start())
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/device/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"token": "iiia_leos", "session_id": "s", "expires_at": "2027-02-01T00:00:00Z", "user": {"id": "u2", "email": "leo@example.test", "name": "Leo"}})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"user": {"id": "u2", "email": "leo@example.test", "name": "Leo"}, "teams": []}),
        ))
        .mount(&server)
        .await;
    connect(&h.ctx, ConnectRequest::Browser {}).await.unwrap();
    let conn = wait_for(&h, ConnStatus::Connected).await;
    assert_eq!(conn.method, Some(Method::Browser));
    let second = signed();
    assert!(second > first, "a browser over a key");
    let key = ConnectRequest::ApiKey {
        secret: "MY_KEY".into(),
        team_id: None,
        environment_id: None,
    };
    connect(&h.ctx, key).await.unwrap();
    assert!(signed() > second, "a key over a browser");
}

#[tokio::test]
async fn an_expired_device_code_ends_the_wait() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/device"))
        .respond_with(device_start())
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/device/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(
            json!({"code": "DEVICE_CODE_EXPIRED", "message": "This sign-in code has expired."}),
        ))
        .mount(&server)
        .await;
    let h = harness(&server.uri(), Arc::new(Fake::default()));
    connect(&h.ctx, ConnectRequest::Browser {}).await.unwrap();
    let conn = wait_for(&h, ConnStatus::Error).await;
    assert_eq!(conn.error.unwrap().code, "DEVICE_CODE_EXPIRED");
}

#[tokio::test]
async fn a_cloud_without_worker_sign_in_says_so() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path("/api/v1/auth/device")).respond_with(ResponseTemplate::new(422).set_body_json(json!({"code": "VALIDATION_FAILED", "message": "platform: must be ios, ipados, macos or android."}))).mount(&server).await;
    let h = harness(&server.uri(), Arc::new(Fake::default()));
    let err = connect(&h.ctx, ConnectRequest::Browser {})
        .await
        .unwrap_err();
    assert_eq!(err.code, "BROWSER_SIGN_IN_UNAVAILABLE");
    assert_eq!(h.ctx.conn().await.status, ConnStatus::SignedOut);
}

#[tokio::test]
async fn a_changed_cloud_url_signs_out() {
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    *h.ctx.cfg.write().await = Arc::new(iii_cloud::config::Config {
        cloud_url: "http://other.test".into(),
        data_dir: "x".into(),
        ..Default::default()
    });
    let conn = h.ctx.conn().await;
    assert_eq!(conn.status, ConnStatus::SignedOut);
    assert_eq!(
        h.ctx.call(&Req::get("/x")).await.unwrap_err().code,
        "NOT_CONNECTED"
    );
}

#[tokio::test]
async fn a_cookie_only_route_does_not_sign_a_valid_session_out() {
    let server = MockServer::start().await;
    let h = harness(
        &server.uri(),
        Arc::new(Fake::default()).with_secret("IIICLOUD_SESSION", "iiia_tok"),
    );
    let mut conn = Connection::signed_out(&server.uri());
    conn.status = ConnStatus::Connected;
    conn.method = Some(Method::Browser);
    h.ctx.set_connection(conn);
    Mock::given(method("GET"))
        .and(path("/api/v1/me"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"user": {"id": "u", "email": "e"}, "teams": []})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/api/v1/alerts")).respond_with(ResponseTemplate::new(401).set_body_json(json!({"code": "UNAUTHENTICATED", "message": "Sign in with a browser session to continue."}))).mount(&server).await;
    let err = h.ctx.call(&Req::get("/alerts")).await.unwrap_err();
    assert_eq!(
        (err.code.as_str(), err.status),
        ("BROWSER_SESSION_ONLY", Some(401))
    );
    assert_eq!(
        h.ctx.conn().await.status,
        ConnStatus::Connected,
        "still signed in"
    );
    // When /me says 401 too, it is expired.
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/me"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"code": "UNAUTHENTICATED", "message": "Expired."})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/alerts"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    assert_eq!(
        h.ctx.call(&Req::get("/alerts")).await.unwrap_err().code,
        "NOT_CONNECTED"
    );
    assert_eq!(h.ctx.conn().await.status, ConnStatus::Expired);
}

#[tokio::test]
async fn a_401_on_a_valid_key_that_is_not_a_route_refusal_keeps_the_connection() {
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/v1/odd"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"code": "UNAUTHENTICATED", "message": "Nope."})),
        )
        .mount(&server)
        .await;
    let err = h.ctx.call(&Req::get("/odd")).await.unwrap_err();
    assert_eq!(err.status, Some(401));
    assert_ne!(err.code, "KEY_REJECTED");
    assert_eq!(h.ctx.conn().await.status, ConnStatus::Connected);
}

#[tokio::test]
async fn only_a_platform_422_means_no_worker_sign_in_yet() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path("/api/v1/auth/device")).respond_with(ResponseTemplate::new(422).set_body_json(json!({"code": "VALIDATION_FAILED", "message": "name: no control or invisible formatting characters."}))).mount(&server).await;
    let h = harness(&server.uri(), Arc::new(Fake::default()));
    let err = connect(&h.ctx, ConnectRequest::Browser {})
        .await
        .unwrap_err();
    assert_eq!(err.code, "CLOUD_ERROR");
    assert!(err.message.contains("VALIDATION_FAILED"));
}

#[test]
fn the_device_name_loses_format_characters_too() {
    let name = device_name("ho\u{200B}st\u{200F}\u{2060}\u{FEFF}x\u{AD}");
    assert_eq!(name, "iii-cloud worker on hostx");
    // Cut at 64 characters, control characters gone.
    let name = device_name(&format!("host\u{7}{}", "x".repeat(100)));
    assert_eq!(name.chars().count(), 64);
    assert!(!name.chars().any(char::is_control));
}

/// `api` only reads (owner decision, 26/11): every write is `PERSON_ONLY` and
/// reaches no route; `api::write` is the page's, and still refuses a secret value.
#[tokio::test]
async fn api_reads_only_and_api_write_is_the_pages() {
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    let vars = format!("/teams/{TEAM}/environments/{ENV}/variables");
    let call = |method: HttpMethod, body: Option<serde_json::Value>| ApiRequest {
        method,
        path: vars.clone(),
        query: None,
        body,
        if_match: None,
        idempotency_key: None,
    };
    Mock::given(method("GET"))
        .and(path(format!("/api/v1{vars}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"variables": []})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/api/v1{vars}")))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    let read = iii_cloud::api::api(&h.ctx, call(HttpMethod::Get, None))
        .await
        .unwrap();
    assert_eq!(read.status, 200);
    for m in [
        HttpMethod::Post,
        HttpMethod::Put,
        HttpMethod::Patch,
        HttpMethod::Delete,
    ] {
        let err = iii_cloud::api::api(&h.ctx, call(m, Some(json!({"value": "x"}))))
            .await
            .unwrap_err();
        assert_eq!(err.code, "PERSON_ONLY", "{m:?}");
        assert!(err.message.contains("page"), "{}", err.message);
    }
    // The page's write goes through: the one POST the mock expects.
    let wrote = iii_cloud::api::write(
        &h.ctx,
        call(HttpMethod::Post, Some(json!({"name": "A", "value": "1"}))),
    )
    .await
    .unwrap();
    assert_eq!(wrote.status, 201);
    let secret = iii_cloud::api::write(
        &h.ctx,
        call(
            HttpMethod::Post,
            Some(json!({"name": "A", "type": "secret", "value": "x"})),
        ),
    )
    .await
    .unwrap_err();
    assert_eq!(secret.code, "SECRET_VIA_API");
    assert!(
        iii_cloud::functions::catalog()
            .iter()
            .any(|s| s.function_id == "iii-cloud::api::write")
    );
}

/// A read of iii cloud, by the agents' function or by the person's.
async fn read(h: &Harness, path: &str, persons: bool) -> Result<ApiResponse, CloudError> {
    let request = ApiRequest {
        method: HttpMethod::Get,
        path: path.into(),
        query: None,
        body: None,
        if_match: None,
        idempotency_key: None,
    };
    match persons {
        true => iii_cloud::api::write(&h.ctx, request).await,
        false => iii_cloud::api::api(&h.ctx, request).await,
    }
}

const DUMP: &str = "https://storage.example.test/exports/shop.sql.gz?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Signature=5f3c9a&x-id=GetObject";

/// iii cloud answers a `worker` session with the link to a whole database, and with the rows, values, messages and files
/// in it: an agent gets none of them, however it writes the path, and nothing is asked of iii cloud.
#[tokio::test]
async fn an_agent_never_reads_what_a_resource_holds() {
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"url": DUMP})))
        .mount(&server)
        .await;
    let asked = async || {
        let all = server.received_requests().await.unwrap();
        let of = all.iter().filter(|r| r.url.path().contains("/resources/"));
        of.count()
    };
    let r = format!("/teams/{TEAM}/environments/{ENV}/resources/r1");
    let link = format!("{r}/exports/x1/download");
    for path in [
        link.clone(),
        format!("{link}/"),
        format!("{link} "),
        format!("{link};a=1"),
        format!("{r}/exports/x1/DownLoad"),
        format!("{r}/EXPORTS/x1/download"),
        format!("{r}/exports/x1/%64ownload"),
        format!("{r}/%65xports/x1/downloa%44"),
        format!("{r}/exports/x1/%2564ownload"),
        format!("{r}/exports/x1/./download"),
        format!("{r}/exports/x1/down\tload"),
        format!("/teams/{TEAM}/environments/{ENV}/%52esources/r1/exports/x1/download"),
        format!("{r}/data/entries"),
        format!("{r}/data/values/"),
        format!("{r}/data/failed"),
        format!("{r}/data/objects"),
        format!("{r}/data/object"),
        format!("{r}/data/scopes"),
        format!("{r}/Data/%65ntries"),
        format!("{r}/data/something-new"),
        format!("{r}/data/tables/entries"),
    ] {
        let e = read(&h, &path, false).await.unwrap_err();
        assert_eq!(e.code, "PERSONS_DATA", "{path:?}");
        assert!(e.message.contains("person"), "{}", e.message);
    }
    assert_eq!(asked().await, 0);
    // What a resource is made of, and how its export goes.
    for part in [
        "",
        "/exports",
        "/exports/x1",
        "/data/session",
        "/data/tables",
        "/data/table",
        "/data/topics",
        "/data/topic",
    ] {
        read(&h, &format!("{r}{part}"), false).await.unwrap();
    }
    // The person's own function gives the link, whole.
    let given = read(&h, &link, true).await.unwrap();
    assert_eq!(given.body["url"], json!(DUMP));
}

/// The second net: whatever route a signed link comes from, the agent's copy of it opens nothing.
#[tokio::test]
async fn a_signed_link_in_any_answer_reaches_no_agent() {
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    let told = json!({"files": [{"url": DUMP}], "other": "https://courier.example.test/orders?page=2",
        "said": "saved to https://b.example.test/a?Signature=Zm9v%3D\\u0026Expires=1 and https://c.example.test/a?se=1&sig=q%2Fw, SignatureVersion=2"});
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&told))
        .mount(&server)
        .await;
    let route = format!("/teams/{TEAM}/environments/{ENV}/something");
    let agents = read(&h, &route, false).await.unwrap().body;
    assert_eq!(
        agents,
        json!({"files": [{"url": DUMP.replace("5f3c9a", "[redacted]")}], "other": "https://courier.example.test/orders?page=2",
            "said": "saved to https://b.example.test/a?Signature=[redacted]\\u0026Expires=1 and https://c.example.test/a?se=1&sig=[redacted] SignatureVersion=2"})
    );
    assert_eq!(read(&h, &route, true).await.unwrap().body, told);
}

/// What somebody saved as an ordinary variable may be a secret all the same. An agent reads the rest of it; the person's
/// screens, which save what they read, get it whole.
#[tokio::test]
async fn an_agent_reads_the_variables_and_the_configuration_without_their_secrets() {
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    let env = format!("/teams/{TEAM}/environments/{ENV}");
    let commit = "f0c2b9a1d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a8";
    let variables = json!({"planned": true, "variables": [
        {"name": "PAY_KEY", "type": "secret", "value": null, "status": "set"},
        {"name": "DATABASE_URL", "type": "variable", "value": "postgres://ana:natal@db.example.test/shop", "status": "set"},
        {"name": "MAIL_KEY", "type": "variable", "value": "natal", "default": "none", "status": "set"},
        {"name": "POOL_SIZE", "type": "variable", "value": "10", "status": "set"},
    ]});
    let config = json!({"version": 12, "source_commit": commit, "workers": [{"name": "mail", "fields": [
        {"key": "smtp.password", "value": "natal", "draft": 20261224, "source": "ui"},
        {"key": "servers", "value": [{"host": "a.example.test", "token": "natal"}], "draft": null, "source": "ui"},
        {"key": "port", "value": 3111, "draft": 3111, "source": "managed"},
    ]}]});
    let diff = json!({"from": 11, "to": 12, "changes": [
        {"worker": "mail", "key": "relay", "before": "smtp://ana:natal@old.example.test", "after": "smtp://ana:natal@new.example.test"},
    ]});
    let mut all = vec![];
    for (route, told, hidden) in [
        ("variables", &variables, 2),
        ("config", &config, 3),
        ("config/versions/12/diff", &diff, 2),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/api/v1{env}/{route}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(told))
            .mount(&server)
            .await;
        let route = format!("{env}/{route}");
        let agents = as_agent("a-chat", read(&h, &route, false)).await.unwrap();
        assert_eq!(agents.hidden, Some(hidden), "{route}: {}", agents.body);
        let text = agents.body.to_string();
        assert!(
            !text.contains("natal") && !text.contains("20261224"),
            "{text}"
        );
        all.push(agents.body);
        for persons in [false, true] {
            let whole = as_person(read(&h, &route, persons)).await.unwrap();
            assert_eq!((&whole.body, whole.hidden), (told, None), "{route}");
        }
    }
    let [variables, config, diff] = &all[..] else {
        panic!("three")
    };
    assert_eq!(
        variables["variables"][1]["value"],
        "postgres://ana:[redacted]@db.example.test/shop"
    );
    assert_eq!(variables["variables"][3]["value"], "10");
    assert_eq!(config["source_commit"], commit);
    let fields = &config["workers"][0]["fields"];
    assert_eq!(fields[1]["value"][0]["host"], "a.example.test");
    assert_eq!(fields[2]["value"], 3111);
    assert_eq!(
        diff["changes"][0]["after"],
        "smtp://ana:[redacted]@new.example.test"
    );
    // However the path is written, as long as iii cloud reads it so.
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&all[0]))
        .mount(&server)
        .await;
    for route in ["Variables", "%76ariables", "./variables", "variables/"] {
        let route = format!("{env}/{route}");
        let agents = as_agent("a-chat", read(&h, &route, false)).await.unwrap();
        assert!(agents.hidden.is_some(), "{route}");
    }
    // Any other route says nothing of it.
    let agents = as_agent("a-chat", read(&h, &format!("{env}/health"), false)).await;
    assert_eq!(agents.unwrap().hidden, None);
}

/// iii cloud's own log says what the project's `.env` holds, as `logs::lines` would: hidden for an agent, whole for the
/// person. And none of it when that file can't be read.
#[cfg(unix)]
#[tokio::test]
async fn an_agent_reads_no_value_of_the_env_file_in_iii_clouds_own_log() {
    const VALUE: &str = "copper-lantern-river";
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    let project = json!({
        "path": dir.path(), "repository": "acme/courier", "cloud_project_id": "p", "cloud_project_name": "courier",
        "team_id": TEAM, "environment_id": ENV, "mode": "worktree", "used_at": "2026-12-23T00:00:00Z"
    });
    let recent: RecentProject = serde_json::from_value(project).unwrap();
    h.ctx.store.update(|s| s.recent_projects.push(recent));
    let env = format!("/teams/{TEAM}/environments/{ENV}");
    let line = |message: &str| {
        json!({"time": "2026-12-24T10:00:00Z", "source": "worker", "group": "web", "worker": "orders", "level": "error",
            "message": message, "trace_id": null})
    };
    let log = json!({"next_cursor": "c-2", "lines": [
        line(&format!("the bank refused {VALUE}")),
        line("no connection in the pool"),
        line("password=tide-lamp-9431"),
    ]});
    let events = json!({"events": [{"type": "log", "log": line(&format!("built with {VALUE}"))}, {"type": "stage", "stage": "build"}]});
    let diagnosis = json!({"diagnosis": {"evidence": [
        {"id": "e1", "locator": {"kind": "log"}, "excerpt": format!("refused {VALUE}")}
    ], "diagnosis": {"result": {"kind": "likely_cause", "cause": {"text": format!("{VALUE} is wrong"), "evidence_ids": ["e1"]}, "next_step": "Change it."}}}});
    let routes = [
        ("logs", &log, 2, 3),
        ("deployments/d1/events", &events, 1, 1),
        ("deployments/d1/diagnoses", &diagnosis, 2, 3),
    ];
    for (route, told, _, _) in routes {
        Mock::given(method("GET"))
            .and(path(format!("/api/v1{env}/{route}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(told))
            .mount(&server)
            .await;
    }
    let logs = format!("{env}/logs");
    let file = dir.path().join(".env");
    let pipe = support::pipe::Pipe::giving(&file, &format!("PAY_KEY={VALUE}\n"));
    for (route, told, some, _) in routes {
        let route = format!("{env}/{route}");
        let agents = as_agent("a-chat", read(&h, &route, false)).await.unwrap();
        let text = agents.body.to_string();
        assert!(!text.contains(VALUE) && !text.contains("9431"), "{text}");
        assert_eq!(agents.hidden, Some(some), "{route}: {text}");
        // Nothing else of it is different.
        assert_eq!(shape(&agents.body), shape(told));
        let whole = as_person(read(&h, &route, false)).await.unwrap();
        assert_eq!((&whole.body, whole.hidden), (told, None), "{route}");
    }
    let agents = as_agent("a-chat", read(&h, &logs, false)).await;
    let lines = agents.unwrap().body["lines"].clone();
    assert_eq!(lines[0]["message"], "the bank refused [redacted]");
    assert_eq!(lines[1]["message"], "no connection in the pool");
    // One that is no plain file, and no pipe either.
    drop(pipe);
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink("/dev/zero", &file).unwrap();
    for (route, told, _, all) in routes {
        let route = format!("{env}/{route}");
        let agents = as_agent("a-chat", read(&h, &route, false)).await.unwrap();
        assert_eq!(agents.hidden, Some(all), "{route}: {}", agents.body);
        assert_eq!(shape(&agents.body), shape(told));
        let whole = as_person(read(&h, &route, false)).await.unwrap();
        assert_eq!((&whole.body, whole.hidden), (told, None), "{route}");
    }
    let agents = as_agent("a-chat", read(&h, &logs, false)).await;
    let lines = agents.unwrap().body["lines"].clone();
    assert_eq!(lines[1]["message"], "[redacted]");
    assert_eq!(lines[1]["worker"], "orders");
}

/// iii cloud gives the newest line first, a page at a time: a private key that an app wrote line by line is hidden
/// wherever a page or the time that was asked for cuts it, and what only looks like a line of one stays.
#[tokio::test]
async fn an_agent_reads_no_private_key_in_iii_clouds_own_log() {
    use support::keys::{BODY, TAIL, shown};
    const ID: &str = "9Gjjt1m7cjU4OPvX9O9/8RuvnG41MRb/18Oux2o5H5MY7ISNTlXN2Dz9IG62/ILV";
    const LAST: &str = "q81mzx57naL9d2Q=";
    let begin = "-----BEGIN PRIVATE KEY-----";
    let end = "-----END PRIVATE KEY-----";
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    let route = format!("/teams/{TEAM}/environments/{ENV}/logs");
    let ways = [
        "INFO shop: ",
        "J",
        "msg=",
        "privateKeyLine=",
        "\u{1b}[1;32m",
    ];
    for before in ways {
        // As it was written: each line, and who wrote it.
        let mut log = vec![
            ("orders", "shop started".to_string()),
            ("support", "support started".into()),
            ("orders", format!("the store said {ID}")),
        ];
        for (n, line) in [begin, BODY, TAIL, LAST, end].into_iter().enumerate() {
            log.push((
                "orders",
                match before {
                    "J" => json!({"level": "info", "msg": line, "n": n}).to_string(),
                    _ => format!("{before}{line}"),
                },
            ));
            // Another worker's, meanwhile.
            log.push(("support", format!("asked for {ID}")));
        }
        log.push(("orders", "Order 57 accepted".into()));
        log.push(("orders", format!("{before}accepted")));
        // All of it, and each time that was asked for with a part of the key: from a line on, up to one, and both.
        let all = log.len();
        let keys: Vec<usize> = (3..all - 2).step_by(2).collect();
        let mut parts = vec![(0, all)];
        for (n, from) in keys.iter().enumerate() {
            parts.push((*from, all));
            parts.push((0, *from + 1));
            parts.extend(keys[n..].iter().map(|to| (*from, to + 1)));
        }
        for (from, to) in parts {
            server.reset().await;
            let line = |n: usize| {
                let (worker, message) = &log[n];
                let time = format!("2026-12-24T10:00:00.{n:09}Z");
                json!({"time": time, "source": "worker", "worker": worker, "level": "info", "message": message})
            };
            let lines: Vec<_> = (from..to).rev().map(line).collect();
            Mock::given(method("GET"))
                .and(path(format!("/api/v1{route}")))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_json(json!({"lines": lines, "next_cursor": null})),
                )
                .mount(&server)
                .await;
            let agents = as_agent("a-chat", read(&h, &route, false)).await.unwrap();
            let text = agents.body.to_string();
            assert_eq!(shown(&text), None, "{before:?} {from}..{to}: {text}");
            // Its short last line, but for one that came with nothing of the others.
            let alone = from == 9 && to == 10;
            assert!(
                alone || !text.contains(LAST),
                "{before:?} {from}..{to}: {text}"
            );
            assert_eq!(
                shape(&agents.body)["lines"].as_array().unwrap().len(),
                to - from
            );
            if from == 0 {
                assert!(
                    text.contains(&format!("the store said {ID}")),
                    "{to}: {text}"
                );
            }
            // An id, but for one that is all of what somebody wrote here.
            let asked = log[from..to]
                .iter()
                .filter(|(_, text)| text.starts_with("asked"));
            let asked = asked.count();
            if asked > 1 || asked == 1 && from == 0 {
                assert!(
                    text.contains(&format!("asked for {ID}")),
                    "{from}..{to}: {text}"
                );
            }
            if to == all {
                assert!(text.contains("Order 57 accepted"), "{text}");
                let last = json!(format!("{before}accepted")).to_string();
                assert!(text.contains(&last) || before == "J", "{text}");
            }
            let whole = as_person(read(&h, &route, false)).await.unwrap();
            assert_eq!(whole.body["lines"], json!(lines));
        }
        // A deployment's events come the oldest first.
        let route = format!("/teams/{TEAM}/environments/{ENV}/deployments/d1/events");
        let event = |n: usize| {
            let (worker, message) = &log[n];
            let time = format!("2026-12-24T10:00:00.{n:09}Z");
            json!({"type": "log", "log": {"time": time, "worker": worker, "message": message}})
        };
        let events: Vec<_> = (0..all).map(event).collect();
        Mock::given(method("GET"))
            .and(path(format!("/api/v1{route}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"events": events})))
            .mount(&server)
            .await;
        let agents = as_agent("a-chat", read(&h, &route, false)).await.unwrap();
        let text = agents.body.to_string();
        assert!(shown(&text).is_none() && !text.contains(LAST), "{text}");
        assert!(text.contains(&format!("the store said {ID}")), "{text}");
    }
}

/// iii cloud looks for words in the values too: what it finds would tell one letter after another. So an agent's words
/// are looked for here, in the lines as it reads them, and iii cloud never gets them.
#[tokio::test]
async fn an_agent_looks_for_words_only_in_the_lines_it_reads() {
    const VALUE: &str = "copper-lantern-river";
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    let known = [VALUE.to_string()];
    h.ctx.known_secrets.lock().unwrap().extend(known);
    let env = format!("/teams/{TEAM}/environments/{ENV}");
    let said = [
        format!("the bank refused {VALUE}"),
        "the bank refused a card".into(),
        "password=tide-lamp-9431".into(),
    ];
    // A page is full, as iii cloud tells it: there may be more.
    Mock::given(method("GET"))
        .and(path(format!("/api/v1{env}/logs")))
        .respond_with(move |request: &wiremock::Request| {
            let q = request.url.query_pairs().find(|(name, _)| name == "q");
            let has = |text: &&String| q.as_ref().is_none_or(|(_, q)| text.contains(&**q));
            let lines: Vec<_> = said
                .iter()
                .filter(has)
                .map(|text| json!({"worker": "orders", "message": text}))
                .collect();
            let more = (!lines.is_empty()).then_some("c-2");
            ResponseTemplate::new(200).set_body_json(json!({"lines": lines, "next_cursor": more}))
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"total": 1})))
        .mount(&server)
        .await;
    let ask = |route: &str, query: serde_json::Value| ApiRequest {
        method: HttpMethod::Get,
        path: format!("{env}/{route}"),
        query: Some(query),
        body: None,
        if_match: None,
        idempotency_key: None,
    };
    let logs = async |words: serde_json::Value| {
        let asked = iii_cloud::api::api(&h.ctx, ask("logs", json!({"q": words, "level": "info"})));
        let a = as_agent("a-chat", asked).await.unwrap();
        (a.status, a.body, a.hidden)
    };
    let nothing = json!({"lines": [], "next_cursor": "c-2"});
    for words in [
        json!("refused c"),
        json!("refused z"),
        json!(VALUE),
        json!("=tide"),
        json!("=zebra"),
        json!([VALUE]),
        json!(9431),
    ] {
        assert_eq!(
            logs(words.clone()).await,
            (200, nothing.clone(), Some(0)),
            "{words}"
        );
    }
    let (_, found, hidden) = logs(json!("the bank refused")).await;
    let texts: Vec<_> = found["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| &l["message"])
        .collect();
    assert_eq!(
        texts,
        ["the bank refused [redacted]", "the bank refused a card"]
    );
    assert_eq!((hidden, &found["next_cursor"]), (Some(1), &json!("c-2")));
    // What counts them, or goes on with them, isn't asked at all.
    let asked = async |words: &str| {
        let all = server.received_requests().await.unwrap();
        let of = all
            .iter()
            .filter(|r| r.url.query().unwrap_or_default().contains(words));
        of.count()
    };
    for route in [
        "logs/facets",
        "logs/histogram",
        "Logs/Facets/",
        "logs/tail",
        "events",
        "deployments/d1/events",
        "deployments/d1/diagnoses",
    ] {
        let refused = as_agent(
            "a-chat",
            iii_cloud::api::api(&h.ctx, ask(route, json!({"q": "refused c"}))),
        )
        .await;
        assert_eq!(refused.unwrap_err().code, "PERSON_ONLY", "{route}");
        as_agent(
            "a-chat",
            iii_cloud::api::api(&h.ctx, ask(route, json!({"level": "info"}))),
        )
        .await
        .unwrap();
    }
    assert_eq!((asked("q=").await, asked("level=info").await), (0, 15));
    // The person's own search is iii cloud's.
    let mine = as_person(iii_cloud::api::api(
        &h.ctx,
        ask("logs", json!({"q": "refused c"})),
    ))
    .await;
    assert_eq!(mine.unwrap().body["lines"].as_array().unwrap().len(), 1);
    assert_eq!(asked("q=refused").await, 1);
}

/// An answer without the words in it: its fields, and how many of each.
fn shape(of: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match of {
        Value::String(_) => json!("a text"),
        Value::Array(all) => all.iter().map(shape).collect(),
        Value::Object(all) => {
            let all = all.iter().map(|(k, v)| (k.clone(), shape(v)));
            Value::Object(all.collect())
        }
        other => other.clone(),
    }
}

/// A variable the page sets or deletes through `api::write` changes iii cloud's plan: the environment's checks before
/// it are refused at deploy (`values_saved_at`). A refused write, a read or another route marks nothing.
#[tokio::test]
async fn a_variable_the_page_writes_through_api_write_marks_the_environments_values_saved() {
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    let one = |name: &str| format!("/teams/{TEAM}/environments/{ENV}/variables/{name}");
    for (verb, name, status) in [
        ("PUT", "OK_PUT", 200),
        ("DELETE", "OK_DELETE", 204),
        ("PUT", "REFUSED", 403),
        ("PUT", "FAILING", 503),
    ] {
        Mock::given(method(verb))
            .and(path(format!("/api/v1{}", one(name))))
            .respond_with(ResponseTemplate::new(status).set_body_json(json!({})))
            .mount(&server)
            .await;
    }
    // A 2xx this worker can't read: the write may have landed.
    Mock::given(method("PUT"))
        .and(path(format!("/api/v1{}", one("GARBLED"))))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>ok</html>"))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path(format!("/api/v1/teams/{TEAM}/environments/{ENV}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    let call = |method: HttpMethod, path: String| ApiRequest {
        method,
        path,
        query: None,
        body: Some(json!({"type": "variable", "value": "v"})),
        if_match: None,
        idempotency_key: None,
    };
    let marked = || h.ctx.store.read(|s| s.values_saved_at.contains_key(ENV));
    let clear = || h.ctx.store.update(|s| s.values_saved_at.clear());
    let _ = iii_cloud::api::write(&h.ctx, call(HttpMethod::Put, one("REFUSED"))).await;
    assert!(!marked(), "a refused write");
    let _ = iii_cloud::api::write(
        &h.ctx,
        call(HttpMethod::Put, format!("/teams/{TEAM}/environments/{ENV}")),
    )
    .await;
    assert!(!marked(), "another route");
    iii_cloud::api::write(&h.ctx, call(HttpMethod::Put, one("OK_PUT")))
        .await
        .unwrap();
    assert!(marked(), "a variable set");
    clear();
    let mut delete = call(HttpMethod::Delete, one("OK_DELETE"));
    delete.body = None;
    iii_cloud::api::write(&h.ctx, delete).await.unwrap();
    assert!(marked(), "a variable deleted");
    // An outcome iii cloud did not settle may have landed: a failing cloud, an answer that can't be read.
    clear();
    let _ = iii_cloud::api::write(&h.ctx, call(HttpMethod::Put, one("FAILING"))).await;
    assert!(marked(), "a write the cloud failed (5xx)");
    clear();
    let garbled = iii_cloud::api::write(&h.ctx, call(HttpMethod::Put, one("GARBLED")))
        .await
        .unwrap_err();
    assert_eq!(garbled.code, "CLOUD_ERROR");
    assert!(marked(), "a 2xx that can't be read");
}

/// A variable write whose answer never came back may have landed: the environment's checks before it are stale.
#[tokio::test]
async fn a_variable_write_whose_answer_is_lost_marks_the_values_saved() {
    let h = harness("http://127.0.0.1:1", Arc::new(Fake::default()));
    *h.ctx.cred.lock().unwrap() = Some(iii_cloud::ctx::Credential {
        method: Method::ApiKey,
        token: "iii_test".into(),
    });
    let err = iii_cloud::api::write(
        &h.ctx,
        ApiRequest {
            method: HttpMethod::Put,
            path: format!("/teams/{TEAM}/environments/{ENV}/variables/LOST"),
            query: None,
            body: Some(json!({"type": "variable", "value": "v"})),
            if_match: None,
            idempotency_key: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "CLOUD_UNREACHABLE", "{}", err.message);
    assert!(h.ctx.store.read(|s| s.values_saved_at.contains_key(ENV)));
}

#[tokio::test]
async fn a_key_pasted_as_the_secret_name_is_never_echoed() {
    let server = MockServer::start().await;
    let h = harness(&server.uri(), Arc::new(Fake::default()));
    let err = connect(
        &h.ctx,
        ConnectRequest::ApiKey {
            secret: KEY.into(),
            team_id: None,
            environment_id: None,
        },
    )
    .await
    .unwrap_err();
    assert!(!err.message.contains(&KEY[..16]));
    // A name shaped like one the vault could hold gets the same fixed answer.
    let err = connect(
        &h.ctx,
        ConnectRequest::ApiKey {
            secret: "iii_0123456789abcdef".into(),
            team_id: None,
            environment_id: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.message, "No secret with that name in the vault.");
}

#[tokio::test]
async fn a_second_connect_answers_the_waiting_code_and_not_connected_names_it() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/device"))
        .respond_with(device_start())
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/device/token"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(json!({"code": "AUTHORIZATION_PENDING", "message": "wait"})),
        )
        .mount(&server)
        .await;
    let h = harness(&server.uri(), Arc::new(Fake::default()));
    let first = connect(&h.ctx, ConnectRequest::Browser {}).await.unwrap();
    let second = connect(&h.ctx, ConnectRequest::Browser {}).await.unwrap();
    assert_eq!(first.device, second.device);
    assert_eq!(second.status, ConnStatus::Waiting);
    // `expect(1)` is checked when the server drops: one code was issued.
    let err = h.ctx.call(&Req::get("/me")).await.unwrap_err();
    assert_eq!(err.code, "NOT_CONNECTED");
    assert_eq!(
        err.message,
        "Sign-in is waiting for approval of code ABCD-1234."
    );
    assert!(err.fix.is_some());
}

#[tokio::test]
async fn disconnect_stops_a_waiting_sign_in_and_keeps_the_vault_secret() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/device"))
        .respond_with(device_start())
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/device/token"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(json!({"code": "AUTHORIZATION_PENDING", "message": "wait"})),
        )
        .mount(&server)
        .await;
    let fake = Arc::new(Fake::default()).with_secret("IIICLOUD_SESSION", "old-token");
    let h = harness(&server.uri(), fake);
    connect(&h.ctx, ConnectRequest::Browser {}).await.unwrap();
    let out = iii_cloud::connect::disconnect(&h.ctx, DisconnectRequest {})
        .await
        .unwrap();
    assert_eq!(out.status, ConnStatus::SignedOut);
    assert!(out.device.is_none());
    assert!(h.ctx.poller.lock().unwrap().is_none());
    assert_eq!(h.ctx.conn().await.status, ConnStatus::SignedOut);
    assert!(
        h.fake
            .secrets
            .lock()
            .unwrap()
            .contains_key("IIICLOUD_SESSION")
    );
    // Signed out, a call is the plain NOT_CONNECTED.
    let err = h.ctx.call(&Req::get("/me")).await.unwrap_err();
    assert!(err.message.starts_with("Not signed in to iii cloud."));
}

#[tokio::test]
async fn an_html_error_page_does_not_become_the_message() {
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/v1/boom"))
        .respond_with(
            ResponseTemplate::new(502).set_body_string("<html><body>Bad Gateway</body></html>"),
        )
        .mount(&server)
        .await;
    let err = h.ctx.call(&Req::get("/boom")).await.unwrap_err();
    assert_eq!(err.status, Some(502));
    assert_eq!(
        err.message,
        "iii cloud answered with an error page. Try again in a moment."
    );
    // The agent's copy of the error names the status once.
    let agent: iii_sdk::errors::Error = err.into();
    let iii_sdk::errors::Error::Remote { message, .. } = agent else {
        panic!("a remote error");
    };
    assert_eq!(message.matches("HTTP 502").count(), 1, "{message}");
}

#[test]
fn the_agents_error_keeps_the_status_and_the_fix() {
    let error: iii_sdk::errors::Error = iii_cloud::error::CloudError::new("CLOUD_ERROR", "Down.")
        .with_status(503)
        .with_fix(Some("Try later.".into()))
        .into();
    let iii_sdk::errors::Error::Remote { message, .. } = error else {
        panic!("a remote error");
    };
    assert_eq!(message, "Down. (HTTP 503) Fix: Try later.");
    assert_eq!(
        iii_cloud::error::CloudError::no_project().message,
        "No environment is selected."
    );
}

#[test]
fn the_engine_caller_stamp_is_dropped_before_parsing() {
    use iii_cloud::functions::parse_request;
    let stamp = json!("worker-1");
    parse_request::<CheckCancelRequest>(json!({"_caller_worker_id": stamp})).unwrap();
    parse_request::<StatusRequest>(json!({"_caller_worker_id": stamp})).unwrap();
    let status =
        parse_request::<StatusRequest>(json!({"refresh": true, "_caller_worker_id": stamp}))
            .unwrap();
    assert_eq!(status.refresh, Some(true));
    // Only `_` keys are dropped; a typo still names the field.
    assert!(
        parse_request::<StatusRequest>(json!({"refreh": true}))
            .unwrap_err()
            .message
            .starts_with("unknown field `refreh`")
    );
}

#[test]
fn unknown_fields_and_variants_are_named_and_lowercase_methods_work() {
    use iii_cloud::functions::parse_request;
    let err = parse_request::<UseRequest>(json!({"path": "/x", "env": "e", "mode": "worktree"}))
        .unwrap_err();
    assert_eq!(err.code, "INVALID_REQUEST");
    assert!(
        err.message
            .starts_with("unknown field `env`, expected one of")
    );
    let err = parse_request::<UseRequest>(json!({"path": "/x", "mode": "folder"})).unwrap_err();
    assert!(
        err.message
            .starts_with("unknown variant `folder`, expected")
    );
    // A long value pasted in an enum field is not echoed.
    let err = parse_request::<UseRequest>(json!({"path": "/x", "mode": KEY})).unwrap_err();
    assert!(!err.message.contains(&KEY[..16]));
    let api = parse_request::<ApiRequest>(json!({"method": "get", "path": "/me"})).unwrap();
    assert_eq!(api.method, HttpMethod::Get);
    let env = parse_request::<EnvironmentCreateRequest>(
        json!({"cloud_project_id": "p", "environment_name": "dev"}),
    )
    .unwrap();
    assert_eq!(env.name, "dev");
    let err =
        parse_request::<ConnectRequest>(json!({"method": "browser", "secret": "X"})).unwrap_err();
    assert!(err.message.starts_with("unknown field"), "{}", err.message);
}

#[test]
fn decide_is_read_from_stored_state_and_refused_as_input() {
    use iii_cloud::functions::parse_request;
    let err = parse_request::<SecretAsk>(
        json!({"name": "API_KEY", "description": "d", "mode": "decide"}),
    )
    .unwrap_err();
    assert!(
        err.message.starts_with("unknown variant `decide`"),
        "{}",
        err.message
    );
    let stored: SecretRequest = serde_json::from_value(json!({
        "id": "i", "environment_id": "e", "name": "API_KEY", "description": "d",
        "mode": "decide", "state": "waiting", "cloud": null, "local": null,
        "asked_at": "t", "resolved_at": null, "error": null
    }))
    .unwrap();
    assert_eq!(stored.mode, SecretMode::Ask);
}

#[tokio::test]
async fn an_unreachable_cloud_has_its_own_code() {
    let h = harness("http://127.0.0.1:1", Arc::new(Fake::default()));
    *h.ctx.cred.lock().unwrap() = Some(iii_cloud::ctx::Credential {
        method: Method::ApiKey,
        token: "iii_test".into(),
    });
    let err = h.ctx.call(&Req::get("/boom")).await.unwrap_err();
    assert_eq!(err.code, "CLOUD_UNREACHABLE", "{}", err.message);
    assert!(err.message.starts_with("iii cloud is unreachable"));
}

#[tokio::test]
async fn a_2xx_that_is_not_json_is_an_error_like_a_bad_gateway() {
    let server = MockServer::start().await;
    let h = key_connected(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/v1/boom"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>Welcome</html>"))
        .mount(&server)
        .await;
    let err = h.ctx.call(&Req::get("/boom")).await.unwrap_err();
    assert_eq!(err.code, "CLOUD_ERROR");
    assert_eq!(err.status, Some(200));
    assert!(!err.message.contains("Welcome"), "{}", err.message);
}

#[test]
fn a_wrong_type_names_the_field_and_never_the_value() {
    use iii_cloud::functions::parse_request;
    let err = parse_request::<UseRequest>(json!({"path": 5})).unwrap_err();
    assert_eq!(err.code, "INVALID_REQUEST");
    assert!(err.message.contains("`path`"), "{}", err.message);
    assert!(err.message.contains("expected a string"), "{}", err.message);
    let err = parse_request::<UseRequest>(json!({"path": "/x", "mode": ["SECRET-VALUE-123"]}))
        .unwrap_err();
    assert!(!err.message.contains("SECRET-VALUE"), "{}", err.message);
    assert!(err.message.contains("`mode`"), "{}", err.message);
}
