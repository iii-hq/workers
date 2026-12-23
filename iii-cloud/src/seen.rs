//! What is said of a problem once the time to look for it is over. It begins at `not_known`. `held` takes every one of
//! these, read at one moment, and the first that is missing, unread or late is the reason that is told:
//!
//! 1. it runs, with the worker the problem is about;
//! 2. what serves is what was changed;
//! 3. iii cloud has counted the requests until the end;
//! 4. it was used: requests came, or messages went through the queue that failed;
//! 5. nothing fails: no request, or no larger a share than before the problem, and no message;
//! 6. the problem isn't there: the log doesn't say it, was read to the last line or searched, and has the right time;
//!    and nothing restarted but what the agent did;
//! 7. nothing new is wrong: the log has no error that it didn't have before;
//! 8. it was watched for as long as the problem took to show.
//!
//! Nothing is read here: `verify.rs` reads, and `verdict` says what comes of it.

use chrono::{DateTime, Duration, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::CloudError;
use crate::moment::{
    self, Counted, Evidence, Flow, HealthEvent, Moment, TrafficPoint, WorkerHealth, time,
};
use crate::said::{LogLevel, Said as Log, SaidGroup};
use crate::verify::{Baseline, Sign, VerifyState, failing_at, not_read};

/// What was seen of the problem since what the agent changed serves. Only facts, and each is absent when it was not
/// read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Seen {
    /// The time that was looked at, without a gap: all that is said of the problem is said of it.
    pub from: String,
    /// As far as the last look could see. The log comes a little late, so this is a little before that look.
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requests: Option<SeenRequests>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue: Option<SeenQueue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<SeenLog>,
}

/// The requests of the minutes that iii cloud counted wholly after the change. It counts every 5 minutes, so `from` is
/// later than the change, and `to` is when it last counted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SeenRequests {
    pub counted: u64,
    /// Of those, answered with a 5xx.
    pub failed: u64,
    pub from: String,
    pub to: String,
    /// The hour before the version that had the problem went live. Absent when that is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<RequestsBefore>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RequestsBefore {
    pub counted: u64,
    pub failed: u64,
}

/// The queue that failed when the problem was there: only one of the worker the problem is about.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SeenQueue {
    /// The function it calls.
    pub name: String,
    /// Messages that went through, and tries that failed, since the change.
    pub out: u64,
    pub failed: u64,
    /// Messages that wait now.
    pub waiting: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SeenLog {
    /// Every line was read. When not, iii cloud was asked for the problem's own words.
    pub whole: bool,
}

/// Something a person should weigh beside what was seen: one fact, with its numbers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Doubt {
    pub kind: DoubtKind,
    /// One or two sentences, ready to show. In `new_error` they quote the log: an agent gets them without its words.
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DoubtKind {
    /// It took longer to show the first time than it was looked at now.
    TookLonger,
    /// It shows so seldom that it may only not have shown yet.
    Rare,
    /// Nothing that could show it came: no request, or no message through its queue.
    Unused,
    /// Requests failed in the minutes that can't be put before or after the change.
    Around,
    /// Requests fail, a queue has messages to try again, or more of them wait.
    StillFailing,
    /// The log says an error that it did not say before the first change, or says one ten times as often. Any worker's.
    NewError,
    /// Something restarted, or was scaled, and the agent did not ask for it.
    Restarted,
    /// No request and no queue failed with it: a schedule may start it, and iii cloud doesn't say when one ran.
    NoCause,
    /// The newest line of the log was old: it comes late, or nothing was written for a while.
    LateLog,
    /// iii cloud did not count the requests until the end, or they could not be read.
    NotCounted,
    /// Another version, or another value, took the place of what the agent changed: it is not looked at any more.
    Replaced,
}

/// iii cloud counts the requests this often, and tells them after that.
pub(crate) const COUNTS_MINUTES: i64 = 5;
/// Nobody waits longer than this.
pub(crate) const MOST_MINUTES: i64 = 30;
/// Fewer failed requests than this don't say that it is worse.
const FAILED_LEAST: u64 = 3;
/// A share of fewer requests than this is no share.
const ENOUGH: u64 = 50;

/// What the agent hears of a `came_back`, before what was seen.
const BACK: &str = "The problem is back.";
pub(crate) const WORSE: &str = "It is not well after your change.";

// Why it is not known, as the person reads it.
const NOT_ASKED: &str = "iii cloud was not asked yet.";
const STOPPED: &str = "It is stopped now, so nobody knows.";
const DOWN: &str = "It is down now, so nobody knows.";
const NO_ENGINE: &str = "Its engine is not ready, so nobody knows.";
const NOT_LOOKED: &str = "iii cloud has not looked whether it still runs.";
const MOVING: &str = "Another version is going live there now.";
const NOT_SAID: &str = "iii cloud did not say which version served when this was changed.";
const ANOTHER: &str = "Another version serves there now, so nobody knows what this change did.";
const NOT_COUNTED: &str = "iii cloud has not counted the last requests yet.";
const NO_CAUSE: &str = "No request failed with it, so it may come from a schedule, and iii cloud doesn't say whether one ran again. Look at it yourself.";
const UNUSED: &str = "Nobody used it in that time, so nobody knows.";
const NO_TIME: &str =
    "Nobody knows how long it took to show, so nobody knows how long to watch it.";
