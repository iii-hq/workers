use super::*;
use crate::bus::{BusError, fake::FakeBus};
use axum::body::Body;
use std::sync::atomic::{AtomicBool, Ordering};

fn policy() -> Policy {
    Policy {
        port: 8000,
        clients_function: "accounts::clients".into(),
        guard_function: "policy::guard".into(),
        reads: BTreeMap::from([("books::list".into(), "books".into())]),
        hints: BTreeMap::from([("Library".into(), vec!["books::list".into()])]),
    }
}
fn hooks() -> Value {
    let hook = |id: &str, priority: i32| json!({"function_id":"harness::hook::on-pre-call","namespace":"default","args":{"priority":priority,"functions":["*"],"on_error":"fail_closed"},"filters":{},"state":"active","target":{"function_id":id,"namespace":"default"}});
    json!({"observers":[hook("approval::gate",0),hook("policy::guard",-1000)]})
}
fn row() -> Value {
    json!({"function_id":"books::list","namespace":"default","worker_name":"books","description":"List books","metadata":{"read_only":true},"request_schema":{"properties":{"page":{"type":"integer"}}},"response_schema":{"type":"object"}})
}
fn base() -> FakeBus {
    FakeBus::new()
        .on("engine::observers::list", |_| Ok(hooks()))
        .on("policy::guard", |_| Ok(json!({"decision":"continue"})))
        .on("approval::evaluate", |_| Ok(json!({"verdict":"allow"})))
        .on("engine::functions::info", |q| {
            if q.get("function_ids").is_some() {
                Ok(json!({"functions":[row()]}))
            } else {
                Ok(row())
            }
        })
        .on("books::list", |_| Ok(json!({"books":[]})))
}

fn request() -> Value {
    json!({"name":"call","arguments":{"function_id":"books::list","input":{"page":1}}})
}

#[tokio::test]
async fn each_read_goes_through_both_checks_in_order() {
    let b = base();
    let result = tools::run(&b, &policy(), "session", &request())
        .await
        .unwrap();
    assert_eq!(result, json!({"books":[]}));
    let calls = b.calls();
    assert_eq!(
        calls.iter().map(|v| v.0.as_str()).collect::<Vec<_>>(),
        [
            "engine::observers::list",
            "policy::guard",
            "approval::evaluate",
            "engine::functions::info",
            "engine::observers::list",
            "policy::guard",
            "approval::evaluate",
            "books::list"
        ]
    );
    assert_eq!(calls[6].1["arguments"], calls[7].1);
}

#[tokio::test]
async fn a_missing_hook_deny_hold_or_unknown_verdict_never_dispatches() {
    let mut pending = hooks();
    pending["observers"][1]["state"] = json!("pending");
    for bus in [
        base().on("engine::observers::list", move |_| Ok(pending.clone())),
        base().on("engine::observers::list", |_| Ok(json!({"observers":[]}))),
        base().on("approval::evaluate", |_| {
            Err(BusError::new("TIMEOUT", "private detail"))
        }),
        base().on("approval::evaluate", |_| Ok(json!({"verdict":"unknown"}))),
        base().on("approval::evaluate", |q| {
            Ok(json!({"verdict":if q["function_id"]=="books::list"{"needs_approval"}else{"allow"}}))
        }),
        base().on("policy::guard", |_| Ok(json!({"decision":"deny"}))),
        base().on("policy::guard", |_| {
            Ok(json!({"decision":"continue","mutations":{}}))
        }),
    ] {
        let e = tools::run(&bus, &policy(), "session", &request())
            .await
            .unwrap_err();
        assert!(!e.contains("private detail"));
        assert!(!bus.calls().iter().any(|(id, _)| id == "books::list"));
    }
}

#[tokio::test]
async fn stale_grants_and_unsafe_metadata_refuse() {
    for change in [
        json!({"worker_name":"other"}),
        json!({"namespace":"other"}),
        json!({"metadata":{}}),
        json!({"metadata":{"read_only":true,"internal":true}}),
        json!({"metadata":{"read_only":true,"ui":{"visibility":["app"]}}}),
        json!({"metadata":{"read_only":true,"returns_credential":"private"}}),
    ] {
        let mut item = row();
        item.as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        let b = base().on("engine::functions::info", move |_| Ok(item.clone()));
        assert!(
            tools::run(&b, &policy(), "session", &request())
                .await
                .is_err()
        );
        assert!(!b.calls().iter().any(|(id, _)| id == "books::list"));
    }
}
#[tokio::test]
async fn discovery_intersects_ranked_ids_and_hints_with_live_grants() {
    let b = base().on("directory::search_functions", |_| {
        Ok(json!({"workers":[{"functions":[{"function_id":"other::hidden"}]}]}))
    });
    let found = tools::run(
        &b,
        &policy(),
        "s",
        &json!({"name":"search","arguments":{"query":"my library"}}),
    )
    .await
    .unwrap();
    assert_eq!(found["items"][0]["input"]["page"], "integer");
    assert!(!found.to_string().contains("hidden"));
    assert_eq!(tools::list()["tools"].as_array().unwrap().len(), 4);
    for bad in [
        json!({"name":"iii_call"}),
        json!({"name":"call","arguments":{"function_id":"books::list","void":true}}),
        json!({"name":"call","arguments":{"function_id":"accounts::clients"}}),
        json!({"name":"call","arguments":{"function_id":"books::list","input":{"apiKey":"private"}}}),
    ] {
        let b = base();
        assert!(tools::run(&b, &policy(), "s", &bad).await.is_err());
        assert!(b.calls().is_empty());
    }
}

