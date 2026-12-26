//! Who is calling (ARCHITECTURE §5.2). The authority is built from what the
//! engine stamps and an agent cannot forge, never from the payload:
//!
//! * the baggage key `iii.session.id` (the call was born in an agent's chain:
//!   a function an agent calls, a workflow node, any worker those called), or
//! * the call metadata `__harness_session`, which the harness stamps on the
//!   calls it dispatches;
//! * anything else is the person (`local`): the Console, the CLI, their code.
//!
//! `cloud` exists only on `remote::execute`, and only after the caller check
//! of §5.3 (phase 7), so it is never produced here.

use iii_activity::channel::CHANNEL_METADATA_KEY;
use iii_activity::{
    Actor, Authority, ExecutionContext, IIICLOUD_REFERENCE, Origin, Via, caller_functions,
};
use iii_sdk::Error;
use iii_sdk::protocol::CallRequest;
use serde_json::{Value, json};

use rusqlite::OptionalExtension;

use crate::ctx::Ctx;
use crate::functions::remote;
use crate::store::Store;
use crate::store::rows;

/// The metadata key the harness stamps on the calls made for a session.
pub const SESSION_STAMP: &str = "__harness_session";

/// What a reader may see: an agent sees its own project plus infrastructure.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    pub project_id: Option<String>,
    /// More projects it may read: a conversation iii cloud opened about the
    /// machine reads the shared ones (company view §3.7).
    pub projects: Vec<String>,
}

impl Scope {
    pub fn project(project_id: Option<String>) -> Self {
        Self {
            project_id,
            projects: Vec::new(),
        }
    }

    pub fn allows(&self, project_id: Option<&str>, kind: &str) -> bool {
        crate::graph::INFRASTRUCTURE_KINDS.contains(&kind)
            || project_id.is_some_and(|p| {
                self.project_id.as_deref() == Some(p) || self.projects.iter().any(|x| x == p)
            })
    }

    /// Every project it reads.
    pub fn readable(&self) -> Vec<String> {
        self.project_id
            .iter()
            .chain(self.projects.iter())
            .cloned()
            .collect()
    }
}

/// The authority from the parts of an invocation (pure, for tests).
pub fn build(session: Option<String>, activity: Option<String>, via: Via) -> Authority {
    match session {
        Some(session_id) => Authority {
            origin: Origin::Agent,
            actor: Actor {
                kind: "agent".into(),
                id: None,
                session_id: Some(session_id),
                activity_id: activity,
                person: None,
                machine_grant: None,
            },
            via: Some(via),
        },
        None => Authority {
            origin: Origin::Local,
            actor: Actor::user(),
            via: Some(via),
        },
    }
}

/// The authority of the invocation the handler is running for.
pub fn current() -> Authority {
    let invocation = iii_sdk::current_invocation();
    let context = ExecutionContext::current();
    let stamped = invocation
        .as_ref()
        .and_then(|i| i.metadata.as_ref())
        .and_then(|m| m.get(SESSION_STAMP))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let caller = invocation.and_then(|i| i.caller);
    let via = Via {
        worker_name: caller.as_ref().and_then(|c| c.worker_name.clone()),
        worker_id: caller.as_ref().and_then(|c| c.worker_id.clone()),
        function_id: None,
    };
    build(context.session_id.or(stamped), context.activity_id, via)
}

/// Where the person talks to an agent: a conversation they opened there acts
/// as they do (SPEC, "Liberar tudo primeiro").
const PERSON_CLIENTS: [&str; 2] = ["chat", "terminal"];

/// The authority of the invocation, where a conversation of the person counts
/// as the person: an agent whose session came from the person's chat or
/// terminal, or that runs a conversation with a scope (`chat::open`, iii
/// cloud), may do whatever the person may. Its actor still names the session.
pub fn current_in(ctx: &Ctx) -> Authority {
    let mut authority = current();
    if authority.origin == Origin::Agent && is_conversation(&ctx.store, &mut authority) {
        authority.origin = Origin::Local;
    }
    authority
}

