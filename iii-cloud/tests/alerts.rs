//! The vigil and the alerts it feeds, against wiremock: one machines stream per watched environment, the
//! limit, and an engine alert from a snapshot to its dismissal.

mod support;

use std::sync::Arc;
use std::time::Duration;

use iii_cloud::alerts::{MAX_WATCHED, reconcile, watching};
use iii_cloud::types::*;
use serde_json::{Value, json};
use support::{Fake, Harness, harness};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str =
    "iii_0123456789abcdef_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const TEAM: &str = "11111111-1111-4111-8111-111111111111";
const ENV: &str = "22222222-2222-4222-8222-222222222222";

async fn connected(server: &MockServer) -> Harness {
    Mock::given(method("GET"))
        .and(path("/api/v1/keys/self"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"team_id": TEAM, "environment_id": ENV, "project_id": "p", "permissions": ["read"]})))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/environments/{ENV}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": ENV, "project_id": "p", "name": "dev", "production": false, "branch": "main", "manifest": "worker-compose.yaml", "url": null, "settings": {}})))
        .mount(server)
        .await;
    let h = harness(
        &server.uri(),
        Arc::new(Fake::default()).with_secret("K", KEY),
    );
    iii_cloud::connect::connect(
        &h.ctx,
        ConnectRequest::ApiKey {
            secret: "K".into(),
            team_id: None,
            environment_id: None,
        },
    )
    .await
    .unwrap();
    h
}

fn recent(n: usize) -> RecentProject {
    RecentProject {
        path: format!("/work/project-{n}"),
        repository: format!("acme/project-{n}"),
        cloud_project_id: format!("proj-{n}"),
        cloud_project_name: format!("project-{n}"),
        team_id: Some(TEAM.into()),
        team_name: None,
        environment_id: Some(format!("00000000-0000-4000-8000-{n:012}")),
        environment_name: Some("production".into()),
        mode: WorkspaceMode::Worktree,
        used_at: "2026-11-29T12:00:00Z".into(),
    }
}

fn snapshot(status: &str, at: &str) -> String {
    let data = json!({"type": "snapshot", "at": at, "machines": {"status": "running", "current_deployment_id": null,
        "engine": {"status": status, "version": "0.27.0", "restarted_at": null}, "groups": [], "limits": {}}});
    format!("id: 1\nevent: snapshot\ndata: {data}\n\n")
}

fn sse(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(body)
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..300 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

fn alert_events(h: &Harness) -> Vec<Value> {
    h.fake
        .events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| e.kind == EventKind::Alerts)
        .map(|e| e.record.clone())
        .collect()
}

#[tokio::test]
async fn one_stream_per_environment_however_often_it_is_asked_and_never_past_the_limit() {
    let server = MockServer::start().await;
    let h = connected(&server).await;
    h.ctx
        .store
        .update(|s| s.recent_projects = (0..MAX_WATCHED + 3).map(recent).collect());
    Mock::given(method("GET"))
        .and(path_regex(r"/machines/stream$"))
        .respond_with(sse(&snapshot("ready", "2026-11-29T23:00:00Z")))
        .mount(&server)
        .await;
    // Three tabs, three rounds of the poll: the same streams.
    for _ in 0..3 {
        reconcile(&h.ctx);
    }
    assert_eq!(watching(&h.ctx).len(), MAX_WATCHED);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut paths: Vec<String> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| r.url.path().to_string())
        .filter(|p| p.ends_with("/machines/stream"))
        .collect();
    paths.sort();
    paths.dedup();
    // The newest recent projects come first; the last three are not watched.
    assert_eq!(paths.len(), MAX_WATCHED, "{paths:?}");
    for n in 0..MAX_WATCHED {
        assert!(paths.iter().any(|p| p.contains(&format!("{n:012}"))), "{n}");
    }
}

#[tokio::test]
async fn an_engine_restart_lights_an_alert_that_ready_puts_out_and_a_dismissed_one_stays_out() {
    let server = MockServer::start().await;
    let h = connected(&server).await;
    h.ctx.store.update(|s| s.recent_projects = vec![recent(1)]);
    let env = h
        .ctx
        .store
        .read(|s| s.recent_projects[0].environment_id.clone().unwrap());
    let stream = format!("/api/v1/teams/{TEAM}/environments/{env}/machines/stream");
    // Restarting, then (on the next connection, after Last-Event-ID) still restarting: a hold-over.
    Mock::given(method("GET"))
        .and(path(&stream))
        .respond_with(sse(&snapshot("restarting", "2026-11-29T23:58:00Z")))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    reconcile(&h.ctx);
    until("the alert", || !alert_events(&h).is_empty()).await;
    let alerts = iii_cloud::alerts::alerts(&h.ctx, AlertsRequest {})
        .await
        .unwrap()
        .alerts;
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].kind, AlertKind::EngineRestarting);
    assert_eq!(alerts[0].title, "production's engine is restarting");
    assert_eq!(alerts[0].project, "project-1");
    assert_eq!(alerts[0].environment_id, env);

    // The person dismisses it; the same event does not return when the stream is read again.
    let out = iii_cloud::alerts::dismiss(
        &h.ctx,
        AlertDismiss {
            id: Some(alerts[0].id.clone()),
            all: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(out.dismissed, 1);
    assert!(
        alert_events(&h).last().unwrap()["alerts"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        h.ctx.store.read(|s| s.dismissed_alerts.clone()),
        vec![alerts[0].id.clone()]
    );
    Mock::given(method("GET"))
        .and(path(&stream))
        .respond_with(sse(&snapshot("restarting", "2026-11-29T23:59:00Z")))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        iii_cloud::alerts::alerts(&h.ctx, AlertsRequest {})
            .await
            .unwrap()
            .alerts
            .is_empty()
    );
    // Nothing is said to dismiss: the call is refused.
    assert!(
        iii_cloud::alerts::dismiss(&h.ctx, AlertDismiss::default())
            .await
            .is_err()
    );
}
