//! `cron::on-tick`: one call per fire of a cron expression.
//!
//! Each observer passes `{ expression }` as args ([`CronArgs`]). The
//! function's hooks are set by id before it registers:
//!
//! - **added** retains the expression's job in the [`Scheduler`], starting it
//!   for the first observer of that expression, or rejects the observer with
//!   `INVALID_CRON_EXPRESSION`;
//! - **removed** releases it; the job stops with its last observer;
//! - **match** gives each tick to the observers of its expression: an
//!   observer wants a call when its `args.expression` is the call's
//!   `input.expression`.
//!
//! Each fire of a job calls the function once ([`OnTickCaller`]); iii
//! delivers the tick to the matched observers whose filters accept it. The
//! handler returns the tick it is called with, so observers observe the tick.
//! The function is private: only this worker calls it. It has one host per
//! namespace, so every expression fires once. A run asked for by hand is a
//! tick for one observer only ([`Fire::only`]).
//!
//! Each tick starts a trace of its own: what its observers' calls came to is
//! read there ([`crate::went`]).

use std::sync::Arc;

use chrono::DateTime;
use iii_helpers::observability::opentelemetry::trace::FutureExt;
use iii_sdk::errors::Error;
use iii_sdk::runtime::{FunctionRef, IIIConnectionState};
use iii_sdk::{
    AddedHook, CallAction, CallRequest, IIIClient, Match, ObserveRejection, Observer,
    RegisterFunction, RemovedHook,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::activities::{Provider, fire_context};
use crate::bus::new_trace;
use crate::scheduler::{Scheduler, Ticker};
use crate::titles;

pub const ON_TICK_FN: &str = "cron::on-tick";

pub const ON_TICK_DESCRIPTION: &str = "One call per fire of a cron expression. Observe it with args { expression } (UTC; 6 \
     fields: sec min hour day month weekday, a 7th year field is accepted); every observer of \
     that expression receives { expression, scheduled_time, actual_time } once per fire. Only \
     the cron worker calls it.";

/// Rejection codes an observer's `ready()` fails with.
pub mod codes {
    /// The expression does not parse (or is empty).
    pub const INVALID_CRON_EXPRESSION: &str = "INVALID_CRON_EXPRESSION";
}

/// An observer's args. The engine validates them against this schema
/// (`INVALID_ARGS` for a missing or non-string `expression`, or any other
/// field).
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CronArgs {
    /// Cron expression (6-field format: sec min hour day month weekday; a 7th year field is accepted). UTC.
    pub expression: String,
}

/// One fire of an expression: the function's input and what its observers
/// observe.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct CronTick {
    /// The expression that fired, exactly as its observers passed it in args.
    pub expression: String,
    /// The fire's scheduled time: RFC 3339 in UTC with a `+00:00` offset,
    /// whole seconds.
    pub scheduled_time: String,
    /// When the worker fired it: RFC 3339 in UTC with a `+00:00` offset.
    pub actual_time: String,
}

/// What the function is called with.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct Fire {
    #[serde(flatten)]
    pub tick: CronTick,
    /// The one observer it is for, when somebody asked for a run by hand:
    /// the others of its expression do not get it. Never in the output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<String>,
}

/// Sets the hooks of [`ON_TICK_FN`] over `scheduler` by id, then registers
/// it, so the hooks run for every observer.
///
/// `changed` hears of each observer, by its id, once it is added (`true`) or
/// removed; `activities` once the scheduler holds or has released its job.
pub fn register(
    iii: &IIIClient,
    scheduler: Arc<Scheduler>,
    activities: Arc<Provider>,
    changed: Changed,
) -> FunctionRef {
    let hooks = OnTickHooks {
        scheduler,
        activities,
        changed,
    };
    iii.on_observer_added_for(ON_TICK_FN, hooks.clone());
    iii.on_observer_removed_for(ON_TICK_FN, hooks);
    // Each tick goes to the observers of its expression.
    iii.on_observation_match_for(
        ON_TICK_FN,
        Match::predicate(|obs, call| wants(obs.id(), obs.args_value(), &call.input)),
    );

    iii.register_function(
        ON_TICK_FN,
        RegisterFunction::new(on_tick)
            .description(ON_TICK_DESCRIPTION)
            .metadata(titles::metadata(ON_TICK_FN))
            .args_format::<CronArgs>()
            .private(),
    )
}

/// Removes the hooks [`register`] set, once the function is unregistered.
pub fn clear_hooks(iii: &IIIClient) {
    iii.clear_observer_added_for(ON_TICK_FN);
    iii.clear_observer_removed_for(ON_TICK_FN);
    iii.clear_observation_match_for(ON_TICK_FN);
}

