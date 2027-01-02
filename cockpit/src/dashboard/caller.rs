//! Who is calling.
//!
//! The harness marks the calls it makes for an agent with the agent's chat,
//! in metadata that agents cannot write. Any other call is told by the name
//! that the engine has for the caller's connection. The person is only who has
//! the name of one of the person's apps: whoever is not known is not shown as
//! the person, nor let in where only the person may.
//!
//! A name is what a program says of itself when it connects. It tells who
//! means to be known from who does not, and proves nothing: whoever reaches
//! the engine can take an app's.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use iii_sdk::InvocationCtx;
use serde_json::{Value, json};

use crate::dashboard::bus::{Bus, Outgoing};
use crate::dashboard::model::{By, DeviceName, Who};
use crate::dashboard::refusal::{FORBIDDEN, Refusal, bad_op};

/// What the harness writes in the metadata of a call it makes for an agent.
const STAMP: &str = "__harness_session";
/// How the names of the person's apps begin: the iii app on Android, on
/// iPhone, iPad and Mac, the one for desktops, and a page in a browser, which
/// the ADE is. The voice worker knows them by the same (`voice/src/screens.rs`).
const APPS: [&str; 4] = ["ide-android-", "ide-apple-", "iii-desktop-", "browser:"];
/// The workers that run an agent's code, and the iii CLI. What they run may
/// have a name of its own after a colon: `sandbox-code-runner:run`,
/// `iii-cli:call`.
const AGENTS: [&str; 3] = ["code-runner", "sandbox-code-runner", "iii-cli"];
/// Who runs what somebody wrote down before, step by step or, as the engine for
/// an observer, when something happens: nothing of that opens by itself in front
/// of the person.
const SCRIPTS: [&str; 4] = ["code-runner", "sandbox-code-runner", "fp", "iii-engine"];
/// The digits a process id has at most.
const PID: usize = 7;
/// The harness of a chat is known quickly or not at all: nobody waits for it.
pub const ASK: Duration = Duration::from_secs(2);
/// How often, and how far apart, a connection is looked for that has not said
/// its name yet: it does so right after it opens.
const LOOKS: usize = 3;
const APART: Duration = Duration::from_millis(50);
/// Characters in a chat's id.
const MAX_SESSION: usize = 200;
/// Connections whose device is remembered, and chats whose harness is: both
/// come and go for as long as the worker runs.
const MOST: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    pub who: Who,
    /// The agent's chat, as far as it is known.
    pub session: Option<String>,
    /// The name of a worker that calls for itself.
    pub worker: Option<String>,
}

impl Caller {
    /// An agent by its mark, or because it says its chat. `None`: neither. What
    /// is no chat's id only says that it is one: the harness of its shell may
    /// have filled it in, so a refusal would leave the agent without the call.
    fn marked(metadata: Option<&Value>, said: Option<&str>) -> Result<Option<Self>, Refusal> {
        let said = said.map(str::trim).filter(|said| !said.is_empty());
        let stamp = metadata.map_or(&Value::Null, |metadata| &metadata[STAMP]);
        if let (Some(stamped), Some(said)) = (stamp.as_str(), said)
            && stamped != said
        {
            return Err(bad_op(
                "session_id is another chat's; leave it out, yours is known",
            ));
        }
        Ok((!stamp.is_null() || said.is_some()).then(|| Self {
            who: Who::Agent,
            session: stamp
                .as_str()
                .or(said.filter(|said| is_id(said)))
                .map(str::to_string),
            worker: None,
        }))
    }

    /// Who asks for something to be opened, over a connection called `name`. A
    /// worker that says a chat does it for that one, and is still itself.
    fn asking(
        metadata: Option<&Value>,
        name: Option<&str>,
        said: Option<&str>,
    ) -> Result<Self, Refusal> {
        let marked = Self::marked(metadata, said)?;
        if is_a_script(name) {
            return Err(forbidden("call it yourself, and not from a script"));
        }
        let stamped = metadata.is_some_and(|metadata| !metadata[STAMP].is_null());
        if let Some(agent) = marked.clone().filter(|_| stamped) {
            return Ok(agent);
        }
        let session = marked.as_ref().and_then(|marked| marked.session.clone());
        match (who(name), name) {
            (Who::Person, _) => Err(forbidden("the iii app opens what the person presses")),
            (Who::Worker, Some(name)) => Ok(Self {
                who: Who::Worker,
                session,
                worker: Some(name.to_string()),
            }),
            (who, _) => Ok(marked.unwrap_or(Self {
                who,
                session,
                worker: None,
            })),
        }
    }