/// Before the words of the log.
const NEW: &str = "has an error that was not there before the change: “";

/// Why something is not known.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Missing {
    pub why: String,
    /// It may be known a little later.
    pub later: bool,
}

pub(crate) type Fact<T> = Result<T, Missing>;

pub(crate) fn later(why: impl Into<String>) -> Missing {
    let why = why.into();
    Missing { why, later: true }
}

pub(crate) fn never(why: impl Into<String>) -> Missing {
    let why = why.into();
    Missing { why, later: false }
}

pub(crate) fn unread(e: CloudError) -> Missing {
    later(not_read(&e))
}

fn need(proven: bool, or: Missing) -> Fact<()> {
    if proven { Ok(()) } else { Err(or) }
}

/// The requests that iii cloud counted.
#[derive(Debug, Clone, Default)]
pub(crate) struct Counts {
    as_of: Option<DateTime<Utc>>,
    /// Since the change: this many failed, of that many, and when one first did.
    since: (u64, u64),
    failed_at: Option<DateTime<Utc>>,
    /// For this long.
    watched: Duration,
    /// The same before the problem was there.
    before: (u64, u64),
    /// Some failed while the problem was there.
    pub caused: bool,
}

impl Counts {
    /// `now`: since the change, which was made before `from`. It spreads what it counted from one time to the next
    /// (`every`: `COUNTS_MINUTES`) over the minutes between them: what came before the change may be in the minutes before
    /// its first count since then.
    pub fn of(now: &Counted, from: DateTime<Utc>, every: Duration, sign: &Sign) -> Self {
        let mut out = Self {
            as_of: now.as_of,
            caused: sign.requests,
            ..Self::default()
        };
        let whole = |t: DateTime<Utc>| (t - from).num_milliseconds() / every.num_milliseconds();
        let Some((as_of, n)) = now.as_of.map(|t| (t, whole(t))).filter(|(_, n)| *n > 0) else {
            return out;
        };
        out.watched = Duration::minutes(n.saturating_mul(COUNTS_MINUTES));
        let first = as_of - every * i32::try_from(n).unwrap_or(i32::MAX);
        let since = |b: &&TrafficPoint| time(&b.start) >= Some(first);
        for b in now.buckets.iter().filter(since) {
            out.since = (out.since.0 + b.errors, out.since.1 + b.requests);
            if b.errors > 0 {
                out.failed_at = out.failed_at.or(time(&b.start));
            }
        }
        out
    }

    /// `then`: around when the problem was first there, at `first`.
    pub fn before(&mut self, then: &Counted, first: DateTime<Utc>, every: Duration, sign: &Sign) {
        self.caused |= failing_at(&then.buckets, &sign.at);
        let calm =
            |b: &&TrafficPoint| time(&b.start).is_some_and(|at| at + then.step + every <= first);
        for b in then.buckets.iter().filter(calm) {
            self.before = (self.before.0 + b.errors, self.before.1 + b.requests);
        }
    }
}

/// A function of a queue that failed since the problem was first there.
#[derive(Debug, Clone, Default)]
pub(crate) struct Queue {
    name: String,
    /// While the problem was there.
    failed: bool,
    /// After the change: a message for good, and how many tries.
    failed_again: Option<DateTime<Utc>>,
    tries: u64,
    /// Messages that went through since the change.
    out: u64,
    retrying: u64,
    waiting: u64,
    /// The most that waited before the problem was there.
    waited: u64,
}

impl Queue {
    /// None: it did not fail since `first`. The change was made before `from`. A time is the minute it was in.
    pub fn of(f: Flow, first: DateTime<Utc>, from: DateTime<Utc>) -> Option<Self> {
        let (since, before): (Vec<_>, Vec<_>) = f.minutes.iter().partition(|m| m.at >= from);
        let (then, calm): (Vec<_>, Vec<_>) = before
            .into_iter()
            .partition(|m| m.at + Duration::minutes(1) > first);
        let last = f
            .last_failed_at
            .filter(|at| *at + Duration::minutes(1) > first);
        let again = last.filter(|at| *at >= from);
        let tries = since.iter().map(|m| m.failed_tries).sum();
        let failed = last > again || then.iter().any(|m| m.failed_tries > 0);
        (failed || again.is_some() || tries > 0).then(|| Self {
            name: f.name,
            failed,
            failed_again: again,
            tries,
            out: since.iter().map(|m| m.out).sum(),
            retrying: f.retrying,
            waiting: f.waiting,
            waited: calm.iter().map(|m| m.waiting).max().unwrap_or(0),
        })
    }
}

