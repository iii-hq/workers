mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use iii_cloud::connect::connect;
use iii_cloud::ctx::Credential;
use iii_cloud::starter::prepare;
use iii_cloud::types::{ConnectRequest, Method, StarterPrepareRequest, TeamRole, User};
use serde_json::json;
use support::{Fake, harness};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str =
    "iii_0123456789abcdef_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const TEAM: &str = "11111111-1111-4111-8111-111111111111";
const USER: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const PROJECT: &str = "22222222-2222-4222-8222-222222222222";
const ENV: &str = "33333333-3333-4333-8333-333333333333";
const UPLOAD: &str = "44444444-4444-4444-8444-444444444444";

fn environment(production: bool, branch: serde_json::Value) -> serde_json::Value {
    json!({
        "id": ENV,
        "project_id": PROJECT,
        "name": "staging",
        "production": production,
        "branch": branch,
        "status": "active"
    })
}

async fn connected(server: &MockServer, env: serde_json::Value) -> support::Harness {
    Mock::given(method("GET"))
        .and(path("/api/v1/keys/self"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "team_id": TEAM,
            "environment_id": ENV,
            "project_id": PROJECT,
            "permissions": ["read", "deploy"]
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/environments/{ENV}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(env))
        .mount(server)
        .await;
    let h = harness(
        &server.uri(),
        Arc::new(Fake::default()).with_secret("MY_KEY", KEY),
    );
    connect(
        &h.ctx,
        ConnectRequest::ApiKey {
            secret: "MY_KEY".into(),
            team_id: None,
            environment_id: None,
        },
    )
    .await
    .unwrap();
    Mock::given(method("GET"))
        .and(path("/api/v1/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "user": { "id": USER }
        })))
        .mount(server)
        .await;
    let config = h.ctx.config().await;
    let mut connection = h.ctx.connection(&config);
    connection.method = Some(Method::Browser);
    connection.api_key = None;
    connection.user = Some(User {
        id: USER.into(),
        email: "person@example.com".into(),
        name: Some("Person".into()),
    });
    connection.teams = vec![TeamRole {
        id: TEAM.into(),
        name: "Team".into(),
        slug: "team".into(),
        role: "developer".into(),
    }];
    h.ctx.set_connection(connection);
    *h.ctx.cred.lock().unwrap() = Some(Credential {
        method: Method::Browser,
        token: KEY.into(),
    });
    h
}

fn request() -> StarterPrepareRequest {
    StarterPrepareRequest {
        user_id: USER.into(),
        team_id: TEAM.into(),
        project_id: PROJECT.into(),
        environment_id: ENV.into(),
        message: "Hello from a real test!".into(),
    }
}

async fn empty_project(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/projects/{PROJECT}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": PROJECT,
            "repository": null
        })))
        .mount(server)
        .await;
}

async fn successful_upload(server: &MockServer, expected: u64) {
    Mock::given(method("POST"))
        .and(path(format!(
            "/api/v1/teams/{TEAM}/environments/{ENV}/uploads"
        )))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": UPLOAD })))
        .expect(expected)
        .mount(server)
        .await;
}

