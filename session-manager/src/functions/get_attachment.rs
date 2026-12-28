//! `session::get-attachment` — read one attachment's metadata and bytes,
//! whole or a piece at a time.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::AttachmentMeta;

/// The largest file one answer carries whole: the engine drops a message
/// over 64 MiB, and base64 takes four bytes for three.
pub const MAX_WHOLE_BYTES: u64 = 47 * 1024 * 1024;

/// The most bytes one ranged read answers.
pub const MAX_LENGTH: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetAttachmentRequest {
    pub session_id: String,
    pub attachment_id: String,
    /// Include the bytes (`data`, standard base64). Default true; pass
    /// false for a metadata-only read.
    pub include_data: Option<bool>,
    /// Read a piece that starts at this byte. Default 0 when `length` is
    /// given; without either, `data` is the whole file, refused above 47 MiB.
    #[serde(default)]
    pub offset: Option<u64>,
    /// Bytes in the piece: at most 8388608 (8 MiB), the default when
    /// `offset` is given. The piece is shorter at the end of the file, and
    /// empty past it.
    #[serde(default)]
    pub length: Option<u64>,
}

/// `null` when the session or attachment is unknown.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct GetAttachmentResponse {
    pub attachment: AttachmentMeta,
    /// Standard base64 of the bytes; `null` when `include_data` was false.
    pub data: Option<String>,
    /// Where `data` starts in the file; absent when `data` is not a piece.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
}

pub async fn handle(
    deps: &Deps,
    req: GetAttachmentRequest,
) -> Result<Option<GetAttachmentResponse>, SessionError> {
    if deps
        .withholds(&req.attachment_id, Some(&req.session_id))
        .await?
    {
        return Ok(None);
    }
    deps.service.get_attachment(req).await
}
