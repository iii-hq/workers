//! The board of this machine as a team's: what the machines of the others
//! reach here ([`crate::remote`] is their side).
//!
//! The people, their machines, tokens and invites are the `identity`
//! worker's ([`crate::members`]); the board opens to them only when the person
//! of this machine says so ([`setup`]).
//!
//! **One door.** A machine of the team can call two functions here and no
//! other. [`HELLO_FN`] takes its token, has `identity` check it, and remembers
//! the engine connection it came over; [`CALL_FN`] runs a board function for a
//! connection that said hello. The connection's id comes from the engine,
//! outside the payload, so nobody can claim another's. Every call checks that
//! the machine is still on the team, so removing somebody works at once.
//!
//! **Names.** The board is stored as on any machine: its own person is
//! `user`, and a member has a name. To a member, `user` is themselves and the
//! person of this machine has a name ([`Names`]). Payloads and answers are
//! translated here, so both a member's pages and their agents read the board
//! as if it were their own. A write is signed with the member's name, and one
//! that carries another person's is refused.
//!
//! **Changes** are called on each connected machine ([`Team::push`]), in its
//! person's terms.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::board;
use crate::config;
use crate::events;
use crate::functions::{Ctx, Empty};
use crate::members::{self, Acting, ME, Roster, identity};
use crate::session_links;
use crate::store::Refused;
use crate::working::RunsThere;

pub const HELLO_FN: &str = "kanban::team::hello";
pub const CALL_FN: &str = "kanban::team::call";
/// What `identity` asks before somebody new picks a name.
pub const NAMES_FN: &str = "kanban::team::names";

/// The code of a call over a connection that did not say hello, or said it to
/// a kanban that restarted since.
pub const HELLO_FIRST: &str = "TEAM_HELLO_FIRST";
/// The code for a token of nobody on the team.
pub const NOT_A_MEMBER: &str = "NOT_A_MEMBER";
/// The code of a write in the name of another person.
pub const NOT_YOU: &str = "NOT_YOU";
/// The code of a function the team cannot reach here.
pub const NOT_ALLOWED: &str = "NOT_ALLOWED";
/// The code while the board is not open to the team.
pub const NOT_SHARED: &str = "BOARD_NOT_SHARED";
/// The code when two boards number their tickets alike.
pub const KEY_PREFIX_TAKEN: &str = "KEY_PREFIX_TAKEN";

/// What both sides of a team board must agree on.
pub const PROTOCOL: u32 = 1;
/// The prefix of a team board that had none of its own.
const TEAM_PREFIX: &str = "TEAM";
/// A machine says hello every [`crate::remote::HELLO_EVERY`]; one that has
/// not for this long is gone.
const GONE_AFTER: Duration = Duration::from_secs(100);
/// Agents of one machine at once that a board shows.
const MAX_RUNNING: usize = 200;

pub(crate) fn coded(code: &str, message: impl Into<String>) -> Error {
    Refused::coded(code, message).0
}

/* ── names ────────────────────────────────────────────────────────────── */

/// The fields that name a person or an agent profile, wherever they sit.
const NAME_FIELDS: [&str; 13] = [
    "actor",
    "assignee",
    "assignee_owner",
    "author",
    "by",
    "completed_by",
    "created_by",
    "exclude_author",
    "lead",
    "owner",
    "recorded_by",
    "user",
    "who",
];
/// The one that lists names.
const NAME_LIST: &str = "assignees";
/// The fields that say who wrote something, or works, next to which `owner`
/// says whose agent that is.
const WRITER_FIELDS: [&str; 4] = ["actor", "author", "by", "who"];
/// The recorded changes whose values are names.
const NAME_CHANGES: [&str; 2] = ["assignee", "lead"];
/// The writes, and the field each is signed in.
const SIGNED: [(&str, &str); 12] = [
    ("kanban::ticket::create", "actor"),
    ("kanban::ticket::update", "actor"),
    ("kanban::ticket::claim", "actor"),
    ("kanban::ticket::move", "actor"),
    ("kanban::ticket::delete", "actor"),
    ("kanban::ticket::restore", "actor"),
    ("kanban::ticket::criterion", "actor"),
    ("kanban::ticket::plan", "actor"),
    ("kanban::release::ship", "actor"),
    ("kanban::label::convert", "actor"),
    ("kanban::comment::create", "author"),
    ("kanban::question::record", "recorded_by"),
];

/// How one member reads the names on the board, and how the board stores
/// what they write.
pub struct Names {
    me: String,
    host: String,
    /// As stored, `user` included.
    people: Vec<String>,
}

impl Names {
    pub fn new(me: &str, team: &Roster) -> Self {
        Self {
            me: me.to_string(),
            host: team.host().to_string(),
            people: team.people(),
        }
    }

    fn is_person(&self, stored: &str) -> bool {
        self.people.iter().any(|person| person == stored)
    }