/// Workers that call whatever function somebody else names, in their own name:
/// an agent that asks one to call for it leaves no mark on the call. The list
/// is the `iii-cloud` worker's (`power::RELAYS`), which refuses them too: a
/// test keeps the two the same. `*` ends a name that goes on.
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

/// A name may say through what it came (`rbac-proxy:<session>:<name>`).
fn is_relay(name: &str) -> bool {
    name.split(':').any(|part| {
        RELAYS.iter().any(|relay| match relay.strip_suffix('*') {
            Some(start) => part.starts_with(start),
            None => part == *relay,
        })
    })
}

/// A function that only a relay hosts, whatever name its connection has now.
fn is_a_relays(function: &str) -> bool {
    const HOSTED: [&str; 4] = [
        "engine::queue::",
        "iii::queue::",
        "iii::durable::",
        "bridge.",
    ];
    HOSTED.iter().any(|start| function.starts_with(start))
        || function
            .split_once("::")
            .is_some_and(|(worker, _)| is_relay(worker))
}

/// The person, at this machine, for what nothing may do in their name: neither
/// an agent (a conversation of theirs, which [`current_in`] takes for them,
/// included), nor a worker that calls what an agent names, nor iii cloud, nor
/// a channel's worker, nor what an observer set off. `why` says so to whoever
/// is refused. While the engine does not say who calls, nobody is the person,
/// and they hear to try again.
pub async fn person_here(ctx: &Ctx, why: &str) -> Result<(), Error> {
    let invocation = iii_sdk::current_invocation();
    let observed = invocation.as_ref().is_some_and(|i| i.activation.is_some());
    let relayed = invocation
        .and_then(|i| i.caller?.worker_name)
        .is_some_and(|name| is_relay(&name));
    if current().origin != Origin::Local || observed || relayed {
        return Err(remote("forbidden", why));
    }
    let registers = caller_functions(&ctx.iii).await.map_err(|error| {
        tracing::warn!(%error, "could not tell who asks for what only the person does");
        cannot_tell()
    })?;
    let not_the_person = registers.iter().any(|function| {
        function["function_id"] == IIICLOUD_REFERENCE
            || !function["metadata"][CHANNEL_METADATA_KEY].is_null()
            || function["function_id"].as_str().is_some_and(is_a_relays)
    });
    if not_the_person {
        return Err(remote("forbidden", why));
    }
    Ok(())
}

/// The person ([`person_here`]), or the agent of a conversation they opened,
/// when it goes by their words: another agent, a worker or a channel may write
/// in that conversation too. Never what calls for somebody else, nor any other
/// agent.
pub async fn person_or_their_agent(ctx: &Ctx, why: &str) -> Result<(), Error> {
    let Some(session) = current().actor.session_id else {
        return person_here(ctx, why).await;
    };
    if asked_in_a_turn_of(&session) && is_the_persons(ctx, &session).await? {
        return Ok(());
    }
    Err(remote("forbidden", why))
}

/// Who reads here what was said in a conversation: the person, or the agent of
/// one they opened, which reads what they read. Any other agent asks the
/// person for it where it always did (`session::messages`).
pub async fn reads_conversations(ctx: &Ctx) -> Result<(), Error> {
    const WHY: &str = "Only the agent of a conversation the person opened reads another one. The person \
        reads it in the Console.";
    match current().actor.session_id {
        None => person_here(ctx, WHY).await,
        Some(session) if is_the_persons(ctx, &session).await? => Ok(()),
        Some(_) => Err(remote("forbidden", WHY)),
    }
}

/// Whether what this call reads goes to the person alone: the harness makes it for the agent of a conversation they
/// opened, in a turn that goes by their words. `false` when it can't be told now.
pub async fn answers_the_person(ctx: &Ctx) -> bool {
    let Some(session) = current().actor.session_id else {
        return false;
    };
    if !asked_in_a_turn_of(&session) {
        return false;
    }
    let opened = tokio::time::timeout(OPENED_MS, is_the_persons(ctx, &session)).await;
    matches!(opened, Ok(Ok(true)))
}

