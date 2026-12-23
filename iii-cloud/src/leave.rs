//! What a fix does with no OK of the person's, once they pressed "Fix with your agent" on this
//! machine or "Fix on <machine>" in iii cloud: it changes the files of its own copy, and sends them
//! to its own branch with its pull request. `approval-gate` asks [`allows`] about a call that no rule,
//! list, mode or policy decided.
//!
//! What answers is this machine's record of the fix (who asked for it and where, its chat, its copy,
//! whether it may change something now, whether the order of iii cloud still stands), never what the
//! call says of itself. Whatever is not known is a no: the call asks, as any other.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use iii_activity::ExecutionContext;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::functions::{HANDOFF_PUSH_ID, parse_request};
use crate::handoff::{first_text, is_a_word, is_sent};
use crate::leak::holds_secrets;
use crate::push::{ARGUMENTS, callers, its_copy, own};
use crate::store::State;
use crate::types::*;

/// How the engine names the connection of a console's page (`iii-browser-sdk`).
const PAGE: &str = "browser:";
/// The control plane's word on an order of iii cloud, now.
const ORDER_FN: &str = "control-plane::remote::order";

/// How many of the worker's own messages are kept: many more than any press waits for.
const MAX_OWN: usize = 200;

/// A message this worker wrote by itself into the chat of a fix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnMessage {
    pub handoff_id: String,
    /// The key it is sent by.
    pub key: String,
    /// The hash of its words.
    pub words: String,
}

fn hash(words: &str) -> String {
    hex::encode(Sha256::digest(words.trim().as_bytes()))
}

/// Kept before `message` goes, with nothing in it that the person wrote: the fixes of an environment
/// have one chat, and none of them takes it for the person's word.
pub(crate) fn writes(ctx: &Ctx, handoff_id: &str, key: &str, message: &str) {
    ctx.store.update(|s| {
        s.own_messages.retain(|own| own.key != key);
        s.own_messages.push(OwnMessage {
            handoff_id: handoff_id.to_owned(),
            key: key.to_owned(),
            words: hash(message),
        });
        let old = s.own_messages.len().saturating_sub(MAX_OWN);
        s.own_messages.drain(..old);
    });
}

/// Whether the message sent by `key` still says what this worker wrote, and nothing more.
pub(crate) fn wrote(ctx: &Ctx, key: &str, message: &str) -> bool {
    let words = hash(message);
    let same = |own: &OwnMessage| own.key == key && own.words == words;
    ctx.store.read(|s| s.own_messages.iter().any(same))
}

/// The press this request comes from: read from who made the call that goes, and kept with the fix.
pub(crate) async fn pressed(ctx: &Ctx, request: &HandoffRequest) -> Leave {
    let (from, order) = match ExecutionContext::current() {
        // Everything that comes of an order carries its mark, the calls of its agent too: the order is
        // only what the control plane itself hands over, in nobody's chat.
        carried if carried.started_from.as_deref() == Some("cloud") => {
            let order = carried.started_from_ref.zip(request.target.as_ref());
            let order = order.and_then(|(work_id, target)| {
                let project_id = target.project_id.clone()?;
                Some(CloudOrder {
                    work_id,
                    project_id,
                })
            });
            match order {
                Some(order) if callers().is_empty() && ctx.plat.control_plane_calls().await => {
                    (AskedFrom::Cloud, Some(order))
                }
                _ => (AskedFrom::Unknown, None),
            }
        }
        _ if on_the_page() && callers().is_empty() && request.pressed == Some(true) => {
            (AskedFrom::Machine, None)
        }
        _ => (AskedFrom::Unknown, None),
    };
    Leave {
        from,
        order,
        at_ms: chrono::Utc::now().timestamp_millis(),
        ..Leave::default()
    }
}

fn on_the_page() -> bool {
    iii_sdk::current_invocation().is_some_and(|call| {
        call.activation.is_none()
            && call.caller.is_some_and(|by| {
                by.function_id.is_none() && by.worker_name.is_some_and(|n| n.starts_with(PAGE))
            })
    })
}

