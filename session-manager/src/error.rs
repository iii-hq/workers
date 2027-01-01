//! Error conventions: every error crossing the bus carries a stable
//! snake_case, worker-prefixed code in a `code: message` shape (see
//! tech-specs/2026-06-agentic/README.md § Error conventions).

use iii_sdk::errors::Error;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SessionError {
    /// The session id is unknown.
    #[error("session/not_found: {0}")]
    NotFound(String),

    /// The entry id is unknown within the session.
    #[error("session/entry_not_found: {0}")]
    EntryNotFound(String),

    /// An explicit `parent_id` does not exist within the session.
    #[error("session/parent_not_found: {0}")]
    ParentNotFound(String),

    /// The operation only applies to `kind: "message"` entries.
    #[error("session/invalid_entry_kind: {0}")]
    InvalidEntryKind(String),

    /// `details` was supplied for a message role that has no `details`.
    #[error("session/details_not_supported: {0}")]
    DetailsNotSupported(String),

    /// `session::append-many` requires at least one message.
    #[error("session/empty_batch: {0}")]
    EmptyBatch(String),

    /// The pagination cursor is malformed or inconsistent with the request.
    #[error("session/invalid_cursor: {0}")]
    InvalidCursor(String),

    /// The request shape is invalid beyond what serde can reject.
    #[error("session/invalid_request: {0}")]
    InvalidRequest(String),

    /// An attachment exceeds the configured `max_attachment_bytes` (or, in
    /// parts, `max_upload_bytes`), or is too large to be read whole.
    #[error("session/attachment_too_large: {0}")]
    AttachmentTooLarge(String),

    /// The attachment is referenced by a transcript entry and cannot be
    /// deleted on its own.
    #[error("session/attachment_in_use: {0}")]
    AttachmentInUse(String),

    /// The session has no such upload open.
    #[error("session/upload_not_found: {0}")]
    UploadNotFound(String),

    /// A chunk does not start where the upload stands; the message says
    /// where that is.
    #[error("session/upload_offset_mismatch: {0}")]
    UploadOffsetMismatch(String),

    /// The upload was finished before all of its bytes arrived.
    #[error("session/upload_incomplete: {0}")]
    UploadIncomplete(String),

    /// The bytes received are not the file the client hashed.
    #[error("session/upload_checksum_mismatch: {0}")]
    UploadChecksumMismatch(String),

    /// The session, or the worker, has as many open uploads as it takes.
    #[error("session/too_many_uploads: {0}")]
    TooManyUploads(String),

    /// The main instance a bridge stores in cannot take uploads in parts.
    #[error("session/uploads_unavailable: {0}")]
    UploadsUnavailable(String),

    /// The session was written to while it was being exported.
    #[error("session/changed: {0}")]
    Changed(String),

    /// A later part of an import this worker knows nothing of (it was never
    /// begun, failed, or the worker restarted): begin again with part 0.
    #[error("session/import_not_started: {0}")]
    ImportNotStarted(String),

    /// A storage backend call failed.
    #[error("session/storage: {0}")]
    Storage(String),
}

impl SessionError {
    /// The stable error code (the part before `:` on the wire).
    pub fn code(&self) -> &'static str {
        match self {
            SessionError::NotFound(_) => "session/not_found",
            SessionError::EntryNotFound(_) => "session/entry_not_found",
            SessionError::ParentNotFound(_) => "session/parent_not_found",
            SessionError::InvalidEntryKind(_) => "session/invalid_entry_kind",
            SessionError::DetailsNotSupported(_) => "session/details_not_supported",
            SessionError::EmptyBatch(_) => "session/empty_batch",
            SessionError::InvalidCursor(_) => "session/invalid_cursor",
            SessionError::InvalidRequest(_) => "session/invalid_request",
            SessionError::AttachmentTooLarge(_) => "session/attachment_too_large",
            SessionError::AttachmentInUse(_) => "session/attachment_in_use",
            SessionError::UploadNotFound(_) => "session/upload_not_found",
            SessionError::UploadOffsetMismatch(_) => "session/upload_offset_mismatch",
            SessionError::UploadIncomplete(_) => "session/upload_incomplete",
            SessionError::UploadChecksumMismatch(_) => "session/upload_checksum_mismatch",
            SessionError::TooManyUploads(_) => "session/too_many_uploads",
            SessionError::UploadsUnavailable(_) => "session/uploads_unavailable",
            SessionError::Changed(_) => "session/changed",
            SessionError::ImportNotStarted(_) => "session/import_not_started",
            SessionError::Storage(_) => "session/storage",
        }
    }
}

impl From<SessionError> for Error {
    fn from(e: SessionError) -> Self {
        Error::Handler(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_is_code_colon_message() {
        let e = SessionError::NotFound("session s_x does not exist".into());
        assert_eq!(
            e.to_string(),
            "session/not_found: session s_x does not exist"
        );
        assert_eq!(e.code(), "session/not_found");
    }

    #[test]
    fn every_variant_display_starts_with_its_code() {
        let variants = vec![
            SessionError::NotFound("m".into()),
            SessionError::EntryNotFound("m".into()),
            SessionError::ParentNotFound("m".into()),
            SessionError::InvalidEntryKind("m".into()),
            SessionError::DetailsNotSupported("m".into()),
            SessionError::EmptyBatch("m".into()),
            SessionError::InvalidCursor("m".into()),
            SessionError::InvalidRequest("m".into()),
            SessionError::AttachmentTooLarge("m".into()),
            SessionError::AttachmentInUse("m".into()),
            SessionError::UploadNotFound("m".into()),
            SessionError::UploadOffsetMismatch("m".into()),
            SessionError::UploadIncomplete("m".into()),
            SessionError::UploadChecksumMismatch("m".into()),
            SessionError::TooManyUploads("m".into()),
            SessionError::UploadsUnavailable("m".into()),
            SessionError::Changed("m".into()),
            SessionError::ImportNotStarted("m".into()),
            SessionError::Storage("m".into()),
        ];
        for v in variants {
            assert!(
                v.to_string().starts_with(&format!("{}: ", v.code())),
                "display `{v}` must start with code `{}`",
                v.code()
            );
        }
    }
}
