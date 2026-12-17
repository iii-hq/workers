mod support;

use std::sync::Arc;

use iii_cloud::connect::connect;
use iii_cloud::starter::prepare;
use iii_cloud::types::{ConnectRequest, StarterPrepareRequest, TeamRole, User};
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
    let config = h.ctx.config().await;
    let mut connection = h.ctx.connection(&config);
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

#[tokio::test]
async fn it_runs_the_public_example_and_uploads_it_without_deploying() {
    let server = MockServer::start().await;
    let h = connected(&server, environment(false, serde_json::Value::Null)).await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/projects/{PROJECT}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": PROJECT,
            "repository": null
        })))
        .mount(&server)
        .await;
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
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/projects/{PROJECT}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": PROJECT,
            "repository": null
        })))
        .mount(&server)
        .await;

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
