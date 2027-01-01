//! The two functions a member's machine reaches, and what it is told.
//!
//! [`HELLO`] takes the machine's token, has `identity` check it, and
//! remembers the engine connection it came over; [`CALL`] runs a function for
//! a connection that said hello. The connection's id comes from the engine,
//! outside the payload, so nobody can claim another's. A machine says hello
//! again every few seconds, so a token that no longer holds is noticed, and
//! `identity::on-change` drops the machines of who left at once.
//!
//! What is new is called on each connected machine ([`Door::tell`]).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

use iii_chat_protocol::api::{
    self, Answer, CALL, Call, HELLO, HELLO_EVERY_SECS, HOST_HELLO, Hello, Member, Proof, Welcome,
};
use iii_chat_protocol::{ChatError, PROTOCOL, Res};
use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::identity::{self, NOT_A_MEMBER, Team, Verified};
use crate::now_ms;
use crate::service::{Caller, Push, Service};

/// The code of a call over a connection that did not say hello, or said it to
/// a server that restarted since.
pub const HELLO_FIRST: &str = "TEAM_HELLO_FIRST";
/// The code of a hello from the machine the chat is on, while that is off.
pub const HOST_IS_OFF: &str = "HOST_IS_OFF";
pub const STATUS: &str = "chat-server::status";
const ON_TEAM_CHANGE: &str = "chat-server::on-team-change";
const GONE_AFTER: Duration = Duration::from_secs(3 * HELLO_EVERY_SECS + 10);
const TEAM_EVERY: Duration = Duration::from_secs(60);
/// How often it is looked who came and went. How often that is told, the service says.
const PEOPLE_EVERY: Duration = Duration::from_secs(1);

struct Seat {
    name: String,
    /// The machine as `identity` knows it.
    member_machine: Option<String>,
    /// The machine as the chat knows it, once it proved which one it is.
    machine: Option<String>,
    sink: String,
    /// It hears who is active and what people say of themselves.
    people: bool,
    heard: Instant,
}

impl Seat {
    fn caller(&self) -> Caller {
        Caller {
            name: self.name.clone(),
            machine: self.machine.clone(),
            door: self.member_machine.clone(),
        }
    }
}

pub struct Door {
    iii: Arc<IIIClient>,
    service: Arc<Service>,
    seats: Mutex<HashMap<String, Seat>>,
    team: RwLock<Team>,
    host_can_chat: AtomicBool,
    boot: String,
}

pub fn coded(error: ChatError) -> Error {
    Error::Remote {
        code: error.code,
        message: error.message,
        stacktrace: None,
    }
}

