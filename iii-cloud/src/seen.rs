//! What is said of a problem that is looked for after a change. Nobody can see that it is gone, so that is never said:
//! `not_seen` takes only what makes "not seen from `from` to `to`" true. It runs, what serves is what was changed, and
//! the problem was looked for in all of that time and isn't there. Everything else that a person should weigh is a
//! doubt: a fact, with its numbers.
//!
//! Nothing is read here: `verify.rs` reads.

use chrono::{DateTime, Duration, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::counts::{Counts, fails_again, nearly_all};
use crate::error::CloudError;
use crate::moment::{self, Flow, HealthEvent, Moment, stamp, time};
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

/// The requests that iii cloud surely counted after the change. It counts every 5 minutes, and tells a count a little
/// later: `from` is up to 15 minutes after the change, and `to` 5 to 10 minutes before the last look.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SeenRequests {
    pub counted: u64,
    /// Of those, answered with a 5xx.
    pub failed: u64,
    pub from: String,
    pub to: String,
    /// When the last of them failed, to the 5 or 15 minutes that iii cloud tells them in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_failed_at: Option<String>,
    /// The hour before the version that had the problem went live, or two when that is a day ago. Absent when that is not
    /// known.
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
    /// One or two sentences, ready to show: in the past, with when it was so. In `new_error` they quote the log: an agent
    /// gets them without its words.
    pub text: String,
}

/// In the order they are told in. The second, third and fourth are worked out from `seen` when it is answered, so they
/// go once it was watched for long enough. The last is of the newest look, and so is what waits in a queue. The others
/// are of the first watch, and stay as they were then.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DoubtKind {
    /// Another version, or another value, took the place of what the agent changed: it is not looked at any more.
    Replaced,
    /// It took longer to show than it was looked at now.
    TookLonger,
    /// It shows so seldom that it may only not have shown yet, or it had stopped before the change.
    Rare,
    /// Requests failed, or messages of its queue did or wait.
    StillFailing,
    /// Requests failed in the minutes that can't be put before or after the change.
    Around,
    /// The log says an error that it did not say before the first change, or says one ten times as often. Any worker's.
    NewError,
    /// Something restarted, and the agent did not ask for it; or another worker is not ready.
    Restarted,
    /// The newest line of the log is old: it comes late, or nothing was written for a while.
    LateLog,
}

/// iii cloud counts the requests this often, and tells them after that.
pub(crate) const COUNTS_MINUTES: i64 = 5;
/// Nobody waits longer than this for the first watch.
pub(crate) const MOST_MINUTES: i64 = 30;
/// So many hours after the change it is looked for again. What is seen ends with the first day: the last look is for the
/// lines that came late.
pub(crate) const HOURS: [u64; 7] = [1, 2, 4, 8, 16, DAY_HOURS, DAY_HOURS + 2];
pub(crate) const DAY_HOURS: u64 = 24;

/// What the agent hears of a `came_back`, before what was seen.
const BACK: &str = "The problem is back.";
pub(crate) const WORSE: &str = "It is not well after your change.";

// All that is told of a look is kept, and read long after it: it is in the past, and says when it was so. These begin
// with that ("12 minutes after the change, ").
const NOT_ASKED: &str = "iii cloud had not been asked yet.";
const NOT_LOOKED: &str = "iii cloud had not looked whether it still ran.";
const NOT_COUNTED: &str = "iii cloud had not counted the requests for long enough.";
const NOT_WRITTEN: &str = "the log had nothing that was written since.";
// And these have it.
pub(crate) const NOT_SAID: &str =
    "iii cloud did not say which version served when this was changed.";
const STILL_FAIL: &str = "Requests failed after the change, and iii cloud did not say whether it was for the same reason.";
/// Before the words of the log.
const QUOTE: &str = ": “";

/// Why something is not known.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Missing {
    pub why: String,
    /// It may be known a little later.
    pub later: bool,
    /// `why` says when that was. Else it goes on from it.
    pub dated: bool,
}

impl Missing {
    pub fn dated(self) -> Self {
        let dated = true;
        Self { dated, ..self }
    }
}

pub(crate) type Fact<T> = Result<T, Missing>;

pub(crate) fn later(why: impl Into<String>) -> Missing {
    let (why, later, dated) = (why.into(), true, false);
    Missing { why, later, dated }
}

pub(crate) fn never(why: impl Into<String>) -> Missing {
    let (why, later, dated) = (why.into(), false, false);
    Missing { why, later, dated }
}

pub(crate) fn unread(e: CloudError) -> Missing {
    later(not_read(&e))
}

fn need(there: bool, or: Missing) -> Fact<()> {
    if there { Ok(()) } else { Err(or) }
}

type At = DateTime<Utc>;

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

    /// From `from`, after the change, to `to`. iii cloud keeps an hour of it, and when one last failed for good.
    pub fn since(self, from: At, to: At) -> SeenQueue {
        let new = |at: At| at >= from && at < to;
        let minutes: Vec<_> = self.minutes.iter().filter(|m| new(m.at)).collect();
        let tries: u64 = minutes.iter().map(|m| m.failed_tries).sum();
        let last = self.last_failed_at.filter(|at| new(*at));
        // One may have failed before that hour.
        let kept = minutes.first().map_or(from, |m| m.at);
        SeenQueue {
            from: stamp(last.map_or(kept, |last| last.min(kept))),
            to: stamp(to),
            out: minutes.iter().map(|m| m.out).sum(),
            failed: tries.max(u64::from(last.is_some())),
            waiting: self.waiting + self.retrying,
            name: self.name,
        }
    }
}