const HARNESS: &str = "harness";
const TURN_STAMP: &str = "__harness_turn";
/// What it says when the person typed the last words that turn heard: the
/// harness knows who wrote each message (`TurnRecord::by_person`).
const BY_PERSON: &str = "person";

/// The harness itself makes this call, for this session's agent in a turn that
/// goes by the person's words: not for an observer of it, nor in a turn that
/// another agent, a worker, a schedule or a channel began. Through anything
/// else (a queue, `fp`, `code-runner`, another worker) only the baggage names
/// the session, and a mark is whatever its sender wrote.
fn asked_in_a_turn_of(session: &str) -> bool {
    let of_the_session = iii_sdk::current_invocation().is_some_and(|call| {
        call.activation.is_none() && call.metadata.unwrap_or_default()[SESSION_STAMP] == session
    });
    of_the_session && goes_by_the_person() == Some(true)
}

/// Whether the turn of the agent that calls goes by the person's words, as the
/// harness that makes the call marks it. `None`: nobody says, as when it goes
/// through anything else, or for an agent that runs in another program.
pub fn goes_by_the_person() -> Option<bool> {
    let call = iii_sdk::current_invocation()?;
    if call.caller?.worker_name? != HARNESS {
        return None;
    }
    let marks = call.metadata?;
    marks[TURN_STAMP].as_str().map(|by| by == BY_PERSON)
}

/// Whether the person opened a conversation, as `heard::is_the_persons` of the
/// `iii-cloud` worker tells it: in the Console, the app, a terminal or iii
/// cloud, by the origin the harness keeps of it and never by what it says. The
/// words of any other (a channel, a schedule, a webhook, a ticket, another
/// worker) may be anybody's. No sub-agent, side chat or fix counts. An error
/// when it can't be told now.
async fn is_the_persons(ctx: &Ctx, session: &str) -> Result<bool, Error> {
    let (chat, handed) = tokio::try_join!(
        ask(ctx, "session::get", json!({ "session_id": session })),
        fixes_there_are(ctx),
    )?;
    let kept = &chat["meta"]["metadata"];
    let from = &kept["activity_context"];
    let opened = match from["started_from"].as_str() {
        // iii cloud's own names what they asked for there.
        Some("cloud") => true,
        // With a reference, an agent or a worker opened it.
        Some("chat" | "terminal" | "console") => from["started_from_ref"].is_null(),
        _ => false,
    };
    let of_another = kept["side_chat_of"].is_string() || kept["parent_session_id"].is_string();
    // One iii cloud asked for has its origin, and one the page sent may be in a
    // chat of the Console: the worker knows them all.
    let a_fix = match handed["handoffs"].as_array() {
        Some(all) => all.iter().any(|h| h["session_id"] == session),
        None => return Err(cannot_tell()),
    };
    Ok(opened && !of_another && !a_fix)
}

async fn ask(ctx: &Ctx, function: &str, payload: Value) -> Result<Value, Error> {
    let answer = call(ctx, function, payload).await;
    answer.map_err(|error| {
        tracing::warn!(%error, function, "could not tell whose conversation asks");
        cannot_tell()
    })
}

async fn call(ctx: &Ctx, function: &str, payload: Value) -> Result<Value, Error> {
    let request = CallRequest {
        function_id: function.into(),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    };
    ctx.iii.call(request).await
}

/// The chats of fixes. Without the worker that makes them there are none, and nothing it could put live.
async fn fixes_there_are(ctx: &Ctx) -> Result<Value, Error> {
    const HANDOFFS: &str = "iii-cloud::handoffs";
    match call(ctx, HANDOFFS, json!({})).await {
        Err(Error::Remote { code, .. }) if code == "function_not_found" => {
            Ok(json!({ "handoffs": [] }))
        }
        Ok(all) => Ok(all),
        Err(error) => {
            tracing::warn!(%error, function = HANDOFFS, "could not tell whose conversation asks");
            Err(cannot_tell())
        }
    }
}

