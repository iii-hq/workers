//! Who makes a call, by what the engine stamps on it: the name of the
//! connection it came over and, on a call that this harness makes for an agent,
//! the agent's session.
//!
//! A worker that asks on somebody's behalf hands on the [`Stamp`] of the call
//! that it answers itself, and [`who`] reads that one the same way.
//!
//! A name is what a program says of itself when it connects: it tells who means
//! to be known, and proves nothing. So `Person` and `Agent` decide what a search
//! shows, never an approval, a secret, a write, or anything the caller could
//! not reach anyway. Only `Worker` is checked against the connection.

use std::future::Future;
use std::time::Duration;

use iii_sdk::InvocationCtx;
use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ask_store::{RelayCaller, is_registrant};
use crate::clients::engine::SESSION_STAMP;
use crate::deps::Deps;

/// How the names of the person's apps begin: the iii app on Android, on
/// iPhone, iPad and Mac, the one for desktops, and a page in a browser, which
/// the ADE is.
const APPS: [&str; 4] = ["ide-android-", "ide-apple-", "iii-desktop-", "browser:"];
/// How the name of the terminal client begins (`harness-tui`).
const TERMINAL: &str = "harness-tui-";
/// The digits a process id has at most.
const PID: usize = 7;
/// How often, and how far apart, a connection is looked for that has not said
/// its name yet: it does so right after it opens.
const LOOKS: usize = 3;
const APART: Duration = Duration::from_millis(50);
const LIST_TIMEOUT_MS: u64 = 2_000;

/// What the engine stamped on a call.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Stamp {
    /// The connection the call came over (`caller.worker_id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_id: Option<String>,
    /// That connection's name (`caller.worker_name`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_name: Option<String>,
    /// The session the call was made for (`__harness_session` of its metadata).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// An observer made the call.
    #[serde(default)]
    pub observer: bool,
}

/// Who a call is from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Caller {
    /// The agent of this session: the harness makes the call for it.
    Agent(String),
    /// The person, through a client of theirs: the console, an iii app or the
    /// terminal.
    Person,
    /// The worker that was asked about. It says itself for whom it calls.
    Worker,
    /// Nobody known here.
    Nobody,
}

impl Stamp {
    /// Of the call being answered.
    pub(crate) fn now() -> Self {
        iii_sdk::current_invocation().map_or_else(Self::default, Self::of)
    }

    fn of(call: InvocationCtx) -> Self {
        let stamped = call.metadata.as_ref().and_then(|m| m.get(SESSION_STAMP));
        // Any stamp says that it is an agent's, also one that names no session.
        let session_id = stamped.map(|id| id.as_str().unwrap_or_default().to_string());
        let caller = call.caller.unwrap_or_default();
        Self {
            worker_id: caller.worker_id,
            worker_name: caller.worker_name,
            session_id,
            observer: call.activation.is_some(),
        }
    }

    /// The connection's name. Its first call can be here before the engine has
    /// the name: then the list of `workers` tells.
    async fn name<Listed: Future<Output = Option<Value>>>(
        &self,
        workers: impl Fn() -> Listed,
    ) -> Option<String> {
        if self.worker_name.is_some() {
            return self.worker_name.clone();
        }
        let connection = self.worker_id.as_deref()?;
        for look in 0..LOOKS {
            if look > 0 {
                tokio::time::sleep(APART).await;
            }
            let listed = workers().await?;
            let mut listed = listed["workers"].as_array().into_iter().flatten();
            let own = listed.find(|worker| worker["id"] == connection);
            if let Some(name) = own.and_then(|worker| worker["name"].as_str()) {
                return Some(name.to_string());
            }
        }
        None
    }
}

/// Whether a connection of this name is a client of the person's.
fn is_the_persons(name: &str) -> bool {
    // `<host>:<process id>` is what the SDK calls a program that gave no name.
    let pid = name.split_once(':').is_some_and(|(_, rest)| {
        (1..=PID).contains(&rest.len()) && rest.bytes().all(|c| c.is_ascii_digit())
    });
    !pid && (name.starts_with(TERMINAL) || APPS.iter().any(|app| name.starts_with(app)))
}

/// Who the call with this `stamp` is from. `worker_of` names a function: the
/// connection that registered it is [`Caller::Worker`], whatever its name.
pub(crate) async fn who(deps: &Deps, stamp: &Stamp, worker_of: Option<&str>) -> Caller {
    let workers = || async move {
        let request = CallRequest {
            function_id: "engine::workers::list".into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(LIST_TIMEOUT_MS),
        };
        deps.iii.call(request).await.ok()
    };
    let registered = |name: String| async move {
        let Some(function_id) = worker_of else {
            return false;
        };
        let caller = RelayCaller {
            worker_id: stamp.worker_id.clone(),
            worker_name: Some(name),
            activation: false,
        };
        let registered = is_registrant(deps, &caller, function_id).await;
        registered.unwrap_or_else(|error| {
            tracing::debug!(%function_id, %error, "could not tell which worker calls");
            false
        })
    };
    decide(stamp, &crate::engine_worker_name(), workers, registered).await
}

