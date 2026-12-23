//! Is the problem gone? Once what the agent changed serves, the worker reads the same sign it started from, for as long
//! as the problem took to show the first time: `verifying`, then `held` or `came_back`. It only reads, so a stop does
//! not end it; a problem that came back is told to the agent only while its hand-off goes.

use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ctx::{Ctx, new_id};
use crate::error::Res;
use crate::moment::{self, Evidence, Moment, stamp, time};
use crate::said::{LogLevel, SaidGroup, SaidRequest, SaidState, said_since, sentence_of};
use crate::types::*;

/// Shorter says nothing, and nobody waits longer.
const LEAST_MINUTES: i64 = 5;
const MOST_MINUTES: i64 = 30;
/// iii cloud counts requests in steps of 5 minutes: less than three of them is not a count.
const REQUESTS_MINUTES: i64 = 15;
/// What the version before still says while it goes, and what the log is late by.
const SETTLE_SECONDS: u64 = 30;
const EVERY_SECONDS: u64 = 30;
/// After the time is over, how long iii cloud is given to answer.
const GIVE_UP_SECONDS: u64 = 300;
const SIGNS_MAX: usize = 20;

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
    /// What came back, or why it is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VerifyState {
    Verifying,
    Held,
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
}

impl Words {
    fn are(&self, g: &SaidGroup) -> bool {
        match self {
            Words::Known(id) => g.id == *id,
            Words::Line(worker, say) => {
                (worker.is_none() || g.worker == *worker) && same_words(say, &g.say)
            }
        }
    }
}

/// `line` may have been cut when it was kept: its beginning is then what there is of it.
fn same_words(line: &str, say: &str) -> bool {
    match line.strip_suffix("...").filter(|l| l.len() > 400) {
        // Its last word may be half a value.
        Some(cut) => say.starts_with(cut.rsplit_once(' ').map_or(cut, |(l, _)| l)),
        None => !line.is_empty() && line == say,
    }
}

/// What said that something was wrong, taken from the moment and its evidence.
#[derive(Debug, Default, PartialEq)]
struct Sign {
    /// What the log said.
    said: Vec<Words>,
    /// All of it was said as an error.
    errors: bool,
    /// Requests failed: this many of the window's, of that many. Zero of zero when it was not counted.
    failed: Option<(u64, u64)>,
    /// Something restarted: the worker or the group the moment names (None: any).
    restarted: Option<(Option<String>, Option<String>)>,
    /// How long after the version went live it first showed.
    took: Option<Duration>,
}

