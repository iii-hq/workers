//! The board of this machine as a team's: what the machines of the others
//! reach here ([`crate::remote`] is their side).
//!
//! **One door.** A machine of the team can call three functions here and no
//! other. [`HELLO_FN`] takes its token and remembers the engine connection it
//! came over; [`CALL_FN`] runs a board function for a connection that said
//! hello; [`ACCEPT_FN`] exchanges an invite for a token. The connection's id
//! comes from the engine, outside the payload, so nobody can claim another's.
//! Every call checks that the machine is still on the team, so removing
//! somebody works at once. [`AUTHENTICATE_FN`] is the same rule for an
//! `rbac-proxy` in front of the engine, which then lets nothing else through.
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

use crate::board::{self, ReleaseRef};
use crate::config;
use crate::events;
use crate::functions::{Ctx, Empty};
use crate::members::{self, Acting, ME, Members};
use crate::store::Refused;

pub const HELLO_FN: &str = "kanban::team::hello";
pub const CALL_FN: &str = "kanban::team::call";
pub const ACCEPT_FN: &str = "kanban::team::accept";
pub const AUTHENTICATE_FN: &str = "kanban::team::authenticate";

/// The code of a call over a connection that did not say hello, or said it to
/// a kanban that restarted since.
pub const HELLO_FIRST: &str = "TEAM_HELLO_FIRST";
/// The code for a token of nobody on the team.
pub const NOT_A_MEMBER: &str = "NOT_A_MEMBER";
/// The code of a write in the name of another person.
pub const NOT_YOU: &str = "NOT_YOU";
/// The code of a function the team cannot reach here.
pub const NOT_ALLOWED: &str = "NOT_ALLOWED";
/// The code when two boards number their tickets alike.
pub const KEY_PREFIX_TAKEN: &str = "KEY_PREFIX_TAKEN";

/// What both sides of a team board must agree on.
pub const PROTOCOL: u32 = 1;
/// The prefix of a team board that had none of its own.
const TEAM_PREFIX: &str = "TEAM";
/// A machine says hello every [`crate::remote::HELLO_EVERY`]; one that has
/// not for this long is gone.
const GONE_AFTER: Duration = Duration::from_secs(100);

pub(crate) fn coded(code: &str, message: impl Into<String>) -> Error {
    Refused::coded(code, message).0
}

/* ── names ────────────────────────────────────────────────────────────── */

