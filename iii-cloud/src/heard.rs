//! What the person writes in the chat of a fix, wherever they write it: this machine's page, the whole
//! chat or iii cloud. Words that ask for the fix of another deployment begin that one, in its
//! turn, as they do on the page (`minichat::send`). "Deploy the fix", typed there, is the press of the
//! button of that very fix, and this worker makes it: its agent has no such power, and nothing it reads
//! or writes can ask for it (`its_own_fix`). The harness asks before each step of a turn
//! (`harness::hook::on-pre-generate`), so this worker reads the words before the agent does, and tells
//! it that they are not for it; when they answer whether a fix goes on, who takes it from there; and, for
//! anything else they write, what became of its work since it last knew (`crate::stand`). It
//! is asked of every step of the chats of fixes, and, of any other conversation, of the first step of a
//! turn when a message there begins by asking for a fix, to put one live or to publish the person's commits
//! (`crate::publish`), or with the note that the chat is about the person's work (`first_steps`): the words
//! mean the same in every chat of theirs. In a conversation that they did not open, or that is a side chat, those
//! words begin nothing, and its agent hears where they do (`of_the_persons_screen`). No other conversation calls this
//! worker or waits for it: how the person's work goes live is in the prompt of every one (`way`).

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use iii_activity::{ExecutionContext, with_context};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, ObserverHandle, RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::time::{Instant, timeout_at};

use crate::check::Selected;
use crate::ctx::{Ctx, new_id};
use crate::handoff::{
    ask_text, env_values, failed_of, first_text, is_a_word, is_ours, is_sent, named, on_deployment,
};
use crate::minichat::{FIX, LIVE, asks_to_fix, asks_to_go_live, numbers};
use crate::power::Caller;
use crate::publish::Told;
use crate::queue::{self, now_ms};
use crate::stand::At;
use crate::store::{Listens, State};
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
/// The control plane keeps what waits for the person, and decides who puts a fix live.
const WAITS_FN: &str = "control-plane::attention::list";
/// The press of a ready fix's button by the words of its own chat, which only this worker may bring it.
const PUT_LIVE_FN: &str = "control-plane::attention::put_live";
/// What a step of a chat may take with the press in it. A refusal that comes later is on the screens, as one of the
/// button is.
const PRESSES: Duration = Duration::from_millis(2_600);
/// How long a fix that its own turn hid takes to be seen ready again.
const SEEN_AGAIN: Duration = Duration::from_millis(250);
/// Who runs the hooks, and knows who typed what a turn took in.
const HARNESS: &str = "harness";
/// What the id of a ready fix begins with there.
const FIX_ITEM: &str = "control-plane:fix:";
/// The most that waits is read at once.
const WAITS_MAX: u32 = 500;
/// How much of the person's words says which language they are in.
const WORDS_MAX: usize = 80;