/// The connection of the call being handled, as the engine names it.
fn connection() -> Res<String> {
    iii_sdk::current_invocation()
        .and_then(|call| call.caller?.worker_id)
        .ok_or_else(|| {
            ChatError::new(
                "OLD_ENGINE",
                "The engine does not say who is calling. It must be 0.25 or newer.",
            )
        })
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Status {
    pub members: usize,
    /// Members who opened the chat at least once.
    pub people: usize,
    pub connected_machines: usize,
    pub conversations: usize,
    pub messages: u64,
    pub files: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Empty {}

impl Door {
    pub fn new(iii: Arc<IIIClient>, service: Arc<Service>, host_can_chat: bool) -> Arc<Self> {
        Arc::new(Self {
            host_can_chat: host_can_chat.into(),
            boot: iii_chat_protocol::b64(&iii_chat_protocol::random::<12>()),
            iii,
            service,
            seats: Mutex::default(),
            team: RwLock::default(),
        })
    }

    fn host_can_chat(&self) -> bool {
        self.host_can_chat.load(Ordering::Relaxed)
    }

    /// Lets the person of this machine in, or closes the connections they have.
    pub async fn let_host_chat(&self, can: bool) {
        if self.host_can_chat.swap(can, Ordering::Relaxed) == can {
            return;
        }
        if let Err(error) = self.refresh().await {
            tracing::warn!(%error, "the team could not be read; it is read again within a minute");
        }
    }

    fn seats(&self) -> MutexGuard<'_, HashMap<String, Seat>> {
        let mut seats = self.seats.lock().unwrap_or_else(|p| p.into_inner());
        seats.retain(|_, seat| seat.heard.elapsed() < GONE_AFTER);
        seats
    }

    /// Reads the team again, drops the connections of who left, tells the rest.
    pub async fn refresh(&self) -> Res<()> {
        let mut team = identity::team(&self.iii).await?;
        if let Some(host) = team.host.clone().filter(|_| self.host_can_chat()) {
            team.members.push(Member {
                display_name: host.clone(),
                name: host,
                avatar_url: None,
                active: true,
                admin: true,
                joined_at: None,
            });
        }
        let active: Vec<&str> = team
            .members
            .iter()
            .filter(|m| m.active)
            .map(|m| m.name.as_str())
            .collect();
        self.seats().retain(|_, seat| {
            active.contains(&seat.name.as_str())
                && seat
                    .member_machine
                    .as_ref()
                    .is_none_or(|m| team.machines.is_empty() || team.machines.contains(m))
        });
        let pushes = self.service.set_team(team.members.clone())?;
        *self.team.write().unwrap_or_else(|p| p.into_inner()) = team;
        self.tell(pushes).await;
        Ok(())
    }

    /// The person of this machine, when the configuration lets them in.
    async fn host(&self) -> Res<Verified> {
        if !self.host_can_chat() {
            return Err(ChatError::new(
                HOST_IS_OFF,
                "The team's chat is on this machine. To use it from here, turn on `host_can_chat` in the chat-server settings.",
            ));
        }
        let host = identity::team(&self.iii).await?.host.ok_or_else(|| {
            ChatError::new(
                "NO_TEAM",
                "Set the team up first: call identity::team::setup with your name and this engine's address.",
            )
        })?;
        Ok(Verified {
            name: host,
            machine: None,
        })
    }

    /// A member's machine says hello with its token.
    pub async fn hello(&self, hello: Hello) -> Res<Welcome> {
        let who = if hello.token.is_empty() {
            Err(ChatError::new(NOT_A_MEMBER, "A member brings a token."))
        } else {
            identity::verify(&self.iii, &hello.token).await
        };
        self.seat(hello, who).await
    }

    /// Who works at this machine says hello. Only what is connected to this engine itself reaches this one.
    pub async fn host_hello(&self, hello: Hello) -> Res<Welcome> {
        let who = self.host().await;
        self.seat(hello, who).await
    }

    async fn seat(&self, hello: Hello, who: Res<Verified>) -> Res<Welcome> {
        let connection = connection()?;
        if hello.protocol != PROTOCOL {
            return Err(ChatError::new(
                "OTHER_VERSION",
                "chat-client and the team's chat-server speak different versions. Update both.",
            ));
        }
        let sink = api::sink(&hello.client)
            .ok_or_else(|| ChatError::invalid("client is a uuid of this connection"))?;
        let verified = match who {
            Ok(verified) => verified,
            Err(error) => {
                if matches!(error.code.as_str(), NOT_A_MEMBER | HOST_IS_OFF) {
                    self.seats().remove(&connection);
                }
                return Err(error);
            }
        };
        // Nothing, or what the proxy gives this very machine: another's would send its events elsewhere.
        let given = verified.machine.as_deref().map(api::member_prefix);
        let sink = match hello.prefix.filter(|prefix| !prefix.is_empty()) {
            None => sink,
            Some(prefix) if Some(&prefix) == given.as_ref() => format!("{prefix}::{sink}"),
            Some(_) => return Err(ChatError::untrusted("this prefix is of another machine")),
        };
        let known = {
            let team = self.team.read().unwrap_or_else(|p| p.into_inner());
            team.members
                .iter()
                .any(|m| m.name == verified.name && m.active)
        };
        if !known {
            // Joined a moment ago.
            self.refresh().await?;
        }
        let now = now_ms();
        let machine = hello
            .proof
            .as_ref()
            .map(|proof| {
                Proof::check(proof, &hello.client, now, |machine| {
                    self.service.machine_key(&verified.name, machine)
                })
            })
            .transpose()?;
        let seat = Seat {
            name: verified.name.clone(),
            member_machine: verified.machine,
            machine: machine.clone(),
            sink,
            people: hello.features.iter().any(|f| f == api::PEOPLE),
            heard: Instant::now(),
        };
        self.service.came_in(&seat.caller())?;
        self.seats().insert(connection, seat);
        Ok(Welcome {
            name: verified.name,
            protocol: PROTOCOL,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            boot: self.boot.clone(),
            now,
            machine,
            max_file_bytes: self.service.max_file_bytes,
            features: vec![api::UNKNOWN.to_owned(), api::PEOPLE.to_owned()],
        })
    }

    pub async fn call(&self, call: Call) -> Res<Answer> {
        let connection = connection()?;
        let caller = self
            .seats()
            .get(&connection)
            .map(Seat::caller)
            .ok_or_else(|| ChatError::new(HELLO_FIRST, "Say hello first."))?;
        let service = self.service.clone();
        let (answer, pushes) = tokio::task::spawn_blocking(move || {
            service.call(&caller, &call.function_id, call.payload, now_ms())
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "a chat call did not finish");
            ChatError::new("INTERNAL", "The chat server failed. Try again.")
        })??;
        self.tell(pushes).await;
        Ok(Answer { answer })
    }

    /// Tells the machines who came and went, and what people say of themselves now.
    pub async fn people_news(&self) -> Res<()> {
        let here = self
            .seats()
            .values()
            .filter_map(|seat| Some((seat.name.clone(), seat.machine.clone()?)))
            .collect();
        let pushes = self.service.people_news(&here, now_ms())?;
        self.tell(pushes).await;
        Ok(())
    }

    async fn tell(&self, pushes: Vec<Push>) {
        for push in pushes {
            let of_people = matches!(
                push.event,
                api::Event::Presence { .. } | api::Event::Person { .. }
            );
            let sinks: Vec<String> = self
                .seats()
                .values()
                .filter(|seat| push.to.contains(&seat.name) && (seat.people || !of_people))
                // A machine that is not in the chat hears that something changed, and what everybody reads.
                .filter(|seat| {
                    matches!(push.event, api::Event::State { .. })
                        || seat
                            .machine
                            .as_ref()
                            .is_some_and(|m| self.service.machine_key(&seat.name, m).is_some())
                        || (push.open && self.service.hears_open(&seat.caller()))
                })
                .map(|seat| seat.sink.clone())
                .collect();
            let payload = json!(push.event);
            for sink in sinks {
                let call = CallRequest {
                    function_id: sink,
                    payload: payload.clone(),
                    action: Some(CallAction::Void),
                    timeout_ms: None,
                };
                if let Err(error) = self.iii.call(call).await {
                    tracing::debug!(%error, "a machine was not told");
                }
            }
        }
    }

    fn status(&self) -> Res<Status> {
        let (people, conversations, messages, files) = self.service.counts()?;
        let team = self.team.read().unwrap_or_else(|p| p.into_inner());
        Ok(Status {
            members: team.members.iter().filter(|m| m.active).count(),
            people,
            connected_machines: self.seats().len(),
            conversations,
            messages,
            files,
        })
    }
}

