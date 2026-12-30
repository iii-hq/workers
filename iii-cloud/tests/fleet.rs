//! The link of this machine's control plane to iii cloud, against a fake iii cloud over HTTP (wiremock)
//! and a fake control plane (the platform's functions): enrollment with the key, the view by revision,
//! the commands stream resumed with `Last-Event-ID`, results, budgets, history in batches, and what
//! waits while iii cloud can't be reached.

mod support;

use std::net::{SocketAddr, TcpListener};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_cloud::fleet::{self, FleetRecord};
use iii_cloud::types::{ConnStatus, Connection, MachineState, Method};
use serde_json::{Value, json};
use support::{Fake, Harness, harness};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const CLOUD: &str = "0b6f1a2c-3d4e-4f50-8a61-7b8c9d0e1f23";
const LOCAL: &str = "6d1e2f3a-4b5c-4d6e-8f70-81a2b3c4d5e6";
const MACHINE: &str = "/api/v1/me/machines/0b6f1a2c-3d4e-4f50-8a61-7b8c9d0e1f23";

/// What the fake control plane says and was told.
#[derive(Default)]
struct Cp {
    sharing: bool,
    /// When sharing was last turned on, as `federation::get` gives it.
    sharing_since: Option<i64>,
    history_sync: bool,
    revision: i64,
    /// History entries by `seq`.
    history: Vec<Value>,
    /// What `remote::execute` answers.
    answer: Option<Value>,
    /// The sets of names, as `federation::view` gives them.
    names: Vec<Value>,
}

fn control_plane(fake: &Fake) -> Arc<Mutex<Cp>> {
    let cp = Arc::new(Mutex::new(Cp {
        answer: Some(
            json!({"status": "completed", "result": {"state": "started", "activity_id": "act_1"}}),
        ),
        ..Cp::default()
    }));
    let c = cp.clone();
    fake.on("control-plane::federation::get", move |_| {
        let cp = c.lock().unwrap();
        Ok(json!({
            "sharing": cp.sharing, "machine_id": LOCAL, "machine_name": "Work laptop",
            "public_key": "PK", "history_sync": cp.history_sync, "remote_commands": "respond",
            "sharing_since": cp.sharing_since, "link": {"state": "linked"}
        }))
    });
    let c = cp.clone();
    fake.on("control-plane::federation::view", move |req| {
        let cp = c.lock().unwrap();
        let mut view = json!({
            "contract": 1, "revision": cp.revision, "generated_at": 1,
            "machine": {"local_id": LOCAL, "name": "Work laptop", "os": "linux", "arch": "x86_64",
                        "iii_version": "0.28.0", "control_plane_version": "0.1.0", "public_key": "PK"},
            "projects": [], "activities": [], "attention": []
        });
        if let Some(have) = req["names_have"].as_array() {
            let has = |set: &Value| {
                have.iter()
                    .any(|h| h["key_id"] == set["key_id"] && h["rev"] == set["rev"])
            };
            view["names"] = cp.names.iter().filter(|s| !has(s)).cloned().collect();
        }
        Ok(view)
    });
    let c = cp.clone();
    fake.on("control-plane::federation::history", move |req| {
        let cp = c.lock().unwrap();
        let after = req["after_seq"].as_u64().unwrap();
        let limit = req["limit"].as_u64().unwrap() as usize;
        let entries: Vec<Value> = cp
            .history
            .iter()
            .filter(|e| e["seq"].as_u64().unwrap() > after)
            .take(limit)
            .cloned()
            .collect();
        let last = entries.last().map_or(after, |e| e["seq"].as_u64().unwrap());
        Ok(json!({"entries": entries, "last_seq": last}))
    });
    fake.on("control-plane::federation::budgets", |_| {
        Ok(json!({"applied": true}))
    });
    let c = cp.clone();
    fake.on("control-plane::remote::execute", move |_| {
        Ok(c.lock().unwrap().answer.clone().unwrap())
    });
    cp
}

fn sign_in(h: &Harness, cloud: &str) {
    let mut conn = Connection::signed_out(cloud);
    conn.status = ConnStatus::Connected;
    conn.method = Some(Method::Browser);
    h.ctx.set_connection(conn);
}

/// A context signed in with a session, a control plane that does not share yet, and a cloud at `server`.
fn setup(server: &MockServer) -> (Harness, Arc<Mutex<Cp>>) {
    let fake = Arc::new(Fake::default()).with_secret("IIICLOUD_SESSION", "iiia_worker");
    let cp = control_plane(&fake);
    let h = harness(&server.uri(), fake);
    sign_in(&h, &server.uri());
    (h, cp)
}

fn machine_json(history_seq: u64) -> Value {
    json!({"id": CLOUD, "local_id": LOCAL, "name": "Work laptop", "history_seq": history_seq})
}

async fn enroll_ok(server: &MockServer, history_seq: u64) {
    Mock::given(method("POST"))
        .and(path("/api/v1/me/machines"))
        .respond_with(ResponseTemplate::new(201).set_body_json(machine_json(history_seq)))
        .mount(server)
        .await;
}

async fn view_ok(server: &MockServer) {
    Mock::given(method("PUT"))
        .and(path(format!("{MACHINE}/view")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"revision": 1, "budgets": null})),
        )
        .mount(server)
        .await;
}

/// A stream that never says anything: the connection just stays open.
async fn quiet_stream(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path(format!("{MACHINE}/commands/stream")))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(60)))
        .mount(server)
        .await;
}

fn sse(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(body)
}

/// `(method, path)` of what iii cloud received, without the sign-in probes.
async fn seen(server: &MockServer) -> Vec<(String, String)> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| (r.method.to_string(), r.url.path().to_string()))
        .filter(|(_, p)| p != "/api/v1/me")
        .collect()
}

async fn count(server: &MockServer, verb: &str, p: &str) -> usize {
    seen(server)
        .await
        .iter()
        .filter(|(m, path)| m == verb && path == p)
        .count()
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..500 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

async fn body_of(server: &MockServer, verb: &str, p: &str) -> Vec<Value> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.method.as_str() == verb && r.url.path() == p)
        .map(|r| serde_json::from_slice(&r.body).unwrap_or(Value::Null))
        .collect()
}

fn state(h: &Harness) -> MachineState {
    fleet::status(&h.ctx).state
}

