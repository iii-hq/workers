//! Web's own page reader contract against the reader's answers: both schemas and every example.
mod support;

use jsonschema::{Draft, JSONSchema};
use reader::read::{FETCH, PDF};
use serde_json::{Value, json};
use support::{PAGE, Workers, ask, converts_to, pdf, site};

fn schema(source: &str) -> JSONSchema {
    let schema = serde_json::from_str(source).unwrap();
    JSONSchema::options()
        .with_draft(Draft::Draft202012)
        .compile(&schema)
        .expect("a valid schema")
}

fn requests() -> JSONSchema {
    schema(include_str!(
        "../../web/contracts/page-reader/request.schema.json"
    ))
}

fn replies() -> JSONSchema {
    schema(include_str!(
        "../../web/contracts/page-reader/reply.schema.json"
    ))
}

/// Workers with which the reader answers as an example of the contract does. An example nobody wrote one for fails.
fn workers_for(id: &str) -> Workers {
    match id {
        "success-with-reader-details" => pdf("# Example page"),
        "continued-text-window" => pdf("12345678café goes on"),
        "reader-still-reading" => Workers::default()
            .with(FETCH, site("application/pdf", b"%PDF-1.7"))
            .slow(PDF, 60, converts_to("# Example page")),
        "reader-failure-falls-back" => {
            Workers::default().with(FETCH, site("application/pdf", b"%PDF-1.7"))
        }
        "reader-pass-falls-back" => {
            Workers::default().with(FETCH, site("text/html", b"<h1>Local fixture</h1>"))
        }
        new => panic!("web has a new example: {new}"),
    }
}

#[tokio::test(start_paused = true)]
async fn the_reader_answers_every_example_of_the_contract() {
    let vectors: Value =
        serde_json::from_str(include_str!("../../web/contracts/page-reader/vectors.json")).unwrap();
    assert_eq!(vectors["version"], 1);
    let (requests, replies) = (requests(), replies());
    let cases = vectors["cases"].as_array().unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let id = case["id"].as_str().unwrap();
        let (reader, _) = workers_for(id).reader(json!({}));
        let forwarded = &case["forwarded"];
        assert!(requests.is_valid(forwarded), "{id}");
        let reply = serde_json::to_value(reader.web_fetch(forwarded.clone()).await).unwrap();
        assert!(replies.is_valid(&reply), "{id}: {reply}");

        let example = &case["reader_reply"];
        // The kind of answer, and every field of the example that says what was read.
        for key in ["ok", "pass", "status", "status_text", "body", "next_offset"] {
            if let Some(value) = example.get(key) {
                assert_eq!(&reply[key], value, "{id}: {key}");
            }
        }
        assert_eq!(
            example["error"] == "timeout",
            reply["error"] == "timeout",
            "{id}"
        );
        if id == "success-with-reader-details" {
            assert_eq!(reply["content_type"], example["content_type"]);
            assert_eq!(reply["transformed"], example["transformed"]);
            assert_eq!(reply["reader"]["complete"], true);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn every_kind_of_answer_fits_the_reply_schema() {
    let replies = replies();
    let wrong = [
        json!({ "url": "not a link" }),
        json!({ "method": "POST" }),
        json!({ "timeout_ms": 1 }),
        json!({ "offset": 1_000_000 }),
        json!({ "max_bytes": 1 }),
    ];
    for more in wrong {
        let (reader, _) = pdf("# Example page").reader(json!({}));
        let reply = ask(&reader, more.clone()).await;
        assert!(replies.is_valid(&reply), "{more}: {reply}");
    }
    let (reader, _) = Workers::default().reader(json!({}));
    let reply = ask(&reader, json!({ "url": PAGE })).await;
    assert!(replies.is_valid(&reply), "{reply}");
}
