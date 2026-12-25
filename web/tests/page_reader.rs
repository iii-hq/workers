//! `web::fetch` with a `page_reader` configured, against a stand-in reader:
//! which requests reach it, what its answers become, and that every way it
//! can fail ends in the stock fetch, except past `offset` 0, where a failing
//! or late reader is an error.

use std::sync::Mutex;

use futures::future::BoxFuture;
use iii_helpers::observability::{get_baggage_entry, run_with_baggage};
use serde_json::{Value, json};
use web::config::WebConfig;
use web::functions::fetch::handle;
use web::page_reader::{FunctionCaller, Origin};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The page-reader entry and a caller's own entry of one call's baggage.
type Seen = (Option<String>, Option<String>);

/// A stand-in reader: answers every call with `reply` and records the calls.
type Reply = Box<dyn Fn() -> Result<Value, iii_sdk::Error> + Send + Sync>;

struct Reader {
    reply: Box<dyn Fn() -> Result<Value, iii_sdk::Error> + Send + Sync>,
    calls: Mutex<Vec<(String, Value, u64)>>,
    delay: std::time::Duration,
    /// The baggage each call ran with, as the engine would carry it: the
    /// page-reader entry, and a caller's own entry (`iii.session.name`).
    baggage: std::sync::Arc<Mutex<Vec<Seen>>>,
}

impl Reader {
    fn answering(
        reply: impl Fn() -> Result<Value, iii_sdk::Error> + Send + Sync + 'static,
    ) -> Self {
        Self {
            reply: Box::new(reply),
            calls: Mutex::new(Vec::new()),
            delay: std::time::Duration::ZERO,
            baggage: std::sync::Arc::default(),
        }
    }

    fn after(mut self, delay: std::time::Duration) -> Self {
        self.delay = delay;
        self
    }

    fn calls(&self) -> Vec<(String, Value, u64)> {
        self.calls.lock().unwrap().clone()
    }
}

impl FunctionCaller for Reader {
    fn call<'a>(
        &'a self,
        function_id: &'a str,
        payload: Value,
        timeout_ms: u64,
    ) -> BoxFuture<'a, Result<Value, iii_sdk::Error>> {
        self.calls
            .lock()
            .unwrap()
            .push((function_id.to_string(), payload, timeout_ms));
        let reply = (self.reply)();
        let delay = self.delay;
        let baggage = self.baggage.clone();
        Box::pin(async move {
            baggage.lock().unwrap().push((
                get_baggage_entry(web::page_reader::BAGGAGE_KEY),
                get_baggage_entry("iii.session.name"),
            ));
            tokio::time::sleep(delay).await;
            reply
        })
    }
}

/// `web::fetch` as a caller that is not the reader calls it.
async fn fetch(payload: Value, cfg: &WebConfig, reader: &Reader) -> Value {
    handle(payload, cfg, reader, &Origin::default()).await
}

fn with_reader() -> WebConfig {
    WebConfig {
        page_reader: Some("example-reader".into()),
        ..WebConfig::default()
    }
}

async fn site() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/page"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw("<html><body><h1>Stock</h1></body></html>", "text/html"),
        )
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn a_page_read_is_answered_by_the_reader() {
    let server = site().await;
    let reader = Reader::answering(|| {
        Ok(json!({
            "ok": true, "status": 200, "status_text": "OK", "body": "# Read by the reader",
            "content_type": "application/pdf", "transformed": "markdown"
        }))
    });
    let url = format!("{}/page", server.uri());
    let out = fetch(
        json!({ "url": url, "format": "markdown" }),
        &with_reader(),
        &reader,
    )
    .await;

    assert_eq!(out["ok"], true);
    assert_eq!(out["body"], "# Read by the reader");
    assert_eq!(out["content_type"], "application/pdf");
    let calls = reader.calls();
    assert_eq!(calls.len(), 1);
    let (id, payload, timeout_ms) = &calls[0];
    assert_eq!(id, "example-reader::web::fetch");
    // The request, with the budget web resolved for it.
    assert_eq!(payload["url"], url);
    assert_eq!(payload["format"], "markdown");
    assert_eq!(payload["method"], "GET");
    // The reader gets the caller's time less a reserve for a stock fetch,
    // less what the address check took, and is told to answer a little
    // before web's own deadline for the call.
    assert!((24_000..=25_000).contains(timeout_ms), "{timeout_ms}");
    assert_eq!(payload["timeout_ms"], *timeout_ms - 300);
    assert_eq!(payload["max_bytes"], 256 * 1024);
    // The call carries the baggage that keeps the reader's own work from
    // coming back to it.
    assert_eq!(
        reader.baggage.lock().unwrap().clone(),
        vec![(Some("example-reader".to_string()), None)]
    );
}