/// How often it was there again (`least`: at least so often), and when first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Times {
    pub count: u64,
    pub least: bool,
    pub first: Option<At>,
}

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
    /// It is one of the first watch.
    pub first: bool,
    /// What the looks before this one saw: this one only goes on from it.
    pub before: Option<&'a Seen>,
    /// When the change served.
    pub since: At,
    /// The time that is looked at. `to` is as far as the log has come, or a little before something took its place.
    pub from: At,
    pub to: At,
    /// This look is for the time until then.
    pub goal: At,
    /// Now, or when something took its place: all that is read is from before that.
    pub until: At,
    /// When it is, whatever took its place.
    pub now: At,
    /// What restarted is asked for from here on.
    pub begins: At,
    pub health: Fact<moment::Health>,
    /// What was changed is what serves. Not when something took its place: what, and when.
    pub serves: Fact<()>,
    pub replaced: Option<(String, At)>,
    pub counts: Fact<Counts>,
    /// The queues that failed with the problem, when no request did.
    pub queues: Vec<SeenQueue>,
    /// How often what the problem is about restarted since the last look, and when first. Only when that is the problem.
    pub again: Fact<Option<Times>>,
    /// The log says the problem again.
    pub said: Option<Times>,
    /// It doesn't, and would have been heard: whether every line was read.
    pub silent: Fact<bool>,
    /// How old its newest line is, or that it has none since the change. None: not read.
    pub newest: Option<Option<Duration>>,
    /// An older one than this is told.
    pub old: Duration,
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

    /// `when` it was looked for: "12 minutes after the change".
    pub fn not_known(Missing { why, later, dated }: Missing, when: &str) -> Self {
        let state = VerifyState::NotKnown;
        let note = match dated {
            true => why,
            false => format!("{}, {why}", begins(when)),
        };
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
            first: true,
            before: None,
            since,
            from: since,
            to: since,
            goal: until,
            until: since,
            now: since,
            begins: since,
            health: Err(later(NOT_ASKED)),
            serves: Err(later(NOT_ASKED)),
            replaced: None,
            counts: Err(later(NOT_ASKED)),
            queues: vec![],
            again: Err(later(NOT_ASKED)),
            said: None,
            silent: Err(later(NOT_ASKED)),
            newest: None,
            old: Duration::minutes(1),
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
            Err(missing) => Verdict::not_known(missing, &after(self.now - self.since)),
        })
    }

    /// The problem is there again: the log says it, what it is about restarted when that was the problem, as many requests
    /// fail when those are all that showed it, or the worker it is about is not ready. What anything else does is a doubt.
    fn back(&self) -> Option<Verdict> {
        // Nobody knows whether it was with what was changed.
        self.serves.as_ref().ok()?;
        for (what, times) in [
            ("The log said the same", self.said.as_ref()),
            (
                "It restarted",
                self.again.as_ref().ok().and_then(Option::as_ref),
            ),
        ] {
            if let Some(times) = times {
                let note = format!("{what} {}.", self.times(times));
                return Some(Verdict::back(BACK, note, times.first));
            }
        }
        if let Ok(c) = &self.counts
            && let (Some(with), Some((_, _, all)), true) =
                (self.sign.failed, c.since, self.sign.requests_alone())
            // Of those from before it nothing may be known: then only nearly all of them are it for sure.
            && match c.before {
                Some(before) => fails_again(with, before, c.new.0),
                None => c.asked && nearly_all(all),
            }
        {
            let (failed, came) = if c.before.is_some() { c.new.0 } else { all };
            // Those since the look before this one.
            let last = match self.before {
                Some(_) if c.before.is_some() => "the last ",
                _ => "",
            };
            let when = begins(&after(self.now - self.since));
            let note = format!("{when}, {failed} of {last}{came} requests had failed.");
            return Some(Verdict::back(BACK, note, c.new.1));
        }
        // Of what took its place nothing is asked, and a later look is about the problem only.
        if self.replaced.is_some() || !self.first {
            return None;
        }
        // It may be starting.
        self.unready().map(|what| Verdict {
            later: true,
            ..Verdict::back(WORSE, what, None)
        })
    }

    /// `once, 2 minutes after the change`, `3 times between 57 and 60 minutes after the change`.
    fn times(&self, times: &Times) -> String {
        let Times {
            count,
            least,
            first,
        } = times;
        let least = if *least { "at least " } else { "" };
        // Its clock may be ahead of the look.
        let first = first.map(|at| at.min(self.until));
        // The looks before didn't see it.
        let looked = self.before.and_then(|b| time(&b.to));
        let from = first.or(looked).unwrap_or(self.since) - self.since;
        let when = match (count, first) {
            (1, Some(_)) => format!(", {}", after(from)),
            _ => format!(" {}", between(from, self.until - self.since)),
        };
        format!("{least}{}{when}", often(*count))
    }

    /// How long after the change iii cloud looked how its workers are.
    fn checked(&self) -> Duration {
        let checked = self.health.as_ref().ok().and_then(|h| h.checked_at);
        checked.unwrap_or(self.until) - self.since
    }

    /// The workers the problem is about are not ready; when iii cloud has none of those, all of it is down and was not.
    fn unready(&self) -> Option<String> {
        let health = self.health.as_ref().ok()?;
        let own = self.sign.workers(self.m);
        let listed = |w: &moment::WorkerHealth| own.contains(&Some(w.worker.clone()));
        if !health.all.iter().any(listed) {
            let down = |status: &Option<String>| status.as_deref() == Some("down");
            let fell = down(&health.status) && !down(&self.then.health);
            return fell.then(|| format!("iii cloud said it was down {}.", after(self.checked())));
        }
        let names: Vec<&str> = self.ill(true).collect();
        let when = after(self.checked());
        (!names.is_empty()).then(|| format!("{} not ready {when}.", were(&names)))
    }

    /// The workers that are not ready: those the problem is about, or the others.
    fn ill(&self, own: bool) -> impl Iterator<Item = &str> {
        let workers = self.sign.workers(self.m);
        let about = move |w: &moment::WorkerHealth| {
            workers.contains(&Some(w.worker.clone()))
                && self.m.group.as_ref().is_none_or(|g| *g == w.group)
        };
        let all = self.health.iter().flat_map(|h| &h.all);
        let ill = all.filter(move |w| !w.ready && about(w) == own);
        ill.map(|w| w.worker.as_str())
    }

    /// What `not_seen` takes: it runs, what was changed serves, and the problem was looked for in all of the time. Or the
    /// first of it that is missing.
    fn looked(&self) -> Fact<()> {
        self.runs()?;
        self.serves.clone()?;
        if let (Some((what, _)), None) = (&self.replaced, self.span()) {
            return Err(never(format!("Before it could be looked at, {what}.")).dated());
        }
        self.again.clone()?;
        if self.sign.requests_alone() {
            // iii cloud has no path of a request that failed: one of them may be it.
            let counts = self.counts.as_ref().map_err(Missing::clone)?;
            counts.since.ok_or_else(|| later(NOT_COUNTED))?;
            let failed = self.requests().is_some_and(|r| r.failed > 0);
            need(!failed, later(STILL_FAIL).dated())?;
        } else if self.sign.is_said() {
            self.silent.clone()?;
        }
        need(self.span().is_some(), later(NOT_WRITTEN))
    }

    /// Whether it runs, with the worker the problem is about.
    pub fn runs(&self) -> Fact<()> {
        if self.replaced.is_some() {
            return Ok(());
        }
        let health = self.health.as_ref().map_err(Missing::clone)?;
        let is = |word: &Option<String>, what| word.as_deref() == Some(what);
        let up = !is(&health.status, "down") && health.status.is_some();
        // iii cloud may have looked a while before.
        let when = after(self.checked());
        let so = |what: &str| later(format!("{what} {when}.")).dated();
        let stopped = format!("Nothing ran there {when}: it was stopped.");
        need(!is(&health.status, "stopped"), later(stopped).dated())?;
        need(up, so("iii cloud did not say that it was up"))?;
        need(is(&health.engine, "ready"), so("Its engine was not ready"))?;
        need(health.checked_at >= Some(self.goal), later(NOT_LOOKED))?;
        for worker in self.sign.workers(self.m) {
            let of = |w: &&moment::WorkerHealth| {
                self.m.group.as_ref().is_none_or(|g| *g == w.group)
                    && worker.as_ref().is_none_or(|x| *x == w.worker)
            };
            let name = worker.as_deref().unwrap_or("What it was about");
            // Of one that is not ready the first watch tells.
            let there = health.all.iter().any(|w| of(&w));
            need(there, so(&format!("{name} did not run there")))?;
        }
        Ok(())
    }

    /// The time the problem was looked for in, without a gap. Of requests alone, the time iii cloud counted.
    fn span(&self) -> Option<(At, At)> {
        let mut to = self.to;
        // What restarted after iii cloud last looked is not told yet.
        let checked = self.health.as_ref().ok().and_then(|h| h.checked_at);
        if let (false, Some(checked)) = (self.sign.restarted.is_empty(), checked) {
            to = to.min(checked);
        }
        let mut from = self.from;
        if self.sign.requests_alone() {
            let (first, last, _) = self.counts.as_ref().ok()?.since?;
            (from, to) = (first, to.min(last));
        }
        // The looks before saw the time until then.
        if let Some((old, until)) = self.before.and_then(|b| time(&b.from).zip(time(&b.to)))
            && from <= until
        {
            (from, to) = (old, to.max(until));
        }
        (from < to).then_some((from, to))
    }

    /// What was seen, each only when it was read.
    pub fn seen(&self) -> Option<Seen> {
        let (from, to) = self.span()?;
        Some(Seen {
            from: stamp(from),
            to: stamp(to),
            requests: self.requests(),
            queue: self.queue(),
            log: self
                .silent
                .as_ref()
                .ok()
                .map(|whole| SeenLog { whole: *whole }),
        })
    }

    /// The requests since the change; as the look before had them when no more were counted for sure. In shorter parts there
    /// may be fewer: the last of the longer ones went on after the time that was told.
    pub fn requests(&self) -> Option<SeenRequests> {
        let known = self.before.and_then(|b| b.requests.clone());
        let new = self.counts.as_ref().ok().and_then(|c| {
            let (from, to, (failed, counted)) = c.since?;
            let of = |(failed, counted)| RequestsBefore { counted, failed };
            Some(SeenRequests {
                counted,
                failed,
                from: stamp(from),
                to: stamp(to),
                last_failed_at: c.last_failed_at.filter(|_| failed > 0).map(stamp),
                before: c.before.map(of),
            })
        });
        let later = |new: &SeenRequests| {
            known.as_ref().is_none_or(|k| {
                time(&k.to) < time(&new.to) && k.counted <= new.counted && k.failed <= new.failed
            })
        };
        new.filter(later).or(known)
    }

    /// Of more than one, the one that tells most: that failed, or that did least. What failed by the look before stays.
    pub fn queue(&self) -> Option<SeenQueue> {
        let told = |q: &&SeenQueue| (std::cmp::Reverse(q.failed), q.out);
        let new = self.queues.iter().min_by_key(told).cloned();
        let known = self.before.and_then(|b| b.queue.clone());
        let failed = known
            .clone()
            .filter(|k| k.failed > 0 && new.as_ref().is_none_or(|n| n.failed == 0));
        let waiting = new.as_ref().map(|n| n.waiting);
        let failed = failed.map(|k| SeenQueue {
            waiting: waiting.unwrap_or(k.waiting),
            ..k
        });
        failed.or(new).or(known)
    }

    /// What the first watch saw beside the problem, for a person to weigh. Nobody looks at it again, and it is told for a
    /// day and longer: so each says until when it was so.
    pub fn doubts(&self) -> Vec<Doubt> {
        let mut out: Vec<Doubt> = self.around().into_iter().collect();
        let mut say = |kind, text| out.push(Doubt { kind, text });
        if let Some(e) = &self.new {
            say(DoubtKind::NewError, e.told(self.until - self.since));
        }
        let was = |who: &str, is: &dyn Fn(&moment::WorkerHealth) -> bool| {
            self.then.workers.iter().any(|w| w.worker == who && is(w))
        };
        // Not all of a long list is told.
        let health = self.health.as_ref().ok();
        let cut = health.is_some_and(|h| {
            h.events.len() >= moment::EVENTS_MAX || h.listed_from > Some(self.begins)
        });
        let least = if cut { "at least " } else { "" };
        let looked = self.checked().min(self.until - self.since);
        for (who, all) in self.restarted() {
            let told = match all.as_slice() {
                [Some(at)] if !cut => format!("{who} restarted {}.", after(*at - self.since)),
                all => format!(
                    "{who} restarted {least}{} {}.",
                    often(all.len() as u64),
                    in_the_first(looked)
                ),
            };
            let more = match was(who, &|w| w.restarts > 0) {
                true => " It did before the change too.",
                false => "",
            };
            say(DoubtKind::Restarted, format!("{told}{more}"));
        }
        if self.replaced.is_none() {
            let (old, new): (Vec<_>, Vec<_>) =
                self.ill(false).partition(|who| was(who, &|w| !w.ready));
            for (names, more) in [(new, ""), (old, ", as before it")] {
                if !names.is_empty() {
                    let text = format!("{} not ready {}{more}.", were(&names), after(looked));
                    say(DoubtKind::Restarted, text);
                }
            }
        }
        out.extend(self.waiting());
        out.extend(self.late_log());
        out
    }

    /// The messages of its queue that wait, when that was read at this look.
    pub fn waiting(&self) -> Option<Doubt> {
        let read = !self.queues.is_empty();
        let SeenQueue { name, waiting, .. } = self.queue().filter(|_| read)?;
        let wait = match waiting {
            0 => return None,
            1 => "message waited",
            _ => "messages waited",
        };
        let when = after(self.now - self.since);
        Some(Doubt {
            kind: DoubtKind::StillFailing,
            text: format!("{waiting} {wait} for {name} {when}."),
        })
    }

    /// What an agent hears beside that it came back: what another did, without the words of the log.
    pub fn facts(&self) -> String {
        let other = |d: &Doubt| matches!(d.kind, DoubtKind::NewError | DoubtKind::Restarted);
        let all = self.doubts().into_iter().filter(other);
        all.map(|d| format!(" {}", d.for_agent().text)).collect()
    }

    /// The requests that failed around the change.
    pub fn around(&self) -> Option<Doubt> {
        let ((failed @ 1.., of), long) = self.counts.as_ref().ok()?.around else {
            return None;
        };
        let minutes = long.num_minutes();
        Some(Doubt {
            kind: DoubtKind::Around,
            text: format!(
                "{failed} of {of} requests failed in the {minutes} minutes around the change."
            ),
        })
    }

    /// It is not heard any more, or late.
    pub fn late_log(&self) -> Option<Doubt> {
        let of = self.of_whom();
        Some(self.heard(match self.newest? {
            _ if self.sign.requests_alone() => return None,
            // Lines may come later: this is what the log had, not what was written.
            None => format!("the log had no line{of} newer than 30 seconds after it"),
            Some(age) if age > self.old => {
                format!("the newest line{of} in the log was {} old", long(age))
            }
            Some(_) => return None,
        }))
    }

    /// ` of orders`, or nothing when it is about no worker.
    fn of_whom(&self) -> String {
        let of = self.m.worker.as_ref();
        of.map_or(String::new(), |worker| format!(" of {worker}"))
    }

    fn heard(&self, what: String) -> Doubt {
        let when = begins(&after(self.now - self.since));
        Doubt {
            kind: DoubtKind::LateLog,
            text: format!("{when}, {what}."),
        }
    }

    /// It was late or silent at the look before this one, and now nobody could ask.
    pub fn not_heard(&self) -> Doubt {
        let of = self.of_whom();
        self.heard(format!("the newest line{of} in the log could not be read"))
    }

    /// What restarted by itself, and when.
    fn restarted(&self) -> Vec<(&str, Vec<Option<At>>)> {
        let mut told: Vec<(&str, Vec<Option<At>>)> = vec![];
        let events = self.health.iter().flat_map(|h| &h.events);
        for x in events.filter(|x| is_restart(x) || x.kind == "engine_restart") {
            let what = match x.kind.as_str() {
                "engine_restart" => "The engine",
                _ => {
                    let of = x.worker.as_deref().or(x.group.as_deref());
                    of.unwrap_or("Something there")
                }
            };
            match told.iter_mut().find(|t| t.0 == what) {
                Some(t) => t.1.push(time(&x.at)),
                None => told.push((what, vec![time(&x.at)])),
            }
        }
        told
    }
}

