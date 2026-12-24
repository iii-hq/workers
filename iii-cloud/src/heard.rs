//! What the person writes in the chat of a fix, wherever they write it: this machine's page, the whole
//! chat, iii cloud or a channel. Words that ask for the fix of another deployment begin that one, in its
//! turn, as they do on the page (`minichat::send`). The harness asks before each step of a turn
//! (`harness::hook::on-pre-generate`), so this worker reads the words before the agent does, and tells
//! it that they are not for it; or, when they answer whether a fix goes on, who takes it from there. It
//! is asked of the chats of fixes alone: no other conversation, a side chat of one of these included,
//! calls this worker or waits for it.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, ObserverHandle, RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::time::{Instant, timeout_at};

use crate::check::Selected;
use crate::ctx::{Ctx, new_id};
use crate::handoff::{ask_text, first_text, is_ours, is_sent, named};
use crate::minichat::{intent_of, numbers};
use crate::queue::{self, now_ms};
use crate::types::*;

const HOOK_FN: &str = "harness::hook::on-pre-generate";
/// Private: the harness calls it.
pub const HEARD_FN: &str = "iii-cloud::on-pre-generate";
/// How long a step may wait for this worker: past it, the agent gets the words as they are.
const TIMEOUT_MS: u64 = 3_000;
/// What reading the chat and iii cloud may take of it. Nothing is waited for once the fix is in line, so
/// the harness never gives up on words that were taken.
const READS: Duration = Duration::from_millis(2_000);
/// How far back the words of this step are looked for.
const TAIL: u32 = 12;

pub fn register(iii: &IIIClient, ctx: &Arc<Ctx>) {
    tokio::spawn(listen(iii.clone(), ctx.store.chats()));
    let ctx = ctx.clone();
    iii.register_function(
        HEARD_FN,
        RegisterFunction::new_async(move |step: Value| {
            let ctx = ctx.clone();
            async move { Ok::<Value, Error>(before_step(&ctx, &step).await) }
        })
        .request_format(json!({ "type": "object" }))
        .response_format(json!({
            "type": "object",
            "properties": { "decision": { "type": "string" }, "mutations": { "type": "object" } },
        }))
        .description("Internal: the harness asks before each step of a chat; in the chat of a fix, the person's words that ask for the fix of another deployment begin that one, and the answer about a risk says what comes next.")
        .metadata(json!({ "internal": true })),
    );
}

/// Listens to the chats of the fixes that there are, and to no other: a hook that names no session is
/// asked of every one.
async fn listen(iii: IIIClient, mut chats: tokio::sync::watch::Receiver<BTreeSet<String>>) {
    let mut before: Option<ObserverHandle> = None;
    loop {
        let now = chats.borrow_and_update().clone();
        let next = (!now.is_empty()).then(|| {
            // Of the step it needs only the ids.
            let args = json!({
                "sessions": now, "input": [], "timeout_ms": TIMEOUT_MS, "on_error": "fail_open",
            });
            iii.observe(Source::function(HOOK_FN).args(args), HEARD_FN)
        });
        if let Some(before) = std::mem::replace(&mut before, next) {
            // Its answer comes from the engine, which may be away.
            tokio::spawn(async move { before.dispose().await });
        }
        if chats.changed().await.is_err() {
            return;
        }
    }
}

/// The answer to the hook of a step.
pub async fn before_step(ctx: &Arc<Ctx>, step: &Value) -> Value {
    let notes = notes(ctx, step).await.unwrap_or_default();
    let mut answer = json!({ "decision": "continue" });
    if !notes.is_empty() {
        let text = |note| json!({ "type": "text", "text": note });
        let content: Vec<Value> = notes.into_iter().map(text).collect();
        answer["mutations"] = json!({ "append_messages": [{
            "role": "user", "content": content, "timestamp": now_ms(),
        }] });
    }
    answer
}

