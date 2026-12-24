//! What the person writes in the chat of a fix, wherever they write it: this machine's page, the whole
//! chat or iii cloud. Words that ask for the fix of another deployment begin that one, in its
//! turn, as they do on the page (`minichat::send`). The harness asks before each step of a turn
//! (`harness::hook::on-pre-generate`), so this worker reads the words before the agent does, and tells
//! it that they are not for it; or, when they answer whether a fix goes on, who takes it from there. It
//! is asked of every step of the chats of fixes, and, of any other conversation, of the first step of a
//! turn when a message there begins by asking for a fix, or with the note that the chat is about the
//! person's work (`first_steps`): the words mean the same in every chat of theirs. No other conversation
//! calls this worker or waits for it, and a side chat is never read.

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
use crate::handoff::{
    ask_text, env_values, failed_of, first_text, is_ours, is_sent, named, on_deployment,
};
use crate::minichat::{FIX, asks_to_fix, numbers};
use crate::queue::{self, now_ms};
use crate::types::*;

const HOOK_FN: &str = "harness::hook::on-pre-generate";
/// Private: the harness calls it.
pub const HEARD_FN: &str = "iii-cloud::on-pre-generate";
/// Private too: the same hook, of a conversation that is no fix's.
pub const FIRST_FN: &str = "iii-cloud::on-first-step";
/// How long a step may wait for this worker: past it, the agent gets the words as they are.
const TIMEOUT_MS: u64 = 3_000;
/// What reading the chat and iii cloud may take of it. Nothing is waited for once the fix is in line, so
/// the harness never gives up on words that were taken.
const READS: Duration = Duration::from_millis(2_000);
/// How far back the words of this step are looked for.
const TAIL: u32 = 12;

pub fn register(iii: &IIIClient, ctx: &Arc<Ctx>) {
    tokio::spawn(listen(iii.clone(), ctx.store.chats()));
    let first = ctx.clone();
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
    iii.register_function(
        FIRST_FN,
        RegisterFunction::new_async(move |step: Value| {
            let ctx = first.clone();
            async move { Ok::<Value, Error>(before_first_step(&ctx, &step).await) }
        })
        .request_format(json!({ "type": "object" }))
        .response_format(json!({
            "type": "object",
            "properties": { "decision": { "type": "string" }, "mutations": { "type": "object" } },
        }))
        .description("Internal: the harness asks before the first step of a turn whose conversation has a message that asks for a fix; the person's words that ask for the fix of a failed deployment of a project of this machine begin it, as its button does.")
        .metadata(json!({ "internal": true })),
    );
}

/// The turns of the other conversations that this worker is asked about, by what is in them: the harness
/// looks, and calls nobody for the rest.
fn first_steps() -> Value {
    let begins = |with: &str| json!({ "@.text": { "$prefix": with } });
    let capital = |word: &str| {
        let mut letters = word.chars();
        let first = letters.next().into_iter().flat_map(char::to_uppercase);
        first.chain(letters).collect::<String>()
    };
    let words = FIX.iter().flat_map(|w| [begins(w), begins(&capital(w))]);
    let words: Vec<Value> = words.chain([begins(ABOUT)]).collect();
    json!({
        "input.step": { "$eq": 0 },
        "input.depth": { "$eq": 0 },
        "input.generate.messages": { "$any": {
            "@.role": { "$eq": "user" },
            "@.content": { "$any": { "$or": words } },
        } },
    })
}

/// How the note on top of a message begins that says what of the person's work the chat is about.
const ABOUT: &str = "<iii-context ";