#[tokio::test]
async fn it_runs_the_public_example_and_uploads_it_without_deploying() {
    let server = MockServer::start().await;
    let h = connected(&server, environment(false, serde_json::Value::Null)).await;
    empty_project(&server).await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/api/v1/teams/{TEAM}/environments/{ENV}/uploads"
        )))
        .and(header("authorization", format!("Bearer {KEY}").as_str()))
        .and(header("content-type", "application/gzip"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": UPLOAD })))
        .expect(2)
        .mount(&server)
        .await;

    let prepared = prepare(&h.ctx, request()).await.unwrap();
    let mut changed = request();
    changed.message = "A different real response".into();
    let prepared_again = prepare(&h.ctx, changed).await.unwrap();

    assert_eq!(prepared.upload_id, UPLOAD);
    assert_eq!((prepared.route.as_str(), prepared.status), ("/hello", 200));
    assert_eq!(prepared.message, "Hello from a real test!");
    let root = std::path::Path::new(&prepared.path);
    assert!(root.join("worker-compose.yaml").is_file());
    assert!(root.join("workers/api/index.mjs").is_file());
    assert!(root.join("workers/api/iii.worker.yaml").is_file());
    assert!(!root.join(".env").exists());
    assert_ne!(prepared.path, prepared_again.path);
    assert!(
        std::fs::read_to_string(root.join("workers/api/index.mjs"))
            .unwrap()
            .contains("Hello from a real test!")
    );
    assert!(
        std::fs::read_to_string(
            std::path::Path::new(&prepared_again.path).join("workers/api/index.mjs")
        )
        .unwrap()
        .contains("A different real response")
    );
    let archive = root.parent().unwrap().join("hello-api.tar.gz");
    let listing = std::process::Command::new("tar")
        .args(["-tzf", archive.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(listing.status.success());
    let entries = String::from_utf8(listing.stdout).unwrap();
    assert_eq!(
        entries.lines().collect::<Vec<_>>(),
        [
            "hello-api/worker-compose.yaml",
            "hello-api/package.json",
            "hello-api/workers/api/iii.worker.yaml",
            "hello-api/workers/api/package.json",
            "hello-api/workers/api/index.mjs",
        ]
    );
    let requests = server.received_requests().await.unwrap();
    assert!(
        !requests
            .iter()
            .any(|r| r.url.path().contains("deployments"))
    );
}

#[tokio::test]
async fn it_refuses_a_project_with_a_repository_before_writing_files() {
    let server = MockServer::start().await;
    let h = connected(&server, environment(false, serde_json::Value::Null)).await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/projects/{PROJECT}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": PROJECT,
            "repository": { "id": 7, "full_name": "acme/api" }
        })))
        .mount(&server)
        .await;

    let error = prepare(&h.ctx, request()).await.unwrap_err();

    assert_eq!(error.code, "STARTER_REQUIRES_EMPTY_PROJECT");
    assert!(!h.ctx.config().await.data_path().join("starters").exists());
}

#[tokio::test]
async fn it_refuses_production_before_writing_files() {
    let server = MockServer::start().await;
    let h = connected(&server, environment(true, json!("main"))).await;
    empty_project(&server).await;

    let error = prepare(&h.ctx, request()).await.unwrap_err();

    assert_eq!(error.code, "STARTER_REQUIRES_STAGING");
    assert!(!h.ctx.config().await.data_path().join("starters").exists());
}

#[tokio::test]
async fn it_refuses_when_the_signed_in_user_changed() {
    let server = MockServer::start().await;
    let h = connected(&server, environment(false, serde_json::Value::Null)).await;
    let mut request = request();
    request.user_id = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into();

    let error = prepare(&h.ctx, request).await.unwrap_err();

    assert_eq!(error.code, "STARTER_USER_CHANGED");
    assert!(!h.ctx.config().await.data_path().join("starters").exists());
}

#[tokio::test]
async fn it_refuses_when_the_selected_team_changed() {
    let server = MockServer::start().await;
    let h = connected(&server, environment(false, serde_json::Value::Null)).await;
    let mut request = request();
    request.team_id = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into();

    let error = prepare(&h.ctx, request).await.unwrap_err();

    assert_eq!(error.code, "STARTER_TEAM_CHANGED");
    assert!(!h.ctx.config().await.data_path().join("starters").exists());
}

#[tokio::test]
async fn it_refuses_an_invisible_response_message() {
    let server = MockServer::start().await;
    let h = connected(&server, environment(false, serde_json::Value::Null)).await;
    let mut request = request();
    request.message = "Hello\u{202e}".into();

    let error = prepare(&h.ctx, request).await.unwrap_err();

    assert_eq!(error.code, "INVALID_REQUEST");
    assert!(!h.ctx.config().await.data_path().join("starters").exists());
}

#[tokio::test]
async fn a_revoked_device_can_be_authorized_again() {
    let server = MockServer::start().await;
    let h = connected(&server, environment(false, serde_json::Value::Null)).await;
    Mock::given(method("GET"))
        .and(path("/api/v1/me"))
        .respond_with(ResponseTemplate::new(401))
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    successful_upload(&server, 0).await;

    let error = prepare(&h.ctx, request()).await.unwrap_err();

    assert_eq!(error.code, "NOT_CONNECTED");
    let config = h.ctx.config().await;
    assert_eq!(
        h.ctx.connection(&config).status,
        iii_cloud::types::ConnStatus::Expired
    );
    assert!(!config.data_path().join("starters").exists());
}

