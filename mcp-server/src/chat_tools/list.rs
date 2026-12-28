//! `iii_project_list` and `iii_chat_list`.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::time::Instant;

use super::chat::Records;
use super::may::asked;
use super::{Access, Answer, Env, May, ask, within};
use crate::bus::Bus;

const PROJECTS_FN: &str = "harness::projects::list";
const LIST_FN: &str = "session::list";
pub const MAX_LIMIT: u64 = 50;
/// How long a page's lookups of parents may take together.
const LOOKUPS: Duration = Duration::from_secs(10);
/// Pages of `session-manager` read for one of ours.
const MAX_ROUNDS: usize = 10;

pub async fn projects<B: Bus>(bus: &B) -> Result<Value, String> {
    // Without a version the harness answers its old list of saved folders.
    let answer = ask(bus, "harness", PROJECTS_FN, json!({ "version": 2 })).await?;
    let rows = answer["projects"].as_array().cloned().unwrap_or_default();
    let projects: Vec<Value> = rows
        .iter()
        .map(|project| {
            // A folder's name says which project it is; where it lies on the
            // disk is nobody's business here.
            let folders: Vec<&str> = project["folders"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(|path| path.rsplit(['/', '\\']).find(|name| !name.is_empty()))
                .collect();
            json!({ "project_id": project["id"], "name": project["name"], "folders": folders })
        })
        .collect();
    Ok(json!({ "projects": projects }))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Idle,
    Working,
    Done,
    Error,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListArgs {
    project_id: Option<String>,
    status: Option<Status>,
    #[serde(default)]
    include_sub_agents: bool,
    #[serde(default)]
    include_archived: bool,
    limit: Option<u64>,
    cursor: Option<String>,
}

pub async fn chats<B: Bus, M: May>(env: &Env<'_, B, M>, args: ListArgs) -> Result<Value, String> {
    let bus = env.bus;
    let limit = within("limit", args.limit, 20, 1, MAX_LIMIT)? as usize;
    let mut query = json!({
        "kinds": ["user"],
        "side_chats": false,
        "roots": !args.include_sub_agents,
        "archived": if args.include_archived { "any" } else { "exclude" },
    });
    if let Some(project_id) = args.project_id {
        query["metadata"] = json!({ "project_id": project_id });
    }
    if let Some(status) = args.status {
        query["status"] = json!(match status {
            Status::Idle => "idle",
            Status::Working => "working",
            Status::Done => "done",
            Status::Error => "error",
        });
    }
    let mut place = match args.cursor {
        Some(word) => Some(
            env.pages
                .place(&word)
                .ok_or("this cursor is not known any more: list again from the start")?,
        ),
        None => None,
    };
    let mut records = Records::new(bus);
    let mut chats = Vec::new();
    let mut complete = true;
    let mut until = Instant::now() + LOOKUPS;
    // Goes on until the page is full: how much of it is missing would tell how
    // much is not shown.
    for _ in 0..MAX_ROUNDS {
        query["limit"] = json!(limit - chats.len());
        if let Some(place) = &place {
            query["cursor"] = json!(place);
        }
        let answer = match ask(bus, "session-manager", LIST_FN, query.clone()).await {
            Ok(answer) => answer,
            Err(e) if chats.is_empty() => return Err(e),
            Err(_) => {
                complete = false;
                break;
            }
        };
        for session in answer["sessions"].as_array().into_iter().flatten() {
            match tokio::time::timeout_at(until, shown(env.may, &mut records, session)).await {
                Ok(Ok(Some(row))) => chats.push(row),
                Ok(Ok(None)) => {}
                Ok(Err(_)) | Err(_) => {
                    complete = false;
                    // One that fails is most likely not the last: the rows
                    // that need no lookup are still shown, the others not
                    // asked for.
                    until = Instant::now();
                }
            }
        }
        place = answer["next_cursor"].as_str().map(str::to_string);
        if place.is_none() || chats.len() >= limit || !complete || Instant::now() >= until {
            break;
        }
    }
    if complete
        && let Some(after) = place.clone()
        && ends(env, &mut records, query, after, until).await
    {
        place = None;
    }
    let mut out = json!({ "chats": chats });
    if !complete {
        // Not how many: some may be ones the caller is not to know of.
        out["note"] = json!("this list may be incomplete: list again");
    }
    if let Some(place) = place {
        out["next_cursor"] = json!(env.pages.keep(&place));
    }
    Ok(out)
}

/// Whether nothing the caller may see comes after a page: a cursor that leads
/// nowhere would tell that something is there. Not when it can't be said.
async fn ends<B: Bus, M: May>(
    env: &Env<'_, B, M>,
    records: &mut Records<'_, B>,
    mut query: Value,
    mut place: String,
    until: Instant,
) -> bool {
    // Mostly the next one is shown.
    let limits = std::iter::once(1).chain(std::iter::repeat(MAX_LIMIT));
    for limit in limits.take(MAX_ROUNDS) {
        query["limit"] = json!(limit);
        query["cursor"] = json!(place);
        let Ok(answer) = ask(env.bus, "session-manager", LIST_FN, query.clone()).await else {
            return false;
        };
        for session in answer["sessions"].as_array().into_iter().flatten() {
            let row = shown(env.may, records, session);
            match tokio::time::timeout_at(until, row).await {
                Ok(Ok(None)) => {}
                _ => return false,
            }
        }
        match answer["next_cursor"].as_str() {
            Some(next) => place = next.to_string(),
            None => return true,
        }
        if Instant::now() >= until {
            return false;
        }
    }
    false
}

/// A session's row, `None` for one that is not to be seen.
async fn shown<B: Bus, M: May>(
    may: &M,
    records: &mut Records<'_, B>,
    session: &Value,
) -> Result<Option<Value>, String> {
    // A side chat's sub-agents are not marked as such themselves.
    if records.above(session).await?.is_none() {
        return Ok(None);
    }
    let id = session["session_id"].as_str().unwrap_or_default();
    if asked(may, id, Access::List).await != Answer::Yes {
        return Ok(None);
    }
    let mut row = row(session);
    if let Some(parent) = row["parent_chat_id"].as_str()
        && asked(may, parent, Access::List).await != Answer::Yes
        && let Some(row) = row.as_object_mut()
    {
        row.remove("parent_chat_id");
    }
    Ok(Some(row))
}

/// The fields an agent picks a chat by; the unsent draft and the rest of the
/// record stay out.
fn row(session: &Value) -> Value {
    let mut out = Map::new();
    let metadata = &session["metadata"];
    for (name, value) in [
        ("chat_id", &session["session_id"]),
        ("title", &session["title"]),
        ("status", &session["status"]),
        ("project_id", &metadata["project_id"]),
        ("harness", &session["harness"]),
        ("parent_chat_id", &metadata["parent_session_id"]),
        ("archived_at", &metadata["archived_at"]),
        ("created_at", &session["created_at"]),
        ("updated_at", &session["updated_at"]),
    ] {
        if !value.is_null() && value != "" {
            out.insert(name.into(), value.clone());
        }
    }
    Value::Object(out)
}
