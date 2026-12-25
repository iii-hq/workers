//! What the person writes in the chat of a fix, wherever they write it: this machine's page, the whole
//! chat or iii cloud. Words that ask for the fix of another deployment begin that one, in its
//! turn, as they do on the page (`minichat::send`). The harness asks before each step of a turn
//! (`harness::hook::on-pre-generate`), so this worker reads the words before the agent does, and tells
//! it that they are not for it; or, when they answer whether a fix goes on, who takes it from there. It
//! is asked of every step of the chats of fixes, and, of any other conversation, of the first step of a
//! turn when a message there begins by asking for a fix or to put one live, or with the note that the
//! chat is about the person's work (`first_steps`): the words mean the same in every chat of theirs. No
//! other conversation calls this worker or waits for it, and a side chat is never read.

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
    ask_text, env_values, failed_of, first_text, is_ours, is_sent, named, on_deployment,
};
use crate::minichat::{FIX, LIVE, asks_to_fix, asks_to_go_live, numbers};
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
/// The control plane keeps what waits for the person, and decides who puts a fix live.
const WAITS_FN: &str = "control-plane::attention::list";
/// What the id of a ready fix begins with there.
const FIX_ITEM: &str = "control-plane:fix:";
/// The most that waits is read at once.
const WAITS_MAX: u32 = 500;
/// How much of the person's words says which language they are in.
const WORDS_MAX: usize = 80;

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
        .description("Internal: the harness asks before the first step of a turn whose conversation has a message that asks for a fix or to put one live; the person's words that ask for the fix of a failed deployment of a project of this machine begin it, as its button does, and the agent is told which ready fix they ask to put live.")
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
    let words = FIX.iter().chain(LIVE);
    let words: BTreeSet<String> = words
        .map(|w| w.chars().take(4).collect::<String>())
        .flat_map(|w| [capital(&w), w])
        .collect();
    let words = words.iter().map(|w| begins(w));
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

/// The words that say it is a deployment, and no issue of the code.
const OF_THE_CLOUD: &[&str] = &["deploy", "implanta", "iii cloud"];
/// The words that say it is a fix, and nothing else that goes live.
const OF_A_FIX: &[&str] = &["fix", "consert", "corre"];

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
        let told = timeout_at(until, told).await.ok()??;
        return Some(vec![told, their_language(ctx, &new)]);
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
    notes.extend([tell(only), their_language(ctx, &new)]);
    Some(notes)
}

