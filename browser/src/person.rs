//! Whom a call is for. What is for people, and a browser profile that is closed
//! to agents, is refused to workers that call for others too, as `iii-cloud`
//! does: to those of `RELAYS`, by name, to calls through an observer, and to
//! calls nobody signs.
//!
//! A name is no proof of a person: a connection chooses its own.

use std::future::Future;
use std::time::Duration;

use iii_sdk::{CallRequest, IIIClient, InvocationCtx};
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use crate::caller;

/// Workers that call whatever function somebody else names, in their own name:
/// their call says nothing of who asked. The same as in `iii-cloud/src/power.rs`,
/// which a test holds this to. `*` ends a name that goes on.
const RELAYS: [&str; 12] = [
    "queue",
    "iii-queue",
    "sandbox-code-runner*",
    "code-runner",
    "fp",
    "harness",
    "mcp-server",
    "bridge",
    "mesh*",
    "http",
    "workflow",
    "cron",
];
/// This worker, when one of its functions calls another over the engine: for
/// whoever called the first.
const THIS_WORKER: &str = "browser";

/// Who a call is from, as far as it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    /// A conversation of the harness.
    Agent,
    /// Somebody who calls for others and doesn't say for whom: a worker of
    /// `RELAYS`, or the engine for whoever set up an observer.
    Relay,
    /// Nobody put a name to it, and the engine knows none.
    Nameless,
    /// Any other connection: a page, the iii app, a program, another worker.
    Other,
}

/// A name can say through what it came (`rbac-proxy:<session>:<name>`): any part
/// of it counts.
pub(crate) fn is_relay(name: &str) -> bool {
    name == THIS_WORKER
        || name.split(':').any(|part| {
            RELAYS.iter().any(|relay| match relay.strip_suffix('*') {
                Some(start) => part.starts_with(start),
                None => part == *relay,
            })
        })
}

/// How often the engine is asked for a name it did not put on the call yet, and
/// how long between: a call sent the moment its connection opened can get here
/// first.
const TRIES: u32 = 4;
const WAIT: Duration = Duration::from_millis(50);

/// The name of the connection `worker_id` in what `workers` answers.
async fn late_name<F>(worker_id: &str, workers: impl Fn() -> F) -> Option<String>
where
    F: Future<Output = Option<Value>>,
{
    for attempt in 0..TRIES {
        if attempt > 0 {
            tokio::time::sleep(WAIT).await;
        }
        let list = workers().await?;
        let name = list
            .get("workers")
            .and_then(Value::as_array)?
            .iter()
            .find(|worker| worker.get("id").and_then(Value::as_str) == Some(worker_id))
            .and_then(|worker| worker.get("name").and_then(Value::as_str))
            .filter(|name| !name.trim().is_empty());
        if let Some(name) = name {
            return Some(name.to_string());
        }
    }
    None
}

/// A call, and who it is from once somebody needs to know.
pub struct Asking {
    /// None when the engine is not between: this worker's own code, a test.
    call: Option<InvocationCtx>,
    agent: bool,
    caller: OnceCell<Caller>,
}

impl Asking {
    /// The running call. Read in the handler's own task, before it waits for
    /// anything.
    pub fn now() -> Self {
        Self {
            call: iii_sdk::current_invocation(),
            agent: caller::is_agent(),
            caller: OnceCell::new(),
        }
    }

    /// What the call says by itself; None when only its name is missing.
    fn says(&self) -> Option<Caller> {
        if self.agent {
            return Some(Caller::Agent);
        }
        let Some(call) = &self.call else {
            return Some(Caller::Other);
        };
        if call.activation.is_some() {
            return Some(Caller::Relay);
        }
        let name = call.caller.as_ref()?.worker_name.as_deref()?;
        Self::named(name)
    }

    fn named(name: &str) -> Option<Caller> {
        if name.trim().is_empty() {
            return None;
        }
        Some(if is_relay(name) {
            Caller::Relay
        } else {
            Caller::Other
        })
    }

    async fn ask<F>(&self, workers: impl Fn() -> F) -> Caller
    where
        F: Future<Output = Option<Value>>,
    {
        let ask = async {
            if let Some(caller) = self.says() {
                return caller;
            }
            let id = self
                .call
                .as_ref()
                .and_then(|call| call.caller.as_ref()?.worker_id.as_deref())
                .filter(|id| !id.is_empty());
            let name = match id {
                Some(id) => late_name(id, workers).await,
                None => None,
            };
            name.as_deref()
                .and_then(Self::named)
                .unwrap_or(Caller::Nameless)
        };
        *self.caller.get_or_init(|| ask).await
    }

    /// Who the call is from. The engine is asked for a missing name, once, so
    /// this is only for where it matters.
    pub async fn caller(&self, iii: &IIIClient) -> Caller {
        self.ask(|| async {
            iii.call(CallRequest::new("engine::workers::list", json!({})))
                .await
                .ok()
        })
        .await
    }

    /// Whether the call is an agent's or made for others: what is closed to
    /// agents is closed to it.
    pub async fn is_for_others(&self, iii: &IIIClient) -> bool {
        self.caller(iii).await != Caller::Other
    }

    /// Whether the call by itself says that it is not. A missing name doesn't,
    /// and the engine is not asked.
    pub fn says_it_is_not(&self) -> bool {
        self.says() == Some(Caller::Other)
    }

