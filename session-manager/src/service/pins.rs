//! `session::pin` and `session::unpin`: the only writers of
//! `metadata.pinned` ([`crate::reserved`]), under the session's write lock
//! and without bumping `updated_at`, as the archive does.

use super::placement::{meta_updated, refuse_child};
use super::{ServiceResult, SessionService};
use crate::error::SessionError;
use crate::events::EmittableEvent;
use crate::functions::pin::{PinRequest, PinResponse};
use crate::pins::{self, PINNED_KEY, Pin, pin_of};
use crate::types::SessionMeta;

impl SessionService {
    /// Pin a root conversation, or move its pin. Usually one write; only when
    /// no number is left between two neighbours the pins are numbered anew,
    /// each write with its event in `events` at once, for the caller to
    /// publish whatever became of the rest. A neighbour that is not pinned is
    /// no reason to lose the pin, since two clients sort at once: the answer
    /// names it.
    pub async fn pin(
        &self,
        req: PinRequest,
        events: &mut Vec<EmittableEvent>,
    ) -> Result<PinResponse, SessionError> {
        if req.above.is_some() && req.below.is_some() {
            return Err(SessionError::InvalidRequest(
                "name one neighbour, above or below".into(),
            ));
        }
        let id = req.session_id.as_str();
        let _pins = self.pins_lock.lock().await;
        let metas = self.store.list_metas().await?;
        let all = pins::in_order(&metas);
        let others: Vec<(&str, Pin)> = all.iter().copied().filter(|(at, _)| *at != id).collect();
        let place_of = |neighbour: &Option<String>| {
            let neighbour = neighbour.as_deref()?;
            others.iter().position(|(at, _)| *at == neighbour)
        };
        let named = place_of(&req.above).or_else(|| place_of(&req.below).map(|at| at + 1));
        let neighbour_missing = match named {
            Some(_) => None,
            None => req.above.clone().or_else(|| req.below.clone()),
        };
        let answer = |meta, changed| PinResponse {
            meta,
            changed,
            neighbour_missing,
        };
        let current = all.iter().position(|(at, _)| *at == id);
        let place = named.or(current).unwrap_or(0);
        if current == Some(place) {
            let meta = self.meta_or_not_found(id).await?;
            if pin_of(&meta).is_some() {
                return Ok(answer(meta, false));
            }
        }

        let above = place.checked_sub(1).map(|at| others[at].1.position);
        let below = others.get(place).map(|(_, pin)| pin.position);
        if let Some(position) = pins::between(above, below) {
            return Ok(answer(self.write_pin(id, position, events).await?, true));
        }
        // Above every number in use and from the top down: whenever this
        // stops, those already written stand in order above the rest.
        let mut order: Vec<&str> = others.iter().map(|(at, _)| *at).collect();
        order.insert(place, id);
        let top = others.first().map_or(0.0, |(_, pin)| pin.position) - order.len() as f64;
        let mut written = None;
        for (index, at) in order.into_iter().enumerate() {
            let position = top + index as f64;
            if at == id {
                written = Some(self.write_pin(id, position, events).await?);
            } else {
                self.move_pin(at, position, events).await?;
            }
        }
        let meta = written.ok_or_else(|| SessionError::NotFound(id.to_string()))?;
        Ok(answer(meta, true))
    }

    /// Take a conversation's pin off, whatever became of it since.
    pub async fn unpin(&self, session_id: &str) -> ServiceResult<(SessionMeta, bool)> {
        let _guard = self.lock_session(session_id).await;
        let mut meta = self.meta_or_not_found(session_id).await?;
        let changed = meta
            .metadata
            .as_mut()
            .is_some_and(|metadata| metadata.remove(PINNED_KEY).is_some());
        if !changed {
            return Ok(((meta, false), vec![]));
        }
        let now = self.clock.now_ms();
        self.store.put_meta(&meta).await?;
        let event = meta_updated(&meta, now);
        Ok(((meta, true), vec![event]))
    }

    async fn write_pin(
        &self,
        session_id: &str,
        position: f64,
        events: &mut Vec<EmittableEvent>,
    ) -> Result<SessionMeta, SessionError> {
        let _guard = self.lock_session(session_id).await;
        let mut meta = self.meta_or_not_found(session_id).await?;
        refuse_child(&meta, "pinned")?;
        let now = self.clock.now_ms();
        let at = pin_of(&meta).map_or(now, |pin| pin.at);
        meta.metadata.get_or_insert_with(Default::default).insert(
            PINNED_KEY.to_string(),
            serde_json::json!(Pin { at, position }),
        );
        self.store.put_meta(&meta).await?;
        events.push(meta_updated(&meta, now));
        Ok(meta)
    }

