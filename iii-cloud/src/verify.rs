//! Is the problem gone? Once what the agent changed serves, the worker looks for the same problem, for as long as it
//! took to show the first time: `verifying`, then `held`, `came_back` or `not_known`. It begins at `not_known`: `held`
//! takes every proof of `proven`, and one that is missing, unread or late is the reason that is told. It only reads, so
//! a stop does not end it; a problem that came back is told to the agent only while its hand-off goes.

use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ctx::{Ctx, new_id};
use crate::error::{CloudError, Res};
use crate::fold::crash;
use crate::moment::{self, Evidence, Moment, stamp, time};
use crate::redact::HIDDEN;
use crate::said::{
    CapReason, Crashed, LogLevel, Said as Log, SaidGroup, SaidRequest, SaidState, said_apart,
    sentence_of,
};
use crate::seen::{
    COUNTS_MINUTES, Counts, Fact, MOST_MINUTES, Missing, Proofs, Queue, Times, Verdict, WORSE, are,
    later, names, never, new_error, unread, verdict, without_words,
};
use crate::types::*;

pub use crate::seen::{Doubt, DoubtKind, RequestsBefore, Seen, SeenLog, SeenQueue, SeenRequests};

/// Shorter says nothing.
const LEAST_MINUTES: i64 = 5;
/// iii cloud counts requests in steps of 5 minutes: less than three of them is not a count.
const REQUESTS_MINUTES: i64 = 15;
/// What the version before still says while it goes, and what the log is late by.
const SETTLE_SECONDS: u64 = 30;
const EVERY_SECONDS: u64 = 30;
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
/// A clock that is further behind than this is not looked for: nothing is known then.
const REACH_HOURS: i64 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Verify {
    pub state: VerifyState,
    /// When what the agent changed went live.
    pub since: String,
    /// The end of the first watch: it is as long as the problem took to show, from 5 to 30 minutes.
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
    /// that showed the problem: some still fail, and iii cloud doesn't say which.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<Seen>,
    /// What a person should weigh. There may be none, and two of one kind.
    #[serde(default)]
    pub doubts: Vec<Doubt>,
    /// It is looked at again then, for a day at most. The next look can still find it: `came_back`.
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
    /// The problem is there again, or what runs there is worse than before the change. `note` says which.
    CameBack,
    /// It could not be looked for. `note` says why.
    NotKnown,
}

/// Something the log said.
#[derive(Debug, PartialEq)]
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

impl Verify {
    /// As an agent reads it.
    pub fn for_agent(mut self) -> Self {
        self.note = self.note.map(without_words);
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
    pub restarts: usize,
    /// This many requests failed, of that many.
    pub failed: Option<(u64, u64)>,
}

impl Baseline {
    pub fn of(e: &Evidence) -> Self {
        Self {
            health: e.health.clone(),
            workers: e.workers.clone(),
            restarts: e.events.iter().filter(|x| is_restart(&x.kind)).count(),
            failed: e.traffic.as_ref().map(|t| (t.errors, t.requests)),
        }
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
#[derive(Debug, Default, PartialEq)]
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
    /// Something restarted: the worker or the group the moment names (None: any).
    pub restarted: Option<(Option<String>, Option<String>)>,
    /// It is one of requests: some failed while it was said.
    pub requests: bool,
    /// The times it is known to have been said at.
    pub at: Vec<DateTime<Utc>>,
    /// When it first showed.
    pub first: Option<DateTime<Utc>>,
    /// How long the version had served when it first showed, and all else that is looked for with it.
    pub took: Option<Duration>,
}

impl Sign {
    fn of(m: &Moment, e: &Evidence) -> Self {
        let live = e.serving.as_ref().and_then(|v| time(v.since.as_deref()?));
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
        let said = &e.written_by_others.said;
        if let Some(line) = &m.line {
            let say = sentence_of(&line.text);
            for s in said.iter().filter(|s| s.is_line(m, &say)) {
                out.said.push(Words::of(s));
                out.sought.push(Sought::of(s));
                at.push(times(s));
            }
            if out.said.is_empty() {
                out.said.push(Words::First(m.worker.clone(), say.clone()));
                (out.quiet, out.unseen) = (true, true);
                at.push(time(&line.at).into_iter().collect());
            }
            out.said.push(Words::Line(m.worker.clone(), say));
        } else if m.request.is_some() {
            let t = e.traffic.as_ref();
            out.failed = Some(t.map_or((0, 0), |t| (t.errors, t.requests)));
            showed.push(failing(e, live));
        } else {
            let errors = |new_only: bool| {
                said.iter()
                    .filter(|s| s.level == LogLevel::Error)
                    .filter(move |s| !new_only || s.state != SaidState::Same)
                    .take(SIGNS_MAX)
                    .collect::<Vec<_>>()
            };
            let mut loud = errors(true);
            if loud.is_empty() {
                loud = errors(false);
            }
            out.said = loud.iter().map(|s| Words::of(s)).collect();
            out.sought = loud.iter().map(|s| Sought::of(s)).collect();
            at.extend(loud.iter().map(|s| times(s)));
            let restarts: Vec<_> = e
                .events
                .iter()
                .filter(|x| is_restart(&x.kind) && names(x, &m.group, &m.worker))
                .collect();
            if !restarts.is_empty() {
                out.restarted = Some((m.group.clone(), m.worker.clone()));
                showed.push(restarts.iter().filter_map(|x| time(&x.at)).collect());
            }
            if let Some(t) = e.traffic.as_ref().filter(|t| t.errors > 0) {
                out.failed = Some((t.errors, t.requests));
                showed.push(failing(e, live));
            }
        }
        let tapped = m.line.as_ref().and_then(|l| time(&l.at));
        out.at = at.iter().flatten().copied().chain(tapped).collect();
        out.quiet |= out.sought.iter().any(|s| !s.marked);
        out.requests = m.request.is_some()
            || out.said.is_empty() && out.failed.is_some()
            || e.traffic
                .as_ref()
                .is_some_and(|t| failing_at(&t.buckets, &out.at));
        out.first = at.iter().chain(&showed).flatten().min().copied();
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
        out
    }

