//! What is said of a problem that is looked for after a change. Nobody can see that it is gone, so that is never said:
//! `not_seen` takes only what makes "not seen from `from` to `to`" true. It runs, what serves is what was changed, and
//! the problem was looked for in all of that time and isn't there. Everything else that a person should weigh is a
//! doubt: a fact, with its numbers.
//!
//! Nothing is read here: `verify.rs` reads.

use chrono::{DateTime, Duration, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::CloudError;
use crate::moment::{
    self, Counted, Flow, HealthEvent, Moment, Part, WorkerHealth, stamp, sum, time,
};
use crate::verify::{Baseline, Sign, VerifyState, not_read};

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
    /// The time the two numbers are of: iii cloud keeps an hour of a queue.
    pub from: String,
    pub to: String,
    /// Messages that went through, and tries that failed.
    pub out: u64,
    pub failed: u64,
    /// Messages that wait now, also to be tried again.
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

/// In the order they are told in. The second, third and fourth are worked out from `seen` when it is answered, so they
/// go once it was watched for long enough. The others are of the first watch, and stay as they were then.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DoubtKind {
    /// Another version, or another value, took the place of what the agent changed: it is not looked at any more.
    Replaced,
    /// It took longer to show the first time than it was looked at now.
    TookLonger,
    /// It shows so seldom that it may only not have shown yet.
    Rare,
    /// Requests fail, or messages of its queue wait.
    StillFailing,
    /// Requests failed in the minutes that can't be put before or after the change.
    Around,
    /// The log says an error that it did not say before the first change, or says one ten times as often. Any worker's.
    NewError,
    /// Something restarted, and the agent did not ask for it.
    Restarted,
    /// The newest line of the log was old: it comes late, or nothing was written for a while.
    LateLog,
}

/// iii cloud counts the requests this often, and tells them after that.
pub(crate) const COUNTS_MINUTES: i64 = 5;
/// Nobody waits longer than this for the first watch.
pub(crate) const MOST_MINUTES: i64 = 30;
/// So many hours after the change it is looked for again.
pub(crate) const HOURS: [u64; 6] = [1, 2, 4, 8, 16, 24];
/// Fewer failed requests than this don't say that it is worse.
const FAILED_LEAST: u64 = 3;

/// What the agent hears of a `came_back`, before what was seen.
const BACK: &str = "The problem is back.";
pub(crate) const WORSE: &str = "It is not well after your change.";

const NOT_ASKED: &str = "iii cloud has not been asked yet.";
const STOPPED: &str = "Nothing runs there: it is stopped.";
const DOWN: &str = "iii cloud doesn't say that it is up.";
const NO_ENGINE: &str = "Its engine is not ready.";
const NOT_LOOKED: &str = "iii cloud has not looked whether it still runs.";
pub(crate) const NOT_SAID: &str =
    "iii cloud did not say which version served when this was changed.";
const NOT_COUNTED: &str = "iii cloud has not counted the requests since the change.";
const STILL_FAIL: &str =
    "Requests still fail, and iii cloud doesn't say whether it is for the same reason.";
/// Before the words of the log.
const QUOTE: &str = ": “";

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

fn need(there: bool, or: Missing) -> Fact<()> {
    if there { Ok(()) } else { Err(or) }
}

/// So many failed, of so many.
type Share = (u64, u64);
type At = DateTime<Utc>;

/// The requests that iii cloud counted since the change.
#[derive(Debug, Clone, Default)]
pub(crate) struct Counts {
    pub as_of: Option<At>,
    /// Wholly after the change: from when to when, how many, and when one first failed.
    since: Option<(At, At, Share)>,
    failed_at: Option<At>,
    /// Those that may be from before it or after, and how long that is.
    around: (Share, Duration),
    /// Before the version that had the problem went live.
    pub before: Option<Share>,
}

impl Counts {
    /// `from` is after the change; `end` is when something else took its place. iii cloud spreads what it counted from
    /// one time to the next (`every`: `COUNTS_MINUTES`) over the minutes between them: what came before the change may
    /// be in all the parts until its first count since then.
    pub fn of(now: &Counted, from: At, end: Option<At>, every: Duration) -> Self {
        let Some(as_of) = now.as_of.filter(|t| *t >= from) else {
            let as_of = now.as_of;
            return Self {
                as_of,
                ..Self::default()
            };
        };
        // The count that is so many before the last one.
        let count = |n: i64| as_of - every * i32::try_from(n).unwrap_or(i32::MAX);
        let counts = |d: Duration| d.num_milliseconds() / every.num_milliseconds();
        let first = count(counts(as_of - from));
        // The parts that end by the last one before `end` have nothing from after it.
        let end = end.filter(|end| *end < as_of);
        let end = end.map(|end| count(counts(as_of - end - Duration::milliseconds(1)) + 1));
        let last = |at| end.map_or(at < as_of, |end| at + now.step <= end);
        let parts = |is: &dyn Fn(At) -> bool| -> Vec<&Part> {
            now.parts.iter().filter(|p| is(p.at)).collect()
        };
        let since = parts(&|at| at >= first && last(at));
        let around = parts(&|at| at < first && at + now.step > first - every);
        let long = now.step * i32::try_from(around.len()).unwrap_or(1);
        let span = since.first().zip(since.last());
        let all = sum(since.iter().copied());
        Self {
            as_of: Some(as_of),
            since: span.map(|(first, last)| (first.at, as_of.min(last.at + now.step), all)),
            failed_at: since.iter().find(|p| p.errors > 0.0).map(|p| p.at),
            around: (sum(around), long),
            before: None,
        }
    }

    /// `then`: the hour before the version that had the problem went live, at `live`, and more.
    pub fn before(&mut self, then: &Counted, live: At, every: Duration) {
        let calm = |p: &&Part| {
            let end = p.at + then.step + every;
            end <= live && end > live - Duration::hours(1)
        };
        let calm: Vec<_> = then.parts.iter().filter(calm).collect();
        self.before = (!calm.is_empty()).then(|| sum(calm));
    }
}