/// The fields that name a person or an agent profile, wherever they sit.
const NAME_FIELDS: [&str; 11] = [
    "actor",
    "assignee",
    "assignee_owner",
    "author",
    "by",
    "created_by",
    "exclude_author",
    "lead",
    "owner",
    "recorded_by",
    "user",
];
/// The fields that say who wrote something, next to which `owner` says whose
/// agent that is.
const WRITER_FIELDS: [&str; 3] = ["actor", "author", "by"];
/// The recorded changes whose values are names.
const NAME_CHANGES: [&str; 2] = ["assignee", "lead"];
/// The writes, and the field each is signed in.
const SIGNED: [(&str, &str); 10] = [
    ("kanban::ticket::create", "actor"),
    ("kanban::ticket::update", "actor"),
    ("kanban::ticket::claim", "actor"),
    ("kanban::ticket::move", "actor"),
    ("kanban::ticket::delete", "actor"),
    ("kanban::ticket::restore", "actor"),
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
    pub fn new(me: &str, team: &Members) -> Self {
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
                    Value::Array(_) | Value::Object(_) => rename(field, name),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// Give everything an agent wrote and that names no owner this one.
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
                .is_some_and(|writer| !is_person(writer));
            if agent && fields.get("owner").is_none_or(Value::is_null) {
                fields.insert("owner".into(), json!(owner));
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

    /// Call a change of this board on every connected machine.
    pub async fn push(&self, ctx: &Ctx, change: &Value, releases: &[ReleaseRef]) {
        let seats: Vec<(String, String)> = self
            .seats()
            .values()
            .map(|seat| (seat.machine.clone(), seat.sink.clone()))
            .collect();
        if seats.is_empty() {
            return;
        }
        let team = match ctx.members.read().await {
            Ok(team) => team,
            Err(error) => {
                tracing::error!(error, "kanban cannot tell the team of a change");
                return;
            }
        };
        let change = events::pushed(change, releases);
        for (machine, sink) in seats {
            // Removed since its last hello.
            let Some(member) = team.by_machine(&machine) else {
                continue;
            };
            let mut payload = change.clone();
            Names::new(&member.name, &team).answer(&mut payload);
            let call = CallRequest {
                function_id: sink,
                payload,
                action: Some(CallAction::Void),
                timeout_ms: None,
            };
            if let Err(error) = ctx.iii.call(call).await {
                tracing::warn!(member = member.name, %error, "kanban change not sent");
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

pub async fn hello(ctx: Arc<Ctx>, input: HelloInput) -> Result<Hello, Error> {
    let connection = connection()?;
    let team = ctx.members.read().await.map_err(Error::Handler)?;
    let member = team.by_token(&input.token).ok_or_else(|| {
        coded(
            NOT_A_MEMBER,
            "this machine is not on the team any more; ask for a new invite",
        )
    })?;
    let sink =
        sink(&input.client).ok_or_else(|| Error::Handler("`client` is not a uuid".into()))?;
    let arrived = {
        let mut seats = ctx.team.seats();
        let known = seats.values().any(|seat| seat.machine == member.machine);
        seats.insert(
            connection,
            Seat {
                machine: member.machine.clone(),
                sink,
                heard: Instant::now(),
            },
        );
        !known
    };
    if arrived {
        tracing::info!(member = member.name, "a machine of the team connected");
    }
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
}

fn acting(ctx: &Ctx, team: &Members, connection: &str) -> Result<Acting, Error> {
    let machine = {
        let mut seats = ctx.team.seats();
        let seat = seats
            .get_mut(connection)
            .ok_or_else(|| coded(HELLO_FIRST, "this connection has not said hello"))?;
        seat.heard = Instant::now();
        seat.machine.clone()
    };
    team.by_machine(&machine).ok_or_else(|| {
        coded(
            NOT_A_MEMBER,
            "this machine is not on the team any more; ask for a new invite",
        )
    })
}

pub async fn call(ctx: Arc<Ctx>, input: DoorCall) -> Result<Value, Error> {
    let connection = connection()?;
    let team = ctx.members.read().await.map_err(Error::Handler)?;
    let member = acting(&ctx, &team, &connection)?;
    serve(ctx, &team, member, input).await
}

/// Run a board function for a member, in their names both ways.
pub async fn serve(
    ctx: Arc<Ctx>,
    team: &Members,
    member: Acting,
    input: DoorCall,
) -> Result<Value, Error> {
    let DoorCall {
        function_id,
        payload,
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
    let mut answer = members::acting_as(member, handler(ctx, payload)).await?;
    names.answer(&mut answer);
    Ok(answer)
}

/* ── getting in ───────────────────────────────────────────────────────── */

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AuthenticateInput {
    #[serde(default)]
    pub headers: Map<String, Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Admitted {
    pub allowed_functions: Vec<String>,
    pub allow_function_registration: bool,
    pub context: Value,
}

/// `auth_function_id` of an rbac-proxy in front of the engine: a member's
/// token opens the door, an invite only what exchanges it, anything else
/// nothing.
pub async fn authenticate(ctx: Arc<Ctx>, input: AuthenticateInput) -> Result<Admitted, Error> {
    let bearer = input
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
        .and_then(|(_, value)| value.as_str())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or_default();
    let team = ctx.members.read().await.map_err(Error::Handler)?;
    let (functions, member) = if let Some(member) = team.by_token(bearer) {
        (vec![HELLO_FN, CALL_FN], member.name)
    } else if let Some(invite) = team.invite_for(bearer, &board::now()) {
        (vec![ACCEPT_FN], invite.name.clone())
    } else {
        return Err(coded(NOT_A_MEMBER, "not a member of this team board"));
    };
    Ok(Admitted {
        allowed_functions: functions.into_iter().map(String::from).collect(),
        // Its sink. Only this worker calls it, by an id it builds itself.
        allow_function_registration: true,
        context: json!({ "kanban_member": member }),
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AcceptInput {
    pub code: String,
    pub protocol: u32,
    /// The prefixes of the keys on the board of the machine that joins.
    pub key_prefixes: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Accepted {
    pub token: String,
    pub member: String,
    pub host: String,
}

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

pub async fn accept(ctx: Arc<Ctx>, input: AcceptInput) -> Result<Accepted, Error> {
    // Before the invite is used up.
    if input.protocol != PROTOCOL {
        return Err(Error::Handler(format!(
            "this kanban and the team's ({}) do not work together; update the older one",
            env!("CARGO_PKG_VERSION")
        )));
    }
    if let Some(prefix) = shared_prefix(&input.key_prefixes, &prefixes(&ctx).await?) {
        return Err(prefix_taken(&prefix));
    }
    let joined = ctx
        .members
        .update(|team| {
            let joined = team.join(&input.code, &board::now())?;
            Ok(Accepted {
                token: joined.token,
                member: joined.name,
                host: team.host().to_string(),
            })
        })
        .await?;
    tracing::info!(member = joined.member, "a machine joined the team board");
    events::announce_reload(&ctx).await;
    Ok(joined)
}

/// A machine leaves; its token stops working. Through the door only.
pub async fn leave(ctx: Arc<Ctx>, _: Empty) -> Result<Value, Error> {
    let member = members::acting().ok_or_else(|| Error::Handler("nobody is leaving".into()))?;
    ctx.members
        .update(|team| {
            team.leave(&member.machine);
            Ok(())
        })
        .await?;
    ctx.team
        .seats()
        .retain(|_, seat| seat.machine != member.machine);
    events::announce_reload(&ctx).await;
    Ok(json!({ "left": true }))
}

/* ── the team ─────────────────────────────────────────────────────────── */

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetupInput {
    /// What the team calls the person of this machine.
    pub name: String,
    /// The address the team reaches this engine at, `wss://` (or `ws://` inside a private network).
    pub url: String,
    /// Prefix of the ticket keys of the team board. Every kanban starts with KAN, and a key must say which board it
    /// is on, so the team's has to be another one: the present prefix when it is, else TEAM. Tickets that are here
    /// already are renamed.
    #[serde(default)]
    pub prefix: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TeamSetUp {
    pub host: String,
    pub url: String,
    pub prefix: String,
    /// Tickets that got a new key.
    pub rekeyed: usize,
}

/// Make the board of this machine a team's.
pub async fn setup(ctx: Arc<Ctx>, input: SetupInput) -> Result<TeamSetUp, Error> {
    let name = members::clean_name(&input.name).map_err(Error::Handler)?;
    let url = input.url.trim().trim_end_matches('/').to_string();
    crate::remote::check_url(&url).map_err(Error::Handler)?;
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
    let team = ctx.members.read().await.map_err(Error::Handler)?;
    if team.member(&name).is_some() {
        return Err(Error::Handler(format!(
            "{name} is the name of a member already"
        )));
    }
    let rekeyed = rekey(
        ctx.clone(),
        RekeyInput {
            prefix: prefix.clone(),
        },
    )
    .await?
    .rekeyed;
    ctx.members
        .update(|team| {
            team.host = Some(name.clone());
            team.url = Some(url.clone());
            Ok(())
        })
        .await?;
    events::announce_reload(&ctx).await;
    Ok(TeamSetUp {
        host: name,
        url,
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
    let team = ctx.members.read().await.map_err(Error::Handler)?;
    if team.members.iter().any(|m| !m.machines.is_empty())
        && prefixes(&ctx).await? != [prefix.as_str()]
    {
        return Err(Error::Handler(
            "machines have joined this team board; its prefix stays".into(),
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
    pub name: String,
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
    pub name: String,
    pub admin: bool,
    pub expires_at: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct People {
    /// The board is a team's. False: `people` is only you.
    pub team: bool,
    pub people: Vec<Person>,
    /// You may invite and remove others.
    pub admin: bool,
    /// The address of the team board, for whoever may invite.
    pub url: Option<String>,
    /// Open invites, for whoever may invite.
    pub invites: Vec<OpenInvite>,
}

pub async fn people(ctx: Arc<Ctx>, _: Empty) -> Result<People, Error> {
    let team = ctx.members.read().await.map_err(Error::Handler)?;
    let member = members::acting();
    let admin = member.as_ref().is_none_or(|member| member.admin);
    let connected = ctx.team.machines();
    let you = member.as_ref().map(|member| member.name.as_str());
    let host = Person {
        id: if you.is_none() { ME } else { team.host() }.to_string(),
        name: team.host.clone().unwrap_or_else(|| ME.into()),
        you: you.is_none(),
        host: true,
        admin: true,
        connected: true,
        machines: 1,
        active: true,
    };
    let others = team.members.iter().map(|other| {
        let you = you == Some(other.name.as_str());
        Person {
            id: if you { ME } else { &other.name }.to_string(),
            name: other.name.clone(),
            you,
            host: false,
            admin: other.admin,
            connected: other.machines.iter().any(|m| connected.contains(&m.id)),
            machines: other.machines.len(),
            active: !other.machines.is_empty(),
        }
    });
    let now = board::now();
    Ok(People {
        team: team.is_team(),
        people: std::iter::once(host).chain(others).collect(),
        admin,
        url: team.url.clone().filter(|_| admin),
        invites: team
            .invites
            .iter()
            .filter(|invite| admin && invite.expires_at > now)
            .map(|invite| OpenInvite {
                id: invite.id.clone(),
                name: invite.name.clone(),
                admin: invite.admin,
                expires_at: invite.expires_at.clone(),
            })
            .collect(),
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InviteInput {
    /// What the team will call them: one word. The name of a member is another machine of theirs.
    pub name: String,
    /// They may invite and remove others.
    #[serde(default)]
    pub admin: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Invited {
    /// What the person pastes into their kanban (kanban::team::join). It works once.
    pub invite: String,
    pub name: String,
    pub expires_at: String,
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
        .is_some_and(|member| member.name.eq_ignore_ascii_case(input.name.trim()));
    // Anyone may add another machine of their own.
    only_admins(own && !input.admin)?;
    let by = member.map_or_else(|| ME.to_string(), |member| member.name);
    let (invite, code, url) = ctx
        .members
        .update(|team| {
            let url = team.url.clone().filter(|_| team.is_team()).ok_or_else(|| {
                "this board is not a team's yet; name yourself and its address first (kanban::team::setup)"
                    .to_string()
            })?;
            let (invite, code) = team.invite(&input.name, input.admin, &by, chrono::Utc::now())?;
            Ok((invite, code, url))
        })
        .await?;
    Ok(Invited {
        invite: format!("{url}#{code}"),
        name: invite.name,
        expires_at: invite.expires_at,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RemoveInput {
    /// A member's name, or the id of an open invite.
    pub who: String,
}

pub async fn remove(ctx: Arc<Ctx>, input: RemoveInput) -> Result<People, Error> {
    only_admins(false)?;
    ctx.members
        .update(|team| Ok(team.revoke(input.who.trim())?))
        .await?;
    events::announce_reload(&ctx).await;
    people(ctx, Empty {}).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn team() -> Members {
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
            ])
        );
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