pub fn register(iii: &IIIClient, ctx: &Arc<Ctx>) {
    tokio::spawn(listen(iii.clone(), ctx.store.listens()));
    let first = ctx.clone();
    let ctx = ctx.clone();
    iii.register_function(
        HEARD_FN,
        RegisterFunction::new_async(move |step: Value| {
            let ctx = ctx.clone();
            let step = as_the_harness_says(step, &Caller::now());
            async move { Ok::<Value, Error>(before_step(&ctx, &step).await) }
        })
        .request_format(json!({ "type": "object" }))
        .response_format(json!({
            "type": "object",
            "properties": { "decision": { "type": "string" }, "mutations": { "type": "object" } },
        }))
        .description("Internal: the harness asks before each step of a chat; in the chat of a fix, the person's words that ask for the fix of another deployment begin that one, the answer about a risk says what comes next, and its agent hears where its work stands. There, and in a conversation in which this worker spoke of a project, the agent hears which of the person's commits are not live.")
        .metadata(json!({ "internal": true })),
    );
    iii.register_function(
        FIRST_FN,
        RegisterFunction::new_async(move |step: Value| {
            let ctx = first.clone();
            let step = as_the_harness_says(step, &Caller::now());
            async move { Ok::<Value, Error>(before_first_step(&ctx, &step).await) }
        })
        .request_format(json!({ "type": "object" }))
        .response_format(json!({
            "type": "object",
            "properties": { "decision": { "type": "string" }, "mutations": { "type": "object" } },
        }))
        .description("Internal: the harness asks before the first step of a turn whose conversation has a message that asks for a fix, to put one live or to publish commits; the person's words that ask for the fix of a failed deployment of a project of this machine, or to publish their commits, begin it, as its button does, and the agent is told which ready fix they ask to put live.")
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
    // A filter takes 64 clauses. The first letters say if it is worth to ask, and the words are read here.
    let words: BTreeSet<String> = FIX
        .iter()
        .chain(LIVE)
        .map(|w| w.chars().take(4).collect::<String>())
        .flat_map(|w| [capital(&w), w])
        .collect();
    let words = words.iter().map(|w| begins(w));
    let words: Vec<Value> = words.chain([begins(ABOUT), begins(SIGNED)]).collect();
    json!({
        "input.step": { "$eq": 0 },
        "input.depth": { "$eq": 0 },
        "input.generate.messages": { "$any": {
            "@.role": { "$eq": "user" },
            "@.content": { "$any": { "$or": words } },
        } },
    })
}

/// How a message of Slack's begins, with who wrote it: what it asks for is after that ([`said`]).
const SIGNED: &str = "<@";
/// The words that say it is a deployment, and no issue of the code.
const OF_THE_CLOUD: &[&str] = &["deploy", "implanta", "iii cloud"];
/// The words that say it is a fix, and nothing else that goes live.
pub(crate) const OF_A_FIX: &[&str] = &["fix", "consert", "corre"];

/// How the note on top of a message begins that says what of the person's work the chat is about.
const ABOUT: &str = "<iii-context ";

/// Listens to the chats of the fixes that there are, and to no other: a hook that names no session is
/// asked of every one. And keeps the way in the prompt of the conversations.
async fn listen(iii: IIIClient, mut listens: tokio::sync::watch::Receiver<Listens>) {
    let args = json!({ "input": ["by_person"], "timeout_ms": TIMEOUT_MS, "on_error": "fail_open" });
    let others = Source::function(HOOK_FN).args(args).filters(first_steps());
    let _others = iii.observe(others, FIRST_FN);
    let mut now = Listens::default();
    let (mut steps, mut tells) = (None, None);
    loop {
        let next = listens.borrow_and_update().clone();
        if next.chats != now.chats {
            observe(&iii, &mut steps, steps_of(&next), HEARD_FN);
        }
        if way(&next) != way(&now) {
            // The harness puts it in the prompt by itself, and calls no target for it.
            let of = way(&next).map(|(args, to)| Source::function(HOOK_FN).args(args).filters(to));
            observe(&iii, &mut tells, of, FIRST_FN);
        }
        now = next;
        if listens.changed().await.is_err() {
            return;
        }
    }
}

/// Observes `source` in the place of what `kept` does.
fn observe(iii: &IIIClient, kept: &mut Option<ObserverHandle>, source: Option<Source>, by: &str) {
    let next = source.map(|source| iii.observe(source, by));
    if let Some(before) = std::mem::replace(kept, next) {
        // Its answer comes from the engine, which may be away.
        tokio::spawn(async move { before.dispose().await });
    }
}

/// Every step of the chats that are heard. Of it this worker needs only the ids, and who typed the words.
fn steps_of(to: &Listens) -> Option<Source> {
    let args = json!({
        "sessions": to.chats, "input": ["by_person"], "timeout_ms": TIMEOUT_MS, "on_error": "fail_open",
    });
    (!to.chats.is_empty()).then(|| Source::function(HOOK_FN).args(args))
}

/// The most that a set of a filter takes.
const SET_MAX: usize = 256;

/// How what the person did goes live ([`crate::publish::HOW`]), in the prompt of every conversation of a machine that
/// has a project of iii cloud. It was told only to a turn whose words began as if they asked for it, and a person has any
/// words ("Terminei a página, pode subir", "Pode fazer"): the agent pushed the code to production (D-279). Not in the chat
/// of a work, whose brief says how it sends what it did, nor to an agent that another one called. The args and the
/// filters of who observes the hook.
fn way(to: &Listens) -> Option<(Value, Value)> {
    let mut filters = json!({ "input.depth": { "$eq": 0 } });
    if !to.works.is_empty() {
        let works: Vec<&String> = to.works.iter().take(SET_MAX).collect();
        filters["input.session_id"] = json!({ "$nin": works });
    }
    let args = json!({ "inject_prompt": crate::publish::HOW, "on_error": "fail_open" });
    to.has_projects.then_some((args, filters))
}

/// Whether the person typed the words is the harness's to say. Of anybody else who calls this, an agent through the
/// harness too, it counts for nothing.
pub fn as_the_harness_says(mut step: Value, by: &Caller) -> Value {
    if !matches!(by, Caller::Relay(name) if name == HARNESS) {
        step["by_person"] = json!(false);
    }
    step
}

/// The answer to the hook of a step of the chat of a fix, or of a conversation in which this worker spoke of a project.
pub async fn before_step(ctx: &Arc<Ctx>, step: &Value) -> Value {
    let session = step["session_id"].as_str().unwrap_or_default();
    let of_a_fix = |s: &State| crate::store::chats_of_works(s).contains(session);
    answer(match ctx.store.read(of_a_fix) {
        true => notes(ctx, step).await,
        false => elsewhere(ctx, step).await,
    })
}

/// The answer to the hook of the first step of a turn in any other conversation.
pub async fn before_first_step(ctx: &Arc<Ctx>, step: &Value) -> Value {
    let session = step["session_id"].as_str().unwrap_or_default();
    // Every step of those is heard already.
    let heard = ctx.store.listens().borrow().chats.contains(session);
    answer(match heard {
        true => None,
        false => elsewhere(ctx, step).await,
    })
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
///
/// "Publish my commits" is heard here as in every other conversation of theirs: the work of this one takes the ones it
/// leaves out, or another begins ([`crate::publish`]).
async fn notes(ctx: &Arc<Ctx>, step: &Value) -> Option<Vec<String>> {
    let (session, turn) = (step["session_id"].as_str()?, step["turn_id"].as_str()?);
    let h = work_of(ctx, session)?;
    let now = Instant::now();
    let until = now + READS;
    let begins = step["step"].as_u64() == Some(0);
    let on_it = || crate::fix::hears_them(ctx, &h.id, Some(turn), begins);
    let Some((new, before)) = words_and_before(ctx, session, until).await else {
        // Whatever they wrote, its agent answers it now.
        if begins && step["by_person"] == true {
            on_it();
        }
        return None;
    };
    let on_the_page = ctx.live_words.lock().unwrap().get(session).cloned();
    let on_the_page = |entry: &Value| is_ours(entry) && on_the_page == Some(words_of(entry));
    let theirs = |entry: &&Value| is_typed(entry) || on_the_page(entry);
    let before = before.as_ref().map(words_of);
    let to_publish =
        |entry: &Value| crate::publish::asked(ctx, &words_of(entry), before.as_deref());
    let last = new.last().filter(theirs);
    let publishes = last.is_some_and(|last| to_publish(last).is_some());
    // Said at once, and not after what else is read below, which takes seconds: only what may be for another work, or
    // for the button of this one, waits to be known.
    let own = Own::of(ctx, &h);
    let for_its_agent = |entry: &Value| {
        let words = words_of(entry);
        let its = is_typed(entry) || is_ours(entry) && is_a_word(ctx, entry) && !on_the_page(entry);
        let another =
            || asks_to_fix(&words) && numbers(&words).iter().any(|n| !own.numbers.contains(n));
        its && order_of(&words, &own).is_none() && to_publish(entry).is_none() && !another()
    };
    let asks_only = h.agent.intent != Intent::Fix;
    let changes_it = |entry: &&Value| for_its_agent(entry) && !(is_ours(entry) && asks_only);
    if new.iter().any(|entry| changes_it(&entry)) {
        on_it();
    }
    let its_own = async || its_own_fix(ctx, &h, step, &new, (until, now + PRESSES)).await;
    let own = if publishes { None } else { its_own().await };
    if let Some(told) = own {
        return Some(vec![told, their_language(ctx, &new)]);
    }
    let mut left_to_it = false;
    let (mut notes, mut takes) = (vec![], vec![]);
    for entry in new.iter().filter(theirs) {
        let text = said(entry);
        if let Some(asked) = to_publish(entry) {
            let mut chat = match opened_from(ctx, session, true, until).await {
                Opened::Person(chat) => chat,
                by => {
                    notes.extend(where_it_is_done(ctx, &Asks::Publish, &by, &text, until).await);
                    continue;
                }
            };
            let project = project_of(ctx, &h).and_then(|(project, _)| project.cloud_project);
            chat.works_on = project.map(|project| project.id);
            match crate::publish::begin(ctx, &text, &asked, &chat, until).await {
                Some(Told::Says(what)) => notes.push(what),
                Some(Told::Takes(what)) => takes.push(what),
                None => left_to_it = true,
            }
        } else if is_typed(entry) {
            let text = iii_activity::without_context(&text);
            match other_fix(ctx, &h, text, until).await {
                Some(what) => notes.push(what),
                None => left_to_it = true,
            }
        }
    }
    if notes.is_empty() && !takes.is_empty() {
        on_it();
        return Some(takes);
    }
    // With nothing left out, they are the name of what its button puts live.
    if notes.is_empty()
        && publishes
        && let Some(told) = its_own().await
    {
        return Some(vec![told, their_language(ctx, &new)]);
    }
    if left_to_it || !takes.is_empty() {
        on_it();
    }
    if notes.is_empty() {
        let news = match new.iter().any(|entry| is_a_word(ctx, entry)) {
            true => {
                let chat = persons_chat(ctx, session, true, until);
                crate::stand::news(ctx, session, step, true, chat, until).await
            }
            false => None,
        };
        let mut notes: Vec<String> = news.into_iter().collect();
        let theirs = begins && new.iter().any(|entry| !is_ours(entry));
        if theirs
            && let answer = crate::fix::after_the_answer(ctx, &h, session)
            && let Ok(Some(told)) = timeout_at(until, answer).await
        {
            notes.extend([told, their_language(ctx, &new)]);
        }
        return (!notes.is_empty()).then_some(notes);
    }
    let only = begins && notes.len() == new.len();
    if only {
        let back = ctx.store.update(|s| {
            let mut all = s.handoffs.iter_mut().chain(&mut s.ready_fixes);
            let x = all.find(|x| x.id == h.id)?;
            set_aside(x, turn, &new);
            // It was taken for a message to its agent.
            let its = |fix: &Fix| fix.on_message.as_deref() == Some(turn);
            if !x.fix.as_deref().is_some_and(its) {
                return None;
            }
            *x = crate::fix::before_the_turn(x);
            if let Some(fix) = &mut x.fix {
                let before = fix.before_message.take();
                fix.before_message = before.and_then(|b| Some(*b.older?));
            }
            Some(x.agent.clone())
        });
        if let Some(agent) = back {
            crate::handoff::emit(ctx, &agent);
        }
    }
    notes.extend([tell(only), their_language(ctx, &new)]);
    notes.extend(takes);
    Some(notes)
}

/// The turn is not of the work of this fix: what it is, whether it is ready and what was said last of it stay as they
/// were.
fn set_aside(h: &mut Handoff, turn: &str, words: &[Value]) {
    let ids = words.iter().filter_map(|entry| entry["entry_id"].as_str());
    let ids: Vec<String> = ids.map(str::to_owned).collect();
    h.aside = Some(turn.to_owned());
    // The hook of a step may be asked twice.
    h.asides.retain(|id| !ids.contains(id));
    h.asides.extend(ids);
}

/// Which one "the language they write in" is, for every order that says so. The harness names none for a message as
/// short as "Deploy the fix", and the agent guessed it from the names of the projects (D-235): the reference is what
/// the person typed, on one short line, with no secret and nothing that a client put on top of it.
fn their_language(ctx: &Ctx, new: &[Value]) -> String {
    let secrets = env_values(ctx);
    let typed = new.iter().rev().filter(|entry| is_typed(entry));
    let mut words = typed.map(|entry| {
        let text = said(entry);
        let text = iii_activity::without_context(&text).trim();
        crate::moment::clean(text, &secrets, WORDS_MAX)
    });
    let says = |words: &String| !words.starts_with(ABOUT) && words.contains(char::is_alphabetic);
    let of = match words.find(says) {
        Some(words) => format!("the one of these words of theirs: “{words}”"),
        None => "the one you have written to them in".to_owned(),
    };
    format!(
        "The language they write in is the response language that the session context names. When it names none, it is {of}. Never take it from a name, as a project's, nor from this message, which is in English whoever they are."
    )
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

/// What was sent to a chat since its agent last spoke, as an earlier step heard what is before that; and the last thing
/// the person typed before it.
async fn words_and_before(
    ctx: &Ctx,
    session: &str,
    until: Instant,
) -> Option<(Vec<Value>, Option<Value>)> {
    let asked = json!({ "session_id": session, "limit": TAIL });
    let tail = ctx.plat.call("session::messages-tail", asked);
    let tail = timeout_at(until, tail).await.ok()?.ok()?;
    let all = tail["messages"].as_array()?;
    let spoke = |entry: &Value| entry["message"]["role"] == "assistant";
    let (before, new) = all.split_at(all.iter().rposition(spoke).map_or(0, |at| at + 1));
    let new = new.iter().filter(|entry| is_sent(entry)).cloned().collect();
    let mut before = before.iter().rev();
    let before = before.find(|entry| is_sent(entry) && is_typed(entry));
    Some((new, before.cloned()))
}

/// What the agent of a conversation that is no fix's is told of the words that ask for one, to put one live or to
/// publish the person's commits: it would look for the code in the person's folder (D-215), push it (D-243), or say
/// that nobody may. Of a project that this worker spoke of there, it hears which of their commits are not live too, and
/// of a work that they asked for there, where it stands: it answered both from memory (D-258, D-260).
/// In a conversation that is not theirs nothing begins, and it hears where that is done: this worker's silence sent the
/// code to production (D-269).
async fn elsewhere(ctx: &Arc<Ctx>, step: &Value) -> Option<Vec<String>> {
    let session = step["session_id"].as_str()?;
    let first = step["step"].as_u64() == Some(0);
    let known = || ctx.store.read(|s| s.talks.contains_key(session));
    if step["depth"].as_u64() != Some(0) || !(first || known()) {
        return None;
    }
    let until = Instant::now() + READS;
    let (new, before) = words_and_before(ctx, session, until).await?;
    let is_theirs = new.iter().any(is_typed);
    let news = async || {
        let chat = persons_chat(ctx, session, false, until);
        let told = crate::stand::news(ctx, session, step, false, chat, until);
        let told = if is_theirs { told.await } else { None };
        Some(told.into_iter().collect::<Vec<String>>())
    };
    if !first {
        return news().await;
    }
    let before = before.as_ref().map(said);
    let before = before.as_deref().map(iii_activity::without_context);
    let linked = !ctx.linked.here().is_empty();
    // `taken`: the messages with nothing else for the agent.
    let (mut notes, mut ready, mut taken) = (vec![], None, 0);
    for entry in new.iter().filter(|entry| is_typed(entry)) {
        let text = said(entry);
        let words = iii_activity::without_context(&text);
        let to_publish = crate::publish::asked(ctx, words, before);
        let to_fix = asks_to_fix(words) && linked;
        // To publish begins with the same words as to put live.
        let others = match &to_publish {
            Some(asked) => words.replace(&asked.sentence, ""),
            None => words.to_owned(),
        };
        let to_go_live = !to_fix && asks_to_go_live(&others);
        if !(to_publish.is_some() || to_fix || to_go_live) {
            continue;
        }
        let chat = match opened_from(ctx, session, false, until).await {
            Opened::Person(chat) => chat,
            _ if !linked => continue,
            by => {
                let asks = match (&to_publish, to_fix) {
                    (Some(_), _) => Asks::Publish,
                    (None, true) => Asks::Fix,
                    (None, false) => Asks::GoLive,
                };
                let told = where_it_is_done(ctx, &asks, &by, &text, until).await;
                ready = told.or(ready);
                continue;
            }
        };
        let told = notes.len();
        if let Some(asked) = &to_publish {
            let begins = crate::publish::begin(ctx, &text, asked, &chat, until).await;
            notes.extend(begins.map(Told::text));
        }
        if to_go_live {
            ready = to_put_live(ctx, &others, &chat, until).await;
        } else if to_fix {
            notes.extend(of_a_project(ctx, &text, session, until).await);
        }
        taken += usize::from(notes.len() > told && !to_go_live);
    }
    if notes.is_empty() && ready.is_none() {
        return news().await;
    }
    let only = taken == new.len();
    if !notes.is_empty() {
        notes.push(tell(only));
    }
    notes.extend(ready);
    if !notes.is_empty() {
        notes.push(their_language(ctx, &new));
    }
    Some(notes)
}

/// Whether the person opened a conversation, in the Console, the app, a terminal or iii cloud, and it is no
/// side chat. By what the harness keeps of where it came from, never by what it says: in one that a channel, a
/// schedule, a webhook, another worker or an agent opened, the words may be anybody's, and its fix would go by
/// what a fix may do. Not when it can't be told now. The chat `of_a_fix` this worker opens says nothing of it.
async fn is_the_persons(ctx: &Ctx, session: &str, of_a_fix: bool, until: Instant) -> bool {
    let chat = persons_chat(ctx, session, of_a_fix, until).await;
    chat.is_some()
}

/// The conversation, when it is the person's ([`is_the_persons`]).
async fn persons_chat(ctx: &Ctx, session: &str, of_a_fix: bool, until: Instant) -> Option<Chat> {
    match opened_from(ctx, session, of_a_fix, until).await {
        Opened::Person(chat) => Some(chat),
        Opened::Channel | Opened::Other => None,
    }
}

/// The conversation that a call comes from, when it is the person's: the chat of a work too, with its project.
pub(crate) async fn chat_of(ctx: &Ctx, session: &str, until: Instant) -> Option<Chat> {
    let work = work_of(ctx, session);
    let mut chat = persons_chat(ctx, session, work.is_some(), until).await?;
    let project = work.and_then(|h| project_of(ctx, &h));
    let project = project.and_then(|(project, _)| project.cloud_project);
    chat.works_on = project.map(|project| project.id);
    Some(chat)
}

/// How far back the words that began a turn are looked for, once its agent has made calls in it.
const OF_A_TURN: u32 = 200;

/// The last message that the person typed in a conversation, as it was sent. `None`: it can't be read now.
pub(crate) async fn last_typed(ctx: &Ctx, session: &str, until: Instant) -> Option<String> {
    let asked = json!({ "session_id": session, "limit": OF_A_TURN });
    let tail = ctx.plat.call("session::messages-tail", asked);
    let tail = timeout_at(until, tail).await.ok()?.ok()?;
    let mut all = tail["messages"].as_array()?.iter().rev();
    let last = all.find(|entry| is_sent(entry) && is_typed(entry))?;
    Some(said(last))
}

/// The work that goes on in this conversation.
fn work_of(ctx: &Ctx, session: &str) -> Option<Handoff> {
    ctx.store.read(|s| {
        let mut all = s.handoffs.iter().chain(&s.ready_fixes);
        all.find(|h| h.agent.session_id.as_deref() == Some(session))
            .cloned()
    })
}

/// What the harness says of a conversation that iii cloud opened, for the person.
const CLOUD: &str = "cloud";
/// What it says of one that a message in a channel opened.
const CHANNELS: [&str; 4] = ["slack", "telegram", "whatsapp", "email"];

/// What the words of a message ask for.
enum Asks {
    Fix,
    GoLive,
    Publish,
}

impl Asks {
    /// Whether the words alone say that it is of a deployment or of its fix, and not of the code or of another place.
    fn is_said(&self, words: &str) -> bool {
        let lower = words.to_lowercase();
        let says = |all: &[&str]| all.iter().any(|w| lower.contains(w));
        match self {
            Self::Fix => !numbers(words).is_empty() && says(OF_THE_CLOUD),
            Self::GoLive => says(OF_A_FIX),
            Self::Publish => true,
        }
    }
}

/// Who opened a conversation.
enum Opened {
    /// The person ([`is_the_persons`]).
    Person(Chat),
    /// Somebody who wrote in a channel.
    Channel,
    /// Something else, as a schedule, an agent or a side chat, or it can't be told now.
    Other,
}

/// A conversation that the person opened.
pub(crate) struct Chat {
    session: String,
    /// In iii cloud, and not on this machine.
    cloud: bool,
    /// The machine's project it is about.
    pub project: Option<String>,
    /// The iii cloud project that the work of this conversation is of, when it is the chat of one.
    pub works_on: Option<String>,
}

impl Chat {
    pub(crate) fn session(&self) -> &str {
        &self.session
    }

    /// Its session, when it is one of iii cloud: it is told only of what is shared with it.
    pub(crate) fn in_cloud(&self) -> Option<&str> {
        self.cloud.then_some(&self.session)
    }
}

/// Who opened the conversation.
async fn opened_from(ctx: &Ctx, session: &str, of_a_fix: bool, until: Instant) -> Opened {
    let chat = json!({ "session_id": session });
    let chat = timeout_at(until, ctx.plat.call("session::get", chat));
    let Ok(Ok(chat)) = chat.await else {
        return Opened::Other;
    };
    let kept = &chat["meta"]["metadata"];
    let context = &kept["activity_context"];
    let from = context["started_from"].as_str();
    if kept["side_chat_of"].is_string() || kept["parent_session_id"].is_string() {
        return Opened::Other;
    }
    if from.is_some_and(|from| CHANNELS.contains(&from)) {
        return Opened::Channel;
    }
    let opened = match from {
        // iii cloud's own names what they asked for there.
        Some(CLOUD) => true,
        // With a reference, an agent or a worker opened it.
        Some("chat" | "terminal" | "console") => of_a_fix || context["started_from_ref"].is_null(),
        Some(_) => false,
        None => of_a_fix,
    };
    if !opened {
        return Opened::Other;
    }
    Opened::Person(Chat {
        session: session.to_owned(),
        cloud: from == Some(CLOUD),
        project: kept["project_id"].as_str().map(str::to_owned),
        works_on: None,
    })
}

/// What the agent of a conversation that begins nothing is told of the words of a message; `None` when they are of
/// something else. In a channel they have to say it by themselves: whoever writes there is not to learn what this
/// machine has.
async fn where_it_is_done(
    ctx: &Ctx,
    asks: &Asks,
    by: &Opened,
    message: &str,
    until: Instant,
) -> Option<String> {
    let is_said = asks.is_said(iii_activity::without_context(message));
    let in_a_channel = matches!(by, Opened::Channel);
    let is_meant = is_said || !in_a_channel && is_of_this_machine(ctx, asks, message, until).await;
    is_meant.then(|| of_the_persons_screen(asks, by))
}

/// The words ask for what only the person begins: the fix of a deployment, to put one live, or to publish their
/// commits. In a conversation they did not open for it nothing begins, and its agent is told where that is done: it
/// would do it by itself, and what it pushes goes live with no OK (D-269), or answer with the function it was refused.
/// It is not told what this machine has: who writes there may be anybody.
fn of_the_persons_screen(asks: &Asks, by: &Opened) -> String {
    let on_the_screens = "in iii cloud or in Activity on the machine that has the project";
    // The same words begin it in a chat of theirs, which one on this machine may be too.
    let (here, theirs) = match by {
        Opened::Channel => (
            "this channel, whoever asks",
            "a conversation of theirs in iii cloud",
        ),
        _ => (
            "this conversation",
            "a new chat of theirs, in the Console or in iii cloud",
        ),
    };
    let (asks, button) = match asks {
        Asks::Fix => (
            "for the fix of a deployment",
            format!("the button that fixes it is on the deployment that failed, {on_the_screens}"),
        ),
        Asks::GoLive => (
            "to put a fix live",
            format!("the button that deploys it is on the fix, once it is ready, {on_the_screens}"),
        ),
        Asks::Publish => (
            "to publish commits",
            format!(
                "by the same words in {theirs}, or by “Publish with your agent” in the Console of the machine that has the project"
            ),
        ),
    };
    format!(
        "The worker iii-cloud read the message above: it asks {asks} in iii cloud, which is never done from {here}. Call no function for it. Answer with one short sentence, in the language they write in, that says where it is done: {button}. Say nothing of functions, permissions, policies or settings, and do nothing else about it."
    )
}

/// Whether the words mean a deployment that failed, or a fix that waits, though they say neither: "Fix #41 of Shop",
/// "Put it live". What can't be read now may be one, when they name its project.
async fn is_of_this_machine(ctx: &Ctx, asks: &Asks, message: &str, until: Instant) -> bool {
    let words = iii_activity::without_context(message);
    match asks {
        Asks::Publish => true,
        Asks::Fix => {
            let here = named_here(ctx, message).await;
            let (failed, read) = failed_here(ctx, &here, &numbers(words), until).await;
            !here.is_empty() && (!read || !failed.is_empty())
        }
        Asks::GoLive => {
            let waits = Waits::all(ctx, None, until).await;
            waits.is_some_and(|waits| !Waits::meant(ctx, &waits, words).is_empty())
        }
    }
}

/// A fix of this machine that waits for the person, as the control plane has it.
struct Waits {
    /// The item that is answered.
    id: String,
    /// "Fix #10 · production".
    name: String,
    /// What the screens call its project: the machine's own name, and iii cloud's when it is another.
    projects: Vec<String>,
    /// The person puts it live as it is. If not, they do something else to it first, on the screen.
    ready: bool,
    /// The deployment it is the fix of.
    about: Option<String>,
    environment: Option<String>,
    /// The environment and the commit that go.
    goes: Option<(String, String)>,
}

impl Waits {
    fn read(item: &Value, places: &[(String, crate::alerts::Place)]) -> Option<Self> {
        let id = item["id"].as_str().filter(|id| id.starts_with(FIX_ITEM))?;
        let of: Option<Value> = item["subject"]["value"]
            .as_str()
            .and_then(|of| serde_json::from_str(of).ok());
        let environment = of.as_ref().and_then(|of| of["environment"].as_str());
        let place = places
            .iter()
            .find(|(_, place)| Some(place.environment_id.as_str()) == environment);
        let mut projects = vec![];
        for name in [
            item["project"].as_str(),
            place.map(|(_, place)| place.project.as_str()),
        ] {
            if let Some(name) = name.filter(|name| !projects.iter().any(|p| p == name)) {
                projects.push(name.to_owned());
            }
        }
        let actions = item["actions"].as_array().into_iter().flatten();
        Some(Self {
            id: id.to_owned(),
            name: item["name"].as_str().or(item["title"].as_str())?.to_owned(),
            projects,
            ready: actions.into_iter().any(|a| a["id"] == "deploy"),
            about: of
                .as_ref()
                .and_then(|of| of["about"].as_str().map(str::to_owned)),
            environment: environment.map(str::to_owned),
            goes: environment
                .zip(of.as_ref().and_then(|of| of["commit"].as_str()))
                .map(|(environment, commit)| (environment.to_owned(), commit.to_owned())),
        })
    }

    /// Everything that waits, or, for a conversation of iii `cloud`, what is shared with it: the control plane reads it
    /// as that conversation. `None`: it does not say.
    async fn all(ctx: &Ctx, cloud: Option<&str>, until: Instant) -> Option<Vec<Self>> {
        let reader = ExecutionContext {
            session_id: cloud.map(str::to_owned),
            ..ExecutionContext::default()
        };
        let asked = json!({ "state": "open", "limit": WAITS_MAX });
        let asked = with_context(&reader, ctx.plat.call(WAITS_FN, asked));
        let open = timeout_at(until, asked).await.ok()?.ok()?;
        let places = ctx.linked.environments();
        let items = open["items"].as_array()?.iter();
        Some(items.filter_map(|i| Self::read(i, &places)).collect())
    }

    /// The work that is ready with the commit that goes.
    fn handoff(&self, s: &State) -> Option<String> {
        let (environment, commit) = self.goes.as_ref()?;
        let mut all = s.ready_fixes.iter().chain(&s.handoffs);
        let is_it = |h: &&Handoff| {
            let check = crate::kept::check(s, h).or_else(|| crate::fix::ready_by(s, h));
            h.environment_id == *environment && check.is_some_and(|c| c.commit == *commit)
        };
        all.find(is_it).map(|h| h.id.clone())
    }

    /// The ready ones that these words may mean.
    fn meant<'a>(ctx: &Ctx, all: &'a [Self], words: &str) -> Vec<&'a Self> {
        let (lower, numbered) = (words.to_lowercase(), numbers(words));
        let is_said = |name: &String| says(&lower, &name.to_lowercase());
        let mut known: Vec<String> = all.iter().flat_map(|w| w.projects.clone()).collect();
        known.extend(ctx.linked.here().into_iter().map(|l| l.cloud_project_name));
        let of_a_project = known.iter().any(is_said);
        let is_meant = |w: &&Self| {
            let number = numbers(&w.name);
            (numbered.is_empty() || number.iter().any(|n| numbered.contains(n)))
                && (!of_a_project || w.projects.iter().any(is_said))
        };
        let mut these: Vec<&Self> = all.iter().filter(|w| w.ready).filter(is_meant).collect();
        // "in production" says which only when more than one is left.
        let place = |w: &&Self| {
            let place = w.name.rsplit(" · ").next().unwrap_or_default();
            says(&lower, &place.to_lowercase())
        };
        if these.len() > 1 && these.iter().any(place) {
            these.retain(place);
        }
        these
    }

    fn says(&self) -> String {
        match self.projects.as_slice() {
            [] => format!("“{}”", self.name),
            [one] => format!("“{}” of {one}", self.name),
            [here, there, ..] => format!("“{}” of {here} ({there} in iii cloud)", self.name),
        }
    }
}

/// The person's words, in no fix's chat, ask to put a fix live. It is the press of its button, which the
/// control plane takes from the agent of their conversation: what the agent is told is which one that is, so
/// that it asks nothing when there is one and looks for nothing. `None` when the control plane does not say, or
/// when the words are of something else and no fix waits. A conversation of iii `cloud` hears only of what is
/// shared with it: the control plane reads it as that conversation.
async fn to_put_live(ctx: &Arc<Ctx>, words: &str, chat: &Chat, until: Instant) -> Option<String> {
    let cloud = chat.in_cloud();
    let waits = Waits::all(ctx, cloud, until).await?;
    let these = Waits::meant(ctx, &waits, words);
    for (_, place) in ctx.linked.environments() {
        let is_its = |w: &&Waits| w.environment.as_ref() == Some(&place.environment_id);
        if let Some(project) = place.cloud_project_id.as_ref()
            && these.iter().any(is_its)
        {
            crate::stand::spoke_of(ctx, chat.session(), project, None);
        }
    }
    for one in &these {
        if let Some(id) = ctx.store.read(|s| one.handoff(s)) {
            crate::stand::asked(ctx, chat.session(), &id, &one.says(), At::Ready);
        }
    }
    let (lower, numbered) = (words.to_lowercase(), numbers(words));
    let list = |all: &[&Waits]| all.iter().map(|w| w.says()).collect::<Vec<_>>().join("; ");
    let took = "The worker iii-cloud read the person's message above, and what waits for them.";
    let press = |id: &str| {
        format!(
            "control-plane::attention::respond {}",
            json!({ "item_id": id, "action_id": "deploy" })
        )
    };
    // The answer to the press comes while the deploy runs (D-234).
    let shows = match cloud {
        Some(_) => "My work in iii cloud",
        None => "Activity on this machine",
    };
    let told = format!(
        "{} If the answer is a refusal, say that it did not go, and why",
        going_live(shows)
    );
    Some(match these.as_slice() {
        [one] => format!(
            "{took} One fix is ready to go live: {}. If that is what they ask for, put it live now with {}: their words are the press of its button, so ask them nothing first and look for nothing else. Then {told}. If they name another project or fix, put nothing live, and say which one is ready.",
            one.says(),
            press(&one.id)
        ),
        [_, _, ..] => {
            let each: Vec<String> = these
                .iter()
                .map(|w| format!("{}: {}", w.says(), press(&w.id)))
                .collect();
            format!(
                "{took} {} fixes are ready to go live. {}. If their words say which, or say all of them, put those live now, each with its call, and {told}. If not, ask them which one, with the name of each and its project as they are here, and put nothing live before they answer.",
                these.len(),
                each.join("; ")
            )
        }
        [] => {
            let of_a_fix = OF_A_FIX.iter().any(|w| lower.contains(w));
            if !of_a_fix && numbered.is_empty() {
                return None;
            }
            let others: Vec<&Waits> = waits.iter().filter(|w| w.ready).collect();
            let first: Vec<&Waits> = waits.iter().filter(|w| !w.ready).collect();
            let mut there = vec![];
            if !others.is_empty() {
                there.push(format!("Ready: {}.", list(&others)));
            }
            if !first.is_empty() {
                there.push(format!(
                    "Waiting for them in Activity, for something else first: {}.",
                    list(&first)
                ));
            }
            there.extend(being_made(ctx, cloud.is_some()));
            if there.is_empty() {
                there.push(match cloud {
                    Some(_) => {
                        "No fix of what is shared with this conversation is ready.".to_owned()
                    }
                    None => "No fix is ready or being made.".to_owned(),
                });
            }
            let spoken_of = |number: u32, project: &str| {
                numbered.contains(&u64::from(number)) || says(&lower, &project.to_lowercase())
            };
            let way_out = match cloud {
                Some(_) => Some(ASK_FOR_ONE.to_owned()),
                None => to_be_fixed(ctx, &waits, spoken_of),
            };
            let (sentences, and) = match &way_out {
                Some(_) => ("two short sentences", ", and with how a fix begins"),
                None => ("one short sentence", ""),
            };
            there.extend(way_out);
            format!(
                "{took} The fix they ask to put live is not ready, so nothing went live. {} Say so in {sentences}, in the language they write in, with what there is{and}. Put nothing else live, begin no fix, and look for it nowhere.",
                there.join(" ")
            )
        }
    })
}

/// The words that put this ready work live, written in a conversation of theirs that is no fix's: the fewest that this
/// worker reads as the press of its button and of no other (`to_put_live`). `None`: the button is the only way.
pub(crate) async fn words_to_put_live(
    ctx: &Ctx,
    fix: &FixStatus,
    (project, environment): (&str, &str),
    cloud: Option<&str>,
    until: Instant,
) -> Option<String> {
    let waits = Waits::all(ctx, cloud, until).await?;
    let goes = Some((fix.environment_id.clone(), fix.commit.clone()?));
    let puts_it_live = |words: &String| {
        let of_a_press = crate::publish::asked(ctx, words, None).is_none()
            && !asks_to_fix(words)
            && asks_to_go_live(words);
        of_a_press
            && matches!(Waits::meant(ctx, &waits, words).as_slice(), [one] if one.goes == goes)
    };
    let all = [
        "Deploy it".to_owned(),
        format!("Deploy {project}"),
        format!("Deploy {project} in {environment}"),
    ];
    all.into_iter().find(puts_it_live)
}

/// What the agent says of a press that was taken: the answer to it comes when the deploy has only begun (D-234).
fn going_live(shows: &str) -> String {
    format!(
        "say in one short sentence, in the language they write in, what is going live now, by its name and its project, and that how it ends shows in {shows}. The answer comes when the deploy has only begun: it is not live yet and may still fail, so never say that it is live, done or completed, and quote no status."
    )
}

/// An agent is at it, or waits for the person's answer to go on.
fn is_being_made(h: &Handoff) -> bool {
    crate::fix::at_work(h) || crate::fix::asks_the_person(h)
}

/// The fixes that agents of this machine are at. iii cloud's own conversation is not told: this worker does not
/// know which projects are shared.
fn being_made(ctx: &Ctx, cloud: bool) -> Option<String> {
    let places = ctx.linked.environments();
    let made = ctx.store.read(|s| {
        let fixes = s.handoffs.iter().filter(|h| h.fix.is_some());
        let named = |h: &Handoff| {
            let number = crate::fix::number_of(s, h)?;
            let mut all = places.iter().map(|(_, place)| place);
            let place = all.find(|place| place.environment_id == h.environment_id)?;
            let asks = match crate::fix::asks_the_person(h) {
                true => ", which waits for their answer in its chat",
                false => "",
            };
            Some(format!(
                "the fix of #{number} of {} · {}{asks}",
                place.project, place.environment
            ))
        };
        let made = fixes.filter(|h| is_being_made(h));
        made.filter_map(named).collect::<Vec<_>>()
    });
    (!cloud && !made.is_empty()).then(|| format!("Still being made: {}.", made.join("; ")))
}

/// How a fix begins, for a conversation that is not told which deployments failed ([`being_made`]).
const ASK_FOR_ONE: &str = "No fix of a failed deployment begins by itself: the person begins one by writing its number and its project here, as in “fix #<number> of <project>”.";
/// How many of them the person is told of.
const FAILED_MAX: usize = 3;

/// The deployments that failed on this machine's projects, with no fix that is ready or on its way: with none to put
/// live, it is what the person can ask for next, and in which words ([`of_a_project`] takes them). The ones they
/// spoke of go `first`. Nothing begins by itself.
fn to_be_fixed(ctx: &Ctx, waits: &[Waits], first: impl Fn(u32, &str) -> bool) -> Option<String> {
    let here = begins_in(ctx);
    // The ones that have a fix, that is ready, being made or in line for it.
    let mut taken: BTreeSet<String> = waits.iter().filter_map(|w| w.about.clone()).collect();
    ctx.store.read(|s| {
        let made = s
            .handoffs
            .iter()
            .filter(|h| h.fix.is_some() && is_being_made(h));
        taken.extend(made.filter_map(|h| h.deployment_id.clone()));
        let in_line = s.fix_queue.iter().filter(|q| q.left_at_ms.is_none());
        taken.extend(in_line.filter_map(|q| q.request.deployment_id.clone()));
        let ready = s.ready_fixes.iter().filter_map(|h| h.fix.as_ref());
        taken.extend(ready.flat_map(|fix| fix.also.iter().cloned()));
    });
    let mut failed = ctx.linked.failed();
    failed.retain(|(place, id, _)| {
        let project = place.cloud_project_id.as_ref();
        let begins = here
            .iter()
            .any(|link| Some(&link.cloud_project_id) == project);
        begins && !taken.contains(id)
    });
    failed.sort_by_key(|(place, _, number)| !first(*number, &place.project));
    let (place, _, number) = failed.first()?;
    let words = format!("fix #{number} of {}", place.project);
    let all = failed.iter().take(FAILED_MAX);
    let all: Vec<String> = all
        .map(|(place, _, n)| format!("#{n} of {} · {}", place.project, place.environment))
        .collect();
    let more = match failed.len().saturating_sub(FAILED_MAX) {
        0 => String::new(),
        n => format!("; and {n} more"),
    };
    Some(format!(
        "Failed, and with no fix yet: {}{more}. Tell them which, and that writing “{words}” here, in these very words, is all it takes to begin that fix.",
        all.join("; ")
    ))
}

/// The projects of iii cloud that a work can begin in on this machine, each with a folder of its repository.
pub(crate) fn begins_in(ctx: &Ctx) -> Vec<LinkedHere> {
    let mut here = ctx.linked.here();
    here.retain(|link| !link.other_repository && link.path.is_some());
    here.sort_by(|a, b| a.cloud_project_id.cmp(&b.cloud_project_id));
    here.dedup_by(|a, b| a.cloud_project_id == b.cloud_project_id);
    here
}

/// Whether a text, in lowercase, names this project as iii cloud does.
pub(crate) fn is_named(lower: &str, link: &LinkedHere) -> bool {
    let names = [&link.cloud_project_name, &link.cloud_project_slug];
    names.iter().any(|name| says(lower, &name.to_lowercase()))
}

/// The ones whose folder is of these projects of the machine.
pub(crate) async fn filed_under(ctx: &Ctx, links: &[LinkedHere], ids: &[&str]) -> Vec<LinkedHere> {
    let mut there = vec![];
    for link in links {
        if let Some(path) = &link.path
            && let Some(id) = crate::fix::project_at(ctx, path).await
            && ids.contains(&id.as_str())
        {
            there.push(link.clone());
        }
    }
    there
}

/// The projects that begin work here which a message names, or the one of its card.
async fn named_here(ctx: &Ctx, message: &str) -> Vec<LinkedHere> {
    let lower = iii_activity::without_context(message).to_lowercase();
    let all = begins_in(ctx);
    let named = all.iter().filter(|link| is_named(&lower, link));
    let named: Vec<LinkedHere> = named.cloned().collect();
    match card_of(message) {
        Some(card) if named.is_empty() => filed_under(ctx, &all, &[card]).await,
        _ => named,
    }
}

/// A deployment that failed: the project, the place, its id and its number.
type Failed<'a> = (&'a LinkedHere, crate::alerts::Place, String, u64);