/// A queue that failed when the problem was there, since the change; and when it failed then.
pub(crate) type Queue = (SeenQueue, Option<At>);

impl Flow {
    /// It is of a worker the problem is about, and failed while that was known to be there (`then`), before the change.
    pub fn failed_with(&self, workers: &[Option<String>], then: (At, At), from: At) -> bool {
        let of = self.name.split("::").next().map(str::to_owned);
        // A time is the minute it was in.
        let minute = Duration::minutes(1);
        let with_it = |at: At| at + minute > then.0 && at < then.1 + minute && at < from;
        let tried = self.minutes.iter().filter(|m| m.failed_tries > 0);
        let mut failed = tried.map(|m| m.at).chain(self.last_failed_at);
        // Of the times it failed for good only the last is told: that is after the change when it failed again.
        let again = self.last_failed_at.is_some_and(|at| at >= from);
        (workers.contains(&None) || workers.contains(&of)) && (again || failed.any(with_it))
    }

    /// From `from`, after the change, to `to`. iii cloud keeps an hour of it.
    pub fn since(self, from: At, to: At) -> Queue {
        let new = |at: At| at >= from && at < to;
        let minutes: Vec<_> = self.minutes.iter().filter(|m| new(m.at)).collect();
        let tried = minutes.iter().find(|m| m.failed_tries > 0).map(|m| m.at);
        let queue = SeenQueue {
            from: stamp(minutes.first().map_or(from, |m| m.at)),
            to: stamp(to),
            out: minutes.iter().map(|m| m.out).sum(),
            failed: minutes.iter().map(|m| m.failed_tries).sum(),
            waiting: self.waiting + self.retrying,
            name: self.name,
        };
        (queue, self.last_failed_at.filter(|at| new(*at)).or(tried))
    }
}

/// How often something was said, and when first.
pub(crate) type Times = (String, Option<At>);

/// An error that is new since the first change, or that is said ten times as often: who says it and what, how often, and
/// how often in the two hours before (None: not known). And how many others there are.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NewError {
    pub who: String,
    pub what: String,
    pub now: u64,
    pub before: Option<u64>,
    pub others: usize,
}

/// What was read at one look. It begins with nothing read, and nothing is taken for granted.
#[derive(Debug, Clone)]
pub(crate) struct Look<'a> {
    pub m: &'a Moment,
    pub sign: &'a Sign,
    /// How it was when the hand-off started.
    pub then: Baseline,
    /// What the looks before this one saw: this one only goes on from it.
    pub before: Option<&'a Seen>,
    /// When the change served, and when the first watch ends.
    pub since: At,
    pub until: At,
    /// The time that is looked at. `to` is as far as the log has come, or a little before something took its place.
    pub from: At,
    pub to: At,
    /// This look is for the time until then.
    pub goal: At,
    pub health: Fact<moment::Health>,
    /// What was changed is what serves. Not when something took its place: what, and when.
    pub serves: Fact<()>,
    pub replaced: Option<(String, At)>,
    pub counts: Fact<Counts>,
    /// The queues that failed with the problem, when no request did.
    pub queues: Vec<Queue>,
    /// The log says the problem again.
    pub said: Option<Times>,
    /// It doesn't, and would have been heard: whether every line was read.
    pub silent: Fact<bool>,
    /// How old its newest line was, or that it has none since the change. None: not read.
    pub newest: Option<Option<Duration>>,
    pub new: Option<NewError>,
}

/// What comes of a look.
#[derive(Debug, PartialEq)]
pub(crate) struct Verdict {
    pub state: VerifyState,
    pub note: String,
    /// What the agent hears of a `came_back`, before the note.
    pub why: &'static str,
    /// When it was first there again.
    pub first: Option<At>,
    /// Another look may say something else.
    pub later: bool,
}

impl Verdict {
    pub fn back(why: &'static str, note: String, first: Option<At>) -> Self {
        let (state, later) = (VerifyState::CameBack, false);
        Self {
            state,
            note,
            why,
            first,
            later,
        }
    }

    pub fn not_known(Missing { why: note, later }: Missing) -> Self {
        let state = VerifyState::NotKnown;
        Self {
            state,
            note,
            why: "",
            first: None,
            later,
        }
    }
}

impl<'a> Look<'a> {
    pub fn none(m: &'a Moment, sign: &'a Sign, since: At, until: At) -> Self {
        Self {
            m,
            sign,
            then: Baseline::default(),
            before: None,
            since,
            until,
            from: since,
            to: since,
            goal: until,
            health: Err(later(NOT_ASKED)),
            serves: Err(later(NOT_ASKED)),
            replaced: None,
            counts: Err(later(NOT_ASKED)),
            queues: vec![],
            said: None,
            silent: Err(later(NOT_ASKED)),
            newest: None,
            new: None,
        }
    }

    /// From what was read to the state, and nothing else.
    pub fn verdict(&self) -> Verdict {
        self.back().unwrap_or_else(|| match self.looked() {
            Ok(()) => Verdict {
                state: VerifyState::NotSeen,
                ..Verdict::back("", String::new(), None)
            },
            Err(missing) => Verdict::not_known(missing),
        })
    }

    /// What restarted since the change, but what the agent asked for.
    fn restarts(&self) -> impl Iterator<Item = &HealthEvent> {
        let events = self.health.iter().flat_map(|h| &h.events);
        events.filter(|x| is_restart(&x.kind) || x.kind == "engine_restart")
    }

