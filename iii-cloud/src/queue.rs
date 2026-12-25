//! The fixes that wait for the agent of their environment, in the order they were asked for. The
//! queue is the environment's and not the agent's: another agent in its place, or a restart, changes
//! nothing in it. A fix leaves it when it begins, when there is nothing left to fix on its turn, or
//! when the person takes it back.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::fix::{STARTING, asks_the_person, at_work, is_it, risk_of, start};
use crate::store::State;
use crate::types::*;

/// How often a queue looks whether its environment is free.
const LOOK_SECONDS: u64 = 2;
/// How long until one that could not start yet is tried again.
const AGAIN_SECONDS: u64 = 30;
/// How long what became of one that left is told.
const TOLD_MS: i64 = 14 * 24 * 3_600_000;

pub(crate) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The fixes that wait in an environment, the next one first.
pub(crate) fn waiting<'a>(s: &'a State, env: &'a str) -> impl Iterator<Item = &'a QueuedFix> {
    s.fix_queue
        .iter()
        .filter(move |q| q.environment_id == env && q.left_at_ms.is_none())
}

/// The hand-off of `id` is a start of the queue that a restart of the worker cut: until the queue goes
/// on with it, nobody else says what became of it.
pub(crate) fn holds(s: &State, id: &str) -> bool {
    let mut waiting = s.fix_queue.iter().filter(|q| q.left_at_ms.is_none());
    waiting.any(|q| q.id == id)
}

/// Puts a fix behind the ones that wait. Asked for again, it is the one that is there, in its place.
/// `number` is of the deployment it is about.
pub(crate) fn put(
    s: &mut State,
    env: &str,
    id: &str,
    (request, number): (&HandoffRequest, Option<u64>),
    press: &Leave,
) -> String {
    let same = |q: &QueuedFix| q.environment_id == env && is_it(request, &q.request);
    let there = s
        .fix_queue
        .iter_mut()
        .find(|q| q.left_at_ms.is_none() && same(q));
    if let Some(there) = there {
        let again = crate::leave::again(&mut there.leave, press.clone());
        // With where they are on the page, it is what the person wrote: no press takes it out, and how the
        // fix is sent may be what it is about.
        let words = |r: &HandoffRequest| r.context.is_some();
        if words(request) {
            let new = request.text.clone().unwrap_or_default();
            let mut all = there.request.text.take().unwrap_or_default();
            // Sent twice, it is there once.
            if !all.contains(&new) {
                all = [all, new].join("\n\n").trim_start().to_owned();
            }
            there.request.text = Some(all);
            there.request.context.clone_from(&request.context);
        } else if again && !words(&there.request) {
            there.request = request.clone();
        }
        there.leave.said |= words(&there.request);
        there.deployment_number = there.deployment_number.or(number);
        return there.id.clone();
    }
    // One that left before says nothing any more: this is what the person hears of it.
    s.fix_queue.retain(|q| !same(q));
    s.fix_queue.push(QueuedFix {
        id: id.to_owned(),
        environment_id: env.to_owned(),
        request: request.clone(),
        deployment_number: number,
        why: None,
        leave: press.clone(),
        left_at_ms: None,
        chat: None,
    });
    id.to_owned()
}

/// The fix of `id` has its chat: nothing of it waits, nor is told of another time it was asked for.
pub(crate) fn began(s: &mut State, env: &str, id: &str, request: &HandoffRequest) {
    s.fix_queue
        .retain(|q| q.id != id && !(q.environment_id == env && is_it(request, &q.request)));
}

/// Takes `id` out without starting it. Its first message may have been on its way when the worker
/// stopped: then its hand-off goes too.
fn leave(s: &mut State, id: &str, why: Option<String>) {
    s.handoffs
        .retain(|h| h.id != id || h.agent.session_id.is_some());
    let of = s.fix_queue.iter().find(|q| q.id == id);
    let there = of.and_then(|q| s.in_line(&q.environment_id));
    let chat = there.and_then(|h| h.agent.session_id.clone());
    if let Some(q) = s.fix_queue.iter_mut().find(|q| q.id == id) {
        q.chat = chat;
        (q.why, q.left_at_ms) = (why, Some(now_ms()));
    }
    s.fix_queue
        .retain(|q| q.left_at_ms.is_none_or(|at| now_ms() - at < TOLD_MS));
}

