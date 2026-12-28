//! The looks of `verify.rs` over made-up days: a clock that moves by itself, a log that comes late or whose clocks are
//! wrong, requests that are counted as iii cloud counts them, versions and values that take each other's place.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};

use futures_util::FutureExt;

use super::*;
use crate::moment::{
    HealthEvent, MomentLine, MomentRequest, Part, TrafficPoint, TrafficSeen, WorkerHealth, sum,
};
use crate::said::{Capped, Sample, Whole};
use crate::seen::{SeenRequests, not_for_later};

type At = DateTime<Utc>;

const ORDERS: &str = "orders";
const SAYS: &str = "no label for the parcel: the printer has no ink";
const QUIET: &str = "a parcel left without its label";

/// No change is made on a full 5 minutes: iii cloud counts in those.
fn at(minutes: f64) -> At {
    let day = time("2026-12-01T08:02:20.000Z").unwrap();
    day + Duration::milliseconds((minutes * 60_000.0) as i64)
}
fn mins(n: f64) -> Duration {
    Duration::milliseconds((n * 60_000.0) as i64)
}

/// What the problem is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Of {
    /// An error of the log.
    Line,
    /// An ordinary line of it, that the person pointed at.
    Quiet,
    /// An error, and the request fails too.
    Asked,
    /// An error, and a message of a queue fails too.
    Queued,
    /// Failed requests, and no line.
    Requests,
    Restart,
}
const ALL: [Of; 6] = [
    Of::Line,
    Of::Quiet,
    Of::Asked,
    Of::Queued,
    Of::Requests,
    Of::Restart,
];

#[derive(Debug, Clone)]
struct Line {
    written: At,
    /// The time it says, and when iii cloud has it.
    says: At,
    comes: At,
    worker: Option<&'static str>,
    level: LogLevel,
    text: String,
}

/// When iii cloud read the ingress; and from when on it tells how many more requests, and how many more that failed, in
/// which 5 minutes.
type Readings = (BTreeSet<i64>, Vec<(i64, i64, u64, u64)>);

