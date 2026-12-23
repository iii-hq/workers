//! `slack::files::download` against local stand-ins: the token goes only to the
//! file host of the API root in use (for a loopback stand-in, its own origin),
//! a redirect within it keeps the token, one over http or to a foreign host is
//! refused, and the size limit holds. A redirect to another https Slack host
//! (followed without the token) cannot be served by a loopback stand-in; its
//! rule and the stripped header are tested in `src/functions/download.rs`.

mod support;

use std::sync::{Arc, Mutex};

use base64::Engine;
use serde_json::json;

use slack::WorkerConfig;
use slack::functions::download::{DownloadReq, download};
use support::standin::{self, Request, Response, deps};

const CONTENT: &[u8] = b"hello from a slack file";

/// Where the stand-in's `files.info` says the file lives (a path on its own
/// origin, or an absolute URL), and where `/files/away` redirects to.
#[derive(Clone, Default)]
struct Plan {
    target: Arc<Mutex<String>>,
    away: Arc<Mutex<String>>,
}

impl Plan {
    fn new(target: &str) -> Self {
        let plan = Self::default();
        *plan.target.lock().unwrap() = target.into();
        plan
    }
}

const FORM: &str = "application/x-www-form-urlencoded";

/// A Slack stand-in: `files.info` (which, like Slack, reads only form-encoded
/// arguments and answers `missing_argument` otherwise) reports `size` and
/// points at the plan's target; `/files/a.txt` serves the content;
/// `/files/hop` redirects to it; `/files/away` redirects to the plan's other
/// URL; `/files/big` is 4 KiB; `/files/page.html` is an HTML file;
/// `/files/expired` redirects to `/signin`, an HTML sign-in page.
async fn fake_slack(plan: Plan, size: u64) -> standin::StandIn {
    fake_slack_with(plan, size, "text/plain").await
}

async fn fake_slack_with(plan: Plan, size: u64, mimetype: &'static str) -> standin::StandIn {
    standin::start(move |r: &Request| {
        let origin = format!("http://{}", r.header("host").unwrap_or_default());
        let html = |body: &[u8]| Response {
            status: 200,
            headers: vec![("content-type".into(), "text/html; charset=utf-8".into())],
            body: body.to_vec(),
        };
        match r.path.as_str() {
            "/api/files.info"
                if r.header("content-type") != Some(FORM) || r.form()["file"] != "F1" =>
            {
                Response::json(json!({ "ok": false, "error": "missing_argument" }))
            }
            "/api/files.info" => {
                let t = plan.target.lock().unwrap().clone();
                let url = if t.starts_with("http") {
                    t
                } else {
                    format!("{origin}{t}")
                };
                Response::json(json!({ "ok": true, "file": {
                    "id": "F1", "name": "a.txt", "mimetype": mimetype,
                    "size": size, "url_private_download": url
                }}))
            }
            "/files/page.html" => html(b"<html>a real page</html>"),
            // Slack's sign-in page served at the file's own path, no redirect.
            "/files/page-denied.html" => html(b"<html>sign in to Slack to continue</html>"),
            "/files/expired" => Response::redirect("/signin?redir=%2Ffiles%2Fpage.html"),
            path if path.starts_with("/signin") => html(b"<html>sign in to Slack</html>"),
            "/files/a.txt" => Response::bytes(CONTENT.to_vec()),
            "/files/hop" => Response::redirect("/files/a.txt"),
            "/files/away" => Response::redirect(&plan.away.lock().unwrap()),
            "/files/big" => Response::bytes(vec![b'x'; 4096]),
            "/files/big-unannounced" => {
                let mut r = Response::bytes(vec![b'x'; 4096]);
                r.headers
                    .push(("transfer-encoding".into(), "chunked".into()));
                r
            }
            _ => Response {
                status: 404,
                headers: vec![],
                body: vec![],
            },
        }
    })
    .await
}

async fn foreign() -> standin::StandIn {
    standin::start(|_| Response::bytes(b"elsewhere".to_vec())).await
}

fn cfg(api: &standin::StandIn) -> WorkerConfig {
    WorkerConfig {
        bot_token: "xoxb-bot".into(),
        api_base_url: format!("{}/api", api.origin),
        ..WorkerConfig::default()
    }
}

fn req(max_bytes: Option<u64>) -> DownloadReq {
    serde_json::from_value(json!({ "file": "F1", "max_bytes": max_bytes })).unwrap()
}

fn sent(s: &standin::StandIn) -> Vec<(String, Option<String>)> {
    s.requests()
        .iter()
        .map(|r| (r.path.clone(), r.header("authorization").map(str::to_owned)))
        .collect()
}

#[tokio::test]
async fn a_file_on_the_slack_origin_downloads_with_the_token() {
    let api = fake_slack(Plan::new("/files/a.txt"), CONTENT.len() as u64).await;
    let d = deps(cfg(&api), Arc::default());
    let out = download(&d, req(None)).await.unwrap();
    assert_eq!(out.name, "a.txt");
    assert_eq!(out.mimetype.as_deref(), Some("text/plain"));
    assert_eq!(out.size, CONTENT.len() as u64);
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(out.content_base64)
            .unwrap(),
        CONTENT
    );
    let bot = Some("Bearer xoxb-bot".to_string());
    assert_eq!(
        sent(&api),
        [
            ("/api/files.info".to_string(), bot.clone()),
            ("/files/a.txt".to_string(), bot)
        ]
    );
}

