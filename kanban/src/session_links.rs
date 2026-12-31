//! Which agent session made a change, and the ticket ↔ session links that follow from it.
//!
//! The harness runs every turn step inside W3C baggage carrying `iii.session.id` and `iii.message.id` (the turn
//! id) — `harness/src/functions/turn.rs` — and the engine forwards a caller's baggage to the function it calls.
//! So a kanban function called by an agent can read, from its own invocation, exactly which session called it:
//! no naming convention, no harness hook. An agent that runs outside iii calls with the `iii` command, as Claude
//! Code and Codex do: nothing of its turn comes with the call, so it says its conversation in the payload
//! ([`SAYS`]). A call with neither (a person in the console, cron, a workflow) has no session, and records none.
//!
//! [`board::record`](crate::board::record) stamps the caller on each activity entry it writes. A ticket's links
//! are then derived from its activity: one row per session that changed it, with when and how often.

use std::future::Future;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::store::{Board, Ticket};

/// The baggage key the harness stamps with the session of the running turn.
pub const SESSION_KEY: &str = "iii.session.id";
/// The baggage key the harness stamps with the turn id.
pub const TURN_KEY: &str = "iii.message.id";

/// What the harness writes in the metadata of a call it makes for an agent, and agents cannot.
const STAMP: &str = "__harness_session";
/// What an agent outside iii says, in the payload.
pub const SAYS: &str = "session_id";
/// In a function's metadata: the field of its payload that is the caller's own conversation, and nobody else's. What
/// runs an agent outside iii fills it for the agent (crates/native-ui/README.md, "Whose conversation").
pub const FIELD: &str = "caller_session_field";
/// Characters in a conversation's id.
const MAX_SESSION_CHARS: usize = 200;

tokio::task_local! {
    static SAID: Option<Caller>;
}

/// The agent session (and turn) a call came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    pub session_id: String,
    pub turn_id: Option<String>,
    /// The harness told it. What the call says in its payload is the caller's word, which any agent can write, also
    /// when what runs the agent filled it in (`III_CALL_DEFAULTS`).
    pub known: bool,
}

/// The agent session behind the call this task is handling: the one of the turn that made it, else the one the
/// call says is its own.
pub fn caller() -> Option<Caller> {
    known().or_else(|| SAID.try_with(Clone::clone).ok().flatten())
}

/// The session as the harness tells it, which an agent cannot change.
fn known() -> Option<Caller> {
    let call = iii_sdk::current_invocation()?;
    told(call.baggage.as_deref(), call.metadata)
}

fn told(baggage: Option<&str>, metadata: Option<serde_json::Value>) -> Option<Caller> {
    baggage.and_then(parse_baggage).or_else(|| {
        let session_id = metadata?[STAMP].as_str()?.to_string();
        Some(Caller {
            session_id,
            turn_id: None,
            known: true,
        })
    })
}

/// Serve a call that says `session_id`: [`caller`] is that session in all of `work`. What the harness tells wins
/// over what is said.
pub async fn serve<T>(
    session_id: Option<&str>,
    work: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    serve_for(session_id, false, work).await
}

/// [`serve`] for a call of another machine, which may know the session where only its id arrives here.
pub async fn serve_for<T>(
    session_id: Option<&str>,
    is_known: bool,
    work: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    let said = match known() {
        Some(_) => None,
        // One that says nothing keeps what the call around it said.
        None => parse_said(session_id, is_known)
            .map_err(|message| Error::Remote {
                code: "invalid_request".to_string(),
                message,
                stacktrace: None,
            })?
            .or_else(caller),
    };
    SAID.scope(said, work).await
}

fn parse_said(session_id: Option<&str>, is_known: bool) -> Result<Option<Caller>, String> {
    let Some(said) = session_id.map(str::trim).filter(|said| !said.is_empty()) else {
        return Ok(None);
    };
    // `$III_SESSION_ID` in single quotes is a name, not the id.
    if said.chars().count() > MAX_SESSION_CHARS
        || said.contains(char::is_whitespace)
        || said.contains('$')
    {
        return Err(format!(
            "{SAYS} is no conversation's id: write out what `printenv III_SESSION_ID` prints, or leave it out"
        ));
    }
    Ok(Some(Caller {
        session_id: said.to_string(),
        turn_id: None,
        known: is_known,
    }))
}

/// What a function an agent may call takes: its own input, and the conversation of an agent outside iii.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(rename = "{I}")]
pub struct Said<I> {
    #[serde(flatten)]
    pub asked: I,
    /// This conversation's iii session id, only if you run outside iii (Claude Code, Codex): what `printenv III_SESSION_ID` prints, written out. By it a person sees which conversation works on what.
    #[serde(default)]
    pub session_id: Option<String>,
}

