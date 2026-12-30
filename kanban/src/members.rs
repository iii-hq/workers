//! Who works on the team board this machine holds. The `identity` worker
//! keeps the people, their machines, tokens and invites, for every worker with
//! a team; this module keeps what it says in memory, because each call on the
//! team board asks who is who.
//!
//! Without `identity` there is no team, and this machine's board works as
//! ever.
//!
//! The person of this machine is `user` on its board, like on any local
//! board. The others see them as [`Roster::host`].

use std::sync::{Arc, RwLock};

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::dispatch::Ack;
use crate::functions::Ctx;
use crate::store::Refused;

/// The person of the machine a board is on, in what it stores and answers.
pub const ME: &str = "user";
/// The code when something needs the `identity` worker and it is not here.
pub const NO_IDENTITY: &str = "NO_IDENTITY_WORKER";
/// The code when that worker is here and older than invites for anybody.
pub const OLD_IDENTITY: &str = "OLD_IDENTITY_WORKER";
const ON_TEAM_CHANGE: &str = "kanban::on-team-change";
const TIMEOUT_MS: u64 = 15_000;
/// Joining asks the server twice when this machine was on the team before:
/// what it has is tried first, and a door that turns it away gives no answer.
const JOIN_TIMEOUT_MS: u64 = 60_000;

/// The code while `identity` cannot say who somebody is.
const IDENTITY_UNAVAILABLE: &str = "IDENTITY_UNAVAILABLE";

/// `identity` gave no answer that holds: it is restarting, or cannot ask the
/// provider now. What it said last still stands.
pub fn no_word(error: &Error) -> bool {
    match error {
        Error::Remote { code, .. } => [NO_IDENTITY, IDENTITY_UNAVAILABLE, "invocation_stopped"]
            .iter()
            .any(|known| code.eq_ignore_ascii_case(known)),
        Error::Timeout => true,
        _ => false,
    }
}

/// Call a function of the `identity` worker of this engine.
pub async fn identity(iii: &IIIClient, function: &str, payload: Value) -> Result<Value, Error> {
    let answer = iii
        .call(CallRequest {
            function_id: format!("identity::{function}"),
            payload,
            action: None,
            timeout_ms: Some(if function == "join" {
                JOIN_TIMEOUT_MS
            } else {
                TIMEOUT_MS
            }),
        })
        .await;
    answer.map_err(|error| match &error {
        Error::Remote { code, .. } if code.eq_ignore_ascii_case("function_not_found") => {
            Refused::coded(
                NO_IDENTITY,
                "a team board needs the identity worker, which knows the people of the team; add it with `iii call compose::add worker=identity`",
            )
            .0
        }
        _ => error,
    })
}

/// Refuses where the `identity` worker is older than invite links, which it
/// would answer with an error that helps nobody. Whoever updates kanban alone
/// has that one.
pub async fn knows_links(iii: &IIIClient) -> Result<(), Error> {
    let page = iii
        .call(CallRequest {
            function_id: "engine::functions::info".into(),
            payload: json!({ "function_id": "identity::invite-page" }),
            action: None,
            timeout_ms: Some(TIMEOUT_MS),
        })
        .await;
    match page {
        Err(Error::Remote { code, .. }) if code.eq_ignore_ascii_case("not_found") => {
            // Without any it says so instead.
            identity(iii, "servers::list", json!({})).await?;
            Err(Refused::coded(
                OLD_IDENTITY,
                "invite links need a newer identity worker on this machine; update it with `iii call compose::add worker=identity`",
            )
            .0)
        }
        // Whatever else went wrong, the call itself says it.
        _ => Ok(()),
    }
}

/* ── who is calling ───────────────────────────────────────────────────── */

/// The member a call came from, for as long as it is handled.
#[derive(Debug, Clone)]
pub struct Acting {
    pub name: String,
    /// [`Machine::id`].
    pub machine: String,
    /// When that machine joined.
    pub since: String,
    /// When the member did.
    pub joined: String,
    pub admin: bool,
    /// Every name that is a person's, `user` included.
    pub people: Vec<String>,
}

tokio::task_local! {
    static ACTING: Acting;
}

pub async fn acting_as<F: Future>(member: Acting, handle: F) -> F::Output {
    ACTING.scope(member, handle).await
}

/// The member whose machine made the call being handled; `None` for a call
/// made on this machine.
pub fn acting() -> Option<Acting> {
    ACTING.try_with(Clone::clone).ok()
}

/// What the board calls the person this call is for: the calling member, or
/// `user` on this machine.
pub fn me() -> String {
    acting().map_or_else(|| ME.to_string(), |member| member.name)
}

/// Whether this call names a person by `name`.
pub fn is_person(name: &str) -> bool {
    acting().map_or(name == ME, |member| {
        member.people.iter().any(|person| person == name)
    })
}

/// Whose agent `name` is when this call writes it: the calling member, or
/// nobody for a person and for an agent of this machine.
pub fn owner_of(name: &str) -> Option<String> {
    ACTING
        .try_with(|member| {
            let person = member.people.iter().any(|person| person == name);
            (!person).then(|| member.name.clone())
        })
        .ok()
        .flatten()
}