fn msg(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})
}
async fn post(
    server: &Arc<Server<FakeBus>>,
    key: &str,
    sid: Option<&str>,
    body: Value,
) -> Response {
    let mut r = Request::builder()
        .method(Method::POST)
        .header("authorization", format!("Bearer {key}"));
    if let Some(id) = sid {
        r = r.header(SESSION_HEADER, id)
    }
    endpoint(
        State(server.clone()),
        r.body(Body::from(body.to_string())).unwrap(),
    )
    .await
}
#[tokio::test]
async fn credentials_stop_at_transport_and_sessions_require_the_same_active_account() {
    let a = Uuid::new_v4().simple().to_string().repeat(2);
    let b = Uuid::new_v4().simple().to_string().repeat(2);
    let digest = |s: &String| format!("{:x}", Sha256::digest(s.as_bytes()));
    let records =
        json!({"clients":[{"id":"a","digest":digest(&a)},{"id":"b","digest":digest(&b)}]});
    let active = Arc::new(AtomicBool::new(true));
    let flag = active.clone();
    let bus = base()
        .on("accounts::clients", move |_| {
            Ok(if flag.load(Ordering::SeqCst) {
                records.clone()
            } else {
                json!({"clients":[]})
            })
        })
        .on("books::list", |_| {
            Ok(json!({"data":[{"access_token":"private detail"}]}))
        });
    let s = Arc::new(Server {
        bus: Arc::new(bus),
        policy: policy(),
        sessions: Mutex::default(),
        authentication: Mutex::default(),
        accounts: Mutex::default(),
        requests: tokio::sync::Semaphore::new(4),
        idle: Duration::from_secs(30),
        limit: 5,
    });
    let before = Instant::now();
    let first = s.clients(before).await;
    let reused = s.clients(before).await;
    assert!(Arc::ptr_eq(&first, &reused));
    assert_eq!(s.bus.calls().len(), 1);
    let init = post(&s, &a, None, msg("initialize", json!({}))).await;
    let id = one(init.headers(), SESSION_HEADER).unwrap();
    let call = msg("tools/call", request());
    assert_eq!(post(&s, &b, Some(id), call.clone()).await.status(), 404);
    let good = post(&s, &a, Some(id), call.clone()).await;
    let body = to_bytes(good.into_body(), 4096).await.unwrap();
    let text = std::str::from_utf8(&body).unwrap();
    assert!(text.contains("withheld"));
    assert!(!text.contains("private detail"));
    let invocations = format!("{:?}", s.bus.calls());
    for forbidden in [&a, &b, id] {
        assert!(!invocations.contains(forbidden))
    }
    let slots = Arc::new(tokio::sync::Semaphore::new(0));
    s.accounts
        .lock()
        .await
        .insert("a".into(), Arc::downgrade(&slots));
    assert_eq!(post(&s, &a, Some(id), call.clone()).await.status(), 429);
    assert_eq!(
        post(&s, &b, None, msg("initialize", json!({})))
            .await
            .status(),
        200
    );
    active.store(false, Ordering::SeqCst);
    assert_eq!(post(&s, &a, Some(id), call).await.status(), 401);
}

#[tokio::test]
async fn directory_failure_keeps_the_manifest_fallback_but_policy_failure_does_not() {
    let query = json!({"name":"search","arguments":{"query":"books"}});
    let result = tools::run(&base(), &policy(), "s", &query).await.unwrap();
    assert_eq!(result["items"][0]["function_id"], "books::list");
    let denied = base().on("policy::guard", |_| Ok(json!({"decision":"deny"})));
    assert!(tools::run(&denied, &policy(), "s", &query).await.is_err());
    assert!(
        !denied
            .calls()
            .iter()
            .any(|(id, _)| id == "engine::functions::info")
    );
}
