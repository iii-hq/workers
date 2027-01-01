//! What tells of settled conversations. `session::on-settled-changed` follows
//! what `session::list` counts, not the mark: a conversation that is settled
//! while something in it works is told of once that is through, and one in
//! which a sub-agent begins again is told of as open.

use std::collections::HashSet;

use tokio::sync::OwnedMutexGuard;

use super::SessionService;
use super::placement::meta_updated;
use crate::archive::{self, Forest};
use crate::events::{EmittableEvent, SessionEvent, SettledChangedEvent};
use crate::settled::settled_of;
use crate::store::StoreError;
use crate::types::{SessionMeta, SessionStatus};

/// The root of a sub-agent or a side chat, locked while that one changes, so
/// that of two that end at once one is the last.
pub(super) struct Above {
    root: SessionMeta,
    counted: Option<bool>,
    _guard: OwnedMutexGuard<()>,
}

/// None of this may keep a session from being written, nor take the events of a
/// write along: what can't be read is a warning, and at most the settled event
/// is left out.
impl SessionService {
    /// Whether the root conversation `meta` counts as settled: marked, and
    /// nothing in its tree works. Reads the other sessions only for a marked
    /// one. `None`: they couldn't be read.
    pub(super) async fn counts_as_settled(&self, meta: &SessionMeta) -> Option<bool> {
        if settled_of(meta).is_none() || meta.status == SessionStatus::Working {
            return Some(false);
        }
        let id = meta.session_id.as_str();
        match self.store.list_metas().await {
            Ok(metas) => {
                let at_work = Forest::new(&metas).ids_with(|session| {
                    session.status == SessionStatus::Working && session.session_id != id
                });
                Some(!at_work.contains(id))
            }
            Err(error) => {
                tracing::warn!(session_id = %id, %error, "could not tell whether a conversation counts as settled");
                None
            }
        }
    }

    /// Call it before the session itself is locked, and [`Self::told_above`]
    /// once it is written. `None` for a root, and for sessions that name each
    /// other as parent: none of them is one, and their locks would wait for
    /// each other.
    pub(super) async fn above(&self, session_id: &str) -> Option<Above> {
        let root = match self.root_above(session_id).await {
            Ok(root) => root?,
            Err(error) => {
                tracing::warn!(%session_id, %error, "could not read which conversation a session belongs to");
                return None;
            }
        };
        let guard = self.lock_session(&root).await;
        let root = self.store.get_meta(&root).await.ok()??;
        let counted = self.counts_as_settled(&root).await;
        Some(Above {
            root,
            counted,
            _guard: guard,
        })
    }

    async fn root_above(&self, session_id: &str) -> Result<Option<String>, StoreError> {
        let Some(mut at) = self.store.get_meta(session_id).await? else {
            return Ok(None);
        };
        let mut seen = HashSet::from([session_id.to_string()]);
        while let Some(parent) = archive::parent_id(&at) {
            if !seen.insert(parent.to_string()) {
                return Ok(None);
            }
            let Some(meta) = self.store.get_meta(parent).await? else {
                break;
            };
            at = meta;
        }
        Ok(Some(at.session_id).filter(|root| root != session_id))
    }

    /// What the change of a sub-agent or a side chat did to its conversation.
    pub(super) async fn told_above(&self, above: Option<Above>, now: i64) -> Vec<EmittableEvent> {
        let Some(above) = above else {
            return Vec::new();
        };
        let counts = self.counts_as_settled(&above.root).await;
        told(&above.root, above.counted, counts, now)
    }
}

/// Whether a change of these metadata keys can take a session out of its
/// conversation: a side chat that is kept is one of its own from then on.
pub(super) fn names_a_parent<'a>(mut keys: impl Iterator<Item = &'a String>) -> bool {
    keys.any(|key| archive::PARENT_KEYS.contains(&key.as_str()))
}

/// The event of a conversation that counts as settled now, or as open. Nothing
/// when that is as it was; one that couldn't be read before is told of anyway.
pub(super) fn told(
    root: &SessionMeta,
    counted: Option<bool>,
    counts: Option<bool>,
    now: i64,
) -> Vec<EmittableEvent> {
    let Some(counts) = counts.filter(|_| counts != counted) else {
        return Vec::new();
    };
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
pub(super) fn opened(meta: &SessionMeta, counted: Option<bool>, now: i64) -> Vec<EmittableEvent> {
    let mut events = vec![meta_updated(meta, now)];
    events.extend(told(meta, counted, Some(false), now));
    events
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::config::WorkerConfig;
    use crate::functions::create::CreateRequest;
    use crate::store::FsStore;
    use crate::store::counting::CountingStore;

    async fn service() -> (tempfile::TempDir, Arc<CountingStore>, Arc<SessionService>) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CountingStore::new(FsStore::new(dir.path()).unwrap()));
        let service = Arc::new(SessionService::new(store.clone(), &WorkerConfig::default()));
        (dir, store, service)
    }

    async fn conversation(service: &SessionService) -> String {
        let created = service.create(CreateRequest::default()).await.unwrap();
        created.0.session_id
    }

    async fn name_parent(service: &SessionService, id: &str, parent: &str) {
        let request = json!({ "session_id": id, "set": { "parent_session_id": parent } });
        let request = serde_json::from_value(request).unwrap();
        service.patch_meta(request).await.unwrap();
    }

    async fn set_status(service: &SessionService, id: &str, status: &str) -> Vec<EmittableEvent> {
        let request = json!({ "session_id": id, "status": status });
        let request = serde_json::from_value(request).unwrap();
        service.set_status(request).await.unwrap().1
    }

    // Prevents: two sessions that name each other as parent holding each
    // other's lock until the worker restarts.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sessions_that_name_each_other_as_parent_never_wait_for_each_other() {
        let (_dir, _store, service) = service().await;
        let (one, two) = (conversation(&service).await, conversation(&service).await);
        name_parent(&service, &one, &two).await;
        name_parent(&service, &two, &one).await;
        let itself = conversation(&service).await;
        name_parent(&service, &itself, &itself).await;
        let turns = [one, two, itself].map(|id| {
            let service = service.clone();
            tokio::spawn(async move {
                for _ in 0..100 {
                    set_status(&service, &id, "working").await;
                    set_status(&service, &id, "done").await;
                }
            })
        });
        for turn in turns {
            tokio::time::timeout(Duration::from_secs(20), turn)
                .await
                .expect("none waits for another")
                .unwrap();
        }
    }

    // Prevents: a status that is saved, but that nobody hears of.
    #[tokio::test]
    async fn a_read_that_fails_after_the_write_leaves_out_only_the_settled_event() {
        let (_dir, store, service) = service().await;
        let id = conversation(&service).await;
        set_status(&service, &id, "working").await;
        service.settle(&id, None).await.unwrap();
        store.fail_lists(true);
        let events = set_status(&service, &id, "done").await;
        assert!(
            matches!(&events[..], [only] if matches!(only.event, SessionEvent::StatusChanged(_)))
        );

        // Nobody can tell what it was before, so it is told that it is open.
        let (_, events) = service.reopen(&id).await.unwrap();
        assert!(matches!(
            &events[..],
            [_, last] if matches!(&last.event, SessionEvent::SettledChanged(event) if !event.settled)
        ));
        let ((_, changed), events) = service.settle(&id, None).await.unwrap();
        assert!(changed);
        assert!(
            matches!(&events[..], [only] if matches!(only.event, SessionEvent::MetaUpdated(_)))
        );
    }
}
