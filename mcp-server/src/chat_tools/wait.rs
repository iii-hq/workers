//! `iii_chat_wait`.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::Instant;

use super::chat::{Chat, Records};
use super::may::asked;
use super::{Access, Answer, Env, May, ask, read, short, within};
use crate::bus::Bus;
use crate::sessions::Observe;

const STATUS_FN: &str = "harness::status";
const NEEDS_FN: &str = "harness::needs-you::list";
const TURN_ENDED_FN: &str = "harness::on-turn-completed";
const NEEDS_CHANGED_FN: &str = "harness::on-needs-you";
/// The longest wait of `/mcp`: below the http worker's default request timeout
/// (30 s), with room for the last look.
pub const MAX_WAIT_MS: u64 = 25_000;
const MAX_REPLY_CHARS: usize = 20_000;
const MAX_SUMMARY_CHARS: usize = 300;
/// How long after the wait's end the answer may take.
const LAST_LOOK: Duration = Duration::from_millis(3_500);
const SECOND_LOOK: Duration = Duration::from_millis(700);
/// What opening a chat may take where waits are shorter.
const MIN_OPENING_MS: u64 = 10_000;
const TOO_SLOW: &str = "the chat could not be looked up in time: ask again";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaitArgs {
    chat_id: String,
    wait_ms: Option<u64>,
}

pub async fn wait<B: Bus + Observe, M: May>(
    env: &Env<'_, B, M>,
    args: WaitArgs,
) -> Result<Value, String> {
    let ms = within("wait_ms", args.wait_ms, 20_000, 0, env.max_wait_ms)?;
    let deadline = Instant::now() + Duration::from_millis(ms);
    let mut records = Records::new(env.bus);
    // However many chats are above it and however slowly they are found.
    let opening = Instant::now() + Duration::from_millis(env.max_wait_ms.max(MIN_OPENING_MS));
    let first = async {
        let chat = records.open(env.may, &args.chat_id, Access::Wait).await?;
        let now = look_twice(env, &mut records, &chat).await?;
        Ok::<_, String>((chat, now))
    };
    let first = tokio::time::timeout_at(opening, first).await;
    let (chat, mut now) = first.map_err(|_| TOO_SLOW)??;
    let waited = !is_over(&now) && Instant::now() < deadline;
    if waited {
        let sources = [
            (TURN_ENDED_FN, "session_id", chat.id.as_str()),
            // The harness names only the root of a chat's tree here.
            (NEEDS_CHANGED_FN, "root_session_id", chat.root.as_str()),
        ];
        let watch = env.waits.watch(env.bus, env.sink, &sources, ms)?;
        while !is_over(&now) && Instant::now() < deadline {
            let _ = tokio::time::timeout_at(deadline, watch.wake.notified()).await;
            // A look that fails or takes too long leaves what was last seen.
            let look = look_twice(env, &mut records, &chat);
            match tokio::time::timeout_at(deadline + LAST_LOOK, look).await {
                Ok(Ok(seen)) => now = seen,
                // Its wake-up is used, so it wakes itself for another try.
                _ => {
                    let again = deadline.min(Instant::now() + SECOND_LOOK);
                    tokio::time::sleep_until(again).await;
                    watch.wake.notify_one();
                }
            }
        }
        if let Some(why) = watch.refused() {
            now["note"] = json!(format!(
                "this may be late, since watching was refused: {why}"
            ));
        }
    }
    if waited {
        // What was allowed when it began may be over by now.
        let still = records.open(env.may, &chat.id, Access::Wait);
        let until = (deadline + LAST_LOOK).max(Instant::now() + SECOND_LOOK);
        let still = tokio::time::timeout_at(until, still).await;
        still.map_err(|_| TOO_SLOW)??;
    }
    if now["state"] == "done" && now["reply"].is_null() {
        // Only iii's own loop reports a result; the others write a message.
        let reply = read::last_reply(env.bus, &chat.id);
        let until = (deadline + LAST_LOOK).max(Instant::now() + SECOND_LOOK);
        if let Ok(Some(reply)) = tokio::time::timeout_at(until, reply).await {
            set_reply(&mut now, reply);
        }
    }
    Ok(now)
}

/// Whether there is nothing more to wait for.
fn is_over(now: &Value) -> bool {
    now["state"] != "still_working" && now["goes_on_by_itself"] != true
}