    /// Refuse what is a person's to decide.
    pub async fn refuse_for_others(&self, iii: &IIIClient, what: &str) -> Result<(), String> {
        match self.caller(iii).await {
            Caller::Other => Ok(()),
            Caller::Agent => Err(format!("{what} is for a person, not an agent")),
            Caller::Relay | Caller::Nameless => Err(format!(
                "{what} is for a person, and this call doesn't say who it is made for"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn call(name: Option<&str>) -> InvocationCtx {
        InvocationCtx {
            function_id: "browser::snapshot".to_string(),
            invocation_id: "i-1".to_string(),
            caller: Some(iii_sdk::protocol::Caller {
                worker_id: Some("w-1".to_string()),
                worker_name: name.map(str::to_string),
                ..Default::default()
            }),
            activation: None,
            observe_depth: 0,
            metadata: None,
            traceparent: None,
            baggage: None,
        }
    }

    fn asking(call: Option<InvocationCtx>) -> Asking {
        Asking {
            call,
            agent: false,
            caller: OnceCell::new(),
        }
    }

    /// Answers with the name from the `known`th question on, and counts them.
    async fn asked(asking: &Asking, name: &str, known: u32) -> (Caller, u32) {
        let questions = Cell::new(0);
        let caller = asking
            .ask(|| {
                questions.set(questions.get() + 1);
                let name = if questions.get() >= known { name } else { "" };
                let list = json!({ "workers": [
                    { "id": "w-0", "name": "queue" },
                    { "id": "w-1", "name": name }
                ] });
                async move { Some(list) }
            })
            .await;
        (caller, questions.get())
    }

    #[tokio::test]
    async fn whoever_calls_for_others_is_known_by_name() {
        for name in [
            "queue",
            "code-runner",
            "mcp-server",
            "sandbox-code-runner-7",
            "mesh-3",
            "harness",
            "cron",
            "rbac-proxy:s-1:code-runner",
            "browser",
        ] {
            let asking = asking(Some(call(Some(name))));
            assert_eq!(asked(&asking, "", 1).await, (Caller::Relay, 0), "{name}");
        }
    }

    #[tokio::test]
    async fn everybody_else_with_a_name_calls_for_themselves() {
        for name in ["browser:0a1b2c3d", "phone:1f2e", "laptop:4711", "kanban"] {
            let asking = asking(Some(call(Some(name))));
            assert_eq!(asked(&asking, "", 1).await, (Caller::Other, 0), "{name}");
            assert!(asking.says_it_is_not());
        }
        // Not over the engine at all.
        assert_eq!(asked(&asking(None), "", 1).await, (Caller::Other, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn a_name_that_comes_late_counts_like_one_on_the_call() {
        for missing in [None, Some(""), Some("  ")] {
            let page = asking(Some(call(missing)));
            assert!(!page.says_it_is_not());
            assert_eq!(
                asked(&page, "browser:0a1b2c3d", 3).await,
                (Caller::Other, 3)
            );
            // It is asked for once.
            assert_eq!(asked(&page, "", 1).await, (Caller::Other, 0));

            let relay = asking(Some(call(missing)));
            assert_eq!(asked(&relay, "code-runner", 2).await, (Caller::Relay, 2));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn without_any_name_a_call_is_nobodys() {
        let nameless = asking(Some(call(None)));
        assert_eq!(asked(&nameless, "", 1).await, (Caller::Nameless, TRIES));
        // An engine that says nothing is asked no further.
        let questions = Cell::new(0);
        let silent = asking(Some(call(None)))
            .ask(|| {
                questions.set(questions.get() + 1);
                async { None }
            })
            .await;
        assert_eq!((silent, questions.get()), (Caller::Nameless, 1));
        // Nor is there anybody to ask about.
        let mut unsigned = call(None);
        unsigned.caller = None;
        let unsigned = asking(Some(unsigned));
        assert_eq!(asked(&unsigned, "laptop", 1).await, (Caller::Nameless, 0));
    }

    #[tokio::test]
    async fn an_agent_is_one_whoever_passes_its_call_on() {
        for name in [None, Some("browser"), Some("browser:0a1b2c3d")] {
            let agent = Asking {
                call: Some(call(name)),
                agent: true,
                caller: OnceCell::new(),
            };
            assert_eq!(asked(&agent, "laptop", 1).await, (Caller::Agent, 0));
        }
        assert!(caller::as_agent(async { Asking::now().agent }).await);
    }

    /// The list is somebody else's to extend: a relay they know is one here.
    #[test]
    fn every_relay_iii_cloud_knows_is_one_here() {
        let source = include_str!("../../iii-cloud/src/power.rs");
        let list = source
            .split_once("const RELAYS: ")
            .and_then(|(_, rest)| rest.split_once("= ["))
            .and_then(|(_, rest)| rest.split_once("];"))
            .map(|(list, _)| list)
            .expect("the list in iii-cloud/src/power.rs");
        let mut known = 0;
        for line in list.lines().map(str::trim).filter(|l| !l.starts_with("//")) {
            let name = match line.trim_end_matches(',') {
                "" => continue,
                "CRON" => "cron",
                quoted => quoted.trim_matches('"'),
            };
            assert!(RELAYS.contains(&name), "{name}");
            known += 1;
        }
        assert_eq!(known, RELAYS.len());
    }
}