#[tokio::test]
async fn files_info_gets_its_file_form_encoded() {
    let api = fake_slack(Plan::new("/files/a.txt"), CONTENT.len() as u64).await;
    let d = deps(cfg(&api), Arc::default());
    download(&d, req(None)).await.unwrap();
    let info = &api.requests()[0];
    assert_eq!(info.path, "/api/files.info");
    assert_eq!(info.header("content-type"), Some(FORM));
    assert_eq!(info.form(), json!({ "file": "F1" }));
}

#[tokio::test]
async fn an_html_file_downloads_but_the_sign_in_page_does_not() {
    let html = "text/html";
    let api = fake_slack_with(Plan::new("/files/page.html"), 24, html).await;
    let d = deps(cfg(&api), Arc::default());
    let out = download(&d, req(None)).await.unwrap();
    assert_eq!(out.mimetype.as_deref(), Some("text/html"));

    // An expired token: Slack redirects off the file to its sign-in page. The
    // file's own mimetype being HTML does not let the page through.
    let api = fake_slack_with(Plan::new("/files/expired"), 24, html).await;
    let d = deps(cfg(&api), Arc::default());
    let error = download(&d, req(None)).await.unwrap_err().to_string();
    assert!(error.contains("sign-in page"), "{error}");
}

#[tokio::test]
async fn a_sign_in_page_at_the_files_own_path_is_caught_by_its_size() {
    // files.info says the HTML file is 24 bytes; the same path answers with a
    // sign-in page of another length.
    let api = fake_slack_with(Plan::new("/files/page-denied.html"), 24, "text/html").await;
    let d = deps(cfg(&api), Arc::default());
    let error = download(&d, req(None)).await.unwrap_err().to_string();
    assert!(
        error.contains("the download is not the file (got 41 bytes, expected 24)"),
        "{error}"
    );

    // The real HTML file of the stated size is returned.
    let api = fake_slack_with(Plan::new("/files/page.html"), 24, "text/html").await;
    let d = deps(cfg(&api), Arc::default());
    let out = download(&d, req(None)).await.unwrap();
    assert_eq!(out.size, 24);
}

#[tokio::test]
async fn a_file_on_another_host_is_refused_and_gets_no_token() {
    let other = foreign().await;
    let api = fake_slack(Plan::new(&format!("{}/x.txt", other.origin)), 9).await;
    let d = deps(cfg(&api), Arc::default());
    let error = download(&d, req(None)).await.unwrap_err().to_string();
    assert!(error.contains("refusing to send the token"), "{error}");
    assert!(!error.contains("xoxb"), "{error}");
    assert!(
        other.requests().is_empty(),
        "nothing reached the other host"
    );
}

#[tokio::test]
async fn a_redirect_within_the_origin_is_followed_with_the_token() {
    let api = fake_slack(Plan::new("/files/hop"), CONTENT.len() as u64).await;
    let d = deps(cfg(&api), Arc::default());
    let out = download(&d, req(None)).await.unwrap();
    assert_eq!(out.size, CONTENT.len() as u64);
    let bot = Some("Bearer xoxb-bot".to_string());
    assert_eq!(
        sent(&api),
        [
            ("/api/files.info".to_string(), bot.clone()),
            ("/files/hop".to_string(), bot.clone()),
            ("/files/a.txt".to_string(), bot)
        ]
    );
}

#[tokio::test]
async fn a_redirect_over_http_or_to_a_foreign_host_is_refused() {
    let other = foreign().await;
    for away in [
        // Plain http to another origin (here a second loopback port).
        format!("{}/stolen", other.origin),
        // https, but not a Slack host.
        "https://collector.example/stolen".to_string(),
        // A Slack host, but over http.
        "http://files-origin.slack.com/x".to_string(),
    ] {
        let plan = Plan::new("/files/away");
        *plan.away.lock().unwrap() = away.clone();
        let api = fake_slack(plan, CONTENT.len() as u64).await;
        let d = deps(cfg(&api), Arc::default());
        let error = download(&d, req(None)).await.unwrap_err().to_string();
        assert!(error.contains("refusing a redirect to"), "{away}: {error}");
        assert!(!error.contains("xoxb"), "{error}");
        let paths: Vec<_> = sent(&api).into_iter().map(|(p, _)| p).collect();
        assert_eq!(paths, ["/api/files.info", "/files/away"], "{away}");
    }
    assert!(other.requests().is_empty(), "no redirect was followed");
}

#[tokio::test]
async fn a_file_above_the_limit_is_refused() {
    // files.info says it is too big: no GET at all.
    let api = fake_slack(Plan::new("/files/big"), 4096).await;
    let d = deps(cfg(&api), Arc::default());
    let error = download(&d, req(Some(1024))).await.unwrap_err().to_string();
    assert!(error.contains("above the 1024-byte limit"), "{error}");
    assert_eq!(api.requests().len(), 1);

    // files.info understates it: the body's length stops it.
    let api = fake_slack(Plan::new("/files/big"), 10).await;
    let d = deps(cfg(&api), Arc::default());
    let error = download(&d, req(Some(1024))).await.unwrap_err().to_string();
    assert!(error.contains("1024-byte limit"), "{error}");

    // No length announced either: reading stops at the limit.
    let api = fake_slack(Plan::new("/files/big-unannounced"), 10).await;
    let d = deps(cfg(&api), Arc::default());
    let error = download(&d, req(Some(1024))).await.unwrap_err().to_string();
    assert!(
        error.ends_with("files.download: file is above the 1024-byte limit"),
        "{error}"
    );

    // A request cannot raise the setting.
    let api = fake_slack(Plan::new("/files/big"), 4096).await;
    let d = deps(
        WorkerConfig {
            max_download_bytes: 100,
            ..cfg(&api)
        },
        Arc::default(),
    );
    let error = download(&d, req(Some(1 << 30)))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("above the 100-byte limit"), "{error}");
}