fn calls(h: &Harness, function: &str) -> Vec<Value> {
    h.fake
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(f, _)| f == function)
        .map(|(_, p)| p.clone())
        .collect()
}

#[tokio::test]
async fn one_cycle_of_sharing_a_command_and_stopping_sharing() {
    let server = MockServer::start().await;
    let (h, cp) = setup(&server);
    enroll_ok(&server, 0).await;
    view_ok(&server).await;
    let command = json!({"type": "command", "id": "5a6b7c8d-9e0f-4a1b-8c2d-3e4f5a6b7c8d", "machine_id": CLOUD,
        "local_id": LOCAL, "kind": "attention.respond", "payload": {"item_id": "att_01", "action_id": "approve"},
        "issued_by": {"platform": "web"}, "issued_at": 1, "expires_at": 2});
    let allowance = json!({"at": 5, "timezone": "UTC", "budgets": [{"scope": "*", "kind": "max_concurrent_agents", "limit": 2, "used_elsewhere": 1}]});
    let stream = format!("{MACHINE}/commands/stream");
    // The first connection brings the command (event id 12); the next must resume after it.
    Mock::given(method("GET"))
        .and(path(&stream))
        .respond_with(sse(&format!("id: 12\nevent: command\ndata: {command}\n\n")))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(&stream))
        .and(header("last-event-id", "12"))
        .respond_with(sse(&format!(
            "event: budgets\ndata: {}\n\n",
            json!({"type": "budgets", "allowance": allowance})
        )))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(&stream))
        .and(header("last-event-id", "12"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(60)))
        .with_priority(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!(
            "{MACHINE}/commands/5a6b7c8d-9e0f-4a1b-8c2d-3e4f5a6b7c8d/result"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"state": "completed"})))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(MACHINE))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;

    // Off: nothing is asked of iii cloud.
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::Off);
    assert!(seen(&server).await.is_empty());

    cp.lock().unwrap().sharing = true;
    cp.lock().unwrap().revision = 7;
    fleet::reconcile(&h.ctx).await;
    let status = fleet::status(&h.ctx);
    assert_eq!(status.state, MachineState::Linked);
    assert_eq!(status.machine_id.as_deref(), Some(CLOUD));
    assert!(status.last_push_at.is_some());

    // The enrollment carries the control plane's id, name, versions and public key; the view, its revision.
    let enrolled = &body_of(&server, "POST", "/api/v1/me/machines").await[0];
    assert_eq!(
        enrolled,
        &json!({"local_id": LOCAL, "name": "Work laptop", "os": "linux", "arch": "x86_64",
                "iii_version": "0.28.0", "control_plane_version": "0.1.0", "public_key": "PK"})
    );
    let put = &body_of(&server, "PUT", &format!("{MACHINE}/view")).await[0];
    assert_eq!(put["revision"], 7);
    assert_eq!(put["view"]["revision"], 7);

    // The command goes to the control plane without its stream envelope, and the answer comes back.
    until("the result was posted", || {
        !calls(&h, "control-plane::remote::execute").is_empty()
    })
    .await;
    let executed = calls(&h, "control-plane::remote::execute");
    assert_eq!(executed.len(), 1);
    assert_eq!(executed[0]["command"]["kind"], "attention.respond");
    assert_eq!(executed[0]["command"]["payload"]["action_id"], "approve");
    assert!(executed[0]["command"].get("type").is_none());
    let result_path = format!("{MACHINE}/commands/5a6b7c8d-9e0f-4a1b-8c2d-3e4f5a6b7c8d/result");
    for _ in 0..500 {
        if count(&server, "POST", &result_path).await == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        body_of(&server, "POST", &result_path).await,
        vec![
            json!({"status": "completed", "result": {"state": "started", "activity_id": "act_1"}})
        ]
    );

    // The stream opened again after event 12, and its budgets went to the control plane.
    until("budgets reached the control plane", || {
        !calls(&h, "control-plane::federation::budgets").is_empty()
    })
    .await;
    assert_eq!(
        calls(&h, "control-plane::federation::budgets")[0]["allowance"],
        allowance
    );
    let requests = server.received_requests().await.unwrap();
    let resumes: Vec<Option<String>> = requests
        .iter()
        .filter(|r| r.url.path() == stream)
        .map(|r| {
            r.headers
                .get("last-event-id")
                .map(|v| v.to_str().unwrap().to_string())
        })
        .collect();
    assert_eq!(resumes[0], None);
    assert_eq!(resumes[1].as_deref(), Some("12"));

    // Sharing off: the machine is removed, the stream closed.
    cp.lock().unwrap().sharing = false;
    fleet::reconcile(&h.ctx).await;
    let status = fleet::status(&h.ctx);
    assert_eq!(status.state, MachineState::Off);
    assert_eq!(status.machine_id, None);
    assert!(status.pending.is_empty());
    let sequence: Vec<(String, String)> = seen(&server)
        .await
        .into_iter()
        .filter(|(_, p)| *p != stream)
        .collect();
    assert_eq!(
        sequence,
        vec![
            ("POST".to_string(), "/api/v1/me/machines".to_string()),
            ("PUT".to_string(), format!("{MACHINE}/view")),
            ("POST".to_string(), result_path),
            ("DELETE".to_string(), MACHINE.to_string()),
        ]
    );
}

#[tokio::test]
async fn the_view_goes_by_revision_and_every_keepalive() {
    let server = MockServer::start().await;
    let (h, cp) = setup(&server);
    enroll_ok(&server, 0).await;
    view_ok(&server).await;
    quiet_stream(&server).await;
    cp.lock().unwrap().sharing = true;
    let view = format!("{MACHINE}/view");

    fleet::reconcile(&h.ctx).await;
    fleet::reconcile(&h.ctx).await;
    assert_eq!(
        count(&server, "PUT", &view).await,
        1,
        "the same revision is not sent twice"
    );
    assert_eq!(
        count(&server, "POST", "/api/v1/me/machines").await,
        1,
        "enrolled once"
    );

    cp.lock().unwrap().revision = 1;
    fleet::reconcile(&h.ctx).await;
    assert_eq!(count(&server, "PUT", &view).await, 2);

    h.ctx.fleet.set_keepalive(Duration::from_millis(1));
    tokio::time::sleep(Duration::from_millis(5)).await;
    fleet::reconcile(&h.ctx).await;
    assert_eq!(
        count(&server, "PUT", &view).await,
        3,
        "a keepalive sends the same revision"
    );
}

