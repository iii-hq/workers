//! `GET /ui-files/:worker/*path` — documents and assets a worker serves for
//! its own iframes (the stories worker's built story pages and their
//! chunks). The ADE worker pulls the bytes through `<worker>::ui-file { path }`
//! → `{ content_base64 | content, content_type, cache? }` and answers with
//! them. The route exists so an injected page can embed a worker-served
//! document without the worker opening a port: every request goes over the
//! engine, and the document may only be framed by the console itself. A list
//! of allowed workers counts here as for the pages.

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use iii_sdk::{CallRequest, CallRequestWithMetadata};
use serde_json::{Value, json};

use crate::registrant;
use crate::server::AppState;

const FETCH_TIMEOUT_MS: u64 = 15_000;
/// Story bundles include the project's React and CSS; 32 MiB leaves room
/// for an unminified chunk graph while bounding ADE worker memory.
const MAX_BYTES: usize = 32 * 1024 * 1024;

pub fn valid_worker(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

pub fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1024
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && !segment.contains('\\')
                && !segment.chars().any(char::is_control)
        })
}

/// `content_base64` wins; `content` is taken as UTF-8 text.
pub fn decode_content(response: &Value) -> Option<Vec<u8>> {
    if let Some(encoded) = response.get("content_base64").and_then(Value::as_str) {
        return base64::engine::general_purpose::STANDARD
            .decode(encoded.trim())
            .ok();
    }
    response
        .get("content")
        .and_then(Value::as_str)
        .map(|text| text.as_bytes().to_vec())
}

pub async fn ui_file_handler(
    State(state): State<AppState>,
    Path((worker, path)): Path<(String, String)>,
) -> Response {
    let Some(iii) = &state.iii else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    if !valid_worker(&worker) || !valid_path(&path) {
        return (StatusCode::BAD_REQUEST, "bad worker or path").into_response();
    }
    let function_id = format!("{worker}::ui-file");
    let mut request = CallRequestWithMetadata::from(CallRequest {
        function_id: function_id.clone(),
        payload: json!({ "path": path }),
        action: None,
        timeout_ms: Some(FETCH_TIMEOUT_MS),
    });
    if let Some(allowed) = &state.allowed_workers {
        let whose = registrant::of_function(iii, &function_id).await;
        match whose.and_then(|(owner, at)| allowed.admit(&owner, &worker).map(|()| at)) {
            // The worker that was asked about, not one of its name elsewhere.
            Ok(namespace) => request = request.namespace(namespace),
            Err(reason) => {
                tracing::warn!(function_id, %reason, "ui file not loaded");
                return (StatusCode::FORBIDDEN, "not an allowed worker's file").into_response();
            }
        }
    }
    let response = match iii.call(request).await {
        Ok(value) => value,
        Err(error) => {
            tracing::debug!(function_id, error = %error, "ui-file fetch failed");
            return (StatusCode::NOT_FOUND, "no such file").into_response();
        }
    };
    let Some(bytes) = decode_content(&response) else {
        return (StatusCode::BAD_GATEWAY, "worker returned no content").into_response();
    };
    if bytes.len() > MAX_BYTES {
        return (StatusCode::PAYLOAD_TOO_LARGE, "file too large").into_response();
    }
    let content_type = response
        .get("content_type")
        .and_then(Value::as_str)
        .and_then(|value| HeaderValue::from_str(value).ok())
        .unwrap_or_else(|| HeaderValue::from_static("application/octet-stream"));
    let cache = if response.get("cache").and_then(Value::as_str) == Some("immutable") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    file_response(bytes, content_type, cache)
}

