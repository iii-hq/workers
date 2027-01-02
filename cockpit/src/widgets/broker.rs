//! `widget::call`: the way out for the calls of a widget, and the only one.
//!
//! What holds a widget in is, in this order: the app's host, which lets the
//! script reach `widget::*` alone and fills in the pass and the touch by itself;
//! what is here; and the harness, which asks the rules of the conversation.
//! What the compiler says of a source is help for its author and holds nobody.
//!
//! **The pass.** The app opens a widget (`cockpit::widgets::open`) and gets
//! one, good for that widget at that version. It goes with every call and never
//! into the script. The host has other ways to call for a script (a file to
//! upload, the microphone), which send what the script wrote: without a pass
//! that is nothing.
//!
//! **The touch** is the app's word, as the pass is: `tap` names one touch of the
//! person. It is worth what the app is worth, which already calls whatever the
//! person may. It holds the script, not somebody with the engine's address.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::OnceCell;
use tokio::time::Instant;

use crate::widgets::lists::{does_more, never, only_reads, spends};
use crate::widgets::others::{Called, Made, Others, Outcome};
use crate::widgets::quota::{Quota, Wait};
use crate::widgets::shelf::Widget;

/// Passes at once: every place of every app where a widget is.
const PASSES: usize = 1_000;
/// A pass nobody used for so long is no longer known.
const IDLE: Duration = Duration::from_secs(12 * 60 * 60);
/// Reads: so many at once, and then this many a second.
const READS: f64 = 8.0;
const READS_A_SECOND: f64 = 1.0;
/// Calls of one pass that run at once.
const TOGETHER: usize = 8;
/// What one touch may change: a button does one thing, or a few.
const CHANGES: usize = 8;
/// What was pushed to a widget, as its script reads and observes it. It is no
/// function of the engine: this worker has the answer. So no list of the widget's
/// names it and no rule is asked, in the conversations of every harness.
pub const DATA: &str = "widget::data";
/// How long a touch is good for something new. The app says 5 s; its message
/// takes some of it.
const TOUCH: Duration = Duration::from_secs(10);
/// Touches remembered, so that one told twice runs once.
const TOUCHES: usize = 32;
/// An answer larger than this is not told twice.
const REMEMBERED: usize = 64 << 10;

/// Why a call didn't run. The rest of the codes are the harness's
/// (`harness::outside::call`).
pub mod codes {
    /// Unknown here: this worker started again, or nobody used it for long. The
    /// app opens the widget again.
    pub const PASS_GONE: &str = "pass_gone";
    /// A newer version was written: the app opens that one.
    pub const OLD_VERSION: &str = "old_version";
    pub const NOT_LISTED: &str = "not_listed";
    /// It may change something, and nobody touched the widget.
    pub const NEEDS_A_TAP: &str = "needs_a_tap";
    pub const TOO_OFTEN: &str = "too_often";
    /// It spends the quota of a service outside, and was read a moment ago.
    pub const TOO_SOON: &str = "too_soon";
    /// The same button was touched, and its first touch has no answer yet.
    pub const STILL_RUNNING: &str = "still_running";
    /// The conversation was put away: nothing of it runs, but for the reads of a
    /// page that the person keeps on the Dashboard.
    pub const ARCHIVED: &str = "archived";
    /// The person took the page off the Dashboard.
    pub const NOT_KEPT: &str = crate::widgets::error::codes::NOT_KEPT;
    /// The person hasn't seen that the page on the Dashboard may do this.
    pub const NOT_SEEN: &str = "not_seen";
    /// Who has to say so isn't here.
    pub const GATE_AWAY: &str = "gate_away";
}

/// A call as the app sends it.
#[derive(Debug, Clone, Default)]
pub struct Asked {
    pub pass: String,
    pub function_id: String,
    pub payload: Value,
    pub tap: Option<String>,
    pub yes: Option<String>,
}

/// Where the app draws what a pass is for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum At {
    /// In its conversation, or beside it.
    #[default]
    Chat,
    /// On the Dashboard, where the person keeps it. That they do is what this
    /// worker knows from `home`, never what the app says here.
    Dashboard,
}

/// One very call.
pub(crate) type Key = (String, [u8; 32]);

/// One touch, and what it started.
struct Touch {
    id: String,
    first: Instant,
    started: Vec<(Key, Arc<OnceCell<Called>>)>,
}

struct Pass {
    widget_id: String,
    version: u32,
    at: At,
    used: Instant,
    reads: f64,
    read_at: Instant,
    running: usize,
    changing: HashSet<Key>,
    touches: VecDeque<Touch>,
}