/// Whether an order says more than "Fix on <machine>" writes by itself ("Fix #41 in production."). The rest
/// is the person's own words, and what they ask there about how it is sent comes before the press.
pub(crate) fn says_more(text: Option<&str>, environment: &str) -> bool {
    let words = text.unwrap_or_default().trim();
    let number = words
        .strip_prefix("Fix #")
        .and_then(|rest| rest.strip_suffix(&format!(" in {environment}.")));
    !words.is_empty()
        && !number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The person pressed for a fix that is already there. One that goes on alone stays as it is, with
/// what they said since; pressed for on this machine, it no longer hangs on what iii cloud may do.
pub(crate) fn pressed_again(ctx: &Ctx, id: &str, press: Leave) {
    ctx.store.update(|s| {
        if let Some(h) = s.handoffs.iter_mut().find(|h| h.id == id) {
            again(&mut h.leave, press);
            if let Some(up) = &mut h.went_up {
                up.more = true;
            }
        }
    });
}

/// The same, of one that may still wait for the agent. True: this press is the one it goes by now.
pub(crate) fn again(leave: &mut Leave, press: Leave) -> bool {
    if leave.over || leave.from == AskedFrom::Unknown {
        *leave = press;
        return true;
    }
    if press.from == AskedFrom::Machine {
        (leave.from, leave.order) = (press.from, None);
    }
    false
}

/// Whether the person still lets iii cloud ask this machine for the fix. None: it can't be told now.
async fn stands(ctx: &Ctx, order: &CloudOrder) -> Option<bool> {
    let answer = ctx.plat.call(ORDER_FN, json!(order)).await.ok()?;
    match (
        answer["accepted"].as_bool()?,
        answer["permitted"].as_bool()?,
    ) {
        (_, false) => Some(false),
        (accepted, true) => accepted.then_some(true),
    }
}

/// The person took back what iii cloud may do here: the fixes it asked for ask for each call from now
/// on, also once it is given back. Called at every change of it, so none passes between two calls.
pub async fn check_orders(ctx: &Ctx) {
    let mut orders: Vec<CloudOrder> = ctx.store.read(|s| {
        let waiting = s.fix_queue.iter().map(|next| &next.leave);
        let leaves = s.handoffs.iter().map(|h| &h.leave).chain(waiting);
        leaves
            .filter(|leave| !leave.over)
            .filter_map(|leave| leave.order.clone())
            .collect()
    });
    orders.dedup();
    for order in orders {
        if stands(ctx, &order).await == Some(false) {
            ctx.store.update(|s| withdraw(s, Some(&order)));
        }
    }
}

/// Ends what came with `order`, or with any order of iii cloud.
pub(crate) fn withdraw(s: &mut State, order: Option<&CloudOrder>) {
    let waiting = s.fix_queue.iter_mut().map(|next| &mut next.leave);
    for leave in s.handoffs.iter_mut().map(|h| &mut h.leave).chain(waiting) {
        leave.over |= leave.order.is_some() && (order.is_none() || leave.order.as_ref() == order);
    }
}

/// How long the turn of a press may take to begin: until then its hand-off still reads as ended.
const BEGINS_MS: i64 = 60_000;

/// Ends what the press allows with the fix. Every change of the records goes through here
/// (`Store::update`), so no way a fix ends can forget it. `ended`: the ones that had ended before.
pub(crate) fn close(handoffs: &mut [Handoff], ended: &[String]) {
    let now = chrono::Utc::now().timestamp_millis();
    for h in handoffs.iter_mut().filter(|h| has_ended(h)) {
        h.leave.over |= !ended.contains(&h.id) || now - h.leave.at_ms > BEGINS_MS;
    }
}

pub(crate) fn has_ended(h: &Handoff) -> bool {
    matches!(h.agent.state, AgentPhase::Done | AgentPhase::Stopped)
}

/// `iii-cloud::handoff::allows`.
pub async fn allows(ctx: &Arc<Ctx>, request: HandoffAllowsRequest) -> Res<HandoffAllows> {
    let agent = iii_sdk::current_invocation()
        .and_then(|call| call.metadata)
        .is_some_and(|m| !m["__harness_session"].is_null());
    if agent {
        return Err(CloudError::new(
            "NOT_AUTHORIZED",
            "Only the machine's approval gate asks this.",
        ));
    }
    let unreadable = why_unreadable(&request);
    let handoff_id = match unreadable {
        Some(_) => None,
        None => fix_of(ctx, &request).await,
    };
    Ok(HandoffAllows {
        allowed: handoff_id.is_some(),
        handoff_id,
        unreadable,
    })
}

/// What `iii-cloud::handoff::push` would say of arguments it can't read, by its own reading of them:
/// one that it takes is never refused here.
fn why_unreadable(call: &HandoffAllowsRequest) -> Option<String> {
    if call.function_id != HANDOFF_PUSH_ID {
        return None;
    }
    let error = parse_request::<HandoffPushRequest>(call.arguments.clone()).err()?;
    Some(format!(
        "Nothing was sent, and nobody was asked: `{HANDOFF_PUSH_ID}` can't read this call ({}). Make it again {ARGUMENTS}.",
        error.message
    ))
}

/// The fix whose press covers the call.
async fn fix_of(ctx: &Arc<Ctx>, call: &HandoffAllowsRequest) -> Option<String> {
    // A sub-agent acts for the chat that started it, and only that one.
    let sub_agent = call.parent.is_some();
    let (chat, turn) = match &call.parent {
        Some(parent) => (&parent.session_id, &parent.turn_id),
        None => (&call.session_id, &call.turn_id),
    };
    let id = ctx.store.read(|s| {
        let h = s.handoffs.iter();
        h.filter(|h| h.agent.session_id.as_ref() == Some(chat))
            .find(|h| goes_on(h))
            .map(|h| h.id.clone())
    })?;
    // It may change something now: it does not only read, no risk waits, nobody paused or stopped it.
    let may = || {
        own(ctx, &id, std::slice::from_ref(chat))
            .ok()
            .filter(goes_on)
    };
    let h = may()?;
    let new_turn = h.leave.turn.as_ref() != Some(turn);
    // Its pull request is open and its check passed: a turn after that one is about something else.
    if new_turn && h.leave.turn.is_some() && crate::fix::is_ready(ctx, &h) {
        ctx.store.update(|s| {
            if let Some(h) = s.handoffs.iter_mut().find(|h| h.id == id) {
                h.leave.over = true;
            }
        });
        return None;
    }
    let copy = its_copy(ctx, &h).await.ok()?.sel.workspace;
    let covered = match call.function_id.as_str() {
        HANDOFF_PUSH_ID => !sub_agent && sends_as_pressed(ctx, &h, chat, &call.arguments).await,
        function => {
            let copy = copy.canonicalize().ok()?;
            let root = call.arguments["fs_scope"]["root"].as_str().map(Path::new);
            files_of(function, &call.arguments)
                .is_some_and(|files| files.iter().all(|file| is_its_file(&copy, root, file)))
        }
    };
    if !covered {
        return None;
    }
    if let Some(order) = &h.leave.order {
        match stands(ctx, order).await {
            Some(true) => {}
            Some(false) => {
                ctx.store.update(|s| withdraw(s, Some(order)));
                return None;
            }
            None => return None,
        }
    }
    // The person may have stopped or paused it while the chat and the folder were read.
    may()?;
    if new_turn {
        ctx.store.update(|s| {
            if let Some(h) = s.handoffs.iter_mut().find(|h| h.id == id) {
                h.leave.turn = Some(turn.clone());
            }
        });
    }
    Some(id)
}

/// A fix of one of the two buttons, which has not ended. "The whole way" (`auto`) is another button, with
/// other words beside it; and "Fix on <machine>" fixes what is deployed: commits of the person's own that
/// never left their folder (`ready`) are theirs to send.
fn goes_on(h: &Handoff) -> bool {
    let its_button = match h.kind {
        HandoffKind::DeployFix | HandoffKind::LiveFix => h.leave.from != AskedFrom::Unknown,
        HandoffKind::Ready => h.leave.from == AskedFrom::Machine,
        _ => false,
    };
    its_button && !h.leave.over
}

/// The paths a call changes, as the `ide` worker reads its arguments. None: not a call that changes
/// files, or one that is not written as those are.
fn files_of<'a>(function: &str, arguments: &'a Value) -> Option<Vec<&'a str>> {
    let each = |keys: &[&str]| -> Option<Vec<&'a str>> {
        let files = arguments["files"].as_array()?.iter();
        files
            .flat_map(|file| keys.iter().map(|key| file[*key].as_str()))
            .collect()
    };
    let files = match function {
        "coder::create-file" | "coder::update-file" => match arguments.get("files") {
            Some(_) => each(&["path"])?,
            None => vec![arguments["path"].as_str()?],
        },
        "coder::move" => each(&["from", "to"])?,
        // `include_protected` takes the keys and the `.env` files with the rest.
        "coder::delete-file" if arguments["include_protected"] != json!(true) => {
            let paths = arguments["paths"].as_array()?.iter();
            paths.map(Value::as_str).collect::<Option<_>>()?
        }
        _ => return None,
    };
    (!files.is_empty()).then_some(files)
}