    fn nothing(&self) -> bool {
        self.said.is_empty() && self.failed.is_none() && self.restarted.is_none()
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
        let least = match self.said.is_empty() && self.restarted.is_none() {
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

fn is_restart(kind: &str) -> bool {
    matches!(kind, "restart" | "crashloop")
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
    let started = ctx.store.update(|s| {
        let h = s.handoffs.iter_mut().find(|h| h.id == id)?;
        if h.kind != HandoffKind::LiveFix {
            return None;
        }
        let evidence = h.live.evidence.as_ref()?;
        let sign = Sign::of(h.live.moment.as_ref()?, evidence);
        let minutes = ctx.secs(sign.minutes() as u64 * 60);
        let nothing = sign.nothing();
        h.live.served = None;
        h.live.verify = Some(Verify {
            state: match nothing {
                true => VerifyState::NotKnown,
                false => VerifyState::Verifying,
            },
            since: stamp(since),
            until: stamp(since + Duration::from_std(minutes).ok()?),
            deployment_id,
            restart,
            note: nothing.then(|| {
                match evidence.log {
                    Some(_) => "Nothing in the log, the requests or the restarts showed this problem, so nothing can show that it is gone. Look at it yourself.",
                    None => "The log could not be read when this started, so nothing can show that the problem is gone. Look at it yourself.",
                }
                .into()
            }),
            came_back_at: None,
            seen: None,
            doubts: vec![],
            next_look_at: None,
        });
        Some(!nothing)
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
            .filter(|h| waits(h))
            .map(|h| h.id.clone())
            .collect()
    });
    for id in going {
        follow(ctx, id);
    }
}

/// Its problem is still being looked for.
pub fn waits(h: &Handoff) -> bool {
    h.live
        .verify
        .as_ref()
        .is_some_and(|v| v.state == VerifyState::Verifying)
}

/// One reader per hand-off, whatever starts it again.
fn follow(ctx: &Arc<Ctx>, id: String) {
    let key = format!("verify:{id}");
    if !ctx.busy.lock().unwrap().insert(key.clone()) {
        return;
    }
    let ctx = ctx.clone();
    tokio::spawn(async move {
        let mut lag = Lag::default();
        while step(&ctx, &id, &mut lag).await {
            tokio::time::sleep(ctx.secs(EVERY_SECONDS)).await;
        }
        ctx.busy.lock().unwrap().remove(&key);
        // A change that went live between the last look and here.
        if ctx
            .store
            .read(|s| s.handoffs.iter().any(|h| h.id == id && waits(h)))
        {
            follow(&ctx, id);
        }
    });
}

/// One look. False: there is no more to look for.
async fn step(ctx: &Arc<Ctx>, id: &str, lag: &mut Lag) -> bool {
    let Some((h, v)) = ctx.store.read(|s| {
        let h = s.handoffs.iter().find(|h| h.id == id)?;
        Some((h.clone(), h.live.verify.clone()?))
    }) else {
        return false;
    };
    if v.state != VerifyState::Verifying {
        return false;
    }
    let (Some(m), Some(e), Some(since), Some(until)) = (
        &h.live.moment,
        &h.live.evidence,
        time(&v.since),
        time(&v.until),
    ) else {
        return false;
    };
    let sign = Sign::of(m, e);
    if v.deployment_id.is_none() && h.live.served.is_none() {
        keep_served(ctx, &h, &v, since).await;
    }
    if let Some(r) = v.restart.as_ref().filter(|r| !r.ready) {
        return match ready_again(ctx, &h, r, since).await {
            Again::NotYet { went } => {
                change(ctx, id, &v, |v| {
                    if let Some(r) = &mut v.restart {
                        r.went |= went;
                    }
                });
                true
            }
            Again::Yes => {
                let from = ctx.cloud_time();
                let minutes = Duration::from_std(ctx.secs(sign.minutes() as u64 * 60));
                change(ctx, id, &v, |v| {
                    v.since = stamp(from);
                    v.until = stamp(from + minutes.unwrap_or_default());
                    if let Some(r) = &mut v.restart {
                        r.ready = true;
                    }
                });
                crate::history::tell(ctx, id);
                *lag = Lag::from(ctx, &h, &sign, &v, from).await;
                true
            }
            Again::Never(why) => {
                let verdict = Verdict::back(WORSE, why, None);
                end(ctx, &h, &v, verdict).await;
                true
            }
            Again::Unread(why) => {
                end(ctx, &h, &v, Verdict::not_known(later(why))).await;
                true
            }
        };
    }
    if lag.since != v.since {
        *lag = Lag::from(ctx, &h, &sign, &v, since).await;
    }
    let now = ctx.cloud_time();
    let window = (since + settle(ctx), now);
    if now <= window.0 {
        return true;
    }
    // What the log says is late: the last look is a little after the end.
    let last = now >= until + settle(ctx);
    let late = Duration::from_std(ctx.secs(GIVE_UP_SECONDS)).unwrap_or_default();
    let given_up = now >= until + late;
    let mut p = Proofs {
        then: h.live.before.clone().unwrap_or_else(|| Baseline::of(e)),
        changed: v.deployment_id.clone().or(h.live.served.clone()),
        ..Proofs::none(m, &sign, until)
    };
    p.read(ctx, &h, &v, since, window, last).await;
    // iii cloud goes through all of the log once: when nothing else is waited for.
    let whole = last && (given_up || !p.beside_the_log().is_err_and(|e| e.later));
    match whole {
        true => p.read_log(ctx, &h, &v, e, window, lag).await,
        false => p.glance(ctx, &h, window, lag).await,
    }
    let verdict = verdict(&p);
    let ends = match verdict.state {
        VerifyState::CameBack => !verdict.later || last && given_up,
        _ => whole && (!verdict.later || given_up),
    };
    if ends {
        end(ctx, &h, &v, verdict).await;
    }
    // Another change may have started it again meanwhile: the next look says.
    true
}

/// A value and a restart bring no version: the one that serves then is what is looked at.
async fn keep_served(ctx: &Ctx, h: &Handoff, v: &Verify, since: DateTime<Utc>) {
    if ctx.cloud_time() - since > near(ctx) {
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
fn change(ctx: &Ctx, id: &str, of: &Verify, f: impl FnOnce(&mut Verify)) -> bool {
    ctx.store.update(|s| {
        let v = s
            .handoffs
            .iter_mut()
            .find(|x| x.id == id)
            .and_then(|x| x.live.verify.as_mut())
            .filter(|v| *v == of);
        v.map(f).is_some()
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
        let health = moment::health(ctx, &base, (asked, ctx.cloud_time()), &[]).await?;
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
            false => is_restart(&e.kind) && r.is_of(e.group.as_deref()),
        });
    match ready {
        true if went || after(RESTART_SECONDS) => Again::Yes,
        false if after(RESTART_GIVE_UP_SECONDS) => Again::Never(match down.as_slice() {
            [] => "The engine is not ready since it was restarted.".into(),
            down => format!("{} not ready since the restart.", are(down)),
        }),
        _ => Again::NotYet { went },
    }
}

async fn end(ctx: &Arc<Ctx>, h: &Handoff, of: &Verify, verdict: Verdict) {
    let Verdict {
        state, note, first, ..
    } = verdict;
    // A later change is looked at from its own start.
    let ended = change(ctx, &h.id, of, |v| {
        v.state = state;
        v.note = Some(note.clone());
        v.came_back_at = (state == VerifyState::CameBack)
            .then(|| stamp(first.unwrap_or_else(|| ctx.cloud_time())));
    });
    if !ended {
        return;
    }
    if state == VerifyState::CameBack {
        // It goes on, with what it could do, as far as its count goes: also one that was done.
        ctx.store.update(|s| {
            if let Some(x) = s.handoffs.iter_mut().find(|x| x.id == h.id)
                && x.agent.state != AgentPhase::Stopped
                && !x.live.withdrawn
            {
                crate::power::again(x);
            }
        });
        let what = format!("{} {note}", verdict.why);
        news(ctx, h, of, &what).await;
    }
    crate::history::tell(ctx, &h.id);
}

/// The problem is back: the agent gets what iii cloud says of it now, and hears that it is there. What the log said is
/// in the brief, marked as others' words, never in the message.
async fn news(ctx: &Arc<Ctx>, h: &Handoff, v: &Verify, what: &str) {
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
        let evidence = moment::gather(ctx, &place, &again, &secrets).await;
        // One that says nothing is no news: what was known stays.
        if !Sign::of(&again, &evidence).nothing() {
            ctx.store.update(|s| {
                if let Some(x) = s.handoffs.iter_mut().find(|x| x.id == h.id) {
                    x.live.evidence = Some(evidence);
                }
            });
        }
    }
    // The person may have stopped it while that was read.
    let now = ctx
        .store
        .read(|s| s.handoffs.iter().find(|x| x.id == h.id).cloned());
    let Some(h) = now.filter(going) else { return };
    let Some(session) = h.live.chat.as_deref().or(h.agent.session_id.as_deref()) else {
        return;
    };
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

impl Proofs<'_> {
    /// Everything but the log. The last look reads what only `held` needs.
    async fn read(
        &mut self,
        ctx: &Ctx,
        h: &Handoff,
        v: &Verify,
        since: DateTime<Utc>,
        window: Span,
        last: bool,
    ) {
        let base = format!("/teams/{}/environments/{}", h.team_id, h.environment_id);
        // The restart the agent asked for ended when that was ready.
        let from = match v.restart {
            Some(_) => since,
            None => window.0,
        };
        let health = moment::health(ctx, &base, (from, window.1), &[]).await;
        if let Ok(health) = &health {
            let restarts = health.events.iter().filter(|e| is_restart(&e.kind));
            self.restarts = restarts.cloned().collect();
        }
        self.health = health.map_err(unread);
        self.counts = self.counts(ctx, &base, window, last).await.map_err(unread);
        if !last {
            return;
        }
        let serving = crate::power::serves(ctx, &h.team_id, &h.environment_id).await;
        self.serves = serving
            .map(|s| (s.version.map(|v| v.deployment_id), s.moving.is_some()))
            .map_err(unread);
        if let (Ok(Counts { caused: false, .. }), Some(first)) = (&self.counts, self.sign.first) {
            let failed = |f| Queue::of(f, first, window.0);
            self.queues = match moment::flows(ctx, &base).await {
                Ok(Some(all)) => Ok(all.into_iter().filter_map(failed).collect()),
                Ok(None) => Err(never("It has too many queues to look at all of them.")),
                Err(e) => Err(unread(e)),
            };
        }
    }

    async fn counts(&self, ctx: &Ctx, base: &str, window: Span, last: bool) -> Res<Counts> {
        let every = Duration::from_std(ctx.secs(COUNTS_MINUTES as u64 * 60)).unwrap_or_default();
        let now = moment::counted(ctx, base, window.0, window.1).await?;
        let mut out = Counts::of(&now, window.0, every, self.sign);
        if let (true, Some(first)) = (last, self.sign.first) {
            let then = moment::counted(ctx, base, first - Duration::hours(1), window.0).await?;
            out.before(&then, first, every, self.sign);
        }
        Ok(out)
    }

    /// What of the log tells soon that it is back.
    async fn glance(&mut self, ctx: &Ctx, h: &Handoff, window: Span, lag: &mut Lag) {
        let request = asked(h, self.sign, window);
        let read = said_apart(ctx, request, moment::READ_LOG_FOR, false, Crashed::Kept).await;
        let Ok(told) = read else { return };
        lag.heard(ctx, h, self.sign, &told, window).await;
        self.said = times(&again(self.sign, &told), all_read(self.sign.quiet, &told));
    }

    /// All of the log, up to now and of any level.
    async fn read_log(
        &mut self,
        ctx: &Ctx,
        h: &Handoff,
        v: &Verify,
        e: &Evidence,
        window: Span,
        lag: &mut Lag,
    ) {
        let request = SaidRequest {
            level: None,
            ..asked(h, self.sign, window)
        };
        // No crash from memory: those of the last minutes may not have been looked for, and a line may come later than
        // the time it says.
        let read =
            |request, crashes| said_apart(ctx, request, moment::READ_LOG_FOR, false, crashes);
        let told = match read(request, Crashed::Anew).await {
            Ok(told) => told,
            Err(e) => {
                self.silent = Err(unread(e));
                return;
            }
        };
        lag.heard(ctx, h, self.sign, &told, window).await;
        let found = times(&again(self.sign, &told), all_read(true, &told));
        match found {
            Some(_) => self.said = found,
            None => match alone(ctx, &h.environment_id, self.sign, &told, window).await {
                Ok(found) => (self.said, self.silent) = (found, Ok(())),
                Err(missing) => self.silent = Err(missing),
            },
        }
        if self.said.is_some() || self.silent.is_err() {
            return;
        }
        // What was said before: the same problem, by a clock that is behind, or the errors that were always there.
        let from = window.0;
        let before = asked(h, self.sign, (from - Duration::hours(REACH_HOURS), from));
        let before = read(before, Crashed::Anew).await.ok();
        let count = before.as_ref().and_then(|b| times_in(self.sign, b));
        self.silent = lag.right(ctx, h, v, count, window.1).await;
        // Errors by themselves, when there are too many warnings to read.
        let errors = match all_read(false, &told) && !left_out(false, &told) {
            true => Ok(told),
            false => {
                let request = SaidRequest {
                    level: Some(LogLevel::Error),
                    ..asked(h, self.sign, window)
                };
                read(request, Crashed::Kept).await
            }
        };
        self.new = match errors {
            Err(e) => Err(unread(e)),
            Ok(errors) => match new_error(self.sign, self.m, &errors, before.as_ref(), e) {
                Some(g) => {
                    let secrets = crate::handoff::env_values(ctx);
                    let who = g.worker.as_deref().unwrap_or("iii");
                    let what = moment::clean(&g.sample.text, &secrets, SENTENCE);
                    Ok(Some((who.into(), what)))
                }
                None => unread_part(false, &errors).map_or(Ok(None), Err),
            },
        };
    }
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
            why: TOO_LONG.into(),
            later: told.crashes_again,
        });
    }
    Some(match told.capped.as_ref().map(|c| (c.reason, &c.message)) {
        Some((CapReason::Failed, why)) => {
            later(format!("The log could not be read to the end: {why}"))
        }
        Some((CapReason::Time, _)) => later(TOO_LONG),
        Some((CapReason::Lines, _)) | None => never(TOO_LONG),
    })
}

const TOO_LONG: &str =
    "The log is too long to read all of it, so nobody knows. Look at it yourself.";

/// The sentences of the sign that may be in what was not read of the log, each looked for by its own words: iii cloud
/// finds those among all its lines. None: it isn't there.
async fn alone(
    ctx: &Ctx,
    environment: &str,
    sign: &Sign,
    told: &Log,
    now: Span,
) -> Fact<Option<Times>> {
    if sign.unseen {
        return Err(never(
            "The line this is about was not in the log that was read when it started, so nothing can show that it is gone. Look at it yourself.",
        ));
    }
    let whole = unread_part(true, told).is_none();
    // Looking for the crashes finds it too.
    let found = |s: &Sought| whole || s.crash && unread_part(false, told).is_none();
    let doubts: Vec<&Sought> = sign
        .sought
        .iter()
        .filter(|s| !found(s) || s.is_open(told))
        .collect();
    if doubts.len() > ALONE_MAX {
        return Err(never(TOO_LONG));
    }
    for s in doubts {
        let (Some(piece), Some(last)) = (&s.piece, s.last) else {
            return Err(never(NOT_ALONE));
        };
        let read = async |from, to| {
            let request = SaidRequest {
                environment_id: environment.into(),
                from: stamp(from),
                to: stamp(to),
                worker: s.worker.clone(),
                search: Some(piece.clone()),
                ..Default::default()
            };
            let told = said_apart(ctx, request, moment::READ_LOG_FOR, false, Crashed::Kept).await;
            told.map_err(unread)
        };
        // A search that doesn't find the line where it is known to be says nothing of where it is not.
        let around = Duration::seconds(1);
        let then = read(last - around, last + around).await?;
        if !then.groups.iter().any(|g| s.is_like(g)) {
            let again = unread_part(true, &then).filter(|m| m.later);
            return Err(again.unwrap_or_else(|| never(NOT_ALONE)));
        }
        let own = read(now.0, now.1).await?;
        if let Some(times) = times(&again(sign, &own), all_read(true, &own)) {
            return Ok(Some(times));
        }
        blurred(sign, &own)?;
        // What caused it may be on a line without those words.
        if own.groups.iter().any(|g| s.is_like(g)) {
            // It may be told, once all the crashes were looked for.
            let later = told.crashes_again;
            return Err(Missing {
                why: SAME_LINE.into(),
                later,
            });
        }
        if let Some(missing) = unread_part(true, &own) {
            return Err(missing);
        }
    }
    blurred(sign, told).map(|()| None)
}

/// None of `told` is a line of the sign but for a part that is hidden.
fn blurred(sign: &Sign, told: &Log) -> Fact<()> {
    let may_be = |g: &SaidGroup| sign.sought.iter().any(|s| s.may_be(g));
    match told.groups.iter().any(may_be) {
        true => Err(never(BLURRED)),
        false => Ok(()),
    }
}

const BLURRED: &str = "The log says the same line again but for a part that is hidden, so nobody knows whether it is the same problem. Look at it yourself.";
const SAME_LINE: &str = "The log says the same line again, and is too long to tell whether for the same cause. Look at it yourself.";
const NOT_ALONE: &str = "The log is too long to read all of it, and this line can't be looked for by itself, so nobody knows. Look at it yourself.";

/// Whether the log's clock is right, and its lines come. What a clock that is behind writes after the change has a time
/// from before it.
#[derive(Default)]
struct Lag {
    /// Of what is looked for now: a later change starts again.
    since: String,
    /// The least time there was between a look and the newest line: of the app, and of what iii itself wrote.
    app: Option<Duration>,
    own: Option<Duration>,
    /// How often the problem was said before the change. More of them later came after it, whatever time they say. None:
    /// not known.
    before: Option<u64>,
    settled: bool,
}

impl Lag {
    /// The change serves since `since`.
    async fn from(ctx: &Ctx, h: &Handoff, sign: &Sign, v: &Verify, since: DateTime<Utc>) -> Self {
        let mut lag = Self {
            since: stamp(since),
            ..Self::default()
        };
        if let Ok(Some(newest)) = own_line(ctx, h, v, since).await {
            lag.own = Some(ctx.cloud_time() - newest);
        }
        // The worker may have been away.
        if ctx.cloud_time() - since <= near(ctx) {
            let from = since + settle(ctx);
            let long_before = (from - Duration::hours(REACH_HOURS), from - near(ctx));
            lag.before = times_said(ctx, h, sign, long_before).await;
        }
        lag
    }