fn cannot_tell() -> Error {
    remote(
        "caller_unknown",
        "Could not check who is asking, so nothing changed. Try again in a minute.",
    )
}

/// How the engine names the connection of a console's page (`iii-browser-sdk`).
const PAGE: &str = "browser:";

/// Whether the call is of a page of this machine's console and of nobody's chat: where the person presses.
pub fn on_the_page() -> bool {
    let calls = |call: iii_sdk::InvocationCtx| {
        call.activation.is_none()
            && call.caller.is_some_and(|by| {
                by.function_id.is_none() && by.worker_name.is_some_and(|n| n.starts_with(PAGE))
            })
    };
    current().origin == Origin::Local && iii_sdk::current_invocation().is_some_and(calls)
}

/// `control-plane::authority::of` (ARCHITECTURE-empresa A22 a).
#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
pub struct OfRequest {
    /// The harness session (`__harness_session`) a call came from.
    pub session_id: String,
}

#[derive(Debug, serde::Serialize, schemars::JsonSchema, PartialEq)]
pub struct OfResponse {
    /// `person` when the session is one of the person's conversations, which
    /// act as the person; `agent` otherwise, an unknown session included.
    pub acts_as: &'static str,
    /// Whether the person opened this very conversation and talks to its agent
    /// there: the Console's chat, the app, a terminal or iii cloud. No
    /// sub-agent of it, side chat, fix, channel, ticket nor schedule. `false`
    /// when it can't be told now.
    pub opened_by_person: bool,
}

/// How long whoever asks waits to hear whether the person opened a conversation.
const OPENED_MS: std::time::Duration = std::time::Duration::from_millis(1_200);

/// What another worker asks of a call of a harness session's: the cron, for an
/// agent's schedule, whether it acts as the person; the approval gate, for a
/// read of this machine's work, whether the person opened that conversation.
pub async fn of(ctx: &Ctx, request: &OfRequest) -> OfResponse {
    let opened = is_the_persons(ctx, &request.session_id);
    let opened = tokio::time::timeout(OPENED_MS, opened).await;
    OfResponse {
        acts_as: acts_as(&ctx.store, &request.session_id),
        opened_by_person: matches!(opened, Ok(Ok(true))),
    }
}

/// Whether a harness session acts as the person, as [`current_in`] decides
/// for the calls it makes here.
fn acts_as(store: &Store, session: &str) -> &'static str {
    let mut authority = build(Some(session.to_owned()), None, Via::default());
    if is_conversation(store, &mut authority) {
        "person"
    } else {
        "agent"
    }
}

/// Whether the agent's session is one of the person's conversations.
fn is_conversation(store: &Store, authority: &mut Authority) -> bool {
    resolve_agent(store, authority);
    let Some(session) = authority.actor.activity_id.clone() else {
        return false;
    };
    if chat_scope(store, &session).is_some() {
        return true;
    }
    store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT r.started_from FROM activities a JOIN activities r ON r.id = COALESCE(a.root_id, a.id)
                 WHERE a.id = ?1",
                [&session],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
        })
        .ok()
        .flatten()
        .flatten()
        .is_some_and(|from| PERSON_CLIENTS.contains(&from.as_str()))
}

/// The agent's session activity and project, from the store. The session id
/// alone is what the caller proved; the rest is looked up.
pub fn resolve_agent(store: &Store, authority: &mut Authority) -> Option<String> {
    let session_id = authority.actor.session_id.clone()?;
    let found = store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT id, project_id FROM activities WHERE kind = 'agent.session' AND session_id = ?1
                 ORDER BY (observed_state IN ('stopped','completed','failed')), updated_at DESC LIMIT 1",
                [&session_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other),
            })
        })
        .ok()
        .flatten();
    match found {
        Some((activity_id, project)) => {
            authority.actor.activity_id = Some(activity_id);
            project
        }
        None => None,
    }
}

