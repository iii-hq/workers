//! The ADE's iii Cloud routes against a fake cloud on this machine: the
//! device sign-in, the computers, and the page's socket relayed to a
//! computer's engine with the session as `Authorization: Bearer`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use ade::cloud::Cloud;
use ade::server::{AppState, router};
use axum::Json;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TOKEN: &str = "iiia_test_session";

async fn serve(app: axum::Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("127.0.0.1:{}", addr.port())
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

/// A cloud whose code is approved on the second poll, with one team, one
/// computer, and an engine that echoes frames only to the session's bearer.
async fn fake_cloud() -> String {
    let polls = Arc::new(AtomicUsize::new(0));
    let engine = axum::Router::new().route(
        "/_iii/ws",
        get(
            |headers: HeaderMap, ws: axum::extract::WebSocketUpgrade| async move {
                if bearer(&headers).as_deref() != Some(&format!("Bearer {TOKEN}")) {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                ws.on_upgrade(|mut socket| async move {
                    while let Some(Ok(msg)) = socket.next().await {
                        if let axum::extract::ws::Message::Text(t) = msg {
                            let _ = socket
                                .send(axum::extract::ws::Message::Text(format!("echo {t}").into()))
                                .await;
                        }
                    }
                })
                .into_response()
            },
        ),
    );
    let engine = engine.route(
        "/_iii/ws/ws/channels/{id}",
        get(
            |headers: HeaderMap,
             axum::extract::Path(id): axum::extract::Path<String>,
             axum::extract::RawQuery(query): axum::extract::RawQuery,
             ws: axum::extract::WebSocketUpgrade| async move {
                if bearer(&headers).as_deref() != Some(&format!("Bearer {TOKEN}")) {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                let said = format!("{id} {}", query.unwrap_or_default());
                ws.on_upgrade(move |mut socket| async move {
                    let _ = socket
                        .send(axum::extract::ws::Message::Text(said.into()))
                        .await;
                })
                .into_response()
            },
        ),
    );
    // The computer's console: what it serves is the computer's to choose.
    let engine = engine
        .route(
            "/ui/w/page.js",
            get(|| async { ([(CONTENT_TYPE, "text/javascript")], "export default 1") }),
        )
        .route(
            "/ui/w/page.html",
            get(|| async { ([(CONTENT_TYPE, "text/html")], "<h1>hi</h1>") }),
        )
        .route(
            "/ui-files/w/page.html",
            get(|| async { ([(CONTENT_TYPE, "text/html")], "<h1>hi</h1>") }),
        )
        .fallback(|| async {
            (
                StatusCode::NOT_FOUND,
                [(CONTENT_TYPE, "text/html")],
                "<h1>no such file</h1>",
            )
        });
    let engine_host = serve(engine).await;

    let api = axum::Router::new()
        .route(
            "/api/v1/auth/device",
            post(|Json(body): Json<Value>| async move {
                assert_eq!(body["platform"], "worker");
                Json(json!({
                    "device_code": "dc", "user_code": "ABCD-1234",
                    "verification_uri": "https://cloud.example/device",
                    "expires_in": 600, "interval": 1,
                }))
            }),
        )
        .route(
            "/api/v1/auth/device/token",
            post(move || {
                let polls = polls.clone();
                async move {
                    if polls.fetch_add(1, Ordering::SeqCst) == 0 {
                        return (
                            StatusCode::BAD_REQUEST,
                            Json(json!({ "code": "AUTHORIZATION_PENDING", "message": "Waiting." })),
                        )
                            .into_response();
                    }
                    Json(json!({
                        "token": TOKEN, "session_id": "s", "expires_at": "2027-01-01T00:00:00Z",
                        "user": { "id": "u", "email": "ada@example.com" },
                    }))
                    .into_response()
                }
            }),
        )
        .route(
            "/api/v1/me",
            get(|headers: HeaderMap| async move {
                if bearer(&headers).as_deref() != Some(&format!("Bearer {TOKEN}")) {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                Json(json!({
                    "user": { "id": "u", "email": "ada@example.com", "name": "Ada" },
                    "teams": [{ "id": "team1", "name": "Ada", "slug": "ada", "personal": true, "role": "owner" }],
                }))
                .into_response()
            }),
        )
        .route(
            "/api/v1/teams/team1/computers",
            get(move |headers: HeaderMap| async move {
                if bearer(&headers).is_none() {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                Json(json!({ "computers": [{
                    "id": "c1", "name": "dev", "state": "running",
                    "url": format!("http://{engine_host}"),
                    "engine_url": format!("ws://{engine_host}/_iii/ws"),
                }] }))
                .into_response()
            }),
        )
        .route(
            "/api/v1/teams/team1/computer-sizes",
            get(|headers: HeaderMap| async move {
                if bearer(&headers).is_none() {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                Json(json!({
                    "default_size": "small",
                    "sizes": [{ "size": "small", "name": "Small", "memory_gib": 2, "available": true }],
                }))
                .into_response()
            }),
        )
        .route(
            "/api/v1/teams/team1/projects/summary",
            get(
                |headers: HeaderMap, axum::extract::RawQuery(query): axum::extract::RawQuery| async move {
                    if bearer(&headers).as_deref() != Some(&format!("Bearer {TOKEN}")) {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    assert_eq!(query.as_deref(), Some("period=1h"));
                    Json(json!({ "projects": [{
                        "id": "p1", "name": "registry", "endpoint_slug": "registry",
                        "environments": [],
                    }] }))
                    .into_response()
                },
            ),
        )
        .route(
            "/api/v1/teams/busy/projects/summary",
            get(|| async { StatusCode::SERVICE_UNAVAILABLE }),
        )
        .route(
            "/api/v1/teams/team1/computers/c1",
            axum::routing::delete(|headers: HeaderMap| async move {
                if bearer(&headers).as_deref() != Some(&format!("Bearer {TOKEN}")) {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                // Every authenticated write needs one; without it the cloud answers 422.
                if !headers.contains_key("idempotency-key") {
                    return StatusCode::UNPROCESSABLE_ENTITY.into_response();
                }
                StatusCode::ACCEPTED.into_response()
            }),
        );
    serve(api).await
}

async fn ade(cloud_host: &str, file: std::path::PathBuf) -> String {
    let cloud = Cloud::new(&format!("http://{cloud_host}"), file, "test".into());
    let state =
        AppState::new(Arc::new("ws://127.0.0.1:1".into()), None, None, None).with_cloud(cloud);
    serve(router(state)).await
}

async fn page_get(client: &reqwest::Client, ade: &str, path: &str) -> (u16, Value) {
    let res = client
        .get(format!("http://{ade}{path}"))
        .header("x-iii-ade", "1")
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn sign_in_list_computers_and_relay_the_engine_socket_with_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = fake_cloud().await;
    let ade = ade(&cloud, dir.path().join("cloud-session.json")).await;
    let http = reqwest::Client::new();

    // A cross-origin page, or one without the caller header, is refused.
    let refused = http
        .post(format!("http://{ade}/cloud/sign-in"))
        .header("origin", "https://evil.example")
        .header("x-iii-ade", "1")
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 403);
    let (status, _) = (
        http.get(format!("http://{ade}/cloud/session"))
            .send()
            .await
            .unwrap()
            .status(),
        (),
    );
    assert_eq!(status, 403);

    let started: Value = http
        .post(format!("http://{ade}/cloud/sign-in"))
        .header("x-iii-ade", "1")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(started["signed_in"], false);
    assert_eq!(started["pending"]["user_code"], "ABCD-1234");
    assert!(
        started.to_string().find("dc").is_none(),
        "the device code stays here"
    );

    let mut session = Value::Null;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        session = page_get(&http, &ade, "/cloud/session").await.1;
        if session["signed_in"] == true {
            break;
        }
    }
    assert_eq!(session["signed_in"], true, "{session}");
    assert_eq!(session["team_id"], "team1");
    // Where the page's links to a project go.
    assert_eq!(session["cloud_url"], format!("http://{cloud}"));
    assert_eq!(session["user"]["name"], "Ada");
    assert!(
        !session.to_string().contains(TOKEN),
        "the token never reaches the page"
    );
    let kept = std::fs::read_to_string(dir.path().join("cloud-session.json")).unwrap();
    assert!(kept.contains(TOKEN));

    let (status, list) = page_get(&http, &ade, "/cloud/teams/team1/computers").await;
    assert_eq!(status, 200);
    assert_eq!(list["computers"][0]["id"], "c1");
    let (status, sizes) = page_get(&http, &ade, "/cloud/teams/team1/computer-sizes").await;
    assert_eq!(status, 200);
    assert_eq!(sizes["sizes"][0]["memory_gib"], 2);
    let (status, _) = page_get(&http, &ade, "/cloud/teams/..%2Fme/computers").await;
    assert_eq!(status, 400);
    let (status, list) = page_get(&http, &ade, "/cloud/teams/team1/projects").await;
    assert_eq!(status, 200);
    assert_eq!(list["projects"][0]["name"], "registry");
    let (status, _) = page_get(&http, &ade, "/cloud/teams/..%2Fme/projects").await;
    assert_eq!(status, 400);
    let (status, busy) = page_get(&http, &ade, "/cloud/teams/busy/projects").await;
    assert_eq!(status, 503);
    let said = busy["message"].as_str().unwrap();
    assert!(
        said.contains("projects") && !said.contains("computers"),
        "{said}"
    );

    let mut req = format!("ws://{ade}/cloud/teams/team1/computers/c1/ws")
        .into_client_request()
        .unwrap();
    req.headers_mut()
        .insert("origin", format!("http://{ade}").parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    socket.send(Message::Text("hello".into())).await.unwrap();
    let answer = tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(answer.into_text().unwrap().as_str(), "echo hello");

    // A stream socket beside it reaches the computer's channel, with the session.
    let mut req =
        format!("ws://{ade}/cloud/teams/team1/computers/c1/ws/ws/channels/ch1?key=k1&dir=read")
            .into_client_request()
            .unwrap();
    req.headers_mut()
        .insert("origin", format!("http://{ade}").parse().unwrap());
    let (mut channel, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let said = tokio::time::timeout(Duration::from_secs(5), channel.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(said.into_text().unwrap().as_str(), "ch1 key=k1&dir=read");

    let deleted = http
        .delete(format!("http://{ade}/cloud/teams/team1/computers/c1"))
        .header("x-iii-ade", "1")
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 200);
    assert_eq!(deleted.json::<Value>().await.unwrap()["deleted"], true);
    let refused = http
        .delete(format!("http://{ade}/cloud/teams/team1/computers/c1"))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 403, "a delete needs the caller header");

    let out: Value = http
        .post(format!("http://{ade}/cloud/sign-out"))
        .header("x-iii-ade", "1")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(out["signed_in"], false);
    assert!(!dir.path().join("cloud-session.json").exists());
    let (status, _) = page_get(&http, &ade, "/cloud/teams/team1/computers").await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn a_computers_console_files_are_never_a_page_of_this_console() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cloud-session.json");
    std::fs::write(&file, json!({ "token": TOKEN }).to_string()).unwrap();
    let ade = ade(&fake_cloud().await, file).await;
    let http = reqwest::Client::new();
    // Listing them is how the ADE learns where the computer's console is.
    let (status, _) = page_get(&http, &ade, "/cloud/teams/team1/computers").await;
    assert_eq!(status, 200);
    let read = |path: &str, mode: Option<&str>| {
        let mut req = http.get(format!(
            "http://{ade}/cloud/teams/team1/computers/c1/console/{path}"
        ));
        if let Some(mode) = mode {
            req = req.header("sec-fetch-mode", mode);
        }
        async move { req.send().await.unwrap() }
    };
    let policy = |res: &reqwest::Response| {
        let sent: Vec<_> = res
            .headers()
            .get_all("content-security-policy")
            .iter()
            .map(|v| v.to_str().unwrap().to_string())
            .collect();
        assert_eq!(sent.len(), 1, "{sent:?}");
        sent[0].clone()
    };

    // Opened as a page or in a frame: refused, whatever the file is.
    for path in ["ui/w/page.html", "ui/w/page.js"] {
        let res = read(path, Some("navigate")).await;
        assert_eq!(res.status(), 403, "{path}");
        assert_ne!(res.text().await.unwrap(), "<h1>hi</h1>");
    }

    // A browser that doesn't say what it opens gets a page with no scripts
    // and an origin of its own, on every status the computer answers with.
    for (path, status) in [("ui/w/page.html", 200), ("ui/w/gone.html", 404)] {
        let res = read(path, None).await;
        assert_eq!(res.status(), status, "{path}");
        assert_eq!(
            policy(&res),
            "default-src 'none'; sandbox; frame-ancestors 'none'"
        );
    }

    // A worker page's module still arrives as the computer sent it.
    let res = read("ui/w/page.js", Some("cors")).await;
    assert_eq!(res.status(), 200);
    assert_eq!(res.headers()["content-type"], "text/javascript");
    assert_eq!(res.text().await.unwrap(), "export default 1");

    // Files made to be framed are the home engine's alone, however the path
    // to them is spelled.
    for path in [
        "ui-files/w/page.html",
        "ui/%252e%252e/ui-files/w/page.html",
        "ui/..%5Cui-files/w/page.html",
    ] {
        let res = read(path, None).await;
        assert_eq!(res.status(), 404, "{path}");
        assert_eq!(res.text().await.unwrap(), "not found", "{path}");
    }
}