#[tokio::test]
async fn it_rechecks_the_account_after_local_verification() {
    let server = MockServer::start().await;
    let h = connected(&server, environment(false, serde_json::Value::Null)).await;
    empty_project(&server).await;
    let reads = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path("/api/v1/me"))
        .respond_with(move |_: &wiremock::Request| {
            let user = if reads.fetch_add(1, Ordering::SeqCst) == 0 {
                USER
            } else {
                "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"
            };
            ResponseTemplate::new(200).set_body_json(json!({ "user": { "id": user } }))
        })
        .with_priority(1)
        .expect(2)
        .mount(&server)
        .await;
    successful_upload(&server, 0).await;

    let error = prepare(&h.ctx, request()).await.unwrap_err();

    assert_eq!(error.code, "STARTER_USER_CHANGED");
}

#[tokio::test]
async fn it_rechecks_the_environment_after_local_verification() {
    let server = MockServer::start().await;
    let h = connected(&server, environment(false, serde_json::Value::Null)).await;
    empty_project(&server).await;
    let reads = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/environments/{ENV}")))
        .respond_with(move |_: &wiremock::Request| {
            let changed = reads.fetch_add(1, Ordering::SeqCst) > 0;
            let branch = if changed {
                json!("main")
            } else {
                serde_json::Value::Null
            };
            ResponseTemplate::new(200).set_body_json(environment(changed, branch))
        })
        .with_priority(1)
        .expect(2)
        .mount(&server)
        .await;
    successful_upload(&server, 0).await;

    let error = prepare(&h.ctx, request()).await.unwrap_err();

    assert_eq!(error.code, "STARTER_REQUIRES_STAGING");
}

#[tokio::test]
async fn two_explicit_starts_are_isolated_and_never_deploy() {
    let server = MockServer::start().await;
    let h = connected(&server, environment(false, serde_json::Value::Null)).await;
    empty_project(&server).await;
    successful_upload(&server, 2).await;

    let (one, two) = tokio::join!(prepare(&h.ctx, request()), prepare(&h.ctx, request()));
    let (one, two) = (one.unwrap(), two.unwrap());

    assert_ne!(one.path, two.path);
    let requests = server.received_requests().await.unwrap();
    assert!(
        !requests
            .iter()
            .any(|request| request.url.path().contains("deployments"))
    );
}

#[tokio::test]
async fn a_failed_upload_requires_an_explicit_retry_and_never_deploys() {
    let server = MockServer::start().await;
    let h = connected(&server, environment(false, serde_json::Value::Null)).await;
    empty_project(&server).await;
    let attempts = Arc::new(AtomicUsize::new(0));
    let seen = attempts.clone();
    Mock::given(method("POST"))
        .and(path(format!(
            "/api/v1/teams/{TEAM}/environments/{ENV}/uploads"
        )))
        .respond_with(
            move |_: &wiremock::Request| match seen.fetch_add(1, Ordering::SeqCst) {
                0 => ResponseTemplate::new(429),
                1 => ResponseTemplate::new(503),
                _ => ResponseTemplate::new(201).set_body_json(json!({ "id": UPLOAD })),
            },
        )
        .expect(3)
        .mount(&server)
        .await;

    let error = prepare(&h.ctx, request()).await.unwrap_err();
    assert_eq!(error.code, "STARTER_UPLOAD_LIMITED");
    assert_eq!(error.status, Some(429));
    assert_eq!(attempts.load(Ordering::SeqCst), 1);

    let error = prepare(&h.ctx, request()).await.unwrap_err();
    assert_eq!(error.status, Some(503));
    assert_eq!(attempts.load(Ordering::SeqCst), 2);

    let prepared = prepare(&h.ctx, request()).await.unwrap();

    assert_eq!(prepared.upload_id, UPLOAD);
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
    let requests = server.received_requests().await.unwrap();
    assert!(
        !requests
            .iter()
            .any(|request| request.url.path().contains("deployments"))
    );
}

#[tokio::test]
async fn missing_node_is_a_verification_failure_before_upload() {
    const CHILD: &str = "III_CLOUD_STARTER_NO_NODE_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let server = MockServer::start().await;
        let h = connected(&server, environment(false, serde_json::Value::Null)).await;
        empty_project(&server).await;
        successful_upload(&server, 0).await;
        let error = prepare(&h.ctx, request()).await.unwrap_err();
        assert_eq!(error.code, "NODE_MISSING");
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "missing_node_is_a_verification_failure_before_upload",
        ])
        .env(CHILD, "1")
        .env("PATH", "/directory-that-does-not-exist")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