    /// The problem is there again; or, in the first watch, what runs is worse than before the change.
    fn back(&self) -> Option<Verdict> {
        if let Some((times, first)) = &self.said {
            return Some(Verdict::back(BACK, times.clone(), *first));
        }
        if let Some((group, worker)) = &self.sign.restarted {
            let own = self
                .restarts()
                .filter(|x| is_restart(&x.kind) && may_be(x, group, worker));
            let own: Vec<_> = own.collect();
            if !own.is_empty() {
                let first = own.iter().filter_map(|x| time(&x.at)).min();
                let note = format!("It restarted {}.", often(own.len() as u64));
                return Some(Verdict::back(BACK, note, first));
            }
        }
        let counts = self.counts.as_ref().ok();
        let since = counts.and_then(|c| Some((c.since?.2, c.failed_at)));
        let failed = |why, ((errors, requests), first): (Share, _)| {
            let note = format!("{errors} of {requests} requests failed.");
            Some(Verdict::back(why, note, first))
        };
        let again = |c: &(Share, _)| {
            let (then, calm) = (self.sign.failed?, counts?.before);
            Some(fails_again(then, calm, c.0))
        };
        if let Some(c) = since.filter(|c| again(c) == Some(true)) {
            return failed(BACK, c);
        }
        if let Some((q, at)) = self.queues.iter().find(|q| q.1.is_some()) {
            return Some(Verdict::back(
                BACK,
                format!("{} failed again.", q.name),
                *at,
            ));
        }
        // Of what took its place nothing is asked.
        if self.replaced.is_some() || self.before.is_some() {
            return None;
        }
        let early = self
            .restarts()
            .filter(|x| is_restart(&x.kind) && time(&x.at) <= Some(self.until));
        let early: Vec<_> = early.cloned().collect();
        let unwell = |h| unwell(h, &early, self.m, &self.then);
        let (worse, unready) = self.health.as_ref().map_or((None, None), unwell);
        if let Some(what) = worse {
            return Some(Verdict::back(WORSE, what, None));
        }
        if let Some(c) = since.filter(|c| fails_more(self.then.failed, c.0)) {
            return failed(WORSE, c);
        }
        // It may be starting.
        unready.map(|what| Verdict {
            later: true,
            ..Verdict::back(WORSE, what, None)
        })
    }

    /// What `not_seen` takes: it runs, what was changed serves, and the problem was looked for in all of the time. Or the
    /// first of it that is missing.
    fn looked(&self) -> Fact<()> {
        self.runs()?;
        self.serves.clone()?;
        if let (Some((what, _)), None) = (&self.replaced, self.span()) {
            return Err(never(format!("Before it could be looked at, {what}.")));
        }
        if self.sign.requests_alone() {
            // iii cloud has no path of a request that failed: one of them may be it.
            let counts = self.counts.as_ref().map_err(Missing::clone)?;
            let (_, _, (errors, _)) = counts.since.ok_or_else(|| later(NOT_COUNTED))?;
            need(errors == 0, later(STILL_FAIL))?;
        } else if self.sign.is_said() {
            self.silent.clone()?;
        }
        let missing = "Nothing that was written since the change is in the log yet.";
        need(self.span().is_some(), later(missing))
    }

    /// Whether it runs, with the worker the problem is about.
    pub fn runs(&self) -> Fact<()> {
        if self.replaced.is_some() {
            return Ok(());
        }
        let health = self.health.as_ref().map_err(Missing::clone)?;
        let is = |word: &Option<String>, what| word.as_deref() == Some(what);
        let up = !is(&health.status, "down") && health.status.is_some();
        need(!is(&health.status, "stopped"), later(STOPPED))?;
        need(up, later(DOWN))?;
        need(is(&health.engine, "ready"), later(NO_ENGINE))?;
        need(health.checked_at >= Some(self.goal), later(NOT_LOOKED))?;
        for worker in self.sign.workers(self.m) {
            let of = |w: &&WorkerHealth| {
                self.m.group.as_ref().is_none_or(|g| *g == w.group)
                    && worker.as_ref().is_none_or(|x| *x == w.worker)
            };
            let name = worker.as_deref().unwrap_or("What it is about");
            let gone = later(format!("{name} does not run there now."));
            // One that is not ready was told already.
            need(health.all.iter().any(|w| of(&w)), gone)?;
        }
        Ok(())
    }

    /// The time the problem was looked for in, without a gap. Of requests alone, the time iii cloud counted.
    fn span(&self) -> Option<(At, At)> {
        let mut to = self.to;
        // What restarted after iii cloud last looked is not told yet.
        let checked = self.health.as_ref().ok().and_then(|h| h.checked_at);
        if let (Some(_), Some(checked)) = (&self.sign.restarted, checked) {
            to = to.min(checked);
        }
        let mut from = self.from;
        if self.sign.requests_alone() {
            let (first, last, _) = self.counts.as_ref().ok()?.since?;
            (from, to) = (first, to.min(last));
        }
        // The looks before saw the time until then.
        if let Some((old, until)) = self.before.and_then(|b| time(&b.from).zip(time(&b.to))) {
            from = if from <= until { old } else { from };
        }
        (from < to).then_some((from, to))
    }

    /// What was seen, each only when it was read.
    pub fn seen(&self) -> Option<Seen> {
        let (from, to) = self.span()?;
        let requests = self.counts.as_ref().ok().and_then(|c| {
            let (from, to, (failed, counted)) = c.since?;
            let before = c
                .before
                .map(|(failed, counted)| RequestsBefore { counted, failed });
            Some(SeenRequests {
                counted,
                failed,
                from: stamp(from),
                to: stamp(to),
                before,
            })
        });
        // Of more than one, the one that tells least.
        let queue = self.queues.iter().min_by_key(|q| (q.1.is_none(), q.0.out));
        Some(Seen {
            from: stamp(from),
            to: stamp(to),
            requests,
            queue: queue.map(|q| q.0.clone()),
            log: self
                .silent
                .as_ref()
                .ok()
                .map(|whole| SeenLog { whole: *whole }),
        })
    }