/// The failed deployments of these projects that have one of the numbers, and whether all could be read.
async fn failed_here<'a>(
    ctx: &Ctx,
    here: &'a [LinkedHere],
    numbers: &[u64],
    until: Instant,
) -> (Vec<Failed<'a>>, bool) {
    let looks = ctx.linked.environments().into_iter();
    let looks = looks.filter_map(|(team, place)| {
        let is_its =
            |link: &&LinkedHere| Some(&link.cloud_project_id) == place.cloud_project_id.as_ref();
        let link = here.iter().find(is_its)?;
        Some(async move {
            let (failed, read) = failed_of(ctx, &team, &place.environment_id, numbers).await;
            let failed = failed.into_iter();
            let failed = failed.map(|(id, number)| (link, place.clone(), id, number));
            (failed.collect::<Vec<_>>(), read)
        })
    });
    let looks = timeout_at(until, futures_util::future::join_all(looks)).await;
    let read = looks
        .as_ref()
        .is_ok_and(|all| all.iter().all(|(_, read)| *read));
    let failed = looks.into_iter().flatten().flat_map(|(failed, _)| failed);
    (failed.collect(), read)
}

/// The person's words, in no fix's chat, ask for the fix of a failed deployment: it begins, as with its
/// button, when they say without doubt which one it is. What to tell them of it; `None` when the words
/// are of something else, as an issue of the code.
async fn of_a_project(
    ctx: &Arc<Ctx>,
    message: &str,
    session: &str,
    until: Instant,
) -> Option<String> {
    let text = iii_activity::without_context(message);
    let numbers = numbers(text);
    let (first, lower) = (*numbers.first()?, text.to_lowercase());
    let of_the_cloud = OF_THE_CLOUD.iter().any(|w| lower.contains(w));
    let all = begins_in(ctx);
    let mut here = named_here(ctx, message).await;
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
    let (failed, read) = failed_here(ctx, &here, &numbers, until).await;
    if !failed.is_empty() || of_the_cloud {
        for link in &here {
            crate::stand::spoke_of(ctx, session, &link.cloud_project_id, None);
        }
    }
    let (link, place, id, number) = match failed.as_slice() {
        [one] => one,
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
    let place = in_line(ctx, (session, false), &request, Some(*number), &what);
    let then = "When it is ready it waits for them: it goes live only when they say so.";
    Some(format!("{took} {place} {then}"))
}

// --- "Deploy the fix", in the chat of that very fix --------------------------------------------------------

/// The words the person typed in the chat of a fix, when they ask to put it live: the press of its button, made here
/// and now, so that nothing its agent reads, writes or decides has a part in it (D-241). What the agent tells them of
/// it; `None` when the words are of something else, or for what the fix asked them.
///
/// It takes the harness's word that the person typed them, as every other press by words does, and an order that says
/// nothing else, as nobody reads it over: "Deploy is still failing" begins with the same word. In doubt nothing goes.
async fn its_own_fix(
    ctx: &Arc<Ctx>,
    h: &Handoff,
    step: &Value,
    new: &[Value],
    (reads, answers): (Instant, Instant),
) -> Option<String> {
    let (session, turn) = (step["session_id"].as_str()?, step["turn_id"].as_str()?);
    let on_the_page = ctx.live_words.lock().unwrap().get(session).cloned();
    let is_the_pages = |entry: &Value| is_ours(entry) && on_the_page == Some(words_of(entry));
    let theirs = |entry: &Value| is_typed(entry) || is_the_pages(entry);
    let last = new.last().filter(|entry| theirs(entry))?;
    let own = Own::of(ctx, h);
    let asks = |entry: &Value| order_of(&words_of(entry), &own);
    let mut order = asks(last)?;
    // Whatever else was asked with it is for its agent to do first.
    let alone = |entry: &Value| theirs(entry) && asks(entry) == Some(Order::This);
    if order == Order::This && !new.iter().all(alone) {
        order = Order::Unclear;
    }
    let begins = step["step"].as_u64() == Some(0);
    let of_it = |x: &&Handoff| x.agent.session_id.as_deref() == Some(session) && x.fix.is_some();
    // The turn of an earlier message ended a moment ago, and what it changed was not looked at yet.
    let on_another = |fix: &Fix| fix.on_message.as_deref().is_some_and(|on| on != turn);
    let unseen = begins
        && h.fix.as_deref().is_some_and(on_another)
        && !crate::fix::rests_ready(ctx, &crate::fix::before_the_turn(h)).await;
    // Its own turn hides a fix that was ready until these words are read.
    let rested = |x: &Handoff| match begins && !unseen {
        true => crate::fix::before_the_turn(x),
        false => x.clone(),
    };
    let is_ready = ctx.store.read(|s| {
        let mut kept = s.ready_fixes.iter().filter(of_it);
        let mut mine = s.handoffs.iter().filter(of_it);
        kept.any(|x| x.fix.as_ref().is_some_and(|fix| fix.up.is_none()))
            || mine.any(|x| x.went_up.is_none() && crate::fix::ready_by(s, &rested(x)).is_some())
    });
    let took = "The worker iii-cloud read the person's message above.";
    let name = &own.name;
    let button = "\"Deploy the fix\", in this chat, in Activity on this machine or in iii cloud";
    match order {
        Order::Another => {
            let this = match is_ready {
                true => format!("{name}, which is ready and did not go live"),
                false => format!("{name}, which is not ready"),
            };
            return Some(format!(
                "{took} It asks to put live another fix than this conversation's, so nothing went live. This conversation is of {this}. The other one goes live by its own button, in Activity on this machine or in iii cloud, or by the same words in its own chat or in a conversation of theirs that is no fix's. {TELL_BOTH}"
            ));
        }
        Order::Unclear if !is_ready => return None,
        Order::Unclear => {
            crate::fix::hears_them(ctx, &h.id, Some(turn), begins);
            return Some(format!(
                "{took} Nothing went live: it says more than to put this fix live, and only those words alone do that. {name} is ready. If that is what they ask for, tell them in one short sentence, in the language they write in, once this turn has ended, to press {button}, or to write only “Deploy the fix”. You never do it for them. Whatever else they wrote is yours to answer or to do, as always."
            ));
        }
        Order::This => {}
    }
    let by_them = step["by_person"] == true || is_the_pages(last);
    if !by_them || !is_the_persons(ctx, session, true, reads).await {
        return Some(format!(
            "{took} It asks to put {name} live, and nothing went live: this machine can't tell that the person typed it. Say so in one short sentence, in the language they write in, and that they press {button}. Do nothing else about it, and end your turn."
        ));
    }
    if !is_ready {
        return not_ready(ctx, h, name, step, reads).await;
    }
    if begins {
        ctx.store.update(|s| {
            for x in s.handoffs.iter_mut().filter(|x| of_it(&&**x)) {
                *x = rested(x);
                set_aside(x, turn, new);
            }
        });
    }
    let pressed = press(ctx, session, &numbers(&words_of(last)), answers).await;
    let then = "The press of its button was their own words: call nothing, and change, check and send nothing in this turn.";
    Some(match pressed {
        Pressed::Taken | Pressed::NoAnswerYet => format!(
            "{took} It is the press of the button of this conversation's fix, {name}, and the worker made it for them. {then} Now {} Then end your turn.",
            going_live("this chat, in Activity on this machine and in My work in iii cloud")
        ),
        Pressed::Refused(why) => format!(
            "{took} It is the press of the button of this conversation's fix, {name}, and it did not go: “{why}” {then} Tell them in one or two short sentences, in the language they write in, that it did not go live, why, and what to do. Then end your turn."
        ),
        Pressed::Which(all) => format!(
            "{took} More than one fix of this conversation is ready, so nothing went live: {all}. {then} Ask them in one short sentence, in the language they write in, to write which one, as in “Deploy the fix #<number>”. Then end your turn."
        ),
        Pressed::Nobody => format!(
            "{took} It asks to put {name} live, and nothing went live: this machine can't do it from the chat now. {then} Tell them in one short sentence, in the language they write in, to press the button on the iii cloud page. Then end your turn."
        ),
    })
}

/// The person writes this on the page, in the chat of `h`. What its turn may do when it is about putting its fix live,
/// or about publishing their commits: the message goes to the chat from this worker, and what they wrote is kept, for
/// the press, or the work that begins, to be theirs there too.
pub(crate) async fn on_the_page(ctx: &Ctx, h: &Handoff, text: &str) -> Option<Intent> {
    let session = h.agent.session_id.clone().filter(|_| h.fix.is_some())?;
    let publishes = crate::publish::asked(ctx, text, None).is_some();
    let is_order = || {
        let order = order_of(text, &Own::of(ctx, h));
        matches!(order, Some(Order::This | Order::Another))
    };
    let intent = match publishes && crate::publish::takes_more(h) {
        // Its agent brings the ones it left out.
        true => {
            let left = crate::publish::left_out(ctx, h).await;
            Some(match left.is_some_and(|left| !left.is_empty()) {
                true => Intent::Fix,
                false => Intent::Ask,
            })
        }
        false => (publishes || is_order()).then_some(Intent::Ask),
    };
    let mut words = ctx.live_words.lock().unwrap();
    match intent {
        Some(_) => words.insert(session, text.to_owned()),
        None => words.remove(&session),
    };
    intent
}

/// What somebody wrote, without what a screen or this worker puts around it.
fn words_of(entry: &Value) -> String {
    let text = said(entry);
    match is_ours(entry) {
        true => crate::minichat::person_text(&text),
        false => iii_activity::without_context(&text).to_owned(),
    }
}

/// A message, with the card that a screen puts on top of it. A channel signs one with who wrote it, before the words,
/// and puts what others said in the thread after them: the words are what the harness keeps as the person's.
fn said(entry: &Value) -> String {
    let text = first_text(&entry["message"]);
    match iii_activity::words_of_the_person(entry.get("origin")) {
        Some(words) if !is_ours(entry) => {
            let card = text.len() - iii_activity::without_context(&text).len();
            format!("{}{words}", &text[..card])
        }
        _ => text,
    }
}

const TELL_BOTH: &str = "Tell the person both in one or two short sentences, in the language they write in, call nothing for it, and end your turn.";

/// How a press by words ended, as far as it is known.
enum Pressed {
    Taken,
    /// It was asked for, and nobody refused it so far.
    NoAnswerYet,
    Refused(String),
    /// The fixes of this chat that are ready, when there is more than one and the words do not say which.
    Which(String),
    /// No control plane on this machine takes it.
    Nobody,
}

/// Presses the button of the ready fix of this chat: the commit that is ready now, and no other.
async fn press(ctx: &Arc<Ctx>, session: &str, numbered: &[u64], until: Instant) -> Pressed {
    let gone = || Pressed::Refused("It is not ready any more.".into());
    loop {
        let Ok(all) = timeout_at(until, crate::fix::list(ctx)).await else {
            return Pressed::Refused("This machine took too long to say what is ready.".into());
        };
        let mut ready = all;
        ready.retain(|f| f.session_id == session && f.state == FixState::Ready);
        if ready.len() > 1 && !numbered.is_empty() {
            let said = |f: &FixStatus| f.deployment_number.is_some_and(|n| numbered.contains(&n));
            ready.retain(said);
        }
        let asked = match ready.as_slice() {
            [] => return gone(),
            [one] => json!({ "handoff_id": one.handoff_id, "commit": one.commit }),
            many => {
                let name = |f: &FixStatus| match f.deployment_number {
                    Some(number) => format!("the fix of #{number}"),
                    None => "one that is of no deployment".to_owned(),
                };
                return Pressed::Which(many.iter().map(name).collect::<Vec<_>>().join("; "));
            }
        };
        // It goes on when nobody waits for its answer any more.
        let (plat, sent) = (ctx.plat.clone(), asked);
        let answer = tokio::spawn(async move { plat.call(PUT_LIVE_FN, sent).await });
        let answer = match timeout_at(until, answer).await {
            Err(_) => return Pressed::NoAnswerYet,
            Ok(Err(_)) => return Pressed::Nobody,
            Ok(Ok(Err(error))) => {
                tracing::warn!(%error, "a press by words was not taken");
                return Pressed::Nobody;
            }
            Ok(Ok(Ok(answer))) => answer,
        };
        if answer["status"] == "completed" {
            return Pressed::Taken;
        }
        let hidden = answer["reason"] == "not_ready" && Instant::now() + SEEN_AGAIN < until;
        if !hidden {
            let why = answer["message"].as_str().unwrap_or_default();
            return Pressed::Refused(crate::moment::clean(why, &env_values(ctx), 400));
        }
        tokio::time::sleep(SEEN_AGAIN).await;
    }
}

/// They ask for it before it is ready. Nothing is kept of it: they say it again, or press, when it is.
async fn not_ready(
    ctx: &Arc<Ctx>,
    h: &Handoff,
    name: &str,
    step: &Value,
    until: Instant,
) -> Option<String> {
    let took = "The worker iii-cloud read the person's message above.";
    if h.went_up.is_some() {
        let stands = timeout_at(until, crate::stand::of(ctx, h, step, until)).await;
        let stands = stands.ok().flatten();
        let stands = stands.unwrap_or_else(|| format!("{name} left already."));
        return Some(format!(
            "{took} It asks to put {name} live, and nothing new goes live. {stands} Tell them so in one short sentence, in the language they write in, call nothing for it, and end your turn."
        ));
    }
    // What it waits for is their answer, and that is what they are told (`fix::after_the_answer`).
    if crate::fix::asks_the_person(h) {
        return None;
    }
    let its = |x: &&Handoff| x.id == h.id && x.fix.as_ref().is_some_and(|f| f.on_message.is_some());
    if ctx.store.read(|s| s.handoffs.iter().any(|x| its(&x))) {
        let still = crate::fix::ON_MESSAGE;
        return Some(format!(
            "{took} It asks to put {name} live, and nothing went live: “{still}” What was ready is from before the message that they sent earlier. Tell them so in one short sentence, in the language they write in, and that they press \"Deploy the fix\" or write it here again once it says that it is ready. Then go on with what is yours of that message."
        ));
    }
    let lacks = timeout_at(until, crate::fix::lacks(ctx, h, false)).await;
    let lacks = lacks.ok().flatten().map(|lacks| lacks.line.1);
    let lacks = lacks.unwrap_or_else(|| "Its check has not passed yet.".to_owned());
    Some(format!(
        "{took} It asks to put {name} live, and it is not ready, so nothing went live and nothing goes live by itself later. {lacks} Tell them first, in one short sentence and in the language they write in, that it did not go live and what is still missing, and that when it is ready they press \"Deploy the fix\" or write it here again. Then go on with what is yours of it."
    ))
}

/// "“Fix #13 · production” of loja-api".
pub(crate) fn full_name(ctx: &Ctx, h: &Handoff) -> String {
    let name = ctx.store.read(|s| match &h.env {
        Some(env) => crate::fix::name(s, h, env),
        None => "The fix".to_owned(),
    });
    let project = project_of(ctx, h).and_then(|(project, _)| project.cloud_project);
    let of = project.map(|project| format!(" of {}", project.name));
    format!("“{name}”{}", of.unwrap_or_default())
}

/// What a chat's own fix is known by.
struct Own {
    /// "“Fix #13 · production” of loja-api".
    name: String,
    /// The deployments that the fixes of this chat are of.
    numbers: Vec<u64>,
    /// Its project, as the screens call it.
    called: Vec<String>,
    environment: Option<String>,
    /// The other projects and environments there are.
    others: Vec<String>,
    production: bool,
}

impl Own {
    fn of(ctx: &Ctx, h: &Handoff) -> Self {
        let project = project_of(ctx, h).map(|(project, _)| project);
        let environment = h.env.as_ref().map(|e| e.name.clone());
        let cloud = project.as_ref().and_then(|p| p.cloud_project.as_ref());
        let linked = ctx.linked.here();
        let its = |l: &&LinkedHere| cloud.is_some_and(|c| c.id == l.cloud_project_id);
        let mut called: Vec<String> = cloud.iter().map(|c| c.name.clone()).collect();
        for link in linked.iter().filter(its) {
            called.extend([
                link.cloud_project_name.clone(),
                link.cloud_project_slug.clone(),
            ]);
        }
        let environments = project.iter().flat_map(|p| &p.environments);
        let mut others: Vec<String> = environments.map(|e| e.name.clone()).collect();
        for link in linked.iter().filter(|l| !its(l)) {
            others.extend([
                link.cloud_project_name.clone(),
                link.cloud_project_slug.clone(),
            ]);
        }
        let called: Vec<String> = called.iter().map(|name| name.to_lowercase()).collect();
        let others = others.iter().map(|name| name.to_lowercase());
        let its = environment.as_ref().map(|name| name.to_lowercase());
        // A project may be called "live".
        let others = others.filter(|name| !called.contains(name) && its.as_ref() != Some(name));
        let others =
            others.filter(|name| ![ORDER, PRODUCTION].iter().any(|w| w.contains(&&**name)));
        let session = &h.agent.session_id;
        let numbers: Vec<u64> = ctx.store.read(|s| {
            let all = s.handoffs.iter().chain(&s.ready_fixes);
            let mine = all.filter(|x| x.agent.session_id == *session);
            mine.filter_map(|x| crate::fix::number_of(s, x)).collect()
        });
        Self {
            name: full_name(ctx, h),
            numbers,
            others: others.collect(),
            called,
            environment: its,
            production: h.env.as_ref().is_some_and(|e| e.production),
        }
    }
}

/// What words that speak of going live ask for, in the chat of a fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Order {
    /// That this fix goes live now, and nothing else.
    This,
    /// The same of another one.
    Another,
    /// It may be that, or anything else that begins alike.
    Unclear,
}

