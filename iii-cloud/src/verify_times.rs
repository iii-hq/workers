//! The looks of `verify.rs` over made-up days: a clock that moves by itself, a log that comes late or whose clocks are
//! wrong, requests that are counted as iii cloud counts them, versions and values that take each other's place.

use std::sync::Mutex;

use futures_util::FutureExt;

use super::*;
use crate::moment::{
    HealthEvent, MomentLine, MomentRequest, Part, TrafficPoint, TrafficSeen, WorkerHealth, sum,
};
use crate::said::{Capped, Sample, Whole};
use crate::seen::SeenRequests;

type At = DateTime<Utc>;

const ORDERS: &str = "orders";
const SAYS: &str = "no label for the parcel: the printer has no ink";
const QUIET: &str = "a parcel left without its label";

fn at(minutes: f64) -> At {
    let day = time("2026-12-01T08:00:00.000Z").unwrap();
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

/// An environment and all that happens there. Version 42 has the problem.
#[derive(Debug)]
struct Town {
    now: Mutex<At>,
    of: Of,
    live: At,
    start: At,
    change: At,
    /// Every time the problem is there.
    signs: Vec<At>,
    lines: Vec<Line>,
    /// When, and whether it failed.
    requests: Vec<(At, bool)>,
    events: Vec<(At, &'static str, Option<&'static str>)>,
    /// What serves from when on, and the value of POOL_SIZE.
    versions: Vec<(At, u64)>,
    values: Vec<(At, &'static str)>,
    down: Vec<(At, At)>,
    /// How late the log is, in seconds; and by how many minutes the clock is off that the problem is said with.
    late: f64,
    off: f64,
    /// The worker is away: nothing looks.
    away: Option<(At, At)>,
    /// The seconds iii cloud counts at, after each 5 minutes.
    phase: i64,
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
            signs: vec![],
            lines: vec![],
            requests: vec![],
            events: vec![],
            versions: vec![(live - mins(600.0), 41), (live, 42), (change, 43)],
            values: vec![],
            down: vec![],
            late: 5.0,
            off: 0.0,
            away: None,
            phase: 140,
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
            Of::Restart => self.events.push((at, "restart", Some(ORDERS))),
            _ => self.lines.push(Line {
                level: LogLevel::Error,
                ..self.line(at, SAYS)
            }),
        }
        if self.of == Of::Asked {
            self.requests.push((at, true));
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

    fn version(&self, at: At) -> (At, u64) {
        *self.versions.iter().rfind(|v| v.0 <= at).unwrap()
    }

    /// As iii cloud counts: what came between two readings is spread evenly over the time between them, in parts of 5
    /// minutes; in parts of an hour when it is asked for more than a day.
    fn count(&self, window: Span, now: At) -> Counted {
        let step = if now - window.0 > Duration::hours(24) {
            3600
        } else {
            300
        };
        let last = (now.timestamp() - self.phase).div_euclid(300) * 300 + self.phase;
        let mut parts = std::collections::BTreeMap::<i64, (f64, f64)>::new();
        let mut from = last;
        while from > window.0.timestamp() - 3600 {
            from -= 300;
            let to = from + 300;
            let own = self
                .requests
                .iter()
                .filter(|r| (from..to).contains(&r.0.timestamp()));
            let (all, bad) = own.fold((0.0, 0.0), |(a, b), r| {
                (a + 1.0, b + f64::from(u8::from(r.1)))
            });
            let cut = to.div_euclid(step) * step;
            for (a, b) in [(from, cut.clamp(from, to)), (cut.clamp(from, to), to)] {
                if a < b {
                    let share = (b - a) as f64 / 300.0;
                    let part = parts.entry(a.div_euclid(step) * step).or_default();
                    *part = (part.0 + all * share, part.1 + bad * share);
                }
            }
        }
        let time = |t: i64| DateTime::from_timestamp(t, 0).unwrap();
        let part = |(start, (requests, errors)): (i64, (f64, f64))| Part {
            at: time(start),
            requests,
            errors,
        };
        let within = |b: &(i64, _)| time(b.0 + step) > window.0 && time(b.0) <= window.1;
        Counted {
            as_of: Some(time(last)),
            step: Duration::seconds(step),
            parts: parts.into_iter().filter(within).map(part).collect(),
        }
    }

    fn groups(&self, window: Span, now: At, is: impl Fn(&Line) -> bool) -> (usize, Vec<SaidGroup>) {
        let own = self.lines.iter();
        let own =
            own.filter(|l| l.comes <= now && l.says >= window.0 && l.says < window.1 && is(l));
        let own: Vec<&Line> = own.collect();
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
        let events = self.events.iter().filter(|e| e.0 >= from && e.0 < to);
        Evidence {
            from: stamp(from),
            to: stamp(to),
            health: Some("ready".into()),
            serving: Some(serving),
            events: events.map(event).collect(),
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
        self.versions.retain(|v| v.1 != 44);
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
    async fn health(&self, window: Span) -> Res<Health> {
        let now = self.read()?;
        // It looks once a minute.
        let checked = DateTime::from_timestamp(now.timestamp().div_euclid(60) * 60, 0).unwrap();
        let down = self.is_down(checked);
        let events = self.events.iter();
        let events = events.filter(|e| e.0 >= window.0 && e.0 < window.1.min(checked));
        let worker = |name: &str| WorkerHealth {
            group: "web".into(),
            worker: name.into(),
            ready: !down,
            restarts: 0,
            crashloop: false,
        };
        let all = vec![worker(ORDERS), worker("mail")];
        Ok(Health {
            status: Some(if down { "down" } else { "ready" }.into()),
            engine: Some("ready".into()),
            checked_at: Some(checked),
            workers: all.iter().filter(|w| !w.ready).cloned().collect(),
            all,
            events: events.map(event).collect(),
            details: vec![],
        })
    }
    async fn serves(&self) -> Res<Option<Version>> {
        let (since, number) = self.version(self.read()?);
        // A value brings no version.
        let number = if number == 43 && !self.values.is_empty() {
            42
        } else {
            number
        };
        Ok(Some(version(since, number)))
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
            waiting: 0,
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
            out += &format!(", {} left {}, {} failed", q.out, q.name, q.failed);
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
    let next = v.next_look_at.as_deref().map(minutes);
    out + &next.map_or(String::new(), |next| format!(" Next: {next}."))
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
            new(Of::Requests).with(|t| t.sign(at(63.0))),
        ),
        (
            "requests alone, and as many fail again",
            new(Of::Requests).with(|t| (61..75).step_by(3).for_each(|m| t.sign(at(m.into())))),
        ),
        (
            "other requests still fail",
            new(Of::Line).with(|t| {
                let bad = [30.0, 50.0, 62.0, 64.0, 65.0].map(|m| (at(m), true));
                t.requests.extend(bad);
            }),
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
    t.phase = d.of(0.0, 300.0) as i64;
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
    while when < change {
        t.sign(at(when));
        when += every * d.of(0.3, 1.7);
    }
    if d.one_in(2.0) {
        for _ in 0..d.of(1.0, 5.0) as usize {
            t.sign(at(change + d.far(0.02, 1700.0)));
        }
    }
    // The value is what was changed; it may change again, and another version may come.
    if d.one_in(4.0) {
        t.values.push((at(change - 0.2), "20"));
    }
    if d.one_in(5.0) {
        let when = at(change + d.far(0.1, 1500.0));
        match t.values.is_empty() {
            true => t.versions.push((when, 44)),
            false => t.values.push((when, "5")),
        }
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
    }
    if d.one_in(10.0) {
        let from = change + d.far(0.01, 100.0);
        t.away = Some((at(from), at(from + d.far(1.0, 300.0))));
    }
    if d.one_in(6.0) {
        t.fails = d.of(3.0, 30.0) as u64;
    }
    t.lines.sort_by_key(|l| l.says);
    t.requests.sort_by_key(|r| r.0);
    t.events.sort_by_key(|e| e.0);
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
            ..
        } = self;
        let (lines, requests) = (self.lines.len(), self.requests.len());
        format!(
            "{of:?} at {change}, again after {again:?} s, log {late:.0} s late, its clock {off:.1} min off, away {away:?}, {lines} lines ({most} read), {requests} requests, 1 in {fails} fails, {:?} {values:?} down {down:?}",
            &versions[2..]
        )
    }
}

/// What is not true of what was said at each look. `not_seen` is about all of the time from `from` to `to`: the problem
/// was not there, what was changed served, and the numbers are of the time they name.
fn untrue(t: &Town, l: &Live, all: &[(At, Verify)]) -> Option<String> {
    let mut seen_to: Option<At> = None;
    for (now, v) in all {
        let told = v
            .seen
            .as_ref()
            .map(|s| (time(&s.from).unwrap(), time(&s.to).unwrap()));
        if let Some((from, to)) = told {
            if from >= to || from < t.change || to > *now {
                return Some(format!("a time that can't be: {from} {to}"));
            }
            if let Some(wrong) = v
                .seen
                .as_ref()
                .unwrap()
                .requests
                .as_ref()
                .and_then(|r| miscounted(t, r))
            {
                return Some(wrong);
            }
        }
        if v.state == VerifyState::CameBack {
            // Or it is down; or what fails now is worse than before.
            let there = t.signs.iter().any(|s| *s >= t.change) || t.down.iter().any(|d| d.0 < *now);
            let sure = t.lines.iter().all(|l| l.says <= l.written);
            return (!there && sure).then(|| "it came back, and was never there".into());
        }
        if v.state != VerifyState::NotSeen {
            continue;
        }
        let Some((from, to)) = told else {
            return Some("not seen, and not when".into());
        };
        if v.note.is_some() {
            return Some("not seen, with a note".into());
        }
        // A look that could not be done leaves what was said.
        if seen_to == Some(to) {
            continue;
        }
        let taken = t
            .versions
            .iter()
            .find(|x| [44, 59].contains(&x.1))
            .map(|x| x.0);
        let taken = taken.or(t.values.get(1).map(|v| v.0));
        if taken.is_some_and(|at| at < to) {
            return Some("another took its place before that".into());
        }
        // What came later than the log ever showed that it does is looked for again for two hours.
        let late = t
            .lines
            .iter()
            .map(|l| l.comes - l.written)
            .min()
            .unwrap_or(Duration::zero());
        let known = seen_to.map(|to| to - Duration::hours(2));
        let missed = t
            .signs
            .iter()
            .filter(|s| **s >= from && **s < to)
            .find(|s| {
                let line = t
                    .lines
                    .iter()
                    .find(|l| l.written == **s && (l.text == SAYS || l.text == QUIET));
                // The limits of a clock that is wrong: how often it was said before the change could not be counted, or it
                // says a time when something else served already.
                let after = |l: &Line| taken.is_some_and(|at| l.says >= at);
                if t.off != 0.0 && line.is_some_and(|x| l.clock.before.is_none() || after(x)) {
                    return false;
                }
                line.is_none_or(|l| match l.comes <= *now {
                    true => known.is_none_or(|known| l.says >= known),
                    false => l.comes - l.written <= late.max(Duration::seconds(30)),
                })
            });
        if let Some(s) = missed {
            return Some(format!(
                "not seen from {from} to {to} (looked at {now}), and it was there at {s}"
            ));
        }
        seen_to = Some(to);
    }
    None
}

/// The requests are those of the time it names, but for what iii cloud spreads over the first and the last part.
fn miscounted(t: &Town, r: &SeenRequests) -> Option<String> {
    let (from, to) = (time(&r.from).unwrap(), time(&r.to).unwrap());
    let of = |from: At, to: At, bad: bool| {
        let own = t
            .requests
            .iter()
            .filter(|x| x.0 >= from && x.0 < to && (x.1 || !bad));
        own.count() as u64
    };
    let around = mins(5.0);
    let wrong = r.counted > of(from - around, to + around, false)
        || r.counted + 1 < of(from + around, to, false)
        || r.failed > of((from - around).max(t.change), to + around, true)
        || r.failed == 0 && of(from, to, true) > 0
        || from < t.change;
    wrong.then(|| {
        format!(
            "{r:?}: {} came, {} failed",
            of(from, to, false),
            of(from, to, true)
        )
    })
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
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get() as u64);
    let one = |seed: u64| {
        let mut t = day(seed);
        let mut l = t.handoff();
        let mut all = t.watch(&mut l, t.change + mins(1700.0));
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
            all = t.watch(&mut l, t.change + mins(1500.0));
        }
        let wrong = wrong.or_else(|| untrue(&t, &l, &all));
        if runs == 1 {
            let clock = &l.clock;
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
