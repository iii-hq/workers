//! `session::set-draft` — park (or clear) the session's unsent composer
//! input — text and attachments — so a client reload restores what the user
//! was composing.
//!
//! Deliberately event-silent and `updated_at`-neutral: drafts are written at
//! keystroke cadence, and a save must neither re-order `session::list` nor
//! spam `session::on-meta-updated` observers. The draft reads back on the
//! `SessionMeta` returned by `session::get` / `session::list` (`draft`,
//! `draft_attachments`); it is never touched by `session::set-meta`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::AttachmentMeta;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SetDraftRequest {
    pub session_id: String,
    /// The unsent input to park. Omit, or send empty/whitespace-only text,
    /// to clear the stored draft text.
    pub draft: Option<String>,
    /// Attachments parked with the draft, by id (uploaded beforehand with
    /// `session::put-attachment`; an unknown id is `session/invalid_request`).
    /// Omit to leave the parked attachments unchanged — a text-only save must
    /// not drop them — or send `[]` to clear them.
    pub attachment_ids: Option<Vec<String>>,
    /// Optimistic concurrency: the `draft_revision` this save builds on. When
    /// supplied and it does not match, nothing is written and
    /// `{ updated: false, .. }` returns the draft as it is, for the caller to
    /// join with its own. Only a draft that is there already is no mismatch.
    /// Omit to save over whatever is there.
    pub expected_revision: Option<u64>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SetDraftResponse {
    /// Whether the draft is now what was asked for; false only when
    /// `expected_revision` did not match. Go on from `revision` together with
    /// the draft and the attachments returned here.
    pub updated: bool,
    /// `SessionMeta.draft_revision` after this call (unchanged on a mismatch).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    /// `SessionMeta.draft_unchecked_revision` after this call.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unchecked_revision: Option<u64>,
    /// The draft text as stored after this call (`null` when cleared).
    pub draft: Option<String>,
    /// The parked attachments as stored after this call.
    pub attachments: Vec<AttachmentMeta>,
}

pub async fn handle(deps: &Deps, req: SetDraftRequest) -> Result<SetDraftResponse, SessionError> {
    let (resp, _) = deps.service.set_draft(req).await?;
    Ok(resp)
}
