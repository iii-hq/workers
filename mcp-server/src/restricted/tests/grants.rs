use super::*;

#[test]
fn client_lists_are_exact_and_malformed_restrictions_never_mean_legacy() {
    let p = policy();
    let legacy = Grant::from_client(&json!({})).unwrap();
    assert!(legacy.owner(&p, "books::list").is_some());
    let none = Grant::from_client(&json!({"functions":[]})).unwrap();
    assert!(none.owner(&p, "books::list").is_none());
    for bad in [
        Value::Null,
        json!(false),
        json!("books::list"),
        json!({}),
        json!(["books::list", 1]),
        json!(["books::*"]),
        json!(["books::"]),
        json!(["books"]),
        json!(["Books::list"]),
        json!(["books::list "]),
        json!(["books::list\n"]),
        json!(["-books::list"]),
        json!(["books::/read"]),
        json!([format!("a::{}", "b".repeat(126))]),
        json!(vec!["books::list"; 257]),
    ] {
        assert!(
            Grant::from_client(&json!({"functions":bad})).is_none(),
            "{bad}"
        );
    }
    assert!(Grant::from_client(&json!({"scope":null})).is_none());
    assert!(Grant::from_client(&json!({"functions":["books::list"],"scope":[]})).is_none());
    let mut ids = (0..255)
        .map(|n| format!("some-worker::a_b::{n}"))
        .collect::<Vec<_>>();
    ids.push(format!("a::{}", "b".repeat(125)));
    assert!(Grant::from_client(&json!({"functions":ids})).is_some());
}

#[test]
fn projected_records_must_admit_this_listener() {
    assert!(matches!(
        Grant::from_client(&json!({"doors":["mcp"]})),
        Some(Grant::Legacy)
    ));
    for doors in [
        json!(["mcp"]),
        json!(["engine", "mcp"]),
        json!(["mcp", "engine"]),
    ] {
        let record = json!({"doors":doors,"functions":["books::list"]});
        assert!(matches!(Grant::from_client(&record), Some(Grant::Only(_))));
    }
    assert!(Grant::from_client(&json!({"doors":["mcp","engine"]})).is_none());
    for doors in [
        json!([]),
        json!(["engine"]),
        json!(["mcp", "other"]),
        json!(["mcp", null]),
        json!("mcp"),
        Value::Null,
    ] {
        let record = json!({"doors":doors,"functions":["books::list"]});
        assert!(Grant::from_client(&record).is_none(), "{record}");
    }
}

#[tokio::test]
async fn grant_filters_ranking_hints_and_fallback_before_pagination_or_metadata() {
    let mut p = policy();
    let mut hidden = Vec::new();
    for n in 0..12 {
        let id = format!("books::hidden{n}");
        p.reads.insert(id.clone(), "books".into());
        hidden.push(id);
    }
    p.hints.insert("find".into(), hidden);
    p.skills
        .insert("books".into(), "all worker instructions".into());
    let grant = Grant::from_client(&json!({"functions":["books::list", "other::read"]})).unwrap();
    let bus = base().on("directory::search_functions", |_| {
        Ok(json!({"workers":[{"functions":[{"function_id":"books::hidden0"},{"function_id":"other::read"},{"function_id":"books::list"}]}]}))
    });
    for args in [
        json!({}),
        json!({"query":"find"}),
        json!({"query":"books::hidden0","namespace":"books"}),
    ] {
        let query = json!({"name":"search","arguments":args});
        let result = tools::run(&bus, &p, &grant, "s", &query).await.unwrap();
        assert_eq!(result["items"].as_array().unwrap().len(), 1);
        assert_eq!(result["items"][0]["function_id"], "books::list");
        assert!(result["next_offset"].is_null());
    }
    let calls = bus.calls();
    let pages = calls
        .iter()
        .filter(|(id, _)| id == "engine::functions::info")
        .collect::<Vec<_>>();
    assert_eq!(pages.len(), 3);
    for (_, args) in pages {
        assert_eq!(args, &json!({"function_ids":["books::list"]}));
    }
    let denied = base();
    for name in ["describe", "call"] {
        for id in ["books::hidden0", "other::read"] {
            let req = json!({"name":name,"arguments":{"function_id":id}});
            assert!(tools::run(&denied, &p, &grant, "s", &req).await.is_err());
        }
    }
    for args in [json!({}), json!({"id":"books"})] {
        let req = json!({"name":"skills","arguments":args});
        assert!(tools::run(&denied, &p, &grant, "s", &req).await.is_err());
    }
    assert!(denied.calls().is_empty());
    assert!(tools::run(&bus, &p, &grant, "s", &request()).await.is_ok());
    let blocked = base().on("policy::guard", |_| Ok(json!({"decision":"deny"})));
    assert!(
        tools::run(&blocked, &p, &grant, "s", &request())
            .await
            .is_err()
    );
    assert!(!blocked.calls().iter().any(|(id, _)| id == "books::list"));
}