impl Sign {
    fn of(m: &Moment, e: &Evidence) -> Self {
        let live = e.serving.as_ref().and_then(|v| time(v.since.as_deref()?));
        let mut first: Vec<Option<DateTime<Utc>>> = vec![];
        let mut out = Sign::default();
        let said = &e.written_by_others.said;
        if let Some(line) = &m.line {
            let say = sentence_of(&line.text);
            first.push(time(&line.at));
            for s in said.iter().filter(|s| {
                (m.worker.is_none() || s.worker == m.worker) && same_words(&say, &s.say)
            }) {
                out.said.push(Words::Known(s.id.clone()));
                first.push(time(&s.first));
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
            out.errors = true;
            first.extend(loud.iter().map(|s| time(&s.first)));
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
        out.took = live
            .zip(first.into_iter().flatten().min())
            .map(|(live, first)| first - live)
            .filter(|d| *d >= Duration::zero());
        out
    }

    fn nothing(&self) -> bool {
        self.said.is_empty() && self.failed.is_none() && self.restarted.is_none()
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
        start(ctx, &id, Some(d.id.clone()), since.unwrap_or_else(Utc::now));
    }
}

/// Look for the hand-off's problem from `since` on. A later change starts it again.
pub fn start(ctx: &Arc<Ctx>, id: &str, deployment_id: Option<String>, since: DateTime<Utc>) {
    let started = ctx.store.update(|s| {
        let h = s.handoffs.iter_mut().find(|h| h.id == id)?;
        if h.kind != HandoffKind::LiveFix {
            return None;
        }
        let sign = Sign::of(h.live.moment.as_ref()?, h.live.evidence.as_ref()?);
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
            note: nothing.then(|| {
                "Nothing in the log, the requests or the restarts showed this problem, so nothing can show that it is gone. Look at it yourself."
                    .into()
            }),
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
        while step(&ctx, &id).await {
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
async fn step(ctx: &Arc<Ctx>, id: &str) -> bool {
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
    let settle = Duration::from_std(ctx.secs(SETTLE_SECONDS)).unwrap_or_default();
    let window = (since + settle, until);
    let sign = Sign::of(m, e);
    // What the log says is late: the last look is a little after the end.
    let over = Utc::now() >= until + settle;
    let seen = look(ctx, &h, &sign, window, m).await;
    let (state, note) = match seen {
        Ok(Seen {
            back: Some(what), ..
        }) => (VerifyState::CameBack, Some(what)),
        Ok(seen) if over => (
            VerifyState::Held,
            (seen.requests == Some(0))
                .then(|| "Nobody used it in that time, so this says little.".into()),
        ),
        Ok(_) => return true,
        Err(e) => {
            let late = Duration::from_std(ctx.secs(GIVE_UP_SECONDS)).unwrap_or_default();
            if Utc::now() < until + late {
                return true;
            }
            (
                VerifyState::NotKnown,
                Some(format!("iii cloud could not be read: {}", e.message)),
            )
        }
    };
    end(ctx, &h, &v, state, note).await;
    // Another change may have started it again meanwhile: the next look says.
    true
}

async fn end(ctx: &Arc<Ctx>, h: &Handoff, of: &Verify, state: VerifyState, note: Option<String>) {
    let ended = ctx.store.update(|s| {
        let v = s
            .handoffs
            .iter_mut()
            .find(|x| x.id == h.id)
            .and_then(|x| x.live.verify.as_mut())
            // A later change is looked at from its own start.
            .filter(|v| *v == of)?;
        v.state = state;
        v.note = note.clone();
        Some(())
    });
    if ended.is_none() {
        return;
    }
    if state == VerifyState::CameBack {
        news(ctx, h, of, note.as_deref().unwrap_or_default()).await;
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
            to: stamp(Utc::now()),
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
            "{} · news\niii-cloud news: The problem is back. {what} Read `iii-cloud::handoff::brief {id8}` again: its evidence is from after your change went live.",
            h.marker
        ),
        &format!("{}-back-{}", h.id, new_id()),
        &h.workspace_path,
        h.agent.intent,
    )
    .await;
}

struct Seen {
    /// The problem, in the worker's own words.
    back: Option<String>,
    /// How many requests came in, when that was counted.
    requests: Option<u64>,
}

/// Is any of it there again?
async fn look(
    ctx: &Ctx,
    h: &Handoff,
    sign: &Sign,
    window: (DateTime<Utc>, DateTime<Utc>),
    m: &Moment,
) -> Res<Seen> {
    let mut seen = Seen {
        back: None,
        requests: None,
    };
    let now = (window.0, window.1.min(Utc::now()));
    if now.1 <= now.0 {
        return Ok(seen);
    }
    let base = format!("/teams/{}/environments/{}", h.team_id, h.environment_id);
    if !sign.said.is_empty() {
        let request = SaidRequest {
            environment_id: h.environment_id.clone(),
            from: stamp(now.0),
            to: stamp(now.1),
            worker: m.worker.clone(),
            level: sign.errors.then_some(LogLevel::Error),
            ..Default::default()
        };
        let told = said_since(ctx, request, moment::READ_LOG_FOR).await?;
        let again: u64 = told
            .groups
            .iter()
            .filter(|g| sign.said.iter().any(|w| w.are(g)))
            .map(|g| g.count)
            .sum();
        if again == 0 && moment::lost(&told) {
            return Err(crate::home::unreadable("the log"));
        }
        if again > 0 {
            seen.back = Some(match again {
                1 => "The log said the same once.".into(),
                n => format!("The log said the same {n} times."),
            });
        }
    }
    if seen.back.is_none()
        && let Some((group, worker)) = &sign.restarted
    {
        let n = moment::events(ctx, &base, now)
            .await?
            .iter()
            .filter(|e| is_restart(&e.kind) && names(e, group, worker))
            .count();
        if n > 0 {
            seen.back = Some(format!("It restarted {n} times.").replace(" 1 times", " once"));
        }
    }
    // Always read: what nobody used says little.
    let counted = moment::traffic(ctx, &base, now).await;
    let (requests, errors) = match counted {
        Ok(t) => t
            .buckets
            .iter()
            // One that began before the change counts what failed before it.
            .filter(|b| time(&b.start).is_some_and(|at| at >= now.0))
            .fold((0, 0), |(r, e), b| (r + b.requests, e + b.errors)),
        Err(e) if sign.failed.is_some() => return Err(e),
        Err(_) => return Ok(seen),
    };
    if let Some(before) = sign.failed
        && seen.back.is_none()
        && fails_again(before, (errors, requests))
    {
        seen.back = Some(format!("{errors} of {requests} requests failed."));
    }
    seen.requests = Some(requests);
    Ok(seen)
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
        // And its words by themselves: the evidence may not have them.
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
        assert!(s.errors);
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
