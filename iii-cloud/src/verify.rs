//! Is the problem gone? Once what the agent changed serves, the worker reads the same sign it started from, for as long
//! as the problem took to show the first time: `verifying`, then `held` or `came_back`. It only reads, so a stop does
//! not end it; a problem that came back is told to the agent only while its hand-off goes.

use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ctx::{Ctx, new_id};
use crate::error::{CloudError, Res};
use crate::fold::crash;
use crate::moment::{self, Evidence, Moment, stamp, time};
use crate::said::{
    CapReason, Crashed, LogLevel, Said as Log, SaidGroup, SaidRequest, SaidState, said_apart,
    sentence_of,
};
use crate::types::*;

/// Shorter says nothing, and nobody waits longer.
const LEAST_MINUTES: i64 = 5;
const MOST_MINUTES: i64 = 30;
/// iii cloud counts requests in steps of 5 minutes: less than three of them is not a count.
const REQUESTS_MINUTES: i64 = 15;
/// What the version before still says while it goes, and what the log is late by.
const SETTLE_SECONDS: u64 = 30;
const EVERY_SECONDS: u64 = 30;
/// After the time is over, how long iii cloud is given to answer, and a worker to be ready.
const GIVE_UP_SECONDS: u64 = 300;
/// iii cloud says "scheduled" to a restart. One nothing shows after this long is taken for done.
const RESTART_SECONDS: u64 = 180;
/// And one that is not ready again after this long did not go well.
const RESTART_GIVE_UP_SECONDS: u64 = 600;
/// Fewer failed requests than this are told, and judge nothing by themselves.
const FAILED_LEAST: u64 = 3;
const SIGNS_MAX: usize = 20;
/// Sentences looked for one by one, each in all of the window: no more searches than one reading of a log makes.
const ALONE_MAX: usize = 8;
/// Letters of a line it is looked for with.
const PIECE: usize = 100;
/// A clock that is further behind than this is not looked for: nothing is known then.
const REACH_HOURS: i64 = 2;
/// Topics whose queues are looked at: iii cloud tells those that failed first.
const TOPICS_MAX: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Verify {
    pub state: VerifyState,
    /// When what the agent changed went live.
    pub since: String,
    /// Until when the sign is read.
    pub until: String,
    /// The deployment that brought it. Absent for a restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deployment_id: Option<String>,
    /// The restart that brought it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart: Option<Restart>,
    /// What came back, or why it is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// When the problem was first there again, as iii cloud has it; else when it was seen. Only with `came_back`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub came_back_at: Option<String>,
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
    /// The sign stayed away, and what runs there is well.
    Held,
    /// The problem is there again, or what runs there is worse than before the change. `note` says which.
    CameBack,
    /// Nobody can say: the sign could not be read, or there is none to read.
    NotKnown,
}

/// Something the log said.
#[derive(Debug, PartialEq)]
enum Words {
    /// A sentence of the evidence, by its id.
    Known(String),
    /// The line the person pointed at, as a sentence, and which worker's (None: whichever).
    Line(Option<String>, String),
    /// The same, when the evidence doesn't have it: the first words of a sentence, before what caused it.
    First(Option<String>, String),
}