/// Whether an agent's turn is behind this call, through another worker too: the baggage goes along from call to
/// call, and the harness marks the calls it makes itself. A command that an agent runs in a shell has neither.
pub fn by_agent() -> bool {
    known().is_some()
}

/// `iii.session.id` / `iii.message.id` from a W3C baggage header
/// (`key=value;prop=x,key2=value2`, values percent-encoded). An empty or missing session id is no caller.
pub fn parse_baggage(header: &str) -> Option<Caller> {
    let mut session = None;
    let mut turn = None;
    for member in header.split(',') {
        let entry = member.split(';').next().unwrap_or_default();
        let Some((key, value)) = entry.split_once('=') else {
            continue;
        };
        let value = percent_decode(value.trim());
        if value.is_empty() {
            continue;
        }
        match key.trim() {
            SESSION_KEY => session = Some(value),
            TURN_KEY => turn = Some(value),
            _ => {}
        }
    }
    session.map(|session_id| Caller {
        session_id,
        turn_id: turn,
        known: true,
    })
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(hi * 16 + lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// One agent session that changed one ticket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionLink {
    pub ticket_id: String,
    pub ticket_key: String,
    pub session_id: String,
    /// The first and the latest change this session made to the ticket (RFC 3339).
    pub first_at: String,
    pub last_at: String,
    /// How many activity entries (field changes, moves, comments…) the session wrote on the ticket.
    pub writes: u64,
    /// The kind of its latest entry: `ticket.created`, `ticket.updated`, `ticket.moved`, `comment.created`, …
    pub last_action: String,
    /// The actor it wrote as (an agent profile id).
    pub actor: String,
    /// The turn of its latest entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
}

/// The sessions that changed `ticket`, in the order they first touched it.
pub fn ticket_links(ticket: &Ticket) -> Vec<SessionLink> {
    let mut links: Vec<SessionLink> = Vec::new();
    for entry in &ticket.activity {
        let Some(session_id) = entry.session_id.as_deref() else {
            continue;
        };
        if let Some(link) = links.iter_mut().find(|link| link.session_id == session_id) {
            link.writes += 1;
            link.last_at = entry.at.clone();
            link.last_action = entry.kind.clone();
            link.actor = entry.actor.clone();
            link.turn_id = entry.turn_id.clone();
        } else {
            links.push(SessionLink {
                ticket_id: ticket.id.clone(),
                ticket_key: ticket.key.clone(),
                session_id: session_id.to_string(),
                first_at: entry.at.clone(),
                last_at: entry.at.clone(),
                writes: 1,
                last_action: entry.kind.clone(),
                actor: entry.actor.clone(),
                turn_id: entry.turn_id.clone(),
            });
        }
    }
    links
}

/// Which tickets to read links for. Everything empty: every live ticket on the board.
#[derive(Debug, Default, Clone)]
pub struct LinksFilter {
    /// One project's tickets (`Some("")`: the tickets in no project).
    pub project_id: Option<String>,
    /// One ticket, by uuid (already resolved).
    pub ticket_id: Option<String>,
    /// One session's tickets.
    pub session_id: Option<String>,
    /// Several sessions' tickets, together with `session_id` when both are set. `Some(empty)` matches nothing.
    pub session_ids: Option<Vec<String>>,
}

impl LinksFilter {
    /// The sessions a request names: a blank `session_id` is none; `session_ids`
    /// keeps its entries trimmed, blank ones dropped (a list of blanks only matches
    /// nothing, as an empty one does).
    pub fn with_sessions(
        mut self,
        session_id: Option<String>,
        session_ids: Option<Vec<String>>,
    ) -> Self {
        self.session_id = session_id.filter(|id| !id.trim().is_empty());
        self.session_ids = session_ids.map(|ids| {
            ids.into_iter()
                .map(|id| id.trim().to_string())
                .filter(|id| !id.is_empty())
                .collect()
        });
        self
    }
}

pub fn links(board: &Board, filter: &LinksFilter) -> Vec<SessionLink> {
    board
        .tickets
        .values()
        .filter(|ticket| ticket.deleted_at.is_none())
        .filter(|ticket| filter.ticket_id.as_deref().is_none_or(|id| ticket.id == id))
        .filter(|ticket| match filter.project_id.as_deref() {
            None => true,
            Some("") => ticket.project_id.is_none(),
            Some(project) => ticket.project_id.as_deref() == Some(project),
        })
        .flat_map(ticket_links)
        .filter(|link| {
            if filter.session_id.is_none() && filter.session_ids.is_none() {
                return true;
            }
            filter.session_id.as_deref() == Some(link.session_id.as_str())
                || filter
                    .session_ids
                    .as_deref()
                    .is_some_and(|ids| ids.contains(&link.session_id))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agents_turn_is_known_by_its_baggage_or_the_harness_mark() {
        let session = |baggage: Option<&str>, metadata: Option<serde_json::Value>| {
            told(baggage, metadata).map(|caller| caller.session_id)
        };
        let mark = serde_json::json!({ "__harness_session": "s-1" });
        assert_eq!(
            session(Some("a=b,iii.session.id=s-1"), None).as_deref(),
            Some("s-1")
        );
        assert_eq!(session(None, Some(mark)).as_deref(), Some("s-1"));
        assert_eq!(session(None, None), None);
        let other = serde_json::json!({ "other": 1 });
        assert_eq!(
            session(Some("iii.session.id=,x=iii.session.id"), Some(other)),
            None
        );
    }

    #[tokio::test]
    async fn what_the_call_says_is_not_what_the_harness_knows() {
        let caller = async || Ok::<_, Error>(caller());
        let said = serve(Some("s-1"), caller()).await.unwrap().unwrap();
        assert_eq!((said.session_id.as_str(), said.known), ("s-1", false));
        // Another machine's harness told that machine.
        let there = serve_for(Some("s-1"), true, caller()).await.unwrap();
        assert!(there.unwrap().known);
        let mark = serde_json::json!({ "__harness_session": "s-1" });
        assert!(told(None, Some(mark)).unwrap().known);
    }

    #[test]
    fn reads_the_session_and_turn_from_w3c_baggage() {
        let caller = parse_baggage(
            "iii.session.id=kan12-backend,iii.message.id=t_1;prop=x,iii.tag.kind=harness.turn",
        );
        assert_eq!(
            caller,
            Some(Caller {
                session_id: "kan12-backend".into(),
                turn_id: Some("t_1".into()),
                known: true,
            })
        );
    }

    #[test]
    fn decodes_percent_encoded_values_and_ignores_other_members() {
        let caller =
            parse_baggage(" iii.tag.message=Fix%20it , iii.session.id = console-7f3a%2Ddeepwork ");
        assert_eq!(
            caller.map(|c| c.session_id),
            Some("console-7f3a-deepwork".into())
        );
    }

    fn invocation(
        baggage: Option<&str>,
        metadata: Option<serde_json::Value>,
    ) -> iii_sdk::InvocationCtx {
        iii_sdk::InvocationCtx {
            function_id: "kanban::ticket::plan".into(),
            invocation_id: "inv-1".into(),
            caller: None,
            activation: None,
            observe_depth: 0,
            metadata,
            traceparent: None,
            baggage: baggage.map(String::from),
        }
    }

    /// Who the work of a call that says `said` is of.
    async fn heard(said: Option<&str>) -> Result<Option<String>, Error> {
        serve(said, async { Ok(caller().map(|caller| caller.session_id)) }).await
    }

    #[tokio::test]
    async fn an_agent_outside_iii_says_its_conversation_and_the_harness_knows_better() {
        let is = |session: &str| Some(session.to_string());
        assert_eq!(heard(Some(" s-3 ")).await.unwrap(), is("s-3"));
        for nothing in [None, Some(""), Some("  ")] {
            assert_eq!(heard(nothing).await.unwrap(), None);
        }
        assert_eq!(caller(), None, "nothing is left of a call that ended");
        let long = "x".repeat(MAX_SESSION_CHARS + 1);
        for wrong in ["two words", "$III_SESSION_ID", long.as_str()] {
            let error = heard(Some(wrong)).await.unwrap_err();
            let Error::Remote { code, message, .. } = error else {
                panic!("{error:?}");
            };
            assert_eq!(code, "invalid_request");
            assert!(message.contains("printenv III_SESSION_ID"), "{message}");
        }

        // A turn of iii's own: what the call says of itself is not even read.
        let stamp = serde_json::json!({ "__harness_session": "s-2" });
        let turn = "iii.session.id=s-1,iii.message.id=t-1";
        for (baggage, metadata, session) in [
            (Some(turn), None, "s-1"),
            (Some(turn), Some(stamp.clone()), "s-1"),
            (Some("iii.tag.kind=x"), Some(stamp), "s-2"),
        ] {
            for said in [None, Some("s-3"), Some("two words")] {
                let call = invocation(baggage, metadata.clone());
                assert_eq!(
                    iii_sdk::scope(call, heard(said)).await.unwrap(),
                    is(session)
                );
            }
        }
    }

    #[test]
    fn no_session_member_is_no_caller() {
        assert_eq!(
            parse_baggage("iii.message.id=t_1,iii.tag.hidden=state"),
            None
        );
        assert_eq!(parse_baggage("iii.session.id="), None);
        assert_eq!(parse_baggage(""), None);
    }
}
