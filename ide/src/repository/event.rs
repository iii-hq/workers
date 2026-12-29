//! `shell::repository::on-changed`: a clone moved on, or ended.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{
    AddedHook, Call, CallAction, CallRequest, IIIClient, Match, ObserveRejection, Observer,
    RegisterFunction,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::clones::Clones;
use super::status::{CloneStatus, StatusRequest};

pub const ON_CHANGED_FN_ID: &str = "shell::repository::on-changed";

/// The call metadata field naming the one observer a call is for.
const FOR_OBSERVER: &str = "for_observer";

/// Git draws its counters many times a second. How a clone ends is told at
/// once.
const AT_MOST_EVERY: Duration = Duration::from_millis(500);

/// An observer's args: one clone, or all of them.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ChangedArgs {
    /// The clone to observe. The observer gets how it stands at once, also
    /// when it has ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// Runs with each status that is told, at that very moment.
#[cfg(test)]
type OnTold = Box<dyn Fn(&CloneStatus) + Send>;

pub struct Feed {
    /// `None` in unit tests: calls are recorded, not sent.
    iii: Option<IIIClient>,
    told_at: Mutex<HashMap<String, Instant>>,
    #[cfg(test)]
    pub told: Mutex<Vec<CloneStatus>>,
    #[cfg(test)]
    pub on_told: Mutex<Option<OnTold>>,
}

impl Feed {
    pub fn new(iii: Option<IIIClient>) -> Self {
        Self {
            iii,
            told_at: Mutex::new(HashMap::new()),
            #[cfg(test)]
            told: Mutex::new(Vec::new()),
            #[cfg(test)]
            on_told: Mutex::new(None),
        }
    }

    fn told_at(&self) -> MutexGuard<'_, HashMap<String, Instant>> {
        self.told_at.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `at_once` for what nobody may miss; the rest is left out when
    /// something was told just before.
    pub fn tell(&self, status: &CloneStatus, at_once: bool) {
        let now = Instant::now();
        {
            let mut told_at = self.told_at();
            let before = told_at.get(&status.id);
            if !at_once && before.is_some_and(|before| now - *before < AT_MOST_EVERY) {
                return;
            }
            told_at.insert(status.id.clone(), now);
        }
        #[cfg(test)]
        {
            self.told.lock().unwrap().push(status.clone());
            if let Some(on_told) = &*self.on_told.lock().unwrap() {
                on_told(status);
            }
        }
        if let Some(iii) = &self.iii
            && iii.is_observed(ON_CHANGED_FN_ID)
        {
            call(iii, status, None);
        }
    }

    pub fn forget(&self, id: &str) {
        self.told_at().remove(id);
    }
}

fn call(iii: &IIIClient, status: &CloneStatus, observer: Option<&str>) {
    let Ok(payload) = serde_json::to_value(status) else {
        return;
    };
    let request = CallRequest {
        function_id: ON_CHANGED_FN_ID.to_string(),
        payload,
        action: Some(CallAction::Void),
        timeout_ms: None,
    };
    let metadata = observer.map(|id| json!({ FOR_OBSERVER: id }));
    let iii = iii.clone();
    tokio::spawn(async move {
        let result = match metadata {
            Some(metadata) => iii.call(request.metadata(metadata)).await,
            None => iii.call(request).await,
        };
        if let Err(error) = result {
            tracing::warn!(%error, "{ON_CHANGED_FN_ID} call failed");
        }
    });
}

/// Whether observer `id`, with `args`, takes `call`.
fn wants(id: &str, args: &Value, call: &Call) -> bool {
    let only = call
        .metadata
        .as_ref()
        .and_then(|m| m.get(FOR_OBSERVER)?.as_str());
    if only.is_some_and(|only| only != id) {
        return false;
    }
    match args.get("id").and_then(Value::as_str) {
        Some(clone) => call.input.get("id").and_then(Value::as_str) == Some(clone),
        None => true,
    }
}

#[derive(Clone)]
struct Source {
    iii: IIIClient,
    clones: Clones,
}

impl AddedHook for Source {
    async fn on_added(&self, obs: Observer) -> Result<(), ObserveRejection> {
        let args: ChangedArgs = obs.args()?;
        if args.id.is_none() {
            return Ok(());
        }
        let source = self.clone();
        // A call made before the observer is active does not reach it.
        tokio::spawn(async move {
            if obs.accepted().await.is_ok()
                && let Ok(status) = source.clones.status(&StatusRequest { id: args.id })
                && let [status] = &status.clones[..]
            {
                call(&source.iii, status, Some(obs.id()));
            }
        });
        Ok(())
    }
}

pub fn register(iii: &IIIClient, clones: &Clones) {
    let source = Source {
        iii: iii.clone(),
        clones: clones.clone(),
    };
    iii.on_observer_added_for(ON_CHANGED_FN_ID, source)
        .on_observation_match_for(
            ON_CHANGED_FN_ID,
            Match::predicate(|obs, call| wants(obs.id(), obs.args_value(), call)),
        );
    iii.register_function(
        ON_CHANGED_FN_ID,
        RegisterFunction::new(|event: CloneStatus| Ok::<_, Error>(event))
            .description(
                "Called when a clone of shell::repository::clone moves on or ends; observers \
                 receive all of its status, as shell::repository::status gives it, at most twice \
                 a second and at once when its state changes. Observe with args { id } for one \
                 clone, which also gives how it stands right away, or without args for all. \
                 `revision` grows with every change.",
            )
            .args_format::<ChangedArgs>()
            .private(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_observer_gets_its_clone_and_what_is_meant_for_it() {
        let to = |observer: Option<&str>| Call {
            function_id: ON_CHANGED_FN_ID.into(),
            input: json!({ "id": "clone-1" }),
            metadata: observer.map(|id| json!({ "for_observer": id })),
            ..Call::default()
        };
        let (all, mine, other) = (json!({}), json!({ "id": "clone-1" }), json!({ "id": "x" }));
        assert!(wants("a", &all, &to(None)));
        assert!(wants("a", &mine, &to(None)));
        assert!(!wants("a", &other, &to(None)));
        assert!(wants("a", &mine, &to(Some("a"))));
        assert!(!wants("b", &mine, &to(Some("a"))) && !wants("b", &all, &to(Some("a"))));
    }
}