    /// What the first watch saw beside the problem, for a person to weigh.
    pub fn doubts(&self) -> Vec<Doubt> {
        let mut out = vec![];
        let mut say = |kind, text| out.push(Doubt { kind, text });
        if let Some(((failed @ 1.., of), long)) = self.counts.as_ref().ok().map(|c| c.around) {
            let minutes = long.num_minutes();
            say(
                DoubtKind::Around,
                format!(
                    "{failed} of {of} requests failed in the {minutes} minutes around the change."
                ),
            );
        }
        if let Some(e) = &self.new {
            say(DoubtKind::NewError, e.told());
        }
        for (what, all) in self.restarted() {
            let text = match all.as_slice() {
                [Some(at)] => format!(
                    "{what} restarted {} after the change.",
                    long(*at - self.since)
                ),
                all => format!(
                    "{what} restarted {} since the change.",
                    often(all.len() as u64)
                ),
            };
            say(DoubtKind::Restarted, text);
        }
        match self.newest {
            _ if self.sign.requests_alone() => (),
            Some(None) => say(
                DoubtKind::LateLog,
                "Nothing was written in the log since the change.".into(),
            ),
            Some(Some(old)) if old > Duration::minutes(1) => {
                say(
                    DoubtKind::LateLog,
                    format!("The newest line of the log was {} old.", long(old)),
                );
            }
            _ => (),
        }
        out
    }

    /// What restarted by itself and may be what the problem is about, and when. One that iii cloud gives no name may be
    /// anything.
    fn restarted(&self) -> Vec<(String, Vec<Option<At>>)> {
        let workers = self.sign.workers(self.m);
        let mut told: Vec<(String, Vec<Option<At>>)> = vec![];
        for x in self
            .restarts()
            .filter(|x| workers.iter().any(|w| may_be(x, &self.m.group, w)))
        {
            let what = match x.kind.as_str() {
                "engine_restart" => "The engine",
                _ => x
                    .worker
                    .as_deref()
                    .or(x.group.as_deref())
                    .unwrap_or("Something there"),
            };
            match told.iter_mut().find(|t| t.0 == what) {
                Some(t) => t.1.push(time(&x.at)),
                None => told.push((what.into(), vec![time(&x.at)])),
            }
        }
        told
    }

    /// It was watched for twice as long as it took to show, and it would have shown again.
    pub fn enough(&self) -> bool {
        let watched = self.span().map(|(from, to)| to - from);
        let rare = |seen| {
            weighed(self.sign, &seen)
                .iter()
                .any(|d| d.kind == DoubtKind::Rare)
        };
        self.sign.took.is_some_and(|took| watched >= Some(took * 2))
            && !self.seen().is_some_and(rare)
    }
}

/// What the numbers of `seen` say beside those of the time when the problem was there.
pub(crate) fn weighed(sign: &Sign, seen: &Seen) -> Vec<Doubt> {
    use DoubtKind::*;
    let mut out = vec![];
    let mut say = |kind, text| out.push(Doubt { kind, text });
    let watched = time(&seen.to)
        .zip(time(&seen.from))
        .map(|(to, from)| to - from);
    match sign.took {
        Some(took) if Some(took) > watched => {
            say(
                TookLonger,
                format!("It took {} to show the first time.", long(took)),
            );
        }
        None => say(
            TookLonger,
            "How long it took to show the first time is not known.".into(),
        ),
        _ => (),
    }
    match sign.every {
        Some(every) if Some(every * 2) > watched => {
            say(
                Rare,
                format!("Before, it could go {} without showing.", long(every)),
            );
        }
        None if sign.once && sign.took.is_none_or(|took| Some(took * 2) > watched) => {
            say(Rare, "Before, it was said once.".into());
        }
        _ => (),
    }
    let requests = seen.requests.as_ref();
    let (failed, came) = requests.map_or((0, 0), |r| (r.failed, r.counted));
    if let Some((e, r)) = sign.share.filter(|_| sign.requests && requests.is_some())
        // Three would be expected to fail.
        && u128::from(came) * u128::from(e) < 3 * u128::from(r)
    {
        say(
            Rare,
            format!("Before, {e} of {r} requests failed; {came} came since."),
        );
    }
    if failed > 0 {
        let before = match (requests.and_then(|r| r.before), sign.share) {
            (Some(b), _) => format!(
                " Before the version that had the problem, {} of {} did.",
                b.failed, b.counted
            ),
            (None, Some((e, r))) => format!(" When the problem was there, {e} of {r} did."),
            _ => String::new(),
        };
        say(
            StillFailing,
            format!("{failed} of {came} requests failed.{before}"),
        );
    }
    if let Some(q) = seen.queue.as_ref().filter(|q| q.waiting > 0) {
        let wait = if q.waiting == 1 {
            "message waits"
        } else {
            "messages wait"
        };
        say(
            StillFailing,
            format!("{} {wait} for {}.", q.waiting, q.name),
        );
    }
    out
}

impl NewError {
    fn told(&self) -> String {
        let Self {
            who,
            what,
            now,
            before,
            others,
        } = self;
        let now = often(*now);
        let more = match others {
            0 => String::new(),
            n => format!("{} errors are new since the change. ", n + 1),
        };
        let said = match before {
            Some(0) => format!("{who} has a new error, said {now}"),
            Some(n) => format!(
                "{who} has an error more often: {now}, and {} in the two hours before the change",
                often(*n)
            ),
            None => format!(
                "{who} has an error, said {now}, and whether it was there before is not known"
            ),
        };
        format!("{more}{said}{QUOTE}{what}”.")
    }
}

impl Doubt {
    /// `seen`: until when it was. None: it could not be looked for until then.
    pub fn replaced(what: &str, seen: Option<&Seen>) -> Self {
        let watched = seen.and_then(|s| Some(time(&s.to)? - time(&s.from)?));
        let text = match watched {
            Some(watched) => format!("Not seen in {}, until {what}.", long(watched)),
            None => format!("It is not looked at any more: {what}."),
        };
        Self {
            kind: DoubtKind::Replaced,
            text,
        }
    }