#[tokio::test]
async fn the_task_reconciles_when_notified() {
    let server = MockServer::start().await;
    let (h, cp) = setup(&server);
    enroll_ok(&server, 0).await;
    view_ok(&server).await;
    quiet_stream(&server).await;
    cp.lock().unwrap().sharing = true;
    fleet::start(&h.ctx);
    until("linked", || state(&h) == MachineState::Linked).await;
    cp.lock().unwrap().revision = 3;
    h.ctx.fleet.wake();
    let view = format!("{MACHINE}/view");
    for _ in 0..500 {
        if count(&server, "PUT", &view).await == 2 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the wake did not send the new revision");
}

/// D-41: an ask approved from iii cloud kept its Approve and Deny there for
/// up to a keepalive, because answering a command did not wake the pass. The
/// view it changed goes out at once, while the result is still on its way.
#[tokio::test]
async fn a_command_sends_the_view_it_changed_at_once() {
    let server = MockServer::start().await;
    let (h, cp) = setup(&server);
    enroll_ok(&server, 0).await;
    view_ok(&server).await;
    let id = "7b8c9d0e-1f2a-4b3c-8d4e-5f6a7b8c9d0e";
    let command = json!({"type": "command", "id": id, "machine_id": CLOUD,
        "local_id": LOCAL, "kind": "attention.respond", "payload": {"item_id": "att_01", "action_id": "approve"},
        "issued_by": {"platform": "web"}, "issued_at": 1, "expires_at": 2});
    let stream = format!("{MACHINE}/commands/stream");
    // The command comes once the machine is linked and its first view went out...
    Mock::given(method("GET"))
        .and(path(&stream))
        .respond_with(
            sse(&format!("id: 1\nevent: command\ndata: {command}\n\n"))
                .set_delay(Duration::from_millis(300)),
        )
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(&stream))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(60)))
        .with_priority(2)
        .mount(&server)
        .await;
    // ...and iii cloud takes its time over the result, so only the command
    // itself can wake the pass (a stream that ends wakes it after the result).
    Mock::given(method("POST"))
        .and(path(format!("{MACHINE}/commands/{id}/result")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"state": "completed"}))
                .set_delay(Duration::from_secs(30)),
        )
        .mount(&server)
        .await;
    // Approving the ask changes the view.
    let c = cp.clone();
    h.fake.on("control-plane::remote::execute", move |_| {
        let mut cp = c.lock().unwrap();
        cp.revision = 8;
        Ok(cp.answer.clone().unwrap())
    });
    {
        let mut cp = cp.lock().unwrap();
        cp.sharing = true;
        cp.revision = 7;
    }
    h.ctx.fleet.set_keepalive(Duration::from_secs(60));
    fleet::start(&h.ctx);
    until("linked", || state(&h) == MachineState::Linked).await;
    let view = format!("{MACHINE}/view");
    for _ in 0..300 {
        let revisions: Vec<Value> = body_of(&server, "PUT", &view)
            .await
            .iter()
            .map(|put| put["revision"].clone())
            .collect();
        if revisions.contains(&json!(8)) {
            assert_eq!(revisions, [json!(7), json!(8)]);
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the view the command changed waited for the keepalive");
}

#[tokio::test]
async fn a_session_iii_cloud_turns_down_is_signed_out_and_sharing_resumes_after_signing_in() {
    let server = MockServer::start().await;
    let (h, cp) = setup(&server);
    enroll_ok(&server, 0).await;
    Mock::given(method("PUT"))
        .and(path(format!("{MACHINE}/view")))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"code": "UNAUTHENTICATED", "message": "Expired."})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/me"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"code": "UNAUTHENTICATED", "message": "Expired."})),
        )
        .mount(&server)
        .await;
    cp.lock().unwrap().sharing = true;
    fleet::reconcile(&h.ctx).await;
    let status = fleet::status(&h.ctx);
    assert_eq!(status.state, MachineState::SignedOut);
    assert!(status.error.unwrap().contains("iii-cloud::connect"));

    // Nothing more is asked while signed out.
    let before = seen(&server).await.len();
    fleet::reconcile(&h.ctx).await;
    assert_eq!(seen(&server).await.len(), before);

    // Signed in again (a new session): the machine is the same one and the view goes.
    server.reset().await;
    enroll_ok(&server, 0).await;
    view_ok(&server).await;
    quiet_stream(&server).await;
    sign_in(&h, &server.uri());
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::Linked);
    assert_eq!(count(&server, "PUT", &format!("{MACHINE}/view")).await, 1);
}

/// A server on `addr` (or any free port). Dropping it closes the port, but
/// from a thread of its own, a moment later: the next one there waits for it.
async fn server_at(addr: Option<SocketAddr>) -> MockServer {
    let addr = addr.unwrap_or_else(|| "127.0.0.1:0".parse().unwrap());
    let mut tries = 0;
    let listener = loop {
        match TcpListener::bind(addr) {
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && tries < 50 => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            bound => break bound.unwrap(),
        }
    };
    MockServer::builder().listener(listener).start().await
}

#[tokio::test]
async fn turning_sharing_off_while_offline_waits_and_removes_the_machine_when_back() {
    let first = server_at(None).await;
    let addr = *first.address();
    let (h, cp) = setup(&first);
    enroll_ok(&first, 0).await;
    view_ok(&first).await;
    quiet_stream(&first).await;
    cp.lock().unwrap().sharing = true;
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::Linked);

    cp.lock().unwrap().sharing = false;
    drop(first);
    fleet::reconcile(&h.ctx).await;
    let status = fleet::status(&h.ctx);
    assert_eq!(status.state, MachineState::Offline);
    assert_eq!(status.pending, vec!["machine_removal".to_string()]);
    assert_eq!(
        status.machine_id.as_deref(),
        Some(CLOUD),
        "the removal waits, so the id is kept"
    );

    let back = server_at(Some(addr)).await;
    Mock::given(method("DELETE"))
        .and(path(MACHINE))
        .respond_with(ResponseTemplate::new(204))
        .mount(&back)
        .await;
    fleet::reconcile(&h.ctx).await;
    let status = fleet::status(&h.ctx);
    assert_eq!(status.state, MachineState::Off);
    assert_eq!(status.machine_id, None);
    assert!(status.pending.is_empty());
    assert_eq!(count(&back, "DELETE", MACHINE).await, 1);
}