/// What the agent of a fix is told of the words that are not for it, or that another message follows up.
async fn notes(ctx: &Arc<Ctx>, step: &Value) -> Option<Vec<String>> {
    let (session, turn) = (step["session_id"].as_str()?, step["turn_id"].as_str()?);
    let h = ctx.store.read(|s| {
        let mut all = s.handoffs.iter().chain(&s.ready_fixes);
        all.find(|h| h.agent.session_id.as_deref() == Some(session))
            .cloned()
    })?;
    let until = Instant::now() + READS;
    let asked = json!({ "session_id": session, "limit": TAIL });
    let tail = ctx.plat.call("session::messages-tail", asked);
    let tail = timeout_at(until, tail).await.ok()?.ok()?;
    // Said since the agent last spoke: before that, an earlier step heard it.
    let new = tail["messages"].as_array()?.iter().rev();
    let new = new.take_while(|entry| entry["message"]["role"] != "assistant");
    let mut new: Vec<&Value> = new.filter(|entry| is_sent(entry)).collect();
    new.reverse();
    let begins = step["step"].as_u64() == Some(0);
    let mut notes = vec![];
    for entry in new.iter().filter(|entry| is_typed(entry)) {
        let text = first_text(&entry["message"]);
        let text = iii_activity::without_context(&text);
        if let Some(what) = other_fix(ctx, &h, text, until).await {
            notes.push(what);
        }
    }
    if notes.is_empty() {
        let theirs = begins && new.iter().any(|entry| !is_ours(entry));
        let told = theirs.then(|| crate::fix::after_the_answer(ctx, &h, session))?;
        return timeout_at(until, told).await.ok()?.map(|told| vec![told]);
    }
    let only = begins && notes.len() == new.len();
    if only {
        // The turn is not of this fix: what it is, whether it is ready and what was said last of it stay as they were.
        let ids = new.iter().filter_map(|entry| entry["entry_id"].as_str());
        let ids: Vec<String> = ids.map(str::to_owned).collect();
        ctx.store.update(|s| {
            let mut all = s.handoffs.iter_mut().chain(&mut s.ready_fixes);
            if let Some(x) = all.find(|x| x.id == h.id) {
                x.aside = Some(turn.to_owned());
                // The hook of a step may be asked twice.
                x.asides.retain(|id| !ids.contains(id));
                x.asides.extend(ids);
            }
        });
    }
    let then = match only {
        true => "Then end your turn.",
        false => "Then go on with what you were doing.",
    };
    notes.push(format!(
        "Tell the person so in one short sentence, in the language they write in. Do nothing else about it: read, change and send nothing for it, and ask for no OK. {then}"
    ));
    Some(notes)
}

/// Whether the person typed the message in a client that is not this worker's page: by the key it was sent
/// with, never by what it says. What goes by this worker was read before it went; the answer to a question
/// holds the agent's own words, and the options it offered; and no client of a person's sends without a key.
fn is_typed(entry: &Value) -> bool {
    let id = entry["entry_id"].as_str().unwrap_or_default();
    id.starts_with("e_idem_") && !id.starts_with("e_idem_ask~3A") && !is_ours(entry)
}

