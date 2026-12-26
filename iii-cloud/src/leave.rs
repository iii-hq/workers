//! What a fix does with no OK of the person's, once they pressed "Fix with your agent" on this
//! machine or "Fix on <machine>" in iii cloud: it changes the files of its own copy, and sends them
//! to its own branch with its pull request. "Ask to check it again", of a fix that was ready, is a press
//! too, until the new check is made. `approval-gate` asks [`allows`] about a call that no rule, list,
//! mode or policy decided.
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
use crate::handoff::{ask_text, deliver, emit, first_text, follow, is_a_word, is_sent, own_checks};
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

/// The person pressed for a fix that is already there, and its agent has it. One that goes on alone stays as it
/// is, with what they said since; pressed for on this machine, it no longer hangs on what iii cloud may do.
pub(crate) fn pressed_again(ctx: &Ctx, id: &str, press: Leave) {
    let agent = ctx.store.update(|s| {
        let h = s.handoffs.iter_mut().find(|h| h.id == id)?;
        again(&mut h.leave, press);
        if let Some(up) = &mut h.went_up {
            up.more = true;
        }
        if crate::fix::at_work(h) {
            return None;
        }
        // Its turn has not begun yet: until it does, what it was at rest with says nothing of it.
        (h.agent.state, h.agent.intent) = (AgentPhase::Working, Intent::Fix);
        (h.agent.question, h.agent.question_source) = (None, None);
        let now = chrono::Utc::now().timestamp_millis();
        h.continue_at_ms.get_or_insert(now);
        h.continue_refused = false;
        if let Some(fix) = &mut h.fix {
            fix.ready_in_turn = false;
        }
        Some(h.agent.clone())
    });
    if let Some(agent) = agent {
        emit(ctx, &agent);
    }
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
            .flat_map(|leave| of_cloud(leave).cloned())
            .collect()
    });
    orders.dedup();
    for order in orders {
        if stands(ctx, &order).await == Some(false) {
            ctx.store.update(|s| withdraw(s, Some(&order)));
        }
    }
}

/// What came from iii cloud in a press: all of it has to stand.
fn of_cloud(leave: &Leave) -> impl Iterator<Item = &CloudOrder> {
    leave.order.iter().chain(&leave.check)
}

/// Ends what came with `order`, or with any order of iii cloud.
pub(crate) fn withdraw(s: &mut State, order: Option<&CloudOrder>) {
    let waiting = s.fix_queue.iter_mut().map(|next| &mut next.leave);
    for leave in s.handoffs.iter_mut().map(|h| &mut h.leave).chain(waiting) {
        let ends = of_cloud(leave).any(|of| order.is_none_or(|order| of == order));
        leave.over |= ends;
    }
}

/// The press of "Ask to check it again", on the one the fix has. One of iii cloud adds what it hangs on to
/// what the fix hung on before; one here hangs on nothing of iii cloud's, as any press here.
fn renewed(leave: &Leave, from: AskedFrom, order: Option<CloudOrder>) -> Leave {
    let (from, order, check) = match (from, order) {
        (AskedFrom::Machine, _) => (AskedFrom::Machine, None, None),
        (AskedFrom::Cloud, Some(press)) => {
            let from = match leave.from {
                AskedFrom::Unknown => AskedFrom::Cloud,
                began => began,
            };
            (from, leave.order.clone(), Some(press))
        }
        _ => return leave.clone(),
    };
    Leave {
        from,
        order,
        check,
        at_ms: chrono::Utc::now().timestamp_millis(),
        ..Leave::default()
    }
}

