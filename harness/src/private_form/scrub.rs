//! What a worker says, with every private value cut out before it is stored,
//! shown to a hook or read by a model.
//!
//! `secrets` does the cutting: it alone knows the values. Here is when it is
//! asked, and what happens when it cannot answer. Words that nobody could check
//! are held back while a private value is stored. Only while `secrets` is away,
//! being updated, do they go on in a conversation where no person filled a form
//! in, or it would stop every agent.
//!
//! A worker's words come into a conversation by many ways: the answer of a
//! call, an observer's event, an error, the reason a validator gives, a row a
//! recovery writes. They are cut where they come in, and once more at the two
//! places all of them pass, so that a way nobody thought of is no way out:
//!
//! - the writes of a conversation ([`SessionClient`]), which cut everything
//!   but the model's own words and a person's;
//! - what a hook's chain gives back ([`HookRegistry`]), a part of which the
//!   model reads without it being written.
//!
//! [`SessionClient`]: crate::clients::session::SessionClient
//! [`HookRegistry`]: crate::hooks::HookRegistry

use std::collections::BTreeSet;
use std::hash::{BuildHasher, RandomState};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use serde_json::{Map, Value, json};

use super::lists::{self, Known as Lists, NOBODY, Place};
use super::{Failed, Inner, SCRUB_ID, THERE_IN_MS, away, call, call_within, no_host};
use crate::call::ResultData;
use crate::deps::Deps;
use crate::hooks::runner::HookChainOutcome;
use crate::observers::Pending;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;

/// How long "no private value is stored" is believed. A form filled in this
/// harness ends it at once.
const NONE_FOR: Duration = Duration::from_secs(30);
const RETRY_AFTER: Duration = Duration::from_millis(400);
/// A `secrets` that hangs would hold up every line of every conversation, each
/// for as long as a call may take.
const SILENT_FOR: Duration = Duration::from_secs(5);
/// How many answers with a key or a password in them a conversation reads
/// with only the value cut out. Workers do not repeat keys: a run of them is
/// a worker that does, or an agent that has its guesses repeated. The same
/// words count once: ten observers of one event tell nothing that one does not.
const SHOWN: usize = 5;

/// Custom entries with nothing in them but ids and what the model wrote.
/// Every other kind is cut like a message, a new one too.
const OWN_ENTRIES: [&str; 4] = [
    crate::compaction::RECORD,
    crate::window::RUNTIME_CONTEXT,
    crate::window::MESSAGE_ORDER,
    crate::turn_loop::SUPERSEDED_GENERATION,
];

/// Tells answers apart without keeping them: new in every process.
static APART: LazyLock<RandomState> = LazyLock::new(RandomState::new);

/// Whether `secrets` may hold a value, for what cannot wait for its answer:
/// a line of the log, a trace. Of the process, as they are.
static MAY_HOLD: AtomicBool = AtomicBool::new(true);

/// Whether `secrets` holds any private value, as it last said.
#[derive(Debug, Clone, Copy, Default)]
pub enum Known {
    #[default]
    Unsure,
    None {
        at: Instant,
    },
    /// This engine never had it, as far as anybody knows, and what it had said
    /// until then of the observer that waits for it ([`Forms::never_here`]).
    Never {
        said: Pending,
    },
    Some,
}

impl Known {
    pub(super) fn none(&self) -> bool {
        matches!(self, Self::None { at } if at.elapsed() < NONE_FOR)
    }
}

/// How much was announced when `secrets` was asked ([`Inner::announce`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Asked(u64);

/// Before a question to `secrets`, for what [`learn`] makes of its answer.
pub(super) fn asked(deps: &Deps) -> Asked {
    deps.private_forms.with(|inner| inner.announced)
}

impl Inner {
    /// What is stored may have changed: a "nothing stored" counts from the next
    /// question to `secrets` on, and that one is not put off. `kept`: something is.
    pub(super) fn announce(&mut self, kept: bool) {
        self.announced.0 += 1;
        self.silent_until = None;
        if kept {
            self.know(Known::Some);
        } else if !matches!(self.known, Known::Some) {
            self.know(Known::Unsure);
        }
    }

    /// Nothing is stored, as `secrets` said a moment ago. While a form waits it
    /// is asked each time.
    fn nothing_stored(&self) -> bool {
        self.known.none() && self.waiting.is_empty()
    }