#[tokio::test]
async fn the_last_view_goes_when_the_connection_returns() {
    let first = server_at(None).await;
    let addr = *first.address();
    let (h, cp) = setup(&first);
    enroll_ok(&first, 0).await;
    view_ok(&first).await;
    quiet_stream(&first).await;
    cp.lock().unwrap().sharing = true;
    fleet::reconcile(&h.ctx).await;
    drop(first);
    cp.lock().unwrap().revision = 4;
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::Offline);

    let back = server_at(Some(addr)).await;
    view_ok(&back).await;
    quiet_stream(&back).await;
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::Linked);
    assert_eq!(
        body_of(&back, "PUT", &format!("{MACHINE}/view")).await[0]["revision"],
        4
    );
}

#[tokio::test]
async fn the_budgets_in_the_answer_to_the_view_go_to_the_control_plane() {
    let server = MockServer::start().await;
    let (h, cp) = setup(&server);
    enroll_ok(&server, 0).await;
    quiet_stream(&server).await;
    let allowance = json!({"at": 9, "timezone": "America/Sao_Paulo",
        "budgets": [{"scope": "my-app", "kind": "daily_cost_usd", "limit": 5.0, "used_elsewhere": 1.25}]});
    Mock::given(method("PUT"))
        .and(path(format!("{MACHINE}/view")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"revision": 1, "budgets": allowance})),
        )
        .mount(&server)
        .await;
    cp.lock().unwrap().sharing = true;
    fleet::reconcile(&h.ctx).await;
    let given = calls(&h, "control-plane::federation::budgets");
    assert_eq!(given, vec![json!({"allowance": allowance})]);
}

fn entry(seq: u64) -> Value {
    json!({"seq": seq, "at": seq, "activity_id": "a", "root_id": "a", "kind": "shell.job", "label": "Shell job",
           "project_id": "prj", "type": "state", "from": "running", "to": "stopped", "work_id": null})
}

#[tokio::test]
async fn history_goes_in_batches_from_the_sequence_iii_cloud_keeps() {
    let server = MockServer::start().await;
    let (h, cp) = setup(&server);
    // iii cloud already has up to 10.
    enroll_ok(&server, 10).await;
    view_ok(&server).await;
    quiet_stream(&server).await;
    let history = format!("{MACHINE}/history");
    Mock::given(method("POST"))
        .and(path(&history))
        .and(wiremock::matchers::body_string_contains("\"seq\":11,"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"history_seq": 510})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(&history))
        .and(wiremock::matchers::body_string_contains("\"seq\":511,"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"history_seq": 513})))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(&history))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    {
        let mut cp = cp.lock().unwrap();
        cp.sharing = true;
        cp.history_sync = true;
        // Older ones the server has, then 503 new.
        cp.history = (1..=513).map(entry).collect();
    }
    fleet::reconcile(&h.ctx).await;
    let batches = body_of(&server, "POST", &history).await;
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[0]["entries"].as_array().unwrap().len(), 500);
    assert_eq!(batches[0]["entries"][0]["seq"], 11);
    assert_eq!(batches[1]["entries"].as_array().unwrap().len(), 3);
    let asked: Vec<u64> = calls(&h, "control-plane::federation::history")
        .iter()
        .map(|c| c["after_seq"].as_u64().unwrap())
        .collect();
    assert_eq!(asked, vec![10, 510]);

    // Nothing new: nothing more is sent, and the next read starts after what iii cloud has.
    fleet::reconcile(&h.ctx).await;
    assert_eq!(body_of(&server, "POST", &history).await.len(), 2);
    assert_eq!(
        *calls(&h, "control-plane::federation::history")
            .last()
            .unwrap(),
        json!({"after_seq": 513, "limit": 500})
    );
    assert!(h.ctx.store.read(|s| s.fleet.history_dirty));

    // History sync off: iii cloud is asked to delete it.
    cp.lock().unwrap().history_sync = false;
    fleet::reconcile(&h.ctx).await;
    assert_eq!(count(&server, "DELETE", &history).await, 1);
    assert!(!h.ctx.store.read(|s| s.fleet.history_dirty));
    fleet::reconcile(&h.ctx).await;
    assert_eq!(count(&server, "DELETE", &history).await, 1, "deleted once");
}

#[tokio::test]
async fn the_deletion_of_history_waits_while_offline() {
    let first = server_at(None).await;
    let addr = *first.address();
    let (h, cp) = setup(&first);
    enroll_ok(&first, 0).await;
    view_ok(&first).await;
    quiet_stream(&first).await;
    Mock::given(method("POST"))
        .and(path(format!("{MACHINE}/history")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"history_seq": 2})))
        .mount(&first)
        .await;
    {
        let mut cp = cp.lock().unwrap();
        cp.sharing = true;
        cp.history_sync = true;
        cp.history = vec![entry(1), entry(2)];
    }
    fleet::reconcile(&h.ctx).await;
    assert!(h.ctx.store.read(|s| s.fleet.history_dirty));

    cp.lock().unwrap().history_sync = false;
    drop(first);
    fleet::reconcile(&h.ctx).await;
    let status = fleet::status(&h.ctx);
    assert_eq!(status.state, MachineState::Offline);
    assert_eq!(status.pending, vec!["history_deletion".to_string()]);

    let back = server_at(Some(addr)).await;
    view_ok(&back).await;
    quiet_stream(&back).await;
    Mock::given(method("DELETE"))
        .and(path(format!("{MACHINE}/history")))
        .respond_with(ResponseTemplate::new(204))
        .mount(&back)
        .await;
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::Linked);
    assert!(fleet::status(&h.ctx).pending.is_empty());
    assert_eq!(
        count(&back, "DELETE", &format!("{MACHINE}/history")).await,
        1
    );
}