#[derive(Default)]
struct Passes(HashMap<String, Pass>);

/// Holds the passes, and asks `others`.
pub struct Broker {
    passes: Mutex<Passes>,
    quota: Quota,
    others: Arc<dyn Others>,
}

/// What a pass is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub widget_id: String,
    pub version: u32,
    pub at: At,
}

/// One more call of a pass runs, until this is dropped.
struct Running<'a> {
    broker: &'a Broker,
    pass: String,
    change: Option<Key>,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut passes = self.broker.passes();
        if let Some(pass) = passes.0.get_mut(&self.pass) {
            pass.running -= 1;
            if let Some(change) = &self.change {
                pass.changing.remove(change);
            }
        }
    }
}

/// Why nothing ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct No {
    pub code: &'static str,
    pub why: String,
}

pub fn no(code: &'static str, why: impl Into<String>) -> No {
    No {
        code,
        why: why.into(),
    }
}

impl From<No> for Called {
    fn from(No { code, why }: No) -> Self {
        Self::refused(code, why)
    }
}

/// Nothing runs for a conversation that was put away, and nothing is told, but
/// where the person keeps the page: there it still `reads`.
pub async fn not_put_away(
    others: &dyn Others,
    session_id: &str,
    at: At,
    reads: bool,
) -> Result<(), No> {
    let gone = "The conversation of this widget is not here any more.";
    match others.talk(session_id).await {
        Ok(Some(talk)) if talk.archived.is_none() || (reads && at == At::Dashboard) => Ok(()),
        Ok(Some(_)) => Err(no(
            codes::ARCHIVED,
            "The conversation of this widget is archived.",
        )),
        Ok(None) => Err(no("no_conversation", gone)),
        Err(refusal) => Err(no(codes::GATE_AWAY, refusal.message)),
    }
}

impl Broker {
    pub fn new(others: Arc<dyn Others>) -> Self {
        Self {
            passes: Mutex::default(),
            quota: Quota::default(),
            others,
        }
    }

    fn passes(&self) -> MutexGuard<'_, Passes> {
        self.passes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A new pass for `widget` as it is now, drawn `at` a place.
    pub fn open(&self, widget: &Widget, at: At) -> String {
        let mut passes = self.passes();
        passes.0.retain(|_, pass| pass.used.elapsed() < IDLE);
        if passes.0.len() >= PASSES {
            let oldest = passes.0.iter().min_by_key(|(_, pass)| pass.used);
            if let Some(id) = oldest.map(|(id, _)| id.clone()) {
                passes.0.remove(&id);
            }
        }
        let now = Instant::now();
        let id = format!("wp_{}", uuid::Uuid::new_v4().simple());
        let pass = Pass {
            widget_id: widget.id.clone(),
            version: widget.version(),
            at,
            used: now,
            reads: READS,
            read_at: now,
            running: 0,
            changing: HashSet::new(),
            touches: VecDeque::new(),
        };
        passes.0.insert(id.clone(), pass);
        id
    }

    /// What `pass` is for, when it is known.
    pub fn known(&self, pass: &str) -> Option<Opened> {
        let mut passes = self.passes();
        let pass = passes.0.get_mut(pass)?;
        if pass.used.elapsed() >= IDLE {
            return None;
        }
        pass.used = Instant::now();
        Some(Opened {
            widget_id: pass.widget_id.clone(),
            version: pass.version,
            at: pass.at,
        })
    }

    /// The widget is no longer here.
    pub fn forget(&self, widget_id: &str) {
        self.passes()
            .0
            .retain(|_, pass| pass.widget_id != widget_id);
    }

    /// Makes the call, or says why not. `widget` is what the pass is for, as it
    /// is now, and `at` where.
    pub async fn call(&self, widget: &Widget, at: At, asked: Asked) -> Called {
        let function_id = asked.function_id.as_str();
        if !widget.calls.iter().any(|listed| listed == function_id) {
            let why = format!("'{function_id}' isn't in the widget's `calls`.");
            return no(codes::NOT_LISTED, why).into();
        }
        if let Err(refused) = seen(widget, at, function_id, false) {
            return refused.into();
        }
        // Also what was listed by a worker that knew less.
        if let Some(why) = never(function_id, false) {
            let why = format!("'{function_id}' was refused: {why}.");
            return no("not_allowed", why).into();
        }
        // Whether it changes something isn't asked of a worker that is away.
        let ids = [asked.function_id.clone()];
        let known = self.others.functions(&ids).await;
        let known = known.as_ref().ok().and_then(|known| known.get(function_id));
        let made = Made {
            session_id: widget.session_id.clone(),
            by: widget.name(),
            function_id: asked.function_id.clone(),
            arguments: asked.payload,
            may_ask: asked.tap.is_some(),
            yes: asked.yes,
        };
        let more = does_more(function_id, known, &made.arguments);
        match (only_reads(function_id, known) && more.is_none(), asked.tap) {
            // What the person asked for by a touch isn't held back.
            (true, tap) => {
                let spends = tap.is_none() && spends(function_id, known);
                self.read(&asked.pass, at, &made, spends).await
            }
            (false, None) => {
                let what = match more {
                    Some(name) => format!("does more than read with `{name}`"),
                    None => "may change something".to_string(),
                };
                let why = format!(
                    "'{function_id}' {what}, so it runs only when the person touches the widget: call it from onPress."
                );
                no(codes::NEEDS_A_TAP, why).into()
            }
            (false, Some(tap)) => self.change(&asked.pass, at, &tap, made).await,
        }
    }