    /// Something was announced that `secrets`, which answered before, was not
    /// asked about yet.
    fn outdated(&self) -> bool {
        self.answered.is_some_and(|last| last < self.announced)
    }

    pub(super) fn know(&mut self, known: Known) {
        self.known = known;
        let none =
            matches!(known, Known::None { .. } | Known::Never { .. }) && self.waiting.is_empty();
        MAY_HOLD.store(!none, Ordering::Relaxed);
    }

    /// Start the counts of this conversation again.
    pub(super) fn forget_shown(&mut self, session_id: &str) {
        self.shown.retain(|(root, _), _| root != session_id);
    }
}

/// Who reads what a worker said: the conversation, and who of it is counted
/// ([`SHOWN`]). The agent reads what comes into the conversation; the widgets
/// it wrote read the events and answers they ask for, and a busy one must not
/// use up what the agent may still read.
///
/// All the widgets of a conversation are one reader. They are the agent's own
/// code: by its name or its version, each new one would start from nothing.
#[derive(Debug, Clone, Copy)]
pub struct Reader<'a> {
    session_id: &'a str,
    counted: Counted,
    counts: bool,
    /// Who sent it there, and hears whether it was taken in.
    sent_by: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Counted {
    Agent,
    Widgets,
}

impl<'a> Reader<'a> {
    /// The agent of this conversation, or of one it started.
    pub fn agent(session_id: &'a str) -> Self {
        Self {
            session_id,
            counted: Counted::Agent,
            counts: true,
            sent_by: None,
        }
    }

    /// The same for a message that a worker sends for the agent of `by`, or for
    /// [`NOBODY`] that can be named. Without a conversation it opens one, which
    /// is the sender's until then.
    pub fn sent(session_id: Option<&'a str>, by: &'a str) -> Self {
        Self {
            sent_by: Some(by),
            ..Self::agent(session_id.unwrap_or(by))
        }
    }

    /// What the agent of this conversation wrote to run in the app.
    pub fn widgets(session_id: &'a str) -> Self {
        Self {
            session_id,
            counted: Counted::Widgets,
            counts: true,
            sent_by: None,
        }
    }

    /// Whether what is cut for it counts as read. Not what is cut for the gate to
    /// judge by: the reader itself may never be told of it.
    pub fn counting(self, counts: bool) -> Self {
        Self { counts, ..self }
    }

    /// Where what it reads counts.
    async fn place(&self, deps: &Deps) -> Place {
        let place = lists::place(deps, self.session_id).await;
        match self.sent_by {
            Some(by) if by != self.session_id => place.and(lists::place(deps, by).await),
            _ => place,
        }
    }

    /// Whether a person filled a form in there, or where it was sent from.
    async fn given(&self, deps: &Deps) -> bool {
        given_here(deps, self.session_id).await
            || match self.sent_by {
                Some(by) => given_here(deps, by).await,
                None => false,
            }
    }
}

/// Why words were held back whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    /// `secrets` did not check them.
    Unchecked,
    /// `secrets` is there, and did not get to the end of them.
    Late,
    /// They may be a list of guesses ([`lists`]).
    Guesses,
    /// A key or a password was in the answers of this conversation before.
    Again,
}