    /// Who arranges what is the person's, over a connection called `name`: the
    /// person, or an agent itself. Who says a chat is its agent, as everywhere
    /// here: some agents call over the connection of a worker. `None`: a worker, or
    /// what somebody wrote down before, also when an agent had it run.
    fn arranging(
        metadata: Option<&Value>,
        name: Option<&str>,
        said: Option<&str>,
    ) -> Result<Option<Self>, Refusal> {
        let marked = Self::marked(metadata, said)?;
        if is_a_script(name) {
            return Ok(None);
        }
        let named = || {
            let who = who(name);
            (who != Who::Worker).then_some(Self {
                who,
                session: None,
                worker: None,
            })
        };
        Ok(marked.or_else(named))
    }

    /// The mark for a call made on this caller's behalf: a worker that keeps
    /// something from agents keeps it from them here too.
    pub fn mark(&self) -> Option<Value> {
        let session = self.session.as_ref().map_or(json!(true), |id| json!(id));
        (self.who == Who::Agent).then(|| json!({ STAMP: session }))
    }
}

fn is_id(said: &str) -> bool {
    said.chars().count() <= MAX_SESSION && !said.contains(char::is_whitespace)
}

fn forbidden(instead: &str) -> Refusal {
    Refusal::new(
        FORBIDDEN,
        format!("cockpit::open is for agents and workers: {instead}"),
    )
}

fn is_a_script(name: Option<&str>) -> bool {
    let program = name.and_then(|name| name.split(':').next());
    program.is_some_and(|program| SCRIPTS.contains(&program))
}

/// Whether the connection called `name` is one of the person's apps.
pub fn is_an_app(name: &str) -> bool {
    who(Some(name)) == Who::Person
}

/// Who a connection called `name` is.
fn who(name: Option<&str>) -> Who {
    let Some(name) = name else {
        return Who::Worker;
    };
    let (program, rest) = name.split_once(':').unwrap_or((name, ""));
    // `<host>:<process id>` is what the SDK calls a program that gave no name.
    // `iii call` is one when telemetry is off, and so is a script. A person
    // types the first now and then; an agent does all day.
    let pid = (1..=PID).contains(&rest.len()) && rest.bytes().all(|c| c.is_ascii_digit());
    if AGENTS.contains(&program) || pid {
        Who::Agent
    } else if APPS.iter().any(|app| name.starts_with(app)) {
        Who::Person
    } else {
        Who::Worker
    }
}

/// Knows who calls, which harness each chat runs in, and on which device each of
/// the person's apps does.
pub struct Callers {
    bus: Arc<dyn Bus>,
    harnesses: Mutex<HashMap<String, String>>,
    /// By the name of the app's connection, each with when it said so last.
    devices: Mutex<HashMap<String, (Instant, DeviceName)>>,
}