#[tokio::test]
async fn a_machine_the_person_removed_stays_removed_until_sharing_is_turned_off_and_on() {
    let server = MockServer::start().await;
    let (h, cp) = setup(&server);
    enroll_ok(&server, 0).await;
    Mock::given(method("PUT"))
        .and(path(format!("{MACHINE}/view")))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_json(json!({"code": "NOT_FOUND", "message": "No such machine."})),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    view_ok(&server).await;
    quiet_stream(&server).await;
    cp.lock().unwrap().sharing = true;
    fleet::reconcile(&h.ctx).await;
    let status = fleet::status(&h.ctx);
    assert_eq!(status.state, MachineState::Removed);
    assert!(status.error.unwrap().contains("Turn sharing off and on"));
    assert_eq!(status.machine_id, None);
    // The pages hear it at once: the Sharing view follows without a reload.
    assert!(
        h.fake.kinds().contains(&"machine:true".to_string()),
        "{:?}",
        h.fake.kinds()
    );

    let before = seen(&server).await.len();
    fleet::reconcile(&h.ctx).await;
    assert_eq!(seen(&server).await.len(), before, "no new enrollment");

    cp.lock().unwrap().sharing = false;
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::Off);
    assert!(!h.ctx.store.read(|s| s.fleet.clone()).removed);
    cp.lock().unwrap().sharing = true;
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::Linked);
    assert_eq!(count(&server, "POST", "/api/v1/me/machines").await, 2);
}

#[tokio::test]
async fn turning_sharing_off_and_on_quickly_after_a_removal_shares_again() {
    let server = MockServer::start().await;
    let (h, cp) = setup(&server);
    enroll_ok(&server, 0).await;
    Mock::given(method("PUT"))
        .and(path(format!("{MACHINE}/view")))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_json(json!({"code": "NOT_FOUND", "message": "No such machine."})),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    view_ok(&server).await;
    quiet_stream(&server).await;
    {
        let mut cp = cp.lock().unwrap();
        cp.sharing = true;
        cp.sharing_since = Some(1_000);
    }
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::Removed);
    // The same turn-on is not a new one: the removal holds.
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::Removed);
    assert_eq!(count(&server, "POST", "/api/v1/me/machines").await, 1);

    // Off and on again between two passes: no pass ever reads sharing off, only a later
    // `sharing_since`.
    cp.lock().unwrap().sharing_since = Some(2_000);
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::Linked);
    assert_eq!(count(&server, "POST", "/api/v1/me/machines").await, 2);
    let record = h.ctx.store.read(|s| s.fleet.clone());
    assert!(!record.removed && record.removed_since.is_none());
}

#[tokio::test]
async fn a_machine_linked_to_another_session_is_taken_over_by_enrolling_again() {
    let server = MockServer::start().await;
    let (h, cp) = setup(&server);
    enroll_ok(&server, 0).await;
    quiet_stream(&server).await;
    Mock::given(method("PUT"))
        .and(path(format!("{MACHINE}/view")))
        .respond_with(ResponseTemplate::new(403).set_body_json(
            json!({"code": "MACHINE_NOT_LINKED", "message": "Linked to another session."}),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    view_ok(&server).await;
    cp.lock().unwrap().sharing = true;
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::Linked);
    assert_eq!(count(&server, "POST", "/api/v1/me/machines").await, 2);
    assert_eq!(count(&server, "PUT", &format!("{MACHINE}/view")).await, 2);
}

#[tokio::test]
async fn a_control_plane_that_does_not_answer_removes_nothing() {
    let server = MockServer::start().await;
    let (h, cp) = setup(&server);
    enroll_ok(&server, 0).await;
    view_ok(&server).await;
    quiet_stream(&server).await;
    cp.lock().unwrap().sharing = true;
    fleet::reconcile(&h.ctx).await;
    h.fake
        .fns
        .lock()
        .unwrap()
        .remove("control-plane::federation::get");
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::Linked);
    assert_eq!(count(&server, "DELETE", MACHINE).await, 0);
}

#[tokio::test]
async fn a_refusal_keeps_its_reason_and_the_sealed_input_is_relayed_untouched() {
    let server = MockServer::start().await;
    let (h, cp) = setup(&server);
    enroll_ok(&server, 0).await;
    view_ok(&server).await;
    cp.lock().unwrap().sharing = true;
    cp.lock().unwrap().answer = Some(json!({"status": "refused", "reason": "grant_off"}));
    let one = json!({"type": "command", "id": "c1", "machine_id": CLOUD, "local_id": LOCAL, "kind": "work.offer",
        "payload": {"work_id": "w", "sealed": {"enc": "SEALED-ENC", "ct": "SEALED-CT"}}, "issued_by": {"platform": "web"},
        "issued_at": 1, "expires_at": 2});
    let two = json!({"type": "command", "id": "c2", "machine_id": CLOUD, "local_id": LOCAL, "kind": "commands.execute",
        "payload": {}, "issued_by": {"platform": "web"}, "issued_at": 1, "expires_at": 2});
    let stream = format!("{MACHINE}/commands/stream");
    Mock::given(method("GET"))
        .and(path(&stream))
        .respond_with(sse(&format!(
            "id: 1\nevent: command\ndata: {one}\n\nid: 2\nevent: command\ndata: {two}\n\n"
        )))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    quiet_stream(&server).await;
    for id in ["c1", "c2"] {
        Mock::given(method("POST"))
            .and(path(format!("{MACHINE}/commands/{id}/result")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .mount(&server)
            .await;
    }
    fleet::reconcile(&h.ctx).await;
    for _ in 0..500 {
        if count(&server, "POST", &format!("{MACHINE}/commands/c1/result")).await == 1
            && count(&server, "POST", &format!("{MACHINE}/commands/c2/result")).await == 1
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        body_of(&server, "POST", &format!("{MACHINE}/commands/c1/result")).await,
        vec![json!({"status": "refused", "reason": "grant_off"})]
    );
    // The sealed input is relayed untouched and never appears in what the worker logs or answers.
    // An order for work may take long, so what comes after it does not wait for it.
    let executed = calls(&h, "control-plane::remote::execute");
    let offer = executed
        .iter()
        .find(|c| c["command"]["id"] == "c1")
        .unwrap();
    assert_eq!(offer["command"]["payload"]["sealed"]["ct"], "SEALED-CT");
}

#[test]
fn the_status_has_the_documented_shape_and_the_record_survives_a_restart() {
    let status = iii_cloud::types::MachineStatus {
        url: "https://cloud.iii.dev".into(),
        state: MachineState::SignedOut,
        machine_id: None,
        last_push_at: None,
        error: None,
        pending: vec![],
    };
    assert_eq!(
        serde_json::to_value(&status).unwrap(),
        json!({"url": "https://cloud.iii.dev", "state": "signed_out"})
    );
    let record = FleetRecord {
        cloud_url: "https://cloud.iii.dev".into(),
        machine_id: Some(CLOUD.into()),
        removed: false,
        removed_since: None,
        history_dirty: true,
    };
    let again: FleetRecord =
        serde_json::from_value(serde_json::to_value(&record).unwrap()).unwrap();
    assert_eq!(again, record);
}

#[tokio::test]
async fn a_signed_out_machine_reports_signed_out_even_with_sharing_off() {
    let server = MockServer::start().await;
    let fake = Arc::new(Fake::default());
    let _cp = control_plane(&fake);
    let h = harness(&server.uri(), fake);
    // Never signed in; sharing is off.
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::SignedOut);
    // The control plane missing does not hide it either.
    h.fake
        .fns
        .lock()
        .unwrap()
        .remove("control-plane::federation::get");
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::SignedOut);
    assert!(seen(&server).await.is_empty());
}

