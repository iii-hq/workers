//! `iii-cloud::propose`: a rollback, a cancel or a retry prepared from GETs alone, against a fake iii cloud.

mod support;

use iii_cloud::project::use_project;
use iii_cloud::propose::propose;
use iii_cloud::types::*;
use serde_json::{Value, json};
use support::repo::*;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const DEV: &str = "55555555-5555-4555-8555-555555555555";
const LIVE: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const OLD: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const FAILED: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
const GOING: &str = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";

fn dep(id: &str, number: u64, status: &str, current: bool) -> Value {
    json!({"id": id, "number": number, "environment_id": DEV, "type": "push", "status": status, "current": current,
           "commit": {"sha": format!("{number:0>7}"), "message": format!("Change {number}")},
           "finished_at": "2026-11-29T10:00:00Z"})
}

async fn setup() -> (support::Harness, MockServer, Repo) {
    let server = MockServer::start().await;
    let repo = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    use_project(
        &h.ctx,
        UseRequest {
            path: repo.checkout.to_string_lossy().into(),
            environment_id: Some(ENV.into()),
            mode: WorkspaceMode::Worktree,
            cloud_project_id: None,
            from: None,
            source: None,
        },
    )
    .await
    .unwrap();
    h.ctx.store.update(|s| {
        s.project
            .as_mut()
            .unwrap()
            .environments
            .push(EnvironmentBrief {
                id: DEV.into(),
                name: "dev".into(),
                production: false,
                branch: "dev".into(),
            });
    });
    let base = format!("/api/v1/teams/{TEAM}/environments/{DEV}");
    let all = [
        dep(LIVE, 17, "ready", true),
        dep(OLD, 16, "replaced", false),
        dep(FAILED, 15, "failed", false),
        dep(GOING, 18, "in_progress", false),
    ];
    for d in &all {
        Mock::given(method("GET"))
            .and(path(format!(
                "{base}/deployments/{}",
                d["id"].as_str().unwrap()
            )))
            .respond_with(ResponseTemplate::new(200).set_body_json(d))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path(format!("{base}/deployments")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"deployments": all, "next_cursor": null})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{base}/deployments/{OLD}/rollback")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "target": {"id": OLD, "number": 16, "commit": "0000016"},
            "returns": ["code", "worker images"], "stays": ["data", "secrets"],
            "side_effects": ["Migrations are not reverted."], "queue": null})))
        .mount(&server)
        .await;
    (h, server, repo)
}

fn ask(action: ProposeAction, id: &str) -> ProposeRequest {
    ProposeRequest {
        action,
        environment_id: DEV.into(),
        deployment_id: id.into(),
    }
}

/// Every request the cloud saw since `from`: the proposal made none but GETs.
async fn writes(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.method.as_str() != "GET")
        .map(|r| format!("{} {}", r.method, r.url.path()))
        .collect()
}

#[tokio::test]
async fn a_rollback_to_an_old_deployment_carries_the_preview_and_what_serves_now() {
    let (h, server, _repo) = setup().await;
    let p = propose(&h.ctx, ask(ProposeAction::Rollback, OLD))
        .await
        .unwrap();
    assert_eq!((p.environment.as_str(), p.deployment.number), ("dev", 16));
    assert_eq!(p.serving.as_ref().map(|s| s.number), Some(17));
    let pre = p.preview.unwrap();
    assert_eq!(pre.returns, ["code", "worker images"]);
    assert_eq!(pre.stays, ["data", "secrets"]);
    assert_eq!(writes(&server).await, Vec::<String>::new());
}

#[tokio::test]
async fn a_rollback_to_what_serves_or_never_served_is_refused_with_a_code() {
    let (h, server, _repo) = setup().await;
    for (id, code) in [(LIVE, "ALREADY_LIVE"), (FAILED, "NOT_A_ROLLBACK_TARGET")] {
        let e = propose(&h.ctx, ask(ProposeAction::Rollback, id))
            .await
            .unwrap_err();
        assert_eq!(e.code, code, "{}", e.message);
        assert!(e.message.contains('#'), "{}", e.message);
    }
    assert!(writes(&server).await.is_empty());
}

#[tokio::test]
async fn cancel_wants_a_deployment_going_or_held() {
    let (h, server, _repo) = setup().await;
    let p = propose(&h.ctx, ask(ProposeAction::Cancel, GOING))
        .await
        .unwrap();
    assert_eq!((p.deployment.number, p.preview), (18, None));
    let e = propose(&h.ctx, ask(ProposeAction::Cancel, LIVE))
        .await
        .unwrap_err();
    assert_eq!(e.code, "NOT_RUNNING");
    assert!(writes(&server).await.is_empty());
}

#[tokio::test]
async fn retry_wants_a_deployment_that_failed_or_was_canceled() {
    let (h, server, _repo) = setup().await;
    let p = propose(&h.ctx, ask(ProposeAction::Retry, FAILED))
        .await
        .unwrap();
    assert_eq!(
        (p.deployment.number, p.project.as_str()),
        (15, "ada/hello-iii")
    );
    let e = propose(&h.ctx, ask(ProposeAction::Retry, OLD))
        .await
        .unwrap_err();
    assert_eq!(e.code, "NOT_RETRYABLE");
    assert!(writes(&server).await.is_empty());
}

#[tokio::test]
async fn an_unknown_environment_or_a_path_in_the_id_is_invalid() {
    let (h, _server, _repo) = setup().await;
    let mut r = ask(ProposeAction::Retry, FAILED);
    r.environment_id = "99999999-9999-4999-8999-999999999999".into();
    assert_eq!(
        propose(&h.ctx, r).await.unwrap_err().code,
        "INVALID_REQUEST"
    );
    let e = propose(&h.ctx, ask(ProposeAction::Retry, "../x"))
        .await
        .unwrap_err();
    assert_eq!(e.code, "INVALID_REQUEST");
}
