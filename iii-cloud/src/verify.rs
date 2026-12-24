//! Is the problem there again? Once what the agent changed serves, the worker looks for the same problem, for as long as
//! it took to show the first time (`verifying`), and then now and then for a day. It says what it saw (`seen.rs`), never
//! that the problem is gone. It only reads, so a stop does not end it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::counts::{Counts, Tally, Times as Counting};
use crate::ctx::{Ctx, new_id};
use crate::error::{CloudError, Res};
use crate::fold::crash;
use crate::live::Live;
use crate::moment::{
    self, ByOthers, Counted, Evidence, Flow, Health, HealthEvent, Moment, Version, stamp, time,
};
use crate::power::{Act, ActOutcome, Acted};
use crate::redact::HIDDEN;
use crate::said::{
    CapReason, Crashed, LogLevel, Said as Log, SaidGroup, SaidRequest, SaidState, said_apart,
    sentence_of,
};
use crate::seen::{
    COUNTS_MINUTES, DAY_HOURS, Fact, HOURS, Look, MOST_MINUTES, Missing, NOT_SAID, NewError, Times,
    Verdict, WORSE, enough, is_restart, later, may_be, never, restarted_for, unread, weighed, were,
};
use crate::types::*;

pub use crate::seen::{Doubt, DoubtKind, RequestsBefore, Seen, SeenLog, SeenQueue, SeenRequests};

/// Shorter says nothing.
const LEAST_MINUTES: i64 = 5;
/// Failed requests alone take longer: what iii cloud surely counted begins 10 minutes after the change or so, and ends 5
/// before the last look.
const REQUESTS_MINUTES: i64 = 25;
/// What the version before still says while it goes, and what the log is late by.
const SETTLE_SECONDS: u64 = 30;
const EVERY_SECONDS: u64 = 30;
/// By then all that was said before the change is in the log: what is told begins there.
const START_SECONDS: u64 = SETTLE_SECONDS * 2 + EVERY_SECONDS;
/// After the time is over, how long iii cloud is given to answer and to count, and a worker to be ready.
const GIVE_UP_SECONDS: u64 = COUNTS_MINUTES as u64 * 60 + 60;
/// iii cloud says "scheduled" to a restart. One nothing shows after this long is taken for done.
const RESTART_SECONDS: u64 = 180;
/// And one that is not ready again after this long did not go well.
const RESTART_GIVE_UP_SECONDS: u64 = 600;
const SIGNS_MAX: usize = 20;
/// Sentences looked for one by one, each in all of the window: no more searches than one reading of a log makes.
const ALONE_MAX: usize = 8;
/// Letters of a line it is looked for with.
const PIECE: usize = 100;
/// Letters of an error that is told.
const SENTENCE: usize = 160;
/// A clock that is further behind than this is not looked for: nothing is known then. A later look begins as long before
/// the end of the last one: a line may come late.
const REACH_HOURS: i64 = 2;
/// iii cloud keeps the log this long.
const KEPT_HOURS: u64 = 7 * 24;
/// A first watch that ends later than this after its time is told as a later look: the worker was away.
const NEWS_SECONDS: u64 = 3600;
/// The evidence of the start, and of the newest times it came back.
const SHOWED_MAX: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Verify {
    pub state: VerifyState,
    /// When what the agent changed went live.
    pub since: String,
    /// The end of the first watch: it is as long as the problem took to show, from 5 to 30 minutes. At least 25 when
    /// failed requests are all that showed it.
    pub until: String,
    /// The deployment that brought it. Absent for a restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deployment_id: Option<String>,
    /// The restart that brought it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart: Option<Restart>,
    /// With `came_back`, what came back. With `not_known`, why it could not be looked for. Never with `not_seen`: there
    /// `seen` says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// When the problem was first there again, as iii cloud has it; else when it was seen. Only with `came_back`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub came_back_at: Option<String>,
    /// What was seen, and from when to when. With `verifying`, so far. With `not_known` only when failed requests are all
    /// that showed the problem: some failed since the change, and iii cloud doesn't say which.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<Seen>,
    /// What a person should weigh. There may be none, and two of one kind.
    #[serde(default)]
    pub doubts: Vec<Doubt>,
    /// It is looked at again then: for a day at most, and once more for the lines that came late. The next look can still
    /// find it: `came_back`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_look_at: Option<String>,
}

/// A restart the agent asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Restart {
    /// The group, or `engine`.
    pub target: String,
    pub asked_at: String,
    /// It is ready again: the sign is read from `since` on. Until then, `since` is when it was asked for.
    pub ready: bool,
    /// It was seen going.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub went: bool,
}

impl Restart {
    fn is_of(&self, group: Option<&str>) -> bool {
        self.target == ENGINE || group == Some(self.target.as_str())
    }
}

/// What `auto::restart` calls the engine.
const ENGINE: &str = "engine";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VerifyState {
    Verifying,
    /// The problem was looked for in all of the time from `seen.from` to `seen.to`, and was not there. It doesn't say
    /// that it is gone: `doubts` says what to weigh.
    NotSeen,
    /// The problem is there again, or the worker it is about is not ready. `note` says which.
    CameBack,
    /// It could not be looked for. `note` says why.
    NotKnown,
}

/// Something the log said.
#[derive(Debug, Clone, PartialEq)]
enum Words {
    /// A sentence of the evidence: by its id, or by its words from the same worker, whatever level it has now.
    Known(String, Option<String>, String),
    /// The line the person pointed at, as a sentence, and which worker's (None: whichever).
    Line(Option<String>, String),
    /// The same, when the evidence doesn't have it: the first words of a sentence, before what caused it.
    First(Option<String>, String),
}

impl Words {
    fn of(s: &moment::Said) -> Self {
        Words::Known(s.id.clone(), s.worker.clone(), s.say.clone())
    }

    fn are(&self, g: &SaidGroup) -> bool {
        let of = |worker: &Option<String>| worker.is_none() || g.worker == *worker;
        match self {
            Words::Known(id, worker, say) => {
                g.id == *id || g.worker == *worker && moment::same_words(say, &g.say)
            }
            Words::Line(worker, say) => of(worker) && moment::same_words(say, &g.say),
            Words::First(worker, say) => {
                of(worker) && moment::same_words(say, &sentence_of(&g.sample.text))
            }
        }
    }
}

impl Live {
    /// Its problem is looked for from `since` on. False: nothing showed it, so there is nothing to look for.
    fn begin(
        &mut self,
        deployment_id: Option<String>,
        restart: Option<Restart>,
        since: DateTime<Utc>,
        secs: impl Fn(u64) -> Duration,
    ) -> Option<bool> {
        let sign = Sign::all(self)?;
        let read = self.evidence.as_ref()?.log.is_some();
        let nothing = sign.nothing().then_some(match read {
            true => "Nothing in the log, the requests or the restarts showed this problem when this started, so there was nothing to look for. Look at it yourself.",
            false => "The log could not be read when this started, so there was nothing to look for. Look at it yourself.",
        });
        self.served = None;
        self.clock = Clock::default();
        self.changed_at.get_or_insert(stamp(since));
        self.verify = Some(Verify {
            state: match nothing {
                Some(_) => VerifyState::NotKnown,
                None => VerifyState::Verifying,
            },
            since: stamp(since),
            until: stamp(since + secs(START_SECONDS + sign.minutes() as u64 * 60)),
            deployment_id,
            restart,
            note: nothing.map(str::to_owned),
            came_back_at: None,
            seen: None,
            doubts: vec![],
            next_look_at: None,
        });
        Some(nothing.is_none())
    }

    /// It came back: that is what there is to go by now. What it was at first is still looked for.
    fn showed_again(&mut self, evidence: Evidence) {
        self.showed.push(kept(&evidence));
        if self.showed.len() > SHOWED_MAX {
            self.showed.remove(1);
        }
        self.evidence = Some(evidence);
    }

    /// `verify` as it is answered: with what its numbers say beside those of the first sign.
    pub fn verified(&self) -> Option<Verify> {
        let mut v = self.verify.clone()?;
        let over = matches!(v.state, VerifyState::NotSeen | VerifyState::NotKnown);
        if let (true, Some(seen), Some(sign), Some(since)) =
            (over, &v.seen, Sign::all(self), time(&v.since))
        {
            v.doubts.extend(weighed(&sign, seen, since));
            v.doubts.sort_by_key(|d| d.kind);
        }
        Some(v)
    }
}

impl Verify {
    /// As an agent reads it.
    pub fn for_agent(mut self) -> Self {
        let doubts = self.doubts.into_iter();
        self.doubts = doubts.map(Doubt::for_agent).collect();
        self
    }
}

/// How the environment was when the hand-off started, whatever its evidence is about later: what a change is compared
/// with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Baseline {
    pub health: Option<String>,
    /// The workers that were not ready, or had restarted.
    pub workers: Vec<moment::WorkerHealth>,
}

impl Baseline {
    pub fn of(e: &Evidence) -> Self {
        Self {
            health: e.health.clone(),
            workers: e.workers.clone(),
        }
    }
}

