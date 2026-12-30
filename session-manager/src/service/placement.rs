//! Where the person put their conversations: settled, snoozed, in a chat group.
//! Each is a metadata key on root sessions that only these methods write
//! ([`crate::reserved`]), under the session's write lock and without bumping
//! `updated_at`, as the archive does.
//!
//! A group change writes many sessions, and may fail between two of them: it
//! puts the event of each write into `events` at once, for the caller to
//! publish whatever became of the rest.

use std::collections::HashSet;

use super::{ServiceResult, SessionService, settling};
use crate::archive;
use crate::error::SessionError;
use crate::events::{EmittableEvent, MetaUpdatedEvent, SessionEvent};
use crate::functions::groups_assign::{AssignRequest, AssignResponse};
use crate::functions::groups_delete::{DeleteGroupRequest, DeleteGroupResponse};
use crate::functions::groups_save::{SaveGroupRequest, SaveGroupResponse};
use crate::groups::{self, ChatGroup, GROUP_KEY, GroupMembers};
use crate::settled::{self, SETTLED_KEY, Settled, SettledBy, settled_of};
use crate::snooze::{SNOOZED_KEY, Snooze, snooze_of};
use crate::types::{JsonMap, SessionMeta};

/// The most sessions one call moves.
pub const MAX_MOVED: usize = 500;

impl SessionService {
    /// `session::settle`: mark a root conversation as done. Later and done are
    /// two things: a snooze ends.
    pub async fn settle(
        &self,
        session_id: &str,
        by: Option<SettledBy>,
    ) -> ServiceResult<(SessionMeta, bool)> {
        let _guard = self.lock_session(session_id).await;
        let mut meta = self.meta_or_not_found(session_id).await?;
        refuse_child(&meta, "settled")?;
        if archive::archived_at(&meta).is_some() {
            return Err(SessionError::InvalidRequest(format!(
                "{session_id} is archived; unarchive it first"
            )));
        }
        if settled_of(&meta).is_some() {
            return Ok(((meta, false), vec![]));
        }
        let now = self.clock.now_ms();
        let metadata = meta.metadata.get_or_insert_with(Default::default);
        metadata.remove(SNOOZED_KEY);
        metadata.insert(
            SETTLED_KEY.to_string(),
            serde_json::json!(Settled { at: now, by }),
        );
        self.store.put_meta(&meta).await?;
        let mut events = vec![meta_updated(&meta, now)];
        let counts = self.counts_as_settled(&meta).await;
        events.extend(settling::told(&meta, Some(false), counts, now));
        Ok(((meta, true), events))
    }

    /// `session::reopen`: a settled root conversation is open again.
    pub async fn reopen(&self, session_id: &str) -> ServiceResult<(SessionMeta, bool)> {
        let _guard = self.lock_session(session_id).await;
        let mut meta = self.meta_or_not_found(session_id).await?;
        refuse_child(&meta, "reopened")?;
        let counted = self.counts_as_settled(&meta).await;
        if !settled::clear(&mut meta) {
            return Ok(((meta, false), vec![]));
        }
        let now = self.clock.now_ms();
        self.store.put_meta(&meta).await?;
        let events = settling::opened(&meta, counted, now);
        Ok(((meta, true), events))
    }

    /// `session::snooze`: put a root conversation to sleep until `until`, or
    /// for good. Asleep already: the new time counts, from now. A settled one is
    /// open again: it is to come back.
    pub async fn snooze(&self, session_id: &str, until: Option<i64>) -> ServiceResult<SessionMeta> {
        let _guard = self.lock_session(session_id).await;
        let now = self.clock.now_ms();
        if until.is_some_and(|until| until <= now) {
            return Err(SessionError::InvalidRequest(format!(
                "until must be an epoch-ms date after now ({now})"
            )));
        }
        let mut meta = self.meta_or_not_found(session_id).await?;
        refuse_child(&meta, "snoozed")?;
        if archive::archived_at(&meta).is_some() {
            return Err(SessionError::InvalidRequest(format!(
                "{session_id} is archived; an archived conversation can't be snoozed"
            )));
        }
        let counted = self.counts_as_settled(&meta).await;
        settled::clear(&mut meta);
        let snooze = serde_json::json!(Snooze {
            at: now,
            until,
            woke_at: None,
        });
        meta.metadata
            .get_or_insert_with(Default::default)
            .insert(SNOOZED_KEY.to_string(), snooze);
        self.store.put_meta(&meta).await?;
        let events = settling::opened(&meta, counted, now);
        Ok((meta, events))
    }