/// An environment and all that happens there. Version 42 has the problem.
#[derive(Debug)]
struct Town {
    now: Mutex<At>,
    of: Of,
    live: At,
    start: At,
    change: At,
    /// The first of its changes.
    changed: At,
    /// Every time the problem is there.
    signs: Vec<At>,
    lines: Vec<Line>,
    /// When, and whether it failed.
    requests: Vec<(At, bool)>,
    events: Vec<(At, &'static str, Option<&'static str>)>,
    /// What serves from when on, and the value of POOL_SIZE: the first is what was changed.
    versions: Vec<(At, u64)>,
    values: Vec<(At, &'static str)>,
    down: Vec<(At, At)>,
    /// iii cloud lists no worker then.
    bare: bool,
    /// Messages of its queue that waited, from when to when.
    stuck: Vec<(At, At)>,
    /// Only this worker is not ready.
    unready: Vec<(At, At, &'static str)>,
    /// A restart that is the problem is one of a crash loop.
    loops: bool,
    /// How late the log is, in seconds; and by how many minutes the clock is off that the problem is said with.
    late: f64,
    off: f64,
    /// The worker is away: nothing looks.
    away: Option<(At, At)>,
    /// The seconds iii cloud counts at, after each 5 minutes; and how many later that is told.
    phase: i64,
    slow: i64,
    /// One request in so many goes through a second ingress; one reading of either in so many is missed. 0: none.
    second: u64,
    missed: u64,
    readings: OnceLock<Readings>,
    /// So many lines are read whole.
    most: usize,
    /// One read in so many fails. 0: none.
    fails: u64,
    reads: Mutex<u64>,
}

impl Town {
    /// The version with the problem went live at 8:00, the hand-off started at 8:30 and the change serves at 9:00. The
    /// problem shows every 3 minutes from the fourth on, and never after the change.
    fn new(of: Of) -> Self {
        let mut t = Self::empty(of, at(0.0), at(30.0), at(60.0));
        t.up(t.live);
        t.up(t.change);
        t.chat(20);
        t.used(10);
        (4..60).step_by(3).for_each(|m| t.sign(at(m as f64 + 0.3)));
        t
    }

    fn empty(of: Of, live: At, start: At, change: At) -> Self {
        Self {
            now: Mutex::new(change + Duration::seconds(3)),
            of,
            live,
            start,
            change,
            changed: change,
            signs: vec![],
            lines: vec![],
            requests: vec![],
            events: vec![],
            versions: vec![(live - mins(600.0), 41), (live, 42), (change, 43)],
            values: vec![],
            down: vec![],
            bare: false,
            stuck: vec![],
            unready: vec![],
            loops: false,
            late: 5.0,
            off: 0.0,
            away: None,
            phase: 30,
            slow: 0,
            second: 0,
            missed: 0,
            readings: OnceLock::new(),
            most: 40_000,
            fails: 0,
            reads: Mutex::new(0),
        }
    }

    /// iii says that a version's engine is up, a little before it serves.
    fn up(&mut self, at: At) {
        let line = self.line(at - mins(0.4), "the engine is up");
        self.lines.push(Line {
            worker: None,
            ..line
        });
    }

    /// The worker says something every so many seconds, for two days.
    fn chat(&mut self, seconds: i64) {
        let from = self.live - mins(180.0);
        let all = (0..).map(|n| from + Duration::seconds(n * seconds));
        let all = all.take_while(|at| *at < self.change + mins(1600.0));
        let all: Vec<_> = all.map(|at| self.line(at, "a parcel left")).collect();
        self.lines.extend(all);
    }

    /// A request comes every so many seconds.
    fn used(&mut self, seconds: i64) {
        let from = self.live - mins(180.0);
        let all = (0..).map(|n| from + Duration::seconds(n * seconds));
        let all = all.take_while(|at| *at < self.change + mins(1600.0));
        self.requests.extend(all.map(|at| (at, false)));
    }

    fn line(&self, at: At, text: &str) -> Line {
        let off = if [SAYS, QUIET].contains(&text) {
            self.off
        } else {
            0.0
        };
        Line {
            written: at,
            says: at + mins(off),
            comes: at + mins(self.late / 60.0),
            worker: Some(ORDERS),
            level: LogLevel::Info,
            text: text.into(),
        }
    }

    /// The problem is there at `at`.
    fn sign(&mut self, at: At) {
        self.signs.push(at);
        match self.of {
            Of::Quiet => self.lines.push(self.line(at, QUIET)),
            Of::Requests => self.requests.push((at, true)),
            Of::Restart => self.crash(at, ORDERS, self.loops),
            _ => self.lines.push(Line {
                level: LogLevel::Error,
                ..self.line(at, SAYS)
            }),
        }
        if self.of == Of::Asked {
            self.requests.push((at, true));
        }
    }

    /// iii cloud tells of a crash in a crash loop twice.
    fn crash(&mut self, at: At, who: &'static str, loops: bool) {
        self.events.push((at, "restart", Some(who)));
        if loops {
            self.events.push((at, "crashloop", Some(who)));
        }
    }

    fn read(&self) -> Res<At> {
        let mut reads = self.reads.lock().unwrap();
        *reads += 1;
        match self.fails > 0 && rand(*reads ^ self.phase as u64).is_multiple_of(self.fails) {
            true => Err(crate::home::unreadable("anything")),
            false => Ok(*self.now.lock().unwrap()),
        }
    }

    fn is_down(&self, at: At) -> bool {
        self.down
            .iter()
            .any(|(from, to)| (*from..*to).contains(&at))
    }

    /// What was live until then, oldest first. A value brings no version.
    fn went(&self, at: At) -> Vec<(At, u64)> {
        let all = self.versions.iter().filter(|v| v.0 <= at);
        let all = all.filter(|v| v.1 != 43 || self.values.is_empty());
        all.copied().collect()
    }

    /// When something took the place of what was changed.
    fn taken(&self) -> Option<At> {
        let version = self
            .versions
            .iter()
            .map(|v| v.0)
            .filter(|at| *at > self.change);
        version.chain(self.values.iter().skip(1).map(|v| v.0)).min()
    }

    /// How its workers are: one that restarted did so since its version is live.
    fn workers(&self, now: At) -> Vec<WorkerHealth> {
        let live = self.went(now).last().map_or(self.live, |v| v.0);
        let of = |name: &'static str| {
            let own = self
                .events
                .iter()
                .filter(|e| (e.1, e.2) == ("restart", Some(name)));
            let own: Vec<At> = own
                .map(|e| e.0)
                .filter(|at| (live..now).contains(at))
                .collect();
            let unready = |x: &(At, At, &str)| x.2 == name && (x.0..x.1).contains(&now);
            WorkerHealth {
                group: "web".into(),
                worker: name.into(),
                ready: !self.is_down(now) && !self.unready.iter().any(unready),
                restarts: own.len() as u64,
                crashloop: own.iter().filter(|at| **at > now - mins(10.0)).count() > 2,
            }
        };
        vec![of(ORDERS), of("mail")]
    }

    /// iii cloud looks once a minute.
    fn checked(&self, now: At) -> At {
        DateTime::from_timestamp(now.timestamp().div_euclid(60) * 60, 0).unwrap()
    }

    /// The events it lists: the newest 50.
    fn listed(&self, now: At) -> Vec<(At, HealthEvent)> {
        let known = self.events.iter().filter(|e| e.0 < self.checked(now));
        let mut known: Vec<_> = known.map(|e| (e.0, event(e))).collect();
        known.sort_by_key(|e| e.0);
        known.split_off(known.len().saturating_sub(moment::LISTED))
    }

    /// As the worker takes them from that.
    fn picked(&self, window: Span, now: At, workers: &[Option<String>]) -> Vec<HealthEvent> {
        let mut all = self.listed(now);
        all.retain(|e| e.0 >= window.0 && e.0 < window.1);
        let own = |e: &HealthEvent| e.worker.is_none() || workers.contains(&e.worker);
        moment::newest(all, own).into_iter().map(|e| e.1).collect()
    }

    fn readings(&self) -> &Readings {
        self.readings.get_or_init(|| {
            let from = (self.live - mins(240.0)).timestamp().div_euclid(300) * 300 + self.phase;
            let end = (self.change + Duration::hours(30)).timestamp();
            let times: Vec<i64> = (from..end).step_by(300).collect();
            let mut all = self.requests.clone();
            all.sort_by_key(|r| r.0);
            let (mut read, mut told) = (BTreeSet::from([from]), vec![]);
            for ingress in 0..2 {
                let of = |at: At| {
                    u64::from(
                        self.second > 0
                            && rand(at.timestamp_millis() as u64).is_multiple_of(self.second),
                    )
                };
                let own = all
                    .iter()
                    .filter(|r| r.0.timestamp() >= from && of(r.0) == ingress);
                let mut own = own.peekable();
                let (mut last, mut missed) = (from, false);
                for now in &times[1..] {
                    // Not twice in a row.
                    missed = !missed
                        && self.missed > 0
                        && rand(*now as u64 ^ ingress).is_multiple_of(self.missed);
                    if missed {
                        continue;
                    }
                    let (mut came, mut failed) = (0, 0);
                    while let Some(r) = own.next_if(|r| r.0.timestamp() < *now) {
                        (came, failed) = (came + 1, failed + u64::from(r.1));
                    }
                    let there = now + self.slow * (1 + ingress as i64);
                    let came = split(last, *now, came)
                        .into_iter()
                        .map(|(at, n)| (there, at, n, 0));
                    told.extend(came);
                    let failed = split(last, *now, failed).into_iter();
                    told.extend(failed.map(|(at, n)| (there + self.slow / 2, at, 0, n)));
                    read.insert(*now);
                    last = *now;
                }
            }
            (read, told)
        })
    }

    /// As iii cloud tells them: an hour in parts of 5 minutes, a day in parts of 15, and 2 hours after that.
    fn count(&self, window: Span, now: At) -> Counted {
        let (_, step, parts) = moment::period(now, window.0);
        let (read, told) = self.readings();
        let end = now.timestamp().div_euclid(step) * step + step;
        let since = end - parts * step;
        let mut all = vec![(0, 0); parts as usize];
        for (there, at, came, failed) in told {
            if *there <= now.timestamp() && *at >= since {
                let part = &mut all[((at - since) / step) as usize];
                *part = (part.0 + came, part.1 + failed);
            }
        }
        let time = |t: i64| DateTime::from_timestamp(t, 0).unwrap();
        let part = |(n, (came, failed)): (i64, (u64, u64))| Part {
            at: time(since + n * step),
            requests: came,
            errors: failed.min(came),
        };
        let all = (0..).zip(all).map(part);
        let within = |p: &Part| p.at + Duration::seconds(step) > window.0 && p.at <= window.1;
        // It goes on after the last request.
        let later = (now.timestamp() - self.phase).div_euclid(300) * 300 + self.phase;
        let last = read.range(..=now.timestamp()).next_back().copied();
        let over = read.last().is_some_and(|t| *t < now.timestamp() - 300);
        Counted {
            as_of: if over { Some(later) } else { last }.map(time),
            step: Duration::seconds(step),
            parts: all.filter(within).collect(),
        }
    }

    fn groups(&self, window: Span, now: At, is: impl Fn(&Line) -> bool) -> (usize, Vec<SaidGroup>) {
        let own = self.lines.iter();
        let own =
            own.filter(|l| l.comes <= now && l.says >= window.0 && l.says < window.1 && is(l));
        // It keeps them for 7 days.
        let own: Vec<&Line> = own.filter(|l| l.says > now - Duration::days(7)).collect();
        let mut out: Vec<SaidGroup> = vec![];
        let long = (window.1 - window.0).num_milliseconds().max(1);
        for l in &own {
            let part = ((l.says - window.0).num_milliseconds() * 24 / long) as usize;
            let sample = || Sample {
                at: stamp(l.says),
                text: l.text.clone(),
                body: None,
                trace_id: None,
            };
            let same =
                |g: &&mut SaidGroup| g.sample.text == l.text && g.worker.as_deref() == l.worker;
            match out.iter_mut().find(same) {
                Some(g) => {
                    g.count += 1;
                    g.first = g.first.clone().min(stamp(l.says));
                    g.last = g.last.clone().max(stamp(l.says));
                    *g.buckets[part].get_or_insert(0) += 1;
                }
                None => {
                    let mut buckets = vec![Some(0); 24];
                    buckets[part] = Some(1);
                    out.push(SaidGroup {
                        id: format!("{:?} {}", l.worker, l.text),
                        say: sentence_of(&l.text),
                        holes: vec![],
                        worker: l.worker.map(str::to_owned),
                        source: if l.worker.is_some() {
                            "worker"
                        } else {
                            "engine"
                        }
                        .into(),
                        level: l.level,
                        raised: false,
                        open: false,
                        count: 1,
                        first: stamp(l.says),
                        last: stamp(l.says),
                        buckets,
                        state: SaidState::New,
                        sample: sample(),
                        before: None,
                    });
                }
            }
        }
        out.sort_by_key(|g| std::cmp::Reverse((g.level, g.count)));
        (own.len(), out)
    }

    /// What iii cloud knows of it from `from` to `to`, when a version serves that went live at `live`.
    fn evidence(&self, from: At, to: At, serving: Version) -> Evidence {
        let own =
            |l: &Line| l.worker == Some(ORDERS) && (l.level >= LogLevel::Warn || l.text == QUIET);
        let said = self.groups((from, to), to, own).1.into_iter();
        let counted = self.count((from - (to - from), to), to);
        let (errors, requests) = sum(counted.parts.iter().filter(|p| p.at >= from));
        let point = |p: &Part| {
            let (errors, requests) = sum([p]);
            TrafficPoint {
                start: stamp(p.at),
                requests,
                errors,
            }
        };
        let events = self.picked((from, to), to, &[Some(ORDERS.into())]);
        let ill = |w: &WorkerHealth| !w.ready || w.crashloop || w.restarts > 0;
        Evidence {
            from: stamp(from),
            to: stamp(to),
            health: Some("ready".into()),
            workers: self.workers(to).into_iter().filter(ill).collect(),
            serving: Some(serving),
            events,
            traffic: Some(TrafficSeen {
                requests,
                errors,
                buckets: counted.parts.iter().map(point).collect(),
            }),
            written_by_others: ByOthers {
                said: said.map(|g| moment::said_of(g, to - from, &[])).collect(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// The hand-off as it is when its change serves.
    fn handoff(&self) -> Live {
        let from = self.live.max(self.start - mins(60.0));
        let evidence = self.evidence(from, self.start, version(self.live, 42));
        let pointed = |l: &&Line| l.text == QUIET && l.comes < self.start;
        let line = self.lines.iter().rfind(pointed);
        let line = line.map(|l| MomentLine {
            at: stamp(l.says),
            text: l.text.clone(),
        });
        let request = (self.of == Of::Requests).then(|| MomentRequest {
            method: "GET".into(),
            path: "/label".into(),
            status: 500,
            trace_id: None,
        });
        let mut l = Live {
            moment: Some(Moment {
                from: stamp(from),
                to: stamp(self.start),
                deployment_id: None,
                group: None,
                worker: Some(ORDERS.into()),
                line: line.filter(|_| self.of == Of::Quiet),
                request,
            }),
            before: Some(Baseline::of(&evidence)),
            showed: vec![kept(&evidence)],
            evidence: Some(evidence),
            ..Default::default()
        };
        let secs = |n| Duration::seconds(n as i64);
        let Some((written, value)) = self.values.first() else {
            l.begin(Some("d43".into()), None, self.change, secs);
            return l;
        };
        // Its change was a value, not a version.
        l.begin(None, None, self.change, secs);
        l.served = Some("d42".into());
        l.acts.push(Acted {
            id: "a".into(),
            at: stamp(*written),
            action: Act::Set,
            target: "POOL_SIZE".into(),
            why: String::new(),
            outcome: ActOutcome::Done,
            production: true,
            undo: None,
            deployment_id: None,
            value: Some((*value).into()),
            was: None,
            note: None,
            merge: None,
        });
        l
    }

    /// The problem came back, and its agent changes something again so many minutes later: from then on it is there no
    /// more, but at `signs`.
    fn again(&mut self, l: &mut Live, later: f64, signs: &[f64]) {
        let now = *self.now.lock().unwrap();
        l.showed_again(self.evidence(self.change, now, version(self.change, 43)));
        let change = now + mins(later);
        let gone = |at: &At| *at >= change;
        self.signs.retain(|s| !gone(s));
        self.lines
            .retain(|l| !gone(&l.written) || l.text != SAYS && l.text != QUIET);
        self.requests.retain(|r| !gone(&r.0) || !r.1);
        self.events.retain(|e| !gone(&e.0));
        self.readings = OnceLock::new();
        self.versions.retain(|v| !gone(&v.0));
        self.versions.push((change, 45));
        self.up(change);
        self.change = change;
        signs.iter().for_each(|m| self.sign(change + mins(*m)));
        *self.now.lock().unwrap() = change + Duration::seconds(3);
        l.begin(Some("d45".into()), None, change, |n| {
            Duration::seconds(n as i64)
        });
    }

    /// Looks as the worker does until there is no more to look for, or until `most`. All that was said on the way, each with
    /// when. Between two looks the worker starts again: only what is kept counts.
    fn watch(&self, l: &mut Live, most: At) -> Vec<(At, Verify)> {
        let mut out = vec![];
        loop {
            let v = l.verify.clone().unwrap();
            let next = v.next_look_at.as_deref().and_then(time);
            if v.state != VerifyState::Verifying && next.is_none() {
                return out;
            }
            let mut now = self.now.lock().unwrap();
            *now = (*now + Duration::seconds(30)).max(next.unwrap_or(*now));
            if let Some((_, back)) = self.away.filter(|a| (a.0..a.1).contains(&*now)) {
                *now = back;
            }
            let at = *now;
            drop(now);
            if at > most {
                return out;
            }
            let mut clock = l.clock.clone();
            let after = look(self, l, &v, &mut clock)
                .now_or_never()
                .expect("it never waits");
            let Some(after) = after else { continue };
            l.verify = Some(after.verify);
            l.clock = clock;
            *l = serde_json::from_str(&serde_json::to_string(l).unwrap()).unwrap();
            if l.verify.as_ref().unwrap().state != VerifyState::Verifying {
                out.push((at, l.verified().unwrap()));
            }
        }
    }
}

/// `split` of iii cloud's `traffic.rs`: `n` over the 5 minutes that `from` to `to` (seconds) overlaps, in whole numbers. The
/// largest remainders take the rest, the later one first.
fn split(from: i64, to: i64, n: u64) -> Vec<(i64, u64)> {
    let total = (to - from) as u64;
    let mut shares = vec![];
    let mut start = from.div_euclid(300) * 300;
    while start < to && n > 0 {
        let exact = n * (to.min(start + 300) - from.max(start)) as u64;
        shares.push((start, exact / total, exact % total));
        start += 300;
    }
    let given: u64 = shares.iter().map(|s| s.1).sum();
    let mut order: Vec<usize> = (0..shares.len()).collect();
    order.sort_by_key(|i| std::cmp::Reverse((shares[*i].2, *i)));
    for i in order.into_iter().take((n - given) as usize) {
        shares[i].1 += 1;
    }
    shares
        .into_iter()
        .filter(|s| s.1 > 0)
        .map(|s| (s.0, s.1))
        .collect()
}

fn event((at, kind, worker): &(At, &'static str, Option<&'static str>)) -> HealthEvent {
    HealthEvent {
        at: stamp(*at),
        kind: (*kind).into(),
        group: worker.map(|_| "web".into()),
        worker: worker.map(str::to_owned),
    }
}
fn version(since: At, number: u64) -> Version {
    Version {
        deployment_id: format!("d{number}"),
        number,
        commit: "abc1234".into(),
        kind: "push".into(),
        since: Some(stamp(since)),
    }
}

impl Source for Town {
    fn now(&self) -> At {
        *self.now.lock().unwrap()
    }
    fn secs(&self, n: u64) -> Duration {
        Duration::seconds(n as i64)
    }
    fn hide(&self, text: &str) -> String {
        text.into()
    }
    async fn health(&self, window: Span, workers: &[Option<String>]) -> Res<Health> {
        let now = self.read()?;
        let checked = self.checked(now);
        let mut all = self.workers(checked);
        if self.bare && self.is_down(checked) {
            all.clear();
        }
        let listed = self.listed(now);
        let full = listed.first().filter(|_| listed.len() >= moment::LISTED);
        let ill = |w: &&WorkerHealth| !w.ready || w.crashloop || w.restarts > 0;
        Ok(Health {
            status: Some(
                if self.is_down(checked) {
                    "down"
                } else {
                    "ready"
                }
                .into(),
            ),
            engine: Some("ready".into()),
            checked_at: Some(checked),
            workers: all.iter().filter(ill).cloned().collect(),
            all,
            events: self.picked(window, now, workers),
            listed_from: full.map(|e| e.0),
            details: vec![],
        })
    }
    async fn serves(&self) -> Res<(Option<Version>, Vec<Version>)> {
        let went = self.went(self.read()?);
        let went: Vec<_> = went.iter().map(|v| version(v.0, v.1)).collect();
        Ok((went.last().cloned(), went))
    }
    async fn values(&self) -> Res<Values> {
        let now = self.read()?;
        let is = self.values.iter().rfind(|v| v.0 <= now);
        let is = is.map(|(at, v)| ("POOL_SIZE".into(), (Some((*v).into()), Some(stamp(*at)))));
        Ok(is.into_iter().collect())
    }
    async fn counted(&self, window: Span) -> Res<Counted> {
        Ok(self.count(window, self.read()?))
    }
    async fn flows(&self) -> Res<Option<Vec<Flow>>> {
        let now = self.read()?;
        if self.of != Of::Queued {
            return Ok(Some(vec![]));
        }
        let minute = |at: At| at.timestamp().div_euclid(60);
        let failed: Vec<At> = self.signs.iter().copied().filter(|at| *at <= now).collect();
        let minutes = (minute(now) - 59..=minute(now)).map(|m| moment::FlowMinute {
            at: DateTime::from_timestamp(m * 60, 0).unwrap(),
            out: 1,
            failed_tries: failed.iter().filter(|at| minute(**at) == m).count() as u64,
        });
        Ok(Some(vec![Flow {
            name: "orders::label".into(),
            last_failed_at: failed.iter().max().copied(),
            retrying: 0,
            waiting: self.waited(now),
            minutes: minutes.collect(),
        }]))
    }
    async fn said(&self, asked: SaidRequest, _: Crashed) -> Res<Log> {
        let now = self.read()?;
        let window = (time(&asked.from).unwrap(), time(&asked.to).unwrap());
        let own = |l: &Line| asked.worker.is_none() || l.worker == asked.worker.as_deref();
        let own = |l: &Line| {
            own(l)
                && asked
                    .search
                    .as_ref()
                    .is_none_or(|s| l.text.contains(s.as_str()))
                && asked.level.is_none_or(|level| l.level >= level)
        };
        let (read, mut groups) = self.groups(window, now, own);
        let whole = read <= self.most;
        if !whole {
            // What is said the most of the others was found.
            let mut others = 0;
            groups.retain(|g| {
                g.level >= LogLevel::Warn || {
                    others += 1;
                    others == 1
                }
            });
        }
        Ok(Log {
            total: None,
            read: read as u64,
            whole: Whole {
                problems: true,
                others: whole,
            },
            capped: (!whole).then(|| Capped {
                at: None,
                reason: CapReason::Lines,
                message: "There are too many.".into(),
            }),
            crashes_until: None,
            compared: None,
            groups,
            rest: None,
            unhidden: None,
            newest: None,
            crashes: true,
            crashes_again: false,
        })
    }
    async fn newest(&self, since: At, worker: Option<&str>) -> Res<Option<At>> {
        let now = self.read()?;
        let own = self
            .lines
            .iter()
            .filter(|l| l.comes <= now && l.says >= since);
        let own = own.filter(|l| worker.is_none() || l.worker == worker);
        Ok(own.map(|l| l.says).max())
    }
    async fn started(&self, _: &str) -> Res<Option<At>> {
        let now = self.read()?;
        let own = self
            .lines
            .iter()
            .filter(|l| l.comes <= now && l.worker.is_none());
        Ok(own
            .map(|l| l.says)
            .filter(|t| *t > self.change - mins(1.0))
            .max())
    }
}

// ------------------------------------------------------------ days as they mostly are

/// All that a person reads of it, with the times in minutes after the change.
fn reads(t: &Town, v: &Verify) -> String {
    let minutes = |at: &str| {
        let after = (time(at).unwrap() - t.change).num_seconds() as f64 / 60.0;
        format!("{after:.1}").trim_end_matches(".0").to_string()
    };
    let mut out = format!("{:?}", v.state);
    if let Some(s) = &v.seen {
        out += &format!(" {} to {}", minutes(&s.from), minutes(&s.to));
        if let Some(r) = &s.requests {
            out += &format!(", {} of {} requests failed", r.failed, r.counted);
            out += &r.before.map_or(String::new(), |b| {
                format!(" (before: {} of {})", b.failed, b.counted)
            });
        }
        if let Some(q) = &s.queue {
            out += &format!(", {} went through {}, {} failed", q.out, q.name, q.failed);
        }
        if s.log.as_ref().is_some_and(|l| l.whole) {
            out += ", all of the log";
        }
    }
    if let Some(note) = &v.note {
        out += &format!(". {note}");
    }
    for d in &v.doubts {
        out += &format!(" [{:?}] {}", d.kind, d.text);
    }
    if let Some(next) = &v.next_look_at {
        out += &format!(" (next look: {})", minutes(next));
    }
    out
}

impl Town {
    /// What is said when the first watch is over, and at the end.
    fn says(&self) -> [String; 2] {
        let mut l = self.handoff();
        self.goes_on(&mut l)
    }

    fn goes_on(&self, l: &mut Live) -> [String; 2] {
        let all = self.watch(l, self.change + mins(1600.0));
        assert_eq!(untrue(self, l, &all), None);
        [&all[0].1, &all[all.len() - 1].1].map(|v| reads(self, v))
    }

    fn with(mut self, change: impl FnOnce(&mut Self)) -> Self {
        change(&mut self);
        self
    }

    /// Nothing there but the problem, every 3 minutes, and iii's own lines.
    fn silent(of: Of) -> Self {
        Self::empty(of, at(0.0), at(30.0), at(60.0)).with(|t| {
            t.up(t.live);
            t.up(t.change);
            t.each(4, 3);
        })
    }

    /// The problem from this minute on, every so many, until the change.
    fn each(&mut self, from: usize, every: usize) {
        self.lines.retain(|l| l.text != SAYS && l.text != QUIET);
        self.signs.clear();
        self.requests.retain(|r| !r.1);
        self.events.clear();
        let all = (from..60).step_by(every);
        all.for_each(|m| self.sign(at(m as f64 + 0.3)));
    }

    /// The worker says this error at each of these minutes after the change.
    fn says_new(&mut self, who: &'static str, text: &str, after: &[f64]) {
        for m in after {
            let line = self.line(self.change + mins(*m), text);
            self.lines.push(Line {
                worker: Some(who),
                level: LogLevel::Error,
                ..line
            });
        }
    }
}

/// Every ordinary case, with the words a person reads when the first watch is over and at the end.
#[test]
fn what_a_person_reads() {
    let new = Town::new;
    let cases: Vec<(&str, Town)> = vec![
        ("a request that failed, and its line", new(Of::Asked)),
        ("a line that no request came with", new(Of::Line)),
        ("an ordinary line", new(Of::Quiet)),
        ("failed requests alone", new(Of::Requests)),
        ("a queue", new(Of::Queued)),
        ("restarts", new(Of::Restart)),
        (
            "a value",
            new(Of::Asked).with(|t| t.values.push((at(59.8), "20"))),
        ),
        ("a busy log", new(Of::Asked).with(|t| t.most = 20)),
        ("a quiet app", Town::silent(Of::Line)),
        (
            "a log that is 4 minutes late",
            Town::empty(Of::Line, at(0.0), at(30.0), at(60.0)).with(|t| {
                t.late = 240.0;
                t.up(t.live);
                t.up(t.change);
                t.chat(20);
                t.used(10);
                t.each(4, 3);
            }),
        ),
        (
            "a log that is 3 minutes late, and it comes back in 5",
            Town::empty(Of::Line, at(0.0), at(30.0), at(60.0)).with(|t| {
                t.late = 180.0;
                t.up(t.live);
                t.up(t.change);
                t.chat(20);
                t.used(10);
                t.each(4, 3);
                t.sign(at(65.0));
            }),
        ),
        (
            "it took 26 minutes, and was there once",
            new(Of::Line).with(|t| t.each(26, 60)),
        ),
        (
            "one request in a hundred",
            new(Of::Asked).with(|t| t.each(4, 20)),
        ),
        (
            "it comes back in 2 minutes",
            new(Of::Asked).with(|t| t.sign(at(62.0))),
        ),
        (
            "it comes back in 40 minutes",
            new(Of::Asked).with(|t| t.sign(at(100.0))),
        ),
        (
            "requests alone, and one fails again",
            new(Of::Requests).with(|t| t.sign(at(75.0))),
        ),
        (
            "requests alone, and as many fail again",
            new(Of::Requests).with(|t| (61..90).step_by(3).for_each(|m| t.sign(at(m.into())))),
        ),
        (
            "other requests still fail",
            new(Of::Line).with(|t| {
                let bad = [30.0, 50.0, 62.0, 64.0, 75.0, 82.0].map(|m| (at(m), true));
                t.requests.extend(bad);
            }),
        ),
        (
            "requests alone, nobody came before that version, and nearly all of them still fail",
            new(Of::Requests).with(|t| {
                t.requests.retain(|r| r.0 >= t.live);
                t.requests.iter_mut().skip(3).for_each(|r| r.1 = true);
                let failed = t.requests.iter().filter(|r| r.1).map(|r| r.0);
                t.signs = failed.collect();
            }),
        ),
        (
            "the same, and half of them still fail",
            new(Of::Requests).with(|t| {
                t.requests.retain(|r| r.0 >= t.live);
                t.requests.iter_mut().step_by(2).for_each(|r| r.1 = true);
            }),
        ),
        (
            "requests that always failed a little, and more of them with the problem",
            new(Of::Requests).with(|t| {
                let ordinary = t.requests.iter_mut().filter(|r| !r.1);
                ordinary.step_by(20).for_each(|r| r.1 = true);
            }),
        ),
        (
            "it had stopped long before the change",
            new(Of::Line).with(|t| {
                t.each(4, 60);
                [5.3, 6.3, 7.3].into_iter().for_each(|m| t.sign(at(m)));
            }),
        ),
        (
            "another worker crashes over and over",
            new(Of::Line).with(|t| {
                let all = (10..200).step_by(4);
                all.for_each(|m| t.crash(at(m.into()), "mail", true));
            }),
        ),
        (
            "two versions between two looks",
            new(Of::Line).with(|t| t.versions.extend([(at(100.0), 59), (at(110.0), 60)])),
        ),
        (
            "the value is changed and put back between two looks",
            new(Of::Line).with(|t| {
                let all = [(at(59.8), "20"), (at(100.0), "5"), (at(110.0), "20")];
                t.values.extend(all);
            }),
        ),
        (
            "the worker writes nothing any more after 35 minutes",
            new(Of::Line).with(|t| t.lines.retain(|l| l.written < at(95.0))),
        ),
        (
            "an error of another worker that was never there",
            new(Of::Line).with(|t| t.says_new("mail", "no letter for the parcel", &[1.0, 3.0])),
        ),
        (
            "something restarted by itself",
            new(Of::Line).with(|t| t.events.push((at(62.5), "restart", Some(ORDERS)))),
        ),
        (
            "another version after 90 minutes",
            new(Of::Line).with(|t| {
                t.each(26, 23);
                t.versions.push((at(150.0), 59));
            }),
        ),
        (
            "the value is changed again after 9 minutes",
            new(Of::Line).with(|t| {
                t.values.extend([(at(59.8), "20"), (at(69.0), "5")]);
            }),
        ),
        (
            "another version after 20 seconds",
            new(Of::Line).with(|t| t.versions.push((at(60.3), 59))),
        ),
        (
            "it is down",
            new(Of::Line).with(|t| t.down.push((at(60.0), at(90.0)))),
        ),
    ];
    let mut told = String::new();
    for (what, t) in &cases {
        let [first, last] = t.says();
        told += &format!("{what}\n  {first}\n  {last}\n");
    }
    // Its first change took it down, or brought it back at once, and what it goes by now is that. The second one is looked
    // at for all that was known before the first: the problem, how long it took, and which errors were there.
    let down = |t: &mut Town| t.down.push((at(60.0), at(75.0)));
    let again: [(&str, Town, &[f64]); 4] = [
        (
            "a second change, and the first problem stays away",
            new(Of::Line).with(down),
            &[],
        ),
        (
            "a second change, and the first problem is back",
            new(Of::Line).with(down),
            &[4.0],
        ),
        (
            "it took 26 minutes, was back in 2, and a second change",
            new(Of::Line).with(|t| {
                t.each(26, 60);
                t.sign(at(62.0));
            }),
            &[],
        ),
        (
            "an error that the first change brought, and a second change",
            new(Of::Line).with(|t| {
                down(t);
                let all: Vec<_> = (2..60).map(f64::from).collect();
                t.says_new("mail", "no letter for the parcel", &all);
            }),
            &[],
        ),
    ];
    for (what, mut t, signs) in again {
        let mut l = t.handoff();
        let [first, _] = t.goes_on(&mut l);
        t.again(&mut l, 10.0, signs);
        let [then, last] = t.goes_on(&mut l);
        told += &format!("{what}\n  {first}\n  {then}\n  {last}\n");
    }
    let golden = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/what_a_person_reads.txt");
    if std::env::var_os("UPDATE_GOLDENS").is_some() {
        std::fs::write(golden, &told).unwrap();
    }
    let known = std::fs::read_to_string(golden).unwrap_or_default();
    for (now, known) in told.lines().zip(known.lines()) {
        assert_eq!(now, known);
    }
    assert_eq!(told.lines().count(), known.lines().count());
}

// ------------------------------------------------------------ days at random

/// SplitMix64: the same days for the same number.
fn rand(n: u64) -> u64 {
    let n = n.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    n ^ (n >> 31)
}
struct Dice(u64);
impl Dice {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(1);
        (rand(self.0) >> 11) as f64 / (1u64 << 53) as f64
    }
    fn one_in(&mut self, n: f64) -> bool {
        self.next() * n < 1.0
    }
    fn of(&mut self, from: f64, to: f64) -> f64 {
        from + self.next() * (to - from)
    }
    /// As often between 1 and 2 as between 100 and 200.
    fn far(&mut self, from: f64, to: f64) -> f64 {
        from * (to / from).powf(self.next())
    }
}

/// A day with anything in it.
fn day(seed: u64) -> Town {
    let mut d = Dice(rand(seed));
    let of = ALL[d.of(0.0, 6.0) as usize];
    let took = d.far(0.5, 90.0);
    let start = took + d.far(1.0, 60.0);
    let change = start + d.far(2.0, 200.0);
    let mut t = Town::empty(of, at(0.0), at(start), at(change));
    // Now it counts at the 30th second; it was any before.
    if d.one_in(2.0) {
        t.phase = d.of(0.0, 300.0) as i64;
    }
    if d.one_in(2.0) {
        t.slow = d.of(1.0, 25.0) as i64;
    }
    if d.one_in(2.0) {
        t.second = d.of(2.0, 6.0) as u64;
    }
    if d.one_in(3.0) {
        t.missed = d.of(3.0, 40.0) as u64;
    }
    t.loops = d.one_in(2.0);
    // The log is late, and where the problem is said there may be another clock.
    t.late = match d.of(0.0, 10.0) as usize {
        0..=6 => d.of(1.0, 25.0),
        7 | 8 => d.far(30.0, 900.0),
        _ => d.far(900.0, 7000.0),
    };
    if d.one_in(4.0) {
        t.off = d.of(-110.0, 20.0);
    }
    t.up(t.live);
    t.up(t.change);
    if !d.one_in(6.0) {
        t.chat(d.far(40.0, 1200.0) as i64);
    }
    if !d.one_in(4.0) {
        t.used(d.far(20.0, 3000.0) as i64);
    }
    // The problem, before the change and, in half of the days, after it.
    let every = d.far(0.5, 40.0);
    let mut when = took;
    // It may have stopped by itself long before that.
    let stopped = match d.one_in(6.0) {
        true => took + d.far(0.5, 60.0),
        false => change,
    };
    while when < change.min(stopped) {
        t.sign(at(when));
        when += every * d.of(0.3, 1.7);
    }
    // It may come back as it was, for a while.
    if d.one_in(8.0) {
        let mut when = change + d.far(0.5, 1400.0);
        let end = when + d.far(5.0, 200.0);
        while when < end {
            t.sign(at(when));
            when += every * d.of(0.3, 1.7);
        }
    } else if d.one_in(2.0) {
        for _ in 0..d.of(1.0, 5.0) as usize {
            t.sign(at(change + d.far(0.02, 1700.0)));
        }
    }
    // The value is what was changed; it may change again, and another version may come.
    if d.one_in(4.0) {
        t.values.push((at(change - 0.2), "20"));
    }
    if d.one_in(3.0) {
        // Once, or more often between two looks; and a value may be put back, which is not told in the first 30 seconds.
        let mut when = change + d.far(0.6, 1500.0);
        for n in 0..d.of(1.0, 4.0) as usize {
            match t.values.is_empty() {
                true => t.versions.push((at(when), 44 + n as u64)),
                false => t.values.push((at(when), ["5", "20", "7"][n])),
            }
            when += d.far(0.2, 200.0);
        }
    }
    // Some requests always failed: they are not the problem. When requests are all there is of it, that is what is hard to
    // tell; and harder when nobody came before the version that had it.
    let alone = of == Of::Requests && d.one_in(2.0);
    if alone && d.one_in(2.0) {
        t.requests.retain(|r| r.0 >= t.live);
    }
    if alone || d.one_in(4.0) {
        let least = if alone { 3.0 } else { 8.0 };
        let (first, one_in) = (d.of(0.0, 8.0) as usize, d.far(least, 60.0) as usize);
        let ordinary = t.requests.iter_mut().filter(|r| !r.1).skip(first);
        ordinary.step_by(one_in).for_each(|r| r.1 = true);
    }
    // Another worker crashes over and over, from before the change or after it; or once, or orders does.
    if d.one_in(5.0) {
        let mut when = (change + d.of(-100.0, 100.0)).max(0.5);
        let (end, every) = (when + d.far(10.0, 1500.0), d.far(1.0, 8.0));
        while when < end {
            t.crash(at(when), "mail", true);
            when += every;
        }
    }
    if d.one_in(6.0) {
        let when = at(change + d.far(0.5, 1000.0));
        match d.one_in(2.0) {
            true if of == Of::Restart => t.sign(when),
            orders => t.crash(when, if orders { ORDERS } else { "mail" }, false),
        }
    }
    if d.one_in(12.0) {
        t.events
            .push((at(change + d.far(0.5, 60.0)), "engine_restart", None));
    }
    // An error that is not the problem, new or not.
    if d.one_in(5.0) {
        let from = if d.one_in(3.0) { -60.0 } else { 0.6 };
        for _ in 0..d.of(1.0, 9.0) as usize {
            t.says_new("mail", "no letter for the parcel", &[d.of(from, 40.0)]);
        }
    }
    // One worker is not ready, and the engine is; and orders may write no more.
    if d.one_in(8.0) {
        let who = if d.one_in(3.0) { ORDERS } else { "mail" };
        let from = change + d.of(-50.0, 100.0);
        t.unready
            .push((at(from), at(from + d.far(1.0, 300.0)), who));
    }
    if d.one_in(12.0) {
        let from = at(change + d.far(0.5, 1000.0));
        t.lines
            .retain(|l| l.written < from || l.text != "a parcel left");
    }
    // One line may come later than the others.
    if d.one_in(8.0) {
        for l in t
            .lines
            .iter_mut()
            .filter(|l| [SAYS, QUIET].contains(&l.text.as_str()))
        {
            if d.one_in(3.0) {
                l.comes += mins(d.far(0.2, 180.0));
            }
        }
    }
    if d.one_in(6.0) {
        t.most = 60;
    }
    if d.one_in(8.0) {
        let from = change + d.far(0.5, 1400.0);
        t.down.push((at(from), at(from + d.far(1.0, 200.0))));
        t.bare = d.one_in(2.0);
    }
    if d.one_in(10.0) {
        let from = change + d.far(0.01, 100.0);
        let long = if d.one_in(4.0) { 14_000.0 } else { 300.0 };
        t.away = Some((at(from), at(from + d.far(1.0, long))));
    }
    if d.one_in(6.0) {
        t.fails = d.of(3.0, 30.0) as u64;
    }
    if of == Of::Queued && d.one_in(2.0) {
        for _ in 0..d.of(1.0, 6.0) as usize {
            let from = change + d.of(-20.0, 200.0);
            t.stuck.push((at(from), at(from + d.far(1.0, 600.0))));
        }
    }
    t.lines.sort_by_key(|l| l.says);
    t.requests.sort_by_key(|r| r.0);
    t.events.sort_by_key(|e| e.0);
    t.versions.sort_by_key(|v| v.0);
    t.values.sort_by_key(|v| v.0);
    t
}

impl Town {
    /// What made the day, in a line.
    fn told(&self) -> String {
        let again = self.signs.iter().filter(|s| **s >= self.change);
        let again: Vec<_> = again.map(|s| (*s - self.change).num_seconds()).collect();
        let Self {
            of,
            change,
            late,
            off,
            away,
            most,
            fails,
            versions,
            values,
            down,
            unready,
            slow,
            second,
            missed,
            ..
        } = self;
        let (lines, requests) = (self.lines.len(), self.requests.len());
        format!(
            "{of:?} at {change}, again after {again:?} s, log {late:.0} s late, its clock {off:.1} min off, away {away:?}, {lines} lines ({most} read), {requests} requests, 1 in {fails} fails, {:?} {values:?} down {down:?} {unready:?}, counts at {} {slow} s late, 1 in {second} by the second, 1 in {missed} missed, {} other failures, events {:?}",
            &versions[2..],
            self.phase,
            self.others(self.live - mins(180.0), at(9999.0)),
            self.crashed(),
        )
    }
}

/// What is not true of what was said at each look, and what is missing. What was seen is of all of the time from `from` to
/// `to`: the problem was not there, what was changed served, and the numbers are of the time they name.
fn untrue(t: &Town, l: &Live, all: &[(At, Verify)]) -> Option<String> {
    let mut before: Option<&Verify> = None;
    // The limit of a second look that comes late: iii cloud tells the time after a short first watch in longer parts by
    // then, and none begins where that one ended. The numbers stay, with their time. Never when they are all there is.
    let until = l.clock.tally.until();
    let stays = until.is_some_and(|at| at.timestamp() % 900 != 0)
        && !Sign::all(l).is_some_and(|sign| sign.requests_alone());
    for (now, v) in all {
        let of = |s: &Seen| (time(&s.from).unwrap(), time(&s.to).unwrap());
        let told = v.seen.as_ref().map(of);
        let looked = before.and_then(|v| v.seen.as_ref()).map(|s| of(s).1);
        let wrong = told.and_then(|told| t.wrong_time(told, v, *now, before, stays));
        let wrong = wrong.or_else(|| match v.state {
            VerifyState::CameBack => t.never_was(v, *now, looked),
            VerifyState::NotSeen if told.is_none() => Some("not seen, and not when".into()),
            VerifyState::NotSeen if v.note.is_some() => Some("not seen, with a note".into()),
            // A look that could not be done leaves what was said.
            VerifyState::NotSeen if looked != told.map(|t| t.1) => {
                let sign = Sign::all(l).unwrap();
                let alone = sign.requests_alone();
                // Of a log that came too late the evidence had nothing, nor of a restart that iii cloud didn't list any
                // more: then what else it had was the problem.
                let own = match t.of {
                    Of::Requests => true,
                    Of::Restart => !sign.restarted.is_empty(),
                    Of::Asked if alone => true,
                    _ => !sign.said.is_empty(),
                };
                let missed = own.then(|| t.missed(l, told.unwrap(), *now, looked));
                missed
                    .flatten()
                    .or_else(|| t.untold(v, told.unwrap(), *now, (looked, alone)))
            }
            _ => None,
        });
        // Each is kept, and read at any time after that: then it is held against how it is then.
        let note = v.note.iter().map(|text| Doubt {
            kind: DoubtKind::Replaced,
            text: text.clone(),
        });
        let kept: Vec<Doubt> = v.doubts.iter().cloned().chain(note).collect();
        let day_later = *now + Duration::hours(24);
        let wrong = wrong.or_else(|| kept.iter().find_map(|d| t.not_so(d, *now)));
        let wrong = wrong.or_else(|| {
            let later = kept.iter().find_map(|d| t.not_so(d, day_later));
            later.map(|why| format!("a day later {why}"))
        });
        let wrong = wrong.or_else(|| {
            let mut bad = kept.iter().map(|d| (not_for_later(&d.text), &d.text));
            bad.find_map(|(why, text)| Some(format!("it keeps \"{text}\": {}", why?)))
        });
        if wrong.is_some() || v.state == VerifyState::CameBack {
            return wrong.map(|why| format!("{why} (looked at {now}: {})", reads(t, v)));
        }
        before = Some(v);
    }
    None
}

impl Town {
    /// Requests that failed and are not the problem.
    fn others(&self, from: At, to: At) -> usize {
        let own = |at: &At| self.of == Of::Requests && self.signs.contains(at);
        let all = self.requests.iter().filter(|r| r.1 && !own(&r.0));
        all.filter(|r| r.0 >= from && r.0 < to).count()
    }

    /// Who crashed how often, and from when to when, in minutes after the change.
    fn crashed(&self) -> Vec<(&str, usize, i64, i64)> {
        let after = |at: At| (at - self.change).num_minutes();
        [ORDERS, "mail"]
            .into_iter()
            .filter_map(|who| {
                let own = self
                    .events
                    .iter()
                    .filter(|e| e.2 == Some(who) && e.1 == "restart");
                let own: Vec<_> = own.map(|e| e.0).collect();
                Some((who, own.len(), after(*own.first()?), after(*own.last()?)))
            })
            .collect()
    }

    fn wrong_time(
        &self,
        (from, to): Span,
        v: &Verify,
        now: At,
        before: Option<&Verify>,
        stays: bool,
    ) -> Option<String> {
        let day = self.change + Duration::hours(24);
        if from >= to || from < self.change || to > now || to > day {
            return Some(format!("a time that can't be: {from} {to}"));
        }
        if self.taken().is_some_and(|at| at < to) {
            return Some("another took its place before that".into());
        }
        let known = before.and_then(|v| v.seen.as_ref());
        let Some(r) = &v.seen.as_ref()?.requests else {
            let lost = known.is_some_and(|s| s.requests.is_some());
            return lost.then(|| "the requests are gone".into());
        };
        if let Some(b) = known.and_then(|s| s.requests.as_ref())
            && (b.failed > r.failed || b.counted > r.counted || b.from != r.from)
        {
            return Some(format!("{b:?} before, and now {r:?}"));
        }
        // Nobody knows when a value was changed first: that ends at the last look.
        let looked = known
            .and_then(|s| time(&s.to))
            .filter(|_| !self.values.is_empty());
        let taken = self.taken().filter(|at| *at <= now);
        let until = taken
            .map_or(day, |at| looked.unwrap_or(at))
            .min(day)
            .min(now);
        // After a day iii cloud counts in parts of two hours.
        let long = now - self.change > Duration::hours(20);
        let late = mins(if long { 130.0 } else { 40.0 });
        let ends = time(&r.to).unwrap() < until - late;
        if ends && self.fails == 0 && self.away.is_none() && !(stays && before.is_some()) {
            return Some(format!("the requests are not counted any more: {r:?}"));
        }
        miscounted(self, r)
    }

    /// `came_back` is for the problem's own sign, while what was changed served: the problem that was there; of requests
    /// alone, since the last look; or that the worker it is about is not ready.
    fn never_was(&self, v: &Verify, now: At, looked: Option<At>) -> Option<String> {
        let note = v.note.as_deref().unwrap_or_default();
        if note.contains("ready") || note.contains("down") {
            let own = |x: &(At, At, &str)| x.2 == ORDERS && x.0 < now && x.1 > self.change;
            let ill = self.unready.iter().any(own) || self.down.iter().any(|d| d.0 < now);
            return (!ill || note.contains("mail"))
                .then(|| "it is another that is not ready".into());
        }
        let until = self.taken().unwrap_or(now).min(now);
        let from = match (self.of, looked) {
            (Of::Requests, Some(looked)) => looked - mins(20.0),
            _ => self.change,
        };
        let there = self
            .signs
            .iter()
            .any(|s| *s >= from.max(self.change) && *s < until);
        // The limit of requests alone when nothing is known of those before: nearly all of them failed, and it was
        // something else that failed them. The note has the numbers.
        let requests = v.seen.as_ref().and_then(|s| s.requests.as_ref());
        let nearly_all = self.of == Of::Requests
            && note.ends_with(" requests had failed.")
            && requests.is_some_and(|r| {
                r.before.is_none() && crate::counts::nearly_all((r.failed, r.counted))
            });
        // The limit of a clock that is wrong: it says a time from after the change, or from before another took its place.
        (!there && self.off == 0.0 && !nearly_all)
            .then(|| "it came back, and was never there".into())
    }

    /// When it was there, though it was not seen.
    fn missed(&self, l: &Live, (from, to): Span, now: At, looked: Option<At>) -> Option<String> {
        // What came later than the log ever showed that it does is looked for again for two hours.
        let late = self.lines.iter().map(|l| l.comes - l.written).min();
        let late = late.unwrap_or(Duration::zero()).max(Duration::seconds(30));
        let known = looked.map(|to| to - Duration::hours(2));
        let there = self
            .signs
            .iter()
            // A clock that is ahead makes its log look sooner than it is.
            .filter(|s| **s >= from && **s < to - mins(self.off.max(0.0)))
            .find(|s| {
                let line = self.lines.iter();
                let line = line
                    .filter(|l| l.text == SAYS || l.text == QUIET)
                    .find(|l| l.written == **s);
                // The limits of a clock that is wrong: how often it was said before the change could not be counted, or it says a
                // time when something else served already.
                let after = |l: &Line| self.taken().is_some_and(|at| l.says >= at);
                if self.off != 0.0 && line.is_some_and(|x| l.clock.before.is_none() || after(x)) {
                    return false;
                }
                line.is_none_or(|l| match l.comes <= now {
                    true => known.is_none_or(|known| l.says >= known),
                    false => l.comes - l.written <= late,
                })
            });
        there.map(|s| format!("not seen from {from} to {to}, and it was there at {s}"))
    }

    /// A sentence that isn't true of the time it names. One that names none ("is", "since the change") is of `now`: the
    /// time it is read at.
    fn not_so(&self, d: &Doubt, now: At) -> Option<String> {
        let wrong = |why: String| Some(format!("it says \"{}\", and {why}", d.text));
        let minute = mins(1.0);
        let (from, to) = named(&d.text).map_or((now - minute, now), |(from, to)| {
            (self.change + from, self.change + to)
        });
        if from > now {
            return wrong("that is still to come".into());
        }
        let number = |after: &str| -> Option<usize> {
            let rest = d.text.split_once(after)?.1.trim_start_matches("at least ");
            match rest.starts_with("once") {
                true => Some(1),
                false => rest.split_once(" times")?.0.parse().ok(),
            }
        };
        // iii cloud looks once a minute, and nothing of the first 30 seconds counts.
        let begin = self.change + Duration::seconds(30);
        // Each with when iii cloud has it: what it had by then is told, and what came until the look may be.
        let many = |all: Vec<Span>, told: usize, least: bool| {
            let known = |x: &&Span| x.0 >= begin && x.0.max(x.1) < from - minute;
            let surely = all.iter().filter(known).count();
            let of = self.change..to + minute;
            let maybe = all.iter().filter(|x| of.contains(&x.0)).count();
            (told > maybe || told < surely && !least)
                .then(|| format!("there were {surely} to {maybe}"))
        };
        for who in [ORDERS, "mail", "The engine"] {
            let own = |e: &&(At, &str, Option<&str>)| {
                e.1 != "crashloop" && e.2.unwrap_or("The engine") == who
            };
            let own = self.events.iter().filter(own).map(|e| e.0);
            let own: Vec<At> = own.collect();
            let least = d.text.contains("at least");
            let why = match number(&format!("{who} restarted ")) {
                Some(n) => many(own.iter().map(|at| (*at, *at)).collect(), n, least),
                _ if d.text.starts_with(&format!("{who} restarted ")) => {
                    let there = own.iter().any(|at| (from..to).contains(at));
                    (!there).then(|| "it didn't then".into())
                }
                _ => None,
            };
            if let Some(why) = why {
                return wrong(why);
            }
        }
        if let Some((names, _)) = d.text.split_once(" not ready") {
            for who in [ORDERS, "mail"]
                .into_iter()
                .filter(|who| names.contains(who))
            {
                let then = |x: Span| x.0 < to && x.1 > from - minute;
                let ill = self.unready.iter().any(|x| x.2 == who && then((x.0, x.1)));
                if !ill && !self.down.iter().any(|x| then(*x)) {
                    return wrong(format!("{who} was ready"));
                }
            }
        }
        if d.kind == DoubtKind::NewError && d.text.contains("mail") {
            let own = |l: &&Line| l.worker == Some("mail") && l.level == LogLevel::Error;
            let own = self.lines.iter().filter(own);
            let told = number(", said ").or_else(|| number("the change: "));
            if let Some(why) = many(own.map(|l| (l.says, l.comes)).collect(), told?, false) {
                return wrong(why);
            }
        }
        for (names, all) in [
            ("The log said the same ", self.said_again()),
            ("It restarted ", self.crashes(ORDERS)),
            ("orders::label failed ", self.signs.clone()),
        ] {
            if d.text.starts_with(names) {
                let told = number(names)?;
                let from = match d.text.contains("in the first") {
                    true => self.change,
                    false => from - minute,
                };
                let there = all.iter().filter(|at| (from..to + minute).contains(at));
                let there = there.count();
                // Its clock may be wrong.
                if told > there && self.off == 0.0 {
                    return wrong(format!("there were {there}"));
                }
            }
        }
        if let Some((_, told)) = d.text.split_once(" after the change, ")
            && let Some((failed, _)) = told.split_once(" of ")
            && told.ends_with(" requests had failed.")
        {
            let own = |r: &&(At, bool)| r.1 && r.0 >= self.change && r.0 < to + minute;
            let there = self.requests.iter().filter(own).count();
            if failed.parse::<usize>().ok()? > there {
                return wrong(format!("{there} had"));
            }
        }
        let there = self.down.iter().any(|x| x.0 < to && x.1 > from - minute);
        if (d.text.contains(" it was down") || d.text.contains(" it is down")) && !there {
            return wrong("it was up".into());
        }
        if let Some((n, _)) = d.text.split_once(" waited for orders::label ") {
            let n = n.split(' ').next()?.parse::<u64>().ok()?;
            let mut then = (0..=(to - from).num_seconds()).map(|s| from + Duration::seconds(s));
            if !then.any(|then| self.waited(then) == n) {
                return wrong(format!("there were {}", self.waited(to)));
            }
        }
        // As the log was then: a line may come late.
        let newest = |then: At| {
            let own = |l: &&Line| l.worker == Some(ORDERS) && l.comes <= then;
            self.lines.iter().filter(own).map(|l| l.says).max()
        };
        let mut then = (0..=(to - from).num_minutes()).map(|m| from + mins(m as f64));
        if let Some((_, age)) = d.text.split_once("ewest line of orders ") {
            let age = age.split_once(" old")?.0;
            let (least, most) = span(age.trim_start_matches("in the log ").split_once(' ')?.1)?;
            let old = |then: At| Some(then - newest(then)?);
            let so = |old: Duration| old >= least - minute && old <= most + minute;
            if !then.any(|then| old(then).is_some_and(so)) {
                let old = old(to).map(|old| old.num_minutes());
                return wrong(format!("it is {old:?} minutes old"));
            }
        } else if d.text.contains("orders wrote nothing") || d.text.contains("no line of orders") {
            let since = |from: At, to: At| {
                let own = |l: &&Line| l.worker == Some(ORDERS) && l.comes <= now;
                let mut says = self.lines.iter().filter(own).map(|l| l.says);
                says.any(|at| at >= from && at < to)
            };
            let wrote = match d.text.contains("wrote") {
                true => since(begin, to - minute),
                false => !then.any(|then| newest(then).is_none_or(|at| at < begin)),
            };
            if wrote {
                return wrong("there is one".into());
            }
        }
        None
    }

    fn waited(&self, now: At) -> u64 {
        let there = |x: &&(At, At)| (x.0..x.1).contains(&now);
        self.stuck.iter().filter(there).count() as u64
    }

    /// When the log says the problem again.
    fn said_again(&self) -> Vec<At> {
        let own = |l: &&Line| [SAYS, QUIET].contains(&l.text.as_str());
        self.lines.iter().filter(own).map(|l| l.says).collect()
    }

    fn crashes(&self, who: &str) -> Vec<At> {
        let own = |e: &&(At, &str, Option<&str>)| e.1 == "restart" && e.2 == Some(who);
        self.events.iter().filter(own).map(|e| e.0).collect()
    }

    /// A doubt that should be there and isn't.
    fn untold(
        &self,
        v: &Verify,
        (from, to): Span,
        now: At,
        (looked, alone): (Option<At>, bool),
    ) -> Option<String> {
        use DoubtKind::*;
        let has = |kind, text: &str| {
            v.doubts
                .iter()
                .any(|d| d.kind == kind && d.text.contains(text))
        };
        let gone = |what: &str| Some(format!("nothing is said of this: {what}"));
        if self.fails > 0 {
            return None;
        }
        let day = self.change + Duration::hours(24);
        let taken = self.taken().filter(|at| *at <= now.min(day));
        if taken.is_some() && !has(Replaced, "") {
            return gone("another took its place");
        }
        let begin = self.change + Duration::seconds(30);
        // Nobody knows when a value was changed first.
        let until = taken.map_or(now, |at| match self.values.is_empty() {
            true => at,
            false => at.min(to),
        });
        if looked.is_none() {
            let all = self.listed(now);
            let all = all
                .iter()
                .filter(|e| e.0 >= begin && e.0 < until.min(day) && e.1.kind != "crashloop");
            for who in all.map(|e| e.1.worker.as_deref().unwrap_or("The engine")) {
                if !has(Restarted, who) {
                    return gone(&format!("{who} restarted"));
                }
            }
            let mail = &self.workers(self.checked(now))[1];
            if taken.is_none() && !mail.ready && !has(Restarted, "mail was not ready") {
                return gone("mail is not ready");
            }
            let new = |l: &&Line| l.worker == Some("mail") && l.level == LogLevel::Error;
            let first = self.lines.iter().filter(new).map(|l| l.says).min();
            let in_time = |l: &Line| l.says >= begin && l.says < until && l.comes <= now;
            let new = self.lines.iter().filter(new).any(in_time);
            // What was said in the first 30 seconds may be of before.
            let known = self.changed + Duration::seconds(30);
            if new && first > Some(known) && !has(NewError, "mail") && !has(NewError, "errors") {
                return gone("a new error of mail");
            }
        }
        // Its queue is read when no request failed with the problem, and the problem is not a restart.
        let queue = v.seen.as_ref().is_some_and(|s| s.queue.is_some());
        if queue && self.waited(now) > 0 && !has(StillFailing, "waited for") {
            return gone("messages waited");
        }
        let waited = |d: &&Doubt| d.kind == LateLog || d.text.contains("waited for");
        let waited = v.doubts.iter().filter(waited).map(|d| d.kind);
        if waited.clone().count() != waited.collect::<BTreeSet<_>>().len() {
            return Some("what an older look saw is told beside what this one did".into());
        }
        let quiet = |l: &&Line| l.worker == Some(ORDERS) && l.comes <= now && l.says < until;
        let from_when = looked.unwrap_or(begin);
        let wrote = self.lines.iter().filter(quiet).any(|l| l.says >= from_when);
        if !alone && taken.is_none() && !wrote && !has(LateLog, "") {
            return gone("orders wrote nothing");
        }
        if let Some(r) = v.seen.as_ref().and_then(|s| s.requests.as_ref()) {
            let until = time(&r.to).unwrap();
            let failed = |x: &&(At, bool)| x.1 && x.0 >= self.change && x.0 < until;
            let failed = self.requests.iter().filter(failed).count();
            if failed > 0 && !has(Around, "") && !has(StillFailing, "requests failed") {
                return gone(&format!("{failed} requests failed"));
            }
        }
        // How long it had not been there before the change: that is looked at for two hours.
        let watched = to - from;
        let last = self.signs.iter().filter(|s| **s < self.change).max();
        let slack = if alone { 25.0 } else { 2.0 };
        // A restart of the worker beside it may be the problem as well.
        let beside = |e: &(At, &str, Option<&str>)| e.2 == Some(ORDERS) && e.0 < self.change;
        let beside = self.of != Of::Restart && self.events.iter().any(beside);
        let sure = self.off == 0.0
            && !beside
            && self.away.is_none()
            && self.events.len() <= 50
            && !(alone && (self.others(self.live - mins(5.0), self.change) > 0 || has(Around, "")));
        if let Some(gap) = last.map(|at| self.change - *at).filter(|_| sure) {
            let gap = gap.min(Duration::hours(2)) - mins(slack);
            if gap * 2 > watched && !has(Rare, "") && !has(TookLonger, "") {
                return gone(&format!(
                    "it was not there for {} minutes",
                    gap.num_minutes()
                ));
            }
        }
        let took = self.signs[0] - self.live - mins(slack);
        if sure && took > watched && self.changed == self.change && !has(TookLonger, "") {
            return gone("it took longer to show");
        }
        let next = v.next_look_at.is_some() || taken.is_some();
        let over = now >= self.change + Duration::hours(24);
        (has(Rare, "") && !next && !over).then(|| "it is not looked at again".into())
    }
}

/// The time after the change that a text names: "in the first 34 minutes after the change", "between 34 minutes and 2
/// hours after the change".
fn named(text: &str) -> Option<(Duration, Duration)> {
    text.match_indices(" after the change").find_map(|(at, _)| {
        let own = text[..at].to_lowercase();
        let words: Vec<&str> = own.split(' ').collect();
        let last = |n: usize| words[words.len().saturating_sub(n)..].join(" ");
        let (from, to) = span(&last(4)).or_else(|| span(&last(2)))?;
        let first = own.rsplit_once("between ").map(|(_, both)| both);
        let first = first.and_then(|both| both.split_once(" and "));
        let first = first
            .and_then(|(a, b)| span(a).or_else(|| span(&format!("{a} {}", b.split_once(' ')?.1))));
        Some((first.map_or(from, |first| first.0), to))
    })
}

/// What a length of time says: `34 minutes` is less than 35.
fn span(long: &str) -> Option<(Duration, Duration)> {
    let hours = |n: f64| mins(n * 60.0);
    Some(match long {
        "less than a minute" => (mins(0.0), mins(1.0)),
        "first minute" => (mins(0.0), mins(2.0)),
        _ => {
            let (n, of) = long.split_once(' ')?;
            let n: f64 = n.parse().ok()?;
            match of {
                "minute" | "minutes" => (mins(n), mins(n + 1.0)),
                "hours" => (hours(n - 0.5), hours(n + 0.5)),
                "days" => (hours(n * 24.0 - 12.0), hours(n * 24.0 + 12.0)),
                _ => return None,
            }
        }
    })
}

/// The requests are those of the time it names, but for what iii cloud spreads over the parts at both ends of it.
fn miscounted(t: &Town, r: &SeenRequests) -> Option<String> {
    let (from, to) = (time(&r.from).unwrap(), time(&r.to).unwrap());
    let of = |from: At, to: At, bad: bool| {
        let own = |x: &&(At, bool)| x.0 >= from && x.0 < to && (x.1 || !bad);
        t.requests.iter().filter(own).count() as u64
    };
    let around = mins(15.0);
    let wrong = r.counted > of(from - around, to + around, false)
        || r.counted + 2 < of(from + around, to, false)
        || r.failed > of((from - around).max(t.change), to + around, true)
        || r.failed == 0 && of(from, to, true) > 0
        || from < t.change
        || from >= to;
    let (came, failed) = (of(from, to, false), of(from, to, true));
    wrong.then(|| format!("{r:?}: {came} came, {failed} failed"))
}

/// What was wrong with a day, and what was said when the first watch was over and at the end.
type Told = (
    Option<(u64, String)>,
    Option<VerifyState>,
    Option<VerifyState>,
);

/// The one that matters most: whatever happens there, `not_seen` is only said of a time when the problem was not.
#[test]
fn not_seen_is_never_said_of_a_time_when_it_was_there() {
    let runs = std::env::var("RUNS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(3_000u64);
    let from = std::env::var("SEED")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0u64);
    // Half of the machine: the tests beside it have work too.
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().div_ceil(2) as u64);
    let one = |seed: u64| {
        let mut t = day(seed);
        let mut l = t.handoff();
        let mut all = t.watch(&mut l, t.change + Duration::days(20));
        // When it came back its agent may change something again.
        let mut d = Dice(!rand(seed));
        let wrong = untrue(&t, &l, &all);
        let back = all
            .last()
            .is_some_and(|v| v.1.state == VerifyState::CameBack);
        if wrong.is_none() && back && t.values.is_empty() && !d.one_in(3.0) {
            let signs: Vec<_> = (0..d.of(0.0, 4.0) as usize)
                .map(|_| d.far(0.02, 1500.0))
                .collect();
            t.again(&mut l, d.far(1.0, 60.0), &signs);
            all = t.watch(&mut l, t.change + Duration::days(20));
        }
        let wrong = wrong.or_else(|| untrue(&t, &l, &all));
        if runs == 1 {
            let clock = &l.clock;
            let own = t
                .lines
                .iter()
                .filter(|l| [SAYS, QUIET].contains(&l.text.as_str()));
            let own: Vec<_> = own
                .map(|l| (l.written, l.says - l.written, l.comes))
                .collect();
            println!("{own:#?}\n{:#?}", t.signs);
            let new = |l: &&Line| l.worker == Some("mail") && l.level == LogLevel::Error;
            let new: Vec<_> = t
                .lines
                .iter()
                .filter(new)
                .map(|l| (l.says, l.comes))
                .collect();
            println!("mail {new:?}");
            println!("{}\n{clock:?}\n{:#?}\n{all:#?}", t.told(), Sign::all(&l));
        }
        let first = all.first().map(|v| v.1.state);
        let why = wrong.map(|why| (seed, format!("{why}\n    {}", t.told())));
        (why, first, all.last().map(|v| v.1.state))
    };
    let all: Vec<Told> = std::thread::scope(|s| {
        let some = |n| {
            s.spawn(move || {
                (from + n..from + runs)
                    .step_by(threads as usize)
                    .map(one)
                    .collect::<Vec<_>>()
            })
        };
        let all: Vec<_> = (0..threads).map(some).collect();
        all.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    let mut wrong: Vec<_> = all.iter().filter_map(|r| r.0.clone()).collect();
    wrong.sort();
    let all_of = [
        VerifyState::NotSeen,
        VerifyState::CameBack,
        VerifyState::NotKnown,
    ];
    let share = |of, which: fn(&Told) -> Option<VerifyState>| {
        all.iter().filter(|r| which(r) == Some(of)).count() as f64 / all.len() as f64
    };
    let told = all_of.map(|of| (of, share(of, |r| r.1), share(of, |r| r.2)));
    println!("{runs} days, first and last: {told:?}");
    // What was wrong, by the first words that have no number.
    let mut kinds = BTreeMap::<String, usize>::new();
    for (_, why) in &wrong {
        let words = why
            .split(' ')
            .filter(|w| !w.contains(|c: char| c.is_ascii_digit()));
        *kinds
            .entry(words.take(9).collect::<Vec<_>>().join(" "))
            .or_default() += 1;
    }
    println!("{kinds:#?}");
    let some: Vec<String> = wrong
        .iter()
        .take(12)
        .map(|w| format!("{} {}", w.0, w.1))
        .collect();
    assert!(
        wrong.is_empty(),
        "{} days:\n{}",
        wrong.len(),
        some.join("\n")
    );
    // It says something: a day that is always "not known" would pass.
    assert!(told[0].2 > 0.4 && told[1].2 > 0.1, "{told:?}");
}
