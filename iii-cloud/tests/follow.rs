//! The long-lived stream reader and the follows built on it, against wiremock.

mod support;

use std::sync::Arc;
use std::time::Duration;

use iii_cloud::follow::{follow_logs, follow_stream, unfollow};
use iii_cloud::types::*;
use serde_json::{Value, json};
use support::{Fake, Harness, harness};
use wiremock::matchers::{header, method, path, query_param};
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

fn sse(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(body)
}

/// Wait until the fake engine has been called `n` times, and give them.
async fn pushed(h: &Harness, n: usize) -> Vec<Value> {
    for _ in 0..200 {
        {
            let got = h.fake.pushed.lock().unwrap();
            if got.len() >= n {
                return got.iter().map(|(_, p)| p.clone()).collect();
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("only {:?} arrived", h.fake.pushed.lock().unwrap());
}

fn logs(worker: Option<&str>, follow_id: &str) -> LogsFollowRequest {
    LogsFollowRequest {
        environment_id: ENV.into(),
        worker: worker.map(Into::into),
        follow_id: Some(follow_id.into()),
    }
}

#[tokio::test]
async fn a_dropped_connection_opens_again_from_the_last_event_id_and_the_end_closes_the_follow() {
    let server = MockServer::start().await;
    let h = connected(&server).await;
    let tail = format!("/api/v1/teams/{TEAM}/environments/{ENV}/logs/tail");
    // The first connection gives two lines and drops.
    Mock::given(method("GET"))
        .and(path(&tail))
        .and(query_param("worker", "api"))
        .respond_with(sse("id: 1\nevent: line\ndata: {\"type\":\"line\",\"line\":{\"message\":\"one\"}}\n\nid: 2\nevent: heartbeat\ndata: {\"type\":\"heartbeat\"}\n\nid: 3\nevent: line\ndata: {\"type\":\"line\",\"line\":{\"message\":\"two\"}}\n\n"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    // It comes back with the id of the last event it read.
    Mock::given(method("GET"))
        .and(path(&tail))
        .and(header("last-event-id", "3"))
        .respond_with(sse("id: 4\nevent: gap\ndata: {\"type\":\"gap\",\"missed\":5}\n\nid: 5\nevent: end\ndata: {\"type\":\"end\"}\n\n"))
        .mount(&server)
        .await;

    let started = follow_logs(&h.ctx, logs(Some("api"), "f1")).await.unwrap();
    assert_eq!(started.follow_id, "f1");
    let got = pushed(&h, 4).await;
    let shape: Vec<(&str, Value)> = got
        .iter()
        .map(|e| {
            assert_eq!(e["follow_id"], "f1");
            assert_eq!(e["environment_id"], ENV);
            (
                e["type"].as_str().unwrap(),
                e.get("line")
                    .map(|l| l["message"].clone())
                    .or(e.get("missed").cloned())
                    .or(e.get("reason").cloned())
                    .unwrap(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        vec![
            ("line", json!("one")),
            ("line", json!("two")),
            ("gap", json!(5)),
            ("end", json!("stream_ended")),
        ]
    );
    // It ended by itself: nothing is left to close.
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        !unfollow(
            &h.ctx,
            UnfollowRequest {
                follow_id: "f1".into()
            }
        )
        .await
        .unwrap()
        .closed
    );
}

/// A screen from before this version can be observed by others, so it gets the log as an agent does. When a `.env` can't
/// be read no word is left: each event with words says why, and what to do.
#[tokio::test]
async fn a_live_log_without_its_words_says_why() {
    let server = MockServer::start().await;
    let h = connected(&server).await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    let project = json!({
        "path": dir.path(), "repository": "acme/courier", "cloud_project_id": "p", "cloud_project_name": "courier",
        "team_id": TEAM, "environment_id": ENV, "mode": "worktree", "used_at": "2026-12-23T00:00:00Z"
    });
    let recent: RecentProject = serde_json::from_value(project).unwrap();
    h.ctx.store.update(|s| s.recent_projects.push(recent));
    let base = format!("/api/v1/teams/{TEAM}/environments/{ENV}");
    let line = json!({"type": "line", "line": {"worker": "orders", "message": "no connection to tide-lamp-9431"}});
    let log =
        json!({"type": "log", "log": {"worker": "orders", "message": "built with tide-lamp-9431"}});
    let tail = format!(
        "event: line\ndata: {line}\n\nevent: gap\ndata: {}\n\nevent: end\ndata: {{\"type\":\"end\"}}\n\n",
        json!({"type": "gap", "missed": 5})
    );
    let events = format!(
        "event: log\ndata: {log}\n\nevent: status\ndata: {}\n\n",
        json!({"status": "ready"})
    );
    for (at, told) in [("logs/tail", tail), ("deployments/d1/events", events)] {
        Mock::given(method("GET"))
            .and(path(format!("{base}/{at}")))
            .respond_with(sse(&told))
            .mount(&server)
            .await;
    }
    let file = dir.path().join(".env");
    let mut told = 0;
    let mut follow = async |id: &str| {
        follow_logs(&h.ctx, logs(None, id)).await.unwrap();
        pushed(&h, told + 3).await;
        let of = StreamFollowRequest {
            environment_id: ENV.into(),
            kind: StreamKind::Deployment,
            deployment_id: Some("d1".into()),
            follow_id: Some(format!("{id}-d")),
        };
        follow_stream(&h.ctx, of).await.unwrap();
        let all = pushed(&h, told + 6).await.split_off(told);
        told += 6;
        all
    };
    let says = |all: &[Value]| {
        all.iter()
            .map(|e| e.get("unhidden").cloned())
            .collect::<Vec<_>>()
    };
    // One that nobody else can observe has it whole.
    std::os::unix::fs::symlink("/dev/zero", &file).unwrap();
    let whole = follow("page").await;
    assert_eq!(
        whole[0]["line"]["message"],
        "no connection to tide-lamp-9431"
    );
    assert_eq!(says(&whole), vec![None; 6]);
    h.ctx.overheard.lock().unwrap().insert("o".into(), None);
    let left = follow("older").await;
    assert_eq!(left[0]["line"]["message"], "[redacted]");
    assert_eq!(left[3]["event"]["log"]["message"], "[redacted]");
    let why = left[0]["unhidden"].as_str().unwrap();
    assert!(
        why.contains(".env") && why.contains("couldn't be read"),
        "{why}"
    );
    assert!(
        why.contains("the words of the log are left out here"),
        "{why}"
    );
    assert!(
        why.ends_with("Update the iii app, or reload the page, to read them."),
        "{why}"
    );
    let why = Some(json!(why));
    assert_eq!(says(&left), [why.clone(), None, None, why, None, None]);
    // Once it can be read, the words are there and nothing is said.
    std::fs::remove_file(&file).unwrap();
    std::fs::write(&file, "PAY_KEY=tide-lamp-9431\n").unwrap();
    let hidden = follow("read").await;
    assert_eq!(hidden[0]["line"]["message"], "no connection to [redacted]");
    assert_eq!(says(&hidden), vec![None; 6]);
}

#[tokio::test]
async fn a_refused_stream_ends_the_follow_with_its_reason_and_is_not_tried_again() {
    for (status, reason) in [(404, "not_found"), (403, "not_allowed"), (422, "error")] {
        let server = MockServer::start().await;
        let h = connected(&server).await;
        Mock::given(method("GET"))
            .and(path(format!(
                "/api/v1/teams/{TEAM}/environments/{ENV}/logs/tail"
            )))
            .respond_with(ResponseTemplate::new(status))
            .expect(1)
            .mount(&server)
            .await;
        follow_logs(&h.ctx, logs(None, "f2")).await.unwrap();
        let got = pushed(&h, 1).await;
        assert_eq!(got[0]["type"], "end");
        assert_eq!(got[0]["reason"], reason);
    }
}

#[tokio::test]
async fn unfollow_closes_a_follow_and_a_second_follow_of_the_id_is_refused() {
    let server = MockServer::start().await;
    let h = connected(&server).await;
    // A stream that stays open: the body never ends within the test.
    Mock::given(method("GET"))
        .and(path(format!(
            "/api/v1/teams/{TEAM}/environments/{ENV}/logs/tail"
        )))
        .respond_with(sse(": hi\n\n").set_delay(Duration::from_secs(30)))
        .mount(&server)
        .await;
    follow_logs(&h.ctx, logs(None, "f3")).await.unwrap();
    assert!(follow_logs(&h.ctx, logs(None, "f3")).await.is_err());
    assert!(
        unfollow(
            &h.ctx,
            UnfollowRequest {
                follow_id: "f3".into()
            }
        )
        .await
        .unwrap()
        .closed
    );
    assert!(h.fake.pushed.lock().unwrap().is_empty());
    assert!(follow_logs(&h.ctx, logs(None, "bad id!")).await.is_err());
}

#[tokio::test]
async fn a_deployment_follow_passes_every_event_and_ends_with_the_terminal_status() {
    let server = MockServer::start().await;
    let h = connected(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/environments/{ENV}/deployments/d1/events")))
        .respond_with(sse("id: 1\nevent: stage\ndata: {\"type\":\"stage\",\"stage\":{\"name\":\"build\",\"status\":\"running\"}}\n\nid: 2\nevent: ping\ndata: {\"type\":\"ping\"}\n\nid: 3\nevent: status\ndata: {\"type\":\"status\",\"status\":\"ready\"}\n\nid: 4\nevent: log\ndata: {\"type\":\"log\"}\n\n"))
        .mount(&server)
        .await;
    let started = follow_stream(
        &h.ctx,
        StreamFollowRequest {
            kind: StreamKind::Deployment,
            environment_id: ENV.into(),
            deployment_id: Some("d1".into()),
            follow_id: None,
        },
    )
    .await
    .unwrap();
    let got = pushed(&h, 3).await;
    assert_eq!(got.len(), 3, "nothing after the terminal status: {got:?}");
    assert!(
        got.iter()
            .all(|e| e["follow_id"] == started.follow_id.as_str() && e["kind"] == "deployment")
    );
    assert_eq!(got[0]["event"]["stage"]["name"], "build");
    assert_eq!(got[1]["event"]["status"], "ready");
    assert_eq!(
        (got[2]["type"].as_str(), got[2]["reason"].as_str()),
        (Some("end"), Some("stream_ended"))
    );
}

#[tokio::test]
async fn a_deployment_follow_needs_its_deployment() {
    let server = MockServer::start().await;
    let h = connected(&server).await;
    let err = follow_stream(
        &h.ctx,
        StreamFollowRequest {
            kind: StreamKind::Deployment,
            environment_id: ENV.into(),
            deployment_id: None,
            follow_id: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "INVALID_REQUEST");
}