/// Verbs that put a thing anywhere: they ask for this only with where it goes.
pub(crate) const PUTS: &[&str] = &[
    "put",
    "coloque",
    "coloca",
    "ponha",
    "põe",
    "bote",
    "bota",
    "suba",
    "sobe",
    "pode colocar",
    "pode pôr",
    "pode subir",
];
/// What may come before the order.
pub(crate) const POLITE: &[&str] = &[
    "please", "ok", "okay", "yes", "great", "good", "perfect", "sim", "então", "ótimo", "perfeito",
    "beleza", "por", "favor",
];
/// The words an order is made of, with the ones it begins with, in English and in Portuguese. One more, and it says
/// something else.
const ORDER: &[&str] = &[
    "go",
    "it",
    "the",
    "this",
    "that",
    "my",
    "your",
    "fix",
    "deploy",
    "live",
    "now",
    "to",
    "in",
    "on",
    "of",
    "for",
    "me",
    "again",
    "thanks",
    "thank",
    "you",
    "just",
    "o",
    "a",
    "esse",
    "este",
    "essa",
    "esta",
    "seu",
    "sua",
    "conserto",
    "correção",
    "no",
    "ar",
    "ao",
    "pro",
    "em",
    "na",
    "da",
    "do",
    "de",
    "para",
    "pra",
    "mim",
    "agora",
    "já",
    "novamente",
    "obrigado",
    "obrigada",
    "valeu",
];
pub(crate) const PRODUCTION: &[&str] = &["production", "produção", "prod"];
const COMMITS: &[&str] = &["commits", "commit", "os", "them"];
/// The one condition an order may have: it is met, or nothing goes.
const WHEN_READY: &[&str] = &[
    "when it is ready",
    "when it's ready",
    "when ready",
    "once it is ready",
    "once it's ready",
    "once ready",
    "as soon as it is ready",
    "as soon as it's ready",
    "if it is ready",
    "if it's ready",
    "if ready",
    "quando ficar pronto",
    "quando ficar pronta",
    "quando estiver pronto",
    "quando estiver pronta",
    "assim que ficar pronto",
    "assim que ficar pronta",
    "assim que estiver pronto",
    "assim que estiver pronta",
    "se estiver pronto",
    "se estiver pronta",
];