// ------------------------------------------------------------------ chat keys and sealed frames

const SENTINEL: &str = "SENTINEL-cipher-9f3a";

fn key(id: &str) -> Value {
    json!({"id": id, "public_key": "pk", "label": "Browser", "created_at": 1})
}

/// What an observer receives: the payload wrapped, as the engine delivers it.
fn wrapped(payload: Value) -> Value {
    json!({"input": payload, "function_id": "control-plane::on-chat-frames"})
}

fn frames(n: usize, sentinel: &str) -> Value {
    let list: Vec<Value> = (0..n)
        .map(|i| json!({"frame_id": format!("f{i}"), "key_id": "k1", "enc": sentinel, "ct": sentinel}))
        .collect();
    json!({ "frames": list })
}

/// A stream that says `events` on the first connection and stays quiet on the next ones.
async fn stream_says(server: &MockServer, events: &[Value]) {
    let body: String = events
        .iter()
        .map(|e| format!("event: chat_keys\ndata: {e}\n\n"))
        .collect();
    let stream = format!("{MACHINE}/commands/stream");
    Mock::given(method("GET"))
        .and(path(&stream))
        .respond_with(sse(&body))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(&stream))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(60)))
        .with_priority(2)
        .mount(server)
        .await;
}

async fn linked(server: &MockServer) -> (Harness, Arc<Mutex<Cp>>) {
    let (h, cp) = setup(server);
    enroll_ok(server, 0).await;
    view_ok(server).await;
    cp.lock().unwrap().sharing = true;
    fleet::reconcile(&h.ctx).await;
    assert_eq!(state(&h), MachineState::Linked);
    (h, cp)
}

#[tokio::test]
async fn chat_keys_from_the_stream_reach_the_control_plane_and_wait_when_it_is_away() {
    let server = MockServer::start().await;
    let (h, cp) = setup(&server);
    enroll_ok(&server, 0).await;
    view_ok(&server).await;
    let event = |ids: &[&str]| json!({"type": "chat_keys", "keys": ids.iter().map(|i| key(i)).collect::<Vec<_>>()});
    stream_says(&server, &[event(&["a"]), event(&["b", "c"])]).await;
    // The control plane does not answer at first.
    let up = Arc::new(Mutex::new(false));
    let taken: Arc<Mutex<Vec<Value>>> = Arc::default();
    let attempts = Arc::new(Mutex::new(0usize));
    {
        let (up, taken, attempts) = (up.clone(), taken.clone(), attempts.clone());
        h.fake
            .on("control-plane::federation::chat_keys", move |req| {
                *attempts.lock().unwrap() += 1;
                if !*up.lock().unwrap() {
                    return Err(iii_cloud::error::CloudError::new("UNAVAILABLE", "away"));
                }
                taken.lock().unwrap().push(req);
                Ok(json!({"ok": true}))
            });
    }
    cp.lock().unwrap().sharing = true;
    fleet::reconcile(&h.ctx).await;
    until("both lists were tried", || *attempts.lock().unwrap() >= 2).await;
    assert!(taken.lock().unwrap().is_empty());

    // It answers: the next pass gives it the newest list only.
    *up.lock().unwrap() = true;
    fleet::reconcile(&h.ctx).await;
    let taken = taken.lock().unwrap().clone();
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0]["keys"], json!([key("b"), key("c")]));

    // Delivered lists are not given again.
    fleet::reconcile(&h.ctx).await;
    assert_eq!(*attempts.lock().unwrap(), 3);
}

#[tokio::test]
async fn frames_go_to_iii_cloud_in_batches_of_fifty() {
    let server = MockServer::start().await;
    quiet_stream(&server).await;
    let (h, _cp) = linked(&server).await;
    let url = format!("{MACHINE}/chat/frames");
    Mock::given(method("POST"))
        .and(path(&url))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    fleet::on_chat_frames(&h.ctx, &wrapped(frames(51, "x")));
    for _ in 0..500 {
        if count(&server, "POST", &url).await == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let bodies = body_of(&server, "POST", &url).await;
    let sizes: Vec<usize> = bodies
        .iter()
        .map(|b| b["frames"].as_array().unwrap().len())
        .collect();
    assert_eq!(sizes, vec![50, 1]);
    assert_eq!(bodies[0]["frames"][0]["frame_id"], "f0");
    assert_eq!(bodies[1]["frames"][0]["frame_id"], "f50");
    assert_eq!(bodies[0]["frames"][0].as_object().unwrap().len(), 4);
}

#[tokio::test]
async fn frames_are_not_sent_late_and_not_at_all_without_a_link() {
    let server = MockServer::start().await;
    quiet_stream(&server).await;
    let (h, _cp) = linked(&server).await;
    let url = format!("{MACHINE}/chat/frames");
    Mock::given(method("POST"))
        .and(path(&url))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    fleet::on_chat_frames(&h.ctx, &wrapped(frames(2, "x")));
    for _ in 0..500 {
        if count(&server, "POST", &url).await >= 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // The tick makes 120 "seconds" 1.2 s: after that it stops trying.
    tokio::time::sleep(Duration::from_millis(1800)).await;
    let tried = count(&server, "POST", &url).await;
    assert!(tried >= 2, "it tried again while the frames were young");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        count(&server, "POST", &url).await,
        tried,
        "nothing after the expiry"
    );
    // Iii cloud is back: the dropped frames do not come back with it.
    server.reset().await;
    Mock::given(method("POST"))
        .and(path(&url))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(count(&server, "POST", &url).await, 0);

    // Not linked: dropped on arrival.
    let other = MockServer::start().await;
    let (cold, _cp) = setup(&other);
    fleet::on_chat_frames(&cold.ctx, &wrapped(frames(3, "x")));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(seen(&other).await.is_empty());
}

#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Sink {
    type Writer = Sink;
    fn make_writer(&'a self) -> Sink {
        self.clone()
    }
}

