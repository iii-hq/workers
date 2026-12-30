//! `slack::files::*`. Upload uses the current 3-step external flow
//! (`files.upload` was sunset 2025-11-12).

use std::sync::Arc;

use base64::Engine;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::clients::slack;
use crate::deps::Deps;
use crate::slack_method;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct InfoReq {
    pub file: String,
}

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
pub struct ListReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(flatten, default)]
    pub extra: Map<String, Value>,
}

slack_method!(
    info,
    "slack::files::info",
    "files.info",
    "Get metadata for a file.",
    InfoReq,
    needs_human: false
);
slack_method!(
    list,
    "slack::files::list",
    "files.list",
    "List files visible to the bot.",
    ListReq,
    needs_human: false
);

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UploadReq {
    pub filename: String,
    /// UTF-8 text content. Provide this OR `content_base64`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// Base64-encoded binary content. Provide this OR `content`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_base64: Option<String>,
    /// Channel id to share the file into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_ts: Option<String>,
    /// Upload with the configured user token (`xoxp-`), as that person, instead
    /// of the bot. Default false; with no `bot_token` the user token is used.
    #[serde(default)]
    pub use_user_token: bool,
    /// The configured Slack workspace to upload to (a name from `workspaces`, or
    /// `default`). Absent means the default workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct UploadResponse {
    pub ok: bool,
    pub file_id: String,
}

pub async fn upload(deps: &Deps, req: UploadReq) -> Result<UploadResponse, Error> {
    let bytes: Vec<u8> = match (req.content, req.content_base64) {
        (Some(text), None) => text.into_bytes(),
        (None, Some(b64)) => base64::engine::general_purpose::STANDARD
            .decode(b64.as_bytes())
            .map_err(|e| Error::Handler(format!("files.upload: invalid content_base64: {e}")))?,
        (Some(_), Some(_)) => {
            return Err(Error::Handler(
                "files.upload: provide content OR content_base64, not both".into(),
            ));
        }
        (None, None) => {
            return Err(Error::Handler(
                "files.upload: content or content_base64 is required".into(),
            ));
        }
    };

    // The token and API root are resolved once, so the reservation and the
    // completion go to the same workspace even if the configuration changes
    // while the bytes upload.
    let route = slack::Route {
        workspace: req.workspace.clone(),
        use_user_token: req.use_user_token,
    };
    let creds = slack::credentials(deps, "files.getUploadURLExternal", &route).await?;

    // 1. reserve an upload URL
    let reserve = slack::call_with(
        deps,
        &creds,
        "files.getUploadURLExternal",
        json!({ "filename": req.filename, "length": bytes.len() }),
    )
    .await?;
    let upload_url = reserve
        .get("upload_url")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Handler("files.upload: missing upload_url".into()))?;
    let file_id = reserve
        .get("file_id")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Handler("files.upload: missing file_id".into()))?
        .to_string();

    // 2. POST the bytes to the reserved URL as multipart/form-data (the `file`
    //    field), matching Slack's documented `curl -F file=@...` upload.
    let part = reqwest::multipart::Part::bytes(bytes).file_name(req.filename.clone());
    let form = reqwest::multipart::Form::new().part("file", part);
    let upload = deps
        .http
        .post(upload_url)
        .multipart(form)
        .send()
        .await
        .map_err(|e| Error::Handler(format!("files.upload post: {}", e.without_url())))?;
    if !upload.status().is_success() {
        return Err(Error::Handler(format!(
            "files.upload: upload returned HTTP {}",
            upload.status()
        )));
    }

    // 3. finalize
    let mut file_entry = Map::new();
    file_entry.insert("id".into(), json!(file_id));
    if let Some(t) = &req.title {
        file_entry.insert("title".into(), json!(t));
    }
    let mut complete = Map::new();
    complete.insert("files".into(), json!([Value::Object(file_entry)]));
    if let Some(c) = req.channel_id {
        complete.insert("channel_id".into(), json!(c));
    }
    if let Some(c) = req.initial_comment {
        complete.insert("initial_comment".into(), json!(c));
    }
    if let Some(t) = req.thread_ts {
        complete.insert("thread_ts".into(), json!(t));
    }
    slack::call_with(
        deps,
        &creds,
        "files.completeUploadExternal",
        Value::Object(complete),
    )
    .await?;

    Ok(UploadResponse { ok: true, file_id })
}

pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    info(iii, deps);
    list(iii, deps);
    super::download::register(iii, deps);
    super::read::register(iii, deps);
    super::register(
        iii,
        deps,
        "slack::files::upload",
        "Upload a file to Slack and optionally share it to a channel.",
        Some(true),
        |d, req: UploadReq| async move { upload(&d, req).await },
    );
}