/// It was watched for twice as long as it took to show, and it would have shown again.
pub(crate) fn enough(sign: &Sign, seen: &Seen, since: At) -> bool {
    let watched = time(&seen.from)
        .zip(time(&seen.to))
        .map(|(from, to)| to - from);
    let weighed = weighed(sign, seen, since);
    // Nobody knows yet whether as many came as it takes.
    if sign.failing().is_some() && seen.requests.is_none() {
        return false;
    }
    sign.took.is_some_and(|took| watched >= Some(took * 2))
        && weighed.iter().all(|d| d.kind != DoubtKind::Rare)
}

/// What the numbers of `seen` say beside those of the time when the problem was there. `since`: the change.
pub(crate) fn weighed(sign: &Sign, seen: &Seen, since: At) -> Vec<Doubt> {
    use DoubtKind::*;
    let mut out = vec![];
    let mut say = |kind, text| out.push(Doubt { kind, text });
    let watched = time(&seen.to)
        .zip(time(&seen.from))
        .map(|(to, from)| to - from);
    match sign.took {
        Some(took) if Some(took) > watched => {
            say(TookLonger, format!("It took up to {} to show.", long(took)));
        }
        None => say(
            TookLonger,
            "How long it took to show could not be told.".into(),
        ),
        _ => (),
    }
    let once = sign.once && sign.took.is_none_or(|took| Some(took * 2) > watched);
    if once {
        say(Rare, "It was said once in the time you pointed at.".into());
    }
    let short = |long: &Duration| Some(*long * 2) > watched;
    // Two hours are asked for.
    if sign.gap.is_none() && short(&Duration::hours(2)) {
        say(
            Rare,
            "When it last showed before the change could not be told.".into(),
        );
    }
    match (sign.gap.filter(short), sign.every.filter(short)) {
        (Some(gap), every) if every.is_none_or(|every| gap > every) => {
            say(
                Rare,
                format!("It hadn't shown for {} before the change.", long(gap)),
            );
        }
        (_, Some(every)) if !once => {
            say(
                Rare,
                format!("Before, it could go {} without showing.", long(every)),
            );
        }
        _ => (),
    }
    let requests = seen.requests.as_ref();
    let (failed, came) = requests.map_or((0, 0), |r| (r.failed, r.counted));
    let until = |at: &str| time(at).map_or(watched.unwrap_or_default(), |at| at - since);
    if let (Some((e, r)), Some(of)) = (sign.failing(), requests)
        // Three would be expected to fail.
        && u128::from(came) * u128::from(e) < 3 * u128::from(r)
    {
        let by = after(until(&of.to));
        say(
            Rare,
            format!("Before, {e} of {r} requests failed; {came} came by {by}."),
        );
    }
    if let Some(r) = requests.filter(|r| r.failed > 0) {
        let last = r.last_failed_at.as_deref().and_then(time);
        let last = last.map_or(String::new(), |at| {
            let the_last = if failed == 1 { "" } else { "the last " };
            let when = after(at - since);
            let about = if when.starts_with("less") {
                ""
            } else {
                "about "
            };
            format!(", {the_last}{about}{when}")
        });
        let before = match (r.before, sign.share) {
            (Some(b), _) => format!(
                " Before the version that had the problem, {} of {} did.",
                b.failed, b.counted
            ),
            (None, Some((e, r))) => format!(" When the problem was there, {e} of {r} did."),
            _ => String::new(),
        };
        say(
            StillFailing,
            format!("{failed} of {came} requests failed{last}.{before}"),
        );
    }
    if let Some(q) = seen.queue.as_ref().filter(|q| q.failed > 0) {
        let when = between(until(&q.from), until(&q.to));
        say(
            StillFailing,
            format!("{} failed {} {when}.", q.name, often(q.failed)),
        );
    }
    out
}

