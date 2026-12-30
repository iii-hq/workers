//! What a worker answers in a conversation, with every private value cut out
//! before the answer is stored, shown to a hook or read by a model.
//!
//! `secrets` does the cutting: it alone knows the values. Here is when it is
//! asked, and what happens when it cannot answer. In a conversation a person
//! filled a form in, an answer that nobody could check is held back; in any
//! other it goes on, or a `secrets` that is being updated would stop every
//! agent.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Failed, SCRUB_ID, call};
use crate::call::ResultData;
use crate::deps::Deps;
use crate::types::content::ContentBlock;

/// How long "no private value is stored" is believed. A form filled in this
/// harness ends it at once.
const NONE_FOR: Duration = Duration::from_secs(30);
const RETRY_AFTER: Duration = Duration::from_millis(400);
const HELD_BACK: &str = "This answer was held back. A person gave a private value in this \
     conversation, and the `secrets` worker, which cuts such values out of what workers answer, \
     did not check this one. The call itself may have run. Tell the person that `secrets` does \
     not answer.";

/// Whether `secrets` holds any private value, as it last said.
#[derive(Debug, Clone, Copy, Default)]
pub enum Known {
    #[default]
    Unsure,
    None {
        at: Instant,
    },
    Some,
}

impl Known {
    pub(super) fn none(&self) -> bool {
        matches!(self, Self::None { at } if at.elapsed() < NONE_FOR)
    }

    pub(super) fn unsure(&mut self) {
        *self = Self::Unsure;
    }
}

/// A form was filled in this conversation.
pub(super) fn filled(deps: &Deps, session_id: &str) {
    deps.private_forms.with(|inner| {
        inner.known = Known::Some;
        inner
            .filled
            .get_or_insert_default()
            .insert(session_id.to_owned());
    });
}

/// Whether a person filled a form in this conversation, or in the one its
/// sub-agent works for. When that cannot be told, yes.
async fn given_here(deps: &Deps, session_id: &str) -> bool {
    let read = |deps: &Deps| {
        deps.private_forms
            .with(|inner| inner.filled.clone())
            .map(|filled: BTreeSet<String>| (filled.contains(session_id), filled))
    };
    if read(deps).is_none() && super::read_entries(deps).await.is_err() {
        return true;
    }
    let Some((here, filled)) = read(deps) else {
        return true;
    };
    if here || filled.is_empty() {
        return here;
    }
    let tree = crate::needs_you::tree(deps, session_id).await;
    tree.failed || filled.contains(&tree.root_session_id)
}

/// `value` without private values; `None` when it must be held back.
async fn cut(deps: &Deps, session_id: &str, value: Value) -> Option<Value> {
    if deps.private_forms.with(|inner| inner.known.none()) {
        return Some(value);
    }
    let payload = json!({ "value": value });
    // Sent as a copy: what `secrets` does not take is still here.
    let mut answer = call(deps, SCRUB_ID, payload.clone()).await;
    if matches!(answer, Err(Failed::Refused { .. } | Failed::Unreachable(_))) {
        tokio::time::sleep(RETRY_AFTER).await;
        answer = call(deps, SCRUB_ID, payload.clone()).await;
    }
    match answer {
        Ok(mut answer) if answer.get("value").is_some() => {
            let any = answer["any"] != json!(false);
            deps.private_forms.with(|inner| {
                inner.known = match any {
                    true => Known::Some,
                    false => Known::None { at: Instant::now() },
                };
            });
            Some(answer["value"].take())
        }
        answer => {
            let mut payload = payload;
            let held = given_here(deps, session_id).await;
            if !matches!(answer, Err(Failed::Absent)) {
                tracing::warn!(%session_id, held, "`secrets` did not check a worker's answer for private values");
            }
            (!held).then(|| payload["value"].take())
        }
    }
}

/// A call's result without private values. The pictures in it are not read.
pub(crate) async fn clean(deps: &Deps, session_id: &str, mut result: ResultData) -> ResultData {
    if deps.private_forms.with(|inner| inner.known.none()) {
        return result;
    }
    let mut pictures = Vec::new();
    for block in &mut result.content {
        if let ContentBlock::Image { data, .. } = block {
            pictures.push(std::mem::take(data));
        }
    }
    let sent = json!({ "content": result.content, "details": result.details });
    let cut = cut(deps, session_id, sent).await.and_then(|mut value| {
        let mut content: Vec<ContentBlock> =
            serde_json::from_value(value["content"].take()).ok()?;
        let mut pictures = pictures.into_iter();
        for block in &mut content {
            if let ContentBlock::Image { data, .. } = block {
                *data = pictures.next()?;
            }
        }
        Some(ResultData {
            content,
            is_error: result.is_error,
            details: value["details"].take(),
        })
    });
    cut.unwrap_or_else(|| ResultData {
        content: vec![ContentBlock::text(HELD_BACK)],
        is_error: true,
        details: json!({ "error": "private_value_check_failed" }),
    })
}

/// An observed event on its way into a conversation, without private values.
pub(crate) async fn clean_event(deps: &Deps, session_id: &str, event: Value) -> Value {
    cut(deps, session_id, event)
        .await
        .unwrap_or_else(|| json!({ "held_back": HELD_BACK }))
}
