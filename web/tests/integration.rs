use serde_json::json;
use web::config::WebConfig;
use web::fetch::execute_fetch;
use web::schemas::FetchPayload;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn payload(j: serde_json::Value) -> FetchPayload {
    serde_json::from_value(j).unwrap()
}

#[tokio::test]
async fn basic_get_returns_body_and_status() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/hi"))
        .respond_with(ResponseTemplate::new(200).set_body_string("hello"))
        .mount(&server)
        .await;

    let out = execute_fetch(
        payload(json!({ "url": format!("{}/hi", server.uri()) })),
        &WebConfig::default(),
    )
    .await;
    assert_eq!(out["ok"], true);
    assert_eq!(out["status"], 200);
    assert_eq!(out["body"], "hello");
}

#[tokio::test]
async fn json_mode_autoparses_when_not_truncated() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/j"))
        .respond_with(ResponseTemplate::new(200).set_body_string("{\"a\":1}"))
        .mount(&server)
        .await;

    let out = execute_fetch(
        payload(json!({ "url": format!("{}/j", server.uri()), "response_format": "json" })),
        &WebConfig::default(),
    )
    .await;
    assert_eq!(out["json"]["a"], 1);
    assert_eq!(out["body"], "{\"a\":1}"); // raw text still present
}

#[tokio::test]
async fn json_mode_sets_parse_error_on_bad_json() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/bad"))
        .respond_with(ResponseTemplate::new(200).set_body_string("nope"))
        .mount(&server)
        .await;

    let out = execute_fetch(
        payload(json!({ "url": format!("{}/bad", server.uri()), "response_format": "json" })),
        &WebConfig::default(),
    )
    .await;
    assert!(out.get("json").is_none());
    assert!(out["parse_error"].is_string());
}

#[tokio::test]
async fn byte_cap_truncates() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/big"))
        .respond_with(ResponseTemplate::new(200).set_body_string("x".repeat(1000)))
        .mount(&server)
        .await;

    let out = execute_fetch(
        payload(json!({ "url": format!("{}/big", server.uri()), "max_bytes": 10 })),
        &WebConfig::default(),
    )
    .await;
    assert_eq!(out["bytes_truncated"], true);
    assert_eq!(out["body"].as_str().unwrap().len(), 10);
}

#[tokio::test]
async fn redirect_followed_and_chain_recorded() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/from"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/to"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/to"))
        .respond_with(ResponseTemplate::new(200).set_body_string("arrived"))
        .mount(&server)
        .await;

    let out = execute_fetch(
        payload(json!({ "url": format!("{}/from", server.uri()) })),
        &WebConfig::default(),
    )
    .await;
    assert_eq!(out["body"], "arrived");
    assert!(out["redirect_chain"].as_array().unwrap().len() == 1);
    assert_eq!(out["redirect_chain"][0], format!("{}/from", server.uri()));
    assert_eq!(out["final_url"], format!("{}/to", server.uri()));
}

#[tokio::test]
async fn too_many_redirects() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/loop"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/loop"))
        .mount(&server)
        .await;

    let cfg = WebConfig {
        max_redirects: 2,
        ..WebConfig::default()
    };
    let out = execute_fetch(
        payload(json!({ "url": format!("{}/loop", server.uri()) })),
        &cfg,
    )
    .await;
    assert_eq!(out["error"], "too_many_redirects");
}

#[tokio::test]
async fn three_xx_without_location_returns_as_success() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/nolctn"))
        .respond_with(ResponseTemplate::new(304))
        .mount(&server)
        .await;

    let out = execute_fetch(
        payload(json!({ "url": format!("{}/nolctn", server.uri()) })),
        &WebConfig::default(),
    )
    .await;
    assert_eq!(out["ok"], true);
    assert_eq!(out["status"], 304);
}