/// `own` is the name of this harness's connection, `registered` whether the
/// connection of a name is the worker that was asked about.
async fn decide<Listed, Registered>(
    stamp: &Stamp,
    own: &str,
    workers: impl Fn() -> Listed,
    registered: impl FnOnce(String) -> Registered,
) -> Caller
where
    Listed: Future<Output = Option<Value>>,
    Registered: Future<Output = bool>,
{
    let Some(name) = stamp.name(workers).await else {
        return Caller::Nobody;
    };
    if let Some(session_id) = &stamp.session_id {
        // Only the harness calls for an agent.
        return match name == own {
            true => Caller::Agent(session_id.clone()),
            false => Caller::Nobody,
        };
    }
    if stamp.observer {
        return Caller::Nobody;
    }
    if is_the_persons(&name) {
        return Caller::Person;
    }
    match registered(name).await {
        true => Caller::Worker,
        false => Caller::Nobody,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iii_sdk::protocol::{Activation, Caller as Calling};

    fn named(name: &str) -> Stamp {
        Stamp {
            worker_id: Some("c-1".into()),
            worker_name: Some(name.into()),
            ..Stamp::default()
        }
    }

    /// Where this harness is called `harness-2` and the worker asked about
    /// `store`; the list of workers has `listed`.
    async fn told(stamp: Stamp, listed: Value) -> Caller {
        let workers = || async { Some(json!({ "workers": listed.clone() })) };
        let registered = |name: String| async move { name == "store" };
        decide(&stamp, "harness-2", workers, registered).await
    }

    #[tokio::test]
    async fn the_persons_clients_are_known_by_name_and_nobody_else() {
        for client in [
            "browser:387093df",
            "browser:38709312",
            "ide-android-1a2b-3c4d5e6f",
            "ide-apple-1a2b-3c4d5e6f",
            "iii-desktop-1a2b3c4d",
            "harness-tui-0b0e2c1c-6c1e-4b5e-9a55-0d9f3a1c2b7e",
        ] {
            assert_eq!(told(named(client), json!([])).await, Caller::Person);
        }
        for other in [
            "harness-2",
            "iii-cli:call",
            "fp",
            "browser",
            "browser:4242",
            "ide-tools",
            "ide-android-emulator:812",
            "iii-desktop",
            "harness-tui",
            "sandbox-code-runner:run",
        ] {
            assert_eq!(told(named(other), json!([])).await, Caller::Nobody);
        }
        // Prevents: two lists of the same apps that differ.
        let cockpit = include_str!("../../cockpit/src/dashboard/caller.rs");
        assert!(cockpit.contains(&format!("const APPS: [&str; 4] = {APPS:?};")));
    }

    #[tokio::test]
    async fn an_agents_call_is_one_that_the_harness_makes_for_its_session() {
        let stamped = |name: &str, session: &str| Stamp {
            session_id: Some(session.into()),
            ..named(name)
        };
        for session in ["s_1", ""] {
            let agent = Caller::Agent(session.into());
            assert_eq!(told(stamped("harness-2", session), json!([])).await, agent);
        }
        for other in [
            "harness",
            "browser:387093df",
            "store",
            "sandbox-code-runner:run",
        ] {
            let caller = told(stamped(other, "s_1"), json!([])).await;
            assert_eq!(caller, Caller::Nobody, "{other}");
        }
        // Also when it reaches the function through the agent's observer.
        let observed = Stamp {
            observer: true,
            ..stamped("harness-2", "s_1")
        };
        assert_eq!(told(observed, json!([])).await, Caller::Agent("s_1".into()));
    }

    #[tokio::test]
    async fn a_worker_is_the_one_that_registered_the_function() {
        assert_eq!(told(named("store"), json!([])).await, Caller::Worker);
        for name in ["store", "browser:387093df"] {
            let observed = Stamp {
                observer: true,
                ..named(name)
            };
            assert_eq!(told(observed, json!([])).await, Caller::Nobody, "{name}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_without_a_name_yet_is_looked_for_in_the_list() {
        let unnamed = || Stamp {
            worker_name: None,
            ..named("")
        };
        let row =
            |name: Value| json!([{ "id": "c-2", "name": "store" }, { "id": "c-1", "name": name }]);
        for (name, caller) in [
            (json!("iii-desktop-1a2b3c4d"), Caller::Person),
            (json!("store"), Caller::Worker),
            (Value::Null, Caller::Nobody),
        ] {
            assert_eq!(told(unnamed(), row(name)).await, caller);
        }
        assert_eq!(told(unnamed(), json!([])).await, Caller::Nobody);
        assert_eq!(
            told(Stamp::default(), row(json!("store"))).await,
            Caller::Nobody
        );
    }

    #[test]
    fn a_stamp_is_what_the_engine_says_of_the_call() {
        let call = |metadata: Value| InvocationCtx {
            function_id: "session::search".into(),
            invocation_id: "i_1".into(),
            caller: Some(Calling {
                worker_id: Some("c-1".into()),
                worker_name: Some("harness".into()),
                ..Calling::default()
            }),
            activation: None,
            observe_depth: 0,
            metadata: Some(metadata),
            traceparent: None,
            baggage: None,
        };
        assert_eq!(Stamp::of(call(json!({ "tenant": 1 }))), named("harness"));
        for (stamp, session) in [(json!("s_1"), "s_1"), (json!(true), "")] {
            let stamp = Stamp::of(call(json!({ SESSION_STAMP: stamp })));
            assert_eq!(stamp.session_id.as_deref(), Some(session));
        }
        let mut observed = call(Value::Null);
        observed.activation = Some(Activation {
            observer_id: "o".into(),
            activation_id: None,
        });
        assert!(Stamp::of(observed).observer);
        assert_eq!(Stamp::now(), Stamp::default());
    }
}