#[tokio::test]
async fn pagination_counts_only_granted_ids() {
    let mut p = policy();
    let mut ids = Vec::new();
    for n in 0..22 {
        let id = format!("books::page{n:02}");
        p.reads.insert(id.clone(), "books".into());
        if n % 2 == 0 {
            ids.push(id);
        }
    }
    let grant = Grant::from_client(&json!({"functions":ids})).unwrap();
    let bus = base().on("engine::functions::info", |args| {
        let rows = args["function_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| {
                let mut item = row();
                item["function_id"] = id.clone();
                item
            })
            .collect::<Vec<_>>();
        Ok(json!({"functions":rows}))
    });
    let mut seen = Vec::new();
    for (offset, next) in [(0, json!(10)), (10, Value::Null)] {
        let query = json!({"name":"search","arguments":{"offset":offset}});
        let page = tools::run(&bus, &p, &grant, "s", &query).await.unwrap();
        assert_eq!(page["next_offset"], next);
        for item in page["items"].as_array().unwrap() {
            seen.push(item["function_id"].as_str().unwrap().to_owned());
        }
    }
    assert_eq!(seen, ids);
}

async fn result(response: Response) -> Value {
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), 16384).await.unwrap();
    serde_json::from_slice::<Value>(&body).unwrap()["result"].clone()
}

#[tokio::test]
async fn session_uses_the_current_grant_and_ignores_other_clients_bad_records() {
    let key = Uuid::new_v4().simple().to_string().repeat(2);
    let other = Uuid::new_v4().simple().to_string().repeat(2);
    let engine = Uuid::new_v4().simple().to_string().repeat(2);
    let duplicate = Uuid::new_v4().simple().to_string().repeat(2);
    let scoped = Uuid::new_v4().simple().to_string().repeat(2);
    let digest = |s: &str| format!("{:x}", Sha256::digest(s.as_bytes()));
    let a = digest(&key);
    let b = digest(&other);
    let c = digest(&scoped);
    let engine_digest = digest(&engine);
    let duplicate_digest = digest(&duplicate);
    let narrowed = Arc::new(AtomicBool::new(false));
    let flag = narrowed.clone();
    let bus = base().on("accounts::clients", move |input| {
        assert_eq!(input, json!({"supports_functions":true}));
        let ids = if flag.load(Ordering::SeqCst) {
            json!([])
        } else {
            json!(["books::list"])
        };
        Ok(json!({"clients":[
            {"id":"engine","digest":engine_digest,"doors":["engine"],"functions":["books::list"]},
            {"id":"dup1","digest":duplicate_digest,"functions":["books::list"]},
            {"id":"dup2","digest":duplicate_digest,"functions":[]},
            {"id":"other","digest":b,"functions":null},
            {"id":"scoped","digest":c,"functions":["books::list"],"scope":[]},
            {"id":"reader","digest":a,"functions":ids}
        ]}))
    });
    let server = Arc::new(Server {
        bus: Arc::new(bus),
        policy: policy(),
        sessions: Mutex::default(),
        authentication: Mutex::default(),
        accounts: Mutex::default(),
        requests: tokio::sync::Semaphore::new(4),
        idle: Duration::from_secs(30),
        limit: 5,
    });
    let init = msg("initialize", json!({}));
    assert_eq!(
        post(&server, &other, None, init.clone()).await.status(),
        401
    );
    assert_eq!(
        post(&server, &scoped, None, init.clone()).await.status(),
        401
    );
    for denied in [&engine, &duplicate] {
        assert_eq!(
            post(&server, denied, None, init.clone()).await.status(),
            401
        );
    }
    let opened = post(&server, &key, None, init).await;
    let sid = one(opened.headers(), SESSION_HEADER).unwrap().to_owned();
    assert!(
        !result(opened).await["instructions"]
            .as_str()
            .unwrap()
            .contains("skills")
    );
    let invoke = |body| post(&server, &key, Some(&sid), body);
    let listing = result(invoke(msg("tools/list", json!({}))).await).await;
    assert_eq!(listing["tools"].as_array().unwrap().len(), 3);
    let call = msg("tools/call", request());
    assert_eq!(result(invoke(call.clone()).await).await["isError"], false);
    narrowed.store(true, Ordering::SeqCst);
    assert_eq!(result(invoke(call).await).await["isError"], true);
    let search = msg(
        "tools/call",
        json!({"name":"search","arguments":{"query":"library"}}),
    );
    let reply = result(invoke(search).await).await;
    assert!(
        !server
            .bus
            .calls()
            .iter()
            .any(|(id, _)| id == "directory::search_functions")
    );
    let text = reply["content"][0]["text"].as_str().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(text).unwrap(),
        json!({"items":[],"next_offset":null})
    );
    assert_eq!(
        server
            .bus
            .calls()
            .iter()
            .filter(|(id, _)| id == "books::list")
            .count(),
        1
    );
}