/// Listens to the chats of the fixes that there are, and to no other: a hook that names no session is
/// asked of every one.
async fn listen(iii: IIIClient, mut chats: tokio::sync::watch::Receiver<BTreeSet<String>>) {
    let args = json!({ "input": [], "timeout_ms": TIMEOUT_MS, "on_error": "fail_open" });
    let others = Source::function(HOOK_FN).args(args).filters(first_steps());
    let _others = iii.observe(others, FIRST_FN);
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

/// The answer to the hook of a step of the chat of a fix.
pub async fn before_step(ctx: &Arc<Ctx>, step: &Value) -> Value {
    answer(notes(ctx, step).await)
}

/// The answer to the hook of the first step of a turn in any other conversation.
pub async fn before_first_step(ctx: &Arc<Ctx>, step: &Value) -> Value {
    answer(elsewhere(ctx, step).await)
}

fn answer(notes: Option<Vec<String>>) -> Value {
    let notes = notes.unwrap_or_default();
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
    let new = new_words(ctx, session, until).await?;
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
    notes.push(tell(only));
    Some(notes)
}

/// What the agent does with words that were not for it.
fn tell(only: bool) -> String {
    let then = match only {
        true => "Then end your turn.",
        false => "Then go on with what you were doing.",
    };
    format!(
        "Tell the person so in one short sentence, in the language they write in. Do nothing else about it: read, change and send nothing for it, and ask for no OK. {then}"
    )
}

/// What was sent to a chat since its agent last spoke: before that, an earlier step heard it.
async fn new_words(ctx: &Ctx, session: &str, until: Instant) -> Option<Vec<Value>> {
    let asked = json!({ "session_id": session, "limit": TAIL });
    let tail = ctx.plat.call("session::messages-tail", asked);
    let tail = timeout_at(until, tail).await.ok()?.ok()?;
    let new = tail["messages"].as_array()?.iter().rev();
    let new = new.take_while(|entry| entry["message"]["role"] != "assistant");
    let mut new: Vec<Value> = new.filter(|entry| is_sent(entry)).cloned().collect();
    new.reverse();
    Some(new)
}

/// What the agent of a conversation that is no fix's is told of the words that ask for one: it would look
/// for the code in the person's folder (D-215).
async fn elsewhere(ctx: &Arc<Ctx>, step: &Value) -> Option<Vec<String>> {
    let session = step["session_id"].as_str()?;
    let first = step["step"].as_u64() == Some(0) && step["depth"].as_u64() == Some(0);
    let of_a_fix = || ctx.store.chats().borrow().contains(session);
    if !first || ctx.linked.here().is_empty() || of_a_fix() {
        return None;
    }
    let until = Instant::now() + READS;
    let new = new_words(ctx, session, until).await?;
    let mut notes = vec![];
    for entry in new.iter().filter(|entry| is_typed(entry)) {
        let text = first_text(&entry["message"]);
        if !asks_to_fix(iii_activity::without_context(&text))
            || !is_the_persons(ctx, session, false, until).await
        {
            continue;
        }
        if let Some(what) = of_a_project(ctx, &text, until).await {
            notes.push(what);
        }
    }
    let only = notes.len() == new.len();
    if !notes.is_empty() {
        notes.push(tell(only));
    }
    Some(notes)
}

/// Whether the person opened a conversation, in the Console, the app, a terminal or iii cloud, and it is no
/// side chat. By what the harness keeps of where it came from, never by what it says: in one that a channel, a
/// schedule, a webhook, another worker or an agent opened, the words may be anybody's, and its fix would go by
/// what a fix may do. Not when it can't be told now. The chat `of_a_fix` this worker opens says nothing of it.
async fn is_the_persons(ctx: &Ctx, session: &str, of_a_fix: bool, until: Instant) -> bool {
    let chat = json!({ "session_id": session });
    let chat = timeout_at(until, ctx.plat.call("session::get", chat));
    let Ok(Ok(chat)) = chat.await else {
        return false;
    };
    let kept = &chat["meta"]["metadata"];
    let from = &kept["activity_context"];
    let opened = match from["started_from"].as_str() {
        // iii cloud's own names what they asked for there.
        Some("cloud") => true,
        // With a reference, an agent or a worker opened it.
        Some("chat" | "terminal" | "console") => of_a_fix || from["started_from_ref"].is_null(),
        Some(_) => false,
        None => of_a_fix,
    };
    opened && !kept["side_chat_of"].is_string()
}

/// The person's words, in no fix's chat, ask for the fix of a failed deployment: it begins, as with its
/// button, when they say without doubt which one it is. What to tell them of it; `None` when the words
/// are of something else, as an issue of the code.
async fn of_a_project(ctx: &Arc<Ctx>, message: &str, until: Instant) -> Option<String> {
    let text = iii_activity::without_context(message);
    let numbers = numbers(text);
    let (first, lower) = (*numbers.first()?, text.to_lowercase());
    let of_the_cloud = ["deploy", "implanta", "iii cloud"]
        .iter()
        .any(|w| lower.contains(w));
    let mut here = ctx.linked.here();
    here.retain(|link| !link.other_repository && link.path.is_some());
    here.sort_by(|a, b| a.cloud_project_id.cmp(&b.cloud_project_id));
    here.dedup_by(|a, b| a.cloud_project_id == b.cloud_project_id);
    let all = here.clone();
    here.retain(|link| {
        let names = [&link.cloud_project_name, &link.cloud_project_slug];
        names.iter().any(|name| says(&lower, &name.to_lowercase()))
    });
    if here.is_empty()
        && let Some(card) = card_of(message)
    {
        for link in &all {
            if let Some(path) = &link.path
                && crate::fix::project_at(ctx, path).await.as_deref() == Some(card)
            {
                here.push(link.clone());
            }
        }
    }
    if here.is_empty() && of_the_cloud && all.len() == 1 {
        here = all.clone();
    }
    let list = |links: &[LinkedHere]| {
        let names = links.iter().map(|link| link.cloud_project_name.as_str());
        names.collect::<Vec<_>>().join(", ")
    };
    let took = "The worker iii-cloud read the person's message above: it asks for the fix of a deployment in iii cloud.";
    let which = |why: &str| {
        format!(
            "{took} Nothing began: {why} Ask them to write which one it is, as in \"Fix #{first} of {}\", and look for it in no folder.",
            all.first()
                .map_or("the project", |link| &link.cloud_project_name)
        )
    };
    if here.is_empty() {
        let why = format!(
            "it names none of the projects this machine has ({}).",
            list(&all)
        );
        return (of_the_cloud && !all.is_empty()).then(|| which(&why));
    }
    let places = ctx.linked.environments();
    let of = |id: &Option<String>| {
        here.iter()
            .find(|link| Some(&link.cloud_project_id) == id.as_ref())
    };
    let looks = places.iter().filter_map(|(team, place)| {
        let link = of(&place.cloud_project_id)?;
        let numbers = &numbers;
        Some(async move {
            let (failed, read) = failed_of(ctx, team, &place.environment_id, numbers).await;
            (link, place, failed, read)
        })
    });
    let looks = timeout_at(until, futures_util::future::join_all(looks)).await;
    let read = looks
        .as_ref()
        .is_ok_and(|all| all.iter().all(|(.., read)| *read));
    let failed = looks.iter().flatten().flat_map(|(link, place, failed, _)| {
        failed
            .iter()
            .map(move |(id, number)| (*link, *place, id, *number))
    });
    let failed: Vec<_> = failed.collect();
    let (link, place, id, number) = match failed.as_slice() {
        [one] => *one,
        [] if !of_the_cloud => return None,
        [] if !read => {
            return Some(format!(
                "{took} iii cloud can't be read now, so nothing began, and this machine can't tell whether that deployment is there. They can ask again in a moment, or press \"Fix with your agent\" on it."
            ));
        }
        [] => {
            return Some(format!(
                "{took} iii cloud was read just now: {} has no failed deployment with that number, so nothing began.",
                list(&here)
            ));
        }
        _ => return Some(which("more than one failed deployment is what it says.")),
    };
    let request = HandoffRequest {
        kind: HandoffKind::DeployFix,
        deployment_id: Some(id.clone()),
        target: Some(HandoffTarget {
            path: link.path.clone()?,
            cloud_project_id: link.cloud_project_id.clone(),
            environment_id: place.environment_id.clone(),
            project_id: None,
        }),
        text: Some(crate::run::redact(text.trim(), &env_values(ctx))),
        context: Some(on_deployment(id, None)),
        ..Default::default()
    };
    let what = format!(
        "The fix of #{number} of {} · {}",
        place.project, place.environment
    );
    let place = in_line(ctx, &request, Some(number), &what, false);
    Some(format!("{took} {place}"))
}

/// Whether the words have this name, whole: "shop" is not in "shop-api".
fn says(text: &str, name: &str) -> bool {
    let of_a_name = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    let whole = |(at, _): (usize, &str)| {
        !text[..at].ends_with(of_a_name) && !text[at + name.len()..].starts_with(of_a_name)
    };
    !name.is_empty() && text.match_indices(name).any(whole)
}

/// The machine's project on the card the person chose, from the note on top of their message.
fn card_of(message: &str) -> Option<&str> {
    let note = message.strip_prefix(ABOUT)?.split_once('>')?.0;
    let (_, id) = note.split_once("project=\"")?;
    Some(id.split_once('"')?.0)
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
    let session = h.agent.session_id.as_deref()?;
    if !asks_to_fix(text) || !is_the_persons(ctx, session, true, until).await {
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
    // The words go with it as from the page: they are the person's, and its sending asks for their OK.
    let request = HandoffRequest {
        text: Some(ask_text(ctx, h, None, Some(&place), text)),
        context: Some(place),
        ..request
    };
    let place = in_line(ctx, &request, number, &what, true);
    Some(format!("{took} {place}"))
}

/// Puts the fix a request asks for in its line, unless it is there already. What to say of it. `here`: in
/// the chat of a fix of the same environment, whose turn goes before it.
fn in_line(
    ctx: &Arc<Ctx>,
    request: &HandoffRequest,
    number: Option<u64>,
    what: &str,
    here: bool,
) -> String {
    let env = request.target.as_ref().map_or("", |t| &t.environment_id);
    let there = ctx.store.read(|s| {
        let of = |x: &&Handoff| x.environment_id == env && x.deployment_id == request.deployment_id;
        let up = |x: &Handoff| x.fix.as_ref().is_some_and(|fix| fix.up.is_some());
        let ready = s.ready_fixes.iter().filter(of).any(|x| !up(x));
        let works = s.in_line(env).filter(of).is_some_and(crate::fix::at_work);
        (ready, works)
    });
    match there {
        (true, _) => {
            return format!("{what} is ready already, and waits for them to deploy it.");
        }
        (_, true) => return format!("{what} has an agent on it already."),
        _ => {}
    }
    let press = Leave {
        at_ms: now_ms(),
        ..Leave::default()
    };
    let ahead = ctx.store.update(|s| {
        let id = queue::put(s, env, &new_id(), (request, number), &press);
        let place = queue::waiting(s, env).position(|q| q.id == id);
        let busy = !here && queue::ahead(s, env).is_some();
        place.unwrap_or_default() + usize::from(busy)
    });
    queue::follow(ctx, env);
    let place = match ahead {
        1.. => format!("waits in line, after {ahead} other"),
        0 if here => "is next in line, and begins by itself once this turn is over".to_owned(),
        0 => "begins now, with an agent and a copy of the code of its own: they see it on the iii cloud page and in iii cloud".to_owned(),
    };
    format!("{what} {place}. What was ready to deploy stays ready.")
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

#[cfg(test)]
mod tests {
    use super::*;
    use iii_filter::{Doc, Filter};

    /// The harness asks this worker about the first step of a turn whose conversation has words that ask for
    /// a fix, or is about the person's work. Of the others it asks nothing, so nothing of theirs waits.
    #[test]
    fn only_a_conversation_that_asks_for_a_fix_is_asked_about() {
        let filter = Filter::parse(&first_steps()).expect("the engine takes it");
        let asked = |role: &str, text: &str, step: u64, depth: u64| {
            let said = |role: &str, text: &str| json!({ "role": role, "content": [{ "type": "text", "text": text }] });
            let messages = [
                said("user", "Hello"),
                said("assistant", "Fix?"),
                said(role, text),
            ];
            let input = json!({
                "session_id": "talk", "step": step, "depth": depth,
                "generate": { "messages": messages },
            });
            filter.matches(&Doc {
                input: Some(&input),
                ..Doc::default()
            })
        };
        for text in [
            "Conserte o deploy #9 da loja-api, por favor.",
            "fix #9 of the shop",
            "Fa\u{e7}a a corre\u{e7}\u{e3}o do #9",
            "<iii-context scope=\"company\">\nx\n</iii-context>\n\nIt is there. Fix #9.",
        ] {
            assert!(asked("user", text, 0, 0), "{text}");
            assert!(
                !asked("user", text, 1, 0) && !asked("user", text, 0, 1),
                "{text}"
            );
            assert!(!asked("assistant", text, 0, 0), "{text}");
        }
        for text in ["Write the page of prices", "What is #9?", ""] {
            assert!(!asked("user", text, 0, 0), "{text}");
        }
    }

    #[test]
    fn a_name_is_said_whole() {
        assert!(says("conserte o #9 da loja-api.", "loja-api"));
        for (text, name) in [
            ("da loja-api", "loja"),
            ("workshop", "shop"),
            ("", "shop"),
            ("x", ""),
        ] {
            assert!(!says(text, name), "{name} in {text}");
        }
    }
}