/// What of an evidence tells that the problem is there.
pub fn kept(e: &Evidence) -> Evidence {
    Evidence {
        read_at: e.read_at.clone(),
        from: e.from.clone(),
        to: e.to.clone(),
        serving: e.serving.clone(),
        events: e.events.clone(),
        traffic: e.traffic.clone(),
        log: e.log.clone(),
        written_by_others: ByOthers {
            said: e.written_by_others.said.clone(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// A sentence of the evidence, as it is looked for by itself.
#[derive(Debug, Clone, PartialEq)]
struct Sought {
    worker: Option<String>,
    /// Its line as a sentence, before what caused it.
    head: String,
    /// Words of that line that are always the same, as they were written.
    piece: Option<String>,
    last: Option<DateTime<Utc>>,
    marked: bool,
    /// A crash that says no level: it is found where all of those were looked for.
    crash: bool,
}

impl Sought {
    fn of(s: &moment::Said) -> Self {
        let head = sentence_of(&s.sample);
        Self {
            worker: s.worker.clone(),
            piece: piece_of(&head, &s.sample),
            head,
            last: time(&s.last),
            marked: s.marked(),
            crash: s.raised && crash::asked_for(&s.sample),
        }
    }

    /// The same line, whatever caused it.
    fn is_like(&self, g: &SaidGroup) -> bool {
        g.worker == self.worker && moment::same_words(&self.head, &sentence_of(&g.sample.text))
    }

    /// It may be: what differs is in a part that is hidden, or was cut.
    fn may_be(&self, g: &SaidGroup) -> bool {
        g.worker == self.worker
            && !self.is_like(g)
            && may_say(&self.head, &sentence_of(&g.sample.text))
    }

    /// The line is there, and what caused it that time may be in one that was not read.
    fn is_open(&self, told: &Log) -> bool {
        let open = |g: &SaidGroup| g.open || !told.crashes;
        told.groups.iter().any(|g| open(g) && self.is_like(g))
    }
}

/// Two sentences are the same as far as both can be read: until the first part that is hidden or was cut in one of them,
/// and from the last one on.
fn may_say(a: &str, b: &str) -> bool {
    let read = |s: &str| {
        let kept = s.strip_suffix("...").filter(|s| s.len() > 400);
        let end = s.rfind(HIDDEN).map_or(0, |at| at + HIDDEN.len());
        (
            kept.is_none() && end == 0,
            s.find(HIDDEN).or(kept.map(str::len)).unwrap_or(s.len()),
            kept.map_or(s.len() - end, |_| 0),
        )
    };
    let ((a_whole, a_start, a_end), (b_whole, b_start, b_end)) = (read(a), read(b));
    let (start, end) = (a_start.min(b_start), a_end.min(b_end));
    let (a, b) = (a.as_bytes(), b.as_bytes());
    !(a_whole && b_whole) && a[..start] == b[..start] && a[a.len() - end..] == b[b.len() - end..]
}

/// The longest words between the values of `head` that `line` has as they are. Only what a program writes the same way
/// in plain text and in JSON.
fn piece_of(head: &str, line: &str) -> Option<String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || " _-.:,=()".contains(c);
    let mut fixed = String::new();
    let head = head.replace(HIDDEN, "\n");
    let mut rest = head.as_str();
    while let Some((before, hole)) = rest.split_once('{') {
        fixed.push_str(before);
        fixed.push('\n');
        rest = hole.split_once('}').map_or("", |(_, after)| after);
    }
    fixed.push_str(rest);
    fixed
        .split(|c| !plain(c))
        .map(|p| p.trim()[..p.trim().len().min(PIECE)].trim_end())
        .filter(|p| p.bytes().filter(u8::is_ascii_alphabetic).count() >= 3 && line.contains(p))
        .max_by_key(|p| p.len())
        .map(str::to_owned)
}

/// What said that something was wrong, taken from the moment and its evidence.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Sign {
    /// What the log said.
    said: Vec<Words>,
    /// Those of the evidence, each by itself.
    sought: Vec<Sought>,
    /// iii cloud may keep some of it as less than a warning.
    quiet: bool,
    /// The line the person pointed at was not found in the evidence.
    unseen: bool,
    /// Requests failed: this many of the window's, of that many. Zero of zero when it was not counted.
    pub failed: Option<(u64, u64)>,
    /// What restarted, of what the moment names: the group and the worker (None: iii cloud didn't say).
    pub restarted: Vec<(Option<String>, Option<String>)>,
    /// It is one of requests: as many failed while it was said, and as often.
    pub requests: bool,
    /// Of the requests of its time, this many failed, of that many.
    pub share: Option<(u64, u64)>,
    /// The times it is known to have been said at.
    pub at: Vec<DateTime<Utc>>,
    /// When it was first there, and last, as far as is known.
    pub span: Option<Span>,
    /// How long the version had served when it first showed, and all else that is looked for with it.
    pub took: Option<Duration>,
    /// The longest it went without showing, and whether it was only said once.
    pub every: Option<Duration>,
    pub once: bool,
    /// When it was last there in the newest evidence, and until when that is.
    last: Option<DateTime<Utc>>,
    until: Option<DateTime<Utc>>,
    /// For how long it had not been there when it was changed.
    pub gap: Option<Duration>,
    /// When the version that had it went live.
    pub live: Option<DateTime<Utc>>,
}

impl Sign {
    /// All that showed the problem. What it was at first stays, and each time it came back adds to it.
    fn all(l: &Live) -> Option<Sign> {
        let m = l.moment.as_ref()?;
        let mut all = l.showed.iter();
        let first = all.next().or(l.evidence.as_ref())?;
        let live = first
            .serving
            .as_ref()
            .and_then(|v| time(v.since.as_deref()?));
        let mut sign = Sign::of(m, first, live);
        // Those are from a change on.
        all.for_each(|e| sign.add(Sign::of(m, e, time(&e.from))));
        sign.gap = l.clock.gap_ms.map(Duration::milliseconds);
        Some(sign)
    }

    fn add(&mut self, new: Sign) {
        self.once &= new.said.is_empty();
        self.quiet |= new.quiet;
        self.unseen &= new.unseen;
        for w in new.said {
            if !self.said.contains(&w) {
                self.said.push(w);
            }
        }
        for s in new.sought {
            if !self.sought.contains(&s) {
                self.sought.push(s);
            }
        }
        self.failed = self.failed.or(new.failed);
        for r in new.restarted {
            if !self.restarted.contains(&r) {
                self.restarted.push(r);
            }
        }
        (self.last, self.until) = (self.last.max(new.last), self.until.max(new.until));
        self.requests |= new.requests;
        self.share = self.share.filter(|s| s.0 > 0).or(new.share);
        self.at.extend(new.at);
        self.took = self.took.map(|t| new.took.map_or(t, |n| n.max(t)));
        self.every = self.every.max(new.every);
    }

    fn of(m: &Moment, e: &Evidence, live: Option<DateTime<Utc>>) -> Self {
        // The times of each sentence; and those of the restarts, and of the requests that failed.
        let mut at: Vec<Vec<DateTime<Utc>>> = vec![];
        let mut showed: Vec<Vec<DateTime<Utc>>> = vec![];
        let times = |s: &moment::Said| {
            [&s.first, &s.last]
                .into_iter()
                .filter_map(|t| time(t))
                .collect()
        };
        let mut out = Sign::default();
        let mut found: Vec<&moment::Said> = vec![];
        let said = &e.written_by_others.said;
        let traffic = e.traffic.as_ref();
        out.share = traffic.map(|t| (t.errors, t.requests));
        if let Some(line) = &m.line {
            let say = sentence_of(&line.text);
            found = said.iter().filter(|s| s.is_line(m, &say)).collect();
            out.said = found.iter().map(|s| Words::of(s)).collect();
            if found.is_empty() {
                out.said.push(Words::First(m.worker.clone(), say.clone()));
                (out.quiet, out.unseen) = (true, true);
                at.push(time(&line.at).into_iter().collect());
            }
            out.said.push(Words::Line(m.worker.clone(), say));
        } else if m.request.is_some() {
            out.failed = Some(out.share.unwrap_or_default());
            showed.push(failing(e, live));
        } else {
            let errors = |new_only: bool| {
                said.iter()
                    .filter(|s| s.level == LogLevel::Error)
                    .filter(move |s| !new_only || s.state != SaidState::Same)
                    .take(SIGNS_MAX)
                    .collect::<Vec<_>>()
            };
            found = errors(true);
            if found.is_empty() {
                found = errors(false);
            }
            out.said = found.iter().map(|s| Words::of(s)).collect();
            let own = |x: &&HealthEvent| is_restart(x) && may_be(x, &m.group, &m.worker);
            let restarts: Vec<_> = e.events.iter().filter(own).collect();
            for x in &restarts {
                let of = (x.group.clone(), x.worker.clone());
                if !out.restarted.contains(&of) {
                    out.restarted.push(of);
                }
            }
            let restarts: Vec<_> = restarts.iter().filter_map(|x| time(&x.at)).collect();
            if !restarts.is_empty() {
                out.every = restarts.windows(2).map(|w| w[1] - w[0]).max();
                out.last = restarts.iter().copied().max();
                showed.push(restarts);
            }
            if traffic.is_some_and(|t| t.errors > 0) {
                out.failed = out.share;
                showed.push(failing(e, live));
            }
        }
        out.sought = found.iter().map(|s| Sought::of(s)).collect();
        at.extend(found.iter().map(|s| times(s)));
        let quiet = found.iter().filter_map(|s| s.quiet_s).max();
        let quiet = quiet.map(|s| Duration::seconds(s.min(i32::MAX as u64) as i64));
        out.every = out.every.max(quiet);
        let count = found.iter().map(|s| s.count).max().unwrap_or(0);
        out.once = count == 1 && showed.is_empty();
        let tapped = m.line.as_ref().and_then(|l| time(&l.at));
        out.at = at.iter().flatten().copied().chain(tapped).collect();
        out.quiet |= out.sought.iter().any(|s| !s.marked);
        out.requests = m.request.is_some()
            || out.said.is_empty() && out.failed.is_some()
            || traffic.is_some_and(|t| t.errors >= count && failing_at(&t.buckets, &out.at));
        let known = || at.iter().chain(&showed).flatten().copied();
        out.span = known().min().zip(known().max());
        out.last = out.last.max(at.iter().flatten().copied().max());
        out.until = time(&e.to);
        // It may have stopped by itself before the hand-off. Not all of a long log is read.
        let capped = e.log.as_ref().is_some_and(|l| l.capped);
        if let (Some(last), Some(until), false) = (out.last, out.until, capped) {
            out.every = out.every.max(Some(until - last));
        }
        let after = |all: &Vec<DateTime<Utc>>, live| {
            all.iter()
                .map(|at| *at - live)
                .filter(|d| *d >= Duration::zero())
                .min()
        };
        out.took = live.and_then(|live| {
            at.iter()
                .chain(&showed)
                .filter_map(|all| after(all, live))
                .max()
        });
        out.live = live;
        out
    }

    #[cfg(test)]
    pub fn saying(mut self, say: &str) -> Self {
        self.said.push(Words::Line(None, say.into()));
        self
    }

    /// The log said it.
    pub fn is_said(&self) -> bool {
        !self.said.is_empty()
    }

    /// How many failed with it, of how many, when that is what it does.
    pub fn failing(&self) -> Option<(u64, u64)> {
        self.share.filter(|s| self.requests && s.0 > 0)
    }

    /// Failed requests are all that showed it.
    pub fn requests_alone(&self) -> bool {
        self.failed.is_some() && self.said.is_empty() && self.restarted.is_empty()
    }

    fn nothing(&self) -> bool {
        self.said.is_empty() && self.failed.is_none() && self.restarted.is_empty()
    }

    /// For how long it had not been there at `since`. `last`: when it was, as far as the two hours before that tell.
    fn stopped(&self, since: DateTime<Utc>, last: Option<DateTime<Utc>>) -> Duration {
        let reach = Duration::hours(REACH_HOURS);
        // Without a gap to those the evidence says it itself.
        let known = self.last.filter(|_| self.until >= Some(since - reach));
        let gap = last.max(known).map_or(reach, |last| since - last);
        gap.max(Duration::zero())
    }

    /// It is one of what restarted when the problem was that.
    fn is_restart(&self, e: &HealthEvent) -> bool {
        let may_be = |(group, worker): &(_, _)| may_be(e, group, worker);
        is_restart(e) && self.restarted.iter().any(may_be)
    }

    /// The workers it is about: any of them when that is not known.
    pub fn workers(&self, m: &Moment) -> Vec<Option<String>> {
        let mut all: Vec<Option<String>> = match &m.worker {
            Some(worker) => vec![Some(worker.clone())],
            None => self.sought.iter().map(|s| s.worker.clone()).collect(),
        };
        all.sort_unstable();
        all.dedup();
        match all.contains(&None) || all.is_empty() {
            true => vec![None],
            false => all,
        }
    }

    /// As long as it took to show, in the steps iii cloud counts in, from 5 to 30 minutes. 30 when that is not known.
    fn minutes(&self) -> i64 {
        let least = match self.said.is_empty() && self.restarted.is_empty() {
            true => REQUESTS_MINUTES,
            false => LEAST_MINUTES,
        };
        self.took
            .map_or(MOST_MINUTES, |d| {
                let step = COUNTS_MINUTES * 60;
                (d.num_seconds() + step - 1) / step * COUNTS_MINUTES
            })
            .clamp(least, MOST_MINUTES)
    }
}

/// The minutes in which requests failed. Those the version went live in are its own.
fn failing(e: &Evidence, live: Option<DateTime<Utc>>) -> Vec<DateTime<Utc>> {
    let buckets = e.traffic.iter().flat_map(|t| &t.buckets);
    let bad = buckets
        .filter(|b| b.errors > 0)
        .filter_map(|b| time(&b.start));
    let own =
        |at: DateTime<Utc>| live.filter(|live| at < *live && *live < at + Duration::minutes(5));
    bad.map(|at| own(at).unwrap_or(at)).collect()
}

/// Whether requests failed in the minutes that have one of these times.
pub(crate) fn failing_at(buckets: &[moment::TrafficPoint], at: &[DateTime<Utc>]) -> bool {
    let starts: Vec<_> = buckets.iter().filter_map(|b| time(&b.start)).collect();
    let long = match starts.as_slice() {
        [first, second, ..] => *second - *first,
        _ => Duration::minutes(5),
    };
    buckets
        .iter()
        .filter(|b| b.errors > 0)
        .filter_map(|b| time(&b.start))
        .any(|start| at.iter().any(|at| (start..start + long).contains(at)))
}

/// A deployment went live. When it brought what a live fix's agent changed, its problem is looked for from now on.
pub fn landed(ctx: &Arc<Ctx>, d: &Deploy) {
    if d.outcome != Outcome::Ready {
        return;
    }
    let of = ctx.store.read(|s| {
        s.handoffs
            .iter()
            .find(|h| {
                h.kind == HandoffKind::LiveFix
                    && h.environment_id == d.environment_id
                    && h.live
                        .verify
                        .as_ref()
                        .is_none_or(|v| v.deployment_id.as_deref() != Some(d.id.as_str()))
                    && (h
                        .live
                        .acts
                        .iter()
                        .any(|a| a.deployment_id.as_deref() == Some(d.id.as_str()))
                        // The person deployed what its check found ready.
                        || d.check_id.as_deref().is_some_and(|c| {
                            s.find_check(c)
                                .is_some_and(|c| c.handoff_id.as_deref() == Some(h.id.as_str()))
                        }))
            })
            .map(|h| h.id.clone())
    });
    if let Some(id) = of {
        let since = d.finished_at.as_deref().and_then(time);
        start(
            ctx,
            &id,
            Some(d.id.clone()),
            since.unwrap_or_else(|| ctx.cloud_time()),
        );
    }
}

/// Look for the hand-off's problem from `since` on. A later change starts it again.
pub fn start(ctx: &Arc<Ctx>, id: &str, deployment_id: Option<String>, since: DateTime<Utc>) {
    begin(ctx, id, deployment_id, None, since);
}

/// The same after a restart, from when what restarted is ready again: until then the replicas from before it still
/// say what they always said, and the restart itself is not the problem.
pub fn restarted(ctx: &Arc<Ctx>, id: &str, target: &str, asked: DateTime<Utc>) {
    let restart = Restart {
        target: target.to_string(),
        asked_at: stamp(asked),
        ready: false,
        went: false,
    };
    begin(ctx, id, None, Some(restart), asked);
}

fn begin(
    ctx: &Arc<Ctx>,
    id: &str,
    deployment_id: Option<String>,
    restart: Option<Restart>,
    since: DateTime<Utc>,
) {
    let secs = |n| Duration::from_std(ctx.secs(n)).unwrap_or_default();
    let started = ctx.store.update(|s| {
        let mut all = s.handoffs.iter_mut();
        let h = all.find(|h| h.id == id && h.kind == HandoffKind::LiveFix)?;
        h.live.begin(deployment_id, restart, since, secs)
    });
    let Some(going) = started else { return };
    crate::history::tell(ctx, id);
    if going {
        follow(ctx, id.to_string());
        // Its agent hears what comes of it, also one that was done a while ago.
        crate::handoff::follow(ctx, id.to_string());
    }
}

/// Go on with what a restart of the worker cut.
pub fn resume(ctx: &Arc<Ctx>) {
    let going: Vec<String> = ctx.store.read(|s| {
        s.handoffs
            .iter()
            .filter(|h| looks(h))
            .map(|h| h.id.clone())
            .collect()
    });
    for id in going {
        follow(ctx, id);
    }
}

/// Its agent waits: the first watch goes on.
pub fn waits(h: &Handoff) -> bool {
    h.live
        .verify
        .as_ref()
        .is_some_and(|v| v.state == VerifyState::Verifying)
}

/// Its problem is still looked for, now or later.
fn looks(h: &Handoff) -> bool {
    let next = |v: &Verify| v.next_look_at.is_some();
    waits(h) || h.live.verify.as_ref().is_some_and(next)
}

/// One reader per hand-off, whatever starts it again.
fn follow(ctx: &Arc<Ctx>, id: String) {
    let key = format!("verify:{id}");
    if !ctx.busy.lock().unwrap().insert(key.clone()) {
        return;
    }
    let ctx = ctx.clone();
    tokio::spawn(async move {
        while step(&ctx, &id).await {
            tokio::time::sleep(ctx.secs(EVERY_SECONDS)).await;
        }
        ctx.busy.lock().unwrap().remove(&key);
        // A change that went live between the last look and here.
        if ctx
            .store
            .read(|s| s.handoffs.iter().any(|h| h.id == id && looks(h)))
        {
            follow(&ctx, id);
        }
    });
}

/// One look. False: there is no more to look for.
async fn step(ctx: &Arc<Ctx>, id: &str) -> bool {
    let now = ctx.cloud_time();
    let found = ctx.store.read(|s| {
        let h = s.handoffs.iter().find(|h| h.id == id && looks(h))?;
        let next = h.live.verify.as_ref()?.next_look_at.as_deref();
        let waits = next.and_then(time).is_some_and(|at| now < at);
        Some((!waits).then(|| h.clone()))
    });
    let Some(h) = found else { return false };
    let Some((h, v)) = h.and_then(|h| Some((h.clone(), h.live.verify?))) else {
        return true;
    };
    let Some(since) = time(&v.since) else {
        return false;
    };
    if v.deployment_id.is_none() && h.live.served.is_none() {
        keep_served(ctx, &h, &v, since).await;
    }
    if let Some(r) = v.restart.as_ref().filter(|r| !r.ready) {
        match ready_again(ctx, &h, r, since).await {
            Again::NotYet { went } => {
                change(ctx, id, &v, |l| {
                    if let Some(r) = l.verify.as_mut().and_then(|v| v.restart.as_mut()) {
                        r.went |= went;
                    }
                });
            }
            Again::Yes => {
                let from = ctx.cloud_time();
                let long = time(&v.until).map_or(Duration::zero(), |until| until - since);
                change(ctx, id, &v, |l| {
                    if let Some(v) = &mut l.verify {
                        v.since = stamp(from);
                        v.until = stamp(from + long);
                        v.restart.as_mut().into_iter().for_each(|r| r.ready = true);
                    }
                });
                crate::history::tell(ctx, id);
            }
            Again::Never(why) => {
                let after = After::of(&v, Verdict::back(WORSE, why, None), ctx.cloud_time());
                keep(ctx, &h, &v, after, None).await;
            }
            Again::Unread(why) => {
                let now = ctx.cloud_time();
                let verdict = Verdict::not_known(later(why), &restarted_for(now - since));
                let after = After::of(&v, verdict, now);
                keep(ctx, &h, &v, after, None).await;
            }
        }
        return true;
    }
    let cloud = Cloud { ctx, h: &h };
    let mut clock = h.live.clock.clone();
    if let Some(after) = look(&cloud, &h.live, &v, &mut clock).await {
        keep(ctx, &h, &v, after, Some(clock)).await;
    }
    // Another change may have started it again meanwhile: the next look says.
    true
}

/// What `v` is after a look, and what an agent hears of it when it came back: that, and what else is a fact there.
struct After {
    verify: Verify,
    why: &'static str,
    beside: String,
}

impl After {
    fn of(v: &Verify, verdict: Verdict, now: DateTime<Utc>) -> Self {
        let back = verdict.state == VerifyState::CameBack;
        Self {
            why: verdict.why,
            beside: String::new(),
            verify: Verify {
                state: verdict.state,
                note: (verdict.state != VerifyState::NotSeen).then_some(verdict.note),
                came_back_at: back.then(|| stamp(verdict.first.unwrap_or(now))),
                seen: None,
                doubts: vec![],
                next_look_at: None,
                ..v.clone()
            },
        }
    }

    /// Nothing new comes of it.
    fn as_it_was(v: &Verify) -> Self {
        Self {
            verify: v.clone(),
            why: "",
            beside: String::new(),
        }
    }
}

type Values = HashMap<String, (Option<String>, Option<String>)>;

/// Where a look reads: iii cloud, or a made-up one with a time of its own.
trait Source: Sync {
    fn now(&self) -> DateTime<Utc>;
    /// So many seconds: they are shorter in a test.
    fn secs(&self, n: u64) -> Duration;
    /// The events of `window`: those of these workers before any other's.
    fn health(
        &self,
        window: Span,
        workers: &[Option<String>],
    ) -> impl Future<Output = Res<Health>> + Send;
    /// What serves, and all that is listed of what was live.
    fn serves(&self) -> impl Future<Output = Res<(Option<Version>, Vec<Version>)>> + Send;
    /// The value of each variable, and when it was written.
    fn values(&self) -> impl Future<Output = Res<Values>> + Send;
    fn counted(&self, window: Span) -> impl Future<Output = Res<Counted>> + Send;
    fn flows(&self) -> impl Future<Output = Res<Option<Vec<Flow>>>> + Send;
    fn said(&self, asked: SaidRequest, crashes: Crashed) -> impl Future<Output = Res<Log>> + Send;
    /// Words of the log as a person reads them.
    fn hide(&self, text: &str) -> String;
    /// When the newest line since then was written, by this worker (None: by whoever, and iii itself).
    fn newest(
        &self,
        since: DateTime<Utc>,
        worker: Option<&str>,
    ) -> impl Future<Output = Res<Option<DateTime<Utc>>>> + Send;
    /// The same of a deployment, from before it served too: that its engine and its workers started. iii writes those
    /// lines of every app, also of one that says nothing.
    fn started(&self, deployment: &str) -> impl Future<Output = Res<Option<DateTime<Utc>>>> + Send;
}

struct Cloud<'a> {
    ctx: &'a Ctx,
    h: &'a Handoff,
}

impl Cloud<'_> {
    fn base(&self) -> String {
        format!(
            "/teams/{}/environments/{}",
            self.h.team_id, self.h.environment_id
        )
    }

    async fn line(&self, of: &str, is: String, worker: Option<&str>) -> Res<Option<DateTime<Utc>>> {
        let mut logs = crate::cloud::Req::get(format!("{}/logs", self.base())).query(of, is);
        if let Some(worker) = worker {
            logs = logs.query("worker", worker);
        }
        let body = self.ctx.call(&logs).await?;
        let lines = body.get("lines").and_then(serde_json::Value::as_array);
        // A build has a log of its own, whatever comes of what it builds.
        let own = |l: &&serde_json::Value| l.get("source").is_some_and(|s| s != "build");
        let mut lines = lines.into_iter().flatten().filter(own);
        Ok(lines.find_map(|l| time(l.get("time")?.as_str()?)))
    }
}