/// Whether `file` is, with every link followed, a file of the fix's own copy (or a new one there):
/// not git's own, not one that holds keys or says what an agent may do, and not a whole folder. `copy` has no link in it.
fn is_its_file(copy: &Path, root: Option<&Path>, file: &str) -> bool {
    let path = match (Path::new(file), root) {
        (path, _) if path.is_absolute() => path.to_path_buf(),
        (path, Some(root)) if root.is_absolute() => root.join(path),
        _ => return false,
    };
    if path.components().any(|part| part == Component::ParentDir) {
        return false;
    }
    // The part of the path that is there; a link to nothing is, and leads nowhere.
    let Some(there) = path.ancestors().find(|p| p.symlink_metadata().is_ok()) else {
        return false;
    };
    let (Ok(mut real), Ok(new)) = (there.canonicalize(), path.strip_prefix(there)) else {
        return false;
    };
    real.extend(new.components());
    let Ok(within) = real.strip_prefix(copy) else {
        return false;
    };
    let mut names = within.components().map(|part| part.as_os_str().to_str());
    within != Path::new("")
        && !holds_secrets(within)
        && names.all(|name| {
            name.map(str::to_lowercase)
                .is_some_and(|n| n != ".git" && !grants_powers(&n))
        })
        && is_one_file(&real)
}

