//! Run explicitly against a fresh loopback engine. Web, the reader and the
//! caller use separate SDK connections so the engine routes every call.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_helpers::observability::get_baggage_entry;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    CallRequest, IIIClient, InitOptions, RegisterFunction, WorkerIdentityMode, register_worker,
};
use serde_json::{Value, json};
use web::config::WebConfig;
use web::functions::fetch;
use web::page_reader::{BAGGAGE_KEY, function_id};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn worker(engine: &str, name: &str) -> Arc<IIIClient> {
    Arc::new(register_worker(
        engine,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.into(),
                ..WorkerMetadata::default()
            }),
            identity: WorkerIdentityMode::Explicit,
            ..InitOptions::default()
        },
    ))
}

async fn wait_for(client: &IIIClient, id: &str) {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let query = CallRequest::new("engine::functions::info", json!({"function_id": id}));
            if client
                .call(query)
                .await
                .is_ok_and(|v| v["function_id"] == id)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("engine did not register {id}"));
}

fn read(url: &str, timeout_ms: u64) -> CallRequest {
    let mut request = CallRequest::new(
        "web::fetch",
        json!({"url": url, "format": "text", "timeout_ms": timeout_ms}),
    );
    request.timeout_ms = Some(timeout_ms + 1000);
    request
}

#[tokio::test]
#[ignore = "requires a dedicated local engine, see the web README"]
async fn reader_handoff_callback_and_missing_worker() {
    let engine =
        std::env::var("WEB_PAGE_READER_ENGINE_URL").expect("set WEB_PAGE_READER_ENGINE_URL");
    let url = url::Url::parse(&engine).unwrap();
    assert_eq!(url.scheme(), "ws");
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    assert!(url.username().is_empty() && url.password().is_none());
    assert!(url.query().is_none() && url.fragment().is_none() && url.path() == "/");
    assert_ne!(url.port().expect("set a dedicated port"), 49_134);

    let site = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("local page"))
        .mount(&site)
        .await;
    let page = format!("{}/page", site.uri());
    let name = format!("example-reader-{}", std::process::id());
    let web = worker(&engine, "web");
    let reader = worker(&engine, &name);
    let caller = worker(&engine, "page-reader-test");
    let cfg = WebConfig {
        page_reader: Some(name.clone()),
        ..WebConfig::default()
    }
    .into_shared();
    fetch::register(&web, &cfg);

    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    let client = reader.clone();
    let fixture = page.clone();
    reader.register_function(
        function_id(&name),
        RegisterFunction::new_async(move |input: Value| {
            let client = client.clone();
            let seen = seen.clone();
            let fixture = fixture.clone();
            async move {
                let origin = iii_sdk::current_invocation().unwrap().caller.unwrap();
                let baggage = get_baggage_entry(BAGGAGE_KEY);
                {
                    let mut calls = seen.lock().unwrap();
                    calls.push((origin.worker_name, origin.function_id, baggage));
                    // A broken loop guard must fail the test without recursing forever.
                    if calls.len() > 1 || input["url"] != fixture {
                        return Ok(json!({"pass": true}));
                    }
                }
                let reply = client.call(read(&fixture, 5000)).await?;
                if reply.get("page_reader").is_some() || reply.get("reader_error").is_some() {
                    return Ok(json!({"pass": true}));
                }
                Ok(reply)
            }
        }),
    );

    wait_for(&caller, "web::fetch").await;
    wait_for(&caller, &function_id(&name)).await;
    let answer = caller.call(read(&page, 10_000)).await.unwrap();
    assert_eq!(answer["page_reader"], true, "{answer}");
    assert_eq!(answer["body"], "local page", "{answer}");
    assert_eq!(
        *calls.lock().unwrap(),
        [(
            Some("web".into()),
            Some("web::fetch".into()),
            Some(name.clone())
        )]
    );

    cfg.store(Arc::new(WebConfig {
        page_reader: Some(format!("{name}-missing")),
        ..WebConfig::default()
    }));
    let missing = caller.call(read(&page, 10_000)).await.unwrap();
    assert_eq!(missing["reader_error"]["error"], "not_running", "{missing}");
    assert_eq!(missing["body"], "local page", "{missing}");
    assert_eq!(site.received_requests().await.unwrap().len(), 2);

    for client in [caller, reader, web] {
        client.shutdown_async().await;
    }
}