    /// A look read this.
    async fn heard(&mut self, ctx: &Ctx, h: &Handoff, sign: &Sign, told: &Log, now: Span) {
        let newest = told.newest.map(|t| now.1 - t);
        self.app = self.app.into_iter().chain(newest).min();
        // The version before may have said it until now, and the log is late.
        let begun = now.1 - now.0;
        if self.settled || begun < settle(ctx) {
            return;
        }
        self.settled = true;
        self.before = match self.before {
            Some(before) if begun <= near(ctx) => {
                let around = times_said(ctx, h, sign, (now.0 - near(ctx), now.0)).await;
                around.map(|n| before + n)
            }
            _ => None,
        };
    }

    /// `before`: how often the problem is said now to have been there before the change.
    async fn right(
        &self,
        ctx: &Ctx,
        h: &Handoff,
        v: &Verify,
        before: Option<u64>,
        now: DateTime<Utc>,
    ) -> Fact<()> {
        let base = format!("/teams/{}/environments/{}", h.team_id, h.environment_id);
        let mut ahead =
            crate::cloud::Req::get(format!("{base}/logs")).query("since", stamp(now + near(ctx)));
        if let Some(worker) = h.live.moment.as_ref().and_then(|m| m.worker.as_ref()) {
            ahead = ahead.query("worker", worker);
        }
        if ctx
            .call(&ahead)
            .await
            .map_err(unread)?
            .pointer("/lines/0")
            .is_some()
        {
            return Err(never(
                "The log's clock is ahead, so nobody knows what was said after the change. Look at it yourself.",
            ));
        }
        let counted = self.before.zip(before);
        if counted.is_some_and(|(then, now)| now > then) {
            return Err(never(
                "The log has the problem again, with a time from before the change: what wrote it has a clock that is behind. Look at it yourself.",
            ));
        }
        let own = match self.own {
            None => {
                let since = time(&v.since).unwrap_or(now);
                own_line(ctx, h, v, since)
                    .await
                    .map_err(unread)?
                    .map(|t| now - t)
            }
            own => own,
        };
        match self
            .app
            .or(own)
            .filter(|b| *b <= Duration::hours(REACH_HOURS))
        {
            None => Err(never(
                "Nothing was written in the log since the change, not even that it started, so nobody knows. Look at it yourself.",
            )),
            Some(behind) if behind <= near(ctx) || counted.is_some() => Ok(()),
            Some(_) => Err(never(
                "The log's clock may be behind, so nobody knows what was said after the change. Look at it yourself.",
            )),
        }
    }
}

fn settle(ctx: &Ctx) -> Duration {
    Duration::from_std(ctx.secs(SETTLE_SECONDS)).unwrap_or_default()
}

/// A look comes this long after a line at most, and the log is late by that much.
fn near(ctx: &Ctx) -> Duration {
    Duration::from_std(ctx.secs(EVERY_SECONDS + SETTLE_SECONDS)).unwrap_or_default()
}

/// The newest line since the change, whoever wrote it; else the newest of its deployment, from before it served: that
/// its engine and its workers started and are ready. iii writes those of every app, also of one that says nothing.
async fn own_line(
    ctx: &Ctx,
    h: &Handoff,
    v: &Verify,
    since: DateTime<Utc>,
) -> Res<Option<DateTime<Utc>>> {
    let logs = || {
        crate::cloud::Req::get(format!(
            "/teams/{}/environments/{}/logs",
            h.team_id, h.environment_id
        ))
    };
    let newest = async |req| {
        let body = ctx.call(&req).await?;
        // A build has a log of its own, whatever comes of what it builds.
        Res::Ok(
            body.get("lines")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter(|l| l.get("source").is_some_and(|s| s != "build"))
                .find_map(|l| time(l.get("time")?.as_str()?)),
        )
    };
    let from = v.restart.as_ref().and_then(|r| time(&r.asked_at));
    let after = newest(logs().query("since", stamp(from.unwrap_or(since)))).await?;
    match &v.deployment_id {
        Some(id) if after.is_none() => newest(logs().query("deployment_id", id)).await,
        _ => Ok(after),
    }
}

/// The log of `window`, where the sign may be.
fn asked(h: &Handoff, sign: &Sign, window: Span) -> SaidRequest {
    SaidRequest {
        environment_id: h.environment_id.clone(),
        from: stamp(window.0),
        to: stamp(window.1),
        worker: h.live.moment.as_ref().and_then(|m| m.worker.clone()),
        level: (!sign.quiet).then_some(LogLevel::Warn),
        ..Default::default()
    }
}

/// How often the sign is in `window`. None: not all that could say it was read.
async fn times_said(ctx: &Ctx, h: &Handoff, sign: &Sign, window: Span) -> Option<u64> {
    let request = asked(h, sign, window);
    let told = said_apart(ctx, request, moment::READ_LOG_FOR, false, Crashed::Anew).await;
    times_in(sign, &told.ok()?)
}

/// The same of what was read.
fn times_in(sign: &Sign, told: &Log) -> Option<u64> {
    let found = |s: &Sought| {
        let read = all_read(!s.marked, told) || s.crash && told.crashes;
        read && !left_out(!s.marked && !s.crash, told) && !s.is_open(told)
    };
    let all = sign.sought.iter().all(found);
    all.then(|| again(sign, told).iter().map(|g| g.count).sum())
}

/// From when to when.
type Span = (DateTime<Utc>, DateTime<Utc>);

/// How often it was said, and when first. None: it was not found.
fn times(said: &[&SaidGroup], whole: bool) -> Option<Times> {
    let least = if whole { "" } else { "at least " };
    let times = match said.iter().map(|g| g.count).sum::<u64>() {
        0 => return None,
        1 => "once".to_string(),
        n => format!("{n} times"),
    };
    let first = said.iter().filter_map(|g| time(&g.first)).min();
    Some((format!("The log said the same {least}{times}."), first))
}

/// Why nothing is known when a read failed.
pub(crate) fn not_read(e: &CloudError) -> String {
    match e.code.as_str() {
        "LOGS_BUSY" => {
            "The log could not be read: other logs were being read on this computer all that time."
                .into()
        }
        _ => format!("iii cloud could not be read: {}", e.message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moment::same_words;
    use crate::moment::{
        ByOthers, HealthEvent, MomentLine, MomentRequest, Said, TrafficPoint, TrafficSeen, Version,
    };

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
        let s = Sign::of(&m, &e);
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
        let s = Sign::of(&moment(), &e);
        assert_eq!(s.said, [known("no connection")]);
        assert!(!s.quiet && !s.unseen);
        assert_eq!(s.minutes(), 15);
        // Only noise: that, rather than nothing.
        e.written_by_others.said.remove(1);
        assert_eq!(Sign::of(&moment(), &e).said, [known("old noise")]);
        // Not known when it went live: the longest.
        e.serving = None;
        assert_eq!(Sign::of(&moment(), &e).minutes(), 30);
        assert!(Sign::of(&moment(), &Evidence::default()).nothing());
    }

    #[test]
    fn restarts_of_what_the_moment_names() {
        let mut e = evidence(vec![]);
        e.events = vec![HealthEvent {
            at: t(3),
            kind: "restart".into(),
            group: Some("jobs".into()),
            worker: Some("mail".into()),
        }];
        let mut m = moment();
        m.worker = Some("orders".into());
        assert!(Sign::of(&m, &e).nothing());
        m.worker = Some("mail".into());
        let s = Sign::of(&m, &e);
        assert_eq!(s.restarted, Some((None, Some("mail".into()))));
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
            Sign::of(&moment(), &e).requests
        };
        assert!(of(17, [0, 2, 0]));
        assert!(of(24, [0, 0, 1]), "the last one is as long as the others");
        // Those failed at another time: a schedule's problem, or a queue's.
        assert!(!of(17, [3, 0, 3]));
        assert!(!of(17, [0, 0, 0]));
        // Requests are all that showed it.
        let mut m = moment();
        assert!(!Sign::of(&m, &Evidence::default()).requests);
        m.request = Some(MomentRequest {
            method: "GET".into(),
            path: "/orders".into(),
            status: 500,
            trace_id: None,
        });
        assert!(Sign::of(&m, &Evidence::default()).requests);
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
        let s = Sign::of(&m, &e);
        assert_eq!(s.workers(&m), [Some("mail".into()), Some("orders".into())]);
        e.written_by_others.said[1].worker = None;
        assert_eq!(Sign::of(&m, &e).workers(&m), [None], "anyone");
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
        let s = Sign::of(&m, &e);
        assert_eq!((s.failed, s.minutes()), (Some((30, 90)), 15));
    }

    #[test]
    fn a_line_is_what_the_evidence_says_it_is() {
        let mut m = moment();
        m.line = Some(MomentLine {
            at: t(20),
            text: "ready in 30 ms".into(),
        });
        let of = |level| {
            Sign::of(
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
        let s = Sign::of(&m, &evidence(vec![]));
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

    /// The same line may have a cause that was not read: then nobody knows how often it was the problem.
    #[test]
    fn a_line_whose_cause_was_not_read_is_not_counted() {
        let e = evidence(vec![said(
            "no label: no ink",
            LogLevel::Error,
            11,
            SaidState::New,
        )]);
        let mut sign = Sign::of(&moment(), &e);
        let mut log = told(true, true, LogLevel::Error, false);
        log.groups[0].worker = Some("orders".into());
        log.groups[0].sample.text = "no label".into();
        sign.sought[0].head = "no label".into();
        assert_eq!(times_in(&sign, &log), Some(0));
        log.crashes = false;
        assert_eq!(times_in(&sign, &log), None);
        log.crashes = true;
        log.groups[0].open = true;
        assert_eq!(times_in(&sign, &log), None);
    }

    /// Of the workers it is about, and in words that neither the evidence nor the log from before the change has.
    #[test]
    fn an_error_is_new_when_nothing_from_before_has_it() {
        let mut m = moment();
        m.worker = Some("orders".into());
        let sign = Sign::default();
        let of = |worker: &str, level| {
            let mut log = told(true, true, level, false);
            log.groups[0].worker = Some(worker.into());
            log
        };
        let none = Evidence::default();
        let now = of("orders", LogLevel::Error);
        let new = |now: &Log, before: Option<&Log>, e: &Evidence, m: &Moment| {
            new_error(&sign, m, now, before, e).is_some()
        };
        assert!(new(&now, None, &none, &m));
        assert!(!new(&of("orders", LogLevel::Warn), None, &none, &m));
        assert!(!new(&of("mail", LogLevel::Error), None, &none, &m));
        // Said before, as a warning then; and by another worker.
        assert!(!new(&now, Some(&of("orders", LogLevel::Warn)), &none, &m));
        assert!(new(&now, Some(&of("mail", LogLevel::Error)), &none, &m));
        let known = evidence(vec![said("another", LogLevel::Error, 11, SaidState::Same)]);
        assert!(!new(&now, None, &known, &m));
        // Nobody knows which worker it is about: any.
        m.worker = None;
        assert!(new(&of("mail", LogLevel::Error), None, &none, &m));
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
