//! `session::upload-finish` — turn a complete upload into an attachment.
//! Answers what `session::put-attachment` does.

use schemars::JsonSchema;
use serde::Deserialize;

use super::Deps;
use super::put_attachment::PutAttachmentResponse;
use crate::error::SessionError;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UploadFinishRequest {
    pub session_id: String,
    pub upload_id: String,
    /// The whole file's SHA-256 in hexadecimal. When given and the bytes
    /// received have another one, the upload is removed and the call refused.
    #[serde(default)]
    pub sha256: Option<String>,
}

pub async fn handle_upload_finish(
    deps: &Deps,
    req: UploadFinishRequest,
) -> Result<PutAttachmentResponse, SessionError> {
    deps.service.upload_finish(req).await
}