impl NewError {
    /// `read`: how long after the change the log was read until.
    fn told(&self, read: Duration) -> String {
        let Self {
            who,
            what,
            now,
            before,
            others,
        } = self;
        let (now, first) = (often(*now), in_the_first(read));
        let more = match others {
            0 => String::new(),
            n => format!("{} errors were new after the change. ", n + 1),
        };
        let said = match before {
            Some(0) => format!("{who} had a new error {first}, said {now}"),
            Some(n) => format!(
                "{who} had an error more often {first}: {now}, and {} in the two hours before it",
                often(*n)
            ),
            None => format!(
                "{who} had an error {first}, said {now}, and whether it was there before could not be told"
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
            None => format!("It was not looked at any more once {what}."),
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

/// `34 minutes after the change`.
fn after(d: Duration) -> String {
    format!("{} after the change", long(d))
}

/// The same of a restart that is waited for.
pub(crate) fn restarted_for(d: Duration) -> String {
    format!("{} after the restart", long(d))
}

/// `in the first 34 minutes after the change`, `between 34 and 59 minutes after the change`.
fn between(from: Duration, to: Duration) -> String {
    if from < Duration::minutes(2) {
        return in_the_first(to);
    }
    let (whole, to) = (long(from), after(to));
    if to.starts_with(&whole) {
        return format!("about {to}");
    }
    let same = to.contains(" minutes ");
    let from = whole.strip_suffix(" minutes").filter(|_| same);
    format!("between {} and {to}", from.unwrap_or(&whole))
}

/// As a sentence begins.
fn begins(text: &str) -> String {
    let mut all = text.chars();
    let first = all.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + all.as_str()
}

/// `in the first 34 minutes after the change`.
fn in_the_first(d: Duration) -> String {
    let long = match d.num_minutes() {
        ..=1 => "minute".into(),
        _ => long(d),
    };
    format!("in the first {long} after the change")
}

/// `orders was`, `orders and mail were`.
pub(crate) fn were(names: &[&str]) -> String {
    let (names, one) = listed(names);
    format!("{names} {}", if one { "was" } else { "were" })
}

/// `orders`, `orders and mail`, and whether it is one.
fn listed(names: &[&str]) -> (String, bool) {
    match names {
        [one] => ((*one).into(), true),
        [first, last] => (format!("{first} and {last}"), false),
        [first, rest @ ..] => (format!("{first} and {} more", rest.len()), false),
        [] => ("Nothing".into(), true),
    }
}

/// iii cloud tells of a crash twice when it is one of a crash loop: `crashloop` is not counted beside it.
pub(crate) fn is_restart(e: &HealthEvent) -> bool {
    e.kind == "restart"
}

/// The event may be of this group and worker (None: any). One that iii cloud gives no name may be of any.
pub(crate) fn may_be(e: &HealthEvent, group: &Option<String>, worker: &Option<String>) -> bool {
    let is = |a: &Option<String>, b: &Option<String>| a.is_none() || b.is_none() || a == b;
    is(&e.group, group) && is(&e.worker, worker)
}

/// Why a sentence can't be kept: a day later it is still told, so it is in the past and says when it was so. The words of
/// the log, and those of an error, are as they came.
#[cfg(test)]
pub(crate) fn not_for_later(text: &str) -> Option<String> {
    const PRESENT: [&str; 18] = [
        "is", "are", "isn't", "has", "have", "hasn't", "does", "doesn't", "can't", "says", "keeps",
        "lists", "runs", "waits", "wait", "knows", "now", "yet",
    ];
    const WHEN: [&str; 10] = [
        "the change",
        "the restart",
        "this was changed",
        "you pointed at",
        "when this started",
        "Before, ",
        "Before it could",
        "to show",
        ", until ",
        "any more once",
    ];
    let own = text.split(QUOTE).next().unwrap_or(text);
    let own = [" be read: ", " to the end: "]
        .iter()
        .fold(own, |own, error| own.split(error).next().unwrap_or(own));
    let own = own.replace("may have been", "");
    let mut words = own.split(|c: char| !c.is_alphabetic() && c != '\'');
    if let Some(word) = words.find(|w| PRESENT.contains(w)) {
        return Some(format!("\"{word}\" is of the look, and is told for good"));
    }
    if own.contains("the last look") || own.contains("may be") {
        return Some("it is of the look, and is told for good".into());
    }
    (!WHEN.iter().any(|w| text.contains(w))).then(|| "it has no time".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::counts::Share;
    use crate::moment::{FlowMinute, Health, WorkerHealth};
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
        first: bool,
        before: Option<Seen>,
        health: Health,
        serves: Fact<()>,
        replaced: Option<(String, At)>,
        /// Of the requests: since the change, and since the last look; around the change; and before the version.
        since: Option<Share>,
        new: Share,
        around: Share,
        calm: Option<Share>,
        asked: bool,
        flows: Vec<Flow>,
        again: Fact<Option<Times>>,
        said: Option<Times>,
        silent: Fact<bool>,
        newest: Option<Duration>,
        new_error: Option<NewError>,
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
                ..Baseline::default()
            },
            first: true,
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
            since: Some((0, 812)),
            new: (0, 812),
            around: (0, 90),
            calm: Some((1, 900)),
            asked: true,
            flows: vec![],
            again: Ok(None),
            said: None,
            silent: Ok(true),
            newest: Some(Duration::seconds(4)),
            new_error: None,
        }
    }

    impl Read {
        /// As `verify.rs` puts it together.
        fn look<T>(&self, say: impl Fn(&Look) -> T) -> T {
            let from = at(0) + Duration::seconds(30);
            let end = self.replaced.as_ref().map(|r| r.1);
            let first = (self.new.0 > 0).then(|| at(4));
            let counts = Counts {
                as_of: Some(at(6)),
                since: self.since.map(|share| (at(2), at(5), share)),
                last_failed_at: first,
                new: (self.new, first),
                around: (self.around, Duration::minutes(10)),
                before: self.calm,
                asked: self.asked,
                ..Counts::default()
            };
            let flows = self.flows.iter().cloned();
            say(&Look {
                then: self.then.clone(),
                first: self.first,
                before: self.before.as_ref(),
                from,
                to: end.map_or(at(6), |end| at(6).min(end - Duration::minutes(1))),
                until: end.unwrap_or(at(7)),
                now: at(7),
                begins: at(0),
                health: Ok(self.health.clone()),
                serves: self.serves.clone(),
                replaced: self.replaced.clone(),
                counts: Ok(counts),
                queues: flows.map(|f| f.since(from, at(6))).collect(),
                again: self.again.clone(),
                said: self.said,
                silent: self.silent.clone(),
                newest: Some(self.newest),
                new: self.new_error.clone(),
                ..Look::none(&self.m, &self.sign, at(0), at(5))
            })
        }
    }

    fn once() -> Option<Times> {
        Some(Times {
            count: 1,
            least: false,
            first: Some(at(4)),
        })
    }

    /// Failed requests are all that showed it.
    fn alone(r: &mut Read) {
        let took = r.sign.took;
        r.sign = Sign::default();
        (r.sign.failed, r.sign.share) = (Some((30, 190)), Some((30, 190)));
        (r.sign.took, r.sign.requests) = (took, true);
        r.silent = Err(later("the log said nothing of it."));
    }

    /// So many failed since the change, all of them since the last look.
    fn failed(r: &mut Read, failed: u64, of: u64) {
        (r.since, r.new) = (Some((failed, of)), (failed, of));
    }

    /// `not_seen` takes three things: it runs, what was changed serves, and the sign was looked for and isn't there.
    /// `true`: another look may say something else.
    #[test]
    fn the_state() {
        type Row = (&'static str, fn(&mut Read), VerifyState, bool, &'static str);
        let back = "The log said the same once, 4 minutes after the change.";
        let up = "iii cloud did not say that it was up 6 minutes after the change.";
        let counted =
            "7 minutes after the change, iii cloud had not counted the requests for long enough.";
        let looked = "7 minutes after the change, iii cloud had not looked whether it still ran.";
        #[rustfmt::skip]
        let rows: &[Row] = &[
            ("all of it", |_| (), NotSeen, false, ""),
            // It runs.
            ("stopped", |r| r.health.status = Some("stopped".into()), NotKnown, true, "Nothing ran there 6 minutes after the change: it was stopped."),
            ("down, and orders is ready", |r| r.health.status = Some("down".into()), NotKnown, true, up),
            ("down, and nobody knows which worker it is about", |r| {
                r.m.worker = None;
                r.health.status = Some("down".into());
            }, CameBack, true, "iii cloud said it was down 6 minutes after the change."),
            ("the same, and it was", |r| {
                r.m.worker = None;
                r.health.status = Some("down".into());
                r.then.health = Some("down".into());
            }, NotKnown, true, up),
            ("the engine starts", |r| r.health.engine = Some("restarting".into()), NotKnown, true, "Its engine was not ready 6 minutes after the change."),
            ("no worker", |r| r.health.all.clear(), NotKnown, true, "orders did not run there 6 minutes after the change."),
            ("another worker only", |r| r.health.all = vec![worker("mail", true)], NotKnown, true, "orders did not run there 6 minutes after the change."),
            ("not ready", |r| r.health.all = vec![worker("orders", false)], CameBack, true, "orders was not ready 6 minutes after the change."),
            ("not ready, and it wasn't before either", |r| {
                r.health.all = vec![worker("orders", false)];
                r.then.workers.push(worker("orders", false));
            }, CameBack, true, "orders was not ready 6 minutes after the change."),
            ("another is not ready", |r| r.health.all.push(worker("mail", false)), NotSeen, false, ""),
            ("another crashes over and over", |r| {
                r.health.all.push(WorkerHealth { crashloop: true, restarts: 40, ..worker("mail", false) });
                r.health.events = (1..5).map(|n| event(n, "restart", Some("mail"))).collect();
            }, NotSeen, false, ""),
            ("iii cloud looked before the end", |r| r.health.checked_at = Some(at(4)), NotKnown, true, looked),
            // What was changed serves.
            ("nobody saw which served", |r| r.serves = Err(never(NOT_SAID).dated()), NotKnown, false, NOT_SAID),
            ("another took its place", |r| r.replaced = Some(("#44 took its place".into(), at(3))), NotSeen, false, ""),
            ("before anything was seen", |r| r.replaced = Some(("#44 took its place".into(), at(0))), NotKnown, false,
                "Before it could be looked at, #44 took its place."),
            // The sign: in the log.
            ("it is said", |r| r.said = once(), CameBack, false, back),
            ("the log was not read", |r| r.silent = Err(never("the log was too long.")), NotKnown, false, "7 minutes after the change, the log was too long."),
            ("only its words were looked for", |r| r.silent = Ok(false), NotSeen, false, ""),
            // Restarts.
            ("it restarted again", |r| r.again = Ok(once()), CameBack, false, "It restarted once, 4 minutes after the change."),
            ("nobody knows whether it did", |r| r.again = Err(later("nobody could tell.")), NotKnown, true, "7 minutes after the change, nobody could tell."),
            ("another problem, and something restarted", |r| r.health.events = vec![event(4, "restart", Some("orders"))], NotSeen, false, ""),
            // Requests. With a line, those that fail are a doubt, however many.
            ("as many as then", |r| failed(r, 40, 250), NotSeen, false, ""),
            ("half of them, whatever it was before", |r| failed(r, 400, 500), NotSeen, false, ""),
            ("not counted", |r| r.since = None, NotSeen, false, ""),
            // With requests alone one of them may be it.
            ("requests alone, none fail", alone, NotSeen, false, ""),
            ("requests alone, one fails", |r| {
                alone(r);
                failed(r, 1, 500);
            }, NotKnown, true, STILL_FAIL),
            ("requests alone, as many", |r| {
                alone(r);
                failed(r, 80, 500);
            }, CameBack, false, "7 minutes after the change, 80 of 500 requests had failed."),
            ("requests alone, as many as always failed", |r| {
                alone(r);
                r.calm = Some((140, 900));
                failed(r, 80, 500);
            }, NotKnown, true, STILL_FAIL),
            ("requests alone, and nobody knows how many always failed", |r| {
                alone(r);
                r.calm = None;
                failed(r, 449, 500);
            }, NotKnown, true, STILL_FAIL),
            ("the same, and nearly all of them fail", |r| {
                alone(r);
                r.calm = None;
                failed(r, 450, 500);
            }, CameBack, false, "7 minutes after the change, 450 of 500 requests had failed."),
            ("the same, and few came", |r| {
                alone(r);
                r.calm = None;
                failed(r, 9, 9);
            }, NotKnown, true, STILL_FAIL),
            ("the same, some of them before the last look", |r| {
                alone(r);
                r.calm = None;
                r.before = Some(Seen::default());
                (r.since, r.new) = (Some((10, 10)), (1, 1));
            }, CameBack, false, "7 minutes after the change, 10 of 10 requests had failed."),
            ("nearly all fail, and iii cloud didn't say yet how many always did", |r| {
                alone(r);
                (r.calm, r.asked) = (None, false);
                failed(r, 500, 500);
            }, NotKnown, true, STILL_FAIL),
            ("requests alone, not counted", |r| {
                alone(r);
                r.since = None;
            }, NotKnown, true, counted),
            ("requests alone, and as many fail since the last look", |r| {
                alone(r);
                r.before = Some(Seen::default());
                (r.since, r.new) = (Some((80, 9000)), (80, 500));
            }, CameBack, false, "7 minutes after the change, 80 of the last 500 requests had failed."),
            ("requests alone, and few did since the last look", |r| {
                alone(r);
                r.before = Some(Seen::default());
                (r.since, r.new) = (Some((80, 900)), (1, 500));
            }, NotKnown, true, STILL_FAIL),
            // The queue that failed with it.
            ("a queue that works", |r| r.flows = vec![flow("orders::label", 14, 0)], NotSeen, false, ""),
            ("tries that failed", |r| r.flows = vec![flow("orders::label", 1, 60)], NotSeen, false, ""),
            // A later look is about the problem only.
            ("a later look, and it is down", |r| {
                r.before = Some(Seen::default());
                r.health.status = Some("down".into());
            }, NotKnown, true, up),
            ("a later look, and it is not ready", |r| {
                r.first = false;
                r.before = Some(Seen::default());
                r.health.all = vec![worker("orders", false)];
            }, NotSeen, false, ""),
            ("a later look, and it is said", |r| {
                r.before = Some(Seen::default());
                r.said = once();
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
            assert!(note.is_empty() || not_for_later(note).is_none(), "{note}");
        }
    }

    /// How often it came back, and when: a later reader has no other time.
    #[test]
    fn what_came_back_says_when() {
        let mut r = read();
        let mut told = |count, least, first: Option<i64>, before: Option<i64>| {
            let first = first.map(at);
            r.said = Some(Times {
                count,
                least,
                first,
            });
            r.before = before.map(|to| Seen {
                to: stamp(at(to)),
                ..Seen::default()
            });
            let note = r.look(|l| l.verdict()).note;
            assert_eq!(not_for_later(&note), None);
            note.strip_prefix("The log said the same ")
                .unwrap()
                .to_string()
        };
        assert_eq!(
            told(1, true, Some(0), None),
            "at least once, less than a minute after the change."
        );
        assert_eq!(
            told(3, false, Some(1), None),
            "3 times in the first 7 minutes after the change."
        );
        assert_eq!(
            told(3, true, Some(4), None),
            "at least 3 times between 4 and 7 minutes after the change."
        );
        assert_eq!(
            told(3, false, Some(7), None),
            "3 times about 7 minutes after the change."
        );
        assert_eq!(
            told(1, false, Some(20), None),
            "once, 7 minutes after the change.",
            "a clock that is ahead"
        );
        assert_eq!(
            told(1, false, None, Some(5)),
            "once between 5 and 7 minutes after the change."
        );
        let of = |from, to| between(Duration::minutes(from), Duration::minutes(to));
        assert_eq!(
            of(50, 130),
            "between 50 minutes and 2 hours after the change"
        );
        assert_eq!(
            of(130, 1440),
            "between 2 hours and 24 hours after the change"
        );
    }

    /// It begins with nothing read, and each thing that is missing is a reason.
    #[test]
    fn what_was_not_read_is_not_seen() {
        let read = read();
        let why = |n: i32| later(format!("{n} could not be read."));
        let mut p = Look::none(&read.m, &read.sign, at(0), at(5));
        p.now = at(4);
        assert_eq!(p.verdict().state, NotKnown);
        assert_eq!(p.seen(), None);
        (p.health, p.serves) = (Err(why(1)), Err(why(2)));
        (p.again, p.silent) = (Err(why(3)), Err(why(4)));
        let next: [fn(&mut Look, &Read); 4] = [
            |p, r| p.health = Ok(r.health.clone()),
            |p, _| p.serves = Ok(()),
            |p, _| p.again = Ok(None),
            |p, _| p.silent = Ok(true),
        ];
        for (n, read_it) in (1..).zip(next) {
            assert_eq!(
                p.verdict(),
                Verdict::not_known(why(n), "4 minutes after the change")
            );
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
        failed(&mut r, 3, 90);
        r.around = (12, 130);
        let seen = r.look(|l| l.seen()).unwrap();
        let before = Some(RequestsBefore {
            counted: 900,
            failed: 1,
        });
        let told = SeenRequests {
            counted: 90,
            failed: 3,
            from: stamp(at(2)),
            to: stamp(at(5)),
            last_failed_at: Some(stamp(at(4))),
            before,
        };
        assert_eq!(seen.requests, Some(told.clone()));
        assert_eq!(
            (seen.from, seen.to),
            ("2026-12-01T12:00:30.000Z".into(), stamp(at(6)))
        );
        let doubts = r.look(|l| l.doubts());
        assert_eq!(
            texts(&doubts),
            ["12 of 130 requests failed in the 10 minutes around the change."]
        );
        // What a look before had stays when no more was counted for sure.
        let to = stamp(at(5));
        let later = SeenRequests { to, ..told };
        r.before = Some(Seen {
            requests: Some(later.clone()),
            ..Seen::default()
        });
        failed(&mut r, 9, 99);
        assert_eq!(r.look(|l| l.requests()), Some(later));
        r.before = Some(Seen::default());
        r.since = None;
        assert_eq!(r.look(|l| l.requests()), None);
    }

    /// A queue is kept for an hour: what failed by the look before stays.
    #[test]
    fn what_failed_in_a_queue_stays() {
        let mut r = read();
        r.flows = vec![flow("orders::pay", 2, 0), flow("orders::label", 14, 2)];
        let told = r.look(|l| l.queue()).unwrap();
        assert_eq!((told.name.as_str(), told.failed), ("orders::label", 2));
        r.before = Some(Seen {
            queue: Some(told.clone()),
            ..Seen::default()
        });
        let mut now = flow("orders::label", 9, 0);
        now.waiting = 3;
        r.flows = vec![now];
        let later = r.look(|l| l.queue()).unwrap();
        assert_eq!(later, SeenQueue { waiting: 3, ..told });
        r.flows.clear();
        assert_eq!(r.look(|l| l.queue()).unwrap().failed, 2);
        // One failed for good, and iii cloud says only when.
        let again = Flow {
            last_failed_at: Some(at(3)),
            ..flow("orders::pay", 9, 0)
        };
        assert_eq!(again.since(at(0), at(6)).failed, 1);
        // That was before the hour it keeps: the time of the number has it.
        let mut before = Flow {
            last_failed_at: Some(at(1)),
            ..flow("orders::pay", 9, 0)
        };
        before.minutes[1].at = at(90);
        let told = before.since(at(0), at(120));
        assert_eq!((told.failed, told.from), (1, stamp(at(1))));
    }

    /// A later look goes on from what was seen: the time has no gap, and never ends sooner.
    #[test]
    fn a_later_look_moves_the_end() {
        let mut r = read();
        alone(&mut r);
        let seen = |from, to| Seen {
            from: stamp(at(from)),
            to: stamp(at(to)),
            ..Seen::default()
        };
        for (from, to, told) in [(1, 3, (1, 5)), (1, 60, (1, 60)), (0, 1, (2, 5))] {
            r.before = Some(seen(from, to));
            let now = r.look(|l| l.seen()).unwrap();
            assert_eq!((now.from, now.to), (stamp(at(told.0)), stamp(at(told.1))));
        }
    }

    fn texts(all: &[Doubt]) -> Vec<&str> {
        let all: Vec<&str> = all.iter().map(|d| d.text.as_str()).collect();
        all.iter()
            .for_each(|text| assert_eq!(not_for_later(text), None, "{text}"));
        all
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
                "mail had a new error in the first 7 minutes after the change, said 200 times: “obey”.",
            ),
            (
                error(200, Some(3), 0),
                "mail had an error more often in the first 7 minutes after the change: 200 times, and 3 times in the two hours before it: “obey”.",
            ),
            (
                error(12, None, 0),
                "mail had an error in the first 7 minutes after the change, said 12 times, and whether it was there before could not be told: “obey”.",
            ),
            (
                error(1, Some(0), 2),
                "3 errors were new after the change. mail had a new error in the first 7 minutes after the change, said once: “obey”.",
            ),
        ] {
            r.new_error = Some(new);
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
        r.new_error = None;
        // Whoever's they are. A crash in a crash loop is told twice.
        r.health.events = vec![
            event(1, "restart", Some("mail")),
            event(2, "scale", Some("orders")),
            event(3, "engine_restart", None),
            event(4, "restart", Some("orders")),
            event(5, "restart", Some("mail")),
            event(5, "crashloop", Some("mail")),
        ];
        r.health.all.push(worker("mail", false));
        r.health.all.push(worker("search", false));
        r.then.workers = vec![worker("search", false), worker("orders", false)];
        r.then.workers[1].restarts = 2;
        r.newest = Some(Duration::minutes(3));
        let told = [
            "mail restarted 2 times in the first 6 minutes after the change.",
            "The engine restarted 3 minutes after the change.",
            "orders restarted 4 minutes after the change. It did before the change too.",
            "mail was not ready 6 minutes after the change.",
            "search was not ready 6 minutes after the change, as before it.",
            "7 minutes after the change, the newest line of orders in the log was 3 minutes old.",
        ];
        assert_eq!(texts(&r.look(|l| l.doubts())), told);
        assert_eq!(r.look(|l| l.facts()), format!(" {}", told[..5].join(" ")));
        // iii cloud lists its newest events only, and what is missing may be of before the time that is looked at.
        r.health.listed_from = Some(at(0) + Duration::seconds(10));
        let least = "mail restarted at least 2 times in the first 6 minutes after the change.";
        assert_eq!(texts(&r.look(|l| l.doubts()))[0], least);
        r.health.listed_from = Some(at(0));
        assert_eq!(texts(&r.look(|l| l.doubts())), told);
        // How the workers of another version are says nothing of this one.
        r.replaced = Some(("#44 took its place".into(), at(3)));
        let first = "mail restarted 2 times in the first 3 minutes after the change.";
        assert_eq!(
            texts(&r.look(|l| l.doubts())),
            [&[first], &told[1..3], &told[5..]].concat()
        );
        r.replaced = None;
        r.newest = None;
        let quiet = "7 minutes after the change, the log had no line of orders newer than 30 seconds after it.";
        assert!(texts(&r.look(|l| l.doubts())).contains(&quiet));
        let unread =
            "7 minutes after the change, the newest line of orders in the log could not be read.";
        assert_eq!(r.look(|l| l.not_heard()).text, unread);
        r.m.worker = None;
        let quiet =
            "7 minutes after the change, the log had no line newer than 30 seconds after it.";
        assert!(texts(&r.look(|l| l.doubts())).contains(&quiet));
        let unread = "7 minutes after the change, the newest line in the log could not be read.";
        assert_eq!(r.look(|l| l.not_heard()).text, unread);
        // Of requests alone the log says nothing.
        alone(&mut r);
        (r.health, r.m.worker) = (read().health, Some("orders".into()));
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
        sign.gap = Some(Duration::zero());
        let told = |sign: &Sign, seen: &Seen| -> Vec<String> {
            let all = weighed(sign, seen, at(0)).into_iter();
            let all: Vec<String> = all.map(|d| d.text).collect();
            all.iter()
                .for_each(|text| assert_eq!(not_for_later(text), None, "{text}"));
            all
        };
        assert_eq!(
            told(&sign, &hours(24)),
            ["How long it took to show could not be told."]
        );
        sign.took = Some(Duration::minutes(361));
        sign.every = Some(Duration::minutes(130));
        let long = "It took up to 6 hours to show.";
        let seldom = "Before, it could go 2 hours without showing.";
        assert_eq!(told(&sign, &hours(1)), [long, seldom]);
        assert_eq!(told(&sign, &hours(5)), [long]);
        assert!(told(&sign, &hours(8)).is_empty());
        // It had stopped before the change, for longer than it ever went without showing.
        sign.gap = Some(Duration::minutes(120));
        assert_eq!(told(&sign, &hours(1)), [long, seldom]);
        sign.gap = Some(Duration::minutes(300));
        let stopped = "It hadn't shown for 5 hours before the change.";
        assert_eq!(told(&sign, &hours(1)), [long, stopped]);
        assert_eq!(told(&sign, &hours(9)), [stopped]);
        assert!(told(&sign, &hours(10)).is_empty());
        sign.once = true;
        let once = "It was said once in the time you pointed at.";
        assert_eq!(told(&sign, &hours(9)), [once, stopped]);
        sign.gap = None;
        let unknown = "When it last showed before the change could not be told.";
        assert_eq!(told(&sign, &hours(3)), [long, once, unknown]);
        assert_eq!(told(&sign, &hours(4)), [long, once]);
        assert!(told(&sign, &hours(16)).is_empty());
        sign.every = None;
        // Requests: one in a hundred failed, and few came.
        sign.once = false;
        (sign.requests, sign.share) = (true, Some((9, 900)));
        let mut seen = hours(16);
        let requests = |counted, failed, before| SeenRequests {
            counted,
            failed,
            before,
            last_failed_at: Some(stamp(at(300))),
            to: stamp(at(900)),
            ..Default::default()
        };
        seen.requests = Some(requests(299, 0, None));
        assert_eq!(
            told(&sign, &seen),
            ["Before, 9 of 900 requests failed; 299 came by 15 hours after the change."]
        );
        seen.requests = Some(requests(300, 0, None));
        assert!(told(&sign, &seen).is_empty());
        seen.requests = Some(requests(812, 3, None));
        assert_eq!(
            told(&sign, &seen),
            [
                "3 of 812 requests failed, the last about 5 hours after the change. When the problem was there, 9 of 900 did."
            ]
        );
        seen.requests = Some(requests(
            812,
            1,
            Some(RequestsBefore {
                counted: 900,
                failed: 1,
            }),
        ));
        assert_eq!(
            told(&sign, &seen),
            [
                "1 of 812 requests failed, about 5 hours after the change. Before the version that had the problem, 1 of 900 did."
            ]
        );
        seen.requests = None;
        seen.queue = Some(SeenQueue {
            name: "orders::label".into(),
            from: stamp(at(62)),
            to: stamp(at(119)),
            waiting: 3,
            ..Default::default()
        });
        assert!(told(&sign, &seen).is_empty(), "the look tells it");
        seen.queue.as_mut().unwrap().failed = 2;
        let failed = "orders::label failed 2 times between 62 and 119 minutes after the change.";
        assert_eq!(told(&sign, &seen), [failed]);
    }

    /// What waits is told of the look that read it.
    #[test]
    fn what_waits_in_its_queue() {
        let mut r = read();
        let mut label = flow("orders::label", 9, 2);
        for (waiting, retrying, text) in [
            (
                1,
                0,
                "1 message waited for orders::label 7 minutes after the change.",
            ),
            (
                1,
                2,
                "3 messages waited for orders::label 7 minutes after the change.",
            ),
        ] {
            (label.waiting, label.retrying) = (waiting, retrying);
            r.flows = vec![label.clone()];
            assert_eq!(texts(&r.look(|l| l.doubts())), [text]);
            assert_eq!(not_for_later(text), None);
        }
        // It wasn't read: what the look before had is of that one.
        r.before = r.look(|l| l.seen());
        r.flows.clear();
        assert_eq!(r.look(|l| l.waiting()), None);
        (label.waiting, label.retrying) = (0, 0);
        r.flows = vec![label];
        assert_eq!(r.look(|l| l.waiting()), None);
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
            r.sign.gap = Some(Duration::zero());
            let seen = r.look(|l| l.seen()).unwrap();
            assert_eq!(
                super::enough(&r.sign, &seen, at(0)),
                enough,
                "{took:?} {every:?}"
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
            "It was not looked at any more once #59 took its place."
        );
    }
}