/// What the words ask for of going live, in the chat of `own`. `None`: something else.
fn order_of(text: &str, own: &Own) -> Option<Order> {
    // Both at once: the fix comes first, and going live is still theirs to say.
    if asks_to_fix(text) {
        return None;
    }
    let mut lower = text.to_lowercase();
    let its = own.environment.as_deref().is_some_and(|e| says(&lower, e));
    let elsewhere = own.others.iter().any(|name| says(&lower, name))
        || numbers(text).iter().any(|n| !own.numbers.contains(n));
    let numbers: Vec<String> = own.numbers.iter().map(|n| format!("#{n}")).collect();
    let known = own.called.iter().chain(&own.environment).chain(&numbers);
    let known = known.map(|name| &**name);
    for known in known.chain(WHEN_READY.iter().copied()) {
        lower = without(&lower, known);
    }
    let words = lower.split(|c: char| !c.is_alphanumeric());
    let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
    let production = words.iter().any(|word| PRODUCTION.contains(word));
    let live = its || production || words.iter().any(|word| ["live", "ar"].contains(word));
    let order = words.iter().skip_while(|word| POLITE.contains(word));
    let order = order.copied().collect::<Vec<_>>().join(" ");
    let puts = crate::minichat::begins_with(&order, PUTS);
    let begins = puts || crate::minichat::begins_with(&order, LIVE);
    if puts && !live || !begins && !asks_to_go_live(text) {
        return None;
    }
    if elsewhere || production && !own.production {
        return Some(Order::Another);
    }
    let verbs = || LIVE.iter().chain(PUTS).flat_map(|verb| verb.split(' '));
    let known = |word: &&str| {
        let all = [ORDER, POLITE, PRODUCTION];
        all.iter().any(|all| all.contains(word)) || verbs().any(|verb| verb == *word)
    };
    // What takes the person's commits up is called so on its button's screen.
    let known = |word: &&str| known(word) || own.numbers.is_empty() && COMMITS.contains(word);
    // "Both" is one more than this chat's.
    let is_one = begins && !text.contains('?') && !words.contains(&"both");
    Some(match is_one && words.iter().all(known) {
        true => Order::This,
        false => Order::Unclear,
    })
}

