//! Check the chat the person saw when confirming a move.

use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use super::{ApprovalError, ConfirmMoveRequest, Deps};

const BUDGET: Duration = Duration::from_millis(500);

#[derive(Deserialize)]
struct Chat {
    session_id: String,
    title: String,
    created_at: i64,
    harness: Option<String>,
    metadata: Option<Metadata>,
}

#[derive(Deserialize)]
struct Metadata {
    agent: Option<String>,
}

pub(super) async fn check(deps: &Deps, req: &ConfirmMoveRequest) -> Result<(), ApprovalError> {
    let iii = deps.iii.clone();
    let id = req.session_id.clone();
    let read = crate::policy::detached(async move {
        crate::session::get(&iii, &id, BUDGET)
            .await
            .map_err(|e| crate::policy::error_kind(&e))
    });
    let Ok(Ok(reply)) = tokio::time::timeout(BUDGET, read).await else {
        return Err(ApprovalError::ChatUnread);
    };
    compare(&reply["meta"], req)
}

fn compare(meta: &Value, req: &ConfirmMoveRequest) -> Result<(), ApprovalError> {
    if !meta.is_object() {
        return Err(ApprovalError::ChatUnread);
    }
    let chat = Chat::deserialize(meta).map_err(|_| ApprovalError::ChatUnread)?;
    let from = chat
        .harness
        .as_deref()
        .filter(|h| !h.is_empty())
        .or_else(|| {
            chat.metadata
                .as_ref()?
                .agent
                .as_deref()
                .filter(|h| !h.is_empty())
        })
        .unwrap_or("iii");
    if chat.session_id != req.session_id
        || chat.title != req.title
        || chat.created_at != req.created_at
        || from != req.from
    {
        return Err(ApprovalError::MoveChanged);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_chat_its_title_and_its_agent_must_match() {
        let mut req = super::super::tests::decision("two", "q");
        let meta = json!({"session_id":"s_1", "title":req.title, "created_at":req.created_at});
        compare(&meta, &req).unwrap();
        for (key, other) in [
            ("title", json!("Renamed")),
            ("created_at", json!(2)),
            ("session_id", json!("s_2")),
            ("harness", json!("three")),
            ("metadata", json!({"agent":"three"})),
        ] {
            let mut changed = meta.clone();
            changed[key] = other;
            assert_eq!(compare(&changed, &req), Err(ApprovalError::MoveChanged));
        }
        let mut moved = meta;
        req.from = "three".into();
        moved["metadata"] = json!({"agent":"three"});
        compare(&moved, &req).unwrap();
        moved["harness"] = json!("iii");
        assert_eq!(compare(&moved, &req), Err(ApprovalError::MoveChanged));
    }

    #[test]
    fn a_confirmation_requires_the_whole_question_and_chat() {
        let decision = json!({
            "session_id": "s_1", "title": "Chat", "created_at": 1, "from": "iii", "to": "two",
            "question_id": "q", "sentence": "Two may ask less.", "mode": "auto", "until": 2
        });
        assert!(ConfirmMoveRequest::deserialize(&decision).is_ok());
        for key in decision.as_object().unwrap().keys() {
            let mut incomplete = decision.clone();
            incomplete.as_object_mut().unwrap().remove(key);
            assert!(
                ConfirmMoveRequest::deserialize(&incomplete).is_err(),
                "{key}"
            );
        }
        let mut extra = decision;
        extra["other"] = json!(1);
        assert!(ConfirmMoveRequest::deserialize(&extra).is_err());
    }

    #[test]
    fn an_incomplete_chat_cannot_move() {
        let req = super::super::tests::decision("two", "q");
        for meta in [
            Value::Null,
            json!({}),
            json!({"session_id":"s_1", "title":req.title}),
            json!({"session_id":"s_1", "title":req.title, "created_at":1, "harness":false}),
        ] {
            assert_eq!(compare(&meta, &req), Err(ApprovalError::ChatUnread));
        }
    }
}
