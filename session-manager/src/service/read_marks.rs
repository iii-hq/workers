//! `session::mark-read` and `session::mark-unread`, under the session's write
//! lock and without bumping `updated_at`, as the archive does.

use super::placement::{meta_updated, refuse_child};
use super::{ServiceResult, SessionService};
use crate::error::SessionError;
use crate::read_marks::{has_result, is_unread, read_at, set_read_at};
use crate::types::SessionMeta;

impl SessionService {
    /// Move the mark forward to `at`, never back: a device that was slow to
    /// tell takes nothing back that another has seen.
    pub async fn mark_read(
        &self,
        session_id: &str,
        at: Option<i64>,
    ) -> ServiceResult<(SessionMeta, bool)> {
        let _guard = self.lock_session(session_id).await;
        let meta = self.meta_or_not_found(session_id).await?;
        refuse_child(&meta, "marked read")?;
        let now = self.clock.now_ms();
        let at = at.unwrap_or(now).min(now);
        if read_at(&meta).is_some_and(|read| read >= at) {
            return Ok(((meta, false), vec![]));
        }
        self.write_read_at(meta, at, now).await
    }

    /// Put the mark right before the last result. A record from before
    /// `status_since` existed gets it here: the last change it knows of.
    pub async fn mark_unread(&self, session_id: &str) -> ServiceResult<(SessionMeta, bool)> {
        let _guard = self.lock_session(session_id).await;
        let mut meta = self.meta_or_not_found(session_id).await?;
        refuse_child(&meta, "marked unread")?;
        if is_unread(&meta) {
            return Ok(((meta, false), vec![]));
        }
        if !has_result(&meta) {
            return Err(SessionError::InvalidRequest(format!(
                "{session_id} has no finished turn to mark unread"
            )));
        }
        let since = *meta.status_since.get_or_insert(meta.updated_at);
        let now = self.clock.now_ms();
        self.write_read_at(meta, since - 1, now).await
    }

    async fn write_read_at(
        &self,
        mut meta: SessionMeta,
        at: i64,
        now: i64,
    ) -> ServiceResult<(SessionMeta, bool)> {
        set_read_at(&mut meta, at);
        self.store.put_meta(&meta).await?;
        let event = meta_updated(&meta, now);
        Ok(((meta, true), vec![event]))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::config::WorkerConfig;
    use crate::functions::create::CreateRequest;
    use crate::store::{FsStore, SessionStore};
    use crate::types::SessionStatus;

    // Prevents: every conversation from before this existed turning unread at
    // once, and none of them being one that can be kept for later.
    #[tokio::test]
    async fn an_old_record_counts_as_read_and_can_be_marked_unread() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(FsStore::new(dir.path()).unwrap());
        let service = SessionService::new(store.clone(), &WorkerConfig::default());
        let (created, _) = service.create(CreateRequest::default()).await.unwrap();
        let mut old = store.get_meta(&created.session_id).await.unwrap().unwrap();
        old.status = SessionStatus::Done;
        store.put_meta(&old).await.unwrap();
        assert!(!is_unread(&old));

        let ((meta, changed), events) = service.mark_unread(&old.session_id).await.unwrap();

        assert!(changed && is_unread(&meta));
        assert_eq!(meta.status_since, Some(old.updated_at));
        assert_eq!(meta.updated_at, old.updated_at);
        assert_eq!(events.len(), 1);

        // One that became a side chat keeps the key, which nobody can move.
        let mut side = meta;
        let metadata = side.metadata.get_or_insert_with(Default::default);
        metadata.insert("side_chat_of".into(), "s_other".into());
        assert!(!is_unread(&side));
    }
}