    /// [`DATA`], which `last` gives.
    pub async fn data(
        &self,
        widget: &Widget,
        at: At,
        pass: &str,
        last: impl FnOnce() -> Option<Value>,
    ) -> Called {
        let may = async {
            seen(widget, at, DATA, false)?;
            let running = self.read_begins(pass)?;
            not_put_away(self.others.as_ref(), &widget.session_id, at, true).await?;
            Ok(running)
        };
        match may.await {
            Ok(_running) => Called::done(last().unwrap_or_default()),
            Err(refused) => No::into(refused),
        }
    }

    async fn read(&self, pass: &str, at: At, made: &Made, spends: bool) -> Called {
        let _running = match self.read_begins(pass) {
            Ok(running) => running,
            Err(refused) => return refused.into(),
        };
        let session_id = &made.session_id;
        let taken = match spends.then(|| self.quota.take(session_id, pass, &key(made))) {
            Some(Err(wait)) => return too_soon(wait),
            Some(Ok(taken)) => Some(taken),
            None => None,
        };
        let called = self.make(made, at, true).await;
        if let (Some(taken), Outcome::Refused | Outcome::Asks) = (taken, called.outcome) {
            self.quota.give_back(session_id, taken);
        }
        match called.code.as_deref() {
            // The harness's word for "nobody is there to ask".
            Some("would_ask") => no(
                codes::NEEDS_A_TAP,
                "In this conversation the person is asked before this runs: call it from onPress.",
            )
            .into(),
            _ => called,
        }
    }