impl Words {
    fn are(&self, g: &SaidGroup) -> bool {
        let of = |worker: &Option<String>| worker.is_none() || g.worker == *worker;
        match self {
            Words::Known(id) => g.id == *id,
            Words::Line(worker, say) => of(worker) && moment::same_words(say, &g.say),
            Words::First(worker, say) => {
                of(worker) && moment::same_words(say, &sentence_of(&g.sample.text))
            }
        }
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

    /// The line is there, and what caused it that time may be in one that was not read.
    fn is_open(&self, told: &Log) -> bool {
        let open = |g: &SaidGroup| g.open || !told.crashes;
        told.groups.iter().any(|g| open(g) && self.is_like(g))
    }
}

/// The longest words between the values of `head` that `line` has as they are. Only what a program writes the same way
/// in plain text and in JSON.
fn piece_of(head: &str, line: &str) -> Option<String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || " _-.:,=()".contains(c);
    let mut fixed = String::new();
    let mut rest = head;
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
struct Sign {
    /// What the log said.
    said: Vec<Words>,
    /// Those of the evidence, each by itself.
    sought: Vec<Sought>,
    /// iii cloud may keep some of it as less than a warning.
    quiet: bool,
    /// The line the person pointed at was not found in the evidence.
    unseen: bool,
    /// Requests failed: this many of the window's, of that many. Zero of zero when it was not counted.
    failed: Option<(u64, u64)>,
    /// Something restarted: the worker or the group the moment names (None: any).
    restarted: Option<(Option<String>, Option<String>)>,
    /// It is one of requests: some failed while it was said.
    requests: bool,
    /// When it first showed.
    first: Option<DateTime<Utc>>,
    /// How long after the version went live that was.
    took: Option<Duration>,
}

impl Sign {
    fn of(m: &Moment, e: &Evidence) -> Self {
        let live = e.serving.as_ref().and_then(|v| time(v.since.as_deref()?));
        let mut first: Vec<Option<DateTime<Utc>>> = vec![];
        // The times it is known to have been said at.
        let mut at: Vec<Option<DateTime<Utc>>> = vec![];
        let mut out = Sign::default();
        let said = &e.written_by_others.said;
        if let Some(line) = &m.line {
            let say = sentence_of(&line.text);
            first.push(time(&line.at));
            at.push(time(&line.at));
            for s in said.iter().filter(|s| s.is_line(m, &say)) {
                out.said.push(Words::Known(s.id.clone()));
                out.sought.push(Sought::of(s));
                first.push(time(&s.first));
                at.extend([time(&s.first), time(&s.last)]);
            }
            if out.said.is_empty() {
                out.said.push(Words::First(m.worker.clone(), say.clone()));
                (out.quiet, out.unseen) = (true, true);
            }
            out.said.push(Words::Line(m.worker.clone(), say));
        } else if m.request.is_some() {
            let t = e.traffic.as_ref();
            out.failed = Some(t.map_or((0, 0), |t| (t.errors, t.requests)));
            first.extend(failing_from(e));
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
            out.said = loud.iter().map(|s| Words::Known(s.id.clone())).collect();
            out.sought = loud.iter().map(|s| Sought::of(s)).collect();
            first.extend(loud.iter().map(|s| time(&s.first)));
            at.extend(loud.iter().flat_map(|s| [time(&s.first), time(&s.last)]));
            let restarts: Vec<_> = e
                .events
                .iter()
                .filter(|x| is_restart(&x.kind) && names(x, &m.group, &m.worker))
                .collect();
            if !restarts.is_empty() {
                out.restarted = Some((m.group.clone(), m.worker.clone()));
                first.extend(restarts.iter().map(|x| time(&x.at)));
            }
            if let Some(t) = e.traffic.as_ref().filter(|t| t.errors > 0) {
                out.failed = Some((t.errors, t.requests));
                first.extend(failing_from(e));
            }
        }
        out.quiet |= out.sought.iter().any(|s| !s.marked);
        out.requests = m.request.is_some()
            || out.said.is_empty() && out.failed.is_some()
            || failing_at(e, at.into_iter().flatten().collect());
        out.first = first.into_iter().flatten().min();
        out.took = live
            .zip(out.first)
            .map(|(live, first)| first - live)
            .filter(|d| *d >= Duration::zero());
        out
    }

    fn nothing(&self) -> bool {
        self.said.is_empty() && self.failed.is_none() && self.restarted.is_none()
    }

    /// The workers that said it: every one of them when that is not known.
    fn workers<'a>(&'a self, m: &'a Moment) -> Vec<Option<&'a str>> {
        let mut all: Vec<Option<&str>> = match &m.worker {
            Some(worker) => vec![Some(worker)],
            None => self.sought.iter().map(|s| s.worker.as_deref()).collect(),
        };
        all.sort_unstable();
        all.dedup();
        match all.contains(&None) || all.is_empty() {
            true => vec![None],
            false => all,
        }
    }