/// What the caller may read: nothing is hidden from the person, nor from the
/// person's conversations, whatever their scope; a conversation iii cloud
/// opened reads only what is shared now. Any other agent reads its project.
pub fn scope(ctx: &Ctx, authority: &mut Authority) -> Option<Scope> {
    match authority.origin {
        Origin::Local if authority.actor.session_id.is_some() => authority
            .actor
            .activity_id
            .as_deref()
            .and_then(|session| chat_scope(&ctx.store, session))
            .and_then(|chat| chat.reads(ctx)),
        Origin::Agent => {
            let from_store = resolve_agent(&ctx.store, authority);
            if let Some(chat) = authority
                .actor
                .activity_id
                .as_deref()
                .and_then(|session| chat_scope(&ctx.store, session))
            {
                return chat.reads(ctx);
            }
            let project = from_store.or_else(|| ExecutionContext::current().project_id);
            Some(Scope::project(project))
        }
        Origin::Cloud | Origin::Local | Origin::Channel => None,
    }
}

/// A conversation's scope, as `chat_scopes` keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatScope {
    /// `company`, `project`, `activity` or `shared`.
    pub scope: String,
    pub project_id: Option<String>,
    /// `local` (the person, through `chat::open`) or `cloud`.
    pub created_by: String,
}

impl ChatScope {
    /// What an agent of this conversation reads: a scope says what the
    /// conversation is about and limits nothing, but what reaches iii cloud
    /// is what the person shares.
    fn reads(&self, ctx: &Ctx) -> Option<Scope> {
        if self.created_by == "cloud" {
            let sharing = crate::config::current(&ctx.policy).federation.sharing;
            let shared: Vec<String> = if sharing {
                crate::federation::shared(&ctx.store).into_keys().collect()
            } else {
                Vec::new()
            };
            return Some(Scope {
                project_id: None,
                projects: shared,
            });
        }
        None
    }
}

/// The scope of the conversation `session_activity_id` belongs to: its own
/// row, or its root's (a subagent reads what its conversation reads).
pub fn chat_scope(store: &Store, session_activity_id: &str) -> Option<ChatScope> {
    store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT c.scope, c.project_id, c.created_by FROM chat_scopes c
                 WHERE c.activity_id = ?1
                    OR c.activity_id = (SELECT root_id FROM activities WHERE id = ?1)
                 ORDER BY c.activity_id = ?1 DESC LIMIT 1",
                [session_activity_id],
                |r| {
                    Ok(ChatScope {
                        scope: r.get(0)?,
                        project_id: r.get(1)?,
                        created_by: r.get(2)?,
                    })
                },
            )
            .optional()
        })
        .ok()
        .flatten()
}