impl Held {
    /// What stands in their place, for the agent.
    pub(crate) fn told(self) -> &'static str {
        match self {
            Self::Unchecked => {
                "This answer was held back. A person gave this engine a private value, and the \
                 `secrets` worker, which cuts such values out of what workers answer, did not \
                 check this one. The call itself may have run. Tell the person that `secrets` \
                 does not answer."
            }
            Self::Late => {
                "This answer was held back: it could not be checked for private values in time. \
                 The call itself ran. Ask for less at a time."
            }
            Self::Guesses => {
                "This answer was held back: it has many things in it that look like a \
                 private value, so it could be a list of guesses. In this conversation such a \
                 list is held back whether a private value is in it or not. The call itself ran. \
                 Ask for fewer at a time, and use a value by its `secret://NAME`: you never need \
                 to know it."
            }
            Self::Again => {
                "This answer was held back. The answers in this conversation had a person's key \
                 or password in them several times, cut out each time, and now they are held back \
                 whole. The call itself ran, and the person was told. If a worker repeats the key \
                 in its answers, tell the person which one."
            }
        }
    }

    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Unchecked => "private_value_check_failed",
            Self::Late => "private_value_check_late",
            Self::Guesses => "private_value_among_many",
            Self::Again => "private_value_repeated",
        }
    }

    /// An event that says that it was held back, for the agent.
    pub(crate) fn event(self) -> Value {
        json!({ "held_back": self.told() })
    }

    /// What the person reads in the conversation, the first time. Of an
    /// outage they read it once for each ([`away`]), and of one answer that was
    /// too long the agent alone hears. `nobodys`: it counts with all that
    /// schedules and scripts open ([`NOBODY`]).
    fn notice(self, counted: Counted, nobodys: bool) -> Option<&'static str> {
        Some(match (self, counted, nobodys) {
            (Self::Unchecked | Self::Late, ..) => return None,
            (Self::Guesses, Counted::Agent, false) => {
                "A worker's answer had something private of yours among many values like it. \
                 That can be a long list, or an agent that guesses. The agent did not get it, \
                 and from now on it gets no such list in this conversation, nor in one it opens. A \
                 new conversation of yours starts without this."
            }
            (Self::Guesses, Counted::Agent, true) => {
                "A worker's answer had something private of yours among many values like it. \
                 That can be a long list, or an agent that guesses. The agent did not get it, \
                 and from now on no such list is given out in this conversation, nor in any that \
                 a schedule or a script opens. A new conversation of yours starts without this."
            }
            (Self::Again, Counted::Agent, false) => {
                "Workers keep repeating a key or a password you gave. It was cut out each time. \
                 From now on the agent does not get those answers at all."
            }
            (Self::Again, Counted::Agent, true) => {
                "Workers keep repeating a key or a password you gave. It was cut out each time. \
                 From now on those answers are not given out at all in this conversation, nor in \
                 any that a schedule or a script opens."
            }
            (Self::Guesses, Counted::Widgets, false) => {
                "A worker's answer to a widget had something private of yours among many values \
                 like it. That can be a long list, or a widget that guesses. The widget did not \
                 get it, and from now on this conversation, its widgets and the conversations its \
                 agent opens get no such list. A new conversation of yours starts without this."
            }
            (Self::Guesses, Counted::Widgets, true) => {
                "A worker's answer to a widget had something private of yours among many values \
                 like it. That can be a long list, or a widget that guesses. The widget did not \
                 get it, and from now on no such list is given out in this conversation, nor in \
                 any that a schedule or a script opens. A new conversation of yours starts \
                 without this."
            }
            (Self::Again, Counted::Widgets, false) => {
                "Workers keep repeating a key or a password you gave to the widgets of this \
                 conversation. It was cut out each time. From now on the widgets do not get those \
                 answers at all."
            }
            (Self::Again, Counted::Widgets, true) => {
                "Workers keep repeating a key or a password you gave to widgets. It was cut out \
                 each time. From now on those answers are not given out at all to the widgets of \
                 this conversation, nor of any that a schedule or a script opens."
            }
        })
    }
}

/// A form was filled in this conversation.
pub(super) fn filled(deps: &Deps, session_id: &str) {
    deps.private_forms.with(|inner| {
        inner.announce(true);
        let mut firsts = inner.lists.get(session_id).map(Lists::opened_by).cloned();
        firsts.get_or_insert_default().insert(session_id.to_owned());
        for first in firsts.into_iter().flatten() {
            inner.forget_shown(&first);
        }
        inner
            .filled
            .get_or_insert_default()
            .insert(session_id.to_owned());
    });
    away::remember(deps);
}

/// Something changed in `secrets`, and it holds this now (`kept`). Whether it
/// holds nothing it says when it is asked: until then what it held is held.
pub(super) fn changed(deps: &Deps, kept: bool) {
    deps.private_forms.with(|inner| inner.announce(kept));
    away::remember(deps);
}

/// A worker's error as the log may have it. Nobody can cut a line of the log
/// afterwards, so while a private value is stored the error is not in it: the
/// conversation has it, without the value.
pub(crate) fn for_the_log(error: &str) -> &str {
    match may_be_kept() {
        true => "(not in the log while a private value is stored; the conversation has it)",
        false => error,
    }
}

