//! `session::upload-chunk` — send the next bytes of an upload.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UploadChunkRequest {
    pub session_id: String,
    pub upload_id: String,
    /// Where the chunk starts in the file: the `received` last answered. A
    /// chunk already held is answered again without effect.
    pub offset: u64,
    /// The bytes as standard (padded) base64, at most `chunk_bytes` decoded.
    pub data: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UploadProgress {
    /// Bytes held so far: where the next chunk starts.
    pub received: u64,
    /// When the upload is removed if no byte arrives before, in milliseconds
    /// since epoch.
    pub expires_at: i64,
}

pub async fn handle_upload_chunk(
    deps: &Deps,
    req: UploadChunkRequest,
) -> Result<UploadProgress, SessionError> {
    deps.service.upload_chunk(req).await
}