/// The person takes a fix out of the queue. False: it does not wait there, it began or was never in it.
pub(crate) async fn take_back(ctx: &Ctx, id: &str) -> bool {
    if ctx.store.read(|s| s.fix_queue.iter().all(|q| q.id != id)) {
        return false;
    }
    if ctx.store.read(|s| s.handoffs.iter().any(|h| h.id == id)) {
        // Its first message may be going out now: what is true after that is what counts.
        drop(STARTING.lock().await);
    }
    let taken = ctx.store.update(|s| {
        let begun = |h: &Handoff| h.id == id && h.agent.session_id.is_some();
        let q = s.fix_queue.iter().find(|q| q.id == id)?;
        if s.handoffs.iter().any(begun) {
            return None;
        }
        if q.left_at_ms.is_none() {
            leave(s, id, None);
        }
        Some(())
    });
    taken.is_some()
}

/// By environment, what a page can see of each fix of its queue: which one, why it does not begin or
/// left, and whether it waits.
type Seen = BTreeMap<String, Vec<(String, Option<String>, bool)>>;

pub(crate) fn seen(s: &State) -> Seen {
    let mut all = Seen::new();
    for q in &s.fix_queue {
        let one = (q.id.clone(), q.why.clone(), q.left_at_ms.is_none());
        all.entry(q.environment_id.clone()).or_default().push(one);
    }
    all
}

/// One event for each environment whose queue is not as it was.
pub(crate) fn news(before: &Seen, s: &State) -> Vec<ChangeEvent> {
    let now = seen(s);
    let all: BTreeSet<&String> = before.keys().chain(now.keys()).collect();
    let changed = all.into_iter().filter(|e| before.get(*e) != now.get(*e));
    changed
        .map(|env| {
            let waiting: Vec<String> = waiting(s, env).map(|q| q.id.clone()).collect();
            let summary = match waiting.len() {
                0 => "no fix waits".to_owned(),
                1 => "1 fix waits".to_owned(),
                n => format!("{n} fixes wait"),
            };
            let queue = FixQueue {
                environment_id: env.clone(),
                waiting,
            };
            ChangeEvent::new(EventKind::Queue, env, false, summary, &queue)
        })
        .collect()
}

/// A state of an earlier version had one place, in the record of the agent it waited for.
pub(crate) fn adopt(s: &mut State) {
    for h in &mut s.handoffs {
        let Some(mut next) = h.next.take() else {
            continue;
        };
        if s.fix_queue.iter().any(|q| q.id == next.id) {
            continue;
        }
        next.environment_id = h.environment_id.clone();
        next.left_at_ms = next.why.as_ref().map(|_| now_ms());
        next.chat = next.why.as_ref().and(h.agent.session_id.clone());
        s.fix_queue.push(*next);
    }
}

/// The number of the deployment that a fix of the queue is about.
pub(crate) fn number_of(s: &State, q: &QueuedFix) -> Option<u64> {
    let known = || s.deployment_number(q.request.deployment_id.as_deref()?);
    q.deployment_number.or_else(known)
}

/// The agent the queue of an environment waits for: it works there, or waits for the person.
pub(crate) fn ahead<'a>(s: &'a State, env: &str) -> Option<&'a Handoff> {
    let first = waiting(s, env).next()?;
    // Its own hand-off is a start that a restart of the worker cut: it goes on.
    s.in_line(env)
        .filter(|h| h.id != first.id && (at_work(h) || asks_the_person(h)))
}

/// The environment is free for the first that waits.
fn is_free(s: &State, env: &str) -> bool {
    waiting(s, env).next().is_some() && ahead(s, env).is_none()
}

/// What the fix of `id` waits for. None: it is its turn, or it is not in the queue.
pub(crate) fn waits_for(s: &State, env: &str, id: &str) -> Option<WaitsFor> {
    let place = waiting(s, env).position(|q| q.id == id)? as u32;
    let Some(agent) = ahead(s, env) else {
        // The first is about to begin: the others wait for it.
        let first = waiting(s, env).next().filter(|_| place > 0)?;
        return Some(WaitsFor {
            handoff_id: first.id.clone(),
            position: place,
            asks: false,
            risk: None,
            draft: false,
            deployment_number: number_of(s, first),
        });
    };
    let asks = asks_the_person(agent);
    Some(WaitsFor {
        handoff_id: agent.id.clone(),
        position: place + 1,
        asks,
        risk: risk_of(agent).filter(|_| asks),
        draft: agent.agent.draft,
        deployment_number: crate::fix::number_of(s, agent),
    })
}