    /// `session::unsnooze`: wake a root conversation. With `since`, only when
    /// it was put to sleep at or before that time.
    pub async fn unsnooze(
        &self,
        session_id: &str,
        since: Option<i64>,
    ) -> ServiceResult<(SessionMeta, bool)> {
        let _guard = self.lock_session(session_id).await;
        let mut meta = self.meta_or_not_found(session_id).await?;
        refuse_child(&meta, "woken")?;
        let began_later =
            since.is_some_and(|since| snooze_of(&meta).is_some_and(|snooze| snooze.at > since));
        let changed = !began_later
            && meta
                .metadata
                .as_mut()
                .is_some_and(|metadata| metadata.remove(SNOOZED_KEY).is_some());
        if !changed {
            return Ok(((meta, false), vec![]));
        }
        let now = self.clock.now_ms();
        self.store.put_meta(&meta).await?;
        let event = meta_updated(&meta, now);
        Ok(((meta, true), vec![event]))
    }

    /// The snoozes nobody was told of yet: the conversations whose time has
    /// come, and when the next one wakes.
    pub(crate) async fn snoozes(&self) -> Result<(Vec<String>, Option<i64>), SessionError> {
        let now = self.clock.now_ms();
        let (mut over, mut next) = (Vec::new(), None);
        for meta in self.store.list_metas().await? {
            match snooze_of(&meta).and_then(|snooze| snooze.wakes_at(now)) {
                Some(until) if until <= now => over.push(meta.session_id),
                Some(until) => next = Some(next.map_or(until, |next: i64| next.min(until))),
                None => {}
            }
        }
        Ok((over, next))
    }

    /// Note that a snooze is over, for the event that tells of it. Nothing
    /// when it was ended, renewed or told of since it was read.
    pub(crate) async fn woke(&self, session_id: &str) -> ServiceResult<()> {
        let _guard = self.lock_session(session_id).await;
        let now = self.clock.now_ms();
        let ended = |meta: &mut SessionMeta| {
            let Some(snooze) = snooze_of(meta) else {
                return false;
            };
            if snooze.wakes_at(now).is_none_or(|until| until > now) {
                return false;
            }
            let told = serde_json::json!(Snooze {
                woke_at: Some(now),
                ..snooze
            });
            let metadata = meta.metadata.get_or_insert_with(Default::default);
            metadata.insert(SNOOZED_KEY.to_string(), told);
            true
        };
        let written = self.store.change_meta(session_id, &ended).await?;
        let events = written.iter().map(|meta| meta_updated(meta, now)).collect();
        Ok(((), events))
    }

    /// `session::groups::list`: every group with its members.
    pub async fn list_groups(&self) -> Result<Vec<GroupMembers>, SessionError> {
        Ok(groups::collect(&self.store.list_metas().await?))
    }

    /// `session::groups::save`: make a group, or change it for all members.
    pub async fn save_group(
        &self,
        req: SaveGroupRequest,
        events: &mut Vec<EmittableEvent>,
    ) -> Result<SaveGroupResponse, SessionError> {
        let name = groups::checked_name(&req.name)?;
        let icon = groups::checked_icon(req.icon)?;
        let color = groups::checked_color(req.color)?;
        if let Some(id) = &req.group_id {
            groups::checked_id(id)?;
        }
        if req.position.is_some_and(|position| !position.is_finite()) {
            return Err(SessionError::InvalidRequest(
                "position must be a number".into(),
            ));
        }
        let _groups = self.groups_lock.lock().await;
        let metas = self.store.list_metas().await?;
        let all = groups::collect(&metas);
        let id = req
            .group_id
            .unwrap_or_else(|| format!("grp_{}", uuid::Uuid::new_v4().simple()));
        let current = all.iter().find(|entry| entry.group.id == id);
        let revision = current.map_or(0, |entry| entry.group.revision);
        if req.revision.is_some_and(|expected| expected != revision) {
            return Err(SessionError::Conflict(format!(
                "group {id} is at revision {revision}; read it again"
            )));
        }
        let wanted = name.to_lowercase();
        if let Some(taken) = all
            .iter()
            .find(|entry| entry.group.id != id && entry.group.name.to_lowercase() == wanted)
        {
            return Err(SessionError::InvalidRequest(format!(
                "there is a group with this name: {}",
                taken.group.id
            )));
        }
        let joining = req.session_ids.unwrap_or_default();
        let (joining, missing) = members_to_be(&metas, &joining)?;
        let mut group = ChatGroup {
            id,
            name,
            icon,
            color,
            // A new group goes on top.
            position: req.position.unwrap_or_else(|| match current {
                Some(entry) => entry.group.position,
                None => all.first().map_or(0.0, |first| first.group.position - 1.0),
            }),
            revision,
        };
        if current.is_none_or(|entry| entry.group != group) {
            group.revision += 1;
        }
        let mut ids: Vec<String> = current.map_or_else(Vec::new, |entry| entry.session_ids.clone());
        ids.extend(joining.into_iter().filter(|id| !in_group(current, id)));
        if ids.is_empty() {
            return Err(SessionError::InvalidRequest(
                "a group needs at least one conversation".into(),
            ));
        }
        let moved = self.write_group(&ids, Some(&group), events).await?;
        if current.is_none() && moved.is_empty() {
            return Err(SessionError::NotFound(
                "none of the conversations exists any more".into(),
            ));
        }
        Ok(SaveGroupResponse { group, missing })
    }