/// The function's handler: the tick it is called with is what observers
/// observe.
fn on_tick(fire: Fire) -> Result<CronTick, Error> {
    Ok(fire.tick)
}

/// The match hook's question: do an observer's args and a call's input name
/// the same `expression`, and is the call for it?
fn wants(observer_id: &str, args: &Value, input: &Value) -> bool {
    fn expression(value: &Value) -> Option<&str> {
        value.get("expression")?.as_str()
    }
    expression(args).is_some_and(|wanted| expression(input) == Some(wanted))
        && input
            .get("only")
            .and_then(Value::as_str)
            .is_none_or(|only| only == observer_id)
}

/// Hears of an observer added (`true`) or removed.
pub type Changed = Arc<dyn Fn(&str, bool) + Send + Sync>;

/// The hooks of [`ON_TICK_FN`]: one retained job per observer's expression.
#[derive(Clone)]
pub struct OnTickHooks {
    scheduler: Arc<Scheduler>,
    /// Told after the scheduler holds or has released a job, so the
    /// schedules the control plane sees are the ones that fire.
    activities: Arc<Provider>,
    changed: Changed,
}

impl AddedHook for OnTickHooks {
    async fn on_added(&self, obs: Observer) -> Result<(), ObserveRejection> {
        // Checked by the engine against args_format.
        let CronArgs { expression } = obs.args()?;
        // Retained before the ack: the first fire after the observer becomes
        // active reaches it.
        admit(&self.scheduler, obs.id(), &expression).await?;
        self.activities
            .scheduled(obs.id(), &expression, obs.target())
            .await;
        tracing::info!(observer = %obs.id(), target = %obs.target(), expression = %expression, "cron::on-tick observer added");
        (self.changed)(obs.id(), true);
        Ok(())
    }
}

impl RemovedHook for OnTickHooks {
    async fn on_removed(&self, obs: Observer) {
        if self.scheduler.release(obs.id()).await {
            self.activities.removed(obs.id()).await;
        }
        tracing::info!(observer = %obs.id(), "cron::on-tick observer removed");
        (self.changed)(obs.id(), false);
    }
}

/// Retains the job of `expression` for `observer_id`. An expression that
/// does not parse rejects the observer.
async fn admit(
    scheduler: &Scheduler,
    observer_id: &str,
    expression: &str,
) -> Result<(), ObserveRejection> {
    scheduler
        .retain(observer_id, expression)
        .await
        .map_err(|e| ObserveRejection::new(codes::INVALID_CRON_EXPRESSION, e.to_string()))
}

/// The scheduler's [`Ticker`] in the worker: each tick is one fire-and-forget
/// call of [`ON_TICK_FN`], made only while the function has an active
/// observer.
pub struct OnTickCaller {
    iii: Arc<IIIClient>,
    /// Names the schedule a fire is made for, and learns of each fire.
    activities: Arc<Provider>,
}

impl OnTickCaller {
    pub fn new(iii: Arc<IIIClient>, activities: Arc<Provider>) -> Self {
        Self { iii, activities }
    }
}