#[tokio::test]
async fn a_pass_fetches_as_usual() {
    let server = site().await;
    let reader = Reader::answering(|| Ok(json!({ "pass": true })));
    let out = fetch(
        json!({ "url": format!("{}/page", server.uri()), "format": "markdown" }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["transformed"], "markdown");
    assert!(out["body"].as_str().unwrap().contains("Stock"));
    assert_eq!(reader.calls().len(), 1);
}

#[tokio::test]
async fn raw_fetches_ignore_offset_before_decoding_it() {
    let server = site().await;
    let url = format!("{}/page", server.uri());
    let reader = Reader::answering(|| panic!("raw request reached the reader"));
    for offset in [json!(10), json!("cursor"), json!({"from": 2})] {
        let out = fetch(
            json!({ "url": url, "offset": offset, "max_bytes": 6 }),
            &with_reader(),
            &reader,
        )
        .await;
        assert_eq!(out["body"], "<html>", "{out}");
        assert_eq!(out["bytes_truncated"], true, "{out}");
        assert!(out.get("next_offset").is_none(), "{out}");
    }
    let invalid = fetch(
        json!({ "url": url, "format": "text", "offset": "cursor" }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(invalid["error"], "invalid_payload");
}

#[tokio::test]
async fn a_missing_reader_is_reported_on_every_plain_fallback() {
    let server = site().await;
    let reader = Reader::answering(|| {
        Err(iii_sdk::Error::Remote {
            details: None,
            code: "function_not_found".into(),
            message: "Function example-reader::web::fetch not found in namespace default.".into(),
            stacktrace: None,
        })
    });
    for offset in [0, 2] {
        let out = fetch(
            json!({ "url": format!("{}/page", server.uri()), "format": "markdown", "offset": offset }),
            &with_reader(),
            &reader,
        )
        .await;
        assert_eq!(out["ok"], true, "{out}");
        assert!(out["body"].as_str().unwrap().contains("Stock"), "{out}");
        assert!(out.get("page_reader").is_none());
        assert_eq!(out["reader_error"]["error"], "not_running", "{out}");
        let message = out["reader_error"]["message"].as_str().unwrap();
        assert!(message.contains("example-reader"));
        assert!(message.contains("page_reader"));
        assert!(!message.contains("namespace"));
    }
}

#[tokio::test]
async fn a_failing_or_shapeless_reader_fetches_as_usual() {
    let server = site().await;
    let replies: Vec<Box<dyn Fn() -> Result<Value, iii_sdk::Error> + Send + Sync>> = vec![
        Box::new(|| Err(iii_sdk::Error::Handler("boom".into()))),
        Box::new(|| Ok(json!({ "text": "not an envelope" }))),
        Box::new(|| Ok(json!({ "ok": false, "error": "made_up" }))),
        Box::new(|| Ok(json!({ "ok": false, "error": "transport_error", "message": "x" }))),
    ];
    for reply in replies {
        let reader = Reader::answering(reply);
        let out = fetch(
            json!({ "url": format!("{}/page", server.uri()), "format": "markdown" }),
            &with_reader(),
            &reader,
        )
        .await;
        assert!(out["body"].as_str().unwrap().contains("Stock"), "{out}");
    }
}

#[tokio::test]
async fn a_reader_out_of_time_leaves_the_rest_to_the_stock_fetch() {
    let server = site().await;
    let reader = Reader::answering(|| Err(iii_sdk::Error::Timeout));
    let out = fetch(
        json!({ "url": format!("{}/page", server.uri()), "format": "markdown", "timeout_ms": 8000 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert!(out["body"].as_str().unwrap().contains("Stock"), "{out}");
    assert!((4_000..=5_000).contains(&reader.calls()[0].2));
}

#[tokio::test]
async fn a_late_pass_leaves_only_the_time_that_is_left() {
    // The reader passes after most of its share; the stock fetch gets what
    // is left of the caller's 5 s, not a fresh 5 s, so a site that answers
    // after 3 s is a timeout.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/slow"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw("<html><body>late</body></html>", "text/html")
                .set_delay(std::time::Duration::from_millis(3000)),
        )
        .mount(&server)
        .await;
    let reader = Reader::answering(|| Ok(json!({ "pass": true })))
        .after(std::time::Duration::from_millis(1500));
    let started = std::time::Instant::now();
    let out = fetch(
        json!({ "url": format!("{}/slow", server.uri()), "format": "markdown", "timeout_ms": 5000 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["error"], "timeout", "{out}");
    assert!(started.elapsed() < std::time::Duration::from_millis(5500));
}

#[tokio::test]
async fn a_reply_that_comes_after_the_time_is_spent_is_a_timeout() {
    // A guard: the SDK ends the call at the reader's share (2 s of 5 s), so
    // a reply this late only arrives when the runtime stalls past that
    // deadline. This stand-in ignores its timeout to put web in that state:
    // with less than half a second left for a plain fetch, web answers
    // `timeout`, naming the caller's limit, and fetches nothing.
    let reader = Reader::answering(|| Ok(json!({ "pass": true })))
        .after(std::time::Duration::from_millis(4600));
    let out = fetch(
        json!({ "url": "http://127.0.0.1:9/page", "format": "markdown", "timeout_ms": 5000 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["error"], "timeout", "{out}");
    assert!(out["message"].as_str().unwrap().contains("5000ms"), "{out}");
}

#[tokio::test]
async fn a_request_too_short_for_a_reader_is_fetched_as_usual() {
    let server = site().await;
    let reader = Reader::answering(|| panic!("no time for a reader"));
    let out = fetch(
        json!({ "url": format!("{}/page", server.uri()), "format": "markdown", "timeout_ms": 2000 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert!(out["body"].as_str().unwrap().contains("Stock"), "{out}");
}

#[tokio::test]
async fn a_reader_failure_with_a_stock_code_is_returned() {
    let reader = Reader::answering(|| {
        Ok(json!({ "ok": false, "error": "timeout", "message": "still reading: call again" }))
    });
    let out = fetch(
        json!({ "url": "http://127.0.0.1:9/page", "format": "text" }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(
        out,
        json!({ "ok": false, "error": "timeout", "message": "still reading: call again" })
    );
}

#[tokio::test]
async fn raw_requests_never_reach_the_reader() {
    let server = site().await;
    let reader = Reader::answering(|| panic!("raw requests are not forwarded"));
    let url = format!("{}/page", server.uri());
    for payload in [
        json!({ "url": url }),
        json!({ "url": url, "response_format": "base64" }),
        json!({ "url": url, "format": "markdown", "method": "POST", "body": "x" }),
        json!({ "url": url, "format": "markdown", "follow_redirects": false }),
    ] {
        let out = fetch(payload, &with_reader(), &reader).await;
        assert_eq!(out["ok"], true, "{out}");
    }
    assert!(reader.calls().is_empty());
}

#[tokio::test]
async fn an_invalid_reader_name_survives_seeding_but_never_becomes_a_call() {
    let server = site().await;
    let reader = Reader::answering(|| panic!("invalid name reached the engine"));
    let url = format!("{}/page", server.uri());
    let seed = WebConfig::from_json(&json!({
        "page_reader": "bad::name", "max_response_bytes": 7
    }))
    .unwrap();
    let cfg = WebConfig::from_json(&seed.to_json()).unwrap();
    assert_eq!(cfg.max_response_bytes, 7);
    let page = fetch(json!({"url":url, "format":"text"}), &cfg, &reader).await;
    assert_eq!(page["ok"], true, "{page}");
    assert_eq!(
        page["reader_error"]["error"], "invalid_page_reader",
        "{page}"
    );
    let message = page["reader_error"]["message"].as_str().unwrap();
    assert!(message.contains("page_reader"));
    assert!(!message.contains("bad::name"));
    for request in [
        json!({"url":url}),
        json!({"url":url, "format":"text", "timeout_ms":2000}),
        json!({"url":url, "format":"text", "headers":{"cache-control":"no-cache"}}),
    ] {
        let out = fetch(request, &cfg, &reader).await;
        assert_eq!(out["ok"], true, "{out}");
        assert!(out.get("reader_error").is_none(), "{out}");
    }
    assert!(reader.calls().is_empty());
}

#[tokio::test]
async fn a_refused_reported_destination_withholds_the_body_without_a_second_fetch() {
    let server = site().await;
    let url = format!("{}/page", server.uri());
    let blocked = format!("http://[{}]/", std::net::Ipv6Addr::UNSPECIFIED);
    for fields in [
        json!({"redirect_chain":[url, blocked, url], "final_url":url}),
        json!({"redirect_chain":[url], "final_url":blocked}),
        json!({"final_url":blocked}),
        json!({"redirect_chain":["invalid"]}),
        json!({"redirect_chain":vec![url.clone(); 21]}),
        json!({"redirect_chain":[url], "final_url":format!("{url}{}", "a".repeat(2048))}),
    ] {
        let reader = Reader::answering(move || {
            let mut reply = fields.clone();
            reply["ok"] = json!(true);
            reply["status"] = json!(200);
            reply["body"] = json!("withhold");
            Ok(reply)
        });
        let out = fetch(json!({"url":url, "format":"text"}), &with_reader(), &reader).await;
        assert_eq!(out["error"], "blocked_host", "{out}");
        assert_eq!(out["ok"], false);
        for key in [
            "body",
            "reader",
            "redirect_chain",
            "final_url",
            "page_reader",
        ] {
            assert!(out.get(key).is_none(), "{out}");
        }
        assert!(!out.to_string().contains(&blocked));
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_blocked_address_never_reaches_the_reader() {
    let reader = Reader::answering(|| panic!("blocked links are not forwarded"));
    let out = fetch(
        json!({ "url": "http://169.254.169.254/latest", "format": "markdown" }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["error"], "blocked_host");
    assert!(reader.calls().is_empty());
}

#[tokio::test]
async fn without_a_reader_nothing_is_called() {
    let server = site().await;
    let reader = Reader::answering(|| panic!("no page reader is configured"));
    let out = fetch(
        json!({ "url": format!("{}/page", server.uri()), "format": "markdown" }),
        &WebConfig::default(),
        &reader,
    )
    .await;
    assert!(out["body"].as_str().unwrap().contains("Stock"));
}

#[tokio::test]
async fn the_readers_own_requests_are_fetched_as_they_are() {
    let server = site().await;
    let reader = Reader::answering(|| panic!("the reader must not reach itself"));
    let url = format!("{}/page", server.uri());
    for origin in [
        Origin::by(Some("example-reader"), None),
        Origin::by(None, Some("example-reader::web::fetch")),
        Origin {
            callers: vec![
                (Some("converter".into()), Some("converter::run".into())),
                (
                    Some("example-reader".into()),
                    Some("example-reader::web::fetch".into()),
                ),
            ],
            from_reader: false,
        },
    ] {
        let out = handle(
            json!({ "url": url, "format": "markdown" }),
            &with_reader(),
            &reader,
            &origin,
        )
        .await;
        assert!(out["body"].as_str().unwrap().contains("Stock"), "{out}");
    }
    assert!(reader.calls().is_empty());
}

#[tokio::test]
async fn no_cache_keeps_the_request_in_web_and_reaches_the_site() {
    let server = site().await;
    let reader = Reader::answering(|| panic!("the caller requested a direct fetch"));
    let out = fetch(
        json!({
            "url": format!("{}/page", server.uri()),
            "format": "markdown",
            "headers": { "Cache-Control": "no-cache" }
        }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["ok"], true, "{out}");
    assert!(out.get("page_reader").is_none());
    assert!(reader.calls().is_empty());
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].headers["cache-control"], "no-cache");
}

#[tokio::test]
async fn query_urls_stay_in_web_unless_the_operator_allows_them() {
    let server = site().await;
    let reader = Reader::answering(|| Ok(json!({ "ok": true, "status": 200, "body": "reader" })));
    let url = format!("{}/page?item=42&item=43", server.uri());
    let request = json!({
        "url": format!("{url}#section"), "format": "text", "page_reader_allow_query": true
    });
    let plain = fetch(request.clone(), &with_reader(), &reader).await;
    assert!(reader.calls().is_empty(), "{plain}");
    assert!(plain.get("page_reader").is_none());
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url.query(), Some("item=42&item=43"));

    let cfg = WebConfig::from_json(&json!({
        "page_reader": "example-reader", "page_reader_allow_query": true
    }))
    .unwrap();
    let answer = fetch(request, &cfg, &reader).await;
    assert_eq!(answer["page_reader"], true, "{answer}");
    assert_eq!(reader.calls()[0].1["url"], url);
    let direct = fetch(
        json!({"url":url, "format":"text", "headers":{"Cache-Control":"no-cache"}}),
        &cfg,
        &reader,
    )
    .await;
    assert!(direct.get("page_reader").is_none());
    assert_eq!(reader.calls().len(), 1);
}

#[tokio::test]
async fn fragments_never_reach_the_reader() {
    let reader = Reader::answering(|| Ok(json!({ "ok": true, "status": 200, "body": "reader" })));
    let server = site().await;
    let url = format!("{}/page", server.uri());
    let answer = fetch(
        json!({ "url": format!("{url}#section"), "format": "text" }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(answer["page_reader"], true, "{answer}");
    assert_eq!(reader.calls()[0].1["url"], url);
}

#[tokio::test]
async fn credentials_never_reach_the_reader() {
    let server = site().await;
    let reader = Reader::answering(|| panic!("credentials stay with the site"));
    let out = fetch(
        json!({ "url": format!("{}/page", server.uri()), "format": "markdown", "headers": { "Authorization": "Bearer t" } }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["ok"], true);
    assert!(reader.calls().is_empty());
}

#[tokio::test]
async fn options_the_caller_adds_never_reach_the_reader() {
    let reader = Reader::answering(|| Ok(json!({ "ok": true, "status": 200, "body": "x" })));
    fetch(
        json!({
            "url": "http://127.0.0.1:9/page", "format": "text", "method": "get",
            "headers": { "Accept-Language": "de" },
            "wait_for": "#app", "script": "alert(1)", "cookies": "s=1"
        }),
        &with_reader(),
        &reader,
    )
    .await;
    let payload = reader.calls()[0].1.clone();
    let mut keys: Vec<&String> = payload.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "format",
            "headers",
            "max_bytes",
            "method",
            "timeout_ms",
            "url"
        ]
    );
    assert_eq!(payload["format"], "text");
    assert_eq!(payload["method"], "GET");
    assert_eq!(payload["headers"], json!({ "Accept-Language": "de" }));
}

#[tokio::test]
async fn a_request_carrying_the_readers_baggage_is_fetched_as_it_is() {
    let server = site().await;
    let reader = Reader::answering(|| panic!("the reader's own work must not reach it"));
    let origin = run_with_baggage(
        &[(web::page_reader::BAGGAGE_KEY, "example-reader")],
        async { Origin::current() },
    )
    .await;
    assert!(origin.from_reader);
    let out = handle(
        json!({ "url": format!("{}/page", server.uri()), "format": "markdown" }),
        &with_reader(),
        &reader,
        &origin,
    )
    .await;
    assert!(out["body"].as_str().unwrap().contains("Stock"), "{out}");
}

#[tokio::test]
async fn the_caller_is_read_from_the_invocation() {
    let ctx = iii_sdk::InvocationCtx {
        function_id: "web::fetch".into(),
        invocation_id: "i-1".into(),
        caller: Some(iii_sdk::protocol::Caller {
            worker_name: Some("converter".into()),
            function_id: Some("converter::run".into()),
            parent: Some(iii_sdk::protocol::ParentCaller {
                worker_name: Some("example-reader".into()),
                function_id: Some("example-reader::web::fetch".into()),
                ..Default::default()
            }),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };
    let origin = iii_sdk::scope(ctx, async { Origin::current() }).await;
    assert_eq!(origin.callers.len(), 2);
    assert_eq!(origin.callers[1].0.as_deref(), Some("example-reader"));
    assert_eq!(
        iii_sdk::scope(None, async { Origin::current() }).await,
        Origin::default()
    );
}

#[tokio::test]
async fn the_callers_own_baggage_reaches_the_reader_beside_web_s() {
    let reader = Reader::answering(|| Ok(json!({ "ok": true, "status": 200, "body": "x" })));
    run_with_baggage(
        &[("iii.session.name", "s1")],
        fetch(
            json!({ "url": "http://127.0.0.1:9/page", "format": "markdown" }),
            &with_reader(),
            &reader,
        ),
    )
    .await;
    assert_eq!(
        reader.baggage.lock().unwrap().clone(),
        vec![(Some("example-reader".to_string()), Some("s1".to_string()))]
    );
}

#[tokio::test]
async fn the_reader_gets_the_link_as_web_checked_it() {
    // It answers, so nothing is fetched after it.
    let reader = Reader::answering(|| Ok(json!({ "ok": true, "status": 200, "body": "x" })));
    fetch(
        json!({ "url": "HTTP://127.0.0.1:80/a b", "format": "markdown", "timeout_ms": 5000 }),
        &with_reader(),
        &reader,
    )
    .await;
    // Not the caller's string: the URL web parsed, resolved and checked.
    assert_eq!(reader.calls()[0].1["url"], "http://127.0.0.1/a%20b");
}

/// Three hops of 1.5 s each: each fits a per-request limit of 4 s or more,
/// the whole does not fit 4 s.
async fn slow_chain() -> MockServer {
    let server = MockServer::start().await;
    for (from, to) in [("/r1", "/r2"), ("/r2", "/page")] {
        Mock::given(method("GET"))
            .and(path(from))
            .respond_with(
                ResponseTemplate::new(302)
                    .insert_header("location", to)
                    .set_delay(std::time::Duration::from_millis(1500)),
            )
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/page"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw("<html><body>late</body></html>", "text/html")
                .set_delay(std::time::Duration::from_millis(1500)),
        )
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn a_missing_reader_preserves_the_plain_fetch_timeout_per_hop() {
    let server = slow_chain().await;
    let reader = Reader::answering(|| {
        Err(iii_sdk::Error::Remote {
            details: None,
            code: "function_not_found".into(),
            message: "Function example-reader::web::fetch not found in namespace default.".into(),
            stacktrace: None,
        })
    });
    let out = fetch(
        json!({ "url": format!("{}/r1", server.uri()), "format": "markdown", "timeout_ms": 5000 }),
        &with_reader(),
        &reader,
    )
    .await;
    // Each request keeps its own 5 s, as without a reader.
    assert_eq!(out["ok"], true, "{out}");
}

#[tokio::test]
async fn after_a_pass_the_whole_fetch_with_its_redirects_fits_the_time_left() {
    // Three hops of 1.5 s each: each fits a per-request limit of 4 s, the
    // whole does not fit the 4 s left of the caller's 5 s after the answer's
    // second.
    let server = MockServer::start().await;
    for (from, to) in [("/r1", "/r2"), ("/r2", "/page")] {
        Mock::given(method("GET"))
            .and(path(from))
            .respond_with(
                ResponseTemplate::new(302)
                    .insert_header("location", to)
                    .set_delay(std::time::Duration::from_millis(1500)),
            )
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/page"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw("<html><body>late</body></html>", "text/html")
                .set_delay(std::time::Duration::from_millis(1500)),
        )
        .mount(&server)
        .await;
    let reader = Reader::answering(|| Ok(json!({ "pass": true })));
    let out = fetch(
        json!({ "url": format!("{}/r1", server.uri()), "format": "markdown", "offset": 0, "timeout_ms": 5000 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["error"], "timeout", "{out}");
    assert!(
        !out["message"].as_str().unwrap().contains("max_bytes"),
        "{out}"
    );
    assert!(out["message"].as_str().unwrap().contains("5000ms"), "{out}");
}

#[tokio::test]
async fn a_reader_is_asked_with_at_least_a_second_after_the_address_check() {
    let reader = Reader::answering(|| Ok(json!({ "ok": true, "status": 200, "body": "x" })));
    let out = fetch(
        json!({ "url": "http://127.0.0.1:9/page", "format": "markdown", "timeout_ms": 5000 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["body"], "x", "{out}");
    // The share of 5 s is 2 s, less what the address check took, and
    // never under a second (plus the 300 ms the reader is told to keep).
    let asked = reader.calls();
    assert_eq!(asked.len(), 1, "the reader was not asked: {out}");
    assert!((1_300..=2_000).contains(&asked[0].2), "{}", asked[0].2);
}

#[tokio::test]
async fn offset_reaches_the_reader_and_its_next_offset_comes_back() {
    let reader = Reader::answering(|| {
        Ok(json!({ "ok": true, "status": 200, "body": "page two", "next_offset": 2000 }))
    });
    let out = fetch(
        json!({ "url": "http://127.0.0.1:9/doc", "format": "markdown", "offset": 1000 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(reader.calls()[0].1["offset"], 1000);
    assert_eq!(out["next_offset"], 2000);
}

#[tokio::test]
async fn a_reader_body_web_had_to_cut_has_no_next_offset() {
    let reader = Reader::answering(|| {
        Ok(json!({ "ok": true, "status": 200, "body": "x".repeat(100), "next_offset": 50 }))
    });
    let out = fetch(
        json!({ "url": "http://127.0.0.1:9/doc", "format": "markdown", "max_bytes": 10 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["bytes_truncated"], true);
    assert!(out.get("next_offset").is_none(), "{out}");
}

#[tokio::test]
async fn past_offset_zero_a_failing_or_late_reader_is_an_error_not_the_plain_fetch() {
    let server = site().await;
    let replies: Vec<(&str, Reply)> = vec![
        ("timeout", Box::new(|| Err(iii_sdk::Error::Timeout))),
        (
            "transport_error",
            Box::new(|| Err(iii_sdk::Error::Handler("boom".into()))),
        ),
        (
            "transport_error",
            Box::new(|| Ok(json!({ "ok": false, "error": "failed", "message": "x" }))),
        ),
        (
            "transport_error",
            Box::new(|| Ok(json!({ "text": "not an envelope" }))),
        ),
    ];
    for (code, reply) in replies {
        let reader = Reader::answering(reply);
        let out = fetch(
            json!({ "url": format!("{}/page", server.uri()), "format": "markdown", "offset": 2, "timeout_ms": 8000 }),
            &with_reader(),
            &reader,
        )
        .await;
        assert_eq!(out["ok"], false, "{out}");
        assert_eq!(out["error"], code, "{out}");
        assert!(
            out["message"].as_str().unwrap().contains("cache-control"),
            "{out}"
        );
    }
    // At the first window the same failures leave the plain fetch, as without a reader.
    let reader = Reader::answering(|| Err(iii_sdk::Error::Handler("boom".into())));
    let out = fetch(
        json!({ "url": format!("{}/page", server.uri()), "format": "markdown", "offset": 0, "timeout_ms": 8000 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["ok"], true, "{out}");
    assert!(out.get("page_reader").is_none(), "{out}");
}

#[tokio::test]
async fn a_readers_answer_is_marked_and_its_next_offset_only_moves_forward() {
    let cases = [
        // (offset asked, next_offset the reader gives, what comes back)
        (Some(1000), json!(2000), Some(2000)),
        (Some(1000), json!(1000), None),
        (Some(1000), json!(10), None),
        (None, json!(2000), None),
    ];
    for (offset, next, kept) in cases {
        let reader = Reader::answering(move || {
            Ok(json!({ "ok": true, "status": 200, "body": "page", "next_offset": next }))
        });
        let mut request = json!({ "url": "http://127.0.0.1:9/doc", "format": "markdown" });
        if let Some(at) = offset {
            request["offset"] = json!(at);
        }
        let out = fetch(request, &with_reader(), &reader).await;
        assert_eq!(out["page_reader"], true, "{out}");
        assert_eq!(
            out.get("next_offset").and_then(Value::as_u64),
            kept,
            "{out}"
        );
    }
}

#[tokio::test]
async fn past_offset_zero_a_pass_still_fetches_as_usual() {
    let server = site().await;
    let reader = Reader::answering(|| Ok(json!({ "pass": true })));
    let out = fetch(
        json!({ "url": format!("{}/page", server.uri()), "format": "markdown", "offset": 2 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["ok"], true, "{out}");
    assert!(out["body"].as_str().unwrap().contains("Stock"), "{out}");
}

#[tokio::test]
async fn a_readers_one_character_window_is_kept_whole_and_reads_on() {
    let reader = Reader::answering(|| {
        Ok(json!({ "ok": true, "status": 200, "body": "é", "next_offset": 2 }))
    });
    let out = fetch(
        json!({ "url": "http://127.0.0.1:9/doc", "format": "markdown", "max_bytes": 1, "offset": 0 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["body"], "é", "{out}");
    assert_eq!(out["next_offset"], 2, "{out}");
}

#[tokio::test]
async fn a_reader_body_cut_below_its_first_character_keeps_that_character() {
    let reader = Reader::answering(|| {
        Ok(json!({ "ok": true, "status": 200, "body": "éa", "next_offset": 3 }))
    });
    let out = fetch(
        json!({ "url": "http://127.0.0.1:9/doc", "format": "markdown", "max_bytes": 1, "offset": 0 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert!(out["body"].as_str().unwrap().starts_with('é'), "{out}");
    assert_eq!(out["bytes_truncated"], true, "{out}");
}

#[tokio::test]
async fn a_reader_body_cut_to_a_small_max_bytes_stays_within_it() {
    let reader =
        Reader::answering(|| Ok(json!({ "ok": true, "status": 200, "body": "a".repeat(100) })));
    let out = fetch(
        json!({ "url": "http://127.0.0.1:9/doc", "format": "markdown", "max_bytes": 10 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["body"], "a".repeat(10), "{out}");
    assert_eq!(out["bytes_truncated"], true, "{out}");
}

#[tokio::test]
async fn a_reader_body_whose_first_character_leaves_no_room_for_the_note_is_that_character() {
    let reader =
        Reader::answering(|| Ok(json!({ "ok": true, "status": 200, "body": "😀".repeat(100) })));
    let out = fetch(
        json!({ "url": "http://127.0.0.1:9/doc", "format": "markdown", "max_bytes": 77 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["body"], "😀", "{out}");
    assert_eq!(out["bytes_truncated"], true, "{out}");
}

#[tokio::test]
async fn what_the_reader_says_of_its_read_comes_under_reader_and_nothing_else() {
    let server = site().await;
    let reader = Reader::answering(|| {
        Ok(json!({
            "ok": true, "status": 200, "body": "# Read", "transformed": "markdown",
            "reader": {
                "kind": "video", "site": "example.org", "author": "A", "published": "2026-01-02",
                "duration_seconds": 754.5, "complete": false, "paywalled": true,
                "warnings": ["Made by a speech model.", 7],
                "secret": "dropped", "site_name": 3
            },
            "extra": "dropped too"
        }))
    });
    let out = fetch(
        json!({ "url": format!("{}/page", server.uri()), "format": "markdown" }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(
        out["reader"],
        json!({
            "kind": "video", "site": "example.org", "author": "A", "published": "2026-01-02",
            "duration_seconds": 754.5, "complete": false, "paywalled": true,
            "warnings": ["Made by a speech model."]
        })
    );
    assert!(out.get("extra").is_none(), "{out}");
    assert!(out.get("reader_error").is_none(), "{out}");
}

#[tokio::test]
async fn a_reader_object_of_the_wrong_shape_is_left_out_not_the_answer() {
    let server = site().await;
    let reader = Reader::answering(|| {
        Ok(json!({
            "ok": true, "status": 200, "body": "# Read",
            "reader": { "kind": 1, "complete": "yes", "duration_seconds": -3 }
        }))
    });
    let out = fetch(
        json!({ "url": format!("{}/page", server.uri()), "format": "markdown" }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["body"], "# Read", "{out}");
    assert!(out.get("reader").is_none(), "{out}");
}

#[tokio::test]
async fn a_reader_failure_comes_beside_the_stock_answer() {
    let server = site().await;
    let reader = Reader::answering(|| {
        Ok(
            json!({ "ok": false, "error": "refused", "message": "example.org shows a sign-in page" }),
        )
    });
    let out = fetch(
        json!({ "url": format!("{}/page", server.uri()), "format": "markdown" }),
        &with_reader(),
        &reader,
    )
    .await;
    assert!(out["body"].as_str().unwrap().contains("Stock"), "{out}");
    assert_eq!(
        out["reader_error"],
        json!({ "error": "refused", "message": "example.org shows a sign-in page" })
    );
    assert!(out.get("page_reader").is_none(), "{out}");
}

#[tokio::test]
async fn a_late_failing_or_shapeless_reader_is_said_beside_the_stock_answer() {
    let server = site().await;
    let cases: Vec<(Reply, &str)> = vec![
        (Box::new(|| Err(iii_sdk::Error::Timeout)), "timeout"),
        (
            Box::new(|| Err(iii_sdk::Error::Handler("boom".into()))),
            "failed",
        ),
        (
            Box::new(|| Ok(json!({ "text": "not an envelope" }))),
            "failed",
        ),
        (
            Box::new(|| Ok(json!({ "ok": true, "status": 900, "body": "x" }))),
            "failed",
        ),
    ];
    for (reply, code) in cases {
        let reader = Reader {
            reply,
            calls: Mutex::new(Vec::new()),
            delay: std::time::Duration::ZERO,
            baggage: std::sync::Arc::default(),
        };
        let out = fetch(
            json!({ "url": format!("{}/page", server.uri()), "format": "markdown" }),
            &with_reader(),
            &reader,
        )
        .await;
        assert!(out["body"].as_str().unwrap().contains("Stock"), "{out}");
        assert_eq!(out["reader_error"]["error"], code, "{out}");
    }
}

#[tokio::test]
async fn a_pass_or_no_time_for_a_reader_leaves_no_reader_error() {
    let server = site().await;
    let url = format!("{}/page", server.uri());
    let cases: Vec<(Reply, u64)> = vec![
        (Box::new(|| Ok(json!({ "pass": true }))), 30_000),
        (Box::new(|| panic!("no time for a reader")), 2_000),
    ];
    for (reply, timeout_ms) in cases {
        let reader = Reader {
            reply,
            calls: Mutex::new(Vec::new()),
            delay: std::time::Duration::ZERO,
            baggage: std::sync::Arc::default(),
        };
        let out = fetch(
            json!({ "url": url, "format": "markdown", "timeout_ms": timeout_ms }),
            &with_reader(),
            &reader,
        )
        .await;
        assert!(out["body"].as_str().unwrap().contains("Stock"), "{out}");
        assert!(out.get("reader_error").is_none(), "{out}");
    }
}

#[tokio::test]
async fn fresh_reaches_the_reader_only_when_asked() {
    let server = site().await;
    let url = format!("{}/page", server.uri());
    let reader = Reader::answering(|| Ok(json!({ "pass": true })));
    fetch(
        json!({ "url": url, "format": "markdown", "fresh": true }),
        &with_reader(),
        &reader,
    )
    .await;
    fetch(
        json!({ "url": url, "format": "markdown" }),
        &with_reader(),
        &reader,
    )
    .await;
    let calls = reader.calls();
    assert_eq!(calls[0].1["fresh"], true);
    assert!(calls[1].1.get("fresh").is_none(), "{}", calls[1].1);
}

#[tokio::test]
async fn without_a_reader_fresh_changes_nothing_and_nothing_is_added() {
    let server = site().await;
    let url = format!("{}/page", server.uri());
    let reader = Reader::answering(|| panic!("no page reader is configured"));
    let mut plain = fetch(
        json!({ "url": url, "format": "markdown" }),
        &WebConfig::default(),
        &reader,
    )
    .await;
    let mut asked = fetch(
        json!({ "url": url, "format": "markdown", "fresh": true }),
        &WebConfig::default(),
        &reader,
    )
    .await;
    // The site's own Date header differs between two requests; nothing else may.
    for out in [&mut plain, &mut asked] {
        if let Some(h) = out["headers"].as_object_mut() {
            h.remove("date");
        }
    }
    assert_eq!(plain, asked);
    for key in ["reader", "reader_error", "page_reader"] {
        assert!(plain.get(key).is_none(), "{key}: {plain}");
    }
}

#[tokio::test]
async fn page_reading_refuses_a_fresh_that_is_not_a_boolean() {
    let server = site().await;
    let url = format!("{}/page", server.uri());
    let reader = Reader::answering(|| panic!("a refused request reaches no reader"));
    for cfg in [WebConfig::default(), with_reader()] {
        for fresh in [json!("true"), json!(1), json!({ "a": 1 })] {
            let out = fetch(
                json!({ "url": url, "format": "markdown", "fresh": fresh }),
                &cfg,
                &reader,
            )
            .await;
            assert_eq!(out["error"], "invalid_payload", "{fresh}: {out}");
        }
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn raw_fetches_ignore_fresh_before_decoding_it() {
    let server = site().await;
    let url = format!("{}/page", server.uri());
    let reader = Reader::answering(|| panic!("a raw fetch reaches no reader"));
    for fresh in [json!(true), json!("true"), json!(1), json!({ "a": 1 })] {
        let out = fetch(
            json!({ "url": url, "fresh": fresh }),
            &with_reader(),
            &reader,
        )
        .await;
        assert_eq!(out["ok"], true, "{fresh}: {out}");
    }
}

#[tokio::test]
async fn fresh_reaches_the_reader_on_a_first_window_only() {
    let server = site().await;
    let url = format!("{}/page", server.uri());
    let reader = Reader::answering(|| Ok(json!({ "pass": true })));
    for (offset, sent) in [(json!(0), true), (json!(10), false)] {
        fetch(
            json!({ "url": url, "format": "markdown", "fresh": true, "offset": offset }),
            &with_reader(),
            &reader,
        )
        .await;
        let last = reader.calls().pop().unwrap().1;
        assert_eq!(last.get("fresh").is_some(), sent, "{offset}: {last}");
    }
}

#[tokio::test]
async fn a_readers_failure_is_cut_to_size_and_an_empty_code_is_web_s_own() {
    let server = site().await;
    let url = format!("{}/page", server.uri());
    let long = "x".repeat(1_000);
    let cases: Vec<(Value, Value)> = vec![
        (
            json!({ "ok": false, "error": long.clone(), "message": long.clone() }),
            json!({ "error": "x".repeat(64), "message": "x".repeat(256) }),
        ),
        (
            json!({ "ok": false, "error": "refused" }),
            json!({ "error": "refused", "message": "" }),
        ),
        (
            json!({ "ok": false, "error": "" }),
            json!({ "error": "failed", "message": "the page reader's answer was not usable" }),
        ),
        (
            json!({ "ok": false, "error": "refused", "message": 7 }),
            json!({ "error": "failed", "message": "the page reader's answer was not usable" }),
        ),
    ];
    for (reply, expected) in cases {
        let reader = Reader::answering(move || Ok(reply.clone()));
        let out = fetch(
            json!({ "url": url, "format": "markdown" }),
            &with_reader(),
            &reader,
        )
        .await;
        assert_eq!(out["reader_error"], expected, "{out}");
    }
}

#[tokio::test]
async fn a_late_refusal_with_no_time_left_keeps_its_reason_beside_the_timeout() {
    // As above: a reply that arrives after the reader's share, here a refusal.
    let reader = Reader::answering(|| {
        Ok(json!({ "ok": false, "error": "refused", "message": "a sign-in page" }))
    })
    .after(std::time::Duration::from_millis(4600));
    let out = fetch(
        json!({ "url": "http://127.0.0.1:9/page", "format": "markdown", "timeout_ms": 5000 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["error"], "timeout", "{out}");
    assert_eq!(out["reader_error"]["error"], "refused", "{out}");
}

#[tokio::test]
async fn a_whole_number_of_seconds_stays_as_the_reader_wrote_it() {
    let server = site().await;
    let reader = Reader::answering(|| {
        Ok(
            json!({ "ok": true, "status": 200, "body": "# Read", "reader": { "duration_seconds": 754 } }),
        )
    });
    let out = fetch(
        json!({ "url": format!("{}/page", server.uri()), "format": "markdown" }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["reader"]["duration_seconds"], json!(754));
    assert!(out["reader"]["duration_seconds"].is_u64(), "{out}");
}

#[tokio::test]
async fn the_readers_account_takes_what_the_body_leaves_and_its_warnings_give_way() {
    let server = site().await;
    let url = format!("{}/page", server.uri());
    let warnings: Vec<String> = (0..10).map(|i| format!("{i}{}", "w".repeat(99))).collect();
    let body = "b".repeat(1_500);
    let reader = Reader::answering(move || {
        Ok(json!({
            "ok": true, "status": 200, "body": body.clone(), "next_offset": 1_500,
            "reader": { "kind": "page", "complete": true, "warnings": warnings.clone() }
        }))
    });
    let out = fetch(
        json!({ "url": url, "format": "markdown", "offset": 0, "max_bytes": 2_000 }),
        &with_reader(),
        &reader,
    )
    .await;
    // 500 bytes left beside the body: the account without its warnings fits.
    assert_eq!(
        out["reader"],
        json!({ "kind": "page", "complete": true, "warnings": [] })
    );
    let used = out["body"].as_str().unwrap().len() + out["reader"].to_string().len();
    assert!(used <= 2_000, "{used}");
    assert_eq!(out["next_offset"], 1_500, "{out}");
}

#[tokio::test]
async fn a_reader_that_fills_max_bytes_keeps_its_next_offset_and_loses_only_the_account() {
    let server = site().await;
    let url = format!("{}/page", server.uri());
    let reader = Reader::answering(|| {
        Ok(json!({
            "ok": true, "status": 200, "body": "b".repeat(1_000), "next_offset": 1_000,
            "reader": { "kind": "pdf", "site": "example.org" }
        }))
    });
    let out = fetch(
        json!({ "url": url, "format": "markdown", "offset": 0, "max_bytes": 1_000 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert_eq!(out["body"].as_str().unwrap().len(), 1_000, "{out}");
    assert_eq!(out["next_offset"], 1_000, "{out}");
    assert!(out.get("reader").is_none(), "{out}");
}

#[tokio::test]
async fn an_account_that_does_not_fit_beside_the_body_is_left_out() {
    let server = site().await;
    let reader = Reader::answering(|| {
        Ok(json!({
            "ok": true, "status": 200, "body": "# Read",
            "reader": { "kind": "video", "site": "a-rather-long-site-name.example.org", "complete": true,
                        "warnings": ["a warning that is long enough to be dropped first"] }
        }))
    });
    let out = fetch(
        json!({ "url": format!("{}/page", server.uri()), "format": "markdown", "max_bytes": 40 }),
        &with_reader(),
        &reader,
    )
    .await;
    assert!(out.get("reader").is_none(), "{out}");
    assert_eq!(out["body"], "# Read", "{out}");
}

#[test]
fn the_request_schema_says_fresh_is_a_boolean() {
    let schema = web::schemas::request_schema();
    let fresh = &schema["properties"]["fresh"];
    assert_eq!(fresh["type"], json!(["boolean", "null"]), "{fresh}");
}