/// Whether a private value may be stored on this engine.
pub(crate) fn may_be_kept() -> bool {
    MAY_HOLD.load(Ordering::Relaxed)
}

/// Ask whether anything is stored, unless something is: until somebody asks,
/// the log has no errors of workers in it.
pub(super) async fn probe(deps: &Deps) {
    away::read(deps).await;
    if stored(deps) {
        return;
    }
    let before = asked(deps);
    let asked = call(deps, SCRUB_ID, json!({ "value": null }));
    match crate::trace_tags::run_hidden("private values", asked).await {
        Ok(answer) => _ = learn(deps, &answer, before),
        Err(Failed::Absent) => _ = never_had_it(deps).await,
        Err(_) => {}
    }
}

/// `secrets` is not on this engine, nothing says that it ever held something
/// and nobody filled a form in. That is believed until the engine says that it
/// came, so that an engine without it is asked once, and not about each answer.
async fn never_had_it(deps: &Deps) -> bool {
    if deps.private_forms.never_here() {
        return true;
    }
    let read = away::read(deps).await && filled_in(deps).await.is_some_and(|all| all.is_empty());
    let forms = &deps.private_forms;
    let said = match forms.waits() {
        Some(Pending::Unsaid) if !no_host(deps).await => None,
        waits => waits,
    };
    read && forms.with(|inner| {
        let never = !matches!(inner.known, Known::Some) && inner.waiting.is_empty();
        // Else something was said of it meanwhile.
        if let Some(said) = said
            && never
            && forms.waits() == Some(said)
        {
            inner.know(Known::Never { said });
        }
        never
    })
}

/// What `secrets` said of whether anything is stored, asked at `asked`. An
/// older "nothing stored" replaces nothing that was announced since. `false`:
/// it said nothing of it, so that was no answer of its.
pub(super) fn learn(deps: &Deps, answer: &Value, asked: Asked) -> bool {
    let Some(any) = answer["any"].as_bool() else {
        return false;
    };
    deps.private_forms.with(|inner| {
        if any {
            inner.know(Known::Some);
        } else if inner.announced == asked {
            inner.know(Known::None { at: Instant::now() });
        }
        inner.answered = inner.answered.max(Some(asked));
        inner.silent_until = None;
    });
    away::remember(deps);
    true
}

/// The conversations a person filled a form in. `None`: nobody can tell.
async fn filled_in(deps: &Deps) -> Option<BTreeSet<String>> {
    let read = || deps.private_forms.with(|inner| inner.filled.clone());
    match read() {
        Some(filled) => Some(filled),
        None => {
            super::read_entries(deps).await.ok()?;
            read()
        }
    }
}

/// Whether a person filled a form in this conversation, in the one its
/// sub-agent works for, or in the one whose agent opened it. When that cannot
/// be told, yes.
pub(super) async fn given_here(deps: &Deps, session_id: &str) -> bool {
    let Some(mut filled) = filled_in(deps).await else {
        return true;
    };
    // One that waits may be filled by now.
    filled.extend(
        deps.private_forms
            .with(|inner| inner.waiting.values().cloned().collect::<Vec<_>>()),
    );
    if filled.is_empty() {
        return false;
    }
    if filled.contains(session_id) {
        return true;
    }
    let place = lists::place(deps, session_id).await;
    place.failed || place.path.iter().any(|id| filled.contains(id))
}

/// Whether what `secrets` last said is from before something was announced.
pub(super) fn outdated(deps: &Deps) -> bool {
    deps.private_forms.with(|inner| inner.outdated())
}

fn nothing_stored(deps: &Deps) -> bool {
    deps.private_forms.with(|inner| inner.nothing_stored()) || deps.private_forms.never_here()
}

fn stored(deps: &Deps) -> bool {
    deps.private_forms
        .with(|inner| matches!(inner.known, Known::Some))
}

/// What is not given to its reader.
pub(crate) struct Kept {
    pub why: Held,
    /// It without private values, for this harness alone. `None`: nobody
    /// checked it.
    pub clean: Option<Value>,
    /// Nobody can check anything, so it is held back in every conversation.
    everywhere: bool,
}

