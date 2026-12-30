//! The `identity::*` functions.
//!
//! **Two sides.** On the engine a team is on, `verify`, `team::*` and
//! `member::*` say who is who. On a member's machine, `join`, `token` and
//! `servers::list` are how the workers there get in. A member's identity
//! reaches the other side through two functions only, [`ACCEPT_FN`] and
//! [`CALL_FN`], and each call through the second carries a token: nothing of
//! this worker takes a caller's word for who they are.

use std::convert::Infallible;
use std::sync::{Arc, RwLock};

use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, InvocationCtx, RegisterFunction};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::client::{self, Server, Servers};
use crate::config::IdentityConfig;
use crate::door::{self, Door, Page};
use crate::provider::{self, REFUSED, SIGN_IN_REQUIRED, Token, UNAVAILABLE, coded};
use crate::team::{self, INVITE, JoinRefused, Person, Roster, Store, TOKEN_PREFIX, Team};

pub const VERIFY_FN: &str = "identity::verify";
pub const TEAM_FN: &str = "identity::team::get";
pub const SETUP_FN: &str = "identity::team::setup";
pub const INVITE_FN: &str = "identity::member::invite";
pub const REMOVE_FN: &str = "identity::member::remove";
pub const AUTHENTICATE_FN: &str = "identity::authenticate";
pub const ACCEPT_FN: &str = "identity::team::accept";
pub const CALL_FN: &str = "identity::team::call";
pub const JOIN_FN: &str = "identity::join";
pub const LEAVE_FN: &str = "identity::leave";
pub const SERVERS_FN: &str = "identity::servers::list";
pub const TOKEN_FN: &str = "identity::token";
pub const PAGE_FN: &str = "identity::invite-page";
pub const ON_CHANGE_FN: &str = "identity::on-change";
/// What a member's machine may ask for through [`CALL_FN`] besides
/// [`TEAM_FN`], [`INVITE_FN`] and [`REMOVE_FN`].
const WHOAMI: &str = "whoami";
const LEAVE: &str = "leave";

/// The code of what only an admin of the team, or only a named worker, may do.
pub const NOT_ALLOWED: &str = "NOT_ALLOWED";
/// The code for an invite that is no good any more.
pub const INVITE_REFUSED: &str = "INVITE_REFUSED";
/// The code for the name that somebody says with an invite for anybody: none, not a name, or taken.
pub const NAME_REFUSED: &str = "NAME_REFUSED";
/// The code for a join of a team that this machine is on.
pub const ALREADY_JOINED: &str = "ALREADY_JOINED";

/// The code of what an agent asks for and only a person does.
pub const PERSON_ONLY: &str = "PERSON_ONLY";

/// Who comes in and who goes. [`TOKEN_FN`] and [`VERIFY_FN`] are not here: a worker that an agent called asks for them
/// in the same turn, and they have a check of their own.
const PERSONS: [&str; 5] = [SETUP_FN, INVITE_FN, REMOVE_FN, JOIN_FN, LEAVE_FN];

pub struct Ctx {
    pub iii: Arc<IIIClient>,
    config: RwLock<IdentityConfig>,
    pub team: Store<Team>,
    pub servers: Store<Servers>,
}

impl Ctx {
    pub fn new(iii: Arc<IIIClient>, config: IdentityConfig) -> Self {
        Self {
            iii,
            team: Store::new(config.file("team.json")),
            servers: Store::new(config.file("servers.json")),
            config: RwLock::new(config),
        }
    }