/// What `identity::on-change` says. The team is read again whatever it was.
#[derive(Deserialize, JsonSchema)]
struct TeamChange {
    /// What happened, such as `member.joined`.
    #[serde(default, rename = "event")]
    _event: String,
}

#[derive(Serialize, JsonSchema)]
struct Heard {
    ok: bool,
}

pub fn register(door: &Arc<Door>) {
    let iii = &door.iii;
    let this = door.clone();
    iii.register_function(
        HELLO,
        RegisterFunction::new_async(move |input: Hello| {
            let door = this.clone();
            async move { door.hello(input).await.map_err(coded) }
        })
        .description("Internal: a member's machine says who it is, with its identity token, and which machine of the chat it is, with a signed proof. chat-client calls it on every connection and every few seconds.")
        .metadata(json!({ "internal": true, "trace_hidden": true }))
        // Its payload holds a token.
        .observable(false),
    );
    let this = door.clone();
    iii.register_function(
        HOST_HELLO,
        RegisterFunction::new_async(move |input: Hello| {
            let door = this.clone();
            async move { door.host_hello(input).await.map_err(coded) }
        })
        .description("Internal: the chat-client on this same engine says who it is, when `host_can_chat` is on. It must never be a function that members may call.")
        .metadata(json!({ "internal": true, "trace_hidden": true }))
        .observable(false),
    );
    let this = door.clone();
    iii.register_function(
        CALL,
        RegisterFunction::new_async(move |input: Call| {
            let door = this.clone();
            async move { door.call(input).await.map_err(coded) }
        })
        .description("Internal: runs one function of the chat for a machine that said hello. What it may do and read depends on the person of that connection. chat-client calls it.")
        .metadata(json!({ "internal": true }))
        .observable(false),
    );
    let this = door.clone();
    iii.register_function(
        STATUS,
        RegisterFunction::new_async(move |_: Empty| {
            let door = this.clone();
            async move { door.status().map_err(coded) }
        })
        .description("How much the team chat on this engine holds and how many machines are connected now. Counts only, never a message.")
        .metadata(json!({ "title": "See the team chat's numbers" })),
    );
    let this = door.clone();
    iii.register_function(
        ON_TEAM_CHANGE,
        RegisterFunction::new_async(move |_: TeamChange| {
            let door = this.clone();
            async move {
                door.refresh().await.map_err(coded)?;
                Ok::<_, Error>(Heard { ok: true })
            }
        })
        .description("Internal: somebody joined or left the team.")
        .metadata(json!({ "internal": true })),
    );
    iii.observe(identity::ON_CHANGE, ON_TEAM_CHANGE);
}

/// Keeps the team current also when a change was not heard, and waits for
/// `identity` when it starts later.
pub fn follow_team(door: Arc<Door>) {
    tokio::spawn(async move {
        let mut wait = Duration::from_secs(1);
        loop {
            wait = match door.refresh().await {
                Ok(()) => TEAM_EVERY,
                Err(error) => {
                    tracing::warn!(%error, "the team could not be read");
                    (wait * 2).min(TEAM_EVERY)
                }
            };
            tokio::time::sleep(wait).await;
        }
    });
}

pub fn follow_people(door: Arc<Door>) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(PEOPLE_EVERY).await;
            if let Err(error) = door.people_news().await {
                tracing::warn!(%error, "who is active was not told");
            }
        }
    });
}