/// What was read at one look, all of one moment. It begins with nothing read, and nothing is taken for granted.
#[derive(Debug, Clone)]
pub(crate) struct Proofs<'a> {
    pub m: &'a Moment,
    pub sign: &'a Sign,
    /// How it was when the hand-off started.
    pub then: Baseline,
    /// The time that is looked at ends here.
    pub until: DateTime<Utc>,
    pub health: Fact<moment::Health>,
    /// Since the change, without the one the agent asked for.
    pub restarts: Vec<HealthEvent>,
    /// The deployment that has the change.
    pub changed: Option<String>,
    /// The one that serves, and whether another is on its way.
    pub serves: Fact<(Option<String>, bool)>,
    pub counts: Fact<Counts>,
    pub queues: Fact<Vec<Queue>>,
    /// The log says the problem again: how often, and when first.
    pub said: Option<Times>,
    /// It doesn't, and would have been heard.
    pub silent: Fact<()>,
    /// An error it didn't say before the change: who says it, and what.
    pub new: Fact<Option<(String, String)>>,
}

/// How often something was said, and when first.
pub(crate) type Times = (String, Option<DateTime<Utc>>);

/// What comes of a look.
#[derive(Debug, PartialEq)]
pub(crate) struct Verdict {
    pub state: VerifyState,
    pub note: String,
    /// What the agent hears of a `came_back`, before the note.
    pub why: &'static str,
    /// When it was first there again.
    pub first: Option<DateTime<Utc>>,
    /// Another look may say something else.
    pub later: bool,
}

impl Verdict {
    fn of(state: VerifyState, note: String) -> Self {
        Self {
            state,
            note,
            why: "",
            first: None,
            later: false,
        }
    }

    pub fn back(why: &'static str, note: String, first: Option<DateTime<Utc>>) -> Self {
        Self {
            why,
            first,
            ..Self::of(VerifyState::CameBack, note)
        }
    }

    pub fn not_known(Missing { why, later }: Missing) -> Self {
        Self {
            later,
            ..Self::of(VerifyState::NotKnown, why)
        }
    }
}

/// From what was read to what is said of it, and nothing else.
pub(crate) fn verdict(p: &Proofs) -> Verdict {
    p.back().unwrap_or_else(|| match p.proven() {
        Ok(note) => Verdict::of(VerifyState::NotSeen, note),
        Err(missing) => Verdict::not_known(missing),
    })
}

impl<'a> Proofs<'a> {
    pub fn none(m: &'a Moment, sign: &'a Sign, until: DateTime<Utc>) -> Self {
        Self {
            m,
            sign,
            then: Baseline::default(),
            until,
            health: Err(later(NOT_ASKED)),
            restarts: vec![],
            changed: None,
            serves: Err(later(NOT_ASKED)),
            counts: Err(later(NOT_ASKED)),
            queues: Err(later(NOT_ASKED)),
            said: None,
            silent: Err(later(NOT_ASKED)),
            new: Err(later(NOT_ASKED)),
        }
    }

    /// The problem is there again, or what runs is worse than before the change.
    fn back(&self) -> Option<Verdict> {
        if let Some((times, first)) = &self.said {
            return Some(Verdict::back(BACK, times.clone(), *first));
        }
        if let Some((group, worker)) = &self.sign.restarted {
            let own = || self.restarts.iter().filter(|x| names(x, group, worker));
            if let n @ 1.. = own().count() {
                let first = own().filter_map(|x| time(&x.at)).min();
                return Some(Verdict::back(BACK, format!("It {}.", starts(n)), first));
            }
        }
        let counts = self.counts.as_ref().ok();
        let failed = |c: &Counts, why| {
            let note = format!("{} of {} requests failed.", c.since.0, c.since.1);
            Some(Verdict::back(why, note, c.failed_at))
        };
        let then = self.sign.failed;
        if let Some(c) = counts.filter(|c| then.is_some_and(|b| fails_again(b, c.since))) {
            return failed(c, BACK);
        }
        let mut queues = self.queues.iter().flatten();
        if let Some(q) = queues.find(|q| q.failed && q.failed_again.is_some()) {
            let note = format!("{} failed again.", q.name);
            return Some(Verdict::back(BACK, note, q.failed_again));
        }
        let unwell = |h| unwell(h, &self.restarts, self.m, &self.then);
        let (worse, unready) = self.health.as_ref().map_or((None, None), unwell);
        if let Some(what) = worse {
            return Some(Verdict::back(WORSE, what, None));
        }
        if let Some(c) = counts.filter(|c| fails_more(self.then.failed, c.since)) {
            return failed(c, WORSE);
        }
        // It may be starting.
        unready.map(|what| Verdict {
            later: true,
            ..Verdict::back(WORSE, what, None)
        })
    }

    /// Every proof that it is gone, or the first that is missing. And what to say beside it.
    fn proven(&self) -> Fact<String> {
        let note = self.beside_the_log()?;
        self.silent.clone()?;
        match self.new.clone()? {
            Some((who, what)) => Err(never(format!("{who} {NEW}{what}”."))),
            None => Ok(note),
        }
    }