#[tokio::test]
async fn the_worker_never_logs_the_ciphertext() {
    let sink = Sink::default();
    let _guard = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(sink.clone())
            .finish(),
    );
    let server = MockServer::start().await;
    quiet_stream(&server).await;
    let (h, cp) = linked(&server).await;
    // The names go beside the view.
    cp.lock().unwrap().names = vec![names_of("k1", 10)];
    fleet::reconcile(&h.ctx).await;
    let sent = body_of(&server, "PUT", &format!("{MACHINE}/view")).await;
    assert!(sent.last().unwrap()["names"].to_string().contains(SENTINEL));
    let url = format!("{MACHINE}/chat/frames");
    // Refused, unreachable, then accepted: every path of the sender.
    for status in [413, 503, 204] {
        server.reset().await;
        quiet_stream(&server).await;
        Mock::given(method("POST"))
            .and(path(&url))
            .respond_with(
                ResponseTemplate::new(status).set_body_json(json!({"code": "X", "message": "no"})),
            )
            .mount(&server)
            .await;
        fleet::on_chat_frames(&h.ctx, &wrapped(frames(2, SENTINEL)));
        for _ in 0..500 {
            if count(&server, "POST", &url).await >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let log = String::from_utf8_lossy(&sink.0.lock().unwrap()).into_owned();
    assert!(
        log.contains("chat frames"),
        "the sender logged counts: {log}"
    );
    assert!(!log.contains(SENTINEL), "the ciphertext reached the log");
}

/// Set `key` as it was at `rev`, with a ciphertext nothing should log or read.
fn names_of(key: &str, rev: i64) -> Value {
    json!({"key_id": key, "rev": rev, "parts": [{"enc": "RU5D", "ct": format!("{SENTINEL}-{key}-{rev}")}]})
}

/// An iii cloud that keeps the names it is sent and answers what it has, as §5.1.4 says.
async fn names_kept(server: &MockServer) {
    let kept: Mutex<std::collections::BTreeMap<String, Value>> = Mutex::default();
    Mock::given(method("PUT"))
        .and(path(format!("{MACHINE}/view")))
        .respond_with(move |request: &wiremock::Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let mut kept = kept.lock().unwrap();
            for set in body["names"].as_array().into_iter().flatten() {
                kept.insert(set["key_id"].as_str().unwrap().into(), set["rev"].clone());
            }
            let names: Vec<Value> = kept
                .iter()
                .map(|(key, rev)| json!({"key_id": key, "rev": rev}))
                .collect();
            ResponseTemplate::new(200)
                .set_body_json(json!({"revision": 1, "budgets": null, "names": names}))
        })
        .mount(server)
        .await;
}

#[tokio::test]
async fn the_names_iii_cloud_lacks_go_beside_the_view_and_a_change_of_names_alone_is_sent() {
    let server = MockServer::start().await;
    quiet_stream(&server).await;
    enroll_ok(&server, 0).await;
    names_kept(&server).await;
    let (h, cp) = setup(&server);
    {
        let mut cp = cp.lock().unwrap();
        cp.sharing = true;
        cp.names = vec![names_of("k1", 10), names_of("k2", 10)];
    }
    let put = format!("{MACHINE}/view");
    let view = "control-plane::federation::view";

    fleet::reconcile(&h.ctx).await;
    assert_eq!(calls(&h, view), vec![json!({"names_have": []})]);
    let sent = body_of(&server, "PUT", &put).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0]["names"],
        json!([names_of("k1", 10), names_of("k2", 10)])
    );
    assert!(sent[0]["view"].get("names").is_none(), "{}", sent[0]);

    // iii cloud has both: nothing is due.
    fleet::reconcile(&h.ctx).await;
    assert_eq!(
        calls(&h, view)[1],
        json!({"names_have": [{"key_id": "k1", "rev": 10}, {"key_id": "k2", "rev": 10}]})
    );
    assert_eq!(count(&server, "PUT", &put).await, 1);

    // One set changes, the view does not: only that one goes, now.
    cp.lock().unwrap().names = vec![names_of("k1", 11), names_of("k2", 10)];
    fleet::reconcile(&h.ctx).await;
    let sent = body_of(&server, "PUT", &put).await;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["revision"], sent[0]["revision"]);
    assert_eq!(sent[1]["names"], json!([names_of("k1", 11)]));

    // The view changes, the names do not: the body is the one of before.
    cp.lock().unwrap().revision = 1;
    fleet::reconcile(&h.ctx).await;
    let sent = body_of(&server, "PUT", &put).await;
    assert_eq!(sent.len(), 3);
    assert!(sent[2].get("names").is_none(), "{}", sent[2]);
}