/// Refused for now, and not for what the fix is about: it keeps its place and is tried again.
pub(crate) fn for_now(e: &CloudError) -> bool {
    let codes = [
        "AGENT_BUSY",
        "CHAT_NOT_STARTED",
        "NEEDS_BROWSER_SIGN_IN",
        "NO_DEFAULT_MODEL",
        "NOT_CONNECTED",
    ];
    unheard(e) || codes.contains(&e.code.as_str())
}

/// iii cloud did not say how the environment is: nothing the person can do anything about.
fn unheard(e: &CloudError) -> bool {
    e.no_answer() || e.status == Some(429) || e.code == "CLOUD_ERROR" && e.status.is_none()
}

/// Starts the first that can start; the ones with nothing to fix any more leave, and say why. What
/// came of each one that was tried. `STARTING` is held, and the environment is free.
pub(crate) async fn begin(ctx: &Arc<Ctx>, env: &str) -> Vec<(String, Res<HandoffResponse>)> {
    let mut tried = vec![];
    while let Some(first) = ctx.store.read(|s| waiting(s, env).next().cloned()) {
        let id = first.id;
        let begins = start(ctx, first.request, id.clone(), first.leave, true);
        let answer = Box::pin(begins).await;
        let next = ctx.store.update(|s| match &answer {
            // Somebody is on the environment again: it still waits.
            Ok(answer) if answer.waits => false,
            // The agent that is there has it already.
            Ok(_) => {
                s.fix_queue.retain(|q| q.id != id);
                false
            }
            Err(e) if for_now(e) => {
                let why = (!unheard(e)).then(|| e.code.to_lowercase());
                if let Some(q) = s.fix_queue.iter_mut().find(|q| q.id == id) {
                    q.why = why;
                }
                false
            }
            Err(e) => {
                // Taken back meanwhile, it left as the person's.
                if waiting(s, env).any(|q| q.id == id) {
                    leave(s, &id, Some(e.code.to_lowercase()));
                }
                true
            }
        });
        tried.push((id, answer));
        if !next {
            break;
        }
    }
    tried
}

/// Goes on with the queues a restart of the worker found.
pub(crate) fn resume(ctx: &Arc<Ctx>) {
    let waits = |q: &&QueuedFix| q.left_at_ms.is_none();
    let all: BTreeSet<String> = ctx.store.read(|s| {
        let queue = s.fix_queue.iter().filter(waits);
        queue.map(|q| q.environment_id.clone()).collect()
    });
    for env in all {
        follow(ctx, &env);
    }
}

/// Starts what waits in an environment, one after the other, for as long as something waits there.
pub(crate) fn follow(ctx: &Arc<Ctx>, env: &str) {
    let key = format!("queue:{env}");
    if !ctx.busy.lock().unwrap().insert(key.clone()) {
        return;
    }
    let (ctx, its) = (ctx.clone(), env.to_owned());
    tokio::spawn(crate::in_use::about(env, async move {
        let env = its;
        loop {
            tokio::time::sleep(ctx.secs(LOOK_SECONDS)).await;
            if ctx.store.read(|s| is_free(s, &env)) {
                let one = STARTING.lock().await;
                // Another may have started, or the person taken it back, while this one waited.
                let tried = match ctx.store.read(|s| is_free(s, &env)) {
                    true => begin(&ctx, &env).await,
                    false => vec![],
                };
                drop(one);
                if tried.last().is_some_and(|(_, answer)| answer.is_err()) {
                    tokio::time::sleep(ctx.secs(AGAIN_SECONDS)).await;
                }
            }
            // Whoever puts one after this finds no key, and follows it.
            let mut busy = ctx.busy.lock().unwrap();
            if ctx.store.read(|s| waiting(s, &env).next().is_none()) {
                busy.remove(&key);
                return;
            }
        }
    }));
}