    /// Give another conversation's pin a new number, unless it was unpinned
    /// or deleted meanwhile.
    async fn move_pin(
        &self,
        session_id: &str,
        position: f64,
        events: &mut Vec<EmittableEvent>,
    ) -> Result<(), SessionError> {
        let _guard = self.lock_session(session_id).await;
        let Some(mut meta) = self.store.get_meta(session_id).await? else {
            return Ok(());
        };
        let Some(pin) = pin_of(&meta) else {
            return Ok(());
        };
        meta.metadata.get_or_insert_with(Default::default).insert(
            PINNED_KEY.to_string(),
            serde_json::json!(Pin {
                at: pin.at,
                position
            }),
        );
        self.store.put_meta(&meta).await?;
        events.push(meta_updated(&meta, self.clock.now_ms()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use super::*;
    use crate::config::WorkerConfig;
    use crate::functions::{append, create, ensure, fork, patch_meta, set_harness, set_meta};
    use crate::store::FsStore;

    async fn service(dir: &tempfile::TempDir) -> SessionService {
        let store = Arc::new(FsStore::new(dir.path()).unwrap());
        SessionService::new(store, &WorkerConfig::default())
    }

    async fn conversation(service: &SessionService) -> String {
        let (created, _) = service
            .create(create::CreateRequest::default())
            .await
            .unwrap();
        created.session_id
    }

    /// Pin it; the ids whose metadata was written.
    async fn pin(service: &SessionService, request: serde_json::Value) -> Vec<String> {
        let mut events = Vec::new();
        let request = serde_json::from_value(request).unwrap();
        service.pin(request, &mut events).await.unwrap();
        events
            .iter()
            .map(|event| event.event.session_id().to_string())
            .collect()
    }

    async fn order(service: &SessionService) -> Vec<String> {
        let metas = service.all_metas().await.unwrap();
        pins::in_order(&metas)
            .into_iter()
            .map(|(id, _)| id.to_string())
            .collect()
    }

    #[tokio::test]
    async fn a_new_pin_goes_on_top_and_one_moves_beside_another() {
        let dir = tempfile::tempdir().unwrap();
        let service = service(&dir).await;
        let mut ids = Vec::new();
        for _ in 0..4 {
            ids.push(conversation(&service).await);
        }
        let [a, b, c, d] = &ids[..] else { panic!() };
        for id in [c, b, a] {
            assert_eq!(
                pin(&service, json!({ "session_id": id })).await,
                std::slice::from_ref(id)
            );
        }
        assert_eq!(order(&service).await, [a.clone(), b.clone(), c.clone()]);

        // One write for each move, and none for one that is there already.
        let moved = pin(&service, json!({ "session_id": a, "below": b })).await;
        assert_eq!(moved, std::slice::from_ref(a));
        assert_eq!(order(&service).await, [b.clone(), a.clone(), c.clone()]);
        let still = pin(&service, json!({ "session_id": a, "above": c })).await;
        assert!(still.is_empty());
        pin(&service, json!({ "session_id": d, "below": c })).await;
        pin(&service, json!({ "session_id": c, "above": b })).await;
        let now = [c.clone(), b.clone(), a.clone(), d.clone()];
        assert_eq!(order(&service).await, now);

        // An undo of an unpin names the neighbour it had. One that is gone
        // since loses nobody the pin, and moves none that is there.
        service.unpin(b).await.unwrap();
        pin(&service, json!({ "session_id": b, "below": c })).await;
        assert_eq!(order(&service).await, now);
        service.unpin(c).await.unwrap();
        assert!(
            pin(&service, json!({ "session_id": a, "below": c }))
                .await
                .is_empty()
        );
        service.unpin(b).await.unwrap();
        pin(&service, json!({ "session_id": b, "below": c })).await;
        assert_eq!(order(&service).await, [b.clone(), a.clone(), d.clone()]);
    }

    // Prevents: a client that never learns why its pin is not where it was put.
    #[tokio::test]
    async fn a_neighbour_that_is_not_pinned_is_named_in_the_answer() {
        let dir = tempfile::tempdir().unwrap();
        let service = service(&dir).await;
        let (a, b) = (conversation(&service).await, conversation(&service).await);
        let missing = async |request: serde_json::Value| {
            let request = serde_json::from_value(request).unwrap();
            let answer = service.pin(request, &mut Vec::new()).await.unwrap();
            (answer.changed, answer.neighbour_missing)
        };
        let beside = |side: &str| json!({ "session_id": a, side: b });
        // A new pin, then one that stays where it is.
        assert_eq!(missing(beside("above")).await, (true, Some(b.clone())));
        assert_eq!(missing(beside("below")).await, (false, Some(b.clone())));
        assert_eq!(missing(json!({ "session_id": b })).await, (true, None));
        assert_eq!(missing(beside("above")).await, (true, None));
        assert_eq!(order(&service).await, [a, b]);
    }

    // Prevents: a list whose order stops changing after many moves to one
    // place, when no number is left between two neighbours.
    #[tokio::test]
    async fn a_place_without_a_number_left_is_made() {
        let dir = tempfile::tempdir().unwrap();
        let service = service(&dir).await;
        let mut ids = Vec::new();
        for _ in 0..3 {
            ids.push(conversation(&service).await);
        }
        let [a, b, c] = &ids[..] else { panic!() };
        for id in [c, b, a] {
            pin(&service, json!({ "session_id": id })).await;
        }
        let at = |id: &String| {
            let id = id.clone();
            let service = &service;
            async move {
                let meta = service.get_meta(&id).await.unwrap().unwrap();
                pin_of(&meta).unwrap().at
            }
        };
        let pinned_at = at(b).await;
        let mut anew = 0;
        // b and c take turns right below a: each time half the room is left.
        for turn in 0..200 {
            let id = if turn % 2 == 0 { c } else { b };
            let other = if turn % 2 == 0 { b } else { c };
            let written = pin(&service, json!({ "session_id": id, "below": a })).await;
            anew += usize::from(written.len() > 1);
            assert_eq!(
                order(&service).await,
                [a.clone(), id.clone(), other.clone()]
            );
        }
        assert!((1..10).contains(&anew), "numbered anew {anew} times");
        assert_eq!(at(b).await, pinned_at);
    }

    // Prevents: a client with an old copy of the metadata, or any other
    // writer, taking a pin off or setting one.
    #[tokio::test]
    async fn no_other_function_writes_the_pin() {
        let dir = tempfile::tempdir().unwrap();
        let service = service(&dir).await;
        let id = conversation(&service).await;
        let pinned = json!({ "pinned": { "at": 1, "position": 0.0 } });
        let patch = |request: serde_json::Value| -> patch_meta::PatchMetaRequest {
            serde_json::from_value(request).unwrap()
        };
        let create: create::CreateRequest =
            serde_json::from_value(json!({ "metadata": pinned })).unwrap();
        let ensure: ensure::EnsureRequest =
            serde_json::from_value(json!({ "session_id": "new", "metadata": pinned })).unwrap();
        let harness: set_harness::SetHarnessRequest = serde_json::from_value(
            json!({ "session_id": id, "harness": "claude-code", "unset": ["pinned"] }),
        )
        .unwrap();
        for refused in [
            service.create(create).await.err(),
            service.ensure(ensure).await.err(),
            service.set_harness(harness).await.err(),
            service
                .patch_meta(patch(json!({ "session_id": id, "set": pinned })))
                .await
                .err(),
            service
                .patch_meta(patch(json!({ "session_id": id, "unset": ["pinned"] })))
                .await
                .err(),
        ] {
            let refused = refused.expect("refused").to_string();
            assert!(
                refused.contains("pinned is written by session::pin and session::unpin"),
                "{refused}"
            );
        }

        let replace = |metadata: serde_json::Value| -> set_meta::SetMetaRequest {
            serde_json::from_value(json!({ "session_id": id, "metadata": metadata })).unwrap()
        };
        let (kept, _) = service.set_meta(replace(pinned.clone())).await.unwrap();
        assert_eq!(pin_of(&kept.meta), None);
        pin(&service, json!({ "session_id": id })).await;
        let (kept, _) = service
            .set_meta(replace(json!({ "model": "x" })))
            .await
            .unwrap();
        assert!(pin_of(&kept.meta).is_some());
    }

    #[tokio::test]
    async fn a_fork_starts_without_the_pin() {
        let dir = tempfile::tempdir().unwrap();
        let service = service(&dir).await;
        let id = conversation(&service).await;
        pin(&service, json!({ "session_id": id })).await;
        let message: append::AppendRequest = serde_json::from_value(json!({
            "session_id": id,
            "message": { "role": "user", "timestamp": 1,
                "content": [{ "type": "text", "text": "hi" }] }
        }))
        .unwrap();
        let entry_id = service.append(message, false).await.unwrap().0.entry_id;
        let request = fork::ForkRequest {
            session_id: id,
            entry_id,
            title: None,
        };
        let forked = service.fork(request).await.unwrap().0;
        assert_eq!(pin_of(&forked.meta), None);
    }
}
