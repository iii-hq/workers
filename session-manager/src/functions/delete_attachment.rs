//! `session::delete-attachment` — remove one stored attachment that no
//! transcript entry references (typically a chip removed from the composer
//! before sending). Event-silent; also drops the attachment from the parked
//! draft, unless it is told to leave one that is in there.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DeleteAttachmentRequest {
    pub session_id: String,
    pub attachment_id: String,
    /// Delete nothing while the draft names the attachment. Without it the
    /// attachment goes out of the draft, too. For a client that saved the
    /// draft without it: somebody else may have put it back since.
    #[serde(default)]
    pub unless_in_draft: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct DeleteAttachmentResponse {
    /// `false` when the attachment was already absent (a silent no-op), or
    /// when `unless_in_draft` kept it.
    pub deleted: bool,
}

pub async fn handle(
    deps: &Deps,
    req: DeleteAttachmentRequest,
) -> Result<DeleteAttachmentResponse, SessionError> {
    deps.service.delete_attachment(req).await
}