#[tokio::test]
async fn page_mode_markdown_transforms_html() {
    let server = MockServer::start().await;
    // Use set_body_raw so wiremock sends the correct Content-Type header.
    // set_body_string always sets mime to "text/plain" and that field wins
    // over any insert_header("content-type") call in generate_response().
    Mock::given(method("GET"))
        .and(path("/page"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw("<h1>Title</h1><p>Body</p>", "text/html; charset=utf-8"),
        )
        .mount(&server)
        .await;

    let out = execute_fetch(
        payload(json!({ "url": format!("{}/page", server.uri()), "format": "markdown" })),
        &WebConfig::default(),
    )
    .await;
    assert_eq!(out["transformed"], "markdown");
    assert!(out["body"].as_str().unwrap().contains("Title"));
    assert_eq!(out["content_type"], "text/html");
}

#[tokio::test]
async fn image_envelope_deserializes_to_content_blocks() {
    // 1x1 transparent PNG
    let png: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/img"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/png")
                .set_body_bytes(png.to_vec()),
        )
        .mount(&server)
        .await;

    let out = execute_fetch(
        payload(json!({ "url": format!("{}/img", server.uri()), "format": "markdown" })),
        &WebConfig::default(),
    )
    .await;
    // shape: { content: [image, text], details }
    let content = out["content"].as_array().expect("content array");
    assert_eq!(content[0]["type"], "image");
    assert_eq!(content[0]["mime"], "image/png");
    assert_eq!(content[1]["type"], "text");
    assert_eq!(out["details"]["ok"], true);
}

#[tokio::test]
async fn blocked_host_for_metadata_ip() {
    let out = execute_fetch(
        payload(json!({ "url": "http://169.254.169.254/latest/meta-data/" })),
        &WebConfig::default(),
    )
    .await;
    assert_eq!(out["error"], "blocked_host");
}

#[tokio::test]
async fn timeout_suggests_smaller_downloads_only_without_offset() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/slow"))
        .respond_with(ResponseTemplate::new(200).set_delay(std::time::Duration::from_secs(2)))
        .mount(&server)
        .await;

    let mut request = payload(json!({
        "url": format!("{}/slow", server.uri()), "format": "text", "timeout_ms": 100
    }));
    for offset in [None, Some(0), Some(10)] {
        request.offset = offset;
        let out = execute_fetch(request.clone(), &WebConfig::default()).await;
        assert_eq!(out["error"], "timeout", "{out}");
        let message = out["message"].as_str().unwrap();
        assert!(message.contains("raise timeout_ms"), "{out}");
        assert_eq!(message.contains("max_bytes"), offset.is_none(), "{out}");
    }
}

#[tokio::test]
async fn offset_pages_through_the_text_of_a_page_larger_than_max_bytes() {
    let server = MockServer::start().await;
    let text = format!("{}{}", "a".repeat(3000), "é".repeat(1000));
    Mock::given(method("GET"))
        .and(path("/long"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(text.clone(), "text/plain"))
        .mount(&server)
        .await;
    let url = format!("{}/long", server.uri());
    let mut read = String::new();
    let mut offset = Some(0u64);
    let mut pages = 0;
    while let Some(at) = offset {
        let out = execute_fetch(
            payload(json!({ "url": url, "format": "text", "max_bytes": 1001, "offset": at })),
            &WebConfig::default(),
        )
        .await;
        let body = out["body"].as_str().unwrap();
        assert!(body.len() <= 1001, "{}", body.len());
        read.push_str(body);
        offset = out["next_offset"].as_u64();
        assert_eq!(out["bytes_truncated"], offset.is_some());
        pages += 1;
        assert!(pages < 10);
    }
    // Every byte once, no character cut in two, across pages.
    assert_eq!(read, text);
}

#[tokio::test]
async fn without_offset_page_mode_is_unchanged() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/p"))
        .respond_with(ResponseTemplate::new(200).set_body_raw("hello", "text/plain"))
        .mount(&server)
        .await;
    let out = execute_fetch(
        payload(json!({ "url": format!("{}/p", server.uri()), "format": "text" })),
        &WebConfig::default(),
    )
    .await;
    assert_eq!(out["body"], "hello");
    assert!(out.get("next_offset").is_none());
}

