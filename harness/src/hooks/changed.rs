//! The note a stored call carries about its hooks: whether they changed what
//! went in, and whether they changed what came out.
//!
//! The chain sets it where the change happens ([`super::runner`]), because
//! comparing a call before and after its chain says nothing about a hook that
//! gave no answer. A held call keeps the note on its checkpoint, and what the
//! hooks after the release change is added to it. Once the result is stored,
//! the note is in its entry's `origin`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::HookPoint;
use crate::types::content::ContentBlock;

/// The note's key in a result entry's `origin`. Only the harness writes it: a
/// hook's annotation of this name is dropped.
pub const CHANGED_BY_HOOK: &str = "changed_by_hook";

/// Which half of a call its hooks changed. The default is neither.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChangedByHook {
    pub input: bool,
    pub result: bool,
}

impl ChangedByHook {
    /// What counts when nobody can tell: a hook that failed or timed out, an
    /// answer that leaves it open, a call stored without the note.
    pub const BOTH: Self = Self {
        input: true,
        result: true,
    };

    /// This note with what `later` hooks changed added to it.
    #[must_use]
    pub fn and(self, later: Self) -> Self {
        Self {
            input: self.input || later.input,
            result: self.result || later.result,
        }
    }

    /// Before any hook: arguments the harness repaired run in another form than
    /// the one that is stored.
    pub fn repaired(repaired: bool) -> Self {
        Self {
            input: repaired,
            result: false,
        }
    }

    pub fn any(self) -> bool {
        self.input || self.result
    }

    /// Write the note into the `origin` a result is stored with.
    pub fn write_to(self, origin: &mut Map<String, Value>) {
        origin.insert(CHANGED_BY_HOOK.into(), json!(self));
    }

    /// Add a changed result to the note in `origin`. One without a note keeps
    /// none: it already counts as changed.
    pub fn add_result_to(origin: &mut Value) {
        if let Some(note) = origin.get_mut(CHANGED_BY_HOOK) {
            note["result"] = json!(true);
        }
    }

    /// The note in a stored result's `origin`; [`Self::BOTH`] when it has none,
    /// or one that names only a half.
    pub fn read_from(origin: Option<&Value>) -> Self {
        origin
            .and_then(|origin| origin.get(CHANGED_BY_HOOK))
            .and_then(|note| Self::deserialize(note).ok())
            .unwrap_or(Self::BOTH)
    }
}

/// Whether `answer`, given at `point`, says for certain what the hook changed
/// of the call: every field is one the point takes, where it takes it, and
/// reads whole. Anything else counts as a change of both halves
/// ([`ChangedByHook::BOTH`]).
///
/// No answer, and a `null` for a field beside `mutations` or for `mutations`
/// itself, is how a hook says that it has none.
///
/// `annotations` is free-form, and the chain never applies it to the call. It is
/// deliberately not inspected for fields that belong under `mutations`.
pub(super) fn understood(point: &str, answer: &Value) -> bool {
    if answer.is_null() {
        return true;
    }
    let Some(fields) = answer.as_object() else {
        return false;
    };
    fields.iter().all(|(name, value)| match name.as_str() {
        "decision" => value.is_null() || matches!(value.as_str(), Some("continue" | "hold")),
        "annotations" => value.is_null() || value.is_object(),
        "mutations" => {
            value.is_null()
                || value.as_object().is_some_and(|mutations| {
                    mutations
                        .iter()
                        .all(|(name, value)| understood_mutation(point, name, value))
                })
        }
        "reason" => value.is_null() || value.is_string(),
        // Older hooks send it with a hold; the harness ignores it.
        "pending_timeout_ms" => value.is_null() || value.is_number(),
        _ => false,
    })
}

/// [`understood`], for one field under `mutations`.
///
/// A `null` may mean "not set" or "cleared", and the answer does not say which,
/// so it is not understood. `details` is the exception: `null` is a value it
/// can have, and the chain stores it, so comparing the two tells.
fn understood_mutation(point: &str, name: &str, value: &Value) -> bool {
    let before = point == HookPoint::PreCall.input_name();
    let after = point == HookPoint::PostCall.input_name();
    match name {
        "arguments" => before && !value.is_null(),
        "details" => after,
        "is_error" => after && value.is_boolean(),
        // Read and written back the same: no part of a block was skipped.
        "content" => {
            after
                && Vec::<ContentBlock>::deserialize(value)
                    .is_ok_and(|blocks| json!(blocks) == *value)
        }
        "fs_scope" => {
            after
                && value.as_object().is_some_and(|scope| {
                    scope.len() == 1 && scope.get("root").is_some_and(Value::is_string)
                })
        }
        _ => false,
    }
}
