//! Language-neutral page-reader examples run through the actual Web handler.

use std::sync::Mutex;

use futures::future::BoxFuture;
use jsonschema::{Draft, JSONSchema};
use serde_json::{Value, json};
use web::config::WebConfig;
use web::functions::fetch::handle;
use web::page_reader::{FunctionCaller, Origin};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const VECTORS: &str = include_str!("../contracts/page-reader/vectors.json");
const SAMPLE_URL: &str = "https://example.org/page";

fn schema(source: &str) -> JSONSchema {
    let value = serde_json::from_str(source).expect("schema JSON");
    JSONSchema::options()
        .with_draft(Draft::Draft202012)
        .compile(&value)
        .expect("valid page reader schema")
}

struct Reader {
    reply: Value,
    calls: Mutex<Vec<(String, Value, u64)>>,
}

impl FunctionCaller for Reader {
    fn call<'a>(
        &'a self,
        function_id: &'a str,
        payload: Value,
        timeout_ms: u64,
    ) -> BoxFuture<'a, Result<Value, iii_sdk::Error>> {
        self.calls.lock().expect("reader call lock").push((
            function_id.to_owned(),
            payload,
            timeout_ms,
        ));
        let reply = self.reply.clone();
        Box::pin(async move { Ok(reply) })
    }
}

#[tokio::test]
async fn language_neutral_vectors_match_the_real_web_handler() {
    let request_schema = schema(include_str!("../contracts/page-reader/request.schema.json"));
    let reply_schema = schema(include_str!("../contracts/page-reader/reply.schema.json"));
    let vectors: Value = serde_json::from_str(VECTORS).expect("vectors are valid JSON");
    assert_eq!(vectors["version"], 1);
    let cases = vectors["cases"].as_array().expect("cases array");

    assert!(!cases.is_empty());
    for case in cases {
        let id = case["id"].as_str().expect("vector id");
        assert!(
            request_schema.is_valid(&case["forwarded"]),
            "{id}: request schema"
        );
        assert!(
            reply_schema.is_valid(&case["reader_reply"]),
            "{id}: reply schema"
        );
        let site = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(
                "<html><body><h1>Local fixture</h1></body></html>",
                "text/html",
            ))
            .mount(&site)
            .await;
        let fixture_url = format!("{}/page", site.uri());

        let mut request = case["request"].clone();
        assert_eq!(request["url"], SAMPLE_URL, "{id}");
        request["url"] = json!(&fixture_url);

        let mut expected_forwarded = case["forwarded"].clone();
        assert_eq!(expected_forwarded["url"], SAMPLE_URL, "{id}");
        expected_forwarded["url"] = json!(&fixture_url);
        let reader = Reader {
            reply: case["reader_reply"].clone(),
            calls: Mutex::new(Vec::new()),
        };
        let config = WebConfig {
            allow_loopback: true,
            page_reader: Some("example-reader".into()),
            ..WebConfig::default()
        };
        let response = handle(request, &config, &reader, &Origin::default()).await;

        let calls = reader.calls.into_inner().expect("reader call lock");
        assert_eq!(calls.len(), 1, "{id}");
        let (function_id, forwarded, call_timeout_ms) = &calls[0];
        assert_eq!(function_id, "example-reader::web::fetch", "{id}");
        assert!(request_schema.is_valid(forwarded), "{id}: actual request");
        assert_eq!(forwarded["url"], fixture_url, "{id}");

        let timeout_range = &case["forwarded_timeout_ms_range"];
        let minimum = timeout_range["minimum"].as_u64().expect("minimum timeout");
        let maximum = timeout_range["maximum"].as_u64().expect("maximum timeout");
        let budget = forwarded["timeout_ms"].as_u64().expect("reader budget");
        let example = expected_forwarded["timeout_ms"]
            .as_u64()
            .expect("example budget");
        assert!(
            (minimum..=maximum).contains(&budget),
            "{id}: actual budget {budget}"
        );
        assert!(
            (minimum..=maximum).contains(&example),
            "{id}: example budget {example}"
        );
        assert_eq!(*call_timeout_ms, budget + 300, "{id}");
        let mut normalized_forwarded = forwarded.clone();
        normalized_forwarded["timeout_ms"] = json!(example);
        assert_eq!(normalized_forwarded, expected_forwarded, "{id}");

        for (key, value) in case["web_response"]
            .as_object()
            .expect("expected response fields")
        {
            assert_eq!(response[key], *value, "{id}: response field {key}");
        }
        if let Some(absent) = case.get("web_response_absent").and_then(Value::as_array) {
            for key in absent {
                let key = key.as_str().expect("absent field name");
                assert!(response.get(key).is_none(), "{id}: unexpected {key}");
            }
        }
        let actual_site_requests = site.received_requests().await.expect("fixture request log");
        assert_eq!(
            actual_site_requests.len(),
            case["site_request_count"].as_u64().expect("site count") as usize,
            "{id}"
        );
    }
}