impl Source for Cloud<'_> {
    fn now(&self) -> DateTime<Utc> {
        self.ctx.cloud_time()
    }
    fn secs(&self, n: u64) -> Duration {
        Duration::from_std(self.ctx.secs(n)).unwrap_or_default()
    }
    async fn health(&self, window: Span, workers: &[Option<String>]) -> Res<Health> {
        moment::health(self.ctx, &self.base(), window, workers, &[]).await
    }
    async fn serves(&self) -> Res<(Option<Version>, Vec<Version>)> {
        let of = crate::power::serves(self.ctx, &self.h.team_id, &self.h.environment_id);
        of.await.map(|s| (s.version, s.went))
    }
    async fn values(&self) -> Res<Values> {
        let all = crate::values::stored(self.ctx, &self.h.team_id, &self.h.environment_id).await;
        let all = all.ok_or_else(|| crate::home::unreadable("its variables"))?;
        let all = all.into_iter();
        Ok(all
            .map(|(name, v)| (name, (v.value, v.updated_at)))
            .collect())
    }
    async fn counted(&self, window: Span) -> Res<Counted> {
        moment::counted(self.ctx, &self.base(), window.0, window.1).await
    }
    async fn flows(&self) -> Res<Option<Vec<Flow>>> {
        moment::flows(self.ctx, &self.base()).await
    }
    async fn said(&self, asked: SaidRequest, crashes: Crashed) -> Res<Log> {
        let environment_id = self.h.environment_id.clone();
        let asked = SaidRequest {
            environment_id,
            ..asked
        };
        let look = crate::pipe::Look::by_itself();
        said_apart(self.ctx, asked, moment::READ_LOG_FOR, false, crashes, look).await
    }
    fn hide(&self, text: &str) -> String {
        moment::clean(text, &crate::handoff::env_values(self.ctx), SENTENCE)
    }
    async fn newest(
        &self,
        since: DateTime<Utc>,
        worker: Option<&str>,
    ) -> Res<Option<DateTime<Utc>>> {
        self.line("since", stamp(since), worker).await
    }
    async fn started(&self, deployment: &str) -> Res<Option<DateTime<Utc>>> {
        self.line("deployment_id", deployment.into(), None).await
    }
}