    /// A name a member wrote, as the board stores it.
    fn stored(&self, name: &str) -> Option<String> {
        let wanted = name.trim().to_lowercase();
        if wanted == ME {
            return Some(self.me.clone());
        }
        if wanted == self.host.to_lowercase() {
            return Some(ME.to_string());
        }
        self.people
            .iter()
            .find(|person| person.to_lowercase() == wanted)
            .cloned()
    }

    /// A stored name, as the member reads it.
    fn read(&self, name: &str) -> Option<String> {
        if name == self.me {
            Some(ME.to_string())
        } else if name == ME {
            Some(self.host.clone())
        } else {
            None
        }
    }

    pub fn payload(&self, value: &mut Value) {
        rename(value, &|name| self.stored(name));
    }

    /// An answer or an event for the member. An agent with no owner is one of
    /// the machine that holds the board, which to them is somebody's.
    pub fn answer(&self, value: &mut Value) {
        own(value, &self.host, &|name| self.is_person(name));
        rename(value, &|name| self.read(name));
    }

    /// Tickets of the member's own board, for this one: their agents get them
    /// as the owner.
    pub fn import(&self, value: &mut Value) {
        rename(value, &|name| self.stored(name));
        own(value, &self.me, &|name| name == self.me);
    }

    /// Sign a write, and refuse one in the name of another person.
    fn sign(&self, function_id: &str, payload: &mut Map<String, Value>) -> Result<(), Error> {
        let Some((_, field)) = SIGNED.iter().find(|(id, _)| *id == function_id) else {
            return Ok(());
        };
        let name = payload
            .get(*field)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.me)
            .to_string();
        if name != self.me && self.is_person(&name) {
            let whose = self.read(&name).unwrap_or(name);
            return Err(coded(
                NOT_YOU,
                format!(
                    "{whose} is another person on this board; write as yourself or as an agent of yours"
                ),
            ));
        }
        payload.insert((*field).to_string(), json!(name));
        Ok(())
    }
}