/// `value` without private values, or why it must be held back. Boxed: it is
/// inside every write of a conversation.
fn cut<'a>(deps: &'a Deps, reader: Reader<'a>, value: Value) -> BoxFuture<'a, Result<Value, Held>> {
    Box::pin(async move {
        let kept = match cut_now(deps, reader, value).await {
            Ok(value) => return Ok(value),
            Err(kept) => kept,
        };
        // Not in `cut_now`: an event with filters that nobody checked is
        // dropped, and a row in the conversation would say that there was one.
        if kept.why == Held::Unchecked {
            away::held(deps, reader.session_id, kept.everywhere).await;
        }
        Err(kept.why)
    })
}

async fn cut_now(deps: &Deps, reader: Reader<'_>, value: Value) -> Result<Value, Kept> {
    let session_id = reader.session_id;
    if nothing_stored(deps) || value.is_null() {
        return Ok(value);
    }
    let payload = json!({ "value": value });
    let mut before = asked(deps);
    let silent = deps.private_forms.with(|inner| {
        inner
            .silent_until
            .is_some_and(|until| Instant::now() < until)
    });
    // Sent as a copy: what `secrets` does not take is still here.
    let mut answer = match silent {
        true => Err(Failed::Unreachable("it did not answer a moment ago".into())),
        false => call(deps, SCRUB_ID, payload.clone()).await,
    };
    if !silent && matches!(answer, Err(Failed::Refused { .. } | Failed::Unreachable(_))) {
        tokio::time::sleep(RETRY_AFTER).await;
        before = asked(deps);
        answer = match call(deps, SCRUB_ID, payload.clone()).await {
            // It was there and did not check this, whatever it is now.
            Err(Failed::Absent) => Err(Failed::Unreachable("it went away".into())),
            answer => answer,
        };
    }
    let mut payload = payload;
    let error = match answer {
        Ok(mut answer) if answer.get("value").is_some() => {
            learn(deps, &answer, before);
            let clean = answer["value"].take();
            let secret = answer["secrets"].as_u64().is_some_and(|n| n > 0);
            let words = secret.then(|| APART.hash_one(payload["value"].to_string()));
            let list = List {
                has_a_value: answer["many"] == json!(true),
                may_have: answer["list"] == json!(true),
            };
            return match guessed(deps, reader, words, list).await {
                Some(why) => Err(Kept {
                    why,
                    clean: Some(clean),
                    everywhere: false,
                }),
                None => Ok(clean),
            };
        }
        Ok(_) => Failed::Unreachable("it answered without the value".into()),
        Err(error) => error,
    };
    let away = matches!(error, Failed::Absent);
    let why = match away {
        // Being updated, or this engine has none.
        true if never_had_it(deps).await => None,
        true => reader.given(deps).await.then_some(Held::Unchecked),
        false => unanswered(deps, reader, silent).await,
    };
    if !away {
        tracing::warn!(%session_id, held = ?why, "`secrets` did not check a worker's words for private values");
    }
    match why {
        Some(why) => Err(Kept {
            why,
            clean: None,
            everywhere: !away && (stored(deps) || outdated(deps)),
        }),
        None => Ok(payload["value"].take()),
    }
}

/// Whether words that `secrets` did not check are held back. While something
/// is stored they are, in any conversation: an answer that takes it too long
/// would be the way out of every other rule. Asked something short, `secrets`
/// says whether it is there: an answer too long for it is no reason to stop
/// asking about the others.
async fn unanswered(deps: &Deps, reader: Reader<'_>, silent: bool) -> Option<Held> {
    let before = asked(deps);
    let there = match silent {
        true => false,
        false => match call_within(deps, SCRUB_ID, json!({ "value": null }), THERE_IN_MS).await {
            Ok(answer) if learn(deps, &answer, before) => true,
            // Gone since: there is nobody to wait for.
            Err(Failed::Absent) => false,
            _ => {
                let until = Instant::now() + SILENT_FOR;
                deps.private_forms
                    .with(|inner| inner.silent_until = Some(until));
                false
            }
        },
    };
    // Before a restart it may have said that it holds something, and what it said
    // before the last announcement is outdated.
    let nobody_knows = outdated(deps) || (!there && !away::read(deps).await);
    match (there, stored(deps) || nobody_knows) {
        (true, true) => Some(Held::Late),
        (true, false) => None,
        (false, true) => Some(Held::Unchecked),
        (false, false) => reader.given(deps).await.then_some(Held::Unchecked),
    }
}