/// What is at `path` is nothing yet, or a file with no other name: another one may be outside the copy.
fn is_one_file(path: &PathBuf) -> bool {
    let Ok(at) = std::fs::symlink_metadata(path) else {
        return true;
    };
    #[cfg(unix)]
    let one_name = std::os::unix::fs::MetadataExt::nlink(&at) == 1;
    #[cfg(not(unix))]
    let one_name = true;
    at.is_file() && one_name
}

/// The settings of a coding agent, by name in lowercase. One that works in the copy reads them there: with
/// a line in `.claude/settings.json` it would allow itself the terminal.
fn grants_powers(name: &str) -> bool {
    [
        ".claude",
        ".codex",
        ".cursor",
        ".gemini",
        ".opencode",
        ".mcp.json",
    ]
    .contains(&name)
}

/// The call sends this fix as the button said: with its pull request, and with no word of the
/// person's since the press. They may have asked for no pull request, or for something else to be sent
/// first, and what they meant is theirs to say.
async fn sends_as_pressed(ctx: &Ctx, h: &Handoff, chat: &str, arguments: &Value) -> bool {
    let Ok(push) = serde_json::from_value::<HandoffPushRequest>(arguments.clone()) else {
        return false;
    };
    let production = h.env.as_ref().is_none_or(|e| e.production);
    let said_no = h.fix.as_ref().is_some_and(|fix| fix.said_no.is_some());
    h.is(&push.handoff_id)
        && (push.pull_request || !production)
        && !said_no
        && !h.leave.said
        && wrote_nothing(ctx, h, chat).await == Some(true)
}