impl Callers {
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        Self {
            bus,
            harnesses: Mutex::default(),
            devices: Mutex::default(),
        }
    }

    /// Of the call being served, which says `session_id`.
    pub async fn now(&self, said: Option<&str>) -> Result<Caller, Refusal> {
        let call = iii_sdk::current_invocation();
        let metadata = call.as_ref().and_then(|call| call.metadata.as_ref());
        if let Some(agent) = Caller::marked(metadata, said)? {
            return Ok(agent);
        }
        let name = self.name_behind(call).await;
        let who = who(name.as_deref());
        Ok(Caller {
            who,
            session: None,
            worker: name.filter(|_| who == Who::Worker),
        })
    }

    /// Who asks for something to be opened, in the call being served.
    pub async fn asking(&self, said: Option<&str>) -> Result<Caller, Refusal> {
        let call = iii_sdk::current_invocation();
        let metadata = call.as_ref().and_then(|call| call.metadata.clone());
        let name = self.name_behind(call).await;
        Caller::asking(metadata.as_ref(), name.as_deref(), said)
    }

    /// Who arranges what is the person's, in the call being served, and the name
    /// of the connection when it is one of their apps. `None`: nobody who may.
    pub async fn arranging(
        &self,
        said: Option<&str>,
    ) -> Result<Option<(Caller, Option<String>)>, Refusal> {
        let call = iii_sdk::current_invocation();
        let metadata = call.as_ref().and_then(|call| call.metadata.clone());
        let name = self.name_behind(call).await;
        let caller = Caller::arranging(metadata.as_ref(), name.as_deref(), said)?;
        Ok(caller.map(|caller| {
            let app = name.filter(|_| caller.who == Who::Person);
            (caller, app)
        }))
    }

    /// The app that makes the call being served says that it runs on `device`.
    /// What it does next without saying it is done there.
    pub async fn runs_on(&self, device: DeviceName) {
        let name = self.name_behind(iii_sdk::current_invocation()).await;
        if let Some(app) = name.filter(|name| is_an_app(name)) {
            self.app_runs_on(app, device);
        }
    }

    fn app_runs_on(&self, app: String, device: DeviceName) {
        let mut known = self.devices.lock().unwrap_or_else(PoisonError::into_inner);
        // An app that is in use says it every minute, so the one that said it
        // longest ago is one that left.
        if known.len() >= MOST && !known.contains_key(&app) {
            let oldest = known.iter().min_by_key(|(_, (said, _))| *said);
            if let Some(oldest) = oldest.map(|(app, _)| app.clone()) {
                known.remove(&oldest);
            }
        }
        known.insert(app, (Instant::now(), device));
    }

    /// The device that the app called `app` said it runs on, since this worker
    /// started.
    pub fn device_of(&self, app: &str) -> Option<DeviceName> {
        let known = self.devices.lock().unwrap_or_else(PoisonError::into_inner);
        known.get(app).map(|(_, device)| device.clone())
    }

    async fn name_behind(&self, call: Option<InvocationCtx>) -> Option<String> {
        let caller = call.and_then(|call| call.caller).unwrap_or_default();
        match (caller.worker_name, caller.worker_id) {
            (None, Some(connection)) => self.name_of(&connection).await,
            (name, _) => name,
        }
    }

    /// The name of a connection that had none when it called: the first call of
    /// a program can overtake its name, and the Rust SDK sends it before. The
    /// engine lists the connections that say their process id, which a phone's
    /// does not. One that stays without a name is nobody known here; the voice
    /// worker, whose question is whether a person's screen asks, takes it for one.
    async fn name_of(&self, connection: &str) -> Option<String> {
        for look in 0..LOOKS {
            if look > 0 {
                tokio::time::sleep(APART).await;
            }
            let ask = Outgoing::new("engine::workers::list", json!({}), ASK);
            let answer = self.bus.call(ask).await.ok()?;
            let mut workers = answer["workers"].as_array().into_iter().flatten();
            let own = workers.find(|worker| worker["id"] == connection);
            if let Some(name) = own.and_then(|worker| worker["name"].as_str()) {
                return Some(name.to_string());
            }
        }
        None
    }

    /// `caller` as a change names it, on `device`.
    pub async fn by(&self, caller: &Caller, device: Option<DeviceName>) -> By {
        let harness = match &caller.session {
            Some(session) => self.harness(session).await,
            None => None,
        };
        By {
            kind: caller.who,
            device,
            session_id: caller.session.clone(),
            harness,
        }
    }

    async fn harness(&self, session: &str) -> Option<String> {
        let known = || {
            self.harnesses
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        if let Some(harness) = known().get(session) {
            return Some(harness.clone());
        }
        let ask = Outgoing::new("session::get", json!({ "session_id": session }), ASK);
        let answer = self.bus.call(ask).await.ok()?;
        let harness = harness_of(&answer["meta"])?;
        let mut known = known();
        if known.len() >= MOST {
            known.clear();
        }
        known.insert(session.to_string(), harness.clone());
        Some(harness)
    }
}