/// `iii-cloud::handoff::check_again`: the deploy of a ready fix was refused for something its agent can put
/// right, and the person asked for that. From the press until the new check is made the fix goes on with
/// no OK, as after its first press; a fix has one such press for each check.
pub async fn check_again(
    ctx: &Arc<Ctx>,
    request: HandoffCheckAgainRequest,
) -> Res<HandoffCheckAgain> {
    // Who pressed is for the control plane to say, and never on a call that comes of a turn: no agent
    // renews what it may do.
    if !callers().is_empty() || !ctx.plat.control_plane_calls().await {
        return Err(CloudError::new(
            "NOT_AUTHORIZED",
            "Only the person asks for this, on the page or in iii cloud.",
        ));
    }
    let id = request.handoff_id.as_str();
    // The fix as it was, and the check the person asks for again.
    let mut asked = false;
    let waits = ctx.store.update(|s| {
        let live = s.handoffs.iter().find(|h| h.id == id);
        // One kept while the next one works has its press too, and no turn of its own: its chat is told.
        let kept = s.ready_fixes.iter().find(|h| h.id == id);
        let check = match (live, kept) {
            (Some(h), _) => own_checks(s, h).next(),
            (None, h) => crate::kept::check(s, h?),
        };
        let (before, check) = (live.or(kept)?.clone(), check?.id.clone());
        let fix = before.fix.as_ref()?;
        asked = fix.asked_again.as_ref() == Some(&check);
        let ready = match live {
            Some(h) => h.went_up.is_none() && crate::fix::ready_by(s, h).is_some(),
            None => fix.up.is_none(),
        };
        if asked || !ready {
            return None;
        }
        let press = renewed(&before.leave, request.from, request.order.clone());
        for h in s.handoffs.iter_mut().filter(|h| h.id == id) {
            h.leave = press.clone();
            // Its turn has not begun yet: nothing is judged until it does.
            (h.agent.state, h.agent.intent) = (AgentPhase::Working, Intent::Fix);
            h.continue_at_ms = Some(chrono::Utc::now().timestamp_millis());
            h.continue_refused = false;
        }
        let mut all = s.handoffs.iter_mut().chain(&mut s.ready_fixes);
        if let Some(fix) = all.find(|h| h.id == id).and_then(|h| h.fix.as_mut()) {
            fix.asked_again = Some(check.clone());
            fix.ready_in_turn = false;
        }
        Some((before, check))
    });
    let Some((before, check)) = waits else {
        return match asked {
            true => Ok(HandoffCheckAgain { sent: false }),
            false => Err(CloudError::new(
                "NOT_READY",
                "This fix does not wait for the person any more.",
            )),
        };
    };
    let mode = (before.agent.intent != Intent::Fix).then_some(Intent::Fix);
    let words = format!(
        "This was sent to deploy, and it was refused: {} Bring it up to date and check it again.",
        request.why.trim()
    );
    let message = format!(
        "{}\n{}",
        before.marker,
        ask_text(ctx, &before, mode, None, &words)
    );
    let key = format!("{id}-check-{check}");
    writes(ctx, id, &key, &message);
    let session = before.agent.session_id.clone().unwrap_or_default();
    let folder = &before.workspace_path;
    if !deliver(ctx, &session, &message, &key, folder, Intent::Fix).await {
        ctx.store.update(|s| {
            let mut all = s.handoffs.iter_mut().chain(&mut s.ready_fixes);
            if let Some(h) = all.find(|h| h.id == id) {
                *h = before;
            }
        });
        return Err(CloudError::new(
            "NOT_SENT",
            "The agent's chat did not take the message.",
        ));
    }
    let agent = ctx.store.read(|s| {
        let h = s.handoffs.iter().find(|h| h.id == id);
        h.map(|h| h.agent.clone())
    });
    if let Some(agent) = agent {
        emit(ctx, &agent);
        // It may be ready for so long that nobody follows it any more.
        follow(ctx, id.to_owned());
    }
    Ok(HandoffCheckAgain { sent: true })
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
    if request.decided {
        return Ok(HandoffAllows {
            allowed: false,
            handoff_id: at_work(ctx, &request),
            unreadable: None,
            sends: None,
        });
    }
    let mut unreadable = why_unreadable(&request);
    let mut handoff_id = None;
    if unreadable.is_none() {
        handoff_id = fix_of(ctx, &request).await;
        unreadable = why_nothing_goes(ctx, &request, handoff_id.is_some()).await;
        handoff_id = handoff_id.filter(|_| unreadable.is_none());
    }
    let asks = request.function_id == HANDOFF_PUSH_ID && unreadable.is_none();
    let sends = match asks {
        true => crate::sends::of(ctx, &request).await,
        false => None,
    };
    Ok(HandoffAllows {
        allowed: handoff_id.is_some(),
        handoff_id,
        unreadable,
        sends,
    })
}

/// The fix that makes the call, itself or by a sub-agent, whatever its press allows.
fn at_work(ctx: &Ctx, call: &HandoffAllowsRequest) -> Option<String> {
    let parent = call.parent.as_ref().map(|parent| &parent.session_id);
    let chat = parent.unwrap_or(&call.session_id);
    let fixes = |h: &&Handoff| {
        let kind = matches!(
            h.kind,
            HandoffKind::DeployFix | HandoffKind::LiveFix | HandoffKind::Ready
        );
        kind && h.agent.session_id.as_ref() == Some(chat) && (goes_on(h) || !has_ended(h))
    };
    ctx.store
        .read(|s| s.handoffs.iter().find(fixes).map(|h| h.id.clone()))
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

/// A fix with nothing new to send, asked for by its own chat, one that another chat asks to send, as one
/// beside it, or a call that would be refused with nothing sent: the person is not asked about that.
/// `covered`: they are not asked about the call anyway, and it may go again as it is.
async fn why_nothing_goes(
    ctx: &Arc<Ctx>,
    call: &HandoffAllowsRequest,
    covered: bool,
) -> Option<String> {
    if call.function_id != HANDOFF_PUSH_ID {
        return None;
    }
    let request = parse_request::<HandoffPushRequest>(call.arguments.clone()).ok()?;
    let chat = std::slice::from_ref(&call.session_id);
    let nothing = |why: String| match why.contains("Nothing was committed or sent") {
        true => Some(format!("{why} Nobody was asked.")),
        false => Some(format!("Nothing was sent, and nobody was asked. {why}")),
    };
    let h = match own(ctx, &request.handoff_id, chat) {
        Err(e) => return nothing(e.message),
        Ok(h) => crate::project::catches_up(ctx, h).await,
    };
    let copy = match its_copy(ctx, &h).await {
        Err(e) => return crate::push::is_refusal(&e).then(|| nothing(e.message))?,
        Ok(copy) => copy,
    };
    let why = match crate::push::nothing_new(ctx, &h, &copy, &request.files).await {
        None if !covered => crate::push::all_there(ctx, &h, &copy).await,
        why => why,
    };
    match why {
        None if !covered => {
            let refusal = crate::push::refusal(ctx, &h, &copy, &request).await?;
            nothing(refusal.message)
        }
        why => nothing(why?),
    }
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
    for order in of_cloud(&h.leave) {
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