/// One look, and what comes of it. None: nothing to keep yet. The first watch waits for the log and the counts to come
/// to its end. A later look is one: whether what was changed still serves, whether the problem is there, the counts.
async fn look<S: Source>(s: &S, l: &Live, v: &Verify, clock: &mut Clock) -> Option<After> {
    let (m, sign) = (l.moment.as_ref()?, Sign::all(l)?);
    let (since, until) = (time(&v.since)?, time(&v.until)?);
    let planned = v.next_look_at.as_deref().and_then(time);
    let settle = settle(s);
    let (now, from) = (s.now(), since + settle);
    let mut newest = None;
    if planned.is_none() {
        newest = clock.hear(s, m, &sign, v, since).await;
    }
    if now <= from || planned.is_some_and(|at| now < at) {
        // What the clock heard first is kept.
        return (v.state == VerifyState::Verifying).then(|| After::as_it_was(v));
    }
    let mut p = Look::none(m, &sign, since, until);
    p.first = v.state == VerifyState::Verifying;
    p.before = v.seen.as_ref().filter(|_| !p.first);
    p.then = l.before.clone().unwrap_or_default();
    // Until then all was looked at, and what was changed served.
    let looked = v.seen.as_ref().and_then(|b| time(&b.to)).unwrap_or(from);
    (p.serves, p.replaced) = serves(s, l, v, looked).await;
    // What is told ends with the first day.
    let day = since + s.secs(DAY_HOURS * 3600);
    let end = p.replaced.as_ref().map(|r| r.1).filter(|at| *at < day);
    let end = end.or((now > day + settle).then_some(day));
    let late = s.secs(GIVE_UP_SECONDS);
    p.goal = planned.map_or(until, |at| at - late);
    p.goal = end.map_or(p.goal, |end| p.goal.min(end - near(s)));
    let last = now >= p.goal + settle;
    let given_up = now >= planned.unwrap_or(until) + late;
    (p.now, p.until) = (now, end.unwrap_or(now));
    let window = (
        from.max(looked - Duration::hours(REACH_HOURS)),
        // A clock may be a little ahead.
        end.unwrap_or(now + settle),
    );
    let gone = now - window.0 > s.secs(KEPT_HOURS * 3600);
    if gone {
        (p.health, p.again) = (Err(never(GONE)), Err(never(GONE)));
    } else {
        // The restart the agent asked for ended when that was ready.
        let begins = if v.restart.is_some() { since } else { from };
        p.begins = begins;
        let span = (begins, end.unwrap_or(now));
        let health = s.health(span, &sign.workers(m)).await.map_err(unread);
        // The first watch reads all of it each time.
        let reaches = p.before.map_or(from, |_| looked);
        p.again = clock.restarted(&sign, &health, reaches, end.is_some());
        p.health = health;
        clock.counts(s, &mut p, (from, end)).await;
        if planned.is_some() {
            let heard = s.newest(from, m.worker.as_deref()).await.ok();
            newest = heard.map(|n| n.map(|t| now - t));
            p.old = p.old.max(now - looked);
        }
    }
    p.newest = newest;
    p.from = clock.counts_from().unwrap_or(from + near(s));
    p.to = now - clock.late().map_or(settle, |late| late.max(settle));
    p.to = end.map_or(p.to, |end| p.to.min(end - near(s)));

    // What was counted less than a minute ago may not be told yet.
    let counted = p.counts.as_ref().ok().and_then(|c| c.as_of);
    let counted = counted.is_some_and(|at| at >= p.goal && now - at >= near(s));
    // iii cloud goes through all of the log once: when nothing else is waited for.
    let ready = given_up || planned.is_some() || counted && p.to >= p.goal && p.runs().is_ok();
    let whole = last && ready;
    let log = Reading {
        s,
        m,
        sign: &sign,
        clock,
        window,
        from,
        end,
    };
    match (whole, p.before) {
        // It took its place at once, or iii cloud has it no more.
        _ if gone || window.0 >= window.1 => (),
        (false, _) => log.glance(&mut p).await,
        (true, None) => {
            p.beside(s, end.unwrap_or(now)).await;
            log.all(&mut p, l, true).await;
        }
        (true, Some(before)) => {
            p.go_on(s, before, end.unwrap_or(now)).await;
            log.more(&mut p, l).await;
        }
    }

    let verdict = p.verdict();
    let state = verdict.state;
    if verdict.later && !given_up || !whole && state != VerifyState::CameBack {
        // So far. When nobody could say what serves, the time that was looked at goes on from before that.
        let mut after = After::as_it_was(v);
        if p.serves.is_ok() && p.replaced.is_none() {
            after.verify.seen = p.seen();
        }
        return (v.state == VerifyState::Verifying).then_some(after);
    }
    if clock.gap_ms.is_none() && whole && (p.silent.is_ok() || sign.requests_alone()) {
        clock.gap_ms = gap(s, m, &sign, since).await;
    }
    let known = Sign {
        gap: clock.gap_ms.map(Duration::milliseconds),
        ..sign.clone()
    };
    let mut hours = HOURS.into_iter().map(|h| since + s.secs(h * 3600));
    let next = hours.find(|at| *at > now);
    let next = next.filter(|_| p.replaced.is_none());
    let next = match state {
        VerifyState::CameBack => None,
        // It was long enough by the look before this one: this one was for the lines that came late.
        VerifyState::NotSeen => next.filter(|_| {
            let over = p.before.is_some_and(|seen| enough(&known, seen, since));
            !over || now < since + s.secs(REACH_HOURS as u64 * 3600)
        }),
        _ => next.filter(|_| verdict.later || p.before.is_some()),
    };
    // What was seen before one that could not be done stays true, and what this one counted is told with it. Of requests
    // alone those that failed are all there is to tell.
    let fails = sign.requests_alone() && p.requests().is_some_and(|r| r.failed > 0);
    let told = fails && p.serves.is_ok();
    let kept = state == VerifyState::NotKnown && p.before.is_some() && !told;
    let mut after = match kept {
        true => After::as_it_was(v),
        false => After::of(v, verdict, now),
    };
    let of = &mut after.verify;
    of.next_look_at = next.map(stamp);
    match (&mut of.seen, &p.serves) {
        // These may be of another version.
        (_, Err(_)) => (),
        (Some(seen), _) => (seen.requests, seen.queue) = (p.requests(), p.queue()),
        (None, _) => {
            // With requests alone, the numbers say what could not be told from them.
            let tells = state != VerifyState::NotKnown || sign.requests_alone();
            of.seen = p.seen().filter(|_| tells);
        }
    }
    if state == VerifyState::CameBack {
        if p.before.is_none() {
            after.beside = p.facts();
        }
        return Some(after);
    }
    if of.seen.is_some() {
        // Those of the first watch stay, but for what the log does now.
        of.doubts = match p.before {
            None => p.doubts(),
            Some(_) => {
                let mut all = v.doubts.clone();
                let late = all.iter().position(|d| d.kind == DoubtKind::LateLog);
                let was = late.map(|n| all.remove(n));
                // Nor what waited in its queue, once that was read again.
                if !p.queues.is_empty() {
                    all.retain(|d| d.kind != DoubtKind::StillFailing);
                    all.extend(p.waiting());
                }
                // What it was hours ago isn't how it is.
                all.extend(match p.newest {
                    Some(_) => p.late_log(),
                    None => was.map(|_| p.not_heard()),
                });
                if let Some(around) = p.around() {
                    all.retain(|d| d.kind != DoubtKind::Around);
                    all.push(around);
                }
                all
            }
        };
        let seen = of.seen.as_ref().filter(|_| !kept);
        let replaced = p.replaced.iter().filter(|r| r.1 < day);
        of.doubts
            .extend(replaced.map(|(what, _)| Doubt::replaced(what, seen)));
        if let (Ok(counts), Ok(_)) = (&p.counts, &p.serves) {
            clock.tally = counts.tally.clone();
        }
    }
    Some(after)
}

/// Whether what was changed is what serves; or what took its place first, and when. A time that nobody knows is `looked`:
/// until then it served.
async fn serves<S: Source>(
    s: &S,
    l: &Live,
    v: &Verify,
    looked: DateTime<Utc>,
) -> (Fact<()>, Option<(String, DateTime<Utc>)>) {
    let read = async || -> Fact<Option<(String, DateTime<Utc>)>> {
        let changed = v.deployment_id.as_ref().or(l.served.as_ref());
        let changed = changed.ok_or_else(|| never(NOT_SAID).dated())?;
        let (now, went) = s.serves().await.map_err(unread)?;
        let live = |v: &Version| v.since.as_deref().and_then(time);
        let own = |v: &&Version| v.deployment_id == *changed;
        let mine = went.iter().chain(&now).find(own).and_then(live);
        // It may have been live between two looks only.
        let after = went.iter().filter_map(|v| Some((live(v)?, v)));
        let after = after.filter(|(at, v)| !own(v) && mine.is_some_and(|mine| *at > mine));
        let name = |v: &Version| format!("#{} took its place", v.number);
        match (after.min_by_key(|(at, _)| *at), now) {
            (Some((at, first)), _) => return Ok(Some((name(first), at))),
            (None, Some(now)) if own(&&now) => (),
            (None, Some(now)) => return Ok(Some((name(&now), looked))),
            (None, None) => return Ok(Some(("nothing served there any more".into(), looked))),
        }
        // The newest value the agent gave each variable.
        let set =
            l.acts.iter().rev().filter(|a| {
                a.action == Act::Set && a.outcome == ActOutcome::Done && a.value.is_some()
            });
        let mut set: Vec<&Acted> = set.collect();
        let mut known = HashSet::new();
        set.retain(|a| known.insert(&a.target));
        if set.is_empty() {
            return Ok(None);
        }
        let now = s.values().await.map_err(unread)?;
        let none = (None, None);
        // iii cloud says when it was last written, not whether that was the first time since the change.
        let since = time(&v.since).map(|at| at + settle(s));
        let again = |(value, at): &(Option<String>, Option<String>), a: &Acted| {
            let how = match (*value == a.value, at.as_deref().and_then(time) > since) {
                (false, _) => "changed",
                (true, true) => "saved",
                (true, false) => return None,
            };
            Some(format!("{} was {how} again", a.target))
        };
        let mut set = set.into_iter();
        let again = set.find_map(|a| again(now.get(&a.target).unwrap_or(&none), a));
        Ok(again.map(|what| (what, looked)))
    };
    match read().await {
        Ok(replaced) => (Ok(()), replaced),
        Err(missing) => (Err(missing), None),
    }
}

/// A value and a restart bring no version: the one that serves then is what is looked at.
async fn keep_served(ctx: &Ctx, h: &Handoff, v: &Verify, since: DateTime<Utc>) {
    if ctx.cloud_time() - since > near(&Cloud { ctx, h }) {
        return;
    }
    let Ok(serving) = crate::power::serves(ctx, &h.team_id, &h.environment_id).await else {
        return;
    };
    ctx.store.update(|s| {
        if let Some(h) = s.handoffs.iter_mut().find(|x| x.id == h.id)
            && h.live.verify.as_ref() == Some(v)
        {
            h.live.served = serving.version.map(|v| v.deployment_id);
        }
    });
}

/// Change what is being looked for, unless a later change started it again.
fn change(ctx: &Ctx, id: &str, of: &Verify, f: impl FnOnce(&mut Live)) -> bool {
    ctx.store.update(|s| {
        let l = s.handoffs.iter_mut().find(|x| x.id == id);
        let l = l.map(|x| x.live.as_mut());
        l.filter(|l| l.verify.as_ref() == Some(of)).map(f).is_some()
    })
}

enum Again {
    NotYet {
        went: bool,
    },
    Yes,
    /// It is not ready, and had the time for it.
    Never(String),
    Unread(String),
}

