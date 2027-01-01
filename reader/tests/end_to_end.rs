//! `web::fetch` with this worker behind it, and the real `web`, `pdf` and `document` on an engine. Only the site is
//! made up. `support/live.rs` says what it needs.
mod support;

use iii_sdk::IIIClient;
use serde_json::{Value, json};
use support::live::{Live, call};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const PDF_FILE: &[u8] = include_bytes!("../../pdf/tests/fixtures/text-two-page.pdf");
const WORD_FILE: &[u8] = include_bytes!("../../document/tests/fixtures/sample.docx");

async fn serve(site: &MockServer, at: &str, reply: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path(at))
        .respond_with(reply)
        .mount(site)
        .await;
}

fn file(content_type: &str, bytes: &[u8]) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(bytes, content_type)
}

/// What the site was asked at this path.
async fn requests(site: &MockServer, at: &str) -> Vec<Request> {
    let mut all = site.received_requests().await.unwrap();
    all.retain(|request| request.url.path() == at);
    all
}

/// `web::fetch`, as an agent calls it.
async fn read(iii: &IIIClient, site: &MockServer, at: &str, more: Value) -> Value {
    let mut request = json!({ "url": format!("{}{at}", site.uri()), "format": "markdown" });
    let fields = request.as_object_mut().unwrap();
    fields.extend(more.as_object().unwrap().clone());
    call(iii, "web::fetch", request).await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn web_fetch_reads_files_through_the_reader_and_pages_by_itself() {
    let Some(mut live) = Live::start().await else {
        return;
    };
    let site = MockServer::start().await;
    let page = format!("<h1>An article</h1><p>{}</p>", "Plain words. ".repeat(60));
    serve(&site, "/report", file("application/pdf", PDF_FILE)).await;
    let word = file("application/octet-stream", WORD_FILE);
    serve(&site, "/moved.docx", word).await;
    let moved = ResponseTemplate::new(302).insert_header("location", "/moved.docx");
    serve(&site, "/old.docx", moved).await;
    serve(&site, "/page", file("text/html", page.as_bytes())).await;
    serve(&site, "/table", file("text/csv", b"a,b\n1,2\n")).await;

    live.write("web.yaml", "page_reader: reader\nallow_loopback: true\n");
    live.worker("web", &["--config", "web.yaml"]);
    live.worker("pdf", &[]);
    live.worker("document", &[]);
    live.run(env!("CARGO_BIN_EXE_reader").as_ref(), &[]);
    let iii = live.client("test");
    let all_readable = |status: &Value| {
        let kinds = status["kinds"].as_array().unwrap();
        kinds.len() == 2 && kinds.iter().all(|kind| kind["readable"] == true)
    };
    live.until(&iii, "reader::status", all_readable).await;
    live.until(&iii, "web::fetch", |answer| answer["ok"] == false)
        .await;

    // A PDF, whole and window by window. The site is asked once: no request of the reader comes back to it.
    let whole = read(&iii, &site, "/report", json!({})).await;
    assert_eq!(whole["page_reader"], true, "{whole}");
    assert_eq!(whole["reader"]["kind"], "pdf");
    let text = whole["body"].as_str().unwrap();
    assert!(text.len() > 40, "{whole}");
    let (mut joined, mut offset) = (String::new(), Some(0));
    while let Some(at) = offset {
        let window = json!({ "offset": at, "max_bytes": 20 });
        let window = read(&iii, &site, "/report", window).await;
        assert_eq!(window["page_reader"], true, "{window}");
        joined.push_str(window["body"].as_str().unwrap());
        offset = window["next_offset"].as_u64();
    }
    assert_eq!(joined, text);
    assert_eq!(requests(&site, "/report").await.len(), 1);

    // An office file behind a redirect.
    let word = read(&iii, &site, "/old.docx", json!({})).await;
    assert_eq!(word["reader"]["kind"], "document", "{word}");
    assert_eq!(word["final_url"], format!("{}/moved.docx", site.uri()));

    // What web reads itself: the reader looks at it once, and the site sees the same headers from both.
    let page = read(&iii, &site, "/page", json!({})).await;
    assert!(page["body"].as_str().unwrap().contains("An article"));
    let table = read(&iii, &site, "/table", json!({})).await;
    assert!(table["body"].as_str().unwrap().contains("1,2"));
    for answer in [page, table] {
        assert!(answer.get("page_reader").is_none(), "{answer}");
        assert!(answer.get("reader_error").is_none(), "{answer}");
    }
    let asked = requests(&site, "/page").await;
    assert_eq!(asked.len(), 2);
    for name in ["user-agent", "accept", "accept-language"] {
        let [readers, webs] = [0, 1].map(|at| asked[at].headers.get(name));
        assert!(
            webs.is_some() && readers == webs,
            "{name}: {readers:?}, {webs:?}"
        );
    }

    // A failure stands beside web's own answer.
    let gone = read(&iii, &site, "/gone", json!({})).await;
    assert_eq!(gone["status"], 404, "{gone}");
    assert_eq!(gone["reader_error"]["error"], "not_found");
}
