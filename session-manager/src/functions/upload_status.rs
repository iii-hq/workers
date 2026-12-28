//! `session::upload-status` — how much of an upload is held, to go on after
//! a dropped connection.

use schemars::JsonSchema;
use serde::Deserialize;

use super::Deps;
use super::upload_chunk::UploadProgress;
use crate::error::SessionError;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UploadRequest {
    pub session_id: String,
    pub upload_id: String,
}

pub async fn handle_upload_status(
    deps: &Deps,
    req: UploadRequest,
) -> Result<UploadProgress, SessionError> {
    deps.service.upload_status(req).await
}