/// Whether what the agent restarted runs again. iii cloud only says that the restart is scheduled: what is ready right
/// after it is still the one from before.
async fn ready_again(ctx: &Ctx, h: &Handoff, r: &Restart, asked: DateTime<Utc>) -> Again {
    let base = format!("/teams/{}/environments/{}", h.team_id, h.environment_id);
    let after =
        |s: u64| ctx.cloud_time() >= asked + Duration::from_std(ctx.secs(s)).unwrap_or_default();
    let read = async {
        let health = moment::health(ctx, &base, (asked, ctx.cloud_time()), &[], &[]).await?;
        let engine = match r.target == ENGINE {
            true => Some(moment::engine(ctx, &base).await?),
            false => None,
        };
        Res::Ok((health, engine))
    };
    let (health, engine) = match read.await {
        Ok(read) => read,
        Err(e) if after(RESTART_GIVE_UP_SECONDS) => {
            return Again::Unread(not_read(&e));
        }
        Err(_) => return Again::NotYet { went: false },
    };
    let down: Vec<&str> = health
        .workers
        .iter()
        .filter(|w| r.is_of(Some(&w.group)) && (!w.ready || w.crashloop))
        .map(|w| w.worker.as_str())
        .collect();
    let (engine_ready, engine_went) = engine.map_or((true, false), |e| {
        (
            e.ready,
            !e.ready || e.restarted_at.is_some_and(|t| t >= asked),
        )
    });
    let ready = down.is_empty() && engine_ready;
    let went = r.went
        || !ready
        || engine_went
        || health.events.iter().any(|e| match r.target == ENGINE {
            true => e.kind == "engine_restart",
            false => is_restart(e) && r.is_of(e.group.as_deref()),
        });
    match ready {
        true if went || after(RESTART_SECONDS) => Again::Yes,
        false if after(RESTART_GIVE_UP_SECONDS) => {
            let of = match down.as_slice() {
                [] => were(&["The engine"]),
                down => were(down),
            };
            let when = restarted_for(ctx.cloud_time() - asked);
            Again::Never(format!("{of} not ready {when}."))
        }
        _ => Again::NotYet { went },
    }
}

/// Keep what a look found, and tell it. What came back in the first watch goes to the agent, which waits for it. Later,
/// only to the person: nobody may be there by then, and no agent starts by itself.
async fn keep(ctx: &Arc<Ctx>, h: &Handoff, of: &Verify, after: After, clock: Option<Clock>) {
    // One that ended long after its time is told as a later look: nobody waits for it any more.
    let over = time(&of.until).map(|until| until + Cloud { ctx, h }.secs(NEWS_SECONDS));
    let state = after.verify.state;
    let waits = of.state == VerifyState::Verifying && over.is_some_and(|at| ctx.cloud_time() < at);
    let what = format!(
        "{} {}{}",
        after.why,
        after.verify.note.as_deref().unwrap_or_default(),
        after.beside
    );
    // A later change is looked at from its own start.
    let kept = change(ctx, &h.id, of, |l| {
        l.verify = Some(after.verify);
        l.clock = clock.unwrap_or_else(|| l.clock.clone());
    });
    if !kept || state == VerifyState::Verifying {
        return;
    }
    if state == VerifyState::CameBack {
        // It goes on, with what it could do, as far as its count goes: also one that was done.
        ctx.store.update(|s| {
            if let Some(x) = s.handoffs.iter_mut().find(|x| x.id == h.id)
                && waits
                && x.agent.state != AgentPhase::Stopped
                && !x.live.withdrawn
            {
                crate::power::again(x);
            }
        });
        news(ctx, h, of, waits.then_some(what)).await;
    }
    crate::history::tell(ctx, &h.id);
}

/// The problem is back: the hand-off gets what iii cloud says of it now, and its agent hears that it is there (`what`).
/// What the log said is in the brief, marked as others' words, never in the message.
async fn news(ctx: &Arc<Ctx>, h: &Handoff, v: &Verify, what: Option<String>) {
    let going = |h: &Handoff| h.agent.state != AgentPhase::Stopped && !h.live.withdrawn;
    if let (Some(m), Ok(place)) = (
        &h.live.moment,
        crate::home::of(ctx, Some(&h.environment_id)).await,
    ) {
        let again = Moment {
            from: v.since.clone(),
            to: stamp(ctx.cloud_time()),
            deployment_id: None,
            ..m.clone()
        };
        let secrets = crate::handoff::env_values(ctx);
        let look = crate::pipe::Look::by_itself();
        let evidence = moment::gather(ctx, &place, &again, &secrets, look).await;
        // One that says nothing is no news: what was known stays.
        if !Sign::of(&again, &evidence, None).nothing() {
            ctx.store.update(|s| {
                if let Some(x) = s.handoffs.iter_mut().find(|x| x.id == h.id) {
                    x.live.showed_again(evidence);
                }
            });
        }
    }
    let Some(what) = what else { return };
    // The person may have stopped it while that was read.
    let now = ctx
        .store
        .read(|s| s.handoffs.iter().find(|x| x.id == h.id).cloned());
    let Some(h) = now.filter(going) else { return };
    let Some(session) = h.live.chat.as_deref().or(h.agent.session_id.as_deref()) else {
        return;
    };
    if crate::live::halted(ctx, &h, session).await {
        return;
    }
    let id8 = &h.id[..8.min(h.id.len())];
    crate::handoff::deliver(
        ctx,
        session,
        &format!(
            "{} · news\niii-cloud news: {what} Read `iii-cloud::handoff::brief {id8}` again: its evidence is from after your change went live.",
            h.marker
        ),
        &format!("{}-back-{}", h.id, new_id()),
        &h.workspace_path,
        h.agent.intent,
    )
    .await;
}

impl Look<'_> {
    /// What the first watch reads once beside the log: when no request failed with the problem, the queues that did.
    async fn beside<S: Source>(&mut self, s: &S, to: DateTime<Utc>) {
        let sign = self.sign;
        if let (Some(span), false) = (sign.span, sign.requests || !sign.restarted.is_empty())
            && let Ok(Some(all)) = s.flows().await
        {
            let (workers, from) = (sign.workers(self.m), self.since);
            let own = all
                .into_iter()
                .filter(|f| f.failed_with(&workers, span, from));
            self.queues = own.map(|f| f.since(from, to)).collect();
        }
    }

    /// A later look goes on from `before`.
    async fn go_on<S: Source>(&mut self, s: &S, before: &Seen, to: DateTime<Utc>) {
        if let Some(queue) = &before.queue
            && let Ok(Some(all)) = s.flows().await
        {
            let same = all.into_iter().filter(|f| f.name == queue.name);
            self.queues = same.map(|f| f.since(self.from, to)).collect();
        }
    }
}

/// The reading of the log for one look.
struct Reading<'a, S> {
    s: &'a S,
    m: &'a Moment,
    sign: &'a Sign,
    clock: &'a Clock,
    /// What this look reads of it, where the time that is looked at begins, and when something took its place.
    window: Span,
    from: DateTime<Utc>,
    end: Option<DateTime<Utc>>,
}

impl<S: Source> Reading<'_, S> {
    async fn read(&self, window: Span, level: Option<LogLevel>, crashes: Crashed) -> Fact<Log> {
        let asked = SaidRequest {
            level,
            ..asked(self.m, self.sign, window)
        };
        self.s.said(asked, crashes).await.map_err(unread)
    }

    /// What of the log tells soon that it is back.
    async fn glance(&self, p: &mut Look<'_>) {
        let level = (!self.sign.quiet).then_some(LogLevel::Warn);
        if let Ok(told) = self.read(self.window, level, Crashed::Kept).await {
            p.said = times(&again(self.sign, &told), all_read(self.sign.quiet, &told));
        }
    }

    /// The time since the last look: iii cloud is asked for the problem's own words, or for all of it when those say
    /// too little.
    async fn more(&self, p: &mut Look<'_>, l: &Live) {
        match self.alone(None).await {
            Ok(Some(found)) => p.said = Some(found),
            Ok(None) => p.silent = self.right().await.map(|()| false),
            Err(_) => self.all(p, l, false).await,
        }
    }

    /// All of the log, up to now and of any level. `first`: and what is new in it.
    async fn all(&self, p: &mut Look<'_>, l: &Live, first: bool) {
        // No crash from memory: those of the last minutes may not have been looked for, and a line may come later than
        // the time it says.
        let told = match self.read(self.window, None, Crashed::Anew).await {
            Ok(told) => told,
            Err(missing) => return p.silent = Err(missing),
        };
        p.said = times(&again(self.sign, &told), all_read(true, &told));
        if p.said.is_none() {
            match self.alone(Some(&told)).await {
                Ok(found) => p.said = found,
                Err(missing) => return p.silent = Err(missing),
            }
        }
        if p.said.is_some() {
            return;
        }
        p.silent = self
            .right()
            .await
            .map(|()| unread_part(true, &told).is_none());
        if !first {
            return;
        }
        // The errors by themselves, whoever says them.
        let errors = async |window, crashes| {
            let asked = SaidRequest {
                worker: None,
                level: Some(LogLevel::Error),
                ..asked(self.m, self.sign, window)
            };
            self.s.said(asked, crashes).await
        };
        let now = errors(self.window, Crashed::Kept).await;
        // What was said before its first change is known: what that one brought is not.
        let changed = l.changed_at.as_deref().and_then(time);
        let changed = changed.map_or(self.from, |at| self.from.min(at + settle(self.s)));
        let before = (changed - Duration::hours(REACH_HOURS), changed);
        let known = l.showed.first().or(l.evidence.as_ref());
        if let (Ok(now), Some(known)) = (now, known) {
            let before = errors(before, Crashed::Anew).await.ok();
            p.new = new_error(self.sign, &now, before.as_ref(), known).map(|e| NewError {
                what: self.s.hide(&e.what),
                ..e
            });
        }
    }

    /// The sentences of the sign that may be in what was not read of the log (`told`; None: nothing was), each looked for
    /// by its own words: iii cloud finds those among all its lines. None: it isn't there.
    async fn alone(&self, told: Option<&Log>) -> Fact<Option<Times>> {
        let sign = self.sign;
        if sign.unseen {
            return Err(never(
                "The line that was pointed at was not in the log that was read when this started, so it could not be looked for. Look at it yourself.",
            )
            .dated());
        }
        let read = |all| told.is_some_and(|told| unread_part(all, told).is_none());
        // Looking for the crashes finds it too.
        let found = |s: &Sought| read(true) || s.crash && read(false);
        let open = |s: &Sought| told.is_some_and(|told| s.is_open(told));
        let all = sign.sought.iter();
        let doubts: Vec<&Sought> = all.filter(|s| !found(s) || open(s)).collect();
        if doubts.len() > ALONE_MAX {
            return Err(never(TOO_LONG));
        }
        for s in doubts {
            let (Some(_), Some(last)) = (&s.piece, s.last) else {
                return Err(never(NOT_ALONE));
            };
            let read = async |from, to| {
                let told = words(self.s, self.m, sign, s, (from, to)).await;
                told.unwrap_or_else(|| Err(never(NOT_ALONE)))
            };
            // A search that doesn't find the line where it is known to be says nothing of where it is not.
            let around = Duration::seconds(1);
            let then = read(last - around, last + around).await?;
            if !then.groups.iter().any(|g| s.is_like(g)) {
                let again = unread_part(true, &then).filter(|m| m.later);
                return Err(again.unwrap_or_else(|| never(NOT_ALONE)));
            }
            let own = read(self.window.0, self.window.1).await?;
            if let Some(times) = times(&again(sign, &own), all_read(true, &own)) {
                return Ok(Some(times));
            }
            blurred(sign, &own)?;
            // What caused it may be on a line without those words.
            if own.groups.iter().any(|g| s.is_like(g)) {
                // It may be told, once all the crashes were looked for.
                let later = told.is_some_and(|told| told.crashes_again);
                return Err(Missing {
                    later,
                    ..never(SAME_LINE)
                });
            }
            if let Some(missing) = unread_part(true, &own) {
                return Err(missing);
            }
        }
        told.map_or(Ok(()), |told| blurred(sign, told))
            .map(|()| None)
    }

    /// Whether what was said since the change has a time from since then, and is there.
    async fn right(&self) -> Fact<()> {
        let (settle, near, late) = (settle(self.s), near(self.s), self.clock.late());
        let ahead = match self.end {
            // What it said then may have a time from after that.
            Some(_) => late < Some(-settle / 6),
            None => {
                let ahead = self.s.now() + settle;
                let line = self.s.newest(ahead, self.m.worker.as_deref()).await;
                line.map_err(unread)?.is_some()
            }
        };
        if ahead {
            return Err(never(
                "the log's clock was ahead, so what was said since the change could not be told from what was said before. Look at it yourself.",
            ));
        }
        // What a clock that is behind writes after the change has a time from before it.
        let counted = self.clock.before.as_ref();
        if let Some((before, _)) = counted.filter(|_| self.window.0 == self.from) {
            let earlier = (self.from - Duration::hours(REACH_HOURS), self.from);
            let count = times_said(self.s, self.m, self.sign, earlier).await;
            let (count, _) =
                count.ok_or_else(|| later("the log from before the change could not be read."))?;
            if count > *before {
                return Err(never(
                    "the log had the problem again, with a time from before the change: what wrote it had a clock that was behind, or those lines came late. Look at it yourself.",
                ));
            }
        }
        match late.filter(|late| *late <= Duration::hours(REACH_HOURS)) {
            None => Err(later(
                "the log had nothing that was written since, not even that it started. Look at it yourself.",
            )),
            Some(late) if late <= near || self.clock.before.is_some() => Ok(()),
            Some(_) => Err(never(
                "the log's clock may have been behind, so what was said since the change could not be told from what was said before. Look at it yourself.",
            )),
        }
    }
}

