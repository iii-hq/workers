//! `slack::files::upload` resolves its credentials once: a configuration change
//! while the bytes upload does not send the completion to another workspace or
//! with another token.

mod support;

use std::sync::{Arc, Mutex};

use serde_json::json;

use slack::WorkerConfig;
use slack::configuration::ConfigCell;
use slack::functions::files::{UploadReq, upload};
use support::standin::{self, Request, Response, deps};

#[tokio::test]
async fn a_config_change_mid_upload_does_not_split_it() {
    // Filled in once the second stand-in and the deps exist.
    let swap: Arc<Mutex<Option<(ConfigCell, WorkerConfig)>>> = Arc::default();
    let first = standin::start({
        let swap = swap.clone();
        move |r: &Request| {
            let origin = format!("http://{}", r.header("host").unwrap_or_default());
            match r.path.as_str() {
                "/api/files.getUploadURLExternal" => Response::json(json!({
                    "ok": true, "upload_url": format!("{origin}/upload"), "file_id": "F1"
                })),
                "/upload" => {
                    // The configuration changes while the bytes upload.
                    if let Some((cell, next)) = swap.lock().unwrap().take() {
                        *cell.try_write().expect("nobody holds the config") = Arc::new(next);
                    }
                    Response::bytes(b"OK".to_vec())
                }
                _ => Response::json(json!({ "ok": true })),
            }
        }
    })
    .await;
    let second = standin::start(|_| Response::json(json!({ "ok": true }))).await;
    let d = deps(
        WorkerConfig {
            bot_token: "xoxb-old".into(),
            api_base_url: format!("{}/api", first.origin),
            ..WorkerConfig::default()
        },
        Arc::default(),
    );
    *swap.lock().unwrap() = Some((
        d.config.clone(),
        WorkerConfig {
            bot_token: "xoxb-new".into(),
            api_base_url: format!("{}/api", second.origin),
            ..WorkerConfig::default()
        },
    ));

    let req: UploadReq =
        serde_json::from_value(json!({ "filename": "a.txt", "content": "hello" })).unwrap();
    let out = upload(&d, req).await.unwrap();
    assert_eq!(out.file_id, "F1");

    let seen: Vec<_> = first
        .requests()
        .iter()
        .map(|r| (r.path.clone(), r.header("authorization").map(str::to_owned)))
        .collect();
    let old = Some("Bearer xoxb-old".to_string());
    assert_eq!(
        seen,
        [
            ("/api/files.getUploadURLExternal".to_string(), old.clone()),
            ("/upload".to_string(), None),
            ("/api/files.completeUploadExternal".to_string(), old),
        ]
    );
    assert!(
        second.requests().is_empty(),
        "nothing went to the new workspace"
    );
    assert_eq!(d.config.read().await.bot_token, "xoxb-new");
}