    /// `session::groups::assign`: move conversations into a group, or out.
    pub async fn assign_group(
        &self,
        req: AssignRequest,
        events: &mut Vec<EmittableEvent>,
    ) -> Result<AssignResponse, SessionError> {
        let _groups = self.groups_lock.lock().await;
        let metas = self.store.list_metas().await?;
        let group = match &req.group_id {
            None => None,
            Some(id) => Some(find(groups::collect(&metas), id)?.group),
        };
        let (ids, missing) = members_to_be(&metas, &req.session_ids)?;
        let moved = self.write_group(&ids, group.as_ref(), events).await?;
        Ok(AssignResponse { moved, missing })
    }

    /// `session::groups::delete`: take the label off every member.
    pub async fn delete_group(
        &self,
        req: DeleteGroupRequest,
        events: &mut Vec<EmittableEvent>,
    ) -> Result<DeleteGroupResponse, SessionError> {
        let _groups = self.groups_lock.lock().await;
        let metas = self.store.list_metas().await?;
        let entry = find(groups::collect(&metas), &req.group_id)?;
        let session_ids = self.write_group(&entry.session_ids, None, events).await?;
        let group = entry.group;
        Ok(DeleteGroupResponse { group, session_ids })
    }

    /// Give each session `group`, or take its group away. The ids that
    /// changed; one deleted meanwhile is passed over, and so is one that
    /// became a side chat before it could join.
    async fn write_group(
        &self,
        ids: &[String],
        group: Option<&ChatGroup>,
        events: &mut Vec<EmittableEvent>,
    ) -> Result<Vec<String>, SessionError> {
        let value = group.map(|group| serde_json::json!(group));
        let mut changed = Vec::new();
        for id in ids {
            let _guard = self.lock_session(id).await;
            let Some(mut meta) = self.store.get_meta(id).await? else {
                continue;
            };
            if group.is_some() && archive::is_child(&meta) {
                continue;
            }
            let metadata: &mut JsonMap = meta.metadata.get_or_insert_with(Default::default);
            if metadata.get(GROUP_KEY) == value.as_ref() {
                continue;
            }
            match &value {
                Some(value) => metadata.insert(GROUP_KEY.to_string(), value.clone()),
                None => metadata.remove(GROUP_KEY),
            };
            self.store.put_meta(&meta).await?;
            events.push(meta_updated(&meta, self.clock.now_ms()));
            changed.push(id.clone());
        }
        Ok(changed)
    }
}

fn in_group(group: Option<&GroupMembers>, session_id: &str) -> bool {
    group.is_some_and(|entry| entry.session_ids.iter().any(|id| id == session_id))
}

fn find(groups: Vec<GroupMembers>, id: &str) -> Result<GroupMembers, SessionError> {
    groups
        .into_iter()
        .find(|entry| entry.group.id == id)
        .ok_or_else(|| SessionError::NotFound(format!("group {id} does not exist")))
}

/// The conversations of `ids` that exist, each once, and those that don't. A
/// sub-agent or a side chat among them refuses the whole call.
fn members_to_be(
    metas: &[SessionMeta],
    ids: &[String],
) -> Result<(Vec<String>, Vec<String>), SessionError> {
    if ids.len() > MAX_MOVED {
        return Err(SessionError::InvalidRequest(format!(
            "at most {MAX_MOVED} session ids, got {}",
            ids.len()
        )));
    }
    let mut seen = HashSet::new();
    let (mut found, mut missing) = (Vec::new(), Vec::new());
    for id in ids {
        if !seen.insert(id.as_str()) {
            continue;
        }
        match metas.iter().find(|meta| meta.session_id == *id) {
            None => missing.push(id.clone()),
            Some(meta) => {
                refuse_child(meta, "grouped")?;
                found.push(id.clone());
            }
        }
    }
    Ok((found, missing))
}

pub(super) fn refuse_child(meta: &SessionMeta, what: &str) -> Result<(), SessionError> {
    if !archive::is_child(meta) {
        return Ok(());
    }
    Err(SessionError::InvalidRequest(format!(
        "only a root conversation can be {what}; {} is a sub-agent or a side chat (it goes with \
         its root)",
        meta.session_id
    )))
}