/// The person's words ask for the fix of another deployment that failed: it begins, or waits for its turn.
/// What to tell them of it; `None` when the words are for the agent of `h`.
async fn other_fix(ctx: &Arc<Ctx>, h: &Handoff, text: &str, until: Instant) -> Option<String> {
    if intent_of(text, Intent::Ask) != Intent::Fix {
        return None;
    }
    let env = h.environment_id.as_str();
    let place = named(ctx, &h.team_id, env, text, None);
    let place = timeout_at(until, place).await.ok()??;
    let id = place.deployment_id.clone()?;
    if h.deployment_id.as_ref() == Some(&id) {
        return None;
    }
    let (project, project_id) = project_of(ctx, h)?;
    let target = HandoffTarget {
        path: project.path.clone(),
        project_id,
        cloud_project_id: project.cloud_project.as_ref()?.id.clone(),
        environment_id: env.to_owned(),
    };
    let sel = Selected {
        workspace: PathBuf::from(&project.path),
        env: h.env.clone()?,
        team_id: h.team_id.clone(),
        project: Some(Box::new(project)),
    };
    let request = HandoffRequest {
        kind: HandoffKind::DeployFix,
        deployment_id: Some(id.clone()),
        target: Some(target),
        ..Default::default()
    };
    let took = "The worker iii-cloud took the person's message above: it asks for the fix of another deployment than this chat's.";
    // One that has nothing to fix would leave the queue without a word in this chat.
    let number = crate::fix::number_to_fix(ctx, &sel, &request);
    let number = match timeout_at(until, number).await {
        // It finds out on its turn; the words said which one it is.
        Err(_) | Ok(Ok(None)) => match numbers(text).as_slice() {
            [one] => Some(*one),
            _ => None,
        },
        Ok(Ok(number)) => number,
        Ok(Err(why)) => return Some(format!("{took} There is nothing to fix there: {why}")),
    };
    let what = match number {
        Some(n) => format!("The fix of #{n}"),
        None => "That fix".to_owned(),
    };
    let there = ctx.store.read(|s| {
        let of = |x: &&Handoff| x.environment_id == env && x.deployment_id.as_ref() == Some(&id);
        let up = |x: &Handoff| x.fix.as_ref().is_some_and(|fix| fix.up.is_some());
        let ready = s.ready_fixes.iter().filter(of).any(|x| !up(x));
        let works = s.handoffs.iter().filter(of).any(crate::fix::at_work);
        (ready, works)
    });
    match there {
        (true, _) => {
            return Some(format!(
                "{took} {what} is ready already, and waits for them to deploy it."
            ));
        }
        (_, true) => return Some(format!("{took} {what} has an agent on it already.")),
        _ => {}
    }
    // The words go with it as from the page: they are the person's, and its sending asks for their OK.
    let request = HandoffRequest {
        text: Some(ask_text(ctx, h, None, Some(&place), text)),
        context: Some(place),
        ..request
    };
    let press = Leave {
        at_ms: now_ms(),
        ..Leave::default()
    };
    let ahead = ctx.store.update(|s| {
        let id = queue::put(s, env, &new_id(), (&request, number), &press);
        queue::waiting(s, env).position(|q| q.id == id)
    });
    queue::follow(ctx, env);
    let place = match ahead {
        Some(n @ 1..) => format!("waits in line, after {n} other"),
        _ => "is next in line, and begins by itself once this turn is over".to_owned(),
    };
    Some(format!(
        "{took} {what} {place}. What was ready to deploy stays ready."
    ))
}

/// The project a hand-off works on, and the machine's own project it is filed under.
fn project_of(ctx: &Ctx, h: &Handoff) -> Option<(Project, Option<String>)> {
    if let Some(fix) = &h.fix {
        return Some((fix.project.clone(), fix.project_id.clone()));
    }
    let has_it = |p: &&Project| p.environments.iter().any(|e| e.id == h.environment_id);
    let project = ctx
        .store
        .read(|s| s.project.as_ref().filter(has_it).cloned());
    project.map(|p| (p, None))
}

/// Whether a text names another deployment than the one `h` fixes: then it says nothing of this fix.
pub(crate) fn names_another(ctx: &Ctx, h: &Handoff, text: &str) -> bool {
    let own = ctx.store.read(|s| crate::fix::number_of(s, h));
    let named = numbers(text);
    own.is_some_and(|own| named.iter().any(|n| *n != own))
}

/// Whether the newest turn of a chat only carried words for another fix. `None`: the harness did not say.
pub(crate) async fn is_aside(ctx: &Ctx, h: &Handoff, session: &str) -> Option<bool> {
    let Some(turn) = &h.aside else {
        return Some(false);
    };
    let asked = json!({ "session_id": session });
    let status = ctx.plat.call("harness::status", asked).await.ok()?;
    Some(status["turn_id"].as_str() == Some(turn))
}