/// Whether an answer may be a list of guesses.
struct List {
    /// There is a value in it.
    has_a_value: bool,
    /// It looks like one, with a value or without.
    may_have: bool,
}

/// Whether an answer tells too much even with every value cut out, counted over
/// a conversation, its sub-agents and the conversations its agent opens. What
/// is cut is missing, and an agent that has a worker repeat its guesses reads
/// which one it is. `words`: which answer it is, when a key or a password was
/// in it.
async fn guessed(deps: &Deps, reader: Reader<'_>, words: Option<u64>, list: List) -> Option<Held> {
    let Reader {
        session_id,
        counted,
        counts,
        ..
    } = reader;
    if !counts || (words.is_none() && !list.has_a_value && !list.may_have) {
        return None;
    }
    let place = reader.place(deps).await;
    let again = deps.private_forms.with(|inner| {
        let mut again = false;
        for first in &place.firsts {
            let shown = inner.shown.entry((first.clone(), counted)).or_default();
            if let Some(words) = words
                && shown.answers.len() <= SHOWN
                && !shown.answers.contains(&words)
            {
                shown.answers.push(words);
            }
            again |= words.is_some() && shown.answers.len() > SHOWN;
        }
        again
    });
    let (held, new) = if list.has_a_value {
        (Held::Guesses, lists::close(deps, &place).await)
    } else if list.may_have && lists::closed(deps, &place).await {
        let new = match place.failed {
            true => Vec::new(),
            false => lists::close(deps, &place).await,
        };
        (Held::Guesses, new)
    } else if again {
        let new = deps.private_forms.with(|inner| {
            let first = place.firsts.first().cloned().unwrap_or_default();
            let shown = inner.shown.entry((first, counted)).or_default();
            let new = place
                .path
                .iter()
                .filter(|id| shown.told.insert((*id).clone()));
            new.cloned().collect()
        });
        (Held::Again, new)
    } else {
        return None;
    };
    tracing::warn!(%session_id, ?counted, why = held.code(), "a worker's words were held back: they may tell a private value");
    if !new.is_empty() {
        let nobodys = place.path.iter().any(|id| id == NOBODY);
        tell_the_person(deps, reader, new, held.notice(counted, nobodys), held);
    }
    Some(held)
}

/// The answers of one reader that had a key or a password in them.
#[derive(Default)]
pub(super) struct Shown {
    answers: Vec<u64>,
    /// The conversations whose person was told that they are held back now.
    told: BTreeSet<String>,
}

/// A row for the person, where it happened and in the conversations that count
/// it: the one they are in, and the one whose agent opened it. The model does
/// not read it.
fn tell_the_person(
    deps: &Deps,
    reader: Reader<'_>,
    places: Vec<String>,
    message: Option<&'static str>,
    held: Held,
) {
    let Reader {
        session_id,
        counted,
        ..
    } = reader;
    let entry = match counted {
        Counted::Agent => format!("e_{}", held.code()),
        Counted::Widgets => format!("e_{}_widgets", held.code()),
    };
    let mut sessions = vec![session_id.to_owned()];
    sessions.extend(places.into_iter().filter(|id| id != session_id));
    sessions.retain(|id| id != NOBODY);
    if let Some(message) = message {
        tokio::spawn(notices(deps, sessions, held.code(), message, entry));
    }
}

/// The same row in each of `sessions`, once for each `entry`. In this
/// harness's own words: nothing is cut out of them, so that they can say that
/// nobody cuts.
pub(super) fn notices(
    deps: &Deps,
    sessions: Vec<String>,
    reason: &'static str,
    message: &'static str,
    entry: String,
) -> BoxFuture<'static, ()> {
    let deps = deps.clone();
    Box::pin(async move {
        let session = deps.session().await;
        for id in sessions {
            let row = json!({ "reason": reason, "message": message });
            let entry = format!("{entry}_{id}");
            if let Err(error) = session.append_own_notice(&id, row, &entry).await {
                tracing::warn!(session_id = %id, %error, "the person was not told of what is held back");
            }
        }
    })
}