    pub fn config(&self) -> IdentityConfig {
        self.config
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn apply(&self, next: IdentityConfig) {
        self.team.move_to(next.file("team.json"));
        self.servers.move_to(next.file("servers.json"));
        *self.config.write().unwrap_or_else(|p| p.into_inner()) = next;
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct Empty {}

/* ── what changed ─────────────────────────────────────────────────────── */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Event {
    /// A team was set up here, or its address or its host's name changed.
    #[serde(rename = "team.setup")]
    TeamSetUp,
    #[serde(rename = "member.invited")]
    Invited,
    /// A machine joined: of a new member, or another one of theirs.
    #[serde(rename = "member.joined")]
    Joined,
    /// A machine left on its own.
    #[serde(rename = "member.left")]
    Left,
    /// A member was removed, or an open invite taken back.
    #[serde(rename = "member.removed")]
    Removed,
    /// This machine joined a team on another engine.
    #[serde(rename = "server.joined")]
    ServerJoined,
    #[serde(rename = "server.left")]
    ServerLeft,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Change {
    pub event: Event,
    /// Whom it is about, for `member.*`.
    pub name: Option<String>,
    /// The `host[:port]`, for `server.*`.
    pub server: Option<String>,
    pub at: String,
}

async fn announce(ctx: &Ctx, event: Event, name: Option<&str>, server: Option<&str>) {
    if !ctx.iii.is_observed(ON_CHANGE_FN) {
        return;
    }
    let change = Change {
        event,
        name: name.map(str::to_string),
        server: server.map(str::to_string),
        at: team::now(),
    };
    let call = CallRequest {
        function_id: ON_CHANGE_FN.into(),
        payload: json!(change),
        action: Some(CallAction::Void),
        timeout_ms: None,
    };
    if let Err(error) = ctx.iii.call(call).await {
        tracing::warn!(%error, "identity could not tell of a change");
    }
}

/* ── whose token it is ────────────────────────────────────────────────── */

fn failed(why: String) -> Error {
    Error::Handler(why)
}

/// The team's file does not work. What is wrong with it is for the log here: who asks may be on another machine.
fn not_kept(why: String) -> Error {
    tracing::error!(%why, "identity cannot read or keep who is on the team");
    coded(
        UNAVAILABLE,
        "the team's engine cannot read or keep who is on the team; the log of its identity worker says why",
    )
}

fn nobody() -> Error {
    coded(
        REFUSED,
        "this machine is not on the team; ask for a new invite",
    )
}

#[derive(Deserialize, JsonSchema)]
pub struct VerifyInput {
    /// What `identity::token` gave on the machine that presents it.
    pub token: String,
}

pub async fn verify(ctx: Arc<Ctx>, input: VerifyInput) -> Result<Person, Error> {
    let asking = iii_sdk::current_invocation()
        .and_then(|call| call.caller)
        .and_then(|caller| caller.function_id);
    if let Some(door) = asking {
        cannot_be_watched(&ctx, &door).await?;
    }
    whose(&ctx, &input.token).await
}

/// Who may call a function through rbac-proxy may also observe it, and an observer gets what the others send: here,
/// every member the tokens of all. A worker with such a door does not work at all, so that nobody ships one.
async fn cannot_be_watched(ctx: &Ctx, door: &str) -> Result<(), Error> {
    let info = ctx.iii.call(CallRequest {
        function_id: "engine::functions::info".into(),
        payload: json!({ "function_id": door }),
        action: None,
        timeout_ms: Some(5_000),
    });
    match info.await {
        Ok(info) if info["observable"] == json!(false) || info["private"] == json!(true) => Ok(()),
        Ok(_) => Err(coded(
            NOT_ALLOWED,
            format!(
                "{door} gets tokens, and every member could observe it and read them; its worker has to register it with observable: false"
            ),
        )),
        // Of a namespace that no member reaches.
        Err(Error::Remote { code, .. }) if code == "NOT_FOUND" => Ok(()),
        Err(_) => Err(coded(UNAVAILABLE, "the engine did not say who asks")),
    }
}

async fn whose(ctx: &Ctx, token: &str) -> Result<Person, Error> {
    let team = ctx.team.read().await.map_err(not_kept)?;
    if token.starts_with(TOKEN_PREFIX) {
        return team.by_token(token).ok_or_else(nobody);
    }
    // An invite is not one of the provider's tokens to look at.
    if team::is_like_a_code(token) {
        return Err(nobody());
    }
    let provider = ctx.config().provider;
    let (Some(url), false, false) = (&team.url, provider.is_empty(), token.is_empty()) else {
        return Err(nobody());
    };
    let account = provider::verify(&ctx.iii, &provider, token, &client::host_of(url))
        .await
        .map_err(|error| match error {
            Error::Remote { code, message, .. } if code == SIGN_IN_REQUIRED => {
                coded(REFUSED, message)
            }
            error => error,
        })?;
    account
        .check(&team::now())
        .map_err(|why| coded(UNAVAILABLE, format!("identity-{provider} answered {why}")))?;
    let (person, new) = ctx
        .team
        .update(|team| {
            let known = team
                .members
                .iter()
                .any(|member| member.machines.iter().any(|m| m.id == account.machine));
            // The settings may name another team's file since the provider was asked.
            if team.url.as_deref() != Some(url) {
                return Err(coded(
                    UNAVAILABLE,
                    "the team of this engine just changed; try again",
                ));
            }
            Ok((team.admit(&provider, &account, &team::now()), !known))
        })
        .await
        .map_err(not_kept)??;
    let person = person.ok_or_else(|| {
        coded(
            REFUSED,
            "an admin took you off this team; ask for an invite to come back",
        )
    })?;
    if new {
        tracing::info!(
            name = person.name,
            provider,
            "a machine came in with an account"
        );
        announce(ctx, Event::Joined, Some(&person.name), None).await;
    }
    Ok(person)
}

/* ── the team ─────────────────────────────────────────────────────────── */

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct TeamInput {
    /// The team of another engine that this machine joined, by its `host[:port]`. Left out: the team of this engine.
    #[serde(default)]
    pub server: Option<String>,
}

pub async fn team_get(ctx: Arc<Ctx>, input: TeamInput) -> Result<Roster, Error> {
    if let Some(server) = &input.server {
        return there(&ctx, server, TEAM_FN, json!({})).await;
    }
    let team = ctx.team.read().await.map_err(not_kept)?;
    Ok(with_accounts(&ctx, team.roster(&team::now())))
}

fn with_accounts(ctx: &Ctx, roster: Roster) -> Roster {
    Roster {
        accounts: Some(ctx.config().provider).filter(|provider| !provider.is_empty()),
        ..roster
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetupInput {
    /// What the team calls the person of this machine: one word. It stays once somebody joined.
    pub name: String,
    /// The address the others reach this engine at: `wss://`, or `ws://` inside a private network.
    pub url: String,
}

pub async fn setup(ctx: Arc<Ctx>, input: SetupInput) -> Result<Roster, Error> {
    let url = input.url.trim().trim_end_matches('/').to_string();
    client::check_url(&url).map_err(failed)?;
    let roster = ctx
        .team
        .update(|team| {
            team.set_up(&input.name, &url, &team::now())?;
            Ok(team.roster(&team::now()))
        })
        .await
        .map_err(not_kept)?
        .map_err(failed)?;
    announce(&ctx, Event::TeamSetUp, None, None).await;
    Ok(with_accounts(&ctx, roster))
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
    /// Who invites, when a worker asks for a member. Left out: the person of this machine.
    #[serde(default)]
    pub invited_by: Option<String>,
    /// The team of another engine that this machine joined. Left out: the team of this engine.
    #[serde(default)]
    pub server: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Invited {
    pub id: String,
    /// Empty for one for anybody.
    pub name: String,
    /// What the person passes to `identity::join`. It works for a week: once, or for anybody when it has no name.
    pub invite: String,
    /// The same invite as a page to open in a browser. Null without an `invite_door` in the settings.
    #[serde(default)]
    pub link: Option<String>,
    pub expires_at: String,
    /// The name is of somebody who is on the team, or was: whoever uses the invite is that person, on one more
    /// machine. For somebody else, take it back (`identity::member::remove` with `id`) and invite another name.
    #[serde(default)]
    pub existing: bool,
}

/// Whom a change is about; nobody for an invite for anybody.
fn named(name: &str) -> Option<&str> {
    (!name.is_empty()).then_some(name)
}

fn only_admins() -> Error {
    coded(NOT_ALLOWED, "only an admin of the team can do that")
}

pub async fn invite(ctx: Arc<Ctx>, input: InviteInput) -> Result<Invited, Error> {
    if let Some(server) = &input.server {
        let payload = json!({ "name": input.name, "admin": input.admin });
        return there(&ctx, server, INVITE_FN, payload).await;
    }
    invite_by(&ctx, input, None).await
}

/// `by` is the member who asks from another machine. What they may do is looked at in the write itself: they can be
/// removed while the call waits for it.
async fn invite_by(ctx: &Ctx, input: InviteInput, by: Option<Person>) -> Result<Invited, Error> {
    let name = input.name.filter(|name| !name.trim().is_empty());
    if name.is_none() && input.admin {
        return Err(failed(
            "an invite for anybody makes no admins; invite an admin by name".into(),
        ));
    }
    let door = door::page(&ctx.iii, &ctx.config().invite_door).await?;
    let invited = ctx
        .team
        .update(|team| {
            let by = match &by {
                Some(person) => {
                    let person = team.still(person).ok_or_else(nobody)?;
                    // Anyone may add another machine of their own.
                    let own = !input.admin
                        && name
                            .as_deref()
                            .and_then(|name| team::clean_name(name).ok())
                            .is_some_and(|name| team::same(&name, &person.name));
                    if !person.admin && !own {
                        return Err(only_admins());
                    }
                    person.name
                }
                None => input
                    .invited_by
                    .or_else(|| team.host.clone())
                    .unwrap_or_default(),
            };
            let at = chrono::Utc::now();
            let (invite, code) = match &name {
                Some(name) => team.invite(name, input.admin, &by, at),
                None => team.invite_anyone(&by, at),
            }
            .map_err(failed)?;
            let url = match &door {
                Some(page) => door::address(page),
                None => team.url.clone().unwrap_or_default(),
            };
            Ok(Invited {
                invite: format!("{url}#{code}"),
                link: door.as_ref().map(|page| format!("{page}/#{code}")),
                id: invite.id,
                existing: team.member(&invite.name).is_some(),
                name: invite.name,
                expires_at: invite.expires_at,
            })
        })
        .await
        .map_err(not_kept)??;
    announce(ctx, Event::Invited, named(&invited.name), None).await;
    Ok(invited)
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RemoveInput {
    /// A member's name, or the id of an open invite.
    pub who: String,
    /// The team of another engine that this machine joined. Left out: the team of this engine.
    #[serde(default)]
    pub server: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Removed {
    /// Whose place, or whose invite, it was; empty for an invite for anybody.
    pub name: String,
}

pub async fn remove(ctx: Arc<Ctx>, input: RemoveInput) -> Result<Removed, Error> {
    if let Some(server) = &input.server {
        return there(&ctx, server, REMOVE_FN, json!({ "who": input.who })).await;
    }
    remove_by(&ctx, input, None).await
}

async fn remove_by(ctx: &Ctx, input: RemoveInput, by: Option<Person>) -> Result<Removed, Error> {
    let name = ctx
        .team
        .update(|team| {
            if let Some(person) = &by
                && !team.still(person).ok_or_else(nobody)?.admin
            {
                return Err(only_admins());
            }
            team.remove(&input.who).map_err(failed)
        })
        .await
        .map_err(not_kept)??;
    announce(ctx, Event::Removed, named(&name), None).await;
    Ok(Removed { name })
}

/* ── the door, for the machines of the members ────────────────────────── */

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AuthenticateInput {
    #[serde(default)]
    pub headers: Map<String, Value>,
    /// `/`, or `/otel` for the telemetry of a machine, which nobody sends here.
    #[serde(default)]
    pub endpoint: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Admitted {
    /// Patterns a member may call, by namespace.
    pub namespaces: Map<String, Value>,
    pub allowed_functions: Vec<String>,
    pub allow_function_registration: bool,
    /// What every function the machine registers here is under. Without it a member could take an id that is free for
    /// a moment, such as the one that says who is on the team.
    pub function_registration_prefix: String,
    pub context: Value,
}

/// `auth_function_id` of an rbac-proxy in front of this engine: a member's
/// token opens the doors of the workers that serve the team, an open invite
/// only the function that exchanges it, anything else nothing.
pub async fn authenticate(ctx: Arc<Ctx>, input: AuthenticateInput) -> Result<Admitted, Error> {
    if input.endpoint.as_deref().is_some_and(|path| path != "/") {
        return Err(coded(NOT_ALLOWED, "a member's machine connects at / only"));
    }
    let bearer = input
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
        .and_then(|(_, value)| value.as_str())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.trim())
        .unwrap_or_default();
    if team::is_like_a_code(bearer) {
        let team = ctx.team.read().await.map_err(not_kept)?;
        team.invite_for(bearer, &team::now())
            .ok_or_else(|| coded(INVITE_REFUSED, "no open invite has this code"))?;
        return Ok(Admitted {
            namespaces: Map::new(),
            allowed_functions: vec![ACCEPT_FN.into()],
            allow_function_registration: false,
            function_registration_prefix: "invited".into(),
            context: json!({}),
        });
    }
    let person = whose(&ctx, bearer).await?;
    let mut functions = ctx.config().member_functions;
    functions.push(CALL_FN.into());
    Ok(Admitted {
        namespaces: Map::from_iter([("default".to_string(), json!(functions))]),
        allowed_functions: Vec::new(),
        allow_function_registration: true,
        function_registration_prefix: format!("member-{}", person.machine),
        context: json!({ "identity": { "name": person.name, "machine": person.machine } }),
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct AcceptInput {
    pub code: String,
    /// What the team will call the person, for an invite for anybody.
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct Accepted {
    pub token: String,
    pub person: Person,
    pub host: Option<String>,
}

/// The names that the workers of the team use for something else than its people, such as the agents of a board. A
/// worker says them by `<worker>::team::names`, and one without that function has none. An invite with a name does not
/// ask: an admin chose it.
async fn names_in_use(ctx: &Ctx) -> Result<Vec<String>, Error> {
    #[derive(Deserialize)]
    struct Names {
        names: Vec<String>,
    }
    let config = ctx.config();
    let workers: std::collections::BTreeSet<&str> = (config.member_functions.iter())
        .filter_map(|id| id.split_once("::").map(|(worker, _)| worker))
        .collect();
    let mut found = Vec::new();
    for worker in workers {
        let answer = ctx
            .iii
            .call(CallRequest {
                function_id: format!("{worker}::team::names"),
                payload: json!({}),
                action: None,
                timeout_ms: Some(10_000),
            })
            .await;
        match answer.map(serde_json::from_value::<Names>) {
            Ok(Ok(said)) => found.extend(said.names),
            Err(Error::Remote { code, .. }) if code.eq_ignore_ascii_case("function_not_found") => {}
            other => {
                tracing::warn!(worker, answer = ?other.err(), "a worker did not say which names it uses");
                return Err(coded(
                    UNAVAILABLE,
                    "the team cannot say now whether this name is free; try again in a moment",
                ));
            }
        }
    }
    Ok(found)
}

pub async fn accept(ctx: Arc<Ctx>, input: AcceptInput) -> Result<Accepted, Error> {
    // Only for a link that is good, so that a made-up one costs the workers nothing.
    let team = ctx.team.read().await.map_err(not_kept)?;
    let open = team.invite_for(&input.code, &team::now());
    let in_use = match open {
        Some(invite) if invite.anyone => names_in_use(&ctx).await?,
        _ => Vec::new(),
    };
    let accepted = ctx
        .team
        .update(|team| {
            let joined = team.join(&input.code, input.name.as_deref(), &in_use, &team::now())?;
            Ok::<_, JoinRefused>(Accepted {
                token: joined.token,
                person: joined.person,
                host: team.host.clone(),
            })
        })
        .await
        .map_err(not_kept)?
        .map_err(|refused| match refused {
            JoinRefused::Invite(why) => coded(INVITE_REFUSED, why),
            JoinRefused::Name(why) => coded(NAME_REFUSED, why),
        })?;
    tracing::info!(name = accepted.person.name, "a machine joined the team");
    announce(&ctx, Event::Joined, Some(&accepted.person.name), None).await;
    Ok(accepted)
}

#[derive(Deserialize, JsonSchema)]
pub struct DoorInput {
    pub token: String,
    pub function_id: String,
    #[serde(default)]
    pub payload: Value,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Whoami {
    person: Person,
    host: Option<String>,
}

/// What the function that was asked for answers.
#[derive(Serialize, JsonSchema)]
#[serde(untagged)]
pub enum DoorAnswer {
    Whoami(Whoami),
    Team(Roster),
    Invited(Invited),
    Removed(Removed),
    Left { left: bool },
}

fn take<T: DeserializeOwned>(mut payload: Value) -> Result<T, Error> {
    if let Some(fields) = payload.as_object_mut() {
        // Never on to a third engine, and never in another's name.
        fields.remove("server");
        fields.remove("invited_by");
    }
    serde_json::from_value(payload).map_err(|error| Error::Serde(error.to_string()))
}

/// What a member's machine asks about the team, as the person its token says.
pub async fn door(ctx: Arc<Ctx>, input: DoorInput) -> Result<DoorAnswer, Error> {
    // A worker that holds a token may ask here in an agent's turn. To read, that is.
    if ![WHOAMI, TEAM_FN].contains(&input.function_id.as_str()) {
        persons_only()?;
    }
    let person = whose(&ctx, &input.token).await?;
    match input.function_id.as_str() {
        WHOAMI => {
            let host = ctx.team.read().await.map_err(not_kept)?.host;
            Ok(DoorAnswer::Whoami(Whoami { person, host }))
        }
        TEAM_FN => {
            let mut roster = team_get(ctx, TeamInput::default()).await?;
            if !person.admin {
                roster.invites.clear();
            }
            Ok(DoorAnswer::Team(roster))
        }
        INVITE_FN => {
            let invited = invite_by(&ctx, take(input.payload)?, Some(person)).await?;
            Ok(DoorAnswer::Invited(invited))
        }
        REMOVE_FN => {
            let removed = remove_by(&ctx, take(input.payload)?, Some(person)).await?;
            Ok(DoorAnswer::Removed(removed))
        }
        LEAVE => {
            let Ok(()) = ctx
                .team
                .update(|team| {
                    team.leave(&person.machine);
                    Ok::<_, Infallible>(())
                })
                .await
                .map_err(not_kept)?;
            announce(&ctx, Event::Left, Some(&person.name), None).await;
            Ok(DoorAnswer::Left { left: true })
        }
        other => Err(coded(
            NOT_ALLOWED,
            format!("a member's machine cannot call {other} here"),
        )),
    }
}

/// Ask a server this machine joined, as the person of this machine.
async fn there<T: DeserializeOwned>(
    ctx: &Ctx,
    server: &str,
    function_id: &str,
    payload: Value,
) -> Result<T, Error> {
    let servers = ctx.servers.read().await.map_err(failed)?;
    ask(ctx, servers.find(server)?, function_id, payload).await
}

async fn ask<T: DeserializeOwned>(
    ctx: &Ctx,
    server: &Server,
    function_id: &str,
    payload: Value,
) -> Result<T, Error> {
    let token = client::token(&ctx.iii, server).await?.token;
    let door = json!({ "token": token, "function_id": function_id, "payload": payload });
    let answer = client::call_server(&server.url, &token, CALL_FN, door).await?;
    unknown(&server.server, answer)
}

fn unknown<T: DeserializeOwned>(host: &str, answer: Value) -> Result<T, Error> {
    serde_json::from_value(answer).map_err(|_| {
        coded(
            UNAVAILABLE,
            format!("the identity worker on {host} gave an answer this one does not know; update the older one"),
        )
    })
}

/* ── the teams this machine joined ────────────────────────────────────── */

#[derive(Debug, Deserialize, JsonSchema)]
pub struct JoinInput {
    /// The invite as it was sent, a link or the server's address: up to `#` and a code.
    #[serde(default)]
    pub invite: Option<String>,
    /// What the team will call you, for an invite for anybody: one word, which signs what you write and never changes.
    /// Left out: the name of this computer's user. An invite with a name has it already.
    #[serde(default)]
    pub name: Option<String>,
    /// Instead of an invite, the server's address: this machine comes with the account of the `provider` in this
    /// worker's configuration, or of the only one that is here.
    #[serde(default)]
    pub url: Option<String>,
}

pub async fn join(ctx: Arc<Ctx>, input: JoinInput) -> Result<Server, Error> {
    let given = |text: &Option<String>| {
        text.as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let server = match (given(&input.invite), given(&input.url)) {
        (Some(invite), None) => {
            let (url, code) = client::parse_invite(&invite).map_err(failed)?;
            can_join(&ctx, &url).await?;
            by_invite(&ctx, &url, code, given(&input.name)).await?
        }
        (None, Some(url)) => {
            let url = url.trim_end_matches('/');
            client::check_url(url).map_err(failed)?;
            can_join(&ctx, url).await?;
            by_account(&ctx, url).await?
        }
        _ => return Err(failed("pass an invite, or the server's url".into())),
    };
    let Ok(over) = ctx
        .servers
        .update(|servers| {
            let (over, others) = std::mem::take(&mut servers.servers)
                .into_iter()
                .partition::<Vec<_>, _>(|other| other.server == server.server);
            servers.servers = others;
            servers.servers.push(server.clone());
            Ok::<_, Infallible>(over)
        })
        .await
        .map_err(failed)?;
    for secret in over.iter().filter_map(|old| old.secret.as_ref()) {
        client::forget_token(&ctx.iii, secret).await;
    }
    announce(&ctx, Event::ServerJoined, None, Some(&server.server)).await;
    Ok(shown(server))
}

/// A server without where its token is kept.
fn shown(server: Server) -> Server {
    Server {
        secret: None,
        ..server
    }
}

/// Refuses while this machine is on that team. A membership that is over there, by a removal that this machine never
/// heard of, is no reason to turn a new invite down: whoever joins takes its place. A door in front of the engine
/// turns such a machine away without saying why, as a server that is away does; the join itself then fails as well,
/// and nothing here has changed.
async fn can_join(ctx: &Ctx, url: &str) -> Result<(), Error> {
    let host = client::host_of(url);
    let here = ctx.team.read().await.map_err(failed)?.url;
    // A door that is closed now is none that this address leads to.
    let door = door::page(&ctx.iii, &ctx.config().invite_door).await;
    if here
        .into_iter()
        .chain(door.ok().flatten().map(|page| door::address(&page)))
        .any(|here| client::host_of(&here) == host)
    {
        return Err(failed(format!(
            "the team of {host} is on this machine; an invite is for another one"
        )));
    }
    let servers = ctx.servers.read().await.map_err(failed)?;
    if let Ok(known) = servers.find(&host)
        && ask::<Value>(ctx, known, WHOAMI, json!({})).await.is_ok()
    {
        return Err(coded(
            ALREADY_JOINED,
            format!(
                "this machine is on the team of {host} already; to join as somebody else, leave it first ({LEAVE_FN})"
            ),
        ));
    }
    Ok(())
}

async fn by_invite(
    ctx: &Ctx,
    url: &str,
    code: &str,
    name: Option<String>,
) -> Result<Server, Error> {
    let host = client::host_of(url);
    let name = name
        .or_else(suggested_name)
        .filter(|_| team::is_for_anyone(code));
    if let Some(name) = &name {
        team::clean_name(name).map_err(|why| coded(NAME_REFUSED, why))?;
    }
    // An invite works once: whatever can fail here fails before it is used.
    client::can_keep_tokens(&ctx.iii).await?;
    let answer = client::call_server(url, code, ACCEPT_FN, json!({ "code": code, "name": name }))
        .await
        .map_err(|error| match error {
            // A door in front of the engine turns a used invite away like anybody else.
            Error::Remote { code, message, .. } if code == UNAVAILABLE => coded(
                UNAVAILABLE,
                format!(
                    "{message}: the invite may be used already, taken back, or older than a week"
                ),
            ),
            error => error,
        })?;
    let accepted: Accepted = unknown(&host, answer)?;
    let mut server = client::joined(
        url,
        INVITE,
        &accepted.person.name,
        accepted.host,
        team::now(),
    );
    match client::keep_token(&ctx.iii, &host, &accepted.token).await {
        Ok(secret) => server.secret = Some(secret),
        Err(error) => {
            // The server would count a machine that has no token.
            let door = json!({ "token": accepted.token, "function_id": LEAVE, "payload": {} });
            let _ = client::call_server(url, &accepted.token, CALL_FN, door).await;
            return Err(error);
        }
    }
    Ok(server)
}

async fn by_account(ctx: &Ctx, url: &str) -> Result<Server, Error> {
    let provider = match ctx.config().provider {
        set if !set.is_empty() => set,
        _ => provider::only_one(&ctx.iii).await?,
    };
    let server = client::joined(url, &provider, "", None, team::now());
    let Whoami { person, host } = ask(ctx, &server, WHOAMI, json!({})).await?;
    Ok(Server {
        name: person.name,
        host,
        ..server
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ServerInput {
    /// The `host[:port]` or the address of a server in `identity::servers::list`.
    pub server: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LeftServer {
    pub server: String,
    /// The server heard it and does not count this machine any more. A token of an invite is worth nothing now; an
    /// account can come back, until its person is removed there. False: it was away, and still counts a token that
    /// this machine does not have any more. An admin can end that by removing the person, all their machines at once.
    pub told: bool,
}

pub async fn leave(ctx: Arc<Ctx>, input: ServerInput) -> Result<LeftServer, Error> {
    let servers = ctx.servers.read().await.map_err(failed)?;
    let server = servers.find(&input.server)?.clone();
    let told = match ask::<Value>(&ctx, &server, LEAVE, json!({})).await {
        Ok(_) => true,
        // Removed there already.
        Err(Error::Remote { code, .. }) => code == REFUSED,
        Err(_) => false,
    };
    let Ok(()) = ctx
        .servers
        .update(|servers| {
            servers.servers.retain(|other| *other != server);
            Ok::<_, Infallible>(())
        })
        .await
        .map_err(failed)?;
    if let Some(secret) = &server.secret {
        client::forget_token(&ctx.iii, secret).await;
    }
    announce(&ctx, Event::ServerLeft, None, Some(&server.server)).await;
    Ok(LeftServer {
        server: server.server,
        told,
    })
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ServerList {
    pub servers: Vec<Server>,
    /// What to call the person when they join a team with an invite for anybody, unless they say something else: this
    /// computer's user. Null when that is no name.
    pub suggested_name: Option<String>,
}

fn suggested_name() -> Option<String> {
    ["USER", "LOGNAME", "USERNAME"]
        .iter()
        .find_map(|name| std::env::var(name).ok())
        .filter(|name| name != "root")
        .and_then(|name| team::clean_name(&name).ok())
}

pub async fn servers(ctx: Arc<Ctx>, _: Empty) -> Result<ServerList, Error> {
    let known = ctx.servers.read().await.map_err(failed)?;
    Ok(ServerList {
        servers: known.servers.into_iter().map(shown).collect(),
        suggested_name: suggested_name(),
    })
}

/// The name of the worker whose call this is, if it is one of this namespace.
/// By the connection the engine says it came over, never by what it says.
async fn caller(iii: &IIIClient) -> Result<Option<String>, Error> {
    let Some(id) = iii_sdk::current_invocation().and_then(|call| call.caller?.worker_id) else {
        return Ok(None);
    };
    let list = iii
        .call(CallRequest {
            function_id: "engine::workers::list".into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
        .map_err(|_| coded(UNAVAILABLE, "the engine did not say which worker is asking"))?;
    let here = iii.namespace().unwrap_or_default();
    Ok(name_of(&list, &id, &here))
}

fn name_of(workers: &Value, id: &str, here: &str) -> Option<String> {
    let worker = workers["workers"]
        .as_array()?
        .iter()
        .find(|worker| worker["id"] == id)?;
    let theirs = worker["namespace"].as_str().unwrap_or(here);
    provider::same_namespace(theirs, here).then(|| worker["name"].as_str().map(str::to_string))?
}

pub async fn token(ctx: Arc<Ctx>, input: ServerInput) -> Result<Token, Error> {
    let caller = caller(&ctx.iii).await?.unwrap_or_default();
    if !ctx.config().token_consumers.contains(&caller) {
        return Err(coded(
            NOT_ALLOWED,
            format!(
                "{caller:?} is not one of the workers that get this machine's tokens (token_consumers in the identity settings)"
            ),
        ));
    }
    let servers = ctx.servers.read().await.map_err(failed)?;
    client::token(&ctx.iii, servers.find(&input.server)?).await
}

/// What a browser gets that opens an invite: how to use it on that computer. It is the same for everybody, since the
/// code stays in the browser.
pub async fn invite_page(ctx: Arc<Ctx>, _: Empty) -> Result<Page, Error> {
    let host = ctx.team.read().await.map_err(not_kept)?.host;
    Ok(door::invite_page(host.as_deref()))
}

/// Keep the tunnel open that people come in by: its lease ends by itself, and whoever joined comes back by the same
/// address.
pub async fn keep_door(ctx: Arc<Ctx>) {
    let mut lease: Option<door::Lease> = None;
    loop {
        let target = match Door::of(&ctx.config().invite_door) {
            Ok(Door::Tunnel(target)) => Some(target),
            _ => None,
        };
        lease = door::hold(&ctx.iii, target, lease).await;
        tokio::time::sleep(door::LOOK_AGAIN).await;
    }
}

/* ── registration ─────────────────────────────────────────────────────── */

/// Whether an agent's turn is behind this call, through another worker too: the harness puts the chat in the baggage
/// of a turn, which goes along from call to call, and in the metadata of the calls it makes itself. The permission
/// files are only advice to a gate; this holds without one. A command that an agent runs has no such mark.
fn by_agent(call: &InvocationCtx) -> bool {
    let baggage = call.baggage.as_deref().unwrap_or_default();
    let in_a_turn = baggage.split(',').any(|entry| {
        let entry = entry.split(';').next().unwrap_or_default();
        entry
            .split_once('=')
            .is_some_and(|(key, chat)| key.trim() == "iii.session.id" && !chat.trim().is_empty())
    });
    let mark = call.metadata.as_ref().map(|all| &all["__harness_session"]);
    in_a_turn || mark.is_some_and(|chat| !chat.is_null())
}

fn persons_only() -> Result<(), Error> {
    if iii_sdk::current_invocation().is_some_and(|call| by_agent(&call)) {
        return Err(coded(
            PERSON_ONLY,
            "who comes into a team and who goes is for a person to say: ask them to do it",
        ));
    }
    Ok(())
}

fn register<I, O, F, Fut>(
    ctx: &Arc<Ctx>,
    id: &'static str,
    description: &str,
    metadata: Value,
    handler: F,
) where
    I: DeserializeOwned + JsonSchema + Send + 'static,
    O: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Ctx>, I) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<O, Error>> + Send + 'static,
{
    let captured = ctx.clone();
    ctx.iii.register_function(
        id,
        RegisterFunction::new_async(move |input: I| {
            let allowed = match PERSONS.contains(&id) {
                true => persons_only(),
                false => Ok(()),
            };
            let answer = handler(captured.clone(), input);
            async move {
                allowed?;
                answer.await
            }
        })
        .description(description)
        .metadata(metadata)
        // They carry tokens, invites and who is on the team; `identity::on-change` tells of a change.
        .observable(false),
    );
}

pub fn register_events(iii: &IIIClient) {
    iii.register_function(
        ON_CHANGE_FN,
        RegisterFunction::new(|change: Change| Ok::<_, Error>(change))
            .description("Called when somebody is invited to the team of this engine, joins, leaves or is removed (member.*), when the team is set up (team.setup), and when this machine joins or leaves a team on another engine (server.joined, server.left). It names whom or which server; read identity::team::get or identity::servers::list again for the rest. A machine that came with an account and stops renewing it is in no event: look at expires_at.")
            .metadata(json!({ "title": "The team changed" }))
            .private(),
    );
}

pub fn register_all(ctx: &Arc<Ctx>) {
    let title = |title: &str| json!({ "title": title });
    let internal = || json!({ "internal": true, "trace_hidden": true });
    register(
        ctx,
        TEAM_FN,
        "Who is on a team: the person of the machine it is on (host), every member with their machines, and the open invites. The team of this engine, or with `server` one this machine joined.",
        title("Show who is on the team"),
        team_get,
    );
    register(
        ctx,
        SETUP_FN,
        "Make this engine the place of a team: what the others call the person of this machine, and the address they reach it at. Then identity::member::invite. People only.",
        title("Set up a team on this engine"),
        setup,
    );
    register(
        ctx,
        INVITE_FN,
        "Make an invite to the team: with `name` for that person, or for another machine of a member, and it works once; without it for anybody who has the invite, each under a name of their own. It is good for a week and lets them into every worker that serves the team. `link` is the same invite to open in a browser. People only.",
        title("Invite somebody to the team"),
        invite,
    );
    register(
        ctx,
        REMOVE_FN,
        "Take a member off the team with all their machines, or an open invite back. What they wrote stays, and nobody else can take their name. People only.",
        title("Remove somebody from the team"),
        remove,
    );
    register(
        ctx,
        JOIN_FN,
        "Join a team on another engine with an invite, or with this machine's account at the configured provider (url). The workers here that work with a team (kanban, chat-client) then reach it. People only.",
        title("Join a team"),
        join,
    );
    register(
        ctx,
        LEAVE_FN,
        "Leave a team on another engine: this machine's token there stops working. What the person wrote stays. People only.",
        title("Leave a team"),
        leave,
    );
    register(
        ctx,
        SERVERS_FN,
        "The teams on other engines that this machine joined, and what each calls its person.",
        title("List the teams this machine joined"),
        servers,
    );
    register(
        ctx,
        VERIFY_FN,
        "For a worker that serves a team, on the team's engine: whose token this is. Ask at every hello, then tie the answer to the connection the hello came over, never to a field of a payload. NOT_A_MEMBER: nobody's, or not any more. IDENTITY_UNAVAILABLE: nobody can say now, try again.",
        internal(),
        verify,
    );
    register(
        ctx,
        TOKEN_FN,
        "For a worker that connects to a team, on a member's machine: this machine's token there. Ask before every connection and every hello, and keep it nowhere. NOT_JOINED and SIGN_IN_REQUIRED need the person; IDENTITY_UNAVAILABLE passes. Only for the workers in `token_consumers`.",
        internal(),
        token,
    );
    register(
        ctx,
        AUTHENTICATE_FN,
        "Internal: auth_function_id of the rbac-proxy in front of a team's engine. Lets members reach the doors of the workers that serve the team, and an open invite be exchanged.",
        internal(),
        authenticate,
    );
    register(
        ctx,
        ACCEPT_FN,
        "Internal: a machine exchanges its invite for a token.",
        internal(),
        accept,
    );
    register(
        ctx,
        PAGE_FN,
        "Internal: page_function_id of the rbac-proxy in front of a team's engine. What a browser shows that opens an invite's link.",
        internal(),
        invite_page,
    );
    register(
        ctx,
        CALL_FN,
        "Internal: a member's machine asks about the team, as whoever its token says.",
        internal(),
        door,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agents_turn_is_told_by_the_harnesss_marks() {
        let call = |baggage: Option<&str>, metadata: Option<Value>| InvocationCtx {
            function_id: INVITE_FN.into(),
            invocation_id: "i-1".into(),
            caller: None,
            activation: None,
            observe_depth: 0,
            metadata,
            traceparent: None,
            baggage: baggage.map(str::to_string),
        };
        for turn in [
            call(Some("iii.session.id=s-1"), None),
            call(Some("a=b, iii.session.id=s%201;x=y,c=d"), None),
            call(None, Some(json!({ "__harness_session": "s-1" }))),
        ] {
            assert!(by_agent(&turn), "{turn:?}");
        }
        for person in [
            call(None, None),
            call(Some(""), None),
            call(Some("iii.session.id=,iii.session.name=x"), None),
            call(Some("x=iii.session.id"), Some(json!({ "other": 1 }))),
            call(None, Some(json!("text"))),
        ] {
            assert!(!by_agent(&person), "{person:?}");
        }
    }

    #[test]
    fn a_worker_of_another_namespace_is_not_the_one_of_that_name() {
        let workers = json!({ "workers": [
            { "id": "1", "name": "kanban", "namespace": "default" },
            { "id": "2", "name": "kanban", "namespace": "other" },
            { "id": "3", "name": null },
        ]});
        assert_eq!(name_of(&workers, "1", "").as_deref(), Some("kanban"));
        for (id, here) in [("2", ""), ("1", "other"), ("3", ""), ("4", "")] {
            assert_eq!(name_of(&workers, id, here), None, "{id} from {here:?}");
        }
    }

    #[test]
    fn a_member_asks_in_nobody_elses_name() {
        let taken: InviteInput = take(json!({
            "name": "bia", "invited_by": "clara", "server": "other"
        }))
        .unwrap();
        assert!(taken.invited_by.is_none() && taken.server.is_none());
    }
}