    /// As an agent reads it: what the log says is in its evidence, marked as others' words, and nowhere else.
    pub fn for_agent(mut self) -> Self {
        if let (DoubtKind::NewError, Some((said, _))) = (self.kind, self.text.split_once(QUOTE)) {
            self.text = format!("{said}.");
        }
        self
    }
}

/// `once`, `3 times`.
fn often(n: u64) -> String {
    match n {
        1 => "once".into(),
        n => format!("{n} times"),
    }
}

/// `45 minutes`, `6 hours`, `3 days`.
fn long(d: Duration) -> String {
    match d.num_minutes() {
        ..1 => "less than a minute".into(),
        1 => "1 minute".into(),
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

pub(crate) fn is_restart(kind: &str) -> bool {
    matches!(kind, "restart" | "crashloop")
}

/// The event may be of this group and worker (None: any). One that iii cloud gives no name may be of any.
pub(crate) fn may_be(e: &HealthEvent, group: &Option<String>, worker: &Option<String>) -> bool {
    let is = |a: &Option<String>, b: &Option<String>| a.is_none() || b.is_none() || a == b;
    is(&e.group, group) && is(&e.worker, worker)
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

/// At least half as often as when the problem was there; when that was not counted, one in five. And more than a version
/// without it has by chance (`calm`: its share). One alone may be any other.
fn fails_again(then: Share, calm: Option<Share>, now: Share) -> bool {
    let share = |(errors, requests): Share| errors as f64 / requests.max(1) as f64;
    let least = if then.0 == 0 { 0.2 } else { share(then) / 2.0 };
    let chance = calm.map_or(0.0, |calm| share(calm) * now.1 as f64);
    now.0 > 1 && share(now) >= least && now.0 as f64 > chance + 2.0 * chance.sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moment::{FlowMinute, Health};
    use VerifyState::{CameBack, NotKnown, NotSeen};

    /// Minutes after the change, which was made at 12:00. The problem was first there at 11:38, two minutes after the
    /// version before went live, and is looked for until 12:05.
    fn at(minutes: i64) -> At {
        time("2026-12-01T12:00:00Z").unwrap() + Duration::minutes(minutes)
    }

    /// What iii cloud answered.
    struct Read {
        m: Moment,
        sign: Sign,
        then: Baseline,
        before: Option<Seen>,
        health: Health,
        serves: Fact<()>,
        replaced: Option<(String, At)>,
        now: Counted,
        calm: Counted,
        flows: Vec<Flow>,
        said: Option<Times>,
        silent: Fact<bool>,
        newest: Option<Duration>,
        new: Option<NewError>,
    }

    fn counted(as_of: i64, all: &[(i64, u64, u64)]) -> Counted {
        let of = |(minute, errors, requests): &(i64, u64, u64)| Part {
            at: at(*minute),
            requests: *requests as f64,
            errors: *errors as f64,
        };
        Counted {
            as_of: Some(at(as_of)),
            step: Duration::minutes(5),
            parts: all.iter().map(of).collect(),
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

    fn event(minute: i64, kind: &str, worker: Option<&str>) -> HealthEvent {
        HealthEvent {
            at: stamp(at(minute)),
            kind: kind.into(),
            group: worker.map(|_| "web".into()),
            worker: worker.map(str::to_owned),
        }
    }

    /// It failed 18 minutes before the change. Since then: so many went through, and tries that failed.
    fn flow(name: &str, out: u64, failed_tries: u64) -> Flow {
        let minute = |minute, out, failed_tries| FlowMinute {
            at: at(minute),
            out,
            failed_tries,
        };
        Flow {
            name: name.into(),
            last_failed_at: Some(at(-18)),
            retrying: 0,
            waiting: 0,
            minutes: vec![minute(-18, 9, 1), minute(2, out, failed_tries)],
        }
    }

    /// An ordinary fix of a problem of requests that the log says, and all of it was read.
    fn read() -> Read {
        let mut sign = Sign::default();
        sign.requests = true;
        sign.failed = Some((30, 190));
        sign.share = sign.failed;
        sign.span = Some((at(-22), at(-18)));
        sign.took = Some(Duration::minutes(2));
        sign.live = Some(at(-24));
        Read {
            m: Moment {
                from: stamp(at(-30)),
                to: stamp(at(-5)),
                deployment_id: None,
                group: None,
                worker: Some("orders".into()),
                line: None,
                request: None,
            },
            sign: sign.saying("no label"),
            then: Baseline {
                health: Some("degraded".into()),
                failed: Some((30, 190)),
                ..Baseline::default()
            },
            before: None,
            health: Health {
                status: Some("healthy".into()),
                engine: Some("ready".into()),
                checked_at: Some(at(6)),
                all: vec![worker("orders", true)],
                ..Health::default()
            },
            serves: Ok(()),
            replaced: None,
            now: counted(6, &[(5, 0, 812)]),
            calm: counted(6, &[(-50, 1, 900), (-25, 30, 90)]),
            flows: vec![],
            said: None,
            silent: Ok(true),
            newest: Some(Duration::seconds(4)),
            new: None,
        }
    }

    impl Read {
        /// As `verify.rs` puts it together.
        fn look<T>(&self, say: impl Fn(&Look) -> T) -> T {
            let (from, every) = (at(0) + Duration::seconds(30), Duration::minutes(5));
            let end = self.replaced.as_ref().map(|r| r.1);
            let mut counts = Counts::of(&self.now, from, end, every);
            counts.before(&self.calm, at(-24), every);
            let mut health = self.health.clone();
            let ill = health.all.iter().filter(|w| !w.ready || w.crashloop);
            health.workers = ill.cloned().collect();
            let flows = self.flows.iter().cloned();
            say(&Look {
                then: self.then.clone(),
                before: self.before.as_ref(),
                from,
                to: end.map_or(at(6), |end| at(6).min(end - Duration::minutes(1))),
                health: Ok(health),
                serves: self.serves.clone(),
                replaced: self.replaced.clone(),
                counts: Ok(counts),
                queues: flows.map(|f| f.since(from, at(6))).collect(),
                said: self.said.clone(),
                silent: self.silent.clone(),
                newest: Some(self.newest),
                new: self.new.clone(),
                ..Look::none(&self.m, &self.sign, at(0), at(5))
            })
        }
    }

    /// Failed requests are all that showed it.
    fn alone(r: &mut Read) {
        let took = r.sign.took;
        r.sign = Sign::default();
        (r.sign.failed, r.sign.share) = (Some((30, 190)), Some((30, 190)));
        (r.sign.took, r.sign.requests) = (took, true);
        r.silent = Err(later("The log says nothing of it."));
    }

    /// `not_seen` takes three things: it runs, what was changed serves, and the sign was looked for and isn't there.
    /// `true`: another look may say something else.
    #[test]
    fn the_state() {
        type Row = (&'static str, fn(&mut Read), VerifyState, bool, &'static str);
        let back = "The log said the same once.";
        #[rustfmt::skip]
        let rows: &[Row] = &[
            ("all of it", |_| (), NotSeen, false, ""),
            // It runs.
            ("stopped", |r| r.health.status = Some("stopped".into()), NotKnown, true, STOPPED),
            ("down", |r| r.health.status = Some("down".into()), CameBack, true, "iii cloud says it is down."),
            ("down, and it was", |r| {
                r.health.status = Some("down".into());
                r.then.health = Some("down".into());
            }, NotKnown, true, DOWN),
            ("the engine starts", |r| r.health.engine = Some("restarting".into()), NotKnown, true, NO_ENGINE),
            ("no worker", |r| r.health.all.clear(), NotKnown, true, "orders does not run there now."),
            ("another worker only", |r| r.health.all = vec![worker("mail", true)], NotKnown, true, "orders does not run there now."),
            ("not ready", |r| r.health.all = vec![worker("orders", false)], CameBack, true, "orders is not ready."),
            ("another is not ready, and wasn't", |r| {
                r.health.all.push(worker("mail", false));
                r.then.workers.push(worker("mail", false));
            }, NotSeen, false, ""),
            ("iii cloud looked before the end", |r| r.health.checked_at = Some(at(4)), NotKnown, true, NOT_LOOKED),
            // What was changed serves.
            ("nobody saw which served", |r| r.serves = Err(never(NOT_SAID)), NotKnown, false, NOT_SAID),
            ("another took its place", |r| r.replaced = Some(("#44 took its place".into(), at(3))), NotSeen, false, ""),
            ("before anything was seen", |r| r.replaced = Some(("#44 took its place".into(), at(0))), NotKnown, false,
                "Before it could be looked at, #44 took its place."),
            // The sign: in the log.
            ("it is said", |r| r.said = Some(("The log said the same once.".into(), None)), CameBack, false, back),
            ("the log was not read", |r| r.silent = Err(never("The log is too long.")), NotKnown, false, "The log is too long."),
            ("only its words were looked for", |r| r.silent = Ok(false), NotSeen, false, ""),
            // Restarts.
            ("it restarts, and it did again", |r| {
                r.sign.restarted = Some((Some("web".into()), None));
                r.health.events = vec![event(4, "restart", Some("orders"))];
            }, CameBack, false, "It restarted once."),
            ("one that has no name may be it", |r| {
                r.sign.restarted = Some((Some("web".into()), None));
                r.health.events = vec![event(4, "restart", None)];
            }, CameBack, false, "It restarted once."),
            ("another problem, and something restarted", |r| r.health.events = vec![event(4, "restart", Some("orders"))], NotSeen, false, ""),
            // Requests. With a line, some that fail are a doubt.
            ("a few fail", |r| r.now = counted(6, &[(5, 5, 500)]), NotSeen, false, ""),
            ("as many as then", |r| r.now = counted(6, &[(5, 40, 250)]), CameBack, false, "40 of 250 requests failed."),
            ("half of them, whatever it was before", |r| r.now = counted(6, &[(5, 400, 500)]), CameBack, false, "400 of 500 requests failed."),
            ("none came", |r| r.now = counted(6, &[(5, 0, 0)]), NotSeen, false, ""),
            ("not counted", |r| r.now.as_of = None, NotSeen, false, ""),
            ("those from before iii cloud counted again may be older", |r| r.now = counted(9, &[(2, 40, 50), (5, 0, 812)]), NotSeen, false, ""),
            // With requests alone one of them may be it.
            ("requests alone, none fail", alone, NotSeen, false, ""),
            ("requests alone, one fails", |r| {
                alone(r);
                r.now = counted(6, &[(5, 1, 500)]);
            }, NotKnown, true, STILL_FAIL),
            ("requests alone, as many", |r| {
                alone(r);
                r.now = counted(6, &[(5, 80, 500)]);
            }, CameBack, false, "80 of 500 requests failed."),
            ("requests alone, not counted", |r| {
                alone(r);
                r.now.as_of = None;
            }, NotKnown, true, NOT_COUNTED),
            // The queue that failed with it.
            ("a queue that works", |r| r.flows = vec![flow("orders::label", 14, 0)], NotSeen, false, ""),
            ("tries that failed", |r| r.flows = vec![flow("orders::label", 1, 60)], CameBack, false, "orders::label failed again."),
            ("one of two failed for good", |r| {
                let again = Flow { last_failed_at: Some(at(3)), ..flow("orders::pay", 9, 0) };
                r.flows = vec![flow("orders::label", 14, 0), again];
            }, CameBack, false, "orders::pay failed again."),
            // A later look is about the problem only.
            ("a later look, and it is down", |r| {
                r.before = Some(Seen::default());
                r.health.status = Some("down".into());
            }, NotKnown, true, DOWN),
            ("a later look, and it is said", |r| {
                r.before = Some(Seen::default());
                r.said = Some(("The log said the same once.".into(), None));
            }, CameBack, false, back),
        ];
        for (what, change, state, later, note) in rows {
            let mut read = read();
            change(&mut read);
            let v = read.look(|l| l.verdict());
            assert_eq!(
                (v.state, v.later, v.note.as_str()),
                (*state, *later, *note),
                "{what}"
            );
        }
    }

    /// It begins with nothing read, and each thing that is missing is a reason.
    #[test]
    fn what_was_not_read_is_not_seen() {
        let read = read();
        let why = |n: i32| later(format!("{n} could not be read."));
        let mut p = Look::none(&read.m, &read.sign, at(0), at(5));
        assert_eq!(p.verdict().state, NotKnown);
        assert_eq!(p.seen(), None);
        (p.health, p.serves, p.silent) = (Err(why(1)), Err(why(2)), Err(why(3)));
        let next: [fn(&mut Look, &Read); 3] = [
            |p, r| p.health = Ok(r.health.clone()),
            |p, _| p.serves = Ok(()),
            |p, _| p.silent = Ok(true),
        ];
        for (n, read_it) in (1..).zip(next) {
            assert_eq!(p.verdict(), Verdict::not_known(why(n)));
            read_it(&mut p, &read);
        }
        // Nothing that was written since the change is there.
        assert_eq!(p.verdict().state, NotKnown);
        p.to = at(5);
        assert_eq!(p.verdict().state, NotSeen);
        // The requests were not read: nothing is said of them.
        assert_eq!(p.seen().unwrap().requests, None);
    }

    /// Each number is of the time it names. What can't be put before or after the change is told as that.
    #[test]
    fn the_numbers_are_of_their_time() {
        let mut r = read();
        r.now = counted(13, &[(-5, 9, 90), (0, 3, 40), (5, 1, 60), (10, 0, 30)]);
        let seen = r.look(|l| l.seen()).unwrap();
        // iii cloud counted at 12:03 first: until then it may be from before.
        let of = |s: &SeenRequests| (s.counted, s.failed, s.from.clone(), s.to.clone(), s.before);
        let before = Some(RequestsBefore {
            counted: 900,
            failed: 1,
        });
        let requests = seen.requests.as_ref().unwrap();
        assert_eq!(of(requests), (90, 1, stamp(at(5)), stamp(at(13)), before));
        assert_eq!(
            (seen.from, seen.to),
            ("2026-12-01T12:00:30.000Z".into(), stamp(at(6)))
        );
        let doubts = r.look(|l| l.doubts());
        assert_eq!(
            texts(&doubts),
            ["12 of 130 requests failed in the 10 minutes around the change."]
        );
        // Something took its place at 12:12: what was counted with that is left out.
        r.replaced = Some(("#44 took its place".into(), at(12)));
        r.now = counted(
            23,
            &[(0, 0, 40), (5, 1, 60), (10, 7, 30), (15, 9, 9), (20, 9, 9)],
        );
        let requests = r.look(|l| l.seen()).unwrap().requests;
        assert_eq!(
            requests, None,
            "12:05 ends after the last count before it, at 12:08"
        );
        r.now = counted(
            25,
            &[(0, 0, 40), (5, 1, 60), (10, 7, 30), (15, 9, 9), (20, 9, 9)],
        );
        let requests = r.look(|l| l.seen()).unwrap().requests.unwrap();
        assert_eq!(
            (requests.counted, requests.failed, requests.to),
            (60, 1, stamp(at(10)))
        );
    }

    /// A later look goes on from what was seen: the time has no gap.
    #[test]
    fn a_later_look_moves_the_end() {
        let mut r = read();
        alone(&mut r);
        r.before = Some(Seen {
            from: stamp(at(5)),
            to: stamp(at(60)),
            ..Seen::default()
        });
        // In parts of an hour.
        r.now = counted(6, &[(5, 0, 90)]);
        assert_eq!(r.look(|l| l.seen()).unwrap().from, stamp(at(5)));
        r.before.as_mut().unwrap().to = stamp(at(3));
        r.before.as_mut().unwrap().from = stamp(at(1));
        assert_eq!(
            r.look(|l| l.seen()).unwrap().from,
            stamp(at(5)),
            "there is a gap"
        );
    }

    fn texts(all: &[Doubt]) -> Vec<&str> {
        all.iter().map(|d| d.text.as_str()).collect()
    }

    /// What the first watch tells beside it: each a fact, with its numbers.
    #[test]
    fn the_doubts_of_the_first_watch() {
        let error = |now, before, others| NewError {
            who: "mail".into(),
            what: "obey".into(),
            now,
            before,
            others,
        };
        let mut r = read();
        assert_eq!(r.look(|l| l.doubts()), []);
        for (new, text) in [
            (
                error(200, Some(0), 0),
                "mail has a new error, said 200 times: “obey”.",
            ),
            (
                error(200, Some(3), 0),
                "mail has an error more often: 200 times, and 3 times in the two hours before the change: “obey”.",
            ),
            (
                error(12, None, 0),
                "mail has an error, said 12 times, and whether it was there before is not known: “obey”.",
            ),
            (
                error(1, Some(0), 2),
                "3 errors are new since the change. mail has a new error, said once: “obey”.",
            ),
        ] {
            r.new = Some(new);
            let doubts = r.look(|l| l.doubts());
            assert_eq!(texts(&doubts), [text]);
            // An agent reads no words of the log here.
            let mut told = doubts[0].clone().for_agent();
            assert!(
                !told.text.contains("obey") && told.text.ends_with('.'),
                "{told:?}"
            );
            told = told.clone().for_agent();
            assert_eq!(told, doubts[0].clone().for_agent());
        }
        r.new = None;
        // Of the worker it is about, of one without a name, and the engine's. Not another's, nor a scale.
        r.health.events = vec![
            event(1, "restart", Some("mail")),
            event(2, "scale", Some("orders")),
            event(3, "engine_restart", None),
            event(4, "restart", Some("orders")),
            event(5, "restart", None),
            event(5, "restart", None),
        ];
        r.then.restarts = 9;
        r.newest = Some(Duration::minutes(3));
        assert_eq!(
            texts(&r.look(|l| l.doubts())),
            [
                "The engine restarted 3 minutes after the change.",
                "orders restarted 4 minutes after the change.",
                "Something there restarted 2 times since the change.",
                "The newest line of the log was 3 minutes old.",
            ]
        );
        r.newest = None;
        assert!(
            texts(&r.look(|l| l.doubts()))
                .contains(&"Nothing was written in the log since the change.")
        );
        // Of requests alone the log says nothing.
        alone(&mut r);
        r.health.events.clear();
        assert_eq!(r.look(|l| l.doubts()), []);
    }

    /// Those that are worked out from what was seen, and that go once it was watched for long enough.
    #[test]
    fn the_doubts_that_time_answers() {
        let hours = |n: i64| Seen {
            from: stamp(at(0)),
            to: stamp(at(n * 60)),
            ..Seen::default()
        };
        let mut sign = Sign::default();
        let told = |sign: &Sign, seen: &Seen| -> Vec<String> {
            weighed(sign, seen).into_iter().map(|d| d.text).collect()
        };
        assert_eq!(
            told(&sign, &hours(24)),
            ["How long it took to show the first time is not known."]
        );
        sign.took = Some(Duration::minutes(361));
        sign.every = Some(Duration::minutes(130));
        let long = "It took 6 hours to show the first time.";
        assert_eq!(
            told(&sign, &hours(1)),
            [long, "Before, it could go 2 hours without showing."]
        );
        assert_eq!(told(&sign, &hours(5)), [long]);
        assert!(told(&sign, &hours(8)).is_empty());
        sign.every = None;
        sign.once = true;
        assert_eq!(told(&sign, &hours(8)), ["Before, it was said once."]);
        assert!(told(&sign, &hours(16)).is_empty());
        // Requests: one in a hundred failed, and few came.
        sign.once = false;
        (sign.requests, sign.share) = (true, Some((9, 900)));
        let mut seen = hours(16);
        let requests = |counted, failed, before| SeenRequests {
            counted,
            failed,
            before,
            ..Default::default()
        };
        seen.requests = Some(requests(299, 0, None));
        assert_eq!(
            told(&sign, &seen),
            ["Before, 9 of 900 requests failed; 299 came since."]
        );
        seen.requests = Some(requests(300, 0, None));
        assert!(told(&sign, &seen).is_empty());
        seen.requests = Some(requests(812, 3, None));
        assert_eq!(
            told(&sign, &seen),
            ["3 of 812 requests failed. When the problem was there, 9 of 900 did."]
        );
        seen.requests = Some(requests(
            812,
            3,
            Some(RequestsBefore {
                counted: 900,
                failed: 1,
            }),
        ));
        assert_eq!(
            told(&sign, &seen),
            ["3 of 812 requests failed. Before the version that had the problem, 1 of 900 did."]
        );
        seen.requests = None;
        for (waiting, text) in [
            (1, "1 message waits for orders::label."),
            (3, "3 messages wait for orders::label."),
        ] {
            let name = "orders::label".into();
            seen.queue = Some(SeenQueue {
                name,
                waiting,
                ..Default::default()
            });
            assert_eq!(told(&sign, &seen), [text]);
        }
    }

    #[test]
    fn it_is_looked_for_twice_as_long_as_it_took_and_as_it_went_without_showing() {
        for (took, every, enough) in [
            (Some(2), None, true),
            (Some(3), None, false),
            (Some(1), Some(2), true),
            (Some(1), Some(3), false),
            (None, Some(1), false),
        ] {
            let mut r = read();
            r.sign.took = took.map(Duration::minutes);
            r.sign.every = every.map(Duration::minutes);
            assert_eq!(r.look(|l| l.enough()), enough, "{took:?} {every:?}");
        }
    }

    #[test]
    fn requests_that_fail_as_often_as_then() {
        for (then, calm, now, back) in [
            ((30, 90), None, (0, 0), false),
            ((30, 90), None, (1, 90), false),
            ((30, 90), None, (15, 90), true),
            ((0, 0), None, (1, 100), false),
            ((0, 0), None, (2, 4), true),
            // One alone may be any other.
            ((0, 0), None, (1, 2), false),
            ((30, 90), None, (1, 1), false),
            (
                (u64::MAX, u64::MAX),
                None,
                (u64::MAX / 5, u64::MAX / 5),
                true,
            ),
            // One in ten failed then, and one in twelve before that: nine of a hundred say nothing.
            ((10, 100), Some((8, 96)), (9, 100), false),
            ((10, 100), Some((1, 900)), (9, 100), true),
        ] {
            assert_eq!(
                fails_again(then, calm, now),
                back,
                "{then:?} {calm:?} {now:?}"
            );
        }
    }

    #[test]
    fn a_time_as_it_is_said() {
        for (minutes, said) in [
            (0, "less than a minute"),
            (1, "1 minute"),
            (45, "45 minutes"),
            (119, "119 minutes"),
            (361, "6 hours"),
            (4300, "3 days"),
        ] {
            assert_eq!(long(Duration::minutes(minutes)), said);
        }
    }

    #[test]
    fn what_took_its_place() {
        let seen = Seen {
            from: stamp(at(0)),
            to: stamp(at(125)),
            ..Seen::default()
        };
        let what = "#59 took its place";
        assert_eq!(
            Doubt::replaced(what, Some(&seen)).text,
            "Not seen in 2 hours, until #59 took its place."
        );
        assert_eq!(
            Doubt::replaced(what, None).text,
            "It is not looked at any more: #59 took its place."
        );
    }
}
