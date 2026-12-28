//! What tells of settled conversations. `session::on-settled-changed` follows
//! what `session::list` counts, not the mark: a conversation that is settled
//! while something in it works is told of once that is through, and one in
//! which a sub-agent begins again is told of as open.

use std::collections::HashSet;

use tokio::sync::OwnedMutexGuard;

use super::SessionService;
use super::placement::meta_updated;
use crate::archive::{self, Forest};
use crate::error::SessionError;
use crate::events::{EmittableEvent, SessionEvent, SettledChangedEvent};
use crate::settled::settled_of;
use crate::types::{SessionMeta, SessionStatus};

/// The root of a sub-agent or a side chat, locked while that one changes, so
/// that of two that end at once one is the last.
pub(super) struct Above {
    root: SessionMeta,
    counted: bool,
    _guard: OwnedMutexGuard<()>,
}

impl SessionService {
    /// Whether the root conversation `meta` counts as settled: marked, and
    /// nothing in its tree works. Reads the other sessions only for a marked one.
    pub(super) async fn counts_as_settled(&self, meta: &SessionMeta) -> Result<bool, SessionError> {
        if settled_of(meta).is_none() || meta.status == SessionStatus::Working {
            return Ok(false);
        }
        let metas = self.store.list_metas().await?;
        let id = meta.session_id.as_str();
        let at_work = Forest::new(&metas).ids_with(|session| {
            session.status == SessionStatus::Working && session.session_id != id
        });
        Ok(!at_work.contains(id))
    }

    /// Call it before the session itself is locked, and [`Self::told_above`]
    /// once it is written. `None` for a root.
    pub(super) async fn above(&self, session_id: &str) -> Result<Option<Above>, SessionError> {
        let Some(mut at) = self.store.get_meta(session_id).await? else {
            return Ok(None);
        };
        let mut seen = HashSet::from([session_id.to_string()]);
        while let Some(parent) = archive::parent_id(&at)
            && seen.insert(parent.to_string())
            && let Some(meta) = self.store.get_meta(parent).await?
        {
            at = meta;
        }
        if at.session_id == session_id {
            return Ok(None);
        }
        let guard = self.lock_session(&at.session_id).await;
        let Some(root) = self.store.get_meta(&at.session_id).await? else {
            return Ok(None);
        };
        let counted = self.counts_as_settled(&root).await?;
        Ok(Some(Above {
            root,
            counted,
            _guard: guard,
        }))
    }

    /// What the change of a sub-agent or a side chat did to its conversation.
    /// The change itself is written: a read that fails here only keeps quiet.
    pub(super) async fn told_above(&self, above: Option<Above>, now: i64) -> Vec<EmittableEvent> {
        let Some(above) = above else {
            return Vec::new();
        };
        match self.counts_as_settled(&above.root).await {
            Ok(counts) => told(&above.root, above.counted, counts, now),
            Err(error) => {
                tracing::warn!(session_id = %above.root.session_id, %error, "could not tell whether a conversation counts as settled now");
                Vec::new()
            }
        }
    }
}

/// The event of a conversation that counts as settled now, or as open; nothing
/// when that is as it was.
pub(super) fn told(
    root: &SessionMeta,
    counted: bool,
    counts: bool,
    now: i64,
) -> Vec<EmittableEvent> {
    if counted == counts {
        return Vec::new();
    }
    let by = settled_of(root).and_then(|settled| settled.by);
    vec![EmittableEvent {
        event: SessionEvent::SettledChanged(SettledChangedEvent {
            session_id: root.session_id.clone(),
            settled: counts,
            by: by.filter(|_| counts),
            timestamp: now,
        }),
        session_metadata: root.metadata.clone(),
    }]
}

/// The mark went off `meta`, which is written: `counted` as it was before.
pub(super) fn opened(meta: &SessionMeta, counted: bool, now: i64) -> Vec<EmittableEvent> {
    let mut events = vec![meta_updated(meta, now)];
    events.extend(told(meta, counted, false, now));
    events
}