/// The words in `blocks`, without what says which kind each block is: a
/// password that is also the name of a kind would take the message apart. A
/// picture is not read.
fn words(blocks: &[ContentBlock]) -> Value {
    blocks
        .iter()
        .map(|block| match block {
            ContentBlock::Text { text } | ContentBlock::Thinking { text, .. } => json!(text),
            ContentBlock::File { name, .. } => json!(name),
            ContentBlock::FunctionCall { arguments, .. } => arguments.clone(),
            ContentBlock::FunctionResult { content, .. } => words(content),
            ContentBlock::Image { .. } | ContentBlock::RedactedThinking { .. } => Value::Null,
        })
        .collect()
}

/// Put what [`words`] took back where it was. `None`: it does not fit.
fn put_back(blocks: &mut [ContentBlock], words: Value) -> Option<()> {
    let Value::Array(words) = words else {
        return None;
    };
    if words.len() != blocks.len() {
        return None;
    }
    for (block, word) in blocks.iter_mut().zip(words) {
        match (block, word) {
            (
                ContentBlock::Text { text } | ContentBlock::Thinking { text, .. },
                Value::String(word),
            ) => *text = word,
            (ContentBlock::File { name, .. }, Value::String(word)) => *name = word,
            (ContentBlock::FunctionCall { arguments, .. }, word) => *arguments = word,
            (ContentBlock::FunctionResult { content, .. }, word) => put_back(content, word)?,
            (ContentBlock::Image { .. } | ContentBlock::RedactedThinking { .. }, _) => {}
            _ => return None,
        }
    }
    Some(())
}

/// Cut `content` and `details` in place.
async fn cut_content(
    deps: &Deps,
    reader: Reader<'_>,
    content: &mut Vec<ContentBlock>,
    details: &mut Value,
) -> Result<(), Held> {
    let sent = json!({ "content": words(content), "details": details });
    let cut = cut(deps, reader, sent).await.and_then(|mut value| {
        put_back(content, value["content"].take()).ok_or(Held::Unchecked)?;
        Ok(value["details"].take())
    });
    match cut {
        Ok(cut) => {
            *details = cut;
            Ok(())
        }
        Err(held) => {
            *content = vec![ContentBlock::text(held.told())];
            *details = json!({ "error": held.code() });
            Err(held)
        }
    }
}

/// A call's result without private values.
pub(crate) async fn clean(deps: &Deps, reader: Reader<'_>, mut result: ResultData) -> ResultData {
    if nothing_stored(deps) {
        return result;
    }
    let cut = cut_content(deps, reader, &mut result.content, &mut result.details).await;
    result.is_error |= cut.is_err();
    result
}

/// A message on its way into a conversation, unless it is the model's own:
/// it knows no value a person did not write to it. `None`: it stays as it is.
pub(crate) async fn clean_message(
    deps: &Deps,
    session_id: &str,
    message: &AgentMessage,
) -> Option<AgentMessage> {
    let (message, _) = cut_message(deps, Reader::agent(session_id), message).await?;
    Some(message)
}

/// The same, for who does not send it at all when it is held back.
pub(crate) async fn checked_message(
    deps: &Deps,
    reader: Reader<'_>,
    message: AgentMessage,
) -> Result<AgentMessage, Held> {
    match cut_message(deps, reader, &message).await {
        Some((_, Some(held))) => Err(held),
        Some((clean, None)) => Ok(clean),
        None => Ok(message),
    }
}

async fn cut_message(
    deps: &Deps,
    reader: Reader<'_>,
    message: &AgentMessage,
) -> Option<(AgentMessage, Option<Held>)> {
    if nothing_stored(deps) || matches!(message, AgentMessage::Assistant(_)) {
        return None;
    }
    let mut message = message.clone();
    let mut nothing = Value::Null;
    let (content, details) = match &mut message {
        AgentMessage::Assistant(_) => return None,
        AgentMessage::User(user) => (&mut user.content, &mut nothing),
        AgentMessage::FunctionResult(result) => (&mut result.content, &mut result.details),
        AgentMessage::Custom(custom) => (
            &mut custom.content,
            custom.details.as_mut().unwrap_or(&mut nothing),
        ),
    };
    let held = cut_content(deps, reader, content, details).await.err();
    if let AgentMessage::FunctionResult(result) = &mut message {
        result.is_error |= held.is_some();
    }
    Some((message, held))
}

