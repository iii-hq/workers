//! Nobody stops several things, nor deletes one, from a conversation before the person saw which (D-75,
//! D-189). The skill says so to the agent, and [`crate::commands::execute`] holds it: a list the person
//! said nothing after is answered with [`SHOW_FIRST`] and the names, ready to be said, and nothing runs. A
//! list is asked about once: the word the person gave goes for a new preview of the same list too. Another
//! agent or a worker may write in the conversation as well: what it writes answers nothing.
//!
//! What the person presses in the Console or in iii cloud shows its list by itself, and who calls with no
//! conversation (an MCP client, the CLI) has nobody to ask here: neither comes through this.

use iii_activity::{Authority, Origin, TranscriptRequest};
use iii_sdk::Error;
use iii_sdk::protocol::CallRequest;
use rusqlite::params;
use serde_json::{Value, json};

use crate::commands::{Info, Plan, effect_of};
use crate::ctx::Ctx;
use crate::store::StoreError;

pub const SHOW_FIRST: &str = "SHOW_FIRST";

const PAGE: u32 = 50;
/// How far back the person's last word is looked for.
const PAGES: usize = 20;

/// The answer that holds `plan`, when the person has not seen what it ends. `None`: it may run.
pub async fn holds(ctx: &Ctx, by: &Authority, plan: &Plan) -> Result<Option<Value>, Error> {
    let conversation = match (&by.actor.session_id, &by.actor.activity_id) {
        (Some(_), Some(id)) if by.origin == Origin::Local => id,
        _ => return Ok(None),
    };
    if !ends_several(plan) {
        return Ok(None);
    }
    let failed = |message: &str| Error::Remote {
        code: "unavailable".into(),
        message: message.into(),
        stacktrace: None,
    };
    let known = first_shown(ctx, conversation, &plan.plan_hash);
    let (root, since) = known.map_err(|_| failed("The store did not answer. Try again."))?;
    let answered = match said_after(ctx, &root, since).await {
        Ok(true) => the_person_said(ctx, &root, since).await,
        other => other,
    };
    match answered {
        Ok(true) => Ok(None),
        Ok(false) => Ok(Some(
            json!({ "status": SHOW_FIRST, "message": words(plan, root != *conversation) }),
        )),
        Err(()) => Err(failed(
            "Could not read the conversation to see what the person answered, so nothing ran. Try again.",
        )),
    }
}

/// Whether it ends more than one thing, or deletes any.
fn ends_several(plan: &Plan) -> bool {
    matches!(plan.action.as_str(), "stop" | "pause" | "close")
        && (plan.will_apply.len() + plan.stops_with.len() > 1
            || plan.will_apply.iter().any(|i| deletes(plan, i)))
}

fn deletes(plan: &Plan, item: &Info) -> bool {
    effect_of(&plan.action, item) == Some("deleted")
}

/// The conversation the person writes in (the one an agent inside it belongs to), and when the list of
/// `plan_hash` was first there.
fn first_shown(ctx: &Ctx, activity: &str, plan_hash: &str) -> Result<(String, i64), StoreError> {
    ctx.store.with_conn(|conn| {
        let root: String = conn.query_row(
            "SELECT COALESCE(MAX(root_id), ?1) FROM activities WHERE id = ?1",
            [activity],
            |r| r.get(0),
        )?;
        let since = conn.query_row(
            "SELECT COALESCE(MIN(created_at), 0) FROM previews
             WHERE plan_hash = ?1 AND json_extract(requester, '$.actor.activity_id') IN
                   (SELECT id FROM activities WHERE id = ?2 OR root_id = ?2)",
            params![plan_hash, root],
            |r| r.get(0),
        )?;
        Ok((root, since))
    })
}

/// Whether the person wrote in `conversation` after `since`: a message, or the answer to a question of the
/// agent's. A conversation nobody can read goes on as it always did.
async fn said_after(ctx: &Ctx, conversation: &str, since: i64) -> Result<bool, ()> {
    let mut before = None;
    for _ in 0..PAGES {
        let request = TranscriptRequest {
            newest: true,
            before: before.take(),
            limit: Some(PAGE),
            ..Default::default()
        };
        let Some(page) = crate::started::transcript(ctx, conversation, request).await? else {
            return Ok(true);
        };
        let mut all = page.messages.iter();
        if all.any(|m| m.role == "person" && m.at > since) {
            return Ok(true);
        }
        match page.earlier {
            // An older provider only reads from the beginning: nobody knows what was said last.
            None => return Ok(true),
            Some(Some(cursor)) if page.messages.first().is_some_and(|m| m.at > since) => {
                before = Some(cursor);
            }
            Some(_) => return Ok(false),
        }
    }
    Ok(false)
}

/// Whether what was written after the list is the person's: the harness marks whose words the turn that calls
/// goes by. In one that somebody else's opened, the person may still have answered a card of the agent's. With
/// no mark nobody can tell, and it goes on as it always did.
async fn the_person_said(ctx: &Ctx, conversation: &str, since: i64) -> Result<bool, ()> {
    if crate::authority::goes_by_the_person() != Some(false) {
        return Ok(true);
    }
    let session: Option<String> = ctx
        .store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT external_id FROM activities WHERE id = ?1",
                [conversation],
                |r| r.get(0),
            )
        })
        .map_err(|_| ())?;
    let asked = CallRequest {
        function_id: "harness::ask::list".into(),
        payload: json!({ "session_id": session, "state": "answered", "limit": 200 }),
        action: None,
        timeout_ms: Some(5_000),
    };
    let listed = ctx.iii.call(asked).await.map_err(|_| ())?;
    let mut cards = listed["entries"].as_array().into_iter().flatten();
    Ok(cards.any(|card| {
        card["by_person"] == true && card["settled_at"].as_i64().is_some_and(|at| at > since)
    }))
}

/// The list as the agent says it, with what never comes back apart. A sub-agent (`inside`) has nobody to say
/// it to: the person answers the agent that started it.
fn words(plan: &Plan, inside: bool) -> String {
    let (gone, ends): (Vec<&Info>, Vec<&Info>) =
        plan.will_apply.iter().partition(|i| deletes(plan, i));
    let names = |items: &[&Info]| {
        let lines = items.iter().map(|i| format!("\n- {}", i.called()));
        lines.collect::<String>()
    };
    let with = plan.stops_with.iter();
    let with: String = with
        .map(|(item, (_, above))| format!("\n- {}, with {above}", item.called()))
        .collect();
    let mut out = String::from(
        "Nothing ran yet: the person has not seen this list. Say every name to them, with what is \
         deleted apart, and ask if that is what they want. After they answer, execute this preview; if it \
         expired, make a new one and execute that one without asking again.",
    );
    if inside {
        out.push_str(
            " You are a sub-agent, and the person answers the agent that started you: end with this list, for \
             that agent to ask them and then do it itself.",
        );
    }
    if !ends.is_empty() || !with.is_empty() {
        let verb = match plan.action.as_str() {
            "pause" => "Paused",
            "close" => "Closed",
            _ => "Stopped",
        };
        out.push_str(&format!("\n\n{verb}:{}{with}", names(&ends)));
    }
    if !gone.is_empty() {
        let back = match gone.len() {
            1 => "it doesn't",
            _ => "they don't",
        };
        out.push_str(&format!("\n\nDeleted, {back} come back:{}", names(&gone)));
    }
    out
}