/// Which one "the language they write in" is, for every order that says so. The harness names none for a message as
/// short as "Deploy the fix", and the agent guessed it from the names of the projects (D-235): the reference is what
/// the person typed, on one short line, with no secret and nothing that a client put on top of it.
fn their_language(ctx: &Ctx, new: &[Value]) -> String {
    let secrets = env_values(ctx);
    let typed = new.iter().rev().filter(|entry| is_typed(entry));
    let mut words = typed.map(|entry| {
        let text = first_text(&entry["message"]);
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

/// What the agent of a conversation that is no fix's is told of the words that ask for one, or that ask to
/// put one live: it would look for the code in the person's folder (D-215), or say that nobody may.
async fn elsewhere(ctx: &Arc<Ctx>, step: &Value) -> Option<Vec<String>> {
    let session = step["session_id"].as_str()?;
    let first = step["step"].as_u64() == Some(0) && step["depth"].as_u64() == Some(0);
    let of_a_fix = || ctx.store.chats().borrow().contains(session);
    if !first || of_a_fix() {
        return None;
    }
    let until = Instant::now() + READS;
    let new = new_words(ctx, session, until).await?;
    let linked = !ctx.linked.here().is_empty();
    let (mut notes, mut ready) = (vec![], None);
    for entry in new.iter().filter(|entry| is_typed(entry)) {
        let text = first_text(&entry["message"]);
        let words = iii_activity::without_context(&text);
        let to_fix = asks_to_fix(words) && linked;
        let to_go_live = !to_fix && asks_to_go_live(words);
        if !(to_fix || to_go_live) {
            continue;
        }
        let from = match opened_from(ctx, session, false, until).await {
            Some(Opened::Person(from)) => from,
            Some(Opened::Channel) if linked => {
                ready = of_the_persons_screen(words, to_fix).or(ready);
                continue;
            }
            _ => continue,
        };
        if to_go_live {
            ready = to_put_live(ctx, words, (from == CLOUD).then_some(session), until).await;
        } else if let Some(what) = of_a_project(ctx, &text, until).await {
            notes.push(what);
        }
    }
    let only = notes.len() == new.len();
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
    let from = opened_from(ctx, session, of_a_fix, until).await;
    matches!(from, Some(Opened::Person(_)))
}

/// What the harness says of a conversation that iii cloud opened, for the person.
const CLOUD: &str = "cloud";
/// What it says of one that a message in a channel opened.
const CHANNELS: [&str; 4] = ["slack", "telegram", "whatsapp", "email"];

/// Who opened a conversation.
enum Opened {
    /// The person ([`is_the_persons`]), and where.
    Person(String),
    /// Somebody who wrote in a channel.
    Channel,
}

/// Who opened the conversation; `None`: something else did, or it can't be told now.
async fn opened_from(ctx: &Ctx, session: &str, of_a_fix: bool, until: Instant) -> Option<Opened> {
    let chat = json!({ "session_id": session });
    let chat = timeout_at(until, ctx.plat.call("session::get", chat));
    let chat = chat.await.ok()?.ok()?;
    let kept = &chat["meta"]["metadata"];
    let context = &kept["activity_context"];
    let from = context["started_from"].as_str();
    if kept["side_chat_of"].is_string() {
        return None;
    }
    if from.is_some_and(|from| CHANNELS.contains(&from)) {
        return Some(Opened::Channel);
    }
    let opened = match from {
        // iii cloud's own names what they asked for there.
        Some(CLOUD) => true,
        // With a reference, an agent or a worker opened it.
        Some("chat" | "terminal" | "console") => of_a_fix || context["started_from_ref"].is_null(),
        Some(_) => false,
        None => of_a_fix,
    };
    opened.then(|| Opened::Person(from.unwrap_or_default().to_owned()))
}

/// The words in a channel ask for what only the person does, on a screen of theirs: the fix of a deployment, or
/// to put one live. Its agent is told where the button is, so that it does not try, and answers with that and not
/// with the function it was refused. It is not told what this machine has: who writes there may be anybody.
/// `None` when the words are of something else.
fn of_the_persons_screen(words: &str, to_fix: bool) -> Option<String> {
    let lower = words.to_lowercase();
    let says = |all: &[&str]| all.iter().any(|w| lower.contains(w));
    let (asks, button) = if to_fix {
        let of_a_deployment = !numbers(words).is_empty();
        (of_a_deployment && says(OF_THE_CLOUD)).then_some((
            "for the fix of a deployment",
            "the button that fixes it is on the deployment that failed",
        ))?
    } else {
        says(OF_A_FIX).then_some((
            "to put a fix live",
            "the button that deploys it is on the fix, once it is ready",
        ))?
    };
    Some(format!(
        "The worker iii-cloud read the message above: it asks {asks} in iii cloud, which is never done from this channel, whoever asks. Call no function for it. Answer with one short sentence, in the language they write in, that says where it is done: {button}, in iii cloud or in Activity on the machine that has the project. Say nothing of functions, permissions, policies or settings, and do nothing else about it."
    ))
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
        })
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
async fn to_put_live(
    ctx: &Arc<Ctx>,
    words: &str,
    cloud: Option<&str>,
    until: Instant,
) -> Option<String> {
    let reader = ExecutionContext {
        session_id: cloud.map(str::to_owned),
        ..ExecutionContext::default()
    };
    let asked = json!({ "state": "open", "limit": WAITS_MAX });
    let asked = with_context(&reader, ctx.plat.call(WAITS_FN, asked));
    let open = timeout_at(until, asked).await.ok()?.ok()?;
    let places = ctx.linked.environments();
    let items = open["items"].as_array()?.iter();
    let waits: Vec<Waits> = items.filter_map(|i| Waits::read(i, &places)).collect();

    let (lower, numbered) = (words.to_lowercase(), numbers(words));
    let is_said = |name: &String| says(&lower, &name.to_lowercase());
    let mut known: Vec<String> = waits.iter().flat_map(|w| w.projects.clone()).collect();
    known.extend(ctx.linked.here().into_iter().map(|l| l.cloud_project_name));
    let of_a_project = known.iter().any(is_said);
    let meant = |w: &&Waits| {
        let number = numbers(&w.name);
        (numbered.is_empty() || number.iter().any(|n| numbered.contains(n)))
            && (!of_a_project || w.projects.iter().any(is_said))
    };
    let ready = || waits.iter().filter(|w| w.ready);
    let mut these: Vec<&Waits> = ready().filter(meant).collect();
    // "in production" says which only when more than one is left.
    let place = |w: &&Waits| {
        let place = w.name.rsplit(" · ").next().unwrap_or_default();
        says(&lower, &place.to_lowercase())
    };
    if these.len() > 1 && these.iter().any(place) {
        these.retain(place);
    }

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
        "say in one short sentence, in the language they write in, what is going live now, by its name and its project, and that how it ends shows in {shows}. The answer comes when the deploy has only begun: it is not live yet and may still fail, so never say that it is live, done or completed, and quote no status. If the answer is a refusal, say that it did not go, and why"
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
            let others: Vec<&Waits> = ready().collect();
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
const ASK_FOR_ONE: &str = "Of a deployment that failed, the person begins the fix by writing its number and its project here, as in “fix #<number> of <project>”.";
/// How many of them the person is told of.
const FAILED_MAX: usize = 3;

/// The deployments that failed on this machine's projects, with no fix that is ready or on its way: with none to put
/// live, it is what the person can ask for next, and in which words ([`of_a_project`] takes them). The ones they
/// spoke of go `first`. Nothing begins by itself.
fn to_be_fixed(ctx: &Ctx, waits: &[Waits], first: impl Fn(u32, &str) -> bool) -> Option<String> {
    let mut here = ctx.linked.here();
    here.retain(|link| !link.other_repository && link.path.is_some());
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

/// The person's words, in no fix's chat, ask for the fix of a failed deployment: it begins, as with its
/// button, when they say without doubt which one it is. What to tell them of it; `None` when the words
/// are of something else, as an issue of the code.
async fn of_a_project(ctx: &Arc<Ctx>, message: &str, until: Instant) -> Option<String> {
    let text = iii_activity::without_context(message);
    let numbers = numbers(text);
    let (first, lower) = (*numbers.first()?, text.to_lowercase());
    let of_the_cloud = OF_THE_CLOUD.iter().any(|w| lower.contains(w));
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
    let then = "When it is ready it waits for them: it goes live only when they say so.";
    Some(format!("{took} {place} {then}"))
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
        for word in FIX.iter().chain(LIVE) {
            assert!(asked("user", &format!("{word} #9"), 0, 0), "{word}");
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