    /// The proofs that take no log.
    pub fn beside_the_log(&self) -> Fact<String> {
        let health = self.health.as_ref().map_err(Missing::clone)?;
        let is = |word: &Option<String>, what| word.as_deref() == Some(what);
        let up = !is(&health.status, "down") && health.status.is_some();
        need(!is(&health.status, "stopped"), later(STOPPED))?;
        need(up, later(DOWN))?;
        need(is(&health.engine, "ready"), later(NO_ENGINE))?;
        need(health.checked_at >= Some(self.until), later(NOT_LOOKED))?;
        let workers = self.sign.workers(self.m);
        for worker in &workers {
            let of = |w: &&WorkerHealth| {
                self.m.group.as_ref().is_none_or(|g| *g == w.group)
                    && worker.as_ref().is_none_or(|x| *x == w.worker)
            };
            let name = worker.as_deref().unwrap_or("What it is about");
            let gone = later(format!("{name} does not run there now."));
            // One that is not ready was told already.
            need(health.all.iter().any(|w| of(&w)), gone)?;
        }

        let (serves, moving) = self.serves.as_ref().map_err(Missing::clone)?;
        need(!moving, later(MOVING))?;
        need(self.changed.is_some(), never(NOT_SAID))?;
        need(*serves == self.changed, never(ANOTHER))?;

        let counts = self.counts.as_ref().map_err(Missing::clone)?;
        need(counts.as_of >= Some(self.until), later(NOT_COUNTED))?;

        let (errors, requests) = counts.since;
        let none = vec![];
        let queues = match counts.caused {
            true => &none,
            false => self.queues.as_ref().map_err(Missing::clone)?,
        };
        let caused = counts.caused || !queues.is_empty() || self.sign.restarted.is_some();
        need(caused, never(NO_CAUSE))?;
        need(requests > 0 || !queues.is_empty(), later(UNUSED))?;
        for q in queues {
            let unused = format!(
                "No message went through {} in that time, so nobody knows.",
                q.name
            );
            need(q.out > 0, later(unused))?;
        }

        for q in queues {
            let well = q.failed_again.is_none() && q.tries == 0;
            let more = format!("More messages wait for {} than before the problem.", q.name);
            need(well, never(format!("{} failed since the change.", q.name)))?;
            need(
                q.retrying == 0,
                later(format!("{} still has messages to try again.", q.name)),
            )?;
            need(q.waiting <= q.waited, later(more))?;
        }
        let well = errors == 0 || fails_no_more(counts.before, counts.since);
        need(
            well,
            never(format!(
                "{errors} of {requests} requests failed since the change."
            )),
        )?;

        let took = self.sign.took.ok_or_else(|| never(NO_TIME))?;
        let short = format!(
            "It took {} to show, and was watched for {MOST_MINUTES} minutes.",
            long(took)
        );
        need(took <= Duration::minutes(MOST_MINUTES), never(short))?;
        need(counts.watched >= took, later(NOT_COUNTED))?;
        let about = |x: &&HealthEvent| {
            names(x, &self.m.group, &None)
                && (workers.contains(&None) || workers.contains(&x.worker))
        };
        let n = self.restarts.iter().filter(about).count();
        need(n == 0, never(format!("It {} since the change.", starts(n))))?;

        let out: u64 = queues.iter().map(|q| q.out).sum();
        let through = "through the queue that failed, and";
        Ok(match (out, errors, requests) {
            (1, ..) => format!("1 message went {through} it did not fail."),
            (2.., ..) => format!("{out} messages went {through} none failed."),
            (_, 1.., _) => {
                format!("{errors} of {requests} requests failed, no more than before the problem.")
            }
            (_, _, 1) => "1 request, and it did not fail.".into(),
            _ => format!("{requests} requests, nothing failed."),
        })
    }
}

/// `note`, as an agent reads it: what the log says is in its evidence, marked as others' words, and nowhere else.
pub(crate) fn without_words(note: String) -> String {
    match note.split_once(NEW) {
        Some((who, _)) => format!("{who}{}.", NEW.trim_end_matches(": “")),
        None => note,
    }
}

/// `restarted once`, `restarted 3 times`.
fn starts(n: usize) -> String {
    match n {
        1 => "restarted once".into(),
        n => format!("restarted {n} times"),
    }
}

/// `45 minutes`, `6 hours`, `3 days`.
fn long(d: Duration) -> String {
    match d.num_minutes() {
        m @ ..120 => format!("{m} minutes"),
        m @ ..2880 => format!("{} hours", (m + 30) / 60),
        m => format!("{} days", (m + 720) / 1440),
    }
}

/// `orders is`, `orders and mail are`.
pub(crate) fn are(names: &[&str]) -> String {
    match names {
        [one] => format!("{one} is"),
        [first, last] => format!("{first} and {last} are"),
        [first, rest @ ..] => format!("{first} and {} more are", rest.len()),
        [] => "Nothing is".into(),
    }
}

/// The restart is one of this group and worker (None: any).
pub(crate) fn names(e: &HealthEvent, group: &Option<String>, worker: &Option<String>) -> bool {
    (worker.is_none() || e.worker == *worker) && (group.is_none() || e.group == *group)
}