/// An error that is new since the first change, or said ten times as often: the commonest, whoever says it. `before`: the
/// log of two hours before that change; `known`: what the hand-off started with.
fn new_error(sign: &Sign, told: &Log, before: Option<&Log>, known: &Evidence) -> Option<NewError> {
    let least = |g: &SaidGroup| -> Option<u64> {
        let same = |worker: &Option<String>, say: &str| {
            *worker == g.worker && moment::same_words(say, &g.say)
        };
        let said = known.written_by_others.said.iter();
        let said = said
            .filter(|s| s.id == g.id || same(&s.worker, &s.say))
            .map(|s| s.count)
            .max();
        let groups = before.into_iter().flat_map(|b| &b.groups);
        let read: u64 = groups
            .filter(|x| same(&x.worker, &x.say))
            .map(|x| x.count)
            .sum();
        let all = before.is_some_and(|b| unread_part(false, b).is_none());
        Some(said.unwrap_or(0).max(read)).filter(|n| *n > 0 || all)
    };
    let errors = told.groups.iter().filter(|g| g.level >= LogLevel::Error);
    let errors = errors.filter(|g| !sign.said.iter().any(|w| w.are(g)));
    let new: Vec<_> = errors
        .map(|g| (g, least(g)))
        .filter(|(g, before)| before.is_none_or(|n| g.count >= n * 10))
        .filter(|(g, before)| *before == Some(0) || g.count >= 10)
        .collect();
    let (g, before) = new
        .iter()
        .max_by_key(|(g, before)| (*before == Some(0), g.count))?;
    Some(NewError {
        who: g.worker.clone().unwrap_or_else(|| "iii".into()),
        what: g.sample.text.clone(),
        now: g.count,
        before: *before,
        others: new.len() - 1,
    })
}

/// The sentences of `told` that say the sign.
fn again<'a>(sign: &Sign, told: &'a Log) -> Vec<&'a SaidGroup> {
    let is = |g: &&SaidGroup| sign.said.iter().any(|w| w.are(g));
    told.groups.iter().filter(is).collect()
}

/// Every line was read; or, without `all`, those that iii cloud marks as a warning or an error and the crashes.
fn all_read(all: bool, told: &Log) -> bool {
    told.whole.problems && (told.whole.others || !all)
}

/// Something is not told that may be it. The gravest are told first: what was left out may be as grave as the last one
/// that is there.
fn left_out(all: bool, told: &Log) -> bool {
    told.rest.is_some() && (all || told.groups.last().is_none_or(|g| g.level >= LogLevel::Warn))
}

/// Why what `told` doesn't have may have been said all the same.
fn unread_part(all: bool, told: &Log) -> Option<Missing> {
    if all_read(all, told) && !left_out(all, told) {
        return (!all && !told.crashes).then(|| Missing {
            later: told.crashes_again,
            ..never(TOO_LONG)
        });
    }
    Some(match told.capped.as_ref().map(|c| (c.reason, &c.message)) {
        Some((CapReason::Failed, why)) => {
            later(format!("the log could not be read to the end: {why}"))
        }
        Some((CapReason::Time, _)) => later(TOO_LONG),
        Some((CapReason::Lines, _)) | None => never(TOO_LONG),
    })
}

const GONE: &str =
    "it was too late to look: iii cloud had kept the log for 7 days. Look at it yourself.";
const TOO_LONG: &str = "the log was too long to read all of it. Look at it yourself.";

/// None of `told` is a line of the sign but for a part that is hidden.
fn blurred(sign: &Sign, told: &Log) -> Fact<()> {
    let may_be = |g: &SaidGroup| sign.sought.iter().any(|s| s.may_be(g));
    match told.groups.iter().any(may_be) {
        true => Err(never(BLURRED)),
        false => Ok(()),
    }
}

const BLURRED: &str = "the log had the same line again but for a part that was hidden, so it may have been the same problem. Look at it yourself.";
const TOO_MANY: &str =
    "more had happened there than iii cloud listed, so whether it restarted could not be told.";
const SAME_LINE: &str = "the log had the same line again, and was too long to tell whether for the same cause. Look at it yourself.";
const NOT_ALONE: &str = "the log was too long to read all of it, and this line could not be looked for by itself. Look at it yourself.";

/// What is kept from look to look: whether the log's clock is right, and how late its lines come, which can't be asked, only
/// watched; what iii cloud counted; and how it was before the change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Clock {
    /// Of what is looked for now: a later change starts again.
    since: String,
    /// The least time there was between a look and the newest line, in ms: of the app, and of what iii itself wrote.
    app_ms: Option<i64>,
    own_ms: Option<i64>,
    /// How often the problem was said before the change, and when that was counted: once all that was said until then had
    /// come. More of them later were said after that, whatever time they say. None: the worker was away.
    before: Option<(u64, String)>,
    /// For how long the problem had not been there when it was changed. That is looked at for two hours at most. None: not
    /// known.
    gap_ms: Option<i64>,
    /// How often the workers of a problem that is a restart had restarted when the first look found that they didn't since the
    /// change.
    restarts: Option<u64>,
    tally: Tally,
    /// How many requests failed before the version that had the problem, once that was read.
    calm: Option<RequestsBefore>,
    calm_read: bool,
}

impl Clock {
    /// What there is of the log now: how old its newest line is, or that it has none since the change. None: not read.
    async fn hear<S: Source>(
        &mut self,
        s: &S,
        m: &Moment,
        sign: &Sign,
        v: &Verify,
        since: DateTime<Utc>,
    ) -> Option<Option<Duration>> {
        let (now, from, near) = (s.now(), since + settle(s), near(s));
        if self.since != v.since {
            let since = v.since.clone();
            *self = Self {
                since,
                ..Self::default()
            };
        }
        let age = |t: DateTime<Utc>| (now - t).num_milliseconds();
        let newest = s.newest(from, m.worker.as_deref()).await.ok();
        let app = newest.flatten().map(age);
        self.app_ms = self.app_ms.into_iter().chain(app).min();
        if self.late().is_none_or(|late| late > near) {
            // The newest line since the change, whoever wrote it; else the newest of its deployment.
            let asked = v.restart.as_ref().and_then(|r| time(&r.asked_at));
            let mut own = s.newest(asked.unwrap_or(since), None).await.ok().flatten();
            if let (None, Some(id)) = (own, &v.deployment_id) {
                own = s.started(id).await.ok().flatten();
            }
            self.own_ms = self.own_ms.into_iter().chain(own.map(age)).min();
        }
        let come = self.late().map(|late| from + late.max(settle(s)));
        if self.before.is_none() && come.is_some_and(|come| come <= now && now <= come + near) {
            let long = (from - Duration::hours(REACH_HOURS), from);
            let count = times_said(s, m, sign, long).await;
            self.before = count.map(|(n, _)| (n, stamp(now)));
        }
        newest.map(|n| n.map(|t| now - t))
    }

    /// How often what the problem is about restarted since `looked`, and when first. iii cloud lists its newest events only:
    /// when those are all from after that, how often its workers restarted tells it.
    fn restarted(
        &mut self,
        sign: &Sign,
        health: &Fact<Health>,
        looked: DateTime<Utc>,
        ended: bool,
    ) -> Fact<Option<Times>> {
        if sign.restarted.is_empty() {
            return Ok(None);
        }
        let health = health.as_ref().map_err(Missing::clone)?;
        let events = health.events.iter().filter(|e| sign.is_restart(e));
        let events: Vec<_> = events.collect();
        let is = |a: &Option<String>, b: &str| a.as_deref().is_none_or(|a| a == b);
        let of = |(group, worker): &(_, _), w: &moment::WorkerHealth| {
            is(group, &w.group) && is(worker, &w.worker)
        };
        let own = |w: &&moment::WorkerHealth| sign.restarted.iter().any(|x| of(x, w));
        let count: u64 = health.all.iter().filter(own).map(|w| w.restarts).sum();
        // One that isn't listed, as when all of it is down, says nothing of how often.
        let known = (sign.restarted.iter()).all(|x| health.all.iter().any(|w| of(x, w)));
        // Those of another version began again, and those after the first day are not told.
        let before = self.restarts.filter(|_| known && !ended);
        let more = before.and_then(|n| count.checked_sub(n));
        let first = events.iter().filter_map(|e| time(&e.at)).min();
        let over = health.listed_from > Some(looked);
        let there = events.len() as u64;
        // The first of a list that was cut is not the first of them. Another worker's are left out before its own.
        let may_be = |e: &HealthEvent| sign.restarted.iter().any(|(g, w)| may_be(e, g, w));
        let full = health.events.len() >= moment::EVENTS_MAX && health.events.iter().all(may_be);
        let cut = over || full || more > Some(there);
        let times = Times {
            count: more.unwrap_or(0).max(there),
            least: cut && more.is_none(),
            first: first.filter(|_| !cut),
        };
        match (events.is_empty(), over, more) {
            (false, _, _) | (_, true, Some(1..)) => Ok(Some(times)),
            (_, true, None) => Err(later(TOO_MANY)),
            _ => {
                if known && health.checked_at >= Some(looked) {
                    self.restarts.get_or_insert(count);
                }
                Ok(None)
            }
        }
    }

    /// What iii cloud counted since the change, beside what it had before the version with the problem.
    async fn counts<S: Source>(
        &mut self,
        s: &S,
        p: &mut Look<'_>,
        (from, end): (DateTime<Utc>, Option<DateTime<Utc>>),
    ) {
        let (now, every) = (s.now(), s.secs(COUNTS_MINUTES as u64 * 60));
        let start = self.tally.until().unwrap_or(from - every);
        let counted = match s.counted((start, now)).await {
            Ok(counted) => counted,
            Err(e) => return p.counts = Err(unread(e)),
        };
        self.tally.begins(counted.as_of, from, every);
        let near = near(s);
        let (live, since) = (p.sign.live, p.since);
        let times = Counting {
            now,
            since,
            from,
            end,
            every,
            near,
        };
        let mut counts = Counts::of(&counted, &self.tally, times);
        if let (Some(live), Some(_), false) = (live, counts.since, self.calm_read)
            // iii cloud may tell it in parts of two hours.
            && let Ok(then) = s.counted((live - Duration::hours(4) - every, live)).await
        {
            self.calm_read = true;
            let calm = crate::counts::before(&then, live, every);
            self.calm = calm.map(|(failed, counted)| RequestsBefore { counted, failed });
        }
        counts.before = self.calm.map(|b| (b.failed, b.counted));
        counts.asked = self.calm_read || live.is_none();
        p.counts = Ok(counts);
    }