/* ── the people ───────────────────────────────────────────────────────── */

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Machine {
    pub id: String,
    /// When it joined.
    pub since: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Member {
    /// What the board stores: it never changes and is never given to another.
    pub name: String,
    /// What people read.
    #[serde(default)]
    pub display_name: Option<String>,
    /// May invite and remove others from their own machine.
    #[serde(default)]
    pub admin: bool,
    /// False: not on the team any more. Tickets keep the name.
    #[serde(default)]
    pub active: bool,
    pub joined_at: String,
    #[serde(default)]
    pub machines: Vec<Machine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Invite {
    pub id: String,
    /// Empty for one for anybody who has it.
    pub name: String,
    #[serde(default)]
    pub anyone: bool,
    /// How many machines came in with one for anybody.
    #[serde(default)]
    pub used: u32,
    #[serde(default)]
    pub admin: bool,
    pub expires_at: String,
}

/// `identity::team::get`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Roster {
    /// False: this engine has no team.
    #[serde(default)]
    pub team: bool,
    /// What the others call the person of this machine.
    #[serde(default)]
    pub host: Option<String>,
    /// The address the others reach this engine at.
    #[serde(default)]
    pub url: Option<String>,
    /// Whose accounts come in by that address without an invite.
    #[serde(default)]
    pub accounts: Option<String>,
    #[serde(default)]
    pub members: Vec<Member>,
    #[serde(default)]
    pub invites: Vec<Invite>,
}

impl Roster {
    /// What the others call the person of this machine.
    pub fn host(&self) -> &str {
        self.host.as_deref().unwrap_or("host")
    }

    /// Every name that is a person's on the board, as the board stores it.
    pub fn people(&self) -> Vec<String> {
        std::iter::once(ME.to_string())
            .chain(self.members.iter().map(|member| member.name.clone()))
            .collect()
    }

    /// The member this machine is of, while they are on the team.
    pub fn by_machine(&self, id: &str) -> Option<Acting> {
        self.members
            .iter()
            .filter(|member| member.active)
            .find_map(|member| {
                let machine = member.machines.iter().find(|machine| machine.id == id)?;
                Some(Acting {
                    name: member.name.clone(),
                    machine: machine.id.clone(),
                    since: machine.since.clone(),
                    joined: member.joined_at.clone(),
                    admin: member.admin,
                    people: self.people(),
                })
            })
    }
}

/// The last roster `identity` gave.
#[derive(Default)]
pub struct Members {
    roster: RwLock<Arc<Roster>>,
    /// One read at a time, so an older answer never replaces a newer one.
    reading: tokio::sync::Mutex<()>,
}

impl Members {
    pub fn roster(&self) -> Arc<Roster> {
        self.roster
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Read it again. The last one stays when `identity` does not answer.
    pub async fn refresh(&self, iii: &IIIClient) -> Result<Arc<Roster>, Error> {
        let _reading = self.reading.lock().await;
        let answer = identity(iii, "team::get", json!({})).await?;
        let roster: Roster =
            serde_json::from_value(answer).map_err(|error| Error::Serde(error.to_string()))?;
        let roster = Arc::new(roster);
        *self.roster.write().unwrap_or_else(|p| p.into_inner()) = roster.clone();
        Ok(roster)
    }
}

/// What an observer delivers of `identity::on-change`. All of it is read again
/// whatever changed, so any delivery will do.
#[derive(Debug, Deserialize, JsonSchema)]
struct TeamChanged {
    /// What `identity` said: who joined, was removed, …
    #[serde(default)]
    #[allow(dead_code)]
    input: Option<Value>,
}

/// Keep the roster as `identity` has it. The observer waits for that worker
/// when it is not here yet, and every hello of a machine reads the roster too
/// ([`crate::team::hello`]), so an event that is lost is made up for.
pub fn follow(ctx: &Arc<Ctx>) {
    let handler = ctx.clone();
    ctx.iii.register_function(
        ON_TEAM_CHANGE,
        RegisterFunction::new_async(move |_: TeamChanged| {
            let ctx = handler.clone();
            async move {
                ctx.members.refresh(&ctx.iii).await?;
                crate::events::announce_reload(&ctx).await;
                Ok::<_, Error>(Ack { ok: true })
            }
        })
        .description("Internal: read the people of the team again after a change.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );
    ctx.iii
        .observe(Source::function("identity::on-change"), ON_TEAM_CHANGE);
    let ctx = ctx.clone();
    tokio::spawn(async move {
        if let Err(error) = ctx.members.refresh(&ctx.iii).await {
            tracing::info!(%error, "kanban has no team");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "2026-12-27T10:00:00.000Z";

    #[test]
    fn a_machine_is_of_its_member_until_they_leave() {
        let roster: Roster = serde_json::from_value(json!({
            "team": true,
            "host": "clara",
            "members": [
                { "name": "ana", "display_name": "Ana", "active": true, "joined_at": "1", "admin": true,
                  "machines": [{ "id": "m1", "since": "2", "expires_at": null }] },
                { "name": "bruno", "active": false, "joined_at": "1", "machines": [{ "id": "m4", "since": "1" }] },
            ],
        }))
        .unwrap();
        let ana = roster.by_machine("m1").unwrap();
        assert_eq!(
            (ana.name.as_str(), ana.since.as_str(), ana.admin),
            ("ana", "2", true)
        );
        assert!(roster.by_machine("m4").is_none(), "left");
        assert_eq!(
            roster.people(),
            ["user", "ana", "bruno"],
            "the name stays theirs"
        );
        assert_eq!(roster.host(), "clara");
        let none: Roster = serde_json::from_value(json!({ "team": false })).unwrap();
        assert_eq!(none, Roster::default());
    }

    #[tokio::test]
    async fn an_owner_is_the_calling_member_and_only_of_agents() {
        assert_eq!(owner_of("tech-lead"), None, "this machine's own agent");
        let ana = Acting {
            name: "ana".into(),
            machine: "m".into(),
            since: NOW.into(),
            joined: NOW.into(),
            admin: false,
            people: vec![ME.into(), "ana".into(), "bruno".into()],
        };
        acting_as(ana, async {
            assert_eq!(owner_of("tech-lead").as_deref(), Some("ana"));
            for person in ["ana", "bruno", ME] {
                assert_eq!(owner_of(person), None, "{person}");
            }
        })
        .await;
    }
}