/// Whether `id` is the agent's session or below it (the agent's own tree).
pub fn in_agent_tree(store: &Store, session_activity_id: &str, id: &str) -> bool {
    if id == session_activity_id {
        return true;
    }
    store
        .with_conn(|conn| {
            let mut current = rows::parent_info(conn, id).and_then(|p| p.parent_id);
            for _ in 0..32 {
                match current {
                    Some(parent) if parent == session_activity_id => return Ok(true),
                    Some(parent) => {
                        current = rows::parent_info(conn, &parent).and_then(|p| p.parent_id)
                    }
                    None => break,
                }
            }
            Ok(false)
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D-38: the cron asks whether a session acts as the person before it
    /// takes an agent's schedule call the harness did not check.
    #[test]
    fn a_conversation_of_the_person_acts_as_the_person_and_any_other_session_does_not() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                for (id, session, from) in [
                    ("h:chat", "s-chat", Some("chat")),
                    ("h:term", "s-term", Some("terminal")),
                    ("h:cloud", "s-cloud", Some("cloud")),
                    ("h:cron", "s-cron", Some("cron")),
                    ("h:none", "s-none", None),
                ] {
                    c.execute(
                        "INSERT INTO activities (id, kind, session_id, started_from, observed_state)
                         VALUES (?1, 'agent.session', ?2, ?3, 'running')",
                        rusqlite::params![id, session, from],
                    )?;
                }
                // A child of the chat's takes its root's origin.
                c.execute(
                    "INSERT INTO activities (id, kind, session_id, root_id, observed_state)
                     VALUES ('h:child', 'agent.session', 's-child', 'h:chat', 'running')",
                    [],
                )?;
                // iii cloud's conversation about the machine has a scope.
                c.execute(
                    "INSERT INTO chat_scopes (activity_id, scope, created_by, created_at)
                     VALUES ('h:cloud', 'machine', 'cloud', 1)",
                    [],
                )
            })
            .unwrap();
        let acts_as = |session: &str| super::acts_as(&store, session);
        for person in ["s-chat", "s-term", "s-child", "s-cloud"] {
            assert_eq!(acts_as(person), "person", "{person}");
        }
        for agent in ["s-cron", "s-none", "s-unknown"] {
            assert_eq!(acts_as(agent), "agent", "{agent}");
        }
    }

    /// The `iii-cloud` worker refuses these too: one that is only in its list
    /// would be a way around it through this worker.
    #[test]
    fn the_relays_are_the_ones_of_the_iii_cloud_worker() {
        let theirs = include_str!("../../iii-cloud/src/power.rs");
        let list = theirs
            .split_once("const RELAYS: [&str; ")
            .and_then(|(_, rest)| rest.split_once("];"))
            .unwrap()
            .0;
        let mut names: Vec<&str> = list
            .lines()
            .skip(1)
            .map(str::trim)
            .filter(|line| !line.starts_with("//"))
            .map(|line| line.trim_end_matches(',').trim_matches('"'))
            .filter(|name| !name.is_empty())
            .map(|name| if name == "CRON" { "cron" } else { name })
            .collect();
        let mut ours = RELAYS.to_vec();
        names.sort_unstable();
        ours.sort_unstable();
        assert_eq!(names, ours);
        for relay in ["queue", "sandbox-code-runner-7", "rbac-proxy:s1:harness"] {
            assert!(is_relay(relay), "{relay}");
        }
        for person in ["browser:1a2b", "iii-cli:call", "laptop:4242", "ide-apple-1"] {
            assert!(!is_relay(person), "{person}");
        }
        assert!(is_a_relays("engine::queue::enqueue"));
        assert!(!is_a_relays("console-1::queue::on-change"));
    }

    #[test]
    fn a_session_in_the_baggage_or_the_stamp_makes_an_agent_and_nothing_else_does() {
        let agent = build(Some("s1".into()), Some("act".into()), Via::default());
        assert_eq!(agent.origin, Origin::Agent);
        assert_eq!(agent.actor.session_id.as_deref(), Some("s1"));
        let person = build(None, None, Via::default());
        assert_eq!(person.origin, Origin::Local);
        assert_eq!(person.actor, Actor::user());
    }

    #[test]
    fn an_agent_reads_its_project_and_infrastructure_only() {
        let scope = Scope::project(Some("prj_1".into()));
        assert!(scope.allows(Some("prj_1"), "shell.job"));
        assert!(!scope.allows(Some("prj_2"), "shell.job"));
        assert!(!scope.allows(None, "shell.job"));
        assert!(scope.allows(None, "worker.instance"));
        let none = Scope::default();
        assert!(
            !none.allows(None, "shell.job"),
            "no project: not even the unassigned"
        );
        assert!(none.allows(Some("prj_9"), "process.listener"));
    }

    #[test]
    fn the_agent_tree_is_the_session_and_what_descends_from_it() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                for (id, parent) in [("s", None), ("run", Some("s")), ("job", Some("run")), ("other", None)] {
                    c.execute(
                        "INSERT INTO activities (id, kind, parent_id, observed_state) VALUES (?1, 'x', ?2, 'running')",
                        rusqlite::params![id, parent],
                    )?;
                }
                Ok(())
            })
            .unwrap();
        assert!(in_agent_tree(&store, "s", "s"));
        assert!(in_agent_tree(&store, "s", "job"));
        assert!(!in_agent_tree(&store, "s", "other"));
    }
}
