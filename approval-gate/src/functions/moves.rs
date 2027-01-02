//! The last move a person confirmed in each chat. Only this gate holds it.

mod chat;

use std::collections::HashMap;
use std::sync::Mutex;

use super::{Deps, get_settings};
use crate::error::ApprovalError;
use crate::types::{
    ConfirmMoveRequest, ConfirmMoveResponse, ConfirmedMoveRequest, ConfirmedMoveResponse,
    GetSettingsRequest, PermissionMode, now_ms, validate_id,
};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

struct Confirmation {
    to: String,
    question_id: String,
    sentence: String,
    mode: PermissionMode,
    confirmed_at: i64,
    until: i64,
}

#[derive(Default)]
pub struct Moves(Mutex<HashMap<String, Confirmation>>);

async fn mode(deps: &Deps, session_id: &str) -> Result<PermissionMode, ApprovalError> {
    let req = GetSettingsRequest {
        session_id: session_id.into(),
    };
    Ok(get_settings::handle(deps, req).await?.settings.mode)
}

pub async fn confirm(
    deps: &Deps,
    req: ConfirmMoveRequest,
) -> Result<ConfirmMoveResponse, ApprovalError> {
    validate_id("session_id", req.session_id.trim())?;
    validate_id("from", req.from.trim())?;
    validate_id("to", req.to.trim())?;
    validate_id("question_id", req.question_id.trim())?;
    if req.sentence.trim().is_empty() {
        return Err(ApprovalError::InvalidPayload(
            "sentence must be a non-empty string".into(),
        ));
    }
    chat::check(deps, &req).await?;
    let current = mode(deps, &req.session_id).await?;
    deps.moves.record(req, current, now_ms())
}

pub async fn confirmed(
    deps: &Deps,
    req: ConfirmedMoveRequest,
) -> Result<ConfirmedMoveResponse, ApprovalError> {
    validate_id("session_id", req.session_id.trim())?;
    validate_id("to", req.to.trim())?;
    let current = mode(deps, &req.session_id).await?;
    Ok(deps.moves.read(req, current, now_ms()))
}

impl Moves {
    fn record(
        &self,
        req: ConfirmMoveRequest,
        current: PermissionMode,
        now: i64,
    ) -> Result<ConfirmMoveResponse, ApprovalError> {
        if req.until <= now || req.until > now.saturating_add(DAY_MS) {
            return Err(ApprovalError::InvalidPayload(
                "until must be in the next 24 hours".into(),
            ));
        }
        if req.mode != current {
            return Err(ApprovalError::MoveChanged);
        }
        let mut moves = self.0.lock().unwrap_or_else(|e| e.into_inner());
        moves.retain(|_, entry| entry.until > now);
        moves.insert(
            req.session_id,
            Confirmation {
                to: req.to,
                question_id: req.question_id,
                sentence: req.sentence,
                mode: req.mode,
                confirmed_at: now,
                until: req.until,
            },
        );
        Ok(ConfirmMoveResponse {
            confirmed_at: now,
            until: req.until,
        })
    }

    fn read(
        &self,
        req: ConfirmedMoveRequest,
        current: PermissionMode,
        now: i64,
    ) -> ConfirmedMoveResponse {
        // Read and take under the same lock. Only one move gets the answer.
        let mut moves = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = moves.get(&req.session_id) else {
            return ConfirmedMoveResponse::default();
        };
        if entry.until <= now || entry.mode != current {
            moves.remove(&req.session_id);
            return ConfirmedMoveResponse::default();
        }
        if entry.to != req.to {
            return ConfirmedMoveResponse::default();
        }
        let answer = ConfirmedMoveResponse {
            question_id: Some(entry.question_id.clone()),
            sentence: Some(entry.sentence.clone()),
            mode: Some(entry.mode),
            confirmed_at: Some(entry.confirmed_at),
            until: Some(entry.until),
        };
        if req.end {
            moves.remove(&req.session_id);
        }
        answer
    }