    /// From when on nothing that was said is missed.
    fn counts_from(&self) -> Option<DateTime<Utc>> {
        time(&self.before.as_ref()?.1)
    }

    /// How late a line comes at most, for all that was seen.
    fn late(&self) -> Option<Duration> {
        self.app_ms.or(self.own_ms).map(Duration::milliseconds)
    }
}

/// For how long the problem had not been there when it was changed, in ms. None: not known.
async fn gap<S: Source>(s: &S, m: &Moment, sign: &Sign, since: DateTime<Utc>) -> Option<i64> {
    let earlier = (since - Duration::hours(REACH_HOURS), since);
    let (_, mut last) = times_said(s, m, sign, earlier).await?;
    if sign.requests_alone() {
        let then = s.counted(earlier).await.ok()?;
        let failed = then.parts.iter().filter(|x| x.errors > 0);
        last = failed.map(|x| since.min(x.at + then.step)).max();
    }
    if !sign.restarted.is_empty() {
        let health = s.health(earlier, &sign.workers(m)).await.ok()?;
        let own = health.events.iter().filter(|e| sign.is_restart(e));
        last = last.max(own.filter_map(|e| time(&e.at)).max());
        if last.is_none() && health.listed_from > Some(earlier.0) {
            return None;
        }
    }
    Some(sign.stopped(since, last).num_milliseconds())
}

fn settle<S: Source>(s: &S) -> Duration {
    s.secs(SETTLE_SECONDS)
}

/// A look comes this long after a line at most, and the log is late by that much.
fn near<S: Source>(s: &S) -> Duration {
    s.secs(EVERY_SECONDS + SETTLE_SECONDS)
}

/// The log of `window`, where the sign may be.
fn asked(m: &Moment, sign: &Sign, window: Span) -> SaidRequest {
    SaidRequest {
        from: stamp(window.0),
        to: stamp(window.1),
        worker: m.worker.clone(),
        level: (!sign.quiet).then_some(LogLevel::Warn),
        ..Default::default()
    }
}

/// The lines of `window` that have the words of `sought`: iii cloud finds those among all its lines. None: it has no
/// words that are always there.
async fn words<S: Source>(
    s: &S,
    m: &Moment,
    sign: &Sign,
    of: &Sought,
    window: Span,
) -> Option<Fact<Log>> {
    let asked = SaidRequest {
        worker: of.worker.clone(),
        search: Some(of.piece.clone()?),
        level: None,
        ..asked(m, sign, window)
    };
    Some(s.said(asked, Crashed::Kept).await.map_err(unread))
}

/// How often the lines of the sign are in `window`, whatever caused them, and when last. None: not all that could be one was
/// read.
async fn times_said<S: Source>(
    s: &S,
    m: &Moment,
    sign: &Sign,
    window: Span,
) -> Option<(u64, Option<DateTime<Utc>>)> {
    let (mut all, mut last) = (0, None);
    for of in &sign.sought {
        let own = words(s, m, sign, of, window).await?.ok()?;
        all_read(true, &own).then_some(())?;
        for g in own.groups.iter().filter(|g| of.is_like(g)) {
            all += g.count;
            last = last.max(time(&g.last));
        }
    }
    Some((all, last))
}

/// From when to when.
type Span = (DateTime<Utc>, DateTime<Utc>);

/// How often it was said, and when first. None: it was not found.
fn times(said: &[&SaidGroup], whole: bool) -> Option<Times> {
    let count = said.iter().map(|g| g.count).sum::<u64>();
    (count > 0).then(|| Times {
        count,
        least: !whole,
        first: said.iter().filter_map(|g| time(&g.first)).min(),
    })
}

/// Why nothing is known when a read failed.
pub(crate) fn not_read(e: &CloudError) -> String {
    match e.code.as_str() {
        "LOGS_BUSY" => {
            "the log could not be read: other logs were being read on this computer all that time."
                .into()
        }
        _ => format!("iii cloud could not be read: {}", e.message),
    }
}

