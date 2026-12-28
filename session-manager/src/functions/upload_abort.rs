//! `session::upload-abort` — give up an upload and remove its bytes.

use schemars::JsonSchema;
use serde::Serialize;

use super::Deps;
use super::upload_status::UploadRequest;
use crate::error::SessionError;

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UploadAbortResponse {
    /// `false` when there was no such open upload.
    pub aborted: bool,
}

pub async fn handle_upload_abort(
    deps: &Deps,
    req: UploadRequest,
) -> Result<UploadAbortResponse, SessionError> {
    deps.service.upload_abort(req).await
}