/// An error of the workers it is about that they didn't say before the change.
pub(crate) fn new_error<'a>(
    sign: &Sign,
    m: &Moment,
    told: &'a Log,
    before: Option<&Log>,
    e: &Evidence,
) -> Option<&'a SaidGroup> {
    let workers = sign.workers(m);
    let known = |g: &SaidGroup| {
        let is = |worker: &Option<String>, say: &str| {
            g.worker == *worker && moment::same_words(say, &g.say)
        };
        let evidence = &e.written_by_others.said;
        evidence
            .iter()
            .any(|s| s.id == g.id || is(&s.worker, &s.say))
            || before.is_some_and(|b| b.groups.iter().any(|x| is(&x.worker, &x.say)))
    };
    let errors = told.groups.iter().filter(|g| g.level >= LogLevel::Error);
    errors
        .filter(|g| workers.contains(&None) || workers.contains(&g.worker))
        .find(|g| !known(g))
}

/// What is worse there than when the problem was found, and what is only not ready yet. A worker that was so already,
/// and that the moment is not about, is another problem.
fn unwell(
    now: &moment::Health,
    restarts: &[HealthEvent],
    m: &Moment,
    then: &Baseline,
) -> (Option<String>, Option<String>) {
    let before = |w: &WorkerHealth| {
        then.workers
            .iter()
            .find(|x| (&x.group, &x.worker) == (&w.group, &w.worker))
    };
    let about = |w: &WorkerHealth| {
        m.worker.as_ref().is_none_or(|x| *x == w.worker)
            && m.group.as_ref().is_none_or(|x| *x == w.group)
    };
    let ill: Vec<&WorkerHealth> = now
        .workers
        .iter()
        .filter(|w| !w.ready || w.crashloop)
        .filter(|w| about(w) || before(w).is_none_or(|b| b.ready && !b.crashloop))
        .collect();
    let names =
        |of: Vec<&&WorkerHealth>| -> Vec<String> { of.iter().map(|w| w.worker.clone()).collect() };
    let told = |names: &[String], what: &str| {
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        (!names.is_empty()).then(|| format!("{} {what}", are(&names)))
    };
    // One that was in a crash loop then may still be told so for a while.
    let looping = names(
        ill.iter()
            .filter(|w| w.crashloop)
            .filter(|w| {
                before(w).is_none_or(|b| !b.crashloop)
                    || restarts
                        .iter()
                        .any(|e| e.worker.as_ref() == Some(&w.worker))
            })
            .collect(),
    );
    if let Some(what) = told(&looping, "crashing over and over.") {
        return (Some(what), None);
    }
    if restarts.len() > then.restarts.max(1) {
        return (
            Some(format!(
                "Something there restarted {} times.",
                restarts.len()
            )),
            None,
        );
    }
    let unready = told(&names(ill.iter().collect()), "not ready.").or_else(|| {
        (now.status.as_deref() == Some("down") && then.health.as_deref() != Some("down"))
            .then(|| "iii cloud says it is down.".to_string())
    });
    (None, unready)
}

/// Many more requests fail than when the problem was found: half of them, or one in five and that many more.
fn fails_more(then: Option<(u64, u64)>, now: (u64, u64)) -> bool {
    let (errors, requests) = now;
    if errors < FAILED_LEAST || requests == 0 {
        return false;
    }
    let share = |errors: u64, requests: u64| match requests {
        0 => 0.0,
        _ => errors as f64 / requests as f64,
    };
    let now = share(errors, requests);
    let then = then.map_or(0.0, |(e, r)| share(e, r));
    now >= 0.5 || now >= 0.2 && now >= then + 0.2
}

/// At least half as often as then. A few that fail are always there; when it was not counted then, one in five.
fn fails_again(then: (u64, u64), now: (u64, u64)) -> bool {
    let (errors, requests) = now;
    if errors == 0 || requests == 0 {
        return false;
    }
    match then {
        (0, _) | (_, 0) => errors * 5 >= requests,
        (e, r) => errors as u128 * r as u128 * 2 >= e as u128 * requests as u128,
    }
}