#[cfg(test)]
#[path = "verify_times.rs"]
mod times;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moment::same_words;
    use crate::moment::{HealthEvent, MomentLine, MomentRequest, Said, TrafficPoint, TrafficSeen};

    fn t(minute: u32) -> String {
        format!("2026-12-01T10:{minute:02}:00.000Z")
    }
    fn moment() -> Moment {
        Moment {
            from: t(10),
            to: t(40),
            deployment_id: None,
            group: None,
            worker: None,
            line: None,
            request: None,
        }
    }
    fn said(line: &str, level: LogLevel, minute: u32, state: SaidState) -> Said {
        Said {
            id: format!("of {line}"),
            say: sentence_of(line),
            sample: line.into(),
            worker: Some("orders".into()),
            level,
            raised: false,
            count: 1,
            first: t(minute),
            last: t(minute),
            quiet_s: None,
            state,
        }
    }
    fn known(line: &str) -> Words {
        Words::of(&said(line, LogLevel::Error, 0, SaidState::New))
    }
    fn evidence(all: Vec<Said>) -> Evidence {
        Evidence {
            serving: Some(Version {
                deployment_id: "d".into(),
                number: 42,
                commit: "abc1234".into(),
                kind: "push".into(),
                since: Some(t(2)),
            }),
            written_by_others: ByOthers {
                said: all,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn sign(m: &Moment, e: &Evidence) -> Sign {
        let l = Live {
            moment: Some(m.clone()),
            evidence: Some(e.clone()),
            ..Default::default()
        };
        Sign::all(&l).unwrap()
    }

    /// It stays what it was at first, and each time it came back adds to it.
    #[test]
    fn what_showed_it_first_stays() {
        let mut first = evidence(vec![said("no label", LogLevel::Error, 27, SaidState::New)]);
        first.events = vec![HealthEvent {
            at: t(9),
            kind: "restart".into(),
            group: None,
            worker: None,
        }];
        // After the change of 10:30 something else was said, 3 minutes later and every 4 minutes.
        let mut then = evidence(vec![said("no ink", LogLevel::Error, 33, SaidState::New)]);
        then.from = t(30);
        then.written_by_others.said[0].quiet_s = Some(240);
        let mut l = Live {
            moment: Some(moment()),
            showed: vec![kept(&first)],
            ..Default::default()
        };
        let one = Sign::all(&l).unwrap();
        l.showed_again(then);
        let both = Sign::all(&l).unwrap();
        assert_eq!(both.said, [known("no label"), known("no ink")]);
        assert_eq!((both.sought.len(), both.restarted.len()), (2, 1));
        assert_eq!(
            (one.took, both.took),
            (Some(Duration::minutes(25)), one.took)
        );
        assert_eq!((one.every, both.every), (None, Some(Duration::minutes(4))));
        // A question about another moment changes what the agent reads, and not what is looked for.
        l.evidence = Some(evidence(vec![]));
        assert_eq!(Sign::all(&l).unwrap(), both);
        // The first stays, and the newest.
        for minute in 34..44 {
            l.showed_again(evidence(vec![said(
                &format!("in the {minute}"),
                LogLevel::Error,
                minute,
                SaidState::New,
            )]));
        }
        let said = |e: &Evidence| e.written_by_others.said[0].sample.clone();
        let all: Vec<_> = l.showed.iter().map(said).collect();
        assert_eq!(
            (all.len(), all[0].as_str(), all[4].as_str()),
            (SHOWED_MAX, "no label", "in the 43")
        );
    }

    #[test]
    fn the_line_the_person_pointed_at_is_the_sign() {
        let mut m = moment();
        m.line = Some(MomentLine {
            at: t(20),
            text: "no connection after 31 s".into(),
        });
        let e = evidence(vec![
            said(
                "no connection after 30 s",
                LogLevel::Error,
                12,
                SaidState::New,
            ),
            said("another", LogLevel::Error, 11, SaidState::New),
        ]);
        let s = sign(&m, &e);
        assert_eq!(s.said[0], known("no connection after 30 s"));
        // And its words by themselves: they may be said as something graver now.
        assert_eq!(s.said.len(), 2);
        assert!(matches!(&s.said[1], Words::Line(None, w) if w.contains("no connection")));
        // It first showed 10 minutes after the version went live, not when the person tapped it.
        assert_eq!(s.minutes(), 10);
    }

    #[test]
    fn without_a_line_what_this_version_brought() {
        let mut e = evidence(vec![
            said("old noise", LogLevel::Error, 11, SaidState::Same),
            said("no connection", LogLevel::Error, 15, SaidState::New),
            said("slow", LogLevel::Warn, 11, SaidState::New),
        ]);
        let s = sign(&moment(), &e);
        assert_eq!(s.said, [known("no connection")]);
        assert!(!s.quiet && !s.unseen);
        assert_eq!(s.minutes(), 15);
        // Only noise: that, rather than nothing.
        e.written_by_others.said.remove(1);
        assert_eq!(sign(&moment(), &e).said, [known("old noise")]);
        // Not known when it went live: the longest.
        e.serving = None;
        assert_eq!(sign(&moment(), &e).minutes(), 30);
        assert!(sign(&moment(), &Evidence::default()).nothing());
    }

    /// What iii cloud lists says how often it restarted since the change, and from when on. Its list ends somewhere, and
    /// has no worker while all of it is down.
    #[test]
    fn how_often_it_restarted_is_told_as_far_as_it_is_listed() {
        let at = |minute: u32| time(&t(minute)).unwrap();
        let event = |minute: u32, worker: &str| HealthEvent {
            at: t(minute),
            kind: "restart".into(),
            group: Some("web".into()),
            worker: Some(worker.into()),
        };
        let sign = Sign {
            restarted: vec![(Some("web".into()), Some("orders".into()))],
            ..Sign::default()
        };
        let health = |restarts, events| Health {
            checked_at: Some(at(10)),
            all: vec![moment::WorkerHealth {
                group: "web".into(),
                worker: "orders".into(),
                ready: true,
                restarts,
                crashloop: false,
            }],
            events,
            ..Health::default()
        };
        let calm = Health {
            all: vec![],
            ..health(0, vec![])
        };
        let told = |looks: Vec<Health>| {
            let mut clock = Clock::default();
            let looks = looks.into_iter().map(Ok);
            let all = looks.map(|h| clock.restarted(&sign, &h, at(5), false));
            all.last().unwrap()
        };
        let times = |count, least, first: Option<u32>| {
            let first = first.map(at);
            Ok(Some(Times {
                count,
                least,
                first,
            }))
        };
        let one = || vec![event(8, "orders")];
        assert_eq!(
            told(vec![health(3, vec![]), health(4, one())]),
            times(1, false, Some(8))
        );
        // More than are listed: the first isn't.
        assert_eq!(
            told(vec![health(3, vec![]), health(9, one())]),
            times(6, false, None)
        );
        // Nobody knows how often it had before, or iii cloud's list is full of it.
        assert_eq!(told(vec![calm, health(9, one())]), times(1, false, Some(8)));
        let many = || (0..30).map(|n| event(6 + n, "orders")).collect();
        assert_eq!(told(vec![health(40, many())]), times(30, true, None));
        // One of another worker is there: none of its own was left out.
        let beside = || {
            let mut all: Vec<_> = many();
            all[0].worker = Some("mail".into());
            all
        };
        assert_eq!(told(vec![health(40, beside())]), times(29, false, Some(7)));
    }

    #[test]
    fn restarts_of_what_the_moment_names() {
        let mut e = evidence(vec![]);
        // iii cloud tells of a crash twice when it is one of a crash loop.
        let crash = |minute: u32, kind: &str| HealthEvent {
            at: t(minute),
            kind: kind.into(),
            group: Some("jobs".into()),
            worker: Some("mail".into()),
        };
        e.events = [(3, "restart"), (8, "restart"), (8, "crashloop")]
            .map(|(minute, kind)| crash(minute, kind))
            .into();
        let mut m = moment();
        m.worker = Some("orders".into());
        assert!(sign(&m, &e).nothing());
        m.worker = Some("mail".into());
        let s = sign(&m, &e);
        assert_eq!(s.restarted, [(Some("jobs".into()), Some("mail".into()))]);
        assert_eq!(s.every, Some(Duration::minutes(5)));
        // Never less than five.
        assert_eq!(s.minutes(), 5);
    }

    #[test]
    fn a_problem_is_one_of_requests_when_some_failed_while_it_was_said() {
        let bucket = |minute, errors| TrafficPoint {
            start: t(minute),
            requests: 100,
            errors,
        };
        let of = |minute, errors: [u64; 3]| {
            let mut e = evidence(vec![said(
                "no label",
                LogLevel::Error,
                minute,
                SaidState::New,
            )]);
            e.traffic = Some(TrafficSeen {
                requests: 300,
                errors: errors.iter().sum(),
                buckets: vec![
                    bucket(10, errors[0]),
                    bucket(15, errors[1]),
                    bucket(20, errors[2]),
                ],
            });
            sign(&moment(), &e).requests
        };
        assert!(of(17, [0, 2, 0]));
        assert!(of(24, [0, 0, 1]), "the last one is as long as the others");
        // Those failed at another time: a schedule's problem, or a queue's.
        assert!(!of(17, [3, 0, 3]));
        assert!(!of(17, [0, 0, 0]));
        // Requests are all that showed it.
        let mut m = moment();
        assert!(!sign(&m, &Evidence::default()).requests);
        m.request = Some(MomentRequest {
            method: "GET".into(),
            path: "/orders".into(),
            status: 500,
            trace_id: None,
        });
        assert!(sign(&m, &Evidence::default()).requests);
    }

    #[test]
    fn who_said_it_is_who_has_to_be_heard() {
        let mut e = evidence(vec![
            said("no label", LogLevel::Error, 11, SaidState::New),
            said("no ink", LogLevel::Error, 12, SaidState::New),
            said("no letter", LogLevel::Error, 12, SaidState::New),
        ]);
        e.written_by_others.said[2].worker = Some("mail".into());
        let mut m = moment();
        let s = sign(&m, &e);
        assert_eq!(s.workers(&m), [Some("mail".into()), Some("orders".into())]);
        e.written_by_others.said[1].worker = None;
        assert_eq!(sign(&m, &e).workers(&m), [None], "anyone");
        m.worker = Some("orders".into());
        assert_eq!(s.workers(&m), [Some("orders".into())]);
    }

    #[test]
    fn a_failed_request_is_a_problem_of_requests() {
        let mut m = moment();
        m.request = Some(MomentRequest {
            method: "POST".into(),
            path: "/orders".into(),
            status: 500,
            trace_id: None,
        });
        let mut e = evidence(vec![]);
        e.traffic = Some(TrafficSeen {
            requests: 90,
            errors: 30,
            buckets: vec![TrafficPoint {
                start: t(5),
                requests: 90,
                errors: 30,
            }],
        });
        let s = sign(&m, &e);
        assert_eq!((s.failed, s.minutes()), (Some((30, 90)), 25));
    }

    #[test]
    fn a_line_is_what_the_evidence_says_it_is() {
        let mut m = moment();
        m.line = Some(MomentLine {
            at: t(20),
            text: "ready in 30 ms".into(),
        });
        let of = |level| {
            sign(
                &m,
                &evidence(vec![said("ready in 31 ms", level, 12, SaidState::Same)]),
            )
        };
        for (level, quiet) in [
            (LogLevel::Error, false),
            (LogLevel::Warn, false),
            (LogLevel::Info, true),
            (LogLevel::Debug, true),
        ] {
            let s = of(level);
            assert_eq!((s.quiet, s.unseen), (quiet, false), "{level:?}");
            assert_eq!(s.said[0], known("ready in 31 ms"));
        }
        // Not there: its words by themselves, whatever they were said as.
        let s = sign(&m, &evidence(vec![]));
        assert_eq!((s.quiet, s.unseen), (true, true));
        assert!(matches!(&s.said[..], [Words::First(None, a), Words::Line(None, b)] if a == b));
    }

    fn told(problems: bool, others: bool, last: LogLevel, left: bool) -> Log {
        let group = SaidGroup {
            id: "another".into(),
            say: "another".into(),
            holes: vec![],
            worker: None,
            source: "worker".into(),
            level: last,
            raised: false,
            open: false,
            count: 1,
            first: t(1),
            last: t(1),
            buckets: vec![None; 24],
            state: SaidState::Unknown,
            sample: crate::said::Sample {
                at: t(1),
                text: "another".into(),
                body: None,
                trace_id: None,
            },
            before: None,
        };
        Log {
            total: None,
            read: 1,
            whole: crate::said::Whole { problems, others },
            capped: None,
            compared: None,
            groups: vec![group],
            rest: left.then_some(crate::said::Rest {
                groups: 1,
                lines: 1,
            }),
            unhidden: None,
            newest: None,
            crashes: true,
            crashes_again: false,
            crashes_until: None,
        }
    }

    #[test]
    fn what_was_not_read_or_told_may_have_been_said() {
        use LogLevel::{Info, Warn};
        for (all, log, sure) in [
            (false, told(true, true, Warn, false), true),
            (false, told(true, false, Warn, false), true),
            (false, told(false, true, Warn, false), false),
            (true, told(true, true, Info, false), true),
            (true, told(true, false, Info, false), false),
            // Sentences were left out: after the last warning, or among them.
            (false, told(true, true, Info, true), true),
            (false, told(true, true, Warn, true), false),
            (true, told(true, true, Info, true), false),
        ] {
            assert_eq!(unread_part(all, &log).is_none(), sure, "{all} {log:?}");
        }
        // Crashes that say no level are errors too.
        let mut log = told(true, true, Warn, false);
        log.crashes = false;
        assert_eq!(unread_part(false, &log), Some(never(TOO_LONG)));
        log.crashes_again = true;
        assert_eq!(unread_part(false, &log), Some(later(TOO_LONG)));
        // Reading a log that is too long again finds the same. One that didn't come, or took too long, may come.
        for (reason, again) in [
            (CapReason::Lines, false),
            (CapReason::Time, true),
            (CapReason::Failed, true),
        ] {
            let mut log = told(false, true, Warn, false);
            log.capped = Some(crate::said::Capped {
                at: None,
                reason,
                message: "iii cloud didn't answer.".into(),
            });
            assert_eq!(unread_part(false, &log).unwrap().later, again, "{reason:?}");
        }
    }

    /// Whoever says it. The first change is what it is compared with: `before` is the log from before that.
    #[test]
    fn an_error_is_new_when_nothing_from_before_has_it() {
        let of = |worker: &str, level, count| {
            let mut log = told(true, true, level, false);
            log.groups[0].worker = Some(worker.into());
            log.groups[0].count = count;
            log
        };
        let error = |count| of("orders", LogLevel::Error, count);
        let none = Evidence::default();
        let nothing = Log {
            groups: vec![],
            ..error(1)
        };
        let new = |sign: &Sign, now: &Log, before: Option<&Log>, e: &Evidence| {
            new_error(sign, now, before, e).map(|e| (e.who, e.now, e.before))
        };
        let sign = Sign::default();
        let is = |who: &str, now, before| Some((who.to_string(), now, before));
        assert_eq!(
            new(&sign, &error(1), Some(&nothing), &none),
            is("orders", 1, Some(0))
        );
        let warned = of("orders", LogLevel::Warn, 1);
        assert_eq!(new(&sign, &warned, Some(&nothing), &none), None);
        // Said before, as a warning then; and by another worker.
        assert_eq!(new(&sign, &error(1), Some(&warned), &none), None);
        let mail = of("mail", LogLevel::Error, 1);
        assert_eq!(
            new(&sign, &error(1), Some(&mail), &none),
            is("orders", 1, Some(0))
        );
        // Ten times as often.
        assert_eq!(new(&sign, &error(29), Some(&error(3)), &none), None);
        assert_eq!(
            new(&sign, &error(30), Some(&error(3)), &none),
            is("orders", 30, Some(3))
        );
        // The hand-off started with it.
        let known = evidence(vec![said("another", LogLevel::Error, 11, SaidState::Same)]);
        assert_eq!(new(&sign, &error(1), Some(&nothing), &known), None);
        // The log from before could not be read, or not to the end: only one that is said a lot is told.
        assert_eq!(new(&sign, &error(9), None, &none), None);
        assert_eq!(new(&sign, &error(10), None, &none), is("orders", 10, None));
        let part = Log {
            whole: crate::said::Whole {
                problems: false,
                others: false,
            },
            ..nothing.clone()
        };
        assert_eq!(
            new(&sign, &error(10), Some(&part), &none),
            is("orders", 10, None)
        );
        // The problem itself is no new error.
        let own = sign_of_another();
        assert_eq!(new(&own, &error(30), Some(&nothing), &none), None);
    }

    fn sign_of_another() -> Sign {
        sign(
            &moment(),
            &evidence(vec![said("another", LogLevel::Error, 11, SaidState::New)]),
        )
    }

    /// A part that is hidden says nothing of what is there: the rest is what there is to go by.
    #[test]
    fn a_line_with_a_hidden_part_is_compared_by_the_rest() {
        let key = format!("no label for key={HIDDEN} of courier");
        let long = "a van ".repeat(100);
        for (head, line, may) in [
            (key.as_str(), "no label for key=abc of courier", true),
            (key.as_str(), "no label for key=abc of support", false),
            (key.as_str(), "no label for van=abc of courier", false),
            ("no label for key=abc of courier", key.as_str(), true),
            (HIDDEN, "no label", true),
            ("no label", "no labels", false),
            ("no label...", "no label for courier", false),
            (&format!("{long}and..."), &format!("{long}..."), true),
            (&format!("{long}and..."), &format!("the {long}..."), false),
        ] {
            assert_eq!(may_say(head, line), may, "{head} | {line}");
        }
        assert_eq!(
            piece_of(&key, &key).as_deref(),
            Some("no label for key="),
            "never the word that says that something is hidden"
        );
        let line = format!("up {HIDDEN}");
        assert_eq!(piece_of(&line, &line), None);
    }

    #[test]
    fn a_line_is_looked_for_with_words_that_are_always_there() {
        let long = "the van is late ".repeat(20);
        for (line, piece) in [
            (
                "order 57 has no label for ana@acme.test",
                Some("has no label for"),
            ),
            (
                r#"{"level":50,"time":1765000000000,"msg":"no label for order 57"}"#,
                Some("no label for order"),
            ),
            ("no ink; the van waits", Some("the van waits")),
            ("57 ok", None),
            ("não há", None),
            (&long, Some(long[..PIECE].trim_end())),
        ] {
            let found = piece_of(&sentence_of(line), line);
            assert_eq!(found.as_deref(), piece, "{line} {}", sentence_of(line));
            assert!(found.is_none_or(|p| line.contains(&p)));
        }
    }

    #[test]
    fn a_line_that_was_cut_is_known_by_its_beginning() {
        let long = format!("no connection {}", "of the pool ".repeat(100));
        let whole = sentence_of(&long);
        let kept = sentence_of(&crate::error::cut(&long, 1000));
        assert!(same_words(&kept, &whole));
        assert!(!same_words(&kept, "no connection of another kind"));
        assert!(same_words("done in {0}", "done in {0}"));
        assert!(!same_words("done", "done in {0}") && !same_words("", ""));
    }
}