    pub(super) fn end(&self, session_id: &str) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(session_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::{clear_grants, clear_settings, on_session_deleted, set_mode};
    use crate::testkit::{BootOpts, with_stack};
    use crate::types::{ClearGrantsRequest, ClearSettingsRequest, SetModeRequest};
    use PermissionMode::{Auto, Manual};
    use serde_json::{Value, json};

    pub(super) fn decision(to: &str, id: &str) -> ConfirmMoveRequest {
        ConfirmMoveRequest {
            session_id: "s_1".into(),
            title: "Integration session".into(),
            created_at: 1,
            from: "iii".into(),
            to: to.into(),
            question_id: id.into(),
            sentence: "Two may ask less.".into(),
            mode: Manual,
            until: 1 + DAY_MS,
            _engine: Default::default(),
        }
    }

    fn query(session_id: &str, to: &str, end: bool) -> ConfirmedMoveRequest {
        ConfirmedMoveRequest {
            session_id: session_id.into(),
            to: to.into(),
            end,
            _engine: Default::default(),
        }
    }

    fn read(moves: &Moves, session_id: &str, to: &str, end: bool) -> Value {
        json!(moves.read(query(session_id, to, end), Manual, 2))
    }

    #[test]
    fn one_chat_one_harness_one_take() {
        let moves = Moves::default();
        let at = moves.record(decision("two", "q"), Manual, 1).unwrap();
        assert_eq!(json!(at), json!({"confirmed_at": 1, "until": 1 + DAY_MS}));
        let answer = json!({"question_id": "q", "sentence": "Two may ask less.",
            "mode": "manual", "confirmed_at": 1, "until": 1 + DAY_MS});
        assert_eq!(read(&moves, "s_2", "two", true), json!({}));
        assert_eq!(read(&moves, "s_1", "three", true), json!({}));
        assert_eq!(read(&moves, "s_1", "two", false), answer);
        assert_eq!(read(&moves, "s_1", "two", true), answer);
        assert_eq!(read(&moves, "s_1", "two", true), json!({}));
    }

    #[test]
    fn only_the_last_decision_in_each_chat_counts() {
        let moves = Moves::default();
        moves.record(decision("two", "first"), Manual, 1).unwrap();
        let mut other = decision("two", "other");
        other.session_id = "s_2".into();
        moves.record(other, Manual, 1).unwrap();
        moves
            .record(decision("three", "second"), Manual, 1)
            .unwrap();
        moves.record(decision("three", "last"), Manual, 1).unwrap();
        assert_eq!(read(&moves, "s_1", "two", false), json!({}));
        assert_eq!(read(&moves, "s_1", "three", false)["question_id"], "last");
        moves.end("s_1");
        assert_eq!(read(&moves, "s_1", "three", false), json!({}));
        assert_eq!(read(&moves, "s_2", "two", false)["question_id"], "other");
        assert_eq!(read(&Moves::default(), "s_2", "two", false), json!({}));
    }

    #[test]
    fn the_mode_and_deadline_hold_on_both_calls() {
        let moves = Moves::default();
        let mut req = decision("two", "q");
        for until in [0, 1, DAY_MS + 2] {
            req.until = until;
            let err = moves.record(req.clone(), Manual, 1).unwrap_err();
            assert_eq!(err.code(), "approval/invalid_payload");
        }
        req.until = 10;
        let err = moves.record(req.clone(), Auto, 1).unwrap_err();
        assert_eq!(
            err.to_string(),
            "approval/move_changed: The chat or its mode changed meanwhile. Read the question again."
        );
        for (mode, now) in [(Manual, 10), (Auto, 9)] {
            moves.record(req.clone(), Manual, 1).unwrap();
            let get = query("s_1", "two", false);
            assert!(moves.read(get.clone(), Manual, 9).question_id.is_some());
            assert_eq!(json!(moves.read(get, mode, now)), json!({}));
            assert_eq!(read(&moves, "s_1", "two", false), json!({}));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn settings_and_deletion_end_a_confirmation() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let deps = &stack.deps;
            let mut req = decision("two", "q");
            req.session_id = crate::testkit::SLOW_SESSION_ID.into();
            req.until = now_ms() + DAY_MS;
            assert_eq!(
                confirm(deps, req).await.unwrap_err(),
                ApprovalError::ChatUnread
            );
            let mut req = decision("two", "q");
            req.until = now_ms() + DAY_MS;
            let save = || confirm(deps, req.clone());
            let read = || confirmed(deps, query("s_1", "two", false));
            save().await.unwrap();
            assert_eq!(read().await.unwrap().question_id.as_deref(), Some("q"));
            let set_default = async |mode| {
                let mut cfg = stack.config.write().await;
                std::sync::Arc::make_mut(&mut *cfg).default_mode = mode;
            };
            set_default(Auto).await;
            assert_eq!(json!(read().await.unwrap()), json!({}));
            assert_eq!(save().await.unwrap_err(), ApprovalError::MoveChanged);
            set_default(Manual).await;
            let mode = SetModeRequest {
                session_id: "s_1".into(),
                mode: Manual,
            };
            for _ in 0..2 {
                save().await.unwrap();
                set_mode::handle(deps, mode.clone()).await.unwrap();
                assert_eq!(json!(read().await.unwrap()), json!({}));
            }
            save().await.unwrap();
            clear_settings::handle(
                deps,
                ClearSettingsRequest {
                    session_id: "s_1".into(),
                },
            )
            .await
            .unwrap();
            assert_eq!(json!(read().await.unwrap()), json!({}));
            save().await.unwrap();
            clear_grants::handle(
                deps,
                ClearGrantsRequest {
                    session_id: "s_1".into(),
                },
            )
            .await
            .unwrap();
            assert_eq!(json!(read().await.unwrap()), json!({}));
            save().await.unwrap();
            let event = on_session_deleted::SessionDeletedEvent {
                session_id: "s_1".into(),
            };
            on_session_deleted::handle(deps, event).await.unwrap();
            assert_eq!(json!(read().await.unwrap()), json!({}));
        })
        .await;
    }
}