#[tokio::test]
async fn offset_converts_an_html_page_larger_than_the_transform_cap() {
    let server = MockServer::start().await;
    let html = format!("<html><body>{}</body></html>", "<p>word</p>".repeat(200));
    Mock::given(method("GET"))
        .and(path("/big"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(html, "text/html"))
        .mount(&server)
        .await;
    let cfg = WebConfig {
        max_transform_bytes: 500,
        ..WebConfig::default()
    };
    let out = execute_fetch(
        payload(
            json!({ "url": format!("{}/big", server.uri()), "format": "markdown", "offset": 0 }),
        ),
        &cfg,
    )
    .await;
    assert_eq!(out["transformed"], "markdown", "{out}");
    assert_eq!(out["bytes_truncated"], true);
    let body = out["body"].as_str().unwrap();
    assert!(!body.contains("<p>"), "{out}");
    assert!(
        body.ends_with("[Content truncated at max_transform_bytes, the most of a page that is converted — the page continues beyond this point]"),
        "{out}"
    );
}

#[tokio::test]
async fn offset_reads_unconverted_html_up_to_the_ceiling() {
    let server = MockServer::start().await;
    let html = format!("<html><body>{}</body></html>", "<p>word</p>".repeat(200));
    Mock::given(method("GET"))
        .and(path("/big"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(html.clone(), "text/html"))
        .mount(&server)
        .await;
    let cfg = WebConfig {
        max_transform_bytes: 500,
        ..WebConfig::default()
    };
    let out = execute_fetch(
        payload(
            json!({ "url": format!("{}/big", server.uri()), "format": "html", "offset": 1000 }),
        ),
        &cfg,
    )
    .await;
    assert_eq!(out["body"], html[1000..], "{out}");
    assert_eq!(out["bytes_truncated"], false, "{out}");
}

#[tokio::test]
async fn every_window_moves_on_even_when_shorter_than_a_character() {
    let server = MockServer::start().await;
    let text = "éa€😀";
    Mock::given(method("GET"))
        .and(path("/wide"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(text, "text/plain"))
        .mount(&server)
        .await;
    let url = format!("{}/wide", server.uri());
    let mut read = String::new();
    let mut offset = Some(0u64);
    while let Some(at) = offset {
        let out = execute_fetch(
            payload(json!({ "url": url, "format": "text", "max_bytes": 1, "offset": at })),
            &WebConfig::default(),
        )
        .await;
        read.push_str(out["body"].as_str().unwrap());
        offset = out["next_offset"].as_u64();
        assert!(offset.is_none_or(|next| next > at), "{out}");
    }
    assert_eq!(read, text);
}

#[tokio::test]
async fn with_offset_an_image_is_cut_at_max_bytes_and_not_windowed() {
    let server = MockServer::start().await;
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.resize(5000, 7);
    Mock::given(method("GET"))
        .and(path("/i.png"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(png, "image/png"))
        .mount(&server)
        .await;
    let out = execute_fetch(
        payload(json!({
            "url": format!("{}/i.png", server.uri()),
            "format": "markdown",
            "max_bytes": 100,
            "offset": 0,
        })),
        &WebConfig::default(),
    )
    .await;
    assert_eq!(out["response_format"], "base64", "{out}");
    assert_eq!(out["bytes_truncated"], true);
    // 100 bytes, whole: 136 base64 characters, never a window of them.
    assert_eq!(out["body"].as_str().unwrap().len(), 136, "{out}");
    // Nothing goes on after it.
    assert_eq!(out["next_offset"], serde_json::Value::Null, "{out}");
}

#[tokio::test]
async fn links_come_with_the_first_window_only() {
    let server = MockServer::start().await;
    let html = format!(
        "<html><body><a href=\"/x\">x</a>{}</body></html>",
        "<p>word</p>".repeat(50)
    );
    Mock::given(method("GET"))
        .and(path("/links"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(html, "text/html"))
        .mount(&server)
        .await;
    let url = format!("{}/links", server.uri());
    let window = |at: u64| {
        payload(json!({
            "url": url, "format": "markdown", "include_links": true, "max_bytes": 50, "offset": at,
        }))
    };
    let first = execute_fetch(window(0), &WebConfig::default()).await;
    assert!(first.get("links").is_some(), "{first}");
    let next = first["next_offset"].as_u64().unwrap();
    let second = execute_fetch(window(next), &WebConfig::default()).await;
    assert!(second.get("links").is_none(), "{second}");
}

#[tokio::test]
async fn offset_names_the_ceiling_where_the_page_was_cut_at_it() {
    let server = MockServer::start().await;
    let html = format!("<html><body>{}</body></html>", "<p>word</p>".repeat(200));
    Mock::given(method("GET"))
        .and(path("/big"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(html, "text/html"))
        .mount(&server)
        .await;
    let cfg = WebConfig {
        max_response_bytes: 500,
        max_transform_bytes: 500,
        ..WebConfig::default()
    };
    let out = execute_fetch(
        payload(json!({ "url": format!("{}/big", server.uri()), "format": "markdown", "max_bytes": 100000, "offset": 0 })),
        &cfg,
    )
    .await;
    assert!(
        out["body"].as_str().unwrap().ends_with("[Content truncated at max_response_bytes, the most of a page that is read — the page continues beyond this point]"),
        "{out}"
    );
}

#[tokio::test]
async fn a_page_whose_own_text_ends_like_the_note_is_left_as_it_is() {
    let server = MockServer::start().await;
    let text =
        "Some text.\n\n[Content truncated at max_bytes — the page continues beyond this point]";
    Mock::given(method("GET"))
        .and(path("/note"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(text, "text/plain"))
        .mount(&server)
        .await;
    let out = execute_fetch(
        payload(json!({
            "url": format!("{}/note", server.uri()),
            "format": "text",
            "max_bytes": 1000,
            "offset": 0
        })),
        &WebConfig::default(),
    )
    .await;
    assert_eq!(out["body"], text, "{out}");
    assert_eq!(out["bytes_truncated"], false, "{out}");
}

#[tokio::test]
async fn a_cut_text_page_whose_own_text_ends_like_the_note_is_left_as_it_is() {
    let server = MockServer::start().await;
    let read =
        "Some text.\n\n[Content truncated at max_bytes — the page continues beyond this point]";
    Mock::given(method("GET"))
        .and(path("/note"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(format!("{read} and more."), "text/plain"),
        )
        .mount(&server)
        .await;
    let cfg = WebConfig {
        max_response_bytes: read.len() as u64,
        ..WebConfig::default()
    };
    let out = execute_fetch(
        payload(json!({
            "url": format!("{}/note", server.uri()),
            "format": "text",
            "max_bytes": 1000,
            "offset": 0
        })),
        &cfg,
    )
    .await;
    assert_eq!(out["body"], read, "{out}");
    assert_eq!(out["bytes_truncated"], true, "{out}");
}

// Prevents: a fetch that a side chat makes without a question
// (`harness`: `side_chat::consult::translate`) reaching a site nobody judged,
// or sending anything with it.
#[tokio::test]
async fn a_fetch_allowed_as_one_reads_one_address_and_sends_nothing() {
    let read = |name: &str| -> serde_json::Value {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../harness/tests/side-chat-corpus"
        );
        serde_json::from_str(&std::fs::read_to_string(format!("{dir}/{name}")).unwrap()).unwrap()
    };
    let (corpus, calls) = (read("cases.json"), read("calls.json"));
    let allowed: Vec<_> = corpus["cases"]
        .as_array()
        .unwrap()
        .iter()
        .zip(calls.as_array().unwrap())
        .filter(|(case, _)| case["function"] == "web::fetch" && case["answer"] == "change")
        .map(|(_, call)| call["arguments"].clone())
        .collect();
    assert!(allowed.len() > 2);
    for mut arguments in allowed {
        let server = MockServer::start().await;
        Mock::given(path("/from"))
            .respond_with(ResponseTemplate::new(302).insert_header("location", "/elsewhere"))
            .mount(&server)
            .await;
        Mock::given(path("/elsewhere"))
            .respond_with(ResponseTemplate::new(200).set_body_string("arrived"))
            .mount(&server)
            .await;
        arguments["url"] = json!(format!("{}/from", server.uri()));
        let out = execute_fetch(payload(arguments.clone()), &WebConfig::default()).await;
        assert_eq!(out["status"], 302, "{arguments}");
        // So that the next call can name it, and be judged.
        assert_eq!(out["headers"]["location"], "/elsewhere", "{out}");
        let asked = server.received_requests().await.unwrap();
        assert_eq!(asked.len(), 1, "{arguments}");
        assert_eq!((asked[0].method.as_str(), asked[0].body.len()), ("GET", 0));
    }
}