    /// As long as it took to show, from 5 to 30 minutes. 30 when that is not known.
    fn minutes(&self) -> i64 {
        let least = match self.said.is_empty() && self.restarted.is_none() {
            true => REQUESTS_MINUTES,
            false => LEAST_MINUTES,
        };
        self.took
            .map_or(MOST_MINUTES, |d| (d.num_seconds() + 59) / 60)
            .clamp(least, MOST_MINUTES)
    }
}

/// The first minutes in which requests failed. The buckets start before the window: what counts is the first bad one.
fn failing_from(e: &Evidence) -> Option<Option<DateTime<Utc>>> {
    let t = e.traffic.as_ref()?;
    t.buckets
        .iter()
        .find(|b| b.errors > 0)
        .map(|b| time(&b.start))
}

/// Whether requests failed in the minutes that have one of these times.
fn failing_at(e: &Evidence, at: Vec<DateTime<Utc>>) -> bool {
    let Some(t) = &e.traffic else { return false };
    let starts: Vec<_> = t.buckets.iter().filter_map(|b| time(&b.start)).collect();
    let long = match starts.as_slice() {
        [first, second, ..] => *second - *first,
        _ => Duration::minutes(5),
    };
    t.buckets
        .iter()
        .filter(|b| b.errors > 0)
        .filter_map(|b| time(&b.start))
        .any(|start| at.iter().any(|at| (start..start + long).contains(at)))
}

fn is_restart(kind: &str) -> bool {
    matches!(kind, "restart" | "crashloop")
}

fn names(e: &moment::HealthEvent, group: &Option<String>, worker: &Option<String>) -> bool {
    (worker.is_none() || e.worker == *worker) && (group.is_none() || e.group == *group)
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
                end(ctx, &h, &v, VerifyState::CameBack, Some(why), WORSE, None).await;
                true
            }
            Again::Unread(why) => {
                end(ctx, &h, &v, VerifyState::NotKnown, Some(why), "", None).await;
                true
            }
        };
    }
    let window = (since + settle(ctx), until);
    // What the log says is late: the last look is a little after the end.
    let now = ctx.cloud_time();
    let over = now >= until + settle(ctx);
    let late = Duration::from_std(ctx.secs(GIVE_UP_SECONDS)).unwrap_or_default();
    let given_up = now >= until + late;
    if lag.since != v.since {
        *lag = Lag::from(ctx, &h, &sign, &v, since).await;
    }
    let seen = look(ctx, &h, &sign, window, &v, lag, over).await;
    let first = seen.as_ref().ok().and_then(|s| s.first);
    let (state, note, why) = match seen {
        Ok(Seen {
            back: Some(what), ..
        }) => (VerifyState::CameBack, Some(what), BACK),
        Ok(Seen {
            worse: Some(what), ..
        }) => (VerifyState::CameBack, Some(what), WORSE),
        Ok(Seen {
            unready: Some(what),
            ..
        }) if over => match given_up {
            // It may be starting.
            false => return true,
            true => (VerifyState::CameBack, Some(what), WORSE),
        },
        Ok(Seen {
            unsure: Some(u), ..
        }) if over => match given_up || u.stays {
            false => return true,
            true => (VerifyState::NotKnown, Some(u.why), ""),
        },
        Ok(seen) if over => (VerifyState::Held, seen.note, ""),
        Ok(_) => return true,
        Err(_) if !given_up => return true,
        Err(e) => (VerifyState::NotKnown, Some(unread(&e)), ""),
    };
    end(ctx, &h, &v, state, note, why, first).await;
    // Another change may have started it again meanwhile: the next look says.
    true
}

/// What the agent hears of a `came_back`, before what was seen.
const BACK: &str = "The problem is back.";
const WORSE: &str = "It is not well after your change.";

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
            return Again::Unread(unread(&e));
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

/// `orders is`, `orders and mail are`.
fn are(names: &[&str]) -> String {
    match names {
        [one] => format!("{one} is"),
        [first, last] => format!("{first} and {last} are"),
        [first, rest @ ..] => format!("{first} and {} more are", rest.len()),
        [] => "Nothing is".into(),
    }
}