fn rename(value: &mut Value, name: &dyn Fn(&str) -> Option<String>) {
    let swap = |field: &mut Value| {
        if let Some(next) = field.as_str().and_then(name) {
            *field = json!(next);
        }
    };
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| rename(item, name)),
        Value::Object(fields) => {
            let names = fields
                .get("field")
                .and_then(Value::as_str)
                .is_some_and(|field| NAME_CHANGES.contains(&field));
            for (key, field) in fields.iter_mut() {
                match field {
                    Value::String(_)
                        if NAME_FIELDS.contains(&key.as_str())
                            || (names && matches!(key.as_str(), "from" | "to")) =>
                    {
                        swap(field);
                    }
                    Value::Array(names) if key == NAME_LIST => names.iter_mut().for_each(swap),
                    Value::Array(_) | Value::Object(_) => rename(field, name),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct NamesInUse {
    pub names: Vec<String>,
}

/// The names that are on this board already or are of its agents. People and
/// agents share its fields: a person called as an agent is would own what that
/// agent wrote, and keep it from writing.
pub async fn names(ctx: Arc<Ctx>, _: Empty) -> Result<NamesInUse, Error> {
    let board = ctx.store.read().await.map_err(Error::Handler)?;
    let mut board = serde_json::to_value(board).map_err(|error| Error::Serde(error.to_string()))?;
    let found = std::cell::RefCell::new(std::collections::BTreeSet::new());
    rename(&mut board, &|name| {
        found.borrow_mut().insert(name.to_string());
        None
    });
    let dir = crate::store::config_snapshot(&ctx.config).agents_path_resolved();
    let agents = crate::agents::list_agents(&ctx.iii, &dir).await.agents;
    let mut names = found.into_inner();
    names.extend(agents.into_iter().map(|agent| agent.id));
    names.remove("");
    Ok(NamesInUse {
        names: names.into_iter().collect(),
    })
}

/// Give everything an agent wrote or holds and that names no owner this one.
fn own(value: &mut Value, owner: &str, is_person: &dyn Fn(&str) -> bool) {
    match value {
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| own(item, owner, is_person)),
        Value::Object(fields) => {
            for field in fields.values_mut() {
                own(field, owner, is_person);
            }
            let agent = WRITER_FIELDS
                .iter()
                .find_map(|key| fields.get(*key).and_then(Value::as_str))
                .is_some_and(|writer| !writer.is_empty() && !is_person(writer));
            if agent && fields.get("owner").is_none_or(Value::is_null) {
                fields.insert("owner".into(), json!(owner));
            }
            let held = fields
                .get("assignee")
                .and_then(Value::as_str)
                .is_some_and(|holder| !is_person(holder));
            if held && fields.get("assignee_owner").is_none_or(Value::is_null) {
                fields.insert("assignee_owner".into(), json!(owner));
            }
        }
        _ => {}
    }
}

/* ── the connected machines ───────────────────────────────────────────── */

struct Seat {
    /// [`members::Machine::id`].
    machine: String,
    /// The function its changes are called on.
    sink: String,
    heard: Instant,
    /// When its token ends. The roster has it as well, and `identity` tells of
    /// no change to it.
    expires_at: Option<String>,
    /// The agent sessions whose turn runs there.
    running: Vec<RunsThere>,
}

/// The machines that said hello, by engine connection.
#[derive(Default)]
pub struct Team {
    seats: RwLock<HashMap<String, Seat>>,
}

/// The connection of the call being handled, as the engine names it.
fn connection() -> Result<String, Error> {
    iii_sdk::current_invocation()
        .and_then(|call| call.caller?.worker_id)
        .ok_or_else(|| {
            Error::Handler(
                "the engine does not say who is calling; it must be 0.25 or newer".into(),
            )
        })
}

/// The function a machine registers for its changes. Built here from an id it
/// gives, never taken from it: this worker calls it.
pub fn sink(client: &str) -> Option<String> {
    let id = uuid::Uuid::parse_str(client).ok()?.simple().to_string();
    Some(format!("kanban-client-{id}::on-change"))
}

/// The id [`sink`] has on this engine. A connection through an rbac-proxy
/// registers under a prefix that `identity::authenticate` gives its machine,
/// so it can take the place of no function here. The machine reads it off
/// its connection and may name that one or none.
fn sink_here(machine: &str, prefix: Option<&str>, sink: String) -> Result<String, Error> {
    match prefix.map(str::trim).filter(|prefix| !prefix.is_empty()) {
        None => Ok(sink),
        Some(prefix) if prefix == format!("member-{machine}") => Ok(format!("{prefix}::{sink}")),
        Some(_) => Err(coded(
            NOT_ALLOWED,
            "the prefix this connection registers under is not its machine's",
        )),
    }
}

fn over(expires_at: Option<&str>) -> bool {
    expires_at
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .is_some_and(|at| at <= chrono::Utc::now())
}

impl Team {
    fn seats(&self) -> std::sync::RwLockWriteGuard<'_, HashMap<String, Seat>> {
        let mut seats = self.seats.write().unwrap_or_else(|p| p.into_inner());
        seats.retain(|_, seat| seat.heard.elapsed() < GONE_AFTER);
        seats
    }

    pub fn is_followed(&self) -> bool {
        !self.seats().is_empty()
    }

    fn machines(&self) -> Vec<String> {
        let seats = self.seats();
        seats.values().map(|seat| seat.machine.clone()).collect()
    }

    /// What runs on the connected machines, by the member each is of.
    pub fn running(&self, team: &Roster) -> Vec<(String, Vec<RunsThere>)> {
        let seats = self.seats();
        let busy = seats.values().filter(|seat| !seat.running.is_empty());
        busy.filter_map(|seat| {
            let member = team.by_machine(&seat.machine)?;
            Some((member.name, seat.running.clone()))
        })
        .collect()
    }

    /// Call a change of this board on every connected machine.
    pub async fn push(&self, ctx: &Ctx, change: &Value, metadata: Option<&Value>) {
        let seats: Vec<(String, String)> = self
            .seats()
            .values()
            .map(|seat| (seat.machine.clone(), seat.sink.clone()))
            .collect();
        if seats.is_empty() {
            return;
        }
        if !ctx.store.config().team {
            return;
        }
        let team = ctx.members.roster();
        let change = events::pushed(change, metadata);
        for (machine, sink) in seats {
            let mut payload = change.clone();
            match team.by_machine(&machine) {
                Some(member) => Names::new(&member.name, &team).answer(&mut payload),
                // Removed since its last hello: it hears that something is
                // new, which makes it say hello and learn that, and no more.
                None if events::is_config(&payload) => {}
                None => continue,
            }
            let call = CallRequest {
                function_id: sink,
                payload,
                action: Some(CallAction::Void),
                timeout_ms: None,
            };
            if let Err(error) = ctx.iii.call(call).await {
                tracing::warn!(machine, %error, "kanban change not sent");
            }
        }
    }
}

/* ── hello ────────────────────────────────────────────────────────────── */

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HelloInput {
    pub token: String,
    /// A uuid of this connection; its changes are called on `kanban-client-<id>::on-change`.
    pub client: String,
    /// The prefix this connection registers functions under, when an rbac-proxy gave it one.
    #[serde(default)]
    pub prefix: Option<String>,
    /// The agent sessions whose turn runs on that machine now.
    #[serde(default)]
    pub running: Vec<RunsThere>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Hello {
    /// The version of the contract between the two sides.
    pub protocol: u32,
    /// The worker's version.
    pub version: String,
    /// Whom the token belongs to.
    pub member: String,
    /// The machine of theirs it was given to.
    pub machine: String,
    pub admin: bool,
    /// What the person of the machine that holds the board is called.
    pub host: String,
    /// Every prefix the keys on the board have.
    pub key_prefixes: Vec<String>,
}

async fn prefixes(ctx: &Ctx) -> Result<Vec<String>, Error> {
    let board = ctx.store.read().await.map_err(Error::Handler)?;
    Ok(board::key_prefixes(&board, &ctx.store.config().id_prefix))
}

/// The board is this machine's until its person opens it: an invite to the
/// team can be for its chat alone.
fn shared(ctx: &Ctx, team: &Roster) -> Result<(), Error> {
    if ctx.store.config().team {
        return Ok(());
    }
    Err(coded(
        NOT_SHARED,
        format!(
            "{} has not opened this board to the team (kanban::team::setup)",
            team.host()
        ),
    ))
}

fn gone() -> Error {
    coded(
        NOT_A_MEMBER,
        "this machine is not on the team any more; ask for a new invite",
    )
}

/// The machine of a token and when that ends, as `identity` says. While it
/// cannot say, a machine that is in stays in and no new one gets in.
async fn who(ctx: &Ctx, connection: &str, token: &str) -> Result<(String, Option<String>), Error> {
    match identity(&ctx.iii, "verify", json!({ "token": token })).await {
        Ok(known) => {
            let text = |field: &str| known[field].as_str().map(str::to_string);
            Ok((text("machine").unwrap_or_default(), text("expires_at")))
        }
        Err(error) if members::no_word(&error) => {
            let seats = ctx.team.seats();
            let seat = seats
                .get(connection)
                .filter(|seat| !over(seat.expires_at.as_deref()));
            seat.map(|seat| (seat.machine.clone(), seat.expires_at.clone()))
                .ok_or(error)
        }
        Err(error) => Err(error),
    }
}

pub async fn hello(ctx: Arc<Ctx>, input: HelloInput) -> Result<Hello, Error> {
    let connection = connection()?;
    let sink =
        sink(&input.client).ok_or_else(|| Error::Handler("`client` is not a uuid".into()))?;
    let (machine, expires_at) = who(&ctx, &connection, &input.token).await?;
    // Read again on every hello: a change `identity` told of can be lost.
    let team = match ctx.members.refresh(&ctx.iii).await {
        Err(error) if members::no_word(&error) => ctx.members.roster(),
        answer => answer?,
    };
    shared(&ctx, &team)?;
    let member = team.by_machine(&machine).ok_or_else(gone)?;
    let seat = Seat {
        sink: sink_here(&member.machine, input.prefix.as_deref(), sink)?,
        machine: member.machine.clone(),
        heard: Instant::now(),
        expires_at,
        running: input.running.into_iter().take(MAX_RUNNING).collect(),
    };
    if ctx.team.seats().insert(connection, seat).is_none() {
        tracing::info!(member = member.name, "a machine of the team connected");
    }
    // Who works may be others now, also because a machine went without a word.
    ctx.working.poke();
    Ok(Hello {
        protocol: PROTOCOL,
        version: env!("CARGO_PKG_VERSION").to_string(),
        member: member.name,
        machine: member.machine,
        admin: member.admin,
        host: team.host().to_string(),
        key_prefixes: prefixes(&ctx).await?,
    })
}

/* ── the door ─────────────────────────────────────────────────────────── */

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DoorCall {
    pub function_id: String,
    #[serde(default)]
    pub payload: Value,
    /// The agent session that made the call, when the one over there knows it.
    #[serde(default)]
    pub session_id: Option<String>,
    /// The harness over there told it. Without it, it is the caller's word.
    #[serde(default)]
    pub session_known: bool,
}

/// What the function that was run answered: each has its own fields.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(transparent)]
pub struct DoorAnswer(#[schemars(with = "serde_json::Map<String, Value>")] Value);

fn acting(ctx: &Ctx, team: &Roster, connection: &str) -> Result<Acting, Error> {
    let machine = {
        let mut seats = ctx.team.seats();
        let seat = seats
            .get_mut(connection)
            // With an ended token it says hello again, with the next one.
            .filter(|seat| !over(seat.expires_at.as_deref()))
            .ok_or_else(|| coded(HELLO_FIRST, "this connection has not said hello"))?;
        seat.heard = Instant::now();
        seat.machine.clone()
    };
    team.by_machine(&machine).ok_or_else(gone)
}

pub async fn call(ctx: Arc<Ctx>, input: DoorCall) -> Result<DoorAnswer, Error> {
    let connection = connection()?;
    let team = ctx.members.roster();
    shared(&ctx, &team)?;
    let member = acting(&ctx, &team, &connection)?;
    serve(ctx, &team, member, input).await.map(DoorAnswer)
}

/// Run a board function for a member, in their names both ways.
pub async fn serve(
    ctx: Arc<Ctx>,
    team: &Roster,
    member: Acting,
    input: DoorCall,
) -> Result<Value, Error> {
    let DoorCall {
        function_id,
        payload,
        session_id,
        session_known,
    } = input;
    let handler = ctx.handler(&function_id).ok_or_else(|| {
        coded(
            NOT_ALLOWED,
            format!("{function_id} is not a function of the team board"),
        )
    })?;
    let names = Names::new(&member.name, team);
    let mut payload = if payload.is_object() {
        payload
    } else {
        json!({})
    };
    if crate::share::IMPORT_FNS.contains(&function_id.as_str()) {
        names.import(&mut payload);
    } else {
        names.payload(&mut payload);
    }
    if let Some(fields) = payload.as_object_mut() {
        names.sign(&function_id, fields)?;
    }
    let work = members::acting_as(member, handler(ctx, payload));
    let mut answer = session_links::serve_for(session_id.as_deref(), session_known, work).await?;
    names.answer(&mut answer);
    Ok(answer)
}

/* ── key prefixes ─────────────────────────────────────────────────────── */

/// The prefixes both boards use: a key has to say which of them it is on.
pub fn shared_prefix(here: &[String], there: &[String]) -> Option<String> {
    here.iter()
        .find(|prefix| there.iter().any(|other| other.eq_ignore_ascii_case(prefix)))
        .cloned()
}

pub fn prefix_taken(prefix: &str) -> Error {
    coded(
        KEY_PREFIX_TAKEN,
        format!(
            "tickets are called {prefix}-… on both boards, so a key would not say which one it is on. Give the tickets of this machine another prefix first (kanban::board::rekey)"
        ),
    )
}

/* ── the team ─────────────────────────────────────────────────────────── */

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetupInput {
    /// What the team calls the person of this machine. Needed when this engine has no team yet.
    #[serde(default)]
    pub name: Option<String>,
    /// The address the team reaches this engine at, `wss://` (or `ws://` inside a private network). Needed when this
    /// engine has no team yet.
    #[serde(default)]
    pub url: Option<String>,
    /// Prefix of the ticket keys of the team board. Every kanban starts with KAN, and a key must say which board it
    /// is on, so the team's has to be another one: the present prefix when it is, else TEAM. Tickets that are here
    /// already are renamed.
    #[serde(default)]
    pub prefix: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TeamSetUp {
    pub host: String,
    pub url: Option<String>,
    pub prefix: String,
    /// Tickets that got a new key.
    pub rekeyed: usize,
}

/// Open the board of this machine to its team.
pub async fn setup(ctx: Arc<Ctx>, input: SetupInput) -> Result<TeamSetUp, Error> {
    let current = ctx.store.config().id_prefix;
    let prefix = match board::trimmed(input.prefix.as_deref()) {
        Some(prefix) => prefix.to_ascii_uppercase(),
        None if current == config::DEFAULT_PREFIX => TEAM_PREFIX.into(),
        None => current,
    };
    if prefix == config::DEFAULT_PREFIX {
        return Err(Error::Handler(format!(
            "every kanban numbers its tickets {prefix}-… until told otherwise; the team's need another prefix"
        )));
    }
    let mut team = ctx.members.refresh(&ctx.iii).await?;
    let (name, url) = (
        board::trimmed(input.name.as_deref()),
        board::trimmed(input.url.as_deref()),
    );
    if !team.team || name.is_some() || url.is_some() {
        let (Some(name), Some(url)) = (
            name.or_else(|| team.host.clone()),
            url.or_else(|| team.url.clone()),
        ) else {
            return Err(Error::Handler(
                "this engine has no team yet: pass what the others call you (name) and the address they reach it at (url)"
                    .into(),
            ));
        };
        identity(&ctx.iii, "team::setup", json!({ "name": name, "url": url })).await?;
        team = ctx.members.refresh(&ctx.iii).await?;
    }
    let rekeyed = rekey(
        ctx.clone(),
        RekeyInput {
            prefix: prefix.clone(),
        },
    )
    .await?
    .rekeyed;
    if !ctx.store.config().team {
        crate::configuration::change(&ctx, |value| {
            value.insert("team".into(), json!(true));
        })
        .await
        .map_err(Error::Handler)?;
    }
    Ok(TeamSetUp {
        host: team.host().to_string(),
        url: team.url.clone(),
        prefix,
        rekeyed,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RekeyInput {
    /// Capital letters and digits, starting with a letter.
    pub prefix: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Rekeyed {
    pub prefix: String,
    /// Tickets that got a new key. The one they had still finds them.
    pub rekeyed: usize,
}

/// Number the tickets of this machine's board under another prefix.
pub async fn rekey(ctx: Arc<Ctx>, input: RekeyInput) -> Result<Rekeyed, Error> {
    let prefix = input.prefix.trim().to_ascii_uppercase();
    if !config::valid_prefix(&prefix) {
        return Err(Error::Handler(format!(
            "a prefix is capital letters and digits, starting with a letter: {:?}",
            input.prefix
        )));
    }
    // The members have it in their links and in their heads.
    let team = ctx.members.roster();
    if ctx.store.config().team
        && team.members.iter().any(|member| member.active)
        && prefixes(&ctx).await? != [prefix.as_str()]
    {
        return Err(Error::Handler(
            "the team works on this board already; its prefix stays".into(),
        ));
    }
    // First: a ticket made meanwhile already has the new one.
    if ctx.store.config().id_prefix != prefix {
        crate::configuration::change(&ctx, |value| {
            value.insert("id_prefix".into(), json!(prefix));
        })
        .await
        .map_err(Error::Handler)?;
    }
    let still = ctx.store.exclusive().await;
    let board = still.read().await.map_err(Error::Handler)?;
    let mut rekeyed = 0;
    if board::key_prefixes(&board, &prefix) != [prefix.as_str()] {
        crate::backup::now(&ctx.store.config())
            .await
            .map_err(Error::Handler)?;
        rekeyed = still
            .update(|board, _| Ok(board::rekey(board, &prefix)))
            .await?;
    }
    drop(still);
    events::announce_reload(&ctx).await;
    Ok(Rekeyed { prefix, rekeyed })
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Person {
    /// What a ticket's `assignee` or a comment's `author` is for them: `user` for yourself, else their name.
    pub id: String,
    /// What others write after an `@`.
    pub name: String,
    /// What to show; the name when they have no other.
    pub display_name: String,
    pub you: bool,
    /// The board is on their machine.
    pub host: bool,
    /// May invite and remove others.
    pub admin: bool,
    /// A machine of theirs is connected now.
    pub connected: bool,
    pub machines: usize,
    /// False: not on the team any more; the tickets keep the name.
    pub active: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenInvite {
    pub id: String,
    /// Empty for one for anybody who has it.
    pub name: String,
    /// Whoever has it joins, each under a name of their own.
    pub anyone: bool,
    /// How many machines came in with one for anybody.
    pub used: u32,
    pub admin: bool,
    pub expires_at: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct People {
    /// The board is open to a team. False: `people` is only you.
    pub team: bool,
    pub people: Vec<Person>,
    /// You may invite and remove others.
    pub admin: bool,
    /// The address of the team board, for whoever may invite.
    pub url: Option<String>,
    /// Where the team knows accounts: the link for everybody who has one, with no secret in it. Opened on the computer
    /// where their iii runs, it asks them to join.
    pub team_link: Option<String>,
    /// Open invites, for whoever may invite.
    pub invites: Vec<OpenInvite>,
}

pub async fn people(ctx: Arc<Ctx>, _: Empty) -> Result<People, Error> {
    let shared = ctx.store.config().team;
    // Fresh for a page about them; the last known one while `identity` is away.
    let team = match ctx.members.refresh(&ctx.iii).await {
        Ok(team) => team,
        Err(_) => ctx.members.roster(),
    };
    let member = members::acting();
    let admin = member.as_ref().is_none_or(|member| member.admin);
    let connected = ctx.team.machines();
    let you = member.as_ref().map(|member| member.name.as_str());
    let host = team.host.clone().unwrap_or_else(|| ME.into());
    let host = Person {
        id: if you.is_none() { ME } else { &host }.to_string(),
        display_name: host.clone(),
        name: host,
        you: you.is_none(),
        host: true,
        admin: true,
        connected: true,
        machines: 1,
        active: true,
    };
    let others = team.members.iter().filter(|_| shared).map(|other| {
        let you = you == Some(other.name.as_str());
        Person {
            id: if you { ME } else { &other.name }.to_string(),
            name: other.name.clone(),
            display_name: board::trimmed(other.display_name.as_deref())
                .unwrap_or_else(|| other.name.clone()),
            you,
            host: false,
            admin: other.admin,
            connected: other.machines.iter().any(|m| connected.contains(&m.id)),
            machines: other.machines.len(),
            active: other.active,
        }
    });
    Ok(People {
        team: shared && team.team,
        people: std::iter::once(host).chain(others).collect(),
        admin,
        url: team.url.clone().filter(|_| admin),
        team_link: team
            .url
            .as_deref()
            .filter(|_| shared && team.accounts.is_some())
            .map(console_link),
        invites: team
            .invites
            .iter()
            .filter(|_| admin && shared)
            .map(|invite| OpenInvite {
                id: invite.id.clone(),
                name: invite.name.clone(),
                anyone: invite.anyone,
                used: invite.used,
                admin: invite.admin,
                expires_at: invite.expires_at.clone(),
            })
            .collect(),
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InviteInput {
    /// What the team will call them: one word. The name of a member is another machine of theirs. Left out: the invite
    /// is for anybody who has it, for a week, each under a new name that they say when they join.
    #[serde(default)]
    pub name: Option<String>,
    /// They may invite and remove others.
    #[serde(default)]
    pub admin: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Invited {
    /// What the person pastes into their kanban (kanban::team::join). It works once, or for anybody without a name.
    pub invite: String,
    /// The same invite to open in a browser, on the computer where that person's iii runs: it asks them to join.
    #[serde(default)]
    pub link: Option<String>,
    /// Empty for one for anybody.
    pub name: String,
    pub expires_at: String,
    /// The name is of somebody who is on the team or was: whoever uses the invite is that person, on one more machine.
    #[serde(default)]
    pub existing: bool,
}

fn only_admins(own: bool) -> Result<(), Error> {
    match members::acting() {
        Some(member) if !member.admin && !own => Err(coded(
            NOT_ALLOWED,
            "only an admin of the team board can do that",
        )),
        _ => Ok(()),
    }
}

pub async fn invite(ctx: Arc<Ctx>, input: InviteInput) -> Result<Invited, Error> {
    let member = members::acting();
    let own = member
        .as_ref()
        .zip(input.name.as_deref())
        .is_some_and(|(member, name)| member.name.eq_ignore_ascii_case(name.trim()));
    // Anyone may add another machine of their own.
    only_admins(own && !input.admin)?;
    shared(&ctx, &ctx.members.roster())?;
    if input.name.is_none() {
        members::knows_links(&ctx.iii).await?;
    }
    let mut ask = json!({ "name": input.name, "admin": input.admin });
    if let Some(member) = member {
        ask["invited_by"] = json!(member.name);
    }
    let invited = identity(&ctx.iii, "member::invite", ask).await?;
    let mut invited: Invited =
        serde_json::from_value(invited).map_err(|error| Error::Serde(error.to_string()))?;
    // Without a page of the team's own, the link goes to the console of whoever opens it.
    if invited.link.is_none() {
        invited.link = Some(console_link(&invited.invite));
    }
    Ok(invited)
}

/// The console's address for "open Kanban and ask to join with this" (ui/src/team/boards.tsx reads `join`), where it
/// is by default. The page of the `identity` worker makes the same one.
fn console_link(invite: &str) -> String {
    let context = json!({ "join": invite }).to_string();
    let context = percent_encoding::utf8_percent_encode(&context, NOT_IN_A_LINK);
    format!("http://localhost:3113/#/worker/kanban/kanban-board?context={context}")
}

const NOT_IN_A_LINK: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// What such a link asks to join, pasted where a click does not lead here, as in the iii app.
pub fn in_console_link(text: &str) -> Option<String> {
    let (page, context) = text.trim().split_once("?context=")?;
    if !page.starts_with("http") {
        return None;
    }
    let context = percent_encoding::percent_decode_str(context.split('&').next()?);
    let context: Value = serde_json::from_str(&context.decode_utf8().ok()?).ok()?;
    context["join"].as_str().map(|join| join.trim().to_string())
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RemoveInput {
    /// A member's name, or the id of an open invite.
    pub who: String,
}

pub async fn remove(ctx: Arc<Ctx>, input: RemoveInput) -> Result<People, Error> {
    only_admins(false)?;
    identity(&ctx.iii, "member::remove", json!({ "who": input.who })).await?;
    people(ctx, Empty {}).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_pasted_says_what_a_click_on_it_does() {
        for invite in [
            "wss://team.example.com/_iii/ws",
            "ws://10.0.0.4:49200#idl_1",
        ] {
            let link = console_link(invite);
            assert!(
                !link
                    .split_once("?context=")
                    .unwrap()
                    .1
                    .contains(['#', ':', '/', '"'])
            );
            assert_eq!(
                in_console_link(&format!(" {link}\n")).as_deref(),
                Some(invite)
            );
        }
        for other in [
            "wss://team.example.com#idi_1",
            "https://team.example.com/#idl_1",
            "wss://x/?context=%7B%22join%22%3A%22wss%3A%2F%2Fy%22%7D",
            "http://localhost:3113/#/worker/kanban/kanban-board?context=%7B%22ticket%22%3A1%7D",
            "http://localhost:3113/#/worker/kanban/kanban-board?context=x",
        ] {
            assert_eq!(in_console_link(other), None, "{other}");
        }
    }

    fn team() -> Roster {
        serde_json::from_value(json!({
            "host": "clara",
            "members": [
                { "name": "ana", "joined_at": "1" },
                { "name": "bruno", "joined_at": "1" },
            ],
        }))
        .unwrap()
    }

    fn ana() -> Names {
        Names::new("ana", &team())
    }

    #[test]
    fn a_member_is_user_to_themselves_and_the_host_has_a_name() {
        let mut payload = json!({
            "title": "user",
            "assignee": "Clara",
            "actor": "user",
            "entries": [{ "by": { "channel": "kanban", "user": "user" } }],
        });
        ana().payload(&mut payload);
        assert_eq!(
            payload,
            json!({
                "title": "user",
                "assignee": "user",
                "actor": "ana",
                "entries": [{ "by": { "channel": "kanban", "user": "ana" } }],
            }),
            "only the fields that hold a name change"
        );
        let mut answer = json!({
            "created_by": "user",
            "assignee": "ana",
            "title": "ana",
            "activity": [{
                "actor": "bruno",
                "changes": [
                    { "field": "assignee", "from": "user", "to": "ana" },
                    { "field": "title", "from": "user", "to": "ana" },
                ],
            }],
        });
        ana().answer(&mut answer);
        assert_eq!(
            answer,
            json!({
                "created_by": "clara",
                "assignee": "user",
                "title": "ana",
                "activity": [{
                    "actor": "bruno",
                    "changes": [
                        { "field": "assignee", "from": "clara", "to": "user" },
                        { "field": "title", "from": "user", "to": "ana" },
                    ],
                }],
            })
        );
    }

    #[test]
    fn a_member_always_reads_whose_agent_wrote() {
        let mut answer = json!([
            { "author": "tech-lead" },
            { "author": "tech-lead", "owner": "ana" },
            { "author": "tech-lead", "owner": "bruno" },
            { "author": "user" },
            { "claim": { "by": "deepwork" } },
            { "assignee": "tech-lead" },
            { "assignee": "tech-lead", "assignee_owner": "ana" },
            { "assignee": "ana", "assignee_owner": null },
        ]);
        ana().answer(&mut answer);
        assert_eq!(
            answer,
            json!([
                { "author": "tech-lead", "owner": "clara" },
                { "author": "tech-lead", "owner": "user" },
                { "author": "tech-lead", "owner": "bruno" },
                { "author": "clara" },
                { "claim": { "by": "deepwork", "owner": "clara" } },
                { "assignee": "tech-lead", "assignee_owner": "clara" },
                { "assignee": "tech-lead", "assignee_owner": "user" },
                { "assignee": "user", "assignee_owner": null },
            ])
        );
    }

    #[test]
    fn who_works_and_who_completed_are_names_too() {
        let mut answer = json!({
            "working": [{ "who": "tech-lead", "owner": "ana" }, { "who": "tech-lead" }, { "who": "" }],
            "milestones": [{ "completed_by": "ana" }, { "completed_by": "user" }],
            "criteria": [{ "by": "tech-lead", "owner": "bruno" }],
        });
        ana().answer(&mut answer);
        assert_eq!(
            answer,
            json!({
                "working": [
                    { "who": "tech-lead", "owner": "user" },
                    { "who": "tech-lead", "owner": "clara" },
                    { "who": "" },
                ],
                "milestones": [{ "completed_by": "user" }, { "completed_by": "clara" }],
                "criteria": [{ "by": "tech-lead", "owner": "bruno" }],
            })
        );
        let mut asked = json!({ "assignees": ["user", "clara", "tech-lead"] });
        ana().payload(&mut asked);
        assert_eq!(asked, json!({ "assignees": ["ana", "user", "tech-lead"] }));
    }

    #[test]
    fn what_a_member_brings_is_theirs() {
        let mut tickets = json!([{
            "created_by": "user",
            "comments": [{ "author": "tech-lead" }, { "author": "user" }, { "author": "bruno" }],
        }]);
        ana().import(&mut tickets);
        assert_eq!(
            tickets,
            json!([{
                "created_by": "ana",
                "comments": [
                    { "author": "tech-lead", "owner": "ana" },
                    { "author": "ana" },
                    // Not Bruno's word: what a machine of Ana's says he wrote.
                    { "author": "bruno", "owner": "ana" },
                ],
            }])
        );
    }

    #[test]
    fn a_write_is_signed_and_never_in_the_name_of_another_person() {
        let sign = |function_id: &str, fields: Value| {
            let mut fields = fields;
            ana().payload(&mut fields);
            let mut fields = fields.as_object().cloned().unwrap();
            ana()
                .sign(function_id, &mut fields)
                .map(|()| Value::Object(fields))
        };
        for unnamed in [
            json!({}),
            json!({ "author": null }),
            json!({ "author": " " }),
        ] {
            let signed = sign("kanban::comment::create", unnamed).unwrap();
            assert_eq!(signed["author"], "ana");
        }
        let agent = sign("kanban::ticket::move", json!({ "actor": "tech-lead" })).unwrap();
        assert_eq!(agent["actor"], "tech-lead");
        for other in ["bruno", "Bruno", "clara"] {
            let refused = sign("kanban::ticket::move", json!({ "actor": other })).unwrap_err();
            assert!(refused.to_string().contains(NOT_YOU), "{other}: {refused}");
        }
        let read = sign("kanban::comment::list", json!({ "author": "bruno" })).unwrap();
        assert_eq!(read, json!({ "author": "bruno" }), "reading is free");
    }

    #[test]
    fn a_sink_is_built_from_a_uuid_and_nothing_else() {
        assert_eq!(
            sink("7f8c1d7e-0b7e-4a57-9f0c-0d6a5a3f3f10").unwrap(),
            "kanban-client-7f8c1d7e0b7e4a579f0c0d6a5a3f3f10::on-change"
        );
        for other in ["", "x::y", "configuration::set"] {
            assert!(sink(other).is_none(), "{other}");
        }
    }

    #[test]
    fn a_machine_names_its_own_prefix_or_none() {
        let sink = |prefix| sink_here("m1", prefix, "s::on-change".into());
        assert_eq!(sink(None).unwrap(), "s::on-change");
        assert_eq!(sink(Some("member-m1")).unwrap(), "member-m1::s::on-change");
        for other in ["member-m2", "configuration", "member-m1::x"] {
            assert!(sink(Some(other)).is_err(), "{other}");
        }
    }

    #[test]
    fn a_token_without_an_end_never_ends() {
        assert!(!over(None));
        assert!(over(Some("2020-01-01T00:00:00Z")));
        assert!(!over(Some("9999-01-01T00:00:00Z")));
    }

    #[test]
    fn two_boards_need_keys_that_differ() {
        let of = |prefixes: &[&str]| -> Vec<String> {
            prefixes.iter().map(|p| (*p).to_string()).collect()
        };
        assert_eq!(shared_prefix(&of(&["KAN"]), &of(&["TEAM"])), None);
        assert_eq!(
            shared_prefix(&of(&["ANA", "KAN"]), &of(&["kan", "TEAM"])).as_deref(),
            Some("KAN")
        );
    }
}
