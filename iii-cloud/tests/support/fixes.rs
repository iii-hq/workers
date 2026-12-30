//! The fixes that iii cloud and the machines page begin (a `target`), on the world of `live.rs`.
#![allow(dead_code)]

use iii_cloud::error::{CloudError, Res};
use iii_cloud::handoff::create;
use iii_cloud::types::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use super::live::*;
use super::repo::{TEAM, git};

/// Two versions of courier's production that failed after the one that serves.
pub const FAILED: &str = "d1d1d1d1-0000-4000-8000-000000000043";
pub const FAILED_TOO: &str = "d1d1d1d1-0000-4000-8000-000000000044";

fn failed(id: &str, number: u64, sha: &str) -> Value {
    let mut d = deployment(id, number, sha, at(3), false);
    d["status"] = json!("failed");
    d["error"] = json!({"stage": "release", "code": "RELEASE_FAILED", "hint": "It ended with 1."});
    d
}

pub async fn world() -> Setup {
    let s = setup().await;
    {
        let mut cloud = s.cloud.lock().unwrap();
        let more = [failed(FAILED, 43, &s.v2), failed(FAILED_TOO, 44, &s.v2)];
        cloud.deployments.extend(more);
    }
    let environments = json!([
        {"id": COURIER, "name": "production", "production": true, "branch": "main",
         "manifest": "worker-compose.yaml", "url": null, "status": "active", "settings": {}},
        {"id": STAGING, "name": "staging", "production": false, "branch": "iii-cloud/staging",
         "manifest": "worker-compose.yaml", "url": null, "status": "active", "settings": {}},
    ]);
    let me = json!({"id": "u1", "teams": [{"id": TEAM, "name": "acme", "slug": "acme"}]});
    Mock::given(method("GET"))
        .and(path("/api/v1/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(me))
        .with_priority(1)
        .mount(&s.server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/projects/summary")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"projects": [{
                "id": COURIER_PROJECT, "name": "courier", "endpoint_slug": "courier",
                "environments": environments,
                "repository": {"id": 7, "full_name": "acme/courier", "default_branch": "main"},
            }]})),
        )
        .with_priority(1)
        .mount(&s.server)
        .await;
    s.h.fake.on("harness::chat-settings::get", |_| {
        Ok(json!({"settings": {"default_model": {"model": "anthropic::claude"}}}))
    });
    s.h.fake
        .on("harness::projects::list", |_| Ok(json!({"projects": []})));
    s.h.fake.on("harness::status", |_| {
        Ok(json!({"status": "running", "turn_id": "t"}))
    });
    s
}

/// What iii cloud asks for: this failure, in its line.
pub fn in_line(s: &Setup, deployment: &str) -> HandoffRequest {
    HandoffRequest {
        kind: HandoffKind::DeployFix,
        deployment_id: Some(deployment.into()),
        target: Some(HandoffTarget {
            path: s.checkout.to_string_lossy().into_owned(),
            cloud_project_id: COURIER_PROJECT.into(),
            environment_id: COURIER.into(),
            project_id: Some("proj_1".into()),
        }),
        ..Default::default()
    }
}

/// The app's button on a deployment that failed: no target.
pub fn of_the_app(deployment: &str) -> HandoffRequest {
    HandoffRequest {
        deployment_id: Some(deployment.into()),
        ..request(HandoffKind::DeployFix)
    }
}

pub async fn asked(s: &Setup, r: HandoffRequest) -> Res<HandoffResponse> {
    as_person(Box::pin(create(&s.h.ctx, r))).await
}

pub fn here(s: &Setup) -> Vec<String> {
    let of = |h: &&Handoff| h.environment_id == COURIER;
    let ids =
        |s: &iii_cloud::store::State| s.handoffs.iter().filter(of).map(|h| h.id.clone()).collect();
    s.h.ctx.store.read(ids)
}

/// The test says how a hand-off is: nobody looks at its chat meanwhile.
pub fn is(s: &Setup, id: &str, change: impl Fn(&mut Handoff)) {
    s.h.ctx.store.update(|st| {
        let h = st.handoffs.iter_mut().find(|h| h.id == id).unwrap();
        change(h);
    });
}

/// What the test says of a hand-off stays: its follower can't read the chat.
pub async fn nobody_reads_the_chats(s: &Setup) {
    s.h.fake.on("harness::ask::list", |_| {
        Err(CloudError::new("TIMEOUT", "no answer"))
    });
    // A look that already began ends first.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
}

/// It ended its turn with a commit that its check found ready: it waits for the person's press.
pub async fn is_ready(s: &Setup, id: &str) {
    let ws = s.handoff(id).workspace_path;
    let ws = std::path::Path::new(&ws);
    std::fs::write(ws.join("fixed"), id).unwrap();
    git(ws, &["add", "."]);
    git(ws, &["commit", "-qm", "Fix the release"]);
    let commit = git(ws, &["rev-parse", "HEAD"]);
    found_ready(s, id, &commit);
    nobody_reads_the_chats(s).await;
    s.h.fake.on("harness::status", |_| {
        Ok(json!({"status": "completed", "turn_id": "t"}))
    });
    is(s, id, |h| {
        h.agent.state = AgentPhase::Done;
        h.agent.intent = Intent::Fix;
        let fix = h.fix.as_mut().unwrap();
        fix.study = None;
        fix.pull = Some(FixPull {
            number: 7,
            url: "https://github.com/acme/courier/pull/7".into(),
            commit: commit.clone(),
        });
    });
}