impl Ticker for OnTickCaller {
    fn tick(&self, run_id: &str, fire: Fire) -> bool {
        // A tick while the connection is down would wait in the SDK's report
        // buffer and reach its observers with every other one at reconnect:
        // it is skipped, like a fire while the worker is stopped.
        if !self.iii.is_observed(ON_TICK_FN)
            || self.iii.get_connection_state() != IIIConnectionState::Connected
        {
            return false;
        }
        let input = match serde_json::to_value(&fire) {
            Ok(input) => input,
            Err(error) => {
                tracing::error!(expression = %fire.tick.expression, %error, "cron tick did not serialize");
                return false;
            }
        };
        let iii = self.iii.clone();
        let activities = self.activities.clone();
        let trace = new_trace(run_id);
        tokio::spawn(async move {
            let Fire { tick, only } = fire;
            let request = CallRequest {
                action: Some(CallAction::Void),
                ..CallRequest::new(ON_TICK_FN, input)
            };
            // Whatever the observers start from this fire came from the
            // schedule (D46).
            let context = match &only {
                Some(observer_id) => activities.context_of(observer_id),
                None => fire_context(activities.reference_of(&tick.expression).await.as_deref()),
            };
            let call = iii_activity::with_context(&context, iii.call(request))
                .with_context(trace)
                .await;
            if let Err(error) = call {
                tracing::warn!(expression = %tick.expression, %error, "cron::on-tick call failed");
            }
            if let Ok(fired) = DateTime::parse_from_rfc3339(&tick.scheduled_time) {
                activities.fired(&tick.expression, fired.to_utc()).await;
            }
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    use crate::scheduler::tests::recording_scheduler;

    #[test]
    fn args_require_a_string_expression_and_nothing_else() {
        let args: CronArgs = serde_json::from_value(json!({"expression": "0 0 9 * * Mon-Fri"}))
            .expect("expression alone is valid");
        assert_eq!(args.expression, "0 0 9 * * Mon-Fri");
        for bad in [
            json!({}),
            json!({"expression": 5}),
            json!({"expression": "* * * * * *", "condition_function_id": "app::check"}),
        ] {
            assert!(
                serde_json::from_value::<CronArgs>(bad.clone()).is_err(),
                "{bad} must be refused"
            );
        }
    }

    /// What the engine validates observers' args against: `INVALID_ARGS`
    /// before the worker hears of the observer.
    #[test]
    fn args_format_requires_expression_and_denies_unknown_fields() {
        let schema = serde_json::to_value(schemars::schema_for!(CronArgs)).unwrap();
        assert_eq!(schema["required"], json!(["expression"]));
        assert_eq!(schema["additionalProperties"], json!(false));
        assert_eq!(schema["properties"]["expression"]["type"], "string");
    }

    #[test]
    fn the_tick_carries_the_expression_and_both_times() {
        let schema = serde_json::to_value(schemars::schema_for!(CronTick)).unwrap();
        let mut fields: Vec<&String> = schema["properties"].as_object().unwrap().keys().collect();
        fields.sort();
        assert_eq!(fields, ["actual_time", "expression", "scheduled_time"]);
    }

    #[test]
    fn the_handler_returns_the_tick_it_is_called_with() {
        let tick = CronTick {
            expression: "* * * * * *".into(),
            scheduled_time: "2026-10-20T00:00:00+00:00".into(),
            actual_time: "2026-10-20T00:00:00.004+00:00".into(),
        };
        // Whoever observes a run by hand gets a tick like any other.
        for only in [None, Some("o1".to_string())] {
            let fire = Fire {
                tick: tick.clone(),
                only,
            };
            assert_eq!(on_tick(fire).unwrap(), tick);
        }
    }

    /// An observer wants the ticks of the expression in its args, and no
    /// other.
    #[test]
    fn an_observer_wants_the_ticks_of_its_expression() {
        let args = json!({ "expression": "0 0 9 * * Mon-Fri" });
        let tick = |expression: &str| {
            serde_json::to_value(CronTick {
                expression: expression.into(),
                scheduled_time: "2026-10-20T09:00:00+00:00".into(),
                actual_time: "2026-10-20T09:00:00+00:00".into(),
            })
            .unwrap()
        };
        assert!(wants("o1", &args, &tick("0 0 9 * * Mon-Fri")));
        assert!(!wants("o1", &args, &tick("0 0 10 * * Mon-Fri")));
        assert!(!wants("o1", &args, &json!({})));
        // One made by hand is for the observer it was asked of.
        let mut by_hand = tick("0 0 9 * * Mon-Fri");
        by_hand["only"] = json!("o1");
        assert!(wants("o1", &args, &by_hand));
        assert!(!wants("o2", &args, &by_hand));
        assert!(!wants("o1", &json!({}), &json!({})));
        assert!(!wants(
            "o1",
            &json!({ "expression": 5 }),
            &json!({ "expression": 5 })
        ));
    }

    #[tokio::test]
    async fn a_bad_expression_is_rejected_with_invalid_cron_expression() {
        let (scheduler, _ticker) = recording_scheduler();
        for (expression, message) in [
            ("", "Cron expression is required"),
            ("   ", "Cron expression is required"),
            ("not a cron", "invalid cron expression 'not a cron'"),
            ("* * * * *", "invalid cron expression '* * * * *'"),
        ] {
            let rejection = admit(&scheduler, "o1", expression).await.unwrap_err();
            assert_eq!(rejection.code, codes::INVALID_CRON_EXPRESSION);
            assert!(
                rejection.message.contains(message),
                "{expression:?}: {}",
                rejection.message
            );
        }
        assert_eq!(scheduler.job_count().await, 0);
    }

    #[tokio::test]
    async fn an_observer_is_admitted_into_its_expressions_job() {
        let (scheduler, _ticker) = recording_scheduler();
        admit(&scheduler, "o1", "0 0 9 * * Mon-Fri").await.unwrap();
        admit(&scheduler, "o2", "0 0 9 * * Mon-Fri").await.unwrap();
        assert_eq!(scheduler.job_count().await, 1);
        scheduler.shutdown().await;
    }
}