/// The text without this name or phrase, wherever it is whole.
pub(crate) fn without(text: &str, phrase: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (at, _) in text.match_indices(phrase).filter(|_| !phrase.is_empty()) {
        let end = at + phrase.len();
        if text[..at].ends_with(of_a_name) || text[end..].starts_with(of_a_name) {
            continue;
        }
        out.push_str(&text[from..at]);
        out.push(' ');
        from = end;
    }
    out + &text[from..]
}

/// What a name is made of.
fn of_a_name(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_'
}

/// Whether the words have this name, whole: "shop" is not in "shop-api".
pub(crate) fn says(text: &str, name: &str) -> bool {
    let whole = |(at, _): (usize, &str)| {
        !text[..at].ends_with(of_a_name) && !text[at + name.len()..].starts_with(of_a_name)
    };
    !name.is_empty() && text.match_indices(name).any(whole)
}

/// The machine's project on the card the person chose, from the note on top of their message.
pub(crate) fn card_of(message: &str) -> Option<&str> {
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
    if !asks_to_fix(text) {
        return None;
    }
    let env = h.environment_id.as_str();
    let place = named(ctx, &h.team_id, env, text, None);
    let place = timeout_at(until, place).await.ok()??;
    let id = place.deployment_id.clone()?;
    if h.deployment_id.as_ref() == Some(&id) {
        return None;
    }
    match opened_from(ctx, session, true, until).await {
        Opened::Person(_) => {}
        // Whoever writes in a channel is not told that there is one.
        Opened::Channel if !Asks::Fix.is_said(text) => return None,
        by => return Some(of_the_persons_screen(&Asks::Fix, &by)),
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
    let place = in_line(ctx, (session, true), &request, number, &what);
    Some(format!("{took} {place}"))
}

/// Puts the fix a request asks for in its line, unless it is there already. What to say of it, in the conversation
/// `session`, which hears where it stands from then on. `here`: it is the chat of a fix of the same environment, whose
/// turn goes before it.
pub(crate) fn in_line(
    ctx: &Arc<Ctx>,
    (session, here): (&str, bool),
    request: &HandoffRequest,
    number: Option<u64>,
    what: &str,
) -> String {
    let env = request.target.as_ref().map_or("", |t| &t.environment_id);
    let there = ctx.store.read(|s| {
        // What is of no deployment is told by what it does.
        let of = |x: &&Handoff| {
            x.environment_id == env
                && x.deployment_id == request.deployment_id
                && (request.deployment_id.is_some() || x.kind == request.kind)
        };
        let up = |x: &Handoff| x.fix.as_ref().is_some_and(|fix| fix.up.is_some());
        let ready = s.ready_fixes.iter().filter(of).find(|x| !up(x));
        let works = s.in_line(env).filter(of).filter(|x| crate::fix::at_work(x));
        (ready.map(|x| x.id.clone()), works.map(|x| x.id.clone()))
    });
    let asked = |id: &str, at| crate::stand::asked(ctx, session, id, what, at);
    match there {
        (Some(id), _) => {
            asked(&id, At::Ready);
            return format!("{what} is ready already, and waits for them to deploy it.");
        }
        (_, Some(id)) => {
            asked(&id, At::AtWork);
            return format!("{what} has an agent on it already.");
        }
        _ => {}
    }
    let press = Leave {
        at_ms: now_ms(),
        ..Leave::default()
    };
    let (id, ahead) = ctx.store.update(|s| {
        let id = queue::put(s, env, &new_id(), (request, number), &press);
        let place = queue::waiting(s, env).position(|q| q.id == id);
        let busy = !here && queue::ahead(s, env).is_some();
        (id, place.unwrap_or_default() + usize::from(busy))
    });
    asked(&id, At::AtWork);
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
        .read(|s| s.projects_in_use().find(has_it).cloned());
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
            "Deploy the fix",
            "Coloque no ar o conserto pronto da loja-api.",
            "Publish my commits",
            "Publique os meus commits do site-loja",
            "ponha no ar o que eu commitei",
            "<@U1>: Publish my commits",
        ] {
            assert!(asked("user", text, 0, 0), "{text}");
            assert!(
                !asked("user", text, 1, 0) && !asked("user", text, 0, 1),
                "{text}"
            );
            assert!(!asked("assistant", text, 0, 0), "{text}");
        }
        // How work goes live is in the prompt of each: nobody is asked for it.
        let of_the_way = ["Tenho commits para publicar?", "Quero publicar a loja-api"];
        for text in of_the_way
            .into_iter()
            .chain(["Write the page of prices", "What is #9?", ""])
        {
            assert!(!asked("user", text, 0, 0), "{text}");
        }
        for word in FIX.iter().chain(LIVE) {
            assert!(asked("user", &format!("{word} #9"), 0, 0), "{word}");
        }
    }

    /// "Terminei a página, pode subir", "Pode fazer": no list of words has them all, and an agent that did not know the
    /// way pushed the code to production (D-279). It is in the prompt of every conversation, whatever is said there.
    #[test]
    fn every_conversation_of_a_machine_with_projects_knows_the_way_and_the_work_of_none_does() {
        let mut to = Listens::default();
        assert_eq!(way(&to), None, "no project of iii cloud here");
        to.has_projects = true;
        let knows = |to: &Listens, session: &str, depth: u64| {
            let (args, filters) = way(to).unwrap();
            assert_eq!(
                args,
                json!({ "inject_prompt": crate::publish::HOW, "on_error": "fail_open" })
            );
            let filter = Filter::parse(&filters).expect("the engine takes it");
            // All that the harness chooses by: the words of the conversation are not there.
            let input = json!({ "point": "pre_generate", "session_id": session, "turn_id": "t1", "step": 3, "depth": depth });
            filter.matches(&Doc {
                input: Some(&input),
                ..Doc::default()
            })
        };
        assert!(knows(&to, "talk", 0) && !knows(&to, "talk", 1));
        to.works = (0..300).map(|n| format!("fix-{n}")).collect();
        assert!(knows(&to, "talk", 0) && !knows(&to, "fix-1", 0));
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