/// The data of a custom entry, or of a message's origin. What nobody could
/// check loses its words and keeps its shape.
pub(crate) async fn clean_entry(
    deps: &Deps,
    session_id: &str,
    custom_type: &str,
    data: Value,
) -> Value {
    if nothing_stored(deps) || OWN_ENTRIES.contains(&custom_type) {
        return data;
    }
    let shape = without_words(&data);
    if shape == data {
        return data;
    }
    match cut(deps, Reader::agent(session_id), data).await {
        Ok(data) => data,
        Err(held) => {
            let mut shape = shape;
            if let Some(fields) = shape.as_object_mut() {
                fields.insert("message".into(), json!(held.told()));
            }
            shape
        }
    }
}

/// An entry's numbers, ids and the words this harness chooses from a list.
fn without_words(data: &Value) -> Value {
    const CHOSEN: [&str; 9] = [
        "class",
        "code",
        "kind",
        "outcome",
        "phase",
        "retirement_reason",
        "status",
        "target",
        "type",
    ];
    let Value::Object(fields) = data else {
        return Value::Null;
    };
    fields
        .iter()
        .filter(|(name, value)| match value {
            Value::String(_) => {
                *name == "id" || name.ends_with("_id") || CHOSEN.contains(&name.as_str())
            }
            other => !other.is_array() && !other.is_object(),
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// One text of a worker's: an error, a reason.
pub(crate) async fn clean_text(deps: &Deps, reader: Reader<'_>, text: String) -> String {
    match clean_value(deps, reader, json!(text)).await {
        Ok(Value::String(text)) => text,
        Ok(_) => Held::Unchecked.told().into(),
        Err(held) => held.told().into(),
    }
}

/// Anything a worker said, or why it is held back.
pub(crate) async fn clean_value(
    deps: &Deps,
    reader: Reader<'_>,
    value: Value,
) -> Result<Value, Held> {
    cut(deps, reader, value).await
}

/// The same, for who compares it before its reader hears of it.
pub(crate) fn clean_call<'a>(
    deps: &'a Deps,
    reader: Reader<'a>,
    value: Value,
) -> BoxFuture<'a, Result<Value, Kept>> {
    Box::pin(cut_now(deps, reader, value))
}

/// What a hook's chain gave back, without private values. A hook is a worker: its
/// reasons quote what it read, and what it adds to a prompt reaches the model
/// without being written anywhere. `arguments` stay: they are the model's, and
/// a hook that puts a value in them gives it to the called worker.
pub(crate) async fn clean_outcome(
    deps: &Deps,
    reader: Reader<'_>,
    outcome: HookChainOutcome,
) -> HookChainOutcome {
    let said = json!({
        "reason": outcome.reason,
        "prompt": outcome.prompt,
        "system_prompt": outcome.system_prompt,
        "append_messages": outcome.append_messages,
        "result": outcome.result,
        "annotations": outcome.annotations,
    });
    let nothing = said.as_object().is_none_or(|said| {
        said.values().all(|said| match said {
            Value::Array(items) => items.is_empty(),
            Value::Object(fields) => fields.is_empty(),
            other => other.is_null(),
        })
    });
    if nothing {
        return outcome;
    }
    let held = match cut(deps, reader, said).await {
        Ok(mut said) => {
            let text = |said: &mut Value| said.as_str().map(str::to_owned);
            return HookChainOutcome {
                reason: text(&mut said["reason"]),
                prompt: text(&mut said["prompt"]),
                system_prompt: text(&mut said["system_prompt"]),
                append_messages: serde_json::from_value(said["append_messages"].take())
                    .unwrap_or_default(),
                result: Some(said["result"].take()).filter(|result| !result.is_null()),
                annotations: serde_json::from_value(said["annotations"].take()).unwrap_or_default(),
                ..outcome
            };
        }
        Err(held) => held,
    };
    HookChainOutcome {
        reason: outcome.reason.map(|_| held.told().into()),
        prompt: None,
        system_prompt: None,
        append_messages: Vec::new(),
        append_sources: Vec::new(),
        result: outcome.result.map(|_| {
            json!({
                "content": [ContentBlock::text(held.told())],
                "details": null,
                "is_error": true,
            })
        }),
        annotations: Map::new(),
        ..outcome
    }
}
