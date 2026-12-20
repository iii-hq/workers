//! The durable record behind an agent's schedule: who asked, what the session
//! could call then, and the one call it may make. Kept in the state worker's
//! private namespace, so no agent's state call reads or writes one.

use std::sync::Arc;

use iii_sdk::IIIClient;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clients::engine::resolve_namespace;
use crate::error::HarnessError;
use crate::filesystem_scope::FilesystemBoundary;
use crate::functions::unattended;
use crate::state;
use crate::types::turn::FunctionPolicy;

/// State scope, keyed by grant id.
pub const SCOPE: &str = "harness_schedule_grant";

/// Schedules one session may keep at a time, as many as its observers: a
/// runaway loop becomes an error the model can read.
pub const MAX_PER_SESSION: usize = 64;

/// How long a grant whose schedule nobody named counts as one.
const UNCLAIMED_MS: i64 = 3_600_000;

/// The call a schedule makes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub function_id: String,
    /// As named; `None` is the function's implicit namespace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(default)]
    pub input: Value,
}

impl Target {
    pub(crate) fn named(&self) -> unattended::Target<'_> {
        unattended::Target {
            function_id: &self.function_id,
            namespace: self.namespace.as_deref(),
        }
    }

    pub fn resolved_namespace(&self) -> String {
        resolve_namespace(&self.function_id, self.namespace.as_deref())
    }

    /// Whether both make the same call: one spelled with its implicit
    /// namespace and one without are the same.
    pub fn same_call(&self, other: &Target) -> bool {
        self.function_id == other.function_id
            && self.resolved_namespace() == other.resolved_namespace()
            && same_json(&self.input, &other.input)
    }
}

/// Equal JSON, numbers by value: a float that went through another worker and
/// back may come out one unit in the last place away. Only a comparison: the
/// call is always made with the grant's own input.
fn same_json(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            x == y
                || x.as_f64().zip(y.as_f64()).is_some_and(|(x, y)| {
                    (x.fract() != 0.0 || y.fract() != 0.0 || x.abs() < 9e15)
                        && (x - y).abs() <= x.abs().max(y.abs()) * 1e-15
                })
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same_json(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(key, x)| y.get(key).is_some_and(|y| same_json(x, y)))
        }
        _ => a == b,
    }
}

/// The session's filesystem scope when the target was checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenScope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// The folders a person had granted the session.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grants: Vec<String>,
    pub boundary: FilesystemBoundary,
}

/// The last check, made as the session was deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sealed {
    pub at: i64,
    #[serde(flatten)]
    pub answer: LastCheck,
}

/// What the last check found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum LastCheck {
    /// The session could still have made the call.
    Allowed,
    /// Nobody could say whether it could.
    Unchecked { why: String },
    /// It could not any more.
    Refused { why: String },
}