/// The person answered a question of the agent only with options it offered: nothing in it is their own
/// words. A question they skipped, or let the agent decide, is not an answer of these.
fn only_options(ask: &Value) -> bool {
    let picked = |answer: &Value| {
        let other = answer["other"].as_str().unwrap_or_default();
        let choices = answer["choices"].as_array().is_some_and(|c| !c.is_empty());
        other.trim().is_empty() && (answer["choice"].is_string() || choices)
    };
    let answers = ask["answers"].as_array();
    answers.is_some_and(|all| !all.is_empty() && all.iter().all(picked))
}

/// Whether the message is the answer to this question, as the harness delivered it: by the key that only
/// its own sends have. Who waits in the queue can be written over, and then it is what somebody wrote.
fn brings(entry: &Value, ask: &Value) -> bool {
    let id = |field: &str| ask[field].as_str().unwrap_or_default();
    let key = iii_activity::answer_entry_id(id("session_id"), id("question_id"));
    let as_it_was = ask["answer_text"].as_str().map(str::trim);
    entry["entry_id"] == key && as_it_was == Some(first_text(&entry["message"]).trim())
}

/// Whether the person wrote nothing in the chat since they pressed: no message there or on its way,
/// no answer in their own words, and the draft sent as the page left it. None: it can't be told.
async fn wrote_nothing(ctx: &Ctx, h: &Handoff, chat: &str) -> Option<bool> {
    let read = |function: &'static str, more: Value| async move {
        let mut request = json!({ "session_id": chat });
        request.as_object_mut()?.extend(more.as_object()?.clone());
        ctx.plat.call(function, request).await.ok()
    };
    let since = h.leave.at_ms;
    let after = |at: &Value| at.as_i64().is_none_or(|at| at >= since);
    // What the page left for them to send, sent as it was, is the press and nothing else.
    let draft = h.leave.draft.as_deref().map(str::trim);
    let is_draft =
        |entry: &Value| draft.is_some_and(|draft| first_text(&entry["message"]).trim() == draft);
    let asks = read("harness::ask::list", json!({ "limit": 50 })).await?;
    let asks = asks["entries"].as_array()?;
    let chosen: Vec<&Value> = asks.iter().filter(|ask| only_options(ask)).collect();
    let is_chosen = |entry: &Value| chosen.iter().any(|ask| brings(entry, ask));
    let theirs = |entry: &Value| is_a_word(ctx, entry) && !is_draft(entry) && !is_chosen(entry);

    let tail = read(
        "session::messages-tail",
        json!({ "limit": 200, "include_image_data": false }),
    )
    .await?;
    let entries: Vec<&Value> = tail["messages"]
        .as_array()?
        .iter()
        .filter(|entry| !entry["message"].is_null())
        .collect();
    let since_the_press = |entry: &Value| after(&entry["message"]["timestamp"]);
    let all_read =
        tail["has_more"] != json!(true) || entries.first().is_some_and(|e| !since_the_press(e));
    let in_chat = entries.iter().any(|e| since_the_press(e) && theirs(e));
    let edited = draft.is_some() && !entries.iter().any(|e| is_sent(e) && is_draft(e));

    let status = read("harness::status", json!({ "verbose": true })).await?;
    let on_its_way = status["queued"]
        .as_array()
        .into_iter()
        .flatten()
        .any(theirs);

    let answered = asks.iter().any(|entry| {
        let answers = entry["answers"].as_array().into_iter().flatten();
        let own = |answer: &Value| {
            answer["other"]
                .as_str()
                .is_some_and(|o| !o.trim().is_empty())
        };
        after(&entry["asked_at"]) && answers.into_iter().any(own)
    });
    Some(all_read && !in_chat && !edited && !on_its_way && !answered)
}