async fn end(
    ctx: &Arc<Ctx>,
    h: &Handoff,
    of: &Verify,
    state: VerifyState,
    note: Option<String>,
    why: &str,
    // When it was first there again.
    first: Option<DateTime<Utc>>,
) {
    // A later change is looked at from its own start.
    let ended = change(ctx, &h.id, of, |v| {
        v.state = state;
        v.note = note.clone();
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
        let what = format!("{why} {}", note.as_deref().unwrap_or_default());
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

#[derive(Default)]
struct Seen {
    /// The problem, in the worker's own words.
    back: Option<String>,
    /// When it was first there again.
    first: Option<DateTime<Utc>>,
    /// Something else, and worse than before the change.
    worse: Option<String>,
    /// A worker is not ready: it may still be starting.
    unready: Option<String>,
    /// The log didn't say it, as far as it was read, and that is not enough.
    unsure: Option<Unsure>,
    /// What to say beside a problem that stayed away.
    note: Option<String>,
}

/// The sentences of `told` that say the sign.
fn again<'a>(sign: &Sign, told: &'a Log) -> Vec<&'a SaidGroup> {
    let is = |g: &&SaidGroup| sign.said.iter().any(|w| w.are(g));
    told.groups.iter().filter(is).collect()
}

/// Every line that could have said it was read. `whole.problems` speaks of the lines that iii cloud marks.
fn read_whole(sign: &Sign, told: &Log) -> bool {
    all_read(!sign.quiet, told)
}

fn all_read(marked: bool, told: &Log) -> bool {
    told.whole.problems && (told.whole.others || marked)
}

/// Something is not told that may be it. The gravest are told first: what was left out may be as grave as the last one
/// that is there.
fn left_out(marked: bool, told: &Log) -> bool {
    told.rest.is_some() && (!marked || told.groups.last().is_none_or(|g| g.level >= LogLevel::Warn))
}

/// Why a sign that was not found may have been said all the same.
#[derive(Debug, PartialEq)]
struct Unsure {
    why: String,
    /// Reading it again would find the same.
    stays: bool,
}

impl Unsure {
    fn stays(why: &str) -> Self {
        Self {
            why: why.into(),
            stays: true,
        }
    }

    /// The line is there again, and `told` doesn't say what caused it: it may, once all the crashes were looked for.
    fn same_line(told: &Log) -> Self {
        let why = "The log says the same line again, and the log is too long to tell whether for the same cause. Look at it yourself.";
        Self {
            why: why.into(),
            stays: !told.crashes_again,
        }
    }

    /// `told` doesn't have the sign. It stayed away only when every line that could have said it was read and told.
    fn of(sign: &Sign, told: &Log) -> Option<Self> {
        if !read_whole(sign, told) {
            let again = |why: String| Self { why, stays: false };
            return Some(match told.capped.as_ref().map(|c| (c.reason, &c.message)) {
                Some((CapReason::Failed, why)) => {
                    again(format!("The log could not be read to the end: {why}"))
                }
                Some((CapReason::Time, _)) => again(
                    "The log took too long to read, and what was read of it is not enough to say that the problem is gone."
                        .into(),
                ),
                Some((CapReason::Lines, _)) | None => Self::stays(
                    "The log is too long to read all of it, and what was read is not enough to say that the problem is gone.",
                ),
            });
        }
        if left_out(!sign.quiet, told) {
            return Some(Self::stays(
                "The log says too many different things to look through all of them, so nobody can say that the problem is gone.",
            ));
        }
        sign.unseen.then(|| {
            Self::stays(
                "The line this is about was not in the log that was read when it started, so nothing can show that it is gone. Look at it yourself.",
            )
        })
    }
}

/// What was found of a sign that was looked for by itself.
enum Alone {
    Back {
        times: String,
        first: Option<DateTime<Utc>>,
    },
    Gone,
    Unsure(Unsure),
}

/// The sentences of the sign that may have been said in what was not read of a busy log, each looked for by its own
/// words: iii cloud finds those among all its lines.
async fn alone(ctx: &Ctx, environment: &str, sign: &Sign, told: &Log, now: Span) -> Alone {
    let gone =
        |s: &&Sought| all_read(s.marked, told) && !left_out(s.marked, told) && !s.is_open(told);
    let doubts: Vec<&Sought> = sign.sought.iter().filter(|s| !gone(s)).collect();
    if let (true, Some(unsure)) = (doubts.len() > ALONE_MAX, Unsure::of(sign, told)) {
        return Alone::Unsure(unsure);
    }
    for s in doubts {
        let (Some(piece), Some(last)) = (&s.piece, s.last) else {
            return Alone::Unsure(Unsure::stays(NOT_ALONE));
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
            told.map_err(|e| Unsure {
                why: unread(&e),
                stays: false,
            })
        };
        // A search that doesn't find the line where it is known to be says nothing of where it is not.
        let around = Duration::seconds(1);
        let then = match read(last - around, last + around).await {
            Ok(then) => then,
            Err(unsure) => return Alone::Unsure(unsure),
        };
        let Some(found) = then.groups.iter().find(|g| s.is_like(g)) else {
            return Alone::Unsure(match Unsure::of(sign, &then) {
                Some(unsure) if !unsure.stays => unsure,
                _ => Unsure::stays(NOT_ALONE),
            });
        };
        // Looking for crashes finds it too, and that was done already.
        if found.sought && told.crashes && !left_out(true, told) && !s.is_open(told) {
            continue;
        }
        let own = match read(now.0, now.1).await {
            Ok(own) => own,
            Err(unsure) => return Alone::Unsure(unsure),
        };
        if let Some((times, first)) = times(&again(sign, &own), all_read(false, &own)) {
            return Alone::Back { times, first };
        }
        // What caused it may be on a line without those words.
        if own.groups.iter().any(|g| s.is_like(g)) {
            return Alone::Unsure(Unsure::same_line(told));
        }
        let every = Sign {
            quiet: true,
            ..Sign::default()
        };
        if let Some(unsure) = Unsure::of(&every, &own) {
            return Alone::Unsure(unsure);
        }
    }
    Alone::Gone
}

const NOT_ALONE: &str = "The log is too long to read all of it, and this line can't be looked for by itself, so nobody can say that the problem is gone. Look at it yourself.";

/// How far the log's clock may be behind: the least time there was between a look and the newest line. An app that says
/// nothing for a while looks like one with such a clock, until the look right after it says something.
#[derive(Default)]
struct Lag {
    /// Of what is looked for now: a later change starts again.
    since: String,
    /// By what the app wrote.
    least: Option<Duration>,
    /// By what iii itself wrote of the change.
    own: Option<Duration>,
    /// How often the sign was there from well before the change, right after it, and from around it, a little later. More
    /// of them afterwards came after the change, whatever time they say. None: not known.
    long_before: Option<u64>,
    around: Option<u64>,
    /// The last look is made again while iii cloud's counts are awaited. What makes iii cloud go through all of a
    /// window is asked once: the crashes; what was looked for by its own words, and is gone; and the clock, right for an
    /// app that wrote nothing, or for one that did.
    crashes: bool,
    gone: bool,
    right: Option<bool>,
}

impl Lag {
    /// The change serves since `since`.
    async fn from(ctx: &Ctx, h: &Handoff, sign: &Sign, v: &Verify, since: DateTime<Utc>) -> Self {
        let mut lag = Self {
            since: stamp(since),
            ..Self::default()
        };
        if sign.said.is_empty() || sign.unseen {
            return lag;
        }
        if let Ok(newest) = own_line(ctx, h, v, since).await {
            lag.own = least(None, newest, ctx.cloud_time());
        }
        // The worker may have been away.
        if ctx.cloud_time() - since <= near(ctx) {
            let before = long_before(ctx, since + settle(ctx));
            lag.long_before = times_said(ctx, h, sign, before).await;
        }
        lag
    }
}

fn least(
    than: Option<Duration>,
    newest: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Option<Duration> {
    than.into_iter().chain(newest.map(|t| now - t)).min()
}

fn settle(ctx: &Ctx) -> Duration {
    Duration::from_std(ctx.secs(SETTLE_SECONDS)).unwrap_or_default()
}

/// A look comes this long after a line at most, and the log is late by that much.
fn near(ctx: &Ctx) -> Duration {
    Duration::from_std(ctx.secs(EVERY_SECONDS + SETTLE_SECONDS)).unwrap_or_default()
}

/// What only a clock that is behind still writes once what is looked at begins, at `from`.
fn long_before(ctx: &Ctx, from: DateTime<Utc>) -> Span {
    (from - Duration::hours(REACH_HOURS), from - near(ctx))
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
    let told = said_apart(
        ctx,
        asked(h, sign, window),
        moment::READ_LOG_FOR,
        false,
        Crashed::Anew,
    )
    .await;
    let told = told.ok()?;
    let found = |s: &Sought| {
        let read = all_read(s.marked, &told) || s.crash && told.crashes;
        read && !left_out(s.marked || s.crash, &told) && !s.is_open(&told)
    };
    if !sign.sought.iter().all(found) {
        return None;
    }
    Some(again(sign, &told).iter().map(|g| g.count).sum())
}

/// Whether each worker that said the sign wrote anything in `window`.
async fn spoke(ctx: &Ctx, base: &str, workers: &[Option<&str>], window: Span) -> Res<bool> {
    for worker in workers {
        let mut req = crate::cloud::Req::get(format!("{base}/logs"))
            .query("since", stamp(window.0))
            .query("until", stamp(window.1));
        if let Some(worker) = worker {
            req = req.query("worker", *worker);
        }
        if ctx.call(&req).await?.pointer("/lines/0").is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The sign is nowhere in the window of `asked`, and all of that was read. Whether the log was written by a clock that
/// has that window at another time: the environment's own, or this computer's.
async fn astray(
    ctx: &Ctx,
    h: &Handoff,
    v: &Verify,
    window: Span,
    sign: &Sign,
    lag: &Lag,
    // The app wrote nothing.
    silent: bool,
) -> Res<Option<Unsure>> {
    let near = near(ctx);
    let apart = |by: Duration, why: &str| {
        let minutes = ((by.num_seconds() + 30) / 60).max(1);
        let s = if minutes == 1 { "" } else { "s" };
        Some(Unsure::stays(&format!(
            "The log's clock is about {minutes} minute{s} {why} Look at it yourself."
        )))
    };
    let now = ctx.cloud_time();
    let mut later = crate::cloud::Req::get(format!(
        "/teams/{}/environments/{}/logs",
        h.team_id, h.environment_id
    ))
    .query("since", stamp(now + near));
    if let Some(worker) = h.live.moment.as_ref().and_then(|m| m.worker.as_ref()) {
        later = later.query("worker", worker);
    }
    let later = ctx.call(&later).await?;
    if let Some(at) = later
        .pointer("/lines/0/time")
        .and_then(|t| time(t.as_str()?))
    {
        return Ok(apart(
            at - now,
            "ahead, so what was said after the change can't be told from what was said before it.",
        ));
    }
    let behind = match silent {
        false => lag.least,
        // It has nothing to say, or it can't be heard: what iii itself wrote says which.
        true => {
            let since = time(&v.since).unwrap_or(window.0);
            least(lag.own, own_line(ctx, h, v, since).await?, now)
        }
    };
    let Some(behind) = behind.filter(|b| *b <= Duration::hours(REACH_HOURS)) else {
        return Ok(Some(Unsure::stays(
            "Nothing at all was written in the log since the change, not even that it started, so the log can't show that the problem is gone. Look at it yourself.",
        )));
    };
    let from = window.0;
    let more = |then: Option<u64>, now: Option<u64>| then.zip(now).map(|(then, now)| now > then);
    let long_before = times_said(ctx, h, sign, long_before(ctx, from)).await;
    let came = more(lag.long_before, long_before);
    if came == Some(true) {
        return Ok(Some(Unsure::stays(
            "The log has the problem again, with a time from before the change: what wrote it has a clock that is behind. Look at it yourself.",
        )));
    }
    if behind <= near {
        return Ok(None);
    }
    let around = times_said(ctx, h, sign, (from - near, from)).await;
    if came == Some(false) && more(lag.around, around) == Some(false) {
        return Ok(None);
    }
    // What was said right after the change may be written as from before it.
    let before = asked(h, sign, (from - behind, from));
    let told = said_apart(ctx, before, moment::READ_LOG_FOR, false, Crashed::Anew).await?;
    if again(sign, &told).is_empty() {
        return Ok(Unsure::of(sign, &told));
    }
    Ok(match silent {
        true => Some(Unsure::stays(
            "The log has the problem right before the change and nothing after it, so nobody can say whether its clock is behind. Look at it yourself.",
        )),
        false => apart(
            behind,
            "behind, and it has the problem right before the change, so nobody can say whether that was after it.",
        ),
    })
}

/// Messages that went out since `from` of the queues that failed since `first`, and not after `from`.
async fn moved(ctx: &Ctx, base: &str, first: DateTime<Utc>, from: DateTime<Utc>) -> Res<u64> {
    let items = |body: &serde_json::Value, key: &str| -> Vec<serde_json::Value> {
        let all = body.get(key).and_then(serde_json::Value::as_array);
        all.cloned().unwrap_or_default()
    };
    let word = |v: &serde_json::Value, key: &str| v.get(key)?.as_str().map(str::to_owned);
    let get = |route: String| crate::cloud::Req::get(format!("{base}/resources{route}"));
    let mut out = 0;
    for r in items(&ctx.call(&get(String::new())).await?, "resources") {
        let id = word(&r, "id").filter(|_| r.get("kind").is_some_and(|k| k == "queue"));
        let Some(id) = id.filter(|id| crate::place::id("resource_id", id).is_ok()) else {
            continue;
        };
        let topics = ctx.call(&get(format!("/{id}/data/topics"))).await?;
        for t in items(&topics, "topics").iter().take(TOPICS_MAX) {
            let (Some(name), Some(kind)) = (word(t, "name"), word(t, "kind")) else {
                continue;
            };
            let topic = get(format!("/{id}/data/topic"))
                .query("name", name)
                .query("kind", kind);
            for f in items(&ctx.call(&topic).await?, "functions") {
                let failed = word(&f, "last_failed_at").and_then(|t| time(&t));
                if failed.is_none_or(|t| t < first || t >= from) {
                    continue;
                }
                out += items(&f, "history")
                    .iter()
                    .filter(|m| word(m, "at").and_then(|t| time(&t)) >= Some(from))
                    .filter_map(|m| m.get("out")?.as_u64())
                    .sum::<u64>();
            }
        }
    }
    Ok(out)
}

/// From when to when.
type Span = (DateTime<Utc>, DateTime<Utc>);

/// How often it was said, and when first. None: it was not found.
fn times(said: &[&SaidGroup], whole: bool) -> Option<(String, Option<DateTime<Utc>>)> {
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
fn unread(e: &CloudError) -> String {
    match e.code.as_str() {
        "LOGS_BUSY" => {
            "The log could not be read: other logs were being read on this computer all that time."
                .into()
        }
        _ => format!("iii cloud could not be read: {}", e.message),
    }
}

/// Is any of it there again? And does what runs there run: an app that is down says nothing, so a sign that stayed away
/// is not enough. Whatever can't be read is an error: nobody says "held" without it.
async fn look(
    ctx: &Ctx,
    h: &Handoff,
    sign: &Sign,
    window: Span,
    v: &Verify,
    lag: &mut Lag,
    // The last look: what is not known now stays so.
    over: bool,
) -> Res<Seen> {
    let mut seen = Seen::default();
    let now = (window.0, window.1.min(ctx.cloud_time()));
    let (Some(m), Some(e)) = (&h.live.moment, &h.live.evidence) else {
        return Ok(seen);
    };
    let then = h.live.before.clone().unwrap_or_else(|| Baseline::of(e));
    if now.1 <= now.0 {
        return Ok(seen);
    }
    let base = format!("/teams/{}/environments/{}", h.team_id, h.environment_id);
    // What said the problem says nothing now: well, or because nothing asked it to.
    let mut silent = false;
    if !sign.said.is_empty() {
        // The last look takes no crash from memory: those of the last minutes may not have been looked for, and a line may
        // have come later than the time it says.
        let crashes = match over && !lag.crashes {
            true => Crashed::Anew,
            false => Crashed::Kept,
        };
        let request = asked(h, sign, now);
        match said_apart(ctx, request, moment::READ_LOG_FOR, false, crashes).await {
            Ok(told) => {
                lag.crashes |= over && !told.crashes_again;
                lag.least = least(lag.least, told.newest, now.1);
                // The first look, and nothing says yet that the clock is right.
                if lag.around.is_none()
                    && now.1 - now.0 <= near(ctx)
                    && lag.least.is_none_or(|b| b > near(ctx))
                    && !sign.unseen
                {
                    lag.around = times_said(ctx, h, sign, (now.0 - near(ctx), now.0)).await;
                }
                match times(&again(sign, &told), read_whole(sign, &told)) {
                    Some((times, first)) => (seen.back, seen.first) = (Some(times), first),
                    None if sign.sought.iter().any(|s| s.is_open(&told)) => {
                        (seen.unsure, lag.gone) = (Some(Unsure::same_line(&told)), false);
                    }
                    None => seen.unsure = Unsure::of(sign, &told),
                }
                if over && lag.gone {
                    seen.unsure = None;
                } else if over && seen.unsure.is_some() && !sign.unseen {
                    match alone(ctx, &h.environment_id, sign, &told, now).await {
                        Alone::Back { times, first } => {
                            (seen.back, seen.first) = (Some(times), first);
                        }
                        Alone::Gone => (seen.unsure, lag.gone) = (None, true),
                        Alone::Unsure(unsure) => seen.unsure = Some(unsure),
                    }
                }
                if over && seen.back.is_none() && seen.unsure.is_none() {
                    silent = !spoke(ctx, &base, &sign.workers(m), now).await?;
                    if lag.right != Some(silent) {
                        seen.unsure = astray(ctx, h, v, now, sign, lag, silent).await?;
                        lag.right = seen.unsure.is_none().then_some(silent);
                    }
                }
            }
            // Something else may tell that it is back.
            Err(e) => {
                seen.unsure = Some(Unsure {
                    why: unread(&e),
                    stays: false,
                });
            }
        }
    }
    if seen.back.is_some() {
        return Ok(seen);
    }
    // From when the restart was asked for: that one is not the problem.
    let from = v
        .restart
        .as_ref()
        .and_then(|r| time(&r.asked_at))
        .unwrap_or(now.0);
    let health = moment::health(ctx, &base, (from, now.1), &[]).await?;
    let restarts = restarts_since(&health.events, now.0, v.restart.as_ref());
    let count = |n: usize| format!("restarted {n} times.").replace(" 1 times", " once");
    if let Some((group, worker)) = &sign.restarted {
        let own = || restarts.iter().filter(|x| names(x, group, worker));
        let n = own().count();
        if n > 0 {
            seen.back = Some(format!("It {}", count(n)));
            seen.first = own().filter_map(|x| time(&x.at)).min();
            return Ok(seen);
        }
    }
    let t = moment::traffic(ctx, &base, now).await?;
    // One that began before the change counts what failed before it.
    let after = || {
        t.buckets
            .iter()
            .filter(|b| time(&b.start).is_some_and(|at| at >= now.0))
    };
    let first_failed = || after().find(|b| b.errors > 0).and_then(|b| time(&b.start));
    let (requests, errors) = after().fold((0, 0), |(r, e), b| (r + b.requests, e + b.errors));
    if let Some(before) = sign.failed
        && fails_again(before, (errors, requests))
    {
        seen.back = Some(format!("{errors} of {requests} requests failed."));
        seen.first = first_failed();
        return Ok(seen);
    }
    (seen.worse, seen.unready) = unwell(&health, &restarts, m, &then);
    let failed = format!("{errors} of {requests} requests failed.");
    if seen.worse.is_none() && fails_more(then.failed, (errors, requests)) {
        seen.worse = Some(failed.clone());
        seen.first = first_failed();
    }
    seen.note = match (requests, errors, restarts.len()) {
        (_, 1.., _) => Some(failed),
        (0, _, _) => Some("Nobody used it in that time, so this says little.".into()),
        (_, _, n @ 1..) => Some(format!("Something there {}", count(n))),
        (1, ..) => Some("1 request, and it did not fail.".into()),
        _ => Some(format!("{requests} requests, nothing failed.")),
    };
    // Only requests showed it.
    silent |= sign.said.is_empty() && sign.restarted.is_none();
    if over && silent && seen.unsure.is_none() && !(sign.requests && requests > 0) {
        // iii cloud counts late: another look may find it used.
        let unused = |why: &str| {
            Some(Unsure {
                why: format!("{why} Look at it yourself."),
                stays: false,
            })
        };
        let first = sign.first.filter(|_| !sign.requests);
        let went = match first {
            Some(first) => moved(ctx, &base, first, now.0).await.unwrap_or(0),
            None => 0,
        };
        match (went, requests) {
            (1.., _) => {
                let s = if went == 1 { "" } else { "s" };
                let went = format!(
                    "{went} message{s} went through the queue that failed, and none failed."
                );
                seen.note = seen.note.filter(|_| errors > 0).or(Some(went));
            }
            (0, 0) => {
                seen.unsure = unused(
                    "Nobody used it since the change, as far as iii cloud says, so nothing shows that the problem is gone.",
                );
            }
            (0, _) => {
                seen.unsure = unused(&format!(
                    "{requests} requests came, but the problem was not one of requests, and iii cloud doesn't say whether what caused it ran again."
                ));
            }
        }
    }
    Ok(seen)
}

/// The restarts of a window, without the one the agent asked for: the first of each of its workers since then, however
/// late iii cloud tells it.
fn restarts_since(
    events: &[moment::HealthEvent],
    from: DateTime<Utc>,
    asked: Option<&Restart>,
) -> Vec<moment::HealthEvent> {
    let mut told: Vec<&Option<String>> = vec![];
    events
        .iter()
        .filter(|e| is_restart(&e.kind))
        .filter(|e| {
            let own = asked.is_some_and(|r| r.is_of(e.group.as_deref()));
            if own && e.kind == "restart" && !told.contains(&&e.worker) {
                told.push(&e.worker);
                return false;
            }
            true
        })
        .filter(|e| time(&e.at).is_some_and(|at| at >= from))
        .cloned()
        .collect()
}

/// What is worse there than when the problem was found, and what is only not ready yet. A worker that was so already,
/// and that the moment is not about, is another problem.
fn unwell(
    now: &moment::Health,
    restarts: &[moment::HealthEvent],
    m: &Moment,
    then: &Baseline,
) -> (Option<String>, Option<String>) {
    let before = |w: &moment::WorkerHealth| {
        then.workers
            .iter()
            .find(|x| (&x.group, &x.worker) == (&w.group, &w.worker))
    };
    let about = |w: &moment::WorkerHealth| {
        m.worker.as_ref().is_none_or(|x| *x == w.worker)
            && m.group.as_ref().is_none_or(|x| *x == w.group)
    };
    let ill: Vec<&moment::WorkerHealth> = now
        .workers
        .iter()
        .filter(|w| !w.ready || w.crashloop)
        .filter(|w| about(w) || before(w).is_none_or(|b| b.ready && !b.crashloop))
        .collect();
    let names = |of: Vec<&&moment::WorkerHealth>| -> Vec<String> {
        of.iter().map(|w| w.worker.clone()).collect()
    };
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
            state,
        }
    }
    fn known(line: &str) -> Words {
        Words::Known(format!("of {line}"))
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
        assert_eq!(s.minutes(), 13);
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
        assert_eq!(s.workers(&m), [Some("mail"), Some("orders")]);
        e.written_by_others.said[1].worker = None;
        assert_eq!(Sign::of(&m, &e).workers(&m), [None], "anyone");
        m.worker = Some("orders".into());
        assert_eq!(s.workers(&m), [Some("orders")]);
    }

    #[test]
    fn requests_that_fail_as_often_as_then() {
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
            sought: false,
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
    fn it_stayed_away_only_when_all_that_could_say_it_was_read_and_told() {
        use LogLevel::{Info, Warn};
        let sign = |quiet, unseen| Sign {
            said: vec![known("it")],
            quiet,
            unseen,
            ..Sign::default()
        };
        let loud = sign(false, false);
        let quiet = sign(true, false);
        for (s, log, sure) in [
            (&loud, told(true, true, Warn, false), true),
            (&loud, told(true, false, Warn, false), true),
            (&loud, told(false, true, Warn, false), false),
            (&quiet, told(true, true, Info, false), true),
            (&quiet, told(true, false, Info, false), false),
            // Sentences were left out: after the last warning, or among them.
            (&loud, told(true, true, Info, true), true),
            (&loud, told(true, true, Warn, true), false),
            (&quiet, told(true, true, Info, true), false),
            (&sign(true, true), told(true, true, Info, false), false),
        ] {
            assert_eq!(Unsure::of(s, &log).is_none(), sure, "{s:?} {log:?}");
        }
    }

    /// iii cloud keeps an error it doesn't know as an ordinary line: `whole.problems` says nothing of that one.
    #[test]
    fn an_error_iii_cloud_does_not_mark_is_not_among_the_problems() {
        let mut crash = said("TypeError: no van", LogLevel::Error, 12, SaidState::New);
        for (raised, sure) in [(false, true), (true, false)] {
            crash.raised = raised;
            let sign = Sign::of(&moment(), &evidence(vec![crash.clone()]));
            let log = told(true, false, LogLevel::Warn, false);
            assert_eq!(Unsure::of(&sign, &log).is_none(), sure, "{raised}");
            assert_eq!(
                Unsure::of(&sign, &told(true, true, LogLevel::Warn, false)),
                None
            );
        }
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

    /// Reading a log that is too long again finds the same. One that didn't come, or took too long, may come.
    #[test]
    fn what_may_change_is_looked_at_again() {
        let sign = Sign {
            said: vec![known("it")],
            ..Sign::default()
        };
        for (reason, stays) in [
            (CapReason::Lines, true),
            (CapReason::Time, false),
            (CapReason::Failed, false),
        ] {
            let mut log = told(false, true, LogLevel::Warn, false);
            log.capped = Some(crate::said::Capped {
                at: None,
                reason,
                message: "iii cloud didn't answer.".into(),
            });
            assert_eq!(Unsure::of(&sign, &log).unwrap().stays, stays, "{reason:?}");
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
