//! `session::upload-start` — open an attachment upload in parts, for a file
//! too large for one `session::put-attachment` message.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UploadStartRequest {
    pub session_id: String,
    /// Original filename (non-empty). When the session already has a file or
    /// an open upload with it, the answer's `name` is numbered.
    pub name: String,
    /// MIME type; pass `application/octet-stream` when unknown.
    pub mime: String,
    /// The whole file's size in bytes, at most the configured
    /// `max_upload_bytes`.
    pub size: u64,
    /// Always send one: a string of the client's own for this file, 1 to 128
    /// bytes, a new one (a UUID) each time a file is picked. A start sent
    /// again with it, and with the same name, mime and size, answers the
    /// upload already there with what it has `received`, a finished one too;
    /// with another file it is `session/invalid_request`. Without a key, an
    /// upload whose answer was lost keeps its name taken for 24 hours.
    #[serde(default)]
    pub client_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UploadStartResponse {
    pub upload_id: String,
    /// The name the attachment will have, the session's only one.
    pub name: String,
    /// The most bytes one `session::upload-chunk` takes, before base64.
    pub chunk_bytes: u64,
    /// Bytes held so far: where the next chunk starts. Equal to `size`, only
    /// `session::upload-finish` is left.
    pub received: u64,
    /// When the upload is removed if no byte arrives before, in milliseconds
    /// since epoch.
    pub expires_at: i64,
}

pub async fn handle_upload_start(
    deps: &Deps,
    req: UploadStartRequest,
) -> Result<UploadStartResponse, SessionError> {
    deps.service.upload_start(req).await
}