impl LastCheck {
    /// A later answer never loosens an earlier one.
    pub fn is_stricter_than(&self, other: &Self) -> bool {
        let strictness = |check: &Self| match check {
            Self::Allowed => 0,
            Self::Unchecked { .. } => 1,
            Self::Refused { .. } => 2,
        };
        strictness(self) > strictness(other)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Grant {
    pub id: String,
    /// The session whose agent asked.
    pub session_id: String,
    /// The schedule that carries it. `None` between the write and cron's
    /// answer to a create; the first to name one fixes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_id: Option<String>,
    pub target: Target,
    /// The session's policy, frozen: a fire is held against what the session
    /// could call when it was checked, never against a policy widened since.
    pub policy: FunctionPolicy,
    pub scope: FrozenScope,
    /// An approval gate answered the check. A fire it cannot ask is refused.
    pub gated: bool,
    /// One `cron::schedules::run`: spent by the fire it allows.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub once: bool,
    /// When a `once` grant that nothing spent ends (epoch ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    /// Set as the session is deleted ([`super::fire::seal_session`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed: Option<Sealed>,
    pub created_at: i64,
}

impl Grant {
    pub fn is_expired(&self, now_ms: i64) -> bool {
        self.expires_at.is_some_and(|at| at <= now_ms)
    }

    /// Whether cron never answered the `create` this was made for, and no fire
    /// named its schedule since. It may be a schedule's, so it stays valid,
    /// and it may be nobody's, so it holds no place among the session's.
    pub fn is_unclaimed(&self, now_ms: i64) -> bool {
        self.schedule_id.is_none() && now_ms.saturating_sub(self.created_at) > UNCLAIMED_MS
    }

    /// What cron stores on the schedule, and hands back with each fire.
    pub fn authority(&self) -> Value {
        json!({ "via": "harness", "grant": self.id })
    }
}

#[derive(Clone)]
pub struct GrantStore {
    iii: Arc<IIIClient>,
    timeout_ms: u64,
}

impl GrantStore {
    pub fn new(iii: Arc<IIIClient>, timeout_ms: u64) -> Self {
        Self { iii, timeout_ms }
    }

    pub async fn get(&self, id: &str) -> Result<Option<Grant>, HarnessError> {
        let value = state::state_get(&self.iii, SCOPE, id, self.timeout_ms).await?;
        if value.is_null() {
            return Ok(None);
        }
        serde_json::from_value(value)
            .map(Some)
            .map_err(|e| HarnessError::State(format!("schedule grant {id} is unreadable: {e}")))
    }

    pub async fn insert(&self, grant: &Grant) -> Result<(), HarnessError> {
        match self.swap(&grant.id, None, Some(grant)).await? {
            true => Ok(()),
            false => Err(HarnessError::State(format!(
                "schedule grant {} already exists",
                grant.id
            ))),
        }
    }

    /// Swap `expected` for `next`; `false` means the record moved first.
    pub async fn replace(&self, expected: &Grant, next: &Grant) -> Result<bool, HarnessError> {
        self.swap(&expected.id, Some(expected), Some(next)).await
    }

    /// Delete the grant as read; `false` means the record moved first, or was
    /// deleted already.
    pub async fn delete_if_unchanged(&self, expected: &Grant) -> Result<bool, HarnessError> {
        self.swap(&expected.id, Some(expected), None).await
    }

    /// Delete a grant, whatever it holds; `false` when there was none.
    pub async fn delete(&self, id: &str) -> Result<bool, HarnessError> {
        const ATTEMPTS: usize = 8;
        for _ in 0..ATTEMPTS {
            let current = state::state_get(&self.iii, SCOPE, id, self.timeout_ms).await?;
            if current.is_null() {
                return Ok(false);
            }
            if state::cas_value(
                &self.iii,
                SCOPE,
                id,
                Some(current),
                Value::Null,
                self.timeout_ms,
            )
            .await?
            .is_none()
            {
                return Ok(true);
            }
        }
        Err(HarnessError::State(format!(
            "schedule grant {id} moved during {ATTEMPTS} delete attempts"
        )))
    }

    /// The grants of `session_id`. A row no one can read is left out: its
    /// fires are refused when they read it.
    pub async fn of_session(&self, session_id: &str) -> Result<Vec<Grant>, HarnessError> {
        let listed = state::state_list(&self.iii, SCOPE, self.timeout_ms).await?;
        Ok(state::parse_list::<Grant>(&listed)
            .into_iter()
            .filter(|grant| grant.session_id == session_id)
            .collect())
    }

    async fn swap(
        &self,
        id: &str,
        expected: Option<&Grant>,
        next: Option<&Grant>,
    ) -> Result<bool, HarnessError> {
        let encode = |grant: &Grant| {
            serde_json::to_value(grant)
                .map_err(|e| HarnessError::State(format!("schedule grant serialize: {e}")))
        };
        let expected = expected.map(encode).transpose()?;
        let next = next.map(encode).transpose()?.unwrap_or(Value::Null);
        Ok(
            state::cas_value(&self.iii, SCOPE, id, expected, next, self.timeout_ms)
                .await?
                .is_none(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(function_id: &str, namespace: Option<&str>, input: Value) -> Target {
        Target {
            function_id: function_id.into(),
            namespace: namespace.map(str::to_string),
            input,
        }
    }

    #[test]
    fn the_implicit_namespace_named_or_not_is_the_same_call() {
        let bare = target("jobs::sync", None, json!({ "full": true }));
        let here = resolve_namespace("jobs::sync", None);
        assert!(bare.same_call(&target("jobs::sync", Some(&here), json!({ "full": true }))));
        assert!(!bare.same_call(&target(
            "jobs::sync",
            Some("laptop"),
            json!({ "full": true })
        )));
    }

    #[test]
    fn any_other_function_or_input_is_another_call() {
        let a = target("jobs::sync", None, json!({ "path": "/a", "n": 3 }));
        for other in [
            target("jobs::wipe", None, json!({ "path": "/a", "n": 3 })),
            target("jobs::sync", None, json!({ "path": "/b", "n": 3 })),
            target("jobs::sync", None, json!({ "path": "/a", "n": 4 })),
            target("jobs::sync", None, json!({ "path": "/a" })),
            target("jobs::sync", None, json!({ "path": "/a", "n": 3, "x": 1 })),
            target("jobs::sync", None, json!({ "path": "/a", "n": "3" })),
        ] {
            assert!(!a.same_call(&other), "{other:?}");
        }
    }

    #[test]
    fn numbers_compare_by_value() {
        assert!(same_json(&json!(1), &json!(1.0)));
        assert!(same_json(
            &json!(0.1),
            &json!(f64::from_bits(0.1_f64.to_bits() + 1))
        ));
        assert!(!same_json(&json!(0.1), &json!(0.100001)));
        // Two ids a float would merge stay two ids.
        assert!(!same_json(
            &json!(9_007_199_254_740_993_i64),
            &json!(9_007_199_254_740_992_i64)
        ));
    }
}