/// Every worker file is answered here. `sandbox` without `allow-same-origin`
/// gives a page an origin of its own, framed or opened by itself, whatever its
/// type: it has no storage and no cookies, and the console's sockets refuse it.
fn file_response(bytes: Vec<u8>, content_type: HeaderValue, cache: &'static str) -> Response {
    let page_part = content_type.to_str().is_ok_and(is_page_part);
    let mut response = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, cache)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        // The ADE worker's defaults deny framing everywhere; these documents
        // exist to be framed by the console's own injected pages.
        .header(header::X_FRAME_OPTIONS, "SAMEORIGIN")
        .header(
            header::CONTENT_SECURITY_POLICY,
            "sandbox allow-scripts; object-src 'none'; frame-ancestors 'self'",
        );
    if page_part {
        // Scripts and fonts are asked for with CORS; pictures are not, and
        // need the server's `same-origin` default lifted.
        response = response
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "null")
            .header("cross-origin-resource-policy", "cross-origin");
    }
    response
        .body(Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Whether a worker's page may load this file as a part of itself. The page's
/// origin is `null`, which any site can have too, so only these types are
/// readable from it: the HTML that lists the parts' hashed names is not.
fn is_page_part(content_type: &str) -> bool {
    let essence = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    matches!(
        essence.as_str(),
        "text/javascript" | "application/javascript" | "text/css" | "application/wasm"
    ) || ["image/", "font/", "audio/", "video/"]
        .iter()
        .any(|kind| essence.starts_with(kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_and_path_validation() {
        assert!(valid_worker("stories"));
        assert!(valid_worker("my-worker_2"));
        assert!(!valid_worker("Stories"));
        assert!(!valid_worker("a/b"));
        assert!(!valid_worker(""));
        assert!(valid_path("ws/worktree/app/node_modules/.stories/x.html"));
        assert!(valid_path("ws/abc/assets/chunk-B1.js"));
        assert!(!valid_path("ws/../x"));
        assert!(!valid_path("ws//x"));
        assert!(!valid_path(""));
        assert!(!valid_path("a\\b"));
    }

    #[test]
    fn content_decoding_prefers_base64() {
        assert_eq!(
            decode_content(&json!({ "content_base64": "aGk=", "content": "no" })).unwrap(),
            b"hi"
        );
        assert_eq!(
            decode_content(&json!({ "content": "text" })).unwrap(),
            b"text"
        );
        assert!(decode_content(&json!({ "content_base64": "%%%" })).is_none());
        assert!(decode_content(&json!({})).is_none());
    }

    /// Whatever its type, a file is no page of the console. Only the parts a
    /// page loads may be read from the origin such a page has.
    #[test]
    fn every_file_gets_an_origin_of_its_own() {
        const KEPT: &str = "public, max-age=31536000, immutable";
        for (content_type, cache, page_part) in [
            ("text/html; charset=utf-8", "no-cache", false),
            ("application/xhtml+xml", "no-cache", false),
            ("application/json; charset=utf-8", "no-cache", false),
            ("text/plain; charset=utf-8", "no-cache", false),
            ("application/octet-stream", KEPT, false),
            ("Text/JavaScript; charset=utf-8", KEPT, true),
            ("application/javascript", KEPT, true),
            ("text/css; charset=utf-8", KEPT, true),
            ("application/wasm", KEPT, true),
            ("image/svg+xml", KEPT, true),
            ("font/woff2", KEPT, true),
            ("audio/mpeg", KEPT, true),
            ("video/mp4", KEPT, true),
        ] {
            let response =
                file_response(b"x".to_vec(), HeaderValue::from_static(content_type), cache);
            assert_eq!(response.status(), StatusCode::OK, "{content_type}");
            let sent = |name: &str| {
                let value = response.headers().get(name);
                value.map(|value| value.to_str().unwrap())
            };
            assert_eq!(sent("content-type"), Some(content_type));
            assert_eq!(sent("cache-control"), Some(cache), "{content_type}");
            assert_eq!(
                sent("content-security-policy"),
                Some("sandbox allow-scripts; object-src 'none'; frame-ancestors 'self'"),
                "{content_type}"
            );
            assert_eq!(
                sent("x-frame-options"),
                Some("SAMEORIGIN"),
                "{content_type}"
            );
            assert_eq!(
                sent("x-content-type-options"),
                Some("nosniff"),
                "{content_type}"
            );
            // Without a value of its own, the server's default is `same-origin`.
            assert_eq!(
                (
                    sent("access-control-allow-origin"),
                    sent("cross-origin-resource-policy"),
                ),
                if page_part {
                    (Some("null"), Some("cross-origin"))
                } else {
                    (None, None)
                },
                "{content_type}"
            );
        }
    }

    #[tokio::test]
    async fn route_is_absent_without_an_engine_client() {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt;
        let state = AppState::new(std::sync::Arc::new("ws://x".to_string()), None, None, None);
        let app = crate::server::router(state);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/ui-files/stories/ws/worktree/x.html")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    /// `/ui-files/{worker}/{*path}` builds and routes under axum 0.8: both
    /// captures reach the handler, whose validation answers 400 (the router
    /// fallback would answer 404). Rejected before any engine call.
    #[tokio::test]
    async fn route_captures_worker_and_wildcard_path() {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt;
        let iii = std::sync::Arc::new(iii_sdk::register_worker(
            "ws://127.0.0.1:1",
            iii_sdk::InitOptions::default(),
        ));
        let state = AppState::new(
            std::sync::Arc::new("ws://127.0.0.1:1".to_string()),
            None,
            None,
            Some(iii),
        );
        for uri in [
            "/ui-files/Stories/ws/x.html",
            "/ui-files/stories/ws/../x.html",
        ] {
            let response = crate::server::router(state.clone())
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{uri}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            assert_eq!(&body[..], b"bad worker or path", "{uri}");
        }
    }
}