pub(super) fn meta_updated(meta: &SessionMeta, now: i64) -> EmittableEvent {
    EmittableEvent {
        event: SessionEvent::MetaUpdated(MetaUpdatedEvent {
            session_id: meta.session_id.clone(),
            title: meta.title.clone(),
            description: meta.description.clone(),
            metadata: meta.metadata.clone(),
            harness: meta.harness.clone(),
            earlier_harnesses: meta.earlier_harnesses.clone(),
            timestamp: now,
        }),
        session_metadata: meta.metadata.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::json;

    use super::*;
    use crate::config::WorkerConfig;
    use crate::events::{EventKind, EventSink};
    use crate::functions::{Deps, append, create, fork, groups_delete};
    use crate::store::FsStore;
    use crate::store::counting::CountingStore;

    #[derive(Default)]
    struct Told(Mutex<Vec<String>>);

    #[async_trait::async_trait]
    impl EventSink for Told {
        fn wants(&self, _kind: EventKind) -> bool {
            true
        }
        async fn publish_all(&self, events: &[EmittableEvent]) {
            for event in events {
                if let SessionEvent::MetaUpdated(event) = &event.event {
                    self.0.lock().unwrap().push(event.session_id.clone());
                }
            }
        }
    }

    async fn conversation(service: &SessionService) -> String {
        let (created, _) = service
            .create(create::CreateRequest::default())
            .await
            .unwrap();
        created.session_id
    }

    async fn grouped(service: &SessionService, ids: &[String], name: &str) -> ChatGroup {
        let request = json!({ "group_id": "week", "name": name, "session_ids": ids });
        let request = serde_json::from_value(request).unwrap();
        let saved = service.save_group(request, &mut Vec::new()).await;
        saved.unwrap().group
    }

    // Prevents: clients that show a group on conversations that have left it,
    // because the call that took them out failed at the next one.
    #[tokio::test]
    async fn a_change_that_fails_halfway_tells_what_it_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CountingStore::new(FsStore::new(dir.path()).unwrap()));
        let service = Arc::new(SessionService::new(store.clone(), &WorkerConfig::default()));
        let mut ids = Vec::new();
        for _ in 0..3 {
            ids.push(conversation(&service).await);
        }
        grouped(&service, &ids, "This week").await;
        let order = service.list_groups().await.unwrap().remove(0).session_ids;
        let told = Arc::new(Told::default());
        let deps = Deps {
            service: service.clone(),
            sink: told.clone(),
        };
        let delete = || groups_delete::DeleteGroupRequest {
            group_id: "week".into(),
        };

        store.fail_meta_of(Some(&order[2]));
        let failed = groups_delete::handle(&deps, delete()).await.unwrap_err();
        assert!(matches!(failed, SessionError::Storage(_)), "{failed}");
        assert_eq!(*told.0.lock().unwrap(), order[..2]);

        store.fail_meta_of(None);
        let rest = groups_delete::handle(&deps, delete()).await.unwrap();
        assert_eq!(rest.session_ids, order[2..]);
        assert_eq!(*told.0.lock().unwrap(), order);
    }

    // Prevents: a renamed group that keeps its old name on a fork, or an ended
    // one that lives on with it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_fork_joins_the_group_as_it_is_when_the_fork_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(FsStore::new(dir.path()).unwrap());
        let service = Arc::new(SessionService::new(store, &WorkerConfig::default()));
        let source = [conversation(&service).await];
        let message = json!({
            "session_id": source[0],
            "message": { "role": "user", "timestamp": 1,
                "content": [{ "type": "text", "text": "hi" }] }
        });
        let message: append::AppendRequest = serde_json::from_value(message).unwrap();
        let entry_id = service.append(message, false).await.unwrap().0.entry_id;
        let mut group = grouped(&service, &source, "This week").await;

        // A change of the group is under way, and the fork comes in between.
        let change = service.groups_lock.lock().await;
        let forking = tokio::spawn({
            let (service, session_id) = (service.clone(), source[0].clone());
            async move {
                let request = fork::ForkRequest {
                    session_id,
                    entry_id,
                    title: None,
                };
                service.fork(request).await.unwrap().0
            }
        });
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(!forking.is_finished(), "it waits for the change");
        group.name = "Next week".into();
        group.revision += 1;
        // Not behind the fork: that would wait for each other for ever.
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            service.write_group(&source, Some(&group), &mut Vec::new()),
        )
        .await
        .expect("the fork holds the source")
        .unwrap();
        drop(change);

        assert_eq!(groups::group_of(&forking.await.unwrap().meta), Some(group));
    }
}