    fn read_begins(&self, id: &str) -> Result<Running<'_>, No> {
        let mut passes = self.passes();
        let pass = passes.0.get_mut(id).ok_or_else(pass_gone)?;
        let since = pass.read_at.elapsed().as_secs_f64();
        pass.read_at = Instant::now();
        pass.reads = (pass.reads + since * READS_A_SECOND).min(READS);
        if pass.reads < 1.0 || pass.running >= TOGETHER {
            return Err(no(
                codes::TOO_OFTEN,
                "A widget reads about once a second. Observe with iii.on what changes often.",
            ));
        }
        pass.reads -= 1.0;
        pass.running += 1;
        Ok(Running {
            broker: self,
            pass: id.to_string(),
            change: None,
        })
    }

    /// A call the person asked for by touching the widget.
    async fn change(&self, pass: &str, at: At, tap: &str, made: Made) -> Called {
        let key = key(&made);
        let started = match self.touched(pass, tap, &key) {
            Ok(started) => started,
            Err(refused) => return refused.into(),
        };
        // A touch told twice, after the app lost the first answer, waits for it
        // here and gets the same one. What didn't run is asked again.
        let ran = started
            .get_or_try_init(async || {
                let _running = self.change_begins(pass, &key)?;
                let called = self.make(&made, at, false).await;
                match called.outcome {
                    Outcome::Done | Outcome::Failed => Ok(called),
                    Outcome::Refused | Outcome::Asks => Err(called),
                }
            })
            .await;
        let called = match ran {
            Ok(called) => called.clone(),
            Err(called) => return called,
        };
        if size(&called) > REMEMBERED {
            self.ran_only(pass, tap, &key);
        }
        called
    }

    /// What `key` started in this touch.
    fn touched(&self, id: &str, tap: &str, key: &Key) -> Result<Arc<OnceCell<Called>>, No> {
        let mut passes = self.passes();
        let pass = passes.0.get_mut(id).ok_or_else(pass_gone)?;
        if !pass.touches.iter().any(|touch| touch.id == tap) {
            pass.touches.push_back(Touch {
                id: tap.to_string(),
                first: Instant::now(),
                started: Vec::new(),
            });
            if pass.touches.len() > TOUCHES {
                pass.touches.pop_front();
            }
        }
        let touch = pass.touches.iter_mut().find(|touch| touch.id == tap);
        let touch = touch.expect("put there above");
        if let Some((_, started)) = touch.started.iter().find(|(one, _)| one == key) {
            return Ok(started.clone());
        }
        if touch.first.elapsed() > TOUCH {
            return Err(no(
                codes::NEEDS_A_TAP,
                "The touch was too long ago: call right from onPress.",
            ));
        }
        if touch.started.len() >= CHANGES {
            return Err(no(
                codes::TOO_OFTEN,
                "One touch changes a few things, and this one did: let the person touch again.",
            ));
        }
        let started = Arc::new(OnceCell::new());
        touch.started.push((key.clone(), started.clone()));
        Ok(started)
    }

    fn change_begins(&self, id: &str, key: &Key) -> Result<Running<'_>, No> {
        let mut passes = self.passes();
        let pass = passes.0.get_mut(id).ok_or_else(pass_gone)?;
        if pass.changing.contains(key) {
            return Err(no(
                codes::STILL_RUNNING,
                "The same was asked for a moment ago and has no answer yet.",
            ));
        }
        if pass.running >= TOGETHER {
            return Err(no(
                codes::TOO_OFTEN,
                "Too many calls of this widget have no answer yet.",
            ));
        }
        pass.running += 1;
        pass.changing.insert(key.clone());
        Ok(Running {
            broker: self,
            pass: id.to_string(),
            change: Some(key.clone()),
        })
    }

    /// Keeps that it ran, and not its long answer.
    fn ran_only(&self, id: &str, tap: &str, key: &Key) {
        let mut passes = self.passes();
        let Some(pass) = passes.0.get_mut(id) else {
            return;
        };
        let touch = pass.touches.iter_mut().find(|touch| touch.id == tap);
        let started = touch.into_iter().flat_map(|touch| &mut touch.started);
        for (_, cell) in started.filter(|(one, _)| one == key) {
            let short = Called {
                outcome: Outcome::Failed,
                ..Called::refused(
                    "too_big",
                    "It ran, and its answer was too long to be told twice.",
                )
            };
            *cell = Arc::new(OnceCell::new_with(Some(short)));
        }
    }

    /// By the rules of the conversation, which the harness knows. Without it
    /// nothing runs.
    async fn make(&self, made: &Made, at: At, reads: bool) -> Called {
        let others = self.others.as_ref();
        if let Err(refused) = not_put_away(others, &made.session_id, at, reads).await {
            return refused.into();
        }
        match self.others.call(made).await {
            Ok(called) => called,
            Err(refusal) => {
                tracing::warn!(by = %made.by, function_id = %made.function_id, "a widget's call was not made: {refusal}");
                no(codes::GATE_AWAY, refusal.message).into()
            }
        }
    }
}

/// On the Dashboard the agent's new version does no more than the person saw.
pub fn seen(widget: &Widget, at: At, function_id: &str, observe: bool) -> Result<(), No> {
    if at == At::Chat {
        return Ok(());
    }
    let Some(saw) = &widget.dashboard else {
        let why = "The person took this page off the Dashboard.";
        return Err(no(codes::NOT_KEPT, why));
    };
    let list = if observe { &saw.observes } else { &saw.calls };
    match function_id == DATA || list.contains(function_id) {
        true => Ok(()),
        false => Err(no(
            codes::NOT_SEEN,
            format!("'{function_id}' is new in this page, and the person hasn't seen it yet."),
        )),
    }
}

fn key(made: &Made) -> Key {
    let hash = Sha256::digest(made.arguments.to_string());
    (made.function_id.clone(), hash.into())
}

/// In words that a widget may show the person, with what is left in whole seconds.
fn too_soon(wait: Wait) -> Called {
    let (why, left) = match wait {
        Wait::Same(left) => ("This was read less than a minute ago", left),
        Wait::All(left) => (
            "The widgets of this conversation read a lot from services outside",
            left,
        ),
    };
    let ms = left.as_millis().max(1) as u64;
    Called {
        retry_ms: Some(ms),
        ..Called::refused(
            codes::TOO_SOON,
            format!("{why}. It can be read again in {} s.", ms.div_ceil(1_000)),
        )
    }
}

pub fn pass_gone() -> No {
    no(codes::PASS_GONE, "Open the widget again.")
}

fn size(called: &Called) -> usize {
    let value = called.value.as_ref();
    value.map_or(0, |value| value.to_string().len())
}