#[tokio::test]
async fn an_iii_cloud_that_takes_no_names_is_not_sent_them_again_until_it_opens_the_stream_anew() {
    let server = MockServer::start().await;
    enroll_ok(&server, 0).await;
    // The older iii cloud ignores the names. Once updated, it says which it has, and every
    // stream starts with the browsers' keys; until then the stream only closes.
    let updated = Arc::new(AtomicBool::new(false));
    let put = format!("{MACHINE}/view");
    let new = updated.clone();
    Mock::given(method("PUT"))
        .and(path(&put))
        .respond_with(move |_: &wiremock::Request| {
            let mut answer = json!({"revision": 1, "budgets": null});
            if new.load(Ordering::SeqCst) {
                answer["names"] = json!([{"key_id": "k1", "rev": 10}]);
            }
            ResponseTemplate::new(200).set_body_json(answer)
        })
        .mount(&server)
        .await;
    let new = updated.clone();
    Mock::given(method("GET"))
        .and(path(format!("{MACHINE}/commands/stream")))
        .respond_with(move |_: &wiremock::Request| {
            let keys = json!({"type": "chat_keys", "keys": [key("k1")]});
            sse(&match new.load(Ordering::SeqCst) {
                true => format!("event: chat_keys\ndata: {keys}\n\n"),
                false => String::new(),
            })
        })
        .mount(&server)
        .await;
    let (h, cp) = setup(&server);
    h.fake.on("control-plane::federation::chat_keys", |_| {
        Ok(json!({"applied": true}))
    });
    {
        let mut cp = cp.lock().unwrap();
        cp.sharing = true;
        cp.names = vec![names_of("k1", 10)];
    }
    let view = "control-plane::federation::view";
    fleet::reconcile(&h.ctx).await;
    cp.lock().unwrap().revision = 1;
    fleet::reconcile(&h.ctx).await;
    assert_eq!(calls(&h, view)[1], json!({}), "it stopped asking");
    let sent = body_of(&server, "PUT", &put).await;
    assert_eq!(sent.len(), 2, "the view goes as before");
    assert_eq!(sent[0]["names"], json!([names_of("k1", 10)]));
    assert!(sent[1].get("names").is_none());

    updated.store(true, Ordering::SeqCst);
    for _ in 0..500 {
        fleet::reconcile(&h.ctx).await;
        if body_of(&server, "PUT", &put).await.len() > 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let sent = body_of(&server, "PUT", &put).await;
    assert_eq!(sent[2]["names"], json!([names_of("k1", 10)]));
    fleet::reconcile(&h.ctx).await;
    assert_eq!(
        calls(&h, view).last().unwrap(),
        &json!({"names_have": [{"key_id": "k1", "rev": 10}]})
    );
}

#[tokio::test]
async fn the_other_machines_reach_the_control_plane_newest_only_and_are_reset_on_unshare() {
    let server = MockServer::start().await;
    let (h, cp) = setup(&server);
    enroll_ok(&server, 0).await;
    view_ok(&server).await;
    Mock::given(method("DELETE"))
        .and(path(MACHINE))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    // The first is an older iii cloud's, without the last two counts.
    let body = format!(
        "event: others\ndata: {}\n\nevent: others\ndata: {}\n\n",
        json!({"type": "others", "machines": 2, "needing_you": 1}),
        json!({"type": "others", "machines": 3, "needing_you": 2, "offline": 1, "waiting": 4}),
    );
    let stream = format!("{MACHINE}/commands/stream");
    Mock::given(method("GET"))
        .and(path(&stream))
        .respond_with(sse(&body))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(&stream))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(60)))
        .with_priority(2)
        .mount(&server)
        .await;
    let up = Arc::new(Mutex::new(false));
    let taken: Arc<Mutex<Vec<Value>>> = Arc::default();
    let tried: Arc<Mutex<Vec<Value>>> = Arc::default();
    {
        let (up, taken, tried) = (up.clone(), taken.clone(), tried.clone());
        h.fake.on("control-plane::federation::others", move |req| {
            tried.lock().unwrap().push(req.clone());
            if !*up.lock().unwrap() {
                return Err(iii_cloud::error::CloudError::new("UNAVAILABLE", "away"));
            }
            taken.lock().unwrap().push(req);
            Ok(json!({"ok": true}))
        });
    }
    cp.lock().unwrap().sharing = true;
    fleet::reconcile(&h.ctx).await;
    let newest = json!({"machines": 3, "needing_you": 2, "offline": 1, "waiting": 4});
    until("both were tried", || {
        tried.lock().unwrap().last() == Some(&newest)
    })
    .await;
    assert!(
        tried
            .lock()
            .unwrap()
            .contains(&json!({"machines": 2, "needing_you": 1, "offline": 0, "waiting": 0}))
    );
    assert!(taken.lock().unwrap().is_empty());

    *up.lock().unwrap() = true;
    fleet::reconcile(&h.ctx).await;
    assert_eq!(taken.lock().unwrap().clone(), vec![newest]);
    fleet::reconcile(&h.ctx).await;
    assert_eq!(taken.lock().unwrap().len(), 1, "given once");

    // Sharing off: one reset to zeros.
    cp.lock().unwrap().sharing = false;
    fleet::reconcile(&h.ctx).await;
    fleet::reconcile(&h.ctx).await;
    assert_eq!(
        taken.lock().unwrap().clone()[1..].to_vec(),
        vec![json!({"machines": 0, "needing_you": 0, "offline": 0, "waiting": 0})]
    );
}

#[tokio::test]
async fn the_status_carries_the_address_without_a_trailing_slash_in_every_state() {
    let server = MockServer::start().await;
    let (h, _cp) = setup(&server);
    let want = server.uri();
    assert_eq!(fleet::status(&h.ctx).url, want);
    let cell = h.ctx.cfg.clone();
    let mut cfg = (**cell.read().await).clone();
    cfg.cloud_url = format!("{want}/");
    *cell.write().await = Arc::new(cfg);
    assert_eq!(fleet::status(&h.ctx).url, want);
}

/// The control plane leaves the version empty: it goes to iii cloud with this machine's own, when
/// it enrolls and in the view. One it does say is not changed.
#[tokio::test]
async fn the_machine_says_the_version_of_its_iii() {
    for (said, sent) in [(Value::Null, "0.27.0"), (json!("0.30.1"), "0.30.1")] {
        let server = MockServer::start().await;
        enroll_ok(&server, 0).await;
        view_ok(&server).await;
        quiet_stream(&server).await;
        let (h, cp) = setup(&server);
        cp.lock().unwrap().sharing = true;
        h.fake.on("control-plane::federation::view", move |_| {
            Ok(json!({
                "contract": 1, "revision": 1, "generated_at": 1, "projects": [], "activities": [],
                "machine": {"local_id": LOCAL, "name": "Work laptop", "iii_version": said},
                "attention": []
            }))
        });
        fleet::reconcile(&h.ctx).await;
        let enrolled = body_of(&server, "POST", "/api/v1/me/machines").await;
        assert_eq!(enrolled[0]["iii_version"], sent);
        let views = body_of(&server, "PUT", &format!("{MACHINE}/view")).await;
        assert_eq!(views[0]["view"]["machine"]["iii_version"], sent);
    }
}