/// The harness of a chat, as `session-manager` reads it. `None`: there is no
/// such chat.
pub fn harness_of(meta: &Value) -> Option<String> {
    let meta = meta.as_object()?;
    let text = |value: Option<&Value>| {
        let text = value?.as_str()?;
        (!text.is_empty()).then(|| text.to_string())
    };
    let agent = || text(meta.get("metadata")?.get("agent"));
    let harness = text(meta.get("harness")).or_else(agent);
    Some(harness.unwrap_or_else(|| "iii".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked(metadata: Value, said: Option<&str>) -> Result<Option<Caller>, Refusal> {
        Caller::marked(Some(&metadata), said)
    }

    #[test]
    fn an_agent_is_one_by_its_mark_or_by_saying_its_chat() {
        let mark = json!({ "__harness_session": "s-1" });
        for said in [None, Some("s-1"), Some("")] {
            let caller = marked(mark.clone(), said).unwrap().unwrap();
            assert_eq!(caller.who, Who::Agent);
            assert_eq!(caller.session.as_deref(), Some("s-1"));
            assert_eq!(caller.mark(), Some(mark.clone()));
        }
        assert!(marked(mark, Some("s-2")).is_err(), "nobody is another chat");
        let nameless = marked(json!({ "__harness_session": true }), None);
        let nameless = nameless.unwrap().unwrap();
        assert_eq!((nameless.who, &nameless.session), (Who::Agent, &None));
        assert_eq!(nameless.mark(), Some(json!({ "__harness_session": true })));

        let said = marked(json!({ "other": 1 }), Some(" s-3 "));
        let said = said.unwrap().unwrap();
        assert_eq!(said.who, Who::Agent);
        assert_eq!(said.session.as_deref(), Some("s-3"));
        for nothing in [None, Some(""), Some(" ")] {
            assert_eq!(marked(json!({}), nothing).unwrap(), None);
        }
        for odd in ["two words".to_string(), "x".repeat(201)] {
            let said = marked(json!({}), Some(&odd)).unwrap().unwrap();
            assert_eq!((said.who, said.session), (Who::Agent, None));
            assert!(marked(json!({ "__harness_session": "s-1" }), Some(&odd)).is_err());
        }
    }

    #[test]
    fn who_asks_for_something_to_be_opened_is_who_the_engine_says() {
        let of = |metadata: Value, name: &str, said: Option<&str>| {
            Caller::asking(Some(&metadata), Some(name), said)
        };
        let caller = |who, session: Option<&str>, worker: Option<&str>| Caller {
            who,
            session: session.map(str::to_string),
            worker: worker.map(str::to_string),
        };
        let mark = json!({ "__harness_session": "s-1" });
        let agent = Ok(caller(Who::Agent, Some("s-1"), None));
        assert_eq!(of(mark.clone(), "harness", None), agent);
        assert_eq!(of(mark.clone(), "harness", Some("s-1")), agent);
        assert!(of(mark.clone(), "harness", Some("s-2")).is_err());
        assert_eq!(of(json!({}), "iii-cli:call", Some("s-1")), agent);
        let nobodys = Ok(caller(Who::Agent, None, None));
        assert_eq!(of(json!({}), "iii-cli:call", None), nobodys);

        for said in [None, Some("s-1")] {
            let kanban = Ok(caller(Who::Worker, said, Some("kanban")));
            assert_eq!(of(json!({}), "kanban", said), kanban);
        }
        let unnamed = Caller::asking(None, None, Some("s-1"));
        assert_eq!(unnamed, agent);
        let unnamed = Caller::asking(None, None, None);
        assert_eq!(unnamed, Ok(caller(Who::Worker, None, None)));

        for name in [
            "iii-desktop-1a2b3c4d",
            "code-runner",
            "sandbox-code-runner:run",
            "fp",
            "iii-engine",
        ] {
            for metadata in [json!({}), mark.clone()] {
                // An app carries no mark.
                if name.starts_with("iii-desktop-") && metadata == mark {
                    continue;
                }
                let refused = of(metadata, name, Some("s-1")).unwrap_err();
                assert_eq!(refused.code, FORBIDDEN, "{name}");
            }
        }
    }

    #[test]
    fn only_the_person_and_an_agent_itself_arrange_what_is_the_persons() {
        let of = |metadata: Value, name: Option<&str>, said: Option<&str>| {
            let caller = Caller::arranging(Some(&metadata), name, said).unwrap();
            caller.map(|caller| (caller.who, caller.session))
        };
        let mark = json!({ "__harness_session": "s-1" });
        let agent = Some((Who::Agent, Some("s-1".to_string())));
        assert_eq!(of(mark.clone(), Some("harness"), None), agent);
        assert_eq!(of(mark.clone(), None, None), agent);
        for name in ["iii-cli:call", "my-computer:309794"] {
            assert_eq!(of(json!({}), Some(name), Some("s-1")), agent);
            assert_eq!(of(json!({}), Some(name), None), Some((Who::Agent, None)));
        }
        for app in ["iii-desktop-1a2b3c4d", "ide-android-884bb31224de-2d89d0a8"] {
            assert_eq!(of(json!({}), Some(app), None), Some((Who::Person, None)));
        }
        for worker in [Some("kanban"), Some("cockpit"), None] {
            assert_eq!(of(json!({}), worker, None), None, "{worker:?}");
            assert_eq!(of(json!({}), worker, Some("s-1")), agent, "{worker:?}");
        }
        // What an agent has run is no agent, whatever it says.
        for script in ["code-runner", "sandbox-code-runner:run", "fp", "iii-engine"] {
            for metadata in [json!({}), mark.clone()] {
                assert_eq!(of(metadata, Some(script), Some("s-1")), None, "{script}");
            }
        }
        let other = Caller::arranging(Some(&mark), Some("harness"), Some("s-2"));
        assert!(other.is_err(), "nobody is another chat");
    }

    #[test]
    fn of_many_apps_the_one_that_was_silent_longest_is_forgotten() {
        use crate::dashboard::bus::{Answer, Event};
        use iii_sdk::errors::Error;

        struct Nobody;
        impl Bus for Nobody {
            fn call(&self, _: Outgoing) -> Answer<'_, Result<Value, Error>> {
                unreachable!("nothing is called")
            }
            fn emit(&self, _: Event) {}
        }
        let callers = Callers::new(Arc::new(Nobody));
        let says = |app: usize| {
            let device = DeviceName {
                id: format!("d{app}"),
                name: "Ana's".to_string(),
            };
            callers.app_runs_on(format!("iii-desktop-{app}"), device);
            // Two at one moment would be as old as one another.
            std::thread::sleep(Duration::from_micros(1));
        };
        let known = |app: usize| callers.device_of(&format!("iii-desktop-{app}"));
        (0..MOST).for_each(says);
        says(0);
        (MOST..MOST + 5).for_each(says);
        assert_eq!(known(0).unwrap().id, "d0", "it said it again since");
        assert!((1..=5).all(|app| known(app).is_none()));
        assert!((6..MOST + 5).all(|app| known(app).is_some()));
    }

    /// The names an engine 0.28.1 has for each of them.
    #[test]
    fn the_person_is_only_who_has_the_name_of_an_app() {
        for (name, is) in [
            ("ide-android-884bb31224de-2d89d0a8", Who::Person),
            ("ide-apple-1a2b3c4d-9f8e7d6c", Who::Person),
            ("iii-desktop-1a2b3c4d", Who::Person),
            ("browser:387093df", Who::Person),
            ("browser:38709312", Who::Person),
            // `iii call`, with telemetry and without.
            ("iii-cli:call", Who::Agent),
            ("my-computer:309794", Who::Agent),
            ("browser:4194304", Who::Agent),
            ("ide-android-emulator:812", Who::Agent),
            ("code-runner", Who::Agent),
            ("sandbox-code-runner:run", Who::Agent),
            ("cron", Who::Worker),
            ("ide", Who::Worker),
            ("ide-tools", Who::Worker),
            ("iii-desktop", Who::Worker),
            ("browser", Who::Worker),
            ("code-runner-tests", Who::Worker),
            // What an observer calls.
            ("iii-engine", Who::Worker),
            ("", Who::Worker),
        ] {
            assert_eq!(who(Some(name)), is, "{name}");
        }
        assert_eq!(who(None), Who::Worker);
    }

    #[test]
    fn a_chat_runs_in_the_harness_its_record_names() {
        let of = |meta: Value| harness_of(&meta);
        assert_eq!(of(json!({ "harness": "codex" })).as_deref(), Some("codex"));
        let before = json!({ "metadata": { "agent": "claude-code" } });
        assert_eq!(of(before).as_deref(), Some("claude-code"));
        assert_eq!(of(json!({ "harness": "" })).as_deref(), Some("iii"));
        assert_eq!(of(Value::Null), None);
    }
}
