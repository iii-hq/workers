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
    let mut query = json!({
        "kinds": ["user"],
        "side_chats": false,
        "roots": !args.include_sub_agents,
        "archived": if args.include_archived { "any" } else { "exclude" },
        "limit": within("limit", args.limit, 20, 1, MAX_LIMIT)?,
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
    if let Some(cursor) = args.cursor {
        query["cursor"] = json!(cursor);
    }
    let answer = ask(bus, "session-manager", LIST_FN, query).await?;
    let mut records = Records::new(bus);
    let mut chats = Vec::new();
    let mut unknown = 0;
    let mut until = Instant::now() + LOOKUPS;
    for session in answer["sessions"].as_array().into_iter().flatten() {
        match tokio::time::timeout_at(until, shown(env.may, &mut records, session)).await {
            Ok(Ok(Some(row))) => chats.push(row),
            // Not said: a count would tell that there is something.
            Ok(Ok(None)) => {}
            Ok(Err(_)) | Err(_) => {
                unknown += 1;
                // One that fails is most likely not the last: the rows that
                // need no lookup are still shown, the others not asked for.
                until = Instant::now();
            }
        }
    }
    let mut out = json!({ "chats": chats });
    if unknown > 0 {
        out["note"] = json!(format!("{unknown} more could not be looked up"));
    }
    if let Some(cursor) = answer["next_cursor"].as_str() {
        out["next_cursor"] = json!(cursor);
    }
    Ok(out)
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