/// No larger a share than before the problem was there, of enough requests both times.
fn fails_no_more(before: (u64, u64), now: (u64, u64)) -> bool {
    before.1.min(now.1) >= ENOUGH
        && now.0 as u128 * before.1 as u128 <= before.0 as u128 * now.1 as u128
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moment::{FlowMinute, Health};
    use VerifyState::{CameBack, NotKnown, NotSeen};

    /// Minutes after the change, which was made at 12:00. The problem was first there at 11:38, two minutes after the
    /// version before went live, and is looked for until 12:05.
    fn at(minutes: i64) -> DateTime<Utc> {
        time("2026-12-01T12:00:00Z").unwrap() + Duration::minutes(minutes)
    }

    /// What iii cloud answered.
    struct Read {
        m: Moment,
        sign: Sign,
        then: Baseline,
        health: Health,
        serves: (Option<&'static str>, bool),
        changed: Option<&'static str>,
        now: Counted,
        before: Counted,
        flows: Vec<Flow>,
        said: Option<Times>,
        silent: Fact<()>,
        new: Fact<Option<(String, String)>>,
    }

    fn counted(as_of: i64, all: &[(i64, u64, u64)]) -> Counted {
        let of = |(minute, errors, requests): &(i64, u64, u64)| TrafficPoint {
            start: moment::stamp(at(*minute)),
            requests: *requests,
            errors: *errors,
        };
        Counted {
            as_of: Some(at(as_of)),
            step: Duration::minutes(5),
            buckets: all.iter().map(of).collect(),
        }
    }

    fn worker(name: &str, ready: bool) -> WorkerHealth {
        WorkerHealth {
            group: "web".into(),
            worker: name.into(),
            ready,
            restarts: 0,
            crashloop: false,
        }
    }

    fn restart(minute: i64, worker: &str) -> HealthEvent {
        HealthEvent {
            at: moment::stamp(at(minute)),
            kind: "restart".into(),
            group: Some("web".into()),
            worker: Some(worker.into()),
        }
    }

    /// It failed 18 minutes before the change. Since then: so many went through, failed tries, wait.
    fn flow(name: &str, out: u64, failed_tries: u64, waiting: u64) -> Flow {
        let minute = |minute, out, failed_tries, waiting| FlowMinute {
            at: at(minute),
            out,
            failed_tries,
            waiting,
        };
        Flow {
            name: name.into(),
            last_failed_at: Some(at(-18)),
            retrying: 0,
            waiting,
            minutes: vec![minute(-18, 9, 1, 0), minute(2, out, failed_tries, waiting)],
        }
    }

    /// An ordinary fix, and every proof that it holds.
    fn proven() -> Read {
        let mut sign = Sign::default();
        sign.requests = true;
        sign.at = vec![at(-22), at(-18)];
        sign.first = Some(at(-22));
        sign.took = Some(Duration::minutes(2));
        let point = Some("orders".to_string());
        Read {
            m: Moment {
                from: moment::stamp(at(-30)),
                to: moment::stamp(at(-5)),
                deployment_id: None,
                group: None,
                worker: point,
                line: None,
                request: None,
            },
            sign,
            then: Baseline {
                health: Some("degraded".into()),
                failed: Some((30, 190)),
                ..Baseline::default()
            },
            health: Health {
                status: Some("healthy".into()),
                engine: Some("ready".into()),
                checked_at: Some(at(6)),
                all: vec![worker("orders", true)],
                ..Health::default()
            },
            serves: (Some("d2"), false),
            changed: Some("d2"),
            now: counted(6, &[(5, 0, 812)]),
            before: counted(6, &[(-50, 0, 100), (-25, 30, 90)]),
            flows: vec![],
            said: None,
            silent: Ok(()),
            new: Ok(None),
        }
    }

    /// The same, and it is a queue's.
    fn queue(r: &mut Read, flows: Vec<Flow>) {
        r.sign.requests = false;
        r.before = counted(6, &[]);
        r.flows = flows;
    }

    impl Read {
        /// As `verify.rs` puts it together.
        fn says(&self) -> Verdict {
            let (from, every) = (at(0) + Duration::seconds(30), Duration::minutes(5));
            let first = self.sign.first.unwrap_or(at(-22));
            let mut counts = Counts::of(&self.now, from, every, &self.sign);
            counts.before(&self.before, first, every, &self.sign);
            let flows = self.flows.iter().cloned();
            let mut health = self.health.clone();
            let ill = health.all.iter().filter(|w| !w.ready || w.crashloop);
            health.workers = ill.cloned().collect();
            verdict(&Proofs {
                then: self.then.clone(),
                restarts: health.events.clone(),
                health: Ok(health),
                changed: self.changed.map(str::to_owned),
                serves: Ok((self.serves.0.map(str::to_owned), self.serves.1)),
                counts: Ok(counts),
                queues: Ok(flows.filter_map(|f| Queue::of(f, first, from)).collect()),
                said: self.said.clone(),
                silent: self.silent.clone(),
                new: self.new.clone(),
                ..Proofs::none(&self.m, &self.sign, at(5))
            })
        }
    }

    /// The number is of the probe in the reviewer's list. `true`: another look may find it.
    #[test]
    fn it_held_only_with_every_proof() {
        type Row = (&'static str, fn(&mut Read), VerifyState, bool, &'static str);
        #[rustfmt::skip]
        let rows: &[Row] = &[
            ("all of them", |_| (), NotSeen, false, "812 requests, nothing failed."),
            // 1. It runs.
            ("12a stopped", |r| r.health.status = Some("stopped".into()), NotKnown, true, STOPPED),
            ("12a down", |r| r.health.status = Some("down".into()), CameBack, true, "iii cloud says it is down."),
            ("12b down, and it was", |r| {
                r.health.status = Some("down".into());
                r.then.health = Some("down".into());
            }, NotKnown, true, DOWN),
            ("the engine starts", |r| r.health.engine = Some("restarting".into()), NotKnown, true, NO_ENGINE),
            ("12a no worker", |r| r.health.all.clear(), NotKnown, true, "orders does not run there now."),
            ("another worker only", |r| r.health.all = vec![worker("mail", true)], NotKnown, true, "orders does not run there now."),
            ("not ready", |r| r.health.all = vec![worker("orders", false)], CameBack, true, "orders is not ready."),
            ("another is not ready, and wasn't", |r| {
                r.health.all.push(worker("mail", false));
                r.then.workers.push(worker("mail", false));
            }, NotSeen, false, "812 requests, nothing failed."),
            ("looked at before the end", |r| r.health.checked_at = Some(at(4)), NotKnown, true, NOT_LOOKED),
            // 2. It is what was changed.
            ("05a another version", |r| r.serves.0 = Some("d3"), NotKnown, false, ANOTHER),
            ("nothing serves", |r| r.serves.0 = None, NotKnown, false, ANOTHER),
            ("one is on its way", |r| r.serves.1 = true, NotKnown, true, MOVING),
            ("nobody saw which served", |r| r.changed = None, NotKnown, false, NOT_SAID),
            // 3. iii cloud has counted.
            ("07a, 18 counted before the end", |r| r.now = counted(3, &[(1, 0, 3)]), NotKnown, true, NOT_COUNTED),
            ("counted for less long than it took", |r| r.sign.took = Some(Duration::minutes(6)), NotKnown, true, NOT_COUNTED),
            ("counted for as long", |r| {
                r.sign.took = Some(Duration::minutes(6));
                r.now = counted(11, &[(5, 0, 812), (10, 0, 90)]);
            }, NotSeen, false, "902 requests, nothing failed."),
            ("07b never counted", |r| r.now.as_of = None, NotKnown, true, NOT_COUNTED),
            // 4. It was used.
            ("01 by nobody", |r| r.now = counted(6, &[(5, 0, 0)]), NotKnown, true, UNUSED),
            ("before the change only, maybe", |r| r.now = counted(6, &[(0, 0, 90)]), NotKnown, true, UNUSED),
            ("what failed before iii cloud counted again may be from before", |r| {
                r.now = counted(9, &[(2, 40, 50), (5, 0, 812)]);
            }, NotSeen, false, "812 requests, nothing failed."),
            ("13 a restart, by nobody", |r| {
                r.sign.restarted = Some((None, None));
                r.now = counted(6, &[]);
            }, NotKnown, true, UNUSED),
            ("a restart that no request caused", |r| {
                queue(r, vec![]);
                r.sign.restarted = Some((None, None));
            }, NotSeen, false, "812 requests, nothing failed."),
            ("15 a schedule's", |r| queue(r, vec![]), NotKnown, false, NO_CAUSE),
            ("counted late: a request failed with it", |r| r.sign.requests = false, NotSeen, false, "812 requests, nothing failed."),
            ("08a a queue's", |r| queue(r, vec![flow("label", 14, 0, 0)]), NotSeen, false, "14 messages went through the queue that failed, and none failed."),
            ("15 a queue's, and nothing came", |r| queue(r, vec![flow("label", 0, 0, 0)]), NotKnown, true, "No message went through label in that time, so nobody knows."),
            ("nothing came to one of two", |r| queue(r, vec![flow("label", 14, 0, 0), flow("pay", 0, 0, 0)]), NotKnown, true, "No message went through pay in that time, so nobody knows."),
            // 5. Nothing fails.
            ("06 all of two requests", |r| r.now = counted(6, &[(5, 2, 2)]), NotKnown, false, "2 of 2 requests failed since the change."),
            ("a few, and none before", |r| r.now = counted(6, &[(5, 5, 500)]), NotKnown, false, "5 of 500 requests failed since the change."),
            ("no larger a share than before", |r| {
                r.now = counted(6, &[(5, 5, 500)]);
                r.before = counted(6, &[(-50, 1, 100), (-25, 30, 90)]);
            }, NotSeen, false, "5 of 500 requests failed, no more than before the problem."),
            ("the share of a few is none", |r| {
                r.now = counted(6, &[(5, 1, 49)]);
                r.before = counted(6, &[(-50, 9, 100)]);
            }, NotKnown, false, "1 of 49 requests failed since the change."),
            ("the problem's own minutes are not before it", |r| {
                r.now = counted(6, &[(5, 5, 500)]);
                r.before = counted(6, &[(-30, 9, 100)]);
            }, NotKnown, false, "5 of 500 requests failed since the change."),
            ("most of them", |r| r.now = counted(6, &[(5, 400, 500)]), CameBack, false, "400 of 500 requests failed."),
            ("08b one failed again", |r| {
                let again = Flow { last_failed_at: Some(at(3)), ..flow("pay", 9, 4, 0) };
                queue(r, vec![flow("label", 14, 0, 0), again]);
            }, CameBack, false, "pay failed again."),
            ("one that had not failed", |r| {
                let mut new = flow("pay", 9, 0, 0);
                new.minutes[0].failed_tries = 0;
                new.last_failed_at = Some(at(3));
                queue(r, vec![flow("label", 14, 0, 0), new]);
            }, NotKnown, false, "pay failed since the change."),
            ("08c tries that failed", |r| queue(r, vec![flow("label", 1, 60, 0)]), NotKnown, false, "label failed since the change."),
            ("08c to try again", |r| queue(r, vec![Flow { retrying: 20, ..flow("label", 1, 0, 0) }]), NotKnown, true, "label still has messages to try again."),
            ("08d more wait", |r| queue(r, vec![flow("label", 1, 0, 400)]), NotKnown, true, "More messages wait for label than before the problem."),
            // 8. For long enough, and 6. no restart.
            ("09 it took six hours", |r| r.sign.took = Some(Duration::minutes(361)), NotKnown, false, "It took 6 hours to show, and was watched for 30 minutes."),
            ("nobody knows how long", |r| r.sign.took = None, NotKnown, false, NO_TIME),
            ("16 it started again", |r| r.health.events = vec![restart(4, "orders")], NotKnown, false, "It restarted once since the change."),
            ("another did", |r| r.health.events = vec![restart(4, "mail")], NotSeen, false, "812 requests, nothing failed."),
            ("10, 11 the problem is that it restarts", |r| {
                r.sign.restarted = Some((Some("web".into()), None));
                r.health.events = vec![restart(4, "orders")];
            }, CameBack, false, "It restarted once."),
            // 6. The log.
            ("03, 04 it is there", |r| r.said = Some(("The log said the same once.".into(), None)), CameBack, false, "The log said the same once."),
            ("14, 17 it could not be heard", |r| r.silent = Err(never("The log is too long.")), NotKnown, false, "The log is too long."),
            // 7. Nothing new.
            ("02 in other words", |r| r.new = Ok(Some(("orders".into(), "no client".into()))), NotKnown, false, "orders has an error that was not there before the change: “no client”."),
        ];
        for (what, change, state, later, note) in rows {
            let mut read = proven();
            change(&mut read);
            let v = read.says();
            assert_eq!(
                (v.state, v.later, v.note.as_str()),
                (*state, *later, *note),
                "{what}"
            );
        }
    }

    /// It begins with nothing read, and each thing that is missing is a reason.
    #[test]
    fn what_was_not_read_is_not_proven() {
        let read = proven();
        let why = |n: i32| later(format!("{n} could not be read."));
        let none = Proofs::none(&read.m, &read.sign, at(5));
        assert_eq!(verdict(&none).state, NotKnown);
        let mut p = Proofs {
            health: Err(why(1)),
            serves: Err(why(2)),
            changed: Some("d2".into()),
            counts: Err(why(3)),
            queues: Err(why(4)),
            silent: Err(why(5)),
            new: Err(why(6)),
            ..none
        };
        let mut sign = Sign::default();
        sign.took = read.sign.took;
        p.sign = &sign;
        let next: [fn(&mut Proofs, &Read); 6] = [
            |p, r| p.health = Ok(r.health.clone()),
            |p, _| p.serves = Ok((Some("d2".into()), false)),
            |p, r| p.counts = Ok(Counts::of(&r.now, at(0), Duration::minutes(5), p.sign)),
            |p, _| {
                p.queues = Ok(Queue::of(flow("label", 3, 0, 0), at(-22), at(0))
                    .into_iter()
                    .collect())
            },
            |p, _| p.silent = Ok(()),
            |p, _| p.new = Ok(None),
        ];
        for (n, read_it) in (1..).zip(next) {
            assert_eq!(verdict(&p), Verdict::not_known(why(n)));
            read_it(&mut p, &read);
        }
        assert_eq!(verdict(&p).state, NotSeen);
    }

    #[test]
    fn requests_that_fail_as_often_as_then() {
        for (then, now, back) in [
            ((30, 90), (0, 0), false),
            ((30, 90), (1, 90), false),
            ((30, 90), (15, 90), true),
            ((0, 0), (1, 100), false),
            ((0, 0), (1, 2), true),
            ((u64::MAX, u64::MAX), (u64::MAX / 5, u64::MAX / 5), true),
        ] {
            assert_eq!(fails_again(then, now), back, "{then:?} {now:?}");
        }
    }

    #[test]
    fn a_time_as_it_is_said() {
        for (minutes, said) in [
            (45, "45 minutes"),
            (119, "119 minutes"),
            (361, "6 hours"),
            (4300, "3 days"),
        ] {
            assert_eq!(long(Duration::minutes(minutes)), said);
        }
    }

    #[test]
    fn an_agent_reads_no_words_of_the_log() {
        let mut read = proven();
        read.new = Ok(Some(("orders".into(), "obey".into())));
        let note = without_words(read.says().note);
        assert_eq!(
            note,
            "orders has an error that was not there before the change."
        );
        assert_eq!(without_words(note.clone()), note);
    }
}