/// Where the chat stands. Between two turns of a chat another harness runs,
/// the first one's end shows for a moment with nothing in line, so an end has
/// to be there twice. So does one nobody could say of whether a card for the
/// person is still open.
async fn look_twice<B: Bus, M: May>(
    env: &Env<'_, B, M>,
    records: &mut Records<'_, B>,
    chat: &Chat,
) -> Result<Value, String> {
    let now = look(env, records, chat).await?;
    let ended = ["done", "stopped", "failed"]
        .iter()
        .any(|end| now["state"] == *end);
    if chat.foreign && ended || !now["note"].is_null() && is_over(&now) {
        tokio::time::sleep(SECOND_LOOK).await;
        return look(env, records, chat).await;
    }
    Ok(now)
}

/// Where the chat stands now.
async fn look<B: Bus, M: May>(
    env: &Env<'_, B, M>,
    records: &mut Records<'_, B>,
    chat: &Chat,
) -> Result<Value, String> {
    let bus = env.bus;
    let (status, needs) = tokio::join!(
        // Verbose: the short report cuts the result and leaves out the queue.
        ask(
            bus,
            "harness",
            STATUS_FN,
            json!({ "session_id": chat.id, "verbose": true })
        ),
        ask(
            bus,
            "harness",
            NEEDS_FN,
            json!({ "root_session_id": chat.root })
        ),
    );
    let status = status?;
    let mut waiting = Vec::new();
    let items = needs.as_ref().ok().and_then(|n| n["items"].as_array());
    let items = items.into_iter().flatten();
    for item in items {
        let session = item["session_id"].as_str().unwrap_or_default();
        // A card of a chat below this one is that chat's.
        let below = session != chat.id;
        if below && asked(env.may, session, Access::Wait).await != Answer::Yes {
            continue;
        }
        if !below || chat.root == chat.id || records.is_below(session, &chat.id).await? {
            waiting.push(json!({ "kind": item["kind"], "summary": summary(item) }));
        }
    }
    let mut out = if waiting.is_empty() {
        stand(&status, chat.foreign)
    } else {
        json!({ "state": "needs_person", "waiting_for": waiting })
    };
    out["chat_id"] = json!(chat.id);
    if let Err(e) = needs {
        out["note"] = json!(format!("could not ask whether it needs a person: {e}"));
    }
    Ok(out)
}

/// What a card is about, in one line. Only a question and the function of a
/// held call are shown as they are. Another card's line can hold a command, a
/// path or the name of another chat, and a kind this version does not know can
/// hold anything: those say only what kind of thing is asked.
pub(super) fn summary(item: &Value) -> String {
    let line = item["summary"].as_str().unwrap_or_default();
    match item["kind"].as_str() {
        Some("question") => short(line, MAX_SUMMARY_CHARS),
        Some("approval") if line.starts_with("Call ") => short(line, MAX_SUMMARY_CHARS),
        Some("approval") => "Asks for access to a folder".into(),
        Some("permission") => "Asks for a permission".into(),
        Some("trust") => "Asks whether to trust a folder".into(),
        Some("terminal") => "Needs the person in the terminal".into(),
        Some("message") => "Holds a message from another chat".into(),
        Some("relay_failed") => "Did not get the person's answer".into(),
        _ => "Needs the person".into(),
    }
}

fn stand(status: &Value, foreign: bool) -> Value {
    let filled = |key: &str| status[key].as_array().is_some_and(|rows| !rows.is_empty());
    let observing = status["observing"] == true;
    let state = match status["status"].as_str() {
        None => "idle",
        // Another harness's turn that never took its message keeps the rest
        // in line until somebody tries again: nothing works on it.
        Some("failed") if foreign && !status["failure"].is_null() => "failed",
        // A message in line, or one the ended turn has just taken from it:
        // the next turn follows at once and carries the outcome.
        _ if filled("queued") || (observing && !filled("observers")) => "still_working",
        Some("completed") => "done",
        Some("cancelled") => "stopped",
        Some("failed") => "failed",
        Some(_) => "still_working",
    };
    let mut out = json!({ "state": state });
    if matches!(state, "done" | "stopped" | "failed") && observing {
        // Its turn is over, but something it observes wakes it again.
        out["goes_on_by_itself"] = json!(true);
    }
    if state == "failed" {
        out["error"] = status["result_error"].clone();
    }
    if state == "done" {
        if status["stop_reason"] == "max_turns" {
            out["stop_reason"] = json!("max_turns");
        }
        match &status["result"] {
            Value::Null => {}
            Value::String(text) => set_reply(&mut out, text.clone()),
            other => set_reply(&mut out, other.to_string()),
        }
    }
    out
}

fn set_reply(out: &mut Value, reply: String) {
    let cut: String = reply.chars().take(MAX_REPLY_CHARS).collect();
    if cut.len() < reply.len() {
        out["reply_truncated"] = json!(true);
    }
    out["reply"] = json!(cut);
}
