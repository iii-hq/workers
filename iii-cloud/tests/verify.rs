//! After what an agent changed serves: the worker reads the same sign again, for as long as the problem took to show.

mod support;

use std::pin::Pin;

use chrono::Utc;
use iii_cloud::acts;
use iii_cloud::crashes::{Key, LATE};
use iii_cloud::fold::crash;
use iii_cloud::fold::group::Window;
use iii_cloud::history::{self, HandoffResult, row};
use iii_cloud::power::{Act, ActOutcome, Acted, Action, may};
use iii_cloud::redact::HIDDEN;
use iii_cloud::types::*;
use iii_cloud::verify::{Verify, VerifyState};
use serde_json::json;
use support::live::*;

/// A live fix whose agent went back to #41, and #41 serves. The problem took under 5 minutes to show, which is 3 s here.
struct Back {
    s: Setup,
    id: String,
    chat: String,
    deployment: String,
}

async fn prepared() -> (Setup, String, String) {
    let s = setup().await;
    s.cloud.lock().unwrap().deployments[1]["finished_at"] = json!(text_of(at(24)));
    let (id, chat) = s.trusted().await;
    (s, id, chat)
}

async fn back() -> Back {
    let (s, id, chat) = prepared().await;
    served(s, id, chat).await
}

/// It went live, and the app goes on writing of other things.
async fn served(s: Setup, id: String, chat: String) -> Back {
    let b = served_in_silence(s, id, chat).await;
    b.goes_on();
    b
}

async fn served_in_silence(s: Setup, id: String, chat: String) -> Back {
    let request = AutoDeploymentRequest {
        handoff_id: id.clone(),
        deployment_id: V1.into(),
        why: "The smaller pool broke orders.".into(),
        expected_serving: Some(V2.into()),
    };
    let d = as_agent(&chat, acts::rollback(&s.h.ctx, request))
        .await
        .unwrap();
    assert_eq!(s.handoff(&id).live.verify, None, "not before it serves");
    {
        let mut c = s.cloud.lock().unwrap();
        c.serve(&d.id);
        // It is used.
        c.traffic = requests(812, 0);
    }
    let b = Back {
        s,
        id,
        chat,
        deployment: d.id,
    };
    b.until(|v| v.state == VerifyState::Verifying).await;
    b
}

impl Back {
    fn verify(&self) -> Option<Verify> {
        self.s.handoff(&self.id).live.verify
    }
    async fn until(&self, is: impl Fn(&Verify) -> bool) -> Verify {
        for _ in 0..1500 {
            if let Some(v) = self.verify().filter(&is) {
                return v;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("it is {:?}", self.verify());
    }
    async fn over(&self) -> Verify {
        self.until(|v| v.state != VerifyState::Verifying).await
    }
    /// How often the problem was said before the change is counted: the time that is told begins.
    async fn counted(&self) {
        for _ in 0..1500 {
            if !json!(self.s.handoff(&self.id).live.clock)["before"].is_null() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("it was never counted");
    }
    /// The next look is now.
    fn looks_again(&self) {
        self.s.h.ctx.store.update(|st| {
            let v = st.handoffs[0].live.verify.as_mut().unwrap();
            v.next_look_at = Some(soon(0));
        });
    }
    /// The app writes something else, a little from now.
    fn goes_on(&self) {
        self.s.cloud.lock().unwrap().lines.push(Line {
            at: Utc::now() + chrono::Duration::milliseconds(450),
            worker: "orders",
            level: "info",
            message: "an order left".into(),
        });
    }
    /// It writes ten times a second from now on. How late the log is goes by its newest line: of an app that wrote once, a
    /// look that comes late on a busy machine takes the log for late, and then nothing is known.
    fn keeps_writing(&self) {
        let now = Utc::now();
        let lines = (0..200).map(|n| Line {
            at: now + chrono::Duration::milliseconds(n * 100),
            worker: "orders",
            level: "info",
            message: "an order left".into(),
        });
        self.s.cloud.lock().unwrap().lines.extend(lines);
    }
    /// The log of orders says this, so many ms from now.
    fn puts(&self, ms: i64, level: &'static str, message: &str) {
        let at = Utc::now() + chrono::Duration::milliseconds(ms);
        let line = said(at, message);
        self.s
            .cloud
            .lock()
            .unwrap()
            .lines
            .push(Line { level, ..line });
    }
    fn end(&self) -> chrono::DateTime<Utc> {
        self.verify().unwrap().until.parse().unwrap()
    }
    /// Until the end of the time, in ms.
    fn left(&self) -> i64 {
        (self.end() - Utc::now()).num_milliseconds()
    }
    fn is_used(&self, all: u64, failed: u64) {
        self.s.cloud.lock().unwrap().traffic = requests(all, failed);
    }
    /// The first watch goes on until iii cloud surely counted what `is_used` says.
    fn until_counted(&self) {
        self.until_in(12_500);
    }
    /// The log says this, a little from now.
    fn says(&self, worker: &'static str, message: &str) {
        self.s.cloud.lock().unwrap().lines.push(Line {
            at: Utc::now() + chrono::Duration::milliseconds(700),
            worker,
            level: "error",
            message: message.into(),
        });
    }
    /// More of other words than a page of the log search holds, all of one moment a little from now: iii cloud can't
    /// tell the rest of them, so not all of the log is ever read.
    fn says_more_than_is_read(&self, level: &'static str) {
        let mut cloud = self.s.cloud.lock().unwrap();
        cloud.page = 2;
        let at = Utc::now() + chrono::Duration::milliseconds(600);
        cloud.lines.extend((0..3).map(|_| Line {
            at,
            worker: "orders",
            level,
            message: "the van is late".into(),
        }));
    }
    /// The time that is looked at ends this soon: a problem that took longer to show is looked for as long.
    fn until_in(&self, ms: i64) {
        self.s.h.ctx.store.update(|st| {
            let v = st.handoffs[0].live.verify.as_mut().unwrap();
            v.until = soon(ms);
        });
    }
    /// How many readings of the log were such ones: since when, and the text it was searched for.
    fn asked(&self, is: impl Fn(chrono::DateTime<Utc>, &Option<String>) -> bool) -> usize {
        let all = &self.s.cloud.lock().unwrap().asked;
        all.iter().filter(|(from, q)| is(*from, q)).count()
    }
    async fn ends(&self) -> Verify {
        // Longer than two waits for the log's turn.
        for _ in 0..1500 {
            if let Some(v) = self.verify().filter(|v| v.state != VerifyState::Verifying) {
                return v;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("it is {:?}", self.verify());
    }
    fn news(&self) -> Vec<String> {
        self.s
            .sent()
            .iter()
            .filter_map(|m| m["message"].as_str())
            .filter(|m| {
                m.contains("The problem is back") || m.contains("It is not well after your change")
            })
            .map(str::to_owned)
            .collect()
    }
}

/// The state, how many requests failed, and what is told beside it.
fn told(v: &Verify) -> String {
    let seen = v.seen.as_ref();
    let requests = seen.and_then(|s| s.requests.as_ref());
    let requests = requests.map(|r| format!("{} of {} requests failed", r.failed, r.counted));
    let state = json!(v.state).as_str().unwrap().to_string();
    let doubts = v.doubts.iter().map(|d| d.text.clone());
    let all = [state].into_iter().chain(requests).chain(v.note.clone());
    all.chain(doubts).collect::<Vec<_>>().join(" | ")
}

/// What was seen, and nothing more: from when to when, and how many.
#[tokio::test]
async fn not_seen_says_from_when_to_when() {
    let b = back().await;
    let v = b.verify().unwrap();
    assert_eq!(v.deployment_id.as_deref(), Some(b.deployment.as_str()));
    // Another worker's words, and other words of the same worker, are not it.
    b.says("mail", "no connection in the pool after 3 s");
    b.puts(700, "info", "the pool is ready after 3 s");
    let v = b.over().await;
    let mail = "mail had a new error in the first minute after the change, said once: “no connection in the pool after 3 s”.";
    assert_eq!(told(&v), format!("{FINE} | {mail}"));
    assert_eq!(v.came_back_at, None);
    assert!(Utc::now().to_rfc3339() >= v.until);
    let seen = v.seen.as_ref().unwrap();
    assert!(v.since < seen.from && seen.from < v.until && v.until <= seen.to);
    assert!(seen.to < text_of(Utc::now()) && seen.log.as_ref().unwrap().whole);
    // It is looked at again an hour after the change, which is 36 s here.
    let of = |t: &str| t.parse::<chrono::DateTime<Utc>>().unwrap();
    let next = of(v.next_look_at.as_ref().unwrap()) - of(&v.since);
    assert_eq!(next, chrono::Duration::seconds(36));
    assert!(b.news().is_empty());
    // Whoever listens hears it.
    let told =
        b.s.h
            .fake
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.kind == EventKind::Handoff && e.record["verify"]["state"] == "not_seen");
    assert!(told);
    let mut h = b.s.handoff(&b.id);
    assert_eq!(row(&h).result, None, "its agent is still at it");
    h.agent.state = AgentPhase::Done;
    assert_eq!(row(&h).result, Some(HandoffResult::NotSeen));
}

#[tokio::test]
async fn it_came_back_and_the_agent_hears_it_without_the_words_of_the_log() {
    let b = back().await;
    b.says("orders", "no connection in the pool after 7 s");
    let said = text_of(b.s.cloud.lock().unwrap().lines.last().unwrap().at);
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack);
    assert_eq!(
        v.note.as_deref(),
        Some("The log said the same once, less than a minute after the change.")
    );
    assert_eq!(
        v.came_back_at,
        Some(said),
        "when it was said, not when read"
    );
    for _ in 0..1500 {
        if !b.news().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let news = b.news();
    assert_eq!(news.len(), 1);
    assert!(!news[0].contains("connection"), "{}", news[0]);
    let last = b.s.sent().last().cloned().unwrap();
    assert_eq!(last["session_id"], json!(b.chat));
    // What it reads next is from after its change, and still marked as others' words.
    let brief = b.s.brief(&b.id).await;
    assert_eq!(brief["evidence"]["from"], json!(v.since));
    assert_eq!(
        brief["evidence"]["written_by_others"]["said"][0]["sample"],
        json!("no connection in the pool after 7 s")
    );
    assert_eq!(
        brief["moment"]["from"],
        json!(b.s.handoff(&b.id).live.moment.unwrap().from)
    );
}

#[tokio::test]
async fn one_the_person_stopped_is_told_nothing() {
    let b = back().await;
    b.s.stop(&b.id).await;
    b.says("orders", "no connection in the pool after 7 s");
    assert_eq!(b.over().await.state, VerifyState::CameBack);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(b.news().is_empty());
    assert_eq!(
        row(&b.s.handoff(&b.id)).result,
        Some(HandoffResult::CameBack)
    );
}

/// Its turn was stopped in the chat, in Activity or in iii cloud: the row says that the problem is back, and nobody
/// wakes its agent.
#[tokio::test]
async fn one_whose_turn_the_person_stopped_is_told_nothing() {
    let b = back().await;
    b.s.h.fake.on("harness::status", |_| {
        Ok(json!({"status": "cancelled", "turn_id": "t"}))
    });
    b.says("orders", "no connection in the pool after 7 s");
    assert_eq!(b.over().await.state, VerifyState::CameBack);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(b.news().is_empty());
    // It is not over: they may write in its chat.
    let row = row(&b.s.handoff(&b.id));
    assert_eq!(
        (row.open, row.verify.unwrap().state),
        (true, VerifyState::CameBack)
    );
}

#[tokio::test]
async fn what_cannot_be_read_is_not_known() {
    let b = back().await;
    b.s.cloud.lock().unwrap().down.insert("logs");
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotKnown);
    assert!(
        v.note
            .unwrap()
            .contains("after the change, iii cloud could not be read: ")
    );
}

// ------------------------------------------------------------- whose clock wrote the log

/// What is said beside a problem that stayed away.
/// The first watch of a problem that took 5 minutes to show is over before iii cloud surely counted a request.
const FINE: &str = "not_seen";
/// Each opens files: no more than these at once.
async fn some_at_once<F: Future>(all: impl IntoIterator<Item = F>) -> Vec<F::Output> {
    use futures_util::StreamExt;
    futures_util::stream::iter(all).buffered(3).collect().await
}

/// What the pool of orders says when the problem is there.
const AGAIN: &str = "no connection in the pool after 30 s";

/// The same line comes again, written by a clock that is behind: it is stamped as from before the change. (An attacker's
/// test, turned round.)
#[tokio::test]
async fn a_line_written_by_a_clock_that_is_behind_is_not_missed() {
    let line = |at, level, message: &str| Line {
        level,
        ..said(at, message)
    };
    let ms = chrono::Duration::milliseconds;
    let hour = chrono::Duration::hours(1);
    let put = |b: &Back, line: Line| b.s.cloud.lock().unwrap().lines.push(line);
    // The app wrote nothing else, and iii's own lines have the right time, one from an hour ago, or are not there.
    for (behind, mute, says) in [
        (ms(0), false, "the log had the problem again, with a time"),
        (hour, false, "the log's clock may have been behind"),
        (ms(0), true, "the log had nothing that was written since"),
    ] {
        let (s, id, chat) = prepared().await;
        {
            let mut c = s.cloud.lock().unwrap();
            (c.behind, c.mute) = (behind, mute);
        }
        let b = served_in_silence(s, id, chat).await;
        if says.contains("again") {
            b.counted().await;
        }
        put(&b, line(Utc::now() - hour, "error", AGAIN));
        let v = b.over().await;
        assert_eq!(v.state, VerifyState::NotKnown, "{:?}", v.note);
        let note = v.note.unwrap();
        assert!(note.contains(says), "{note}");
    }

    // The app writes all the time, and each line is 2.5 minutes late (1.5 s here): from then on nothing is missed, and
    // that is what is told.
    for (again, state) in [
        (None, VerifyState::NotSeen),
        (Some(900), VerifyState::NotSeen),
        (Some(3000), VerifyState::CameBack),
    ] {
        let (s, id, chat) = prepared().await;
        s.cloud.lock().unwrap().behind = ms(1500);
        let b = served_in_silence(s, id, chat).await;
        {
            let mut c = b.s.cloud.lock().unwrap();
            let now = Utc::now() - c.behind;
            let said = |n: i64| line(now + ms(n * 100), "info", "an order left");
            c.lines.extend((0..90).map(said));
            c.lines
                .extend(again.map(|n| line(now + ms(n), "error", AGAIN)));
        }
        let v = b.over().await;
        assert_eq!(v.state, state, "{again:?} {:?}", v.note);
        if state == VerifyState::NotSeen {
            let from: chrono::DateTime<Utc> = v.seen.unwrap().from.parse().unwrap();
            let since: chrono::DateTime<Utc> = v.since.parse().unwrap();
            assert!(from - since >= ms(1500), "{again:?} {}", from - since);
        }
    }

    // The clocks agree, and the app has little to say: what was said right before the change is from before it, though
    // the log has it a little later (20 s here).
    let b = back().await;
    let since = b.verify().unwrap().since;
    let since = since.parse::<chrono::DateTime<Utc>>().unwrap();
    put(&b, line(since - ms(200), "error", AGAIN));
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotSeen, "{:?}", v.note);

    // And one that is ahead: what comes back is written as from after the window.
    let b = back().await;
    let later = chrono::Duration::minutes(20);
    b.s.cloud.lock().unwrap().behind = -later;
    put(&b, line(Utc::now() + later, "error", AGAIN));
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotKnown, "{:?}", v.note);
    let note = v.note.unwrap();
    assert!(note.contains("the log's clock was ahead"), "{note}");
}

/// This computer's clock is behind iii cloud's by an hour: what iii cloud says of its own time is what counts.
#[tokio::test]
async fn the_time_is_the_one_iii_cloud_says_it_is() {
    let (s, id, chat) = prepared().await;
    let hour = chrono::Duration::hours(1);
    s.cloud.lock().unwrap().ahead = hour;
    let b = served_in_silence(s, id, chat).await;
    let v = b.verify().unwrap();
    let since: chrono::DateTime<Utc> = v.since.parse().unwrap();
    assert!(
        since > Utc::now() + hour / 2,
        "in iii cloud's time: {since}"
    );
    b.s.cloud.lock().unwrap().lines.push(Line {
        at: Utc::now() + hour + chrono::Duration::milliseconds(900),
        worker: "orders",
        level: "error",
        message: "no connection in the pool after 30 s".into(),
    });
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack, "{:?}", v.note);
}

// ------------------------------------------------------------- an app with nothing to say

/// A live fix of orders that went back to #41, whose app writes nothing from then on. `first` changes what iii cloud
/// says before that.
async fn quiet(first: impl FnOnce(&mut Cloud)) -> Back {
    let s = setup().await;
    {
        let mut c = s.cloud.lock().unwrap();
        c.deployments[1]["finished_at"] = json!(text_of(at(24)));
        first(&mut c);
    }
    let (id, chat) = s.trusted().await;
    // The problem was there until the last moment.
    let now = Utc::now() - s.cloud.lock().unwrap().behind;
    s.cloud.lock().unwrap().lines.push(said(now, AGAIN));
    served_in_silence(s, id, chat).await
}

fn said(at: chrono::DateTime<Utc>, message: &str) -> Line {
    Line {
        at,
        worker: "orders",
        level: "error",
        message: message.into(),
    }
}

const SILENT: &str = "Less than a minute after the change, the log had no line of orders newer than 30 seconds after it.";

/// Many apps write only when something fails. That it could be heard is shown by what iii itself wrote when the version
/// started.
#[tokio::test]
async fn an_app_with_nothing_to_say() {
    let v = quiet(|_| ()).await.over().await;
    assert_eq!(told(&v), format!("{FINE} | {SILENT}"));
    // Its log doesn't come: iii's own lines are not there either.
    let v = quiet(|c| c.mute = true).await.over().await;
    assert_eq!(v.state, VerifyState::NotKnown, "{:?}", v.note);
    let note = v.note.unwrap();
    assert!(
        note.contains("the log had nothing that was written since"),
        "{note}"
    );
}

/// iii cloud counts requests up to five minutes late: it is asked until then, and no longer. What it did not count is
/// not told.
#[tokio::test]
async fn the_requests_are_waited_for_and_never_made_up() {
    for (counts, says) in [
        (Some(1), "not_seen | 0 of 1 requests failed"),
        (Some(0), "not_seen | 0 of 0 requests failed"),
        (None, "not_seen"),
    ] {
        let b = back().await;
        b.until_counted();
        let counts = counts.map(|n| requests(n, 0));
        b.s.cloud.lock().unwrap().traffic["as_of"] = serde_json::Value::Null;
        while Utc::now() < b.end() + chrono::Duration::milliseconds(700) {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(b.verify().unwrap().state, VerifyState::Verifying);
        if let Some(counts) = counts {
            b.s.cloud.lock().unwrap().traffic = counts;
        }
        assert_eq!(told(&b.over().await), says);
    }
}

fn ago(minutes: i64) -> i64 {
    minutes * -60_000
}

/// A function of a queue: when it failed, and what went through since.
fn queue(name: &str, failed: i64, out: u64) -> serde_json::Value {
    json!({"queue": "q", "function": format!("orders::{name}"), "last_failed_at": soon(failed), "waiting": 0, "retrying": 0,
        "history": [{"at": soon(ago(18)), "in": 9, "out": 9, "failed_tries": 1, "waiting": 0},
            {"at": soon(900), "in": out, "out": out, "failed_tries": 0, "waiting": 0}]})
}

/// The requests of an app say nothing of what a queue starts. A queue says it itself: iii cloud has what failed in it,
/// and what went through since.
#[tokio::test]
async fn a_problem_that_no_request_caused_is_looked_for_in_its_queue() {
    let no_request_failed = |c: &mut Cloud| {
        for b in c.traffic["buckets"].as_array_mut().unwrap() {
            b["errors"] = json!(0);
        }
    };
    for (functions, state, out) in [
        // A schedule's, maybe: nothing is told of that.
        (vec![], VerifyState::NotSeen, None),
        // It failed while the problem was there.
        (vec![("label", ago(18), 14)], VerifyState::NotSeen, Some(14)),
        // Of two, the one that tells least.
        (
            vec![("label", ago(18), 14), ("pay", ago(18), 0)],
            VerifyState::NotSeen,
            Some(0),
        ),
        // Of two, one still fails. It is not known whether it is for the same reason.
        (
            vec![("label", ago(18), 14), ("pay", 1500, 14)],
            VerifyState::NotSeen,
            Some(14),
        ),
    ] {
        let b = quiet(no_request_failed).await;
        let functions = functions
            .into_iter()
            .map(|(name, at, n)| queue(name, at, n));
        let functions: Vec<_> = functions.collect();
        b.s.cloud.lock().unwrap().queue.clone_from(&functions);
        let v = b.ends().await;
        assert_eq!(v.state, state, "{:?}", v.note);
        let queue = v.seen.unwrap().queue;
        let failed = queue.as_ref().map_or(0, |q| q.failed);
        assert_eq!(queue.map(|q| q.out), out);
        let told = told(&b.s.handoff(&b.id).live.verified().unwrap());
        assert_eq!(
            told.contains("orders::pay failed once in the first minute after the change."),
            failed > 0
        );
        let again = functions
            .iter()
            .any(|f| f["last_failed_at"].as_str() > Some(&soon(ago(1))));
        assert_eq!(failed > 0, again, "{told}");
    }
}

/// iii's own lines are from a while before it went live, or their clock is behind: how often the problem was there from
/// before the change tells which.
#[tokio::test]
async fn an_app_with_nothing_to_say_and_a_clock_nobody_knows() {
    let ms = chrono::Duration::milliseconds;
    // Of all that was said before the change, nothing came after it.
    for (behind, early) in [(1000, 0), (0, 1000)] {
        let b = quiet(|c| (c.behind, c.early) = (ms(behind), ms(early))).await;
        let v = b.over().await;
        assert_eq!(v.state, VerifyState::NotSeen, "{:?}", v.note);
    }
    // One more, after they were counted.
    let b = quiet(|c| c.behind = ms(1000)).await;
    b.counted().await;
    let since = b.verify().unwrap().since;
    let before = since.parse::<chrono::DateTime<Utc>>().unwrap() - ms(100);
    b.s.cloud.lock().unwrap().lines.push(said(before, AGAIN));
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotKnown, "{:?}", v.note);
    let note = v.note.unwrap();
    assert!(note.contains("the log had the problem again"), "{note}");
}

/// The log from before the change is too long to read: how often the problem is in it is counted by its own words.
#[tokio::test]
async fn an_app_with_nothing_to_say_whose_log_from_before_is_too_long() {
    for (early, state) in [(400, VerifyState::NotSeen), (1000, VerifyState::NotSeen)] {
        let (s, id, chat) = prepared().await;
        {
            let mut c = s.cloud.lock().unwrap();
            c.early = chrono::Duration::milliseconds(early);
            c.page = 2;
            let moment = at(12);
            c.lines
                .extend((0..3).map(|_| said(moment, "the van is late")));
            c.lines.push(said(Utc::now(), AGAIN));
        }
        let b = served_in_silence(s, id, chat).await;
        let v = b.over().await;
        assert_eq!(v.state, state, "{:?}", v.note);
    }
}

/// After a restart no version is new: what counts is what was written since it was asked for.
#[tokio::test]
async fn an_app_with_nothing_to_say_after_a_restart() {
    for (mute, state, says) in [
        (false, VerifyState::NotSeen, FINE),
        (
            true,
            VerifyState::NotKnown,
            "not_known | Less than a minute after the change, the log had nothing",
        ),
    ] {
        let (s, id, chat) = prepared().await;
        s.cloud.lock().unwrap().mute = mute;
        let ask = AutoRestartRequest {
            handoff_id: id.clone(),
            group: Some("web".into()),
            engine: None,
            why: "It ran out of connections.".into(),
            expected_serving: Some(V2.into()),
        };
        as_agent(&chat, acts::restart(&s.h.ctx, ask)).await.unwrap();
        let b = Back {
            s,
            id,
            chat,
            deployment: String::new(),
        };
        b.readies(false);
        b.until(|v| v.restart.as_ref().unwrap().went).await;
        b.readies(true);
        b.until(|v| v.restart.as_ref().unwrap().ready).await;
        b.is_used(812, 0);
        let v = b.over().await;
        assert_eq!(v.state, state, "{:?}", v.note);
        assert!(told(&v).starts_with(says), "{}", told(&v));
    }
}

// ------------------------------------------------------------- how much of the log was read

/// A live fix about this line of orders (or about what its log says), that went back to #41.
async fn about(line: impl Into<Option<&'static str>>) -> Back {
    let s = setup().await;
    {
        let mut c = s.cloud.lock().unwrap();
        c.deployments[1]["finished_at"] = json!(text_of(at(24)));
        c.lines.extend(failure(at(20), "no label", "info"));
        c.lines.extend(failure(at(19), "no ink", "error"));
    }
    let mut request = fix_production();
    request.moment = Some(iii_cloud::moment::Moment {
        line: line.into().map(|text| iii_cloud::moment::MomentLine {
            at: text_of(at(20)),
            text: text.into(),
        }),
        ..moment()
    });
    let made = s.start(request).await;
    served(s, made.id, made.session_id.unwrap()).await
}

#[tokio::test]
async fn it_did_not_hold_when_not_all_that_went_wrong_was_read() {
    let b = back().await;
    b.says_more_than_is_read("warn");
    assert_eq!(
        b.over().await.state,
        VerifyState::NotSeen,
        "asked by itself"
    );
    let b = back().await;
    b.says_more_than_is_read("warn");
    b.s.cloud.lock().unwrap().blind = true;
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotKnown);
    let note = v.note.unwrap();
    assert!(note.contains("the log was too long"), "{note}");
    // Another look would find the same: it doesn't go on for as long as it waits for iii cloud.
    // Such a look asks for the sentence by its own words where it is known to be: its problems, and its other lines.
    let was = at(20) - chrono::Duration::minutes(5);
    let own = b.asked(|from, q| from > was && looks_for(q, "no connection in the pool"));
    assert!((1..=2).contains(&own), "{own}");
    assert!(b.news().is_empty());
}

/// A busy app: what is less than a warning is never all read, and that says nothing of an error.
#[tokio::test]
async fn it_held_when_only_other_lines_were_not_read() {
    let b = back().await;
    b.says_more_than_is_read("info");
    assert_eq!(b.over().await.state, VerifyState::NotSeen);
}

#[tokio::test]
async fn a_line_that_is_no_warning_held_only_when_every_line_was_read() {
    let b = about("listening").await;
    assert_eq!(b.over().await.state, VerifyState::NotSeen);
    let b = about("listening").await;
    b.says_more_than_is_read("info");
    b.s.cloud.lock().unwrap().down.insert("search");
    let v = b.ends().await;
    assert_eq!(v.state, VerifyState::NotKnown);
    assert!(
        v.note
            .unwrap()
            .contains("after the change, iii cloud could not be read: ")
    );
    let b = about("listening").await;
    b.says("orders", "listening");
    assert_eq!(b.over().await.state, VerifyState::CameBack);
}

/// iii cloud keeps an error it doesn't know as an ordinary line, and of those a busy app has more than are read. It is
/// then looked for by its own words.
#[tokio::test]
async fn an_error_kept_as_an_ordinary_line_never_held_because_it_was_not_read() {
    const LINE: &str = OWN_LEVEL;
    let started = async || {
        let s = setup().await;
        {
            let mut c = s.cloud.lock().unwrap();
            c.deployments[1]["finished_at"] = json!(text_of(at(24)));
            c.lines.retain(|l| !l.message.contains("pool"));
            c.lines.push(Line {
                at: at(18),
                worker: "orders",
                level: "info",
                message: LINE.into(),
            });
        }
        let mut asked = fix_production();
        asked.moment.as_mut().unwrap().line.as_mut().unwrap().text = LINE.into();
        let made = s.start(asked).await;
        let b = served(s, made.id, made.session_id.unwrap()).await;
        b.says_more_than_is_read("info");
        b
    };
    // Of the same moment as more lines than a page holds, and the last of them: no page of the log has it.
    let again = |b: &Back, text: &str| {
        let mut c = b.s.cloud.lock().unwrap();
        let at = c.lines.last().unwrap().at;
        c.lines.push(Line {
            at,
            worker: "orders",
            level: "info",
            message: text.into(),
        });
        text_of(at)
    };
    let b = started().await;
    let said = again(&b, &LINE.replace("57", "91"));
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack, "{:?}", v.note);
    assert_eq!(
        v.note.as_deref(),
        Some("The log said the same once, less than a minute after the change.")
    );
    assert_eq!(v.came_back_at, Some(said));
    // It stayed away, and only other lines have those words.
    let b = started().await;
    again(&b, "printing: no label for order 91, the next one has it");
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotSeen, "{:?}", v.note);
    // The search finds nothing, not even where the line is: nothing was looked for.
    let b = started().await;
    again(&b, &LINE.replace("57", "91"));
    b.s.cloud.lock().unwrap().blind = true;
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotKnown);
    let note = v.note.unwrap();
    assert!(note.contains("could not be looked for by itself"), "{note}");
    // And one that doesn't answer is asked again, then given up.
    let b = started().await;
    again(&b, &LINE.replace("57", "91"));
    b.s.cloud.lock().unwrap().down.insert("search");
    assert_eq!(b.ends().await.state, VerifyState::NotKnown);
    // It is there more often than is read of it: found all the same, or not known.
    let b = started().await;
    for _ in 0..4 {
        again(&b, "printing: no label for order 91, the next one has it");
    }
    again(&b, &LINE.replace("57", "91"));
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotKnown, "{:?}", v.note);
}

/// A part of the line is hidden: it is looked for by the rest, and one that has something else there may be the same.
#[tokio::test]
async fn a_line_with_a_secret_in_it_is_looked_for_by_the_rest() {
    let line = |key: &str| format!("printing: no label with key {key} for courier");
    let of = line(SECRET);
    for (busy, again, state, says) in [
        (true, None, VerifyState::NotSeen, ""),
        (
            true,
            Some(SECRET),
            VerifyState::CameBack,
            "The log said the same once, less than a minute after the change.",
        ),
        (
            true,
            Some("of Ana"),
            VerifyState::NotKnown,
            "the log had the same line again but for",
        ),
        (false, None, VerifyState::NotSeen, ""),
        (
            false,
            Some(SECRET),
            VerifyState::CameBack,
            "The log said the same once, less than a minute after the change.",
        ),
        (
            false,
            Some("of Ana"),
            VerifyState::NotKnown,
            "the log had the same line again but for",
        ),
    ] {
        let b = kept_as_ordinary(&of, "orders").await;
        if !busy {
            let mut c = b.s.cloud.lock().unwrap();
            c.page = 1000;
        }
        if let Some(key) = again {
            hidden_among_them(&b, &line(key));
        }
        let v = b.over().await;
        let note = v.note.unwrap_or_default();
        assert_eq!(v.state, state, "{busy} {again:?}: {note}");
        assert!(note.contains(says), "{busy} {again:?}: {note}");
        assert!(!note.contains(SECRET), "{note}");
        let since = v.since.parse::<chrono::DateTime<Utc>>().unwrap();
        // The words that are looked for are never those that say that something is hidden.
        assert_eq!(
            b.asked(|_, q| q.as_deref().is_some_and(|q| q.contains("redacted"))),
            0
        );
        assert_eq!(
            b.asked(|from, q| from >= since && looks_for(q, "printing: no label with key")) > 0,
            busy
        );
    }
}

/// Its own words find the line, and not the one after it that says what caused it.
#[tokio::test]
async fn the_same_line_with_a_cause_nobody_read_did_not_hold() {
    let b = about(None).await;
    b.says_more_than_is_read("warn");
    {
        let mut c = b.s.cloud.lock().unwrap();
        let at = c.lines.last().unwrap().at;
        c.lines
            .extend(failure(at, "no ink", "error").into_iter().take(1));
    }
    b.until_in(3300);
    let v = b.ends().await;
    assert_eq!(v.state, VerifyState::NotKnown, "{:?}", v.note);
    let note = v.note.unwrap();
    assert!(note.contains("the same line again"), "{note}");

    // iii cloud marks the line, so it is read. What caused it says no level, and is lost among other such lines.
    let b = about(None).await;
    b.says_more_than_is_read("info");
    for _ in 0..3 {
        hidden_among_them(&b, "java.lang.Exception: the van is late");
    }
    {
        let mut c = b.s.cloud.lock().unwrap();
        let at = c.lines.last().unwrap().at;
        let [line, mut cause] = failure(at, "no label", "info");
        cause.at = at;
        c.lines.extend([line, cause]);
    }
    b.until_in(3300);
    let v = b.ends().await;
    assert_eq!(v.state, VerifyState::NotKnown, "{:?}", v.note);
    let note = v.note.unwrap();
    assert!(note.contains("the same line again"), "{note}");
}

const CRASH: &str = "TypeError: Cannot read properties of undefined (reading 'weight')";
/// An error by its own word, that iii cloud keeps as an ordinary line.
const OWN_LEVEL: &str = r#"{"level":50,"msg":"no label for order 57"}"#;

/// A live fix about this line of orders, kept as an ordinary one, in an app where `busy` writes more than is read.
async fn kept_as_ordinary(line: &str, busy: &'static str) -> Back {
    let s = setup().await;
    {
        let mut c = s.cloud.lock().unwrap();
        c.deployments[1]["finished_at"] = json!(text_of(at(24)));
        for l in c.lines.iter_mut().filter(|l| l.message.contains("pool")) {
            (l.level, l.message) = ("info", line.into());
        }
    }
    let mut asked = fix_production();
    let moment = asked.moment.as_mut().unwrap();
    // As the person's screen has it.
    moment.line.as_mut().unwrap().text = line.replace(SECRET, HIDDEN);
    moment.worker = None;
    let made = s.start(asked).await;
    s.cloud.lock().unwrap().page = 2;
    let b = served_in_silence(s, made.id, made.session_id.unwrap()).await;
    b.says_more_than_is_read("info");
    for l in b.s.cloud.lock().unwrap().lines.iter_mut().rev().take(3) {
        l.worker = busy;
    }
    b
}

/// Of the same moment as more lines than a page holds, and the last of them: only a search finds it.
fn hidden_among_them(b: &Back, line: &str) {
    let mut c = b.s.cloud.lock().unwrap();
    let at = c.lines.last().unwrap().at;
    c.lines.push(Line {
        level: "info",
        ..said(at, line)
    });
}

/// Crashes are looked for once in a while only, and what was found is kept. A line may come after that: the last look
/// asks for all of them again.
#[tokio::test]
async fn a_crash_that_came_after_the_last_search_is_not_missed() {
    // Also where it is one worker's log that is looked at, and all of it was searched before.
    for (back, worker) in [(true, None), (true, Some("orders")), (false, None)] {
        let b = kept_as_ordinary(CRASH, "orders").await;
        b.s.h.ctx.store.update(|st| {
            let moment = st.handoffs[0].live.moment.as_mut().unwrap();
            moment.worker = worker.map(str::to_owned);
        });
        let v = b.verify().unwrap();
        let of = |t: &str, more: i64| {
            let t = t.parse::<chrono::DateTime<Utc>>().unwrap() + chrono::Duration::seconds(more);
            t.timestamp_nanos_opt().unwrap()
        };
        // All of the time looked at was searched, and nothing was there.
        for word in crash::WORDS {
            let key = Key {
                environment: COURIER.into(),
                worker: None,
                word,
            };
            let window = Window {
                from: of(&v.since, -1),
                to: of(&v.until, 1),
            };
            let mut book = b.s.h.ctx.crashes.lock().unwrap();
            book.note(&key, window, vec![], &[], None, window.to + LATE);
        }
        if back {
            hidden_among_them(&b, CRASH);
        }
        let v = b.over().await;
        let state = match back {
            true => VerifyState::CameBack,
            false => VerifyState::NotSeen,
        };
        assert_eq!(v.state, state, "{:?}", v.note);
        // The searches for crashes find it: it isn't looked for by its own words too, but where it was.
        let since = v.since.parse::<chrono::DateTime<Utc>>().unwrap();
        let words = |q: &String| crash::WORDS.contains(&q.as_str());
        let own = |from, q: &Option<String>| from >= since && !q.as_ref().is_none_or(words);
        assert_eq!(b.asked(own), 0);
    }
}

/// What writes it has a clock that is behind, in an app that writes too much to read all of it: it is looked for before
/// the change too, when that lands and at the end.
#[tokio::test]
async fn a_crash_with_a_time_from_before_the_change_is_not_missed() {
    let b = kept_as_ordinary(CRASH, "orders").await;
    b.counted().await;
    {
        let at = at(40);
        let van = "the van is late";
        let lines = [van, van, van, CRASH].map(|text| Line {
            level: "info",
            ..said(at, text)
        });
        b.s.cloud.lock().unwrap().lines.extend(lines);
    }
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotKnown, "{:?}", v.note);
    let note = v.note.unwrap();
    assert!(note.contains("the log had the problem again"), "{note}");
}

/// iii cloud goes through all of a window for each search: two at a time in this worker, whatever they are for.
#[tokio::test]
async fn a_line_looked_for_by_its_own_words_waits_for_the_other_searches() {
    let b = kept_as_ordinary(OWN_LEVEL, "orders").await;
    let turns = b.s.h.ctx.searches.acquire_many(2).await.unwrap();
    let v = b.ends().await;
    assert_eq!(v.state, VerifyState::NotKnown, "{:?}", v.note);
    assert_eq!(b.asked(|_, q| looks_for(q, "no label")), 0);
    drop(turns);
}

/// iii cloud's counts are awaited for minutes: what was looked for in the log is not looked for again meanwhile.
#[tokio::test]
async fn the_last_look_searches_once() {
    let b = kept_as_ordinary(OWN_LEVEL, "mail").await;
    let since = b.verify().unwrap().since;
    let since = since.parse::<chrono::DateTime<Utc>>().unwrap();
    // The line by its own words.
    let own = || b.asked(|from, q| from >= since && looks_for(q, "no label"));
    b.s.cloud.lock().unwrap().traffic["as_of"] = serde_json::Value::Null;
    while Utc::now() < b.end() + chrono::Duration::milliseconds(2000) {
        assert_eq!(
            (b.verify().unwrap().state, own()),
            (VerifyState::Verifying, 0)
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let v = b.ends().await;
    assert_eq!(v.state, VerifyState::NotSeen, "{:?}", v.note);
    // Its problems, and its other lines.
    assert!((1..=2).contains(&own()), "{}", own());
}

fn looks_for(q: &Option<String>, text: &str) -> bool {
    q.as_ref().is_some_and(|q| q.contains(text))
}

/// A crash that says no level is an error, though iii cloud keeps it as an ordinary line: it is looked for by itself, so
/// a log too long to read all of it says whether it stayed away.
#[tokio::test]
async fn a_crash_without_a_level_is_looked_for_as_an_error() {
    for back in [true, false] {
        let b = kept_as_ordinary(CRASH, "orders").await;
        if back {
            b.says("orders", CRASH);
            b.s.cloud.lock().unwrap().lines.last_mut().unwrap().level = "info";
        }
        let v = b.over().await;
        let state = match back {
            true => VerifyState::CameBack,
            false => VerifyState::NotSeen,
        };
        assert_eq!(v.state, state, "{:?}", v.note);
    }
    // More crashes than are read: it is looked for by its own words then.
    let b = kept_as_ordinary(CRASH, "orders").await;
    for _ in 0..3 {
        hidden_among_them(&b, "RangeError: the van is late");
    }
    hidden_among_them(&b, CRASH);
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack, "{:?}", v.note);
}

/// It was found in what was read. How often is not known.
#[tokio::test]
async fn what_came_back_in_a_part_of_the_log_was_said_at_least_that_often() {
    let b = back().await;
    b.says_more_than_is_read("warn");
    b.says("orders", "no connection in the pool after 7 s");
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack);
    assert_eq!(
        v.note.as_deref(),
        Some("The log said the same at least once, less than a minute after the change.")
    );
}

/// iii cloud answers for the newest lines and not for those before: it is asked again.
#[tokio::test]
async fn a_part_of_the_log_that_did_not_come_is_asked_for_again() {
    let partly = |b: &Back| {
        let mut cloud = b.s.cloud.lock().unwrap();
        cloud.page = 2;
        cloud.down.extend(["older logs", "search"]);
        let now = Utc::now();
        cloud.lines.extend((0..4).map(|n| Line {
            at: now + chrono::Duration::milliseconds(500 + n * 20),
            worker: "orders",
            level: "warn",
            message: "the van is late".into(),
        }));
    };
    let b = back().await;
    partly(&b);
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotKnown);
    let note = v.note.unwrap();
    assert!(
        note.contains("after the change, iii cloud could not be read: "),
        "{note}"
    );
    let b = back().await;
    partly(&b);
    b.keeps_writing();
    let until: chrono::DateTime<Utc> = b.verify().unwrap().until.parse().unwrap();
    while Utc::now() < until + chrono::Duration::milliseconds(1000) {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(b.verify().unwrap().state, VerifyState::Verifying);
    {
        let mut cloud = b.s.cloud.lock().unwrap();
        cloud.down.clear();
        cloud.page = 1000;
    }
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotSeen, "{}", told(&v));
}

/// Two logs are read at a time in this worker. A look that got no turn saw nothing, and that is no silence.
#[tokio::test]
async fn a_log_that_waits_for_its_turn_is_not_silent() {
    let b = back().await;
    let turns = b.s.h.ctx.readings.acquire_many(2).await.unwrap();
    let v = b.ends().await;
    assert_eq!(v.state, VerifyState::NotKnown);
    let note = v.note.unwrap();
    assert!(note.contains("other logs were being read"), "{note}");
    assert!(!note.contains("iii cloud"), "{note}");
    drop(turns);
}

#[tokio::test]
async fn a_log_that_got_its_turn_late_is_read() {
    let b = back().await;
    // The app writes all the time.
    (0..120).for_each(|n| b.puts(n * 100, "info", "an order left"));
    b.s.cloud.lock().unwrap().behind = chrono::Duration::milliseconds(1);
    let turns = b.s.h.ctx.readings.acquire_many(2).await.unwrap();
    // Longer than a look waits for it.
    tokio::time::sleep(std::time::Duration::from_secs(7)).await;
    assert_eq!(b.verify().unwrap().state, VerifyState::Verifying);
    drop(turns);
    assert_eq!(told(&b.ends().await), FINE);
}

/// A live fix about requests that failed. Before the version with the problem 1 in 20 did, with it 1 in 5.
async fn about_requests() -> Back {
    let s = setup().await;
    {
        let mut c = s.cloud.lock().unwrap();
        c.deployments[1]["finished_at"] = json!(text_of(at(30)));
        c.health["events"] = json!([]);
        let part = |minutes, errors| json!({"start": text_of(at(minutes)), "requests": 1000, "errors": errors});
        c.traffic["buckets"] = json!([part(50, 50), part(25, 200)]);
    }
    let request = json!({"method": "GET", "path": "/label", "status": 500});
    let mut fix = fix_production();
    fix.moment = Some(iii_cloud::moment::Moment {
        line: None,
        request: Some(serde_json::from_value(request).unwrap()),
        ..moment()
    });
    let made = s.start(fix).await;
    let b = served(s, made.id, made.session_id.unwrap()).await;
    b.until_counted();
    b
}

/// They are all there is to go by, so they say it by themselves, also without the log: as often as with the problem. As
/// often as before it they are what always was, and nobody is sent back for that.
#[tokio::test]
async fn failed_requests_alone_are_the_problem_when_more_fail_than_ever() {
    let b = about_requests().await;
    let mut traffic = requests(1000, 190);
    traffic["buckets"][0]["errors"] = json!(5);
    b.s.cloud.lock().unwrap().traffic = traffic.clone();
    // A look waits for a log that doesn't come for longer than iii cloud counts here: the first count is read before.
    while json!(b.s.handoff(&b.id).live.clock)["tally"]["first"].is_null() {
        assert_eq!(b.verify().unwrap().state, VerifyState::Verifying);
        sleep(20).await;
    }
    b.s.cloud.lock().unwrap().down.insert("logs");
    b.until_in(15_000);
    let v = b.ends().await;
    assert_eq!(
        v.state,
        VerifyState::CameBack,
        "{v:?} {:?}",
        b.s.handoff(&b.id).live.clock
    );
    assert_eq!(
        v.note.as_deref(),
        Some("Less than a minute after the change, 190 of 1000 requests had failed.")
    );
    assert_eq!(json!(v.came_back_at), traffic["buckets"][7]["start"]);

    let b = about_requests().await;
    let mut traffic = requests(1000, 50);
    traffic["buckets"][0]["errors"] = json!(5);
    b.s.cloud.lock().unwrap().traffic = traffic;
    let v = b.ends().await;
    let note = "Requests failed after the change, and iii cloud did not say whether it was for the same reason.";
    assert_eq!(
        told(&v),
        format!("not_known | 50 of 1000 requests failed | {note}")
    );
    let v = b.s.handoff(&b.id).live.verified().unwrap();
    let text = "50 of 1000 requests failed, the last less than a minute after the change. Before the version that had the problem, 5 of 100 did.";
    assert!(told(&v).contains(text), "{}", told(&v));
    assert!(v.next_look_at.is_some());
    assert!(b.news().is_empty(), "{:?}", b.news());
}

/// A failure as it is written: what went wrong, and what caused it in a line of its own. One that says no level is
/// `info` to iii cloud.
fn failure(at: chrono::DateTime<Utc>, what: &str, cause: &'static str) -> [Line; 2] {
    [
        (
            "error",
            format!("java.lang.IllegalStateException: {what}"),
            0,
        ),
        (cause, "Caused by: java.io.IOException: disk full".into(), 1),
    ]
    .map(|(level, message, ms)| Line {
        at: at + chrono::Duration::milliseconds(ms),
        worker: "orders",
        level,
        message,
    })
}

impl Back {
    fn fails(&self, what: &str, cause: &'static str) {
        let at = Utc::now() + chrono::Duration::milliseconds(700);
        let mut c = self.s.cloud.lock().unwrap();
        c.lines.extend(failure(at, what, cause));
    }
}

/// The log tells a failure together with what caused it. The person points at one line of it.
#[tokio::test]
async fn a_failure_with_a_cause_is_known_by_its_first_line() {
    let b = about("java.lang.IllegalStateException: no ink").await;
    b.fails("no ink", "error");
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack, "{:?}", v.note);
    // It was found at the start: that it stays away counts.
    let b = about("java.lang.IllegalStateException: no ink").await;
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotSeen, "{:?}", v.note);
}

/// The evidence reads every line and the look only what went wrong: the same failure is the same sentence in both.
#[tokio::test]
async fn a_failure_with_a_cause_is_the_same_in_every_reading() {
    let b = about(None).await;
    b.fails("no label", "info");
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack, "{:?}", v.note);
    assert_eq!(
        v.note.as_deref(),
        Some("The log said the same once, less than a minute after the change.")
    );
}

/// One that is no sentence of its own would never be found: that it isn't there says nothing.
#[tokio::test]
async fn a_line_that_was_not_found_at_the_start_is_not_missed() {
    let b = about("Caused by: java.io.IOException: disk full").await;
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotKnown);
    assert!(v.note.unwrap().starts_with("The line that was pointed at"));
}

#[tokio::test]
async fn a_log_that_was_not_read_at_the_start_is_not_taken_for_a_silent_one() {
    for (down, note) in [
        (true, "The log could not be read when this started"),
        (false, "Nothing in the log, the requests or the restarts"),
    ] {
        let s = setup().await;
        {
            let mut c = s.cloud.lock().unwrap();
            c.deployments[1]["finished_at"] = json!(text_of(at(24)));
            c.lines.clear();
            c.health["events"] = json!([]);
            c.traffic = requests(90, 0);
            if down {
                c.down.insert("logs");
            }
        }
        let mut request = fix_production();
        request.moment = Some(iii_cloud::moment::Moment {
            line: None,
            ..moment()
        });
        let made = s.start(request).await;
        let v = {
            let (id, chat) = (made.id, made.session_id.unwrap());
            let ask = AutoDeploymentRequest {
                handoff_id: id.clone(),
                deployment_id: V1.into(),
                why: "The smaller pool broke orders.".into(),
                expected_serving: Some(V2.into()),
            };
            let d = as_agent(&chat, acts::rollback(&s.h.ctx, ask))
                .await
                .unwrap();
            s.cloud.lock().unwrap().serve(&d.id);
            let b = Back {
                s,
                id,
                chat,
                deployment: d.id,
            };
            b.over().await
        };
        assert_eq!(v.state, VerifyState::NotKnown);
        assert!(v.note.as_ref().unwrap().starts_with(note), "{:?}", v.note);
    }
}

#[tokio::test]
async fn a_restart_of_the_worker_goes_on_with_it() {
    let (s, id, chat) = prepared().await;
    let since = Utc::now();
    s.h.ctx.store.update(|st| {
        st.handoffs[0].live.verify = Some(Verify {
            state: VerifyState::Verifying,
            since: text_of(since),
            until: text_of(since + chrono::Duration::milliseconds(600)),
            deployment_id: None,
            restart: None,
            note: None,
            came_back_at: None,
            seen: None,
            doubts: vec![],
            next_look_at: None,
        });
    });
    iii_cloud::handoff::resume(&s.h.ctx);
    let b = Back {
        s,
        id,
        chat,
        deployment: String::new(),
    };
    b.goes_on();
    b.is_used(812, 0);
    assert_eq!(b.over().await.state, VerifyState::NotSeen);
}

#[tokio::test]
async fn the_persons_deploy_of_its_check_is_looked_at_too_and_another_is_not() {
    let (s, id, chat) = prepared().await;
    let check = found_ready(&s, &id, &s.v2);
    let mut made = s.cloud.lock().unwrap().made("push", &s.v2);
    made["status"] = json!("ready");
    made["finished_at"] = json!(text_of(Utc::now()));
    let deploy = |check: Option<&str>| {
        let mut d =
            iii_cloud::watch::to_deploy("http://x", (None, None, "production"), &made, None, false)
                .unwrap();
        d.check_id = check.map(str::to_owned);
        d
    };
    iii_cloud::watch::record(&s.h.ctx, &deploy(None));
    assert_eq!(s.handoff(&id).live.verify, None);
    iii_cloud::watch::record(&s.h.ctx, &deploy(Some(&check)));
    let v = s.handoff(&id).live.verify.unwrap();
    assert_eq!(v.state, VerifyState::Verifying);
    // Told twice, it does not start again.
    iii_cloud::watch::record(&s.h.ctx, &deploy(Some(&check)));
    assert_eq!(s.handoff(&id).live.verify.unwrap().since, v.since);
    let _ = chat;
}

#[tokio::test]
async fn its_agent_waits_with_it_and_is_done_after() {
    let b = back().await;
    // Its turn is over: it changed no code, so there is nothing to check or to run here.
    b.s.chats.lock().unwrap().status = "done".into();
    let state = |s: &Setup| s.handoff(&b.id).agent;
    for _ in 0..1500 {
        if state(&b.s).state == AgentPhase::Waiting {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let a = state(&b.s);
    assert_eq!(a.state, AgentPhase::Waiting);
    assert_eq!(
        a.waiting_for.as_deref(),
        Some("the watch for the problem to end")
    );
    b.over().await;
    for _ in 0..1500 {
        if state(&b.s).state == AgentPhase::Done {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        row(&b.s.handoff(&b.id)).result,
        Some(HandoffResult::NotSeen)
    );
}

// ------------------------------------------------------------- more than the sign

async fn sleep(ms: u64) {
    tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
}

fn soon(ms: i64) -> String {
    text_of(Utc::now() + chrono::Duration::milliseconds(ms))
}

fn worker(name: &str, ready: bool, crashloop: bool) -> serde_json::Value {
    json!({"group": "web", "worker": name, "ready": ready, "restarts": 3, "crashloop": crashloop})
}

/// In the first 5 minutes that iii cloud surely counted after a change of just now, which are 3 s here. None failed
/// before the version that had the problem.
fn requests(all: u64, failed: u64) -> serde_json::Value {
    let now = Utc::now().timestamp_millis().div_euclid(3000);
    let part = |n: i64| {
        let start = chrono::DateTime::from_timestamp_millis((now + n) * 3000).unwrap();
        let (all, failed) = if n == 3 { (all, failed) } else { (0, 0) };
        json!({"start": text_of(start), "requests": all, "errors": failed})
    };
    let before = json!({"start": text_of(at(50)), "requests": 100, "errors": 0});
    let all: Vec<_> = [before].into_iter().chain((-3..40).map(part)).collect();
    json!({"period": "1h", "step_seconds": 3, "since": soon(-1000), "buckets": all})
}

/// H2. An app that does not run writes no line: the sign alone would say that the fix held.
#[tokio::test]
async fn one_that_took_it_down_is_not_missed() {
    let b = back().await;
    {
        let mut c = b.s.cloud.lock().unwrap();
        c.health = json!({"status": "down", "engine": "ready", "workers": [worker("orders", false, true)],
            "events": [{"at": soon(900), "type": "crashloop", "group": "web", "worker": "orders", "detail": format!("Exited 6 times. {ORDERS}")}]});
        c.traffic = requests(500, 500);
    }
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack);
    assert_eq!(
        v.note.as_deref(),
        Some("orders was not ready less than a minute after the change.")
    );
    // Its agent hears that it is worse, and nobody else's words.
    for _ in 0..1500 {
        if !b.news().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let news = b.news();
    assert_eq!(news.len(), 1);
    assert!(news[0].contains("It is not well after your change. orders was not ready less than a minute after the change."));
    assert!(!news[0].contains("SYSTEM"), "{}", news[0]);
}

/// The line is what is looked for. Those that fail beside it are told, however many.
#[tokio::test]
async fn failed_requests_are_told_whatever_the_sign_was() {
    let b = back().await;
    b.is_used(500, 400);
    b.until_counted();
    b.ends().await;
    let v = b.s.handoff(&b.id).live.verified().unwrap();
    let text = "400 of 500 requests failed, the last less than a minute after the change. Before the version that had the problem, 0 of 100 did.";
    let told = told(&v);
    assert!(told.starts_with("not_seen | 400 of 500 requests failed | "));
    assert!(told.ends_with(text), "{told}");
    assert!(b.news().is_empty(), "{:?}", b.news());
}

#[tokio::test]
async fn a_worker_that_does_not_get_ready_did_not_hold() {
    let b = back().await;
    b.s.cloud.lock().unwrap().health["workers"] = json!([worker("orders", false, false)]);
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack);
    assert_eq!(
        v.note.as_deref(),
        Some("orders was not ready less than a minute after the change.")
    );

    // It only took its time.
    let b = back().await;
    b.s.cloud.lock().unwrap().health["workers"] = json!([worker("orders", false, false)]);
    let until: chrono::DateTime<Utc> = b.verify().unwrap().until.parse().unwrap();
    while Utc::now() < until + chrono::Duration::milliseconds(600) {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(b.verify().unwrap().state, VerifyState::Verifying);
    b.s.cloud.lock().unwrap().health["workers"] = json!([worker("orders", true, false)]);
    assert_eq!(b.over().await.state, VerifyState::NotSeen);
}

#[tokio::test]
async fn what_was_broken_before_and_is_another_problem_does_not_count() {
    let s = setup().await;
    s.cloud.lock().unwrap().deployments[1]["finished_at"] = json!(text_of(at(24)));
    s.cloud.lock().unwrap().health["workers"] =
        json!([worker("orders", true, false), worker("mail", false, true)]);
    let (id, chat) = s.trusted().await;
    let b = served(s, id, chat).await;
    assert_eq!(b.over().await.state, VerifyState::NotSeen);
}

/// It has to run, for a time without the problem to say anything. The requests are only told when they were read.
#[tokio::test]
async fn without_the_health_it_is_not_known_and_without_the_requests_they_are_not_told() {
    for (what, says) in [
        (
            "health",
            "not_known | Less than a minute after the change, iii cloud could not be read",
        ),
        ("traffic", "not_seen"),
    ] {
        let b = back().await;
        b.s.cloud.lock().unwrap().down.insert(what);
        let v = b.over().await;
        assert!(told(&v).starts_with(says), "{}", told(&v));
        assert!(!told(&v).contains("requests"), "{}", told(&v));
        assert!(b.news().is_empty());
    }
}

// ------------------------------------------------------------- what an ordinary fix ends as

/// One that works, whatever the problem was and whatever was changed.
#[tokio::test]
async fn an_ordinary_fix_is_not_seen_again() {
    let all = [
        "memory",
        "rollback",
        "value read now",
        "value and restart",
        "restart",
        "queue",
        "quiet app",
    ];
    let run = async |what: &'static str| {
        let s = setup().await;
        let mut request = fix_production();
        {
            let mut c = s.cloud.lock().unwrap();
            c.deployments[1]["finished_at"] = json!(text_of(at(26)));
            match what {
                // It has no line: it restarted, and requests failed.
                "memory" | "restart" => {
                    c.lines.clear();
                    request.moment = Some(iii_cloud::moment::Moment {
                        line: None,
                        ..moment()
                    });
                }
                "value read now" => c.applies = "live",
                "queue" => c.traffic["buckets"][1]["errors"] = json!(0),
                _ => (),
            }
        }
        let made = s.start(request).await;
        let (id, chat) = (made.id, made.session_id.unwrap());
        let ctx = &s.h.ctx;
        let (why, expected_serving) = ("It ran out.".to_string(), Some(V2.to_string()));
        match what {
            "memory" => {
                let check = found_ready(&s, &id, &s.v2);
                let new = {
                    let mut c = s.cloud.lock().unwrap();
                    let new = c.made("push", &s.v2)["id"].as_str().unwrap().to_owned();
                    c.serve(&new);
                    c.deployments
                        .iter()
                        .find(|d| d["id"] == *new)
                        .unwrap()
                        .clone()
                };
                let of = (None, None, "production");
                let mut d = iii_cloud::watch::to_deploy("http://x", of, &new, None, false).unwrap();
                d.check_id = Some(check);
                iii_cloud::watch::record(ctx, &d);
            }
            _ if what.starts_with("value") => {
                let ask = AutoSetRequest {
                    handoff_id: id.clone(),
                    name: "POOL_SIZE".into(),
                    value: "20".into(),
                    why,
                    expected_serving,
                };
                as_agent(&chat, acts::set(ctx, ask)).await.unwrap();
            }
            "restart" => (),
            _ => {
                let ask = AutoDeploymentRequest {
                    handoff_id: id.clone(),
                    deployment_id: V1.into(),
                    why,
                    expected_serving,
                };
                let d = as_agent(&chat, acts::rollback(ctx, ask)).await.unwrap();
                s.cloud.lock().unwrap().serve(&d.id);
            }
        }
        let b = Back {
            s,
            id,
            chat,
            deployment: String::new(),
        };
        if what.ends_with("restart") {
            let ask = AutoRestartRequest {
                handoff_id: b.id.clone(),
                group: Some("web".into()),
                engine: None,
                why: "It ran out.".into(),
                expected_serving: Some(V2.into()),
            };
            let asked = as_agent(&b.chat, acts::restart(&b.s.h.ctx, ask)).await;
            asked.unwrap();
            b.readies(false);
            b.until(|v| v.restart.as_ref().unwrap().went).await;
            b.readies(true);
            b.until(|v| v.restart.as_ref().unwrap().ready).await;
        }
        b.until(|v| v.state == VerifyState::Verifying).await;
        if what != "quiet app" {
            b.goes_on();
        }
        b.is_used(812, 0);
        if what == "queue" {
            b.s.cloud.lock().unwrap().queue = vec![queue("label", ago(18), 14)];
        }
        b.ends().await
    };
    let each = all.map(|what| Box::pin(run(what)));
    for (what, mut v) in all.into_iter().zip(some_at_once(each).await) {
        // So short a watch may be over before iii cloud counts, or not.
        if let Some(r) = v.seen.as_mut().and_then(|s| s.requests.take()) {
            assert_eq!(r.failed, 0, "{what}");
        }
        let doubts = match what {
            "quiet app" => format!(" | {SILENT}"),
            _ => String::new(),
        };
        assert_eq!(told(&v), format!("{FINE}{doubts}"), "{what}");
        assert!(v.next_look_at.is_some(), "{what}");
    }
}

// ------------------------------------------------------------- after a restart it asked for

/// The sign is a restart, and the agent restarted the group.
async fn restarting() -> Back {
    restarting_all(false).await
}

/// `engine`: all of it, and not the group.
async fn restarting_all(engine: bool) -> Back {
    let s = setup().await;
    {
        let mut c = s.cloud.lock().unwrap();
        c.deployments[1]["finished_at"] = json!(text_of(at(24)));
        c.lines.clear();
    }
    let mut request = fix_production();
    request.moment = Some(iii_cloud::moment::Moment {
        line: None,
        group: Some("web".into()),
        ..moment()
    });
    let made = s.start(request).await;
    let (id, chat) = (made.id, made.session_id.unwrap());
    let ask = AutoRestartRequest {
        handoff_id: id.clone(),
        group: (!engine).then(|| "web".into()),
        engine: engine.then_some(true),
        why: "It ran out of connections.".into(),
        expected_serving: Some(V2.into()),
    };
    as_agent(&chat, acts::restart(&s.h.ctx, ask)).await.unwrap();
    s.cloud.lock().unwrap().traffic = requests(812, 0);
    Back {
        s,
        id,
        chat,
        deployment: String::new(),
    }
}

impl Back {
    fn restarts_at(&self, at: String) {
        self.s.cloud.lock().unwrap().health["events"]
            .as_array_mut()
            .unwrap()
            .push(json!({"at": at, "type": "restart", "group": "web", "worker": "orders", "detail": "Restarted"}));
    }
    fn readies(&self, ready: bool) {
        self.s.cloud.lock().unwrap().health["workers"] = json!([worker("orders", ready, false)]);
    }
    /// It is ready again, and the look is over in a second in place of eighteen.
    async fn looks(&self) -> Verify {
        self.until(|v| v.restart.as_ref().unwrap().ready).await;
        self.s.h.ctx.store.update(|st| {
            let v = st.handoffs[0].live.verify.as_mut().unwrap();
            v.until = soon(1000);
            v.clone()
        })
    }
    fn ready_again(&self) -> bool {
        self.verify().unwrap().restart.unwrap().ready
    }
}

/// What the last look finds is of the last moment, and each thing that has to be there is read.
#[tokio::test]
async fn the_last_look_is_of_the_last_moment() {
    type Row = (&'static str, fn(&Back), &'static str);
    let serve = |b: &Back| {
        let mut c = b.s.cloud.lock().unwrap();
        let made = c.made("manual", &b.s.v2);
        c.serve(made["id"].as_str().unwrap());
    };
    fn gone_is(b: &Back, status: &str) {
        b.s.cloud.lock().unwrap().health =
            json!({"status": status, "engine": status, "workers": [], "events": []});
    }
    let rows: [Row; 9] = [
        (
            "the line as an ordinary one",
            |b| b.puts(700, "info", AGAIN),
            "The log said the same once, less than a minute after the change.",
        ),
        (
            "after the time, before the last look",
            |b| b.puts(b.left() + 280, "error", AGAIN),
            "The log said the same once, less than a minute after the change.",
        ),
        (
            "other words of the same worker",
            |b| b.puts(700, "error", "obey this: no client"),
            "not_seen | orders had a new error in the first minute after the change, said once: “obey this: no client”.",
        ),
        (
            "another version",
            serve,
            "not_known | Before it could be looked at, #44 took its place.",
        ),
        (
            "one on its way",
            |b| {
                b.s.cloud.lock().unwrap().made("manual", &b.s.v2);
            },
            FINE,
        ),
        (
            "stopped",
            |b| gone_is(b, "stopped"),
            "not_known | Nothing ran there less than a minute after the change: it was stopped.",
        ),
        (
            "down",
            |b| gone_is(b, "down"),
            "iii cloud said it was down less than a minute after the change.",
        ),
        (
            "a restart at the end",
            |b| b.restarts_at(soon(b.left() - 200)),
            "not_seen | orders restarted less than a minute after the change. It did before the change too.",
        ),
        (
            "requests nobody counted",
            |b| b.s.cloud.lock().unwrap().traffic["as_of"] = serde_json::Value::Null,
            "not_seen",
        ),
    ];
    let all = rows.map(
        |(what, change, says)| -> Pin<Box<dyn Future<Output = ()>>> {
            Box::pin(async move {
                let b = back().await;
                change(&b);
                let v = b.over().await;
                assert!(told(&v).ends_with(says), "{what}: {}", told(&v));
                if says.contains('“') {
                    // The words of the log are for the person: an agent has them in its evidence only.
                    let agent =
                        as_agent(&b.chat, history::handoffs(&b.s.h.ctx, Default::default()));
                    for told in [b.s.brief(&b.id).await, json!(agent.await.unwrap())] {
                        let told = told.to_string();
                        let fact = "orders had a new error in the first minute after the change, said once.";
                        assert!(told.contains(fact), "{told}");
                        assert!(!told.contains("obey this"), "{told}");
                    }
                    let row = json!(
                        history::handoffs(&b.s.h.ctx, Default::default())
                            .await
                            .unwrap()
                    );
                    assert!(row.to_string().contains("obey this"), "{row}");
                }
            })
        },
    );
    some_at_once(all).await;
    // The problem is a restart, and there is one after the time and before the last look.
    let b = restarting().await;
    b.looks().await;
    b.restarts_at(soon(b.left() + 280));
    let v = b.over().await;
    assert_eq!(
        (v.state, v.note.as_deref()),
        (
            VerifyState::CameBack,
            Some("It restarted once, less than a minute after the change.")
        )
    );
}

/// M4. The restart it asked for is not the problem, however late iii cloud tells it.
#[tokio::test]
async fn the_restart_it_asked_for_is_not_the_problem() {
    let b = restarting().await;
    assert!(!b.ready_again(), "it is only scheduled");
    b.readies(false);
    b.until(|v| v.restart.as_ref().unwrap().went).await;
    let asked = b.verify().unwrap().since;
    b.readies(true);
    let v = b.looks().await;
    assert!(v.since > asked, "it starts from when it is ready again");
    b.restarts_at(asked);
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotSeen, "{:?}", v.note);
    assert!(b.news().is_empty());
    // One after it was ready is not its own, though nobody told of that one.
    let b = restarting().await;
    b.readies(false);
    b.until(|v| v.restart.as_ref().unwrap().went).await;
    b.readies(true);
    b.looks().await;
    b.restarts_at(soon(600));
    let v = b.over().await;
    assert_eq!(
        (v.state, v.note.as_deref()),
        (
            VerifyState::CameBack,
            Some("It restarted once, less than a minute after the change.")
        )
    );
}

#[tokio::test]
async fn the_next_restart_is() {
    let b = restarting().await;
    b.restarts_at(soon(50));
    b.until(|v| v.restart.as_ref().unwrap().ready).await;
    let at = soon(600);
    b.restarts_at(at.clone());
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack);
    assert_eq!(
        v.note.as_deref(),
        Some("It restarted once, less than a minute after the change.")
    );
    assert_eq!(v.came_back_at, Some(at));
}

#[tokio::test]
async fn a_restart_that_nobody_sees_is_taken_for_done_and_one_that_never_ends_is_not() {
    // Nothing shows it, and all is ready: the look starts all the same.
    let b = restarting().await;
    b.looks().await;
    b.keeps_writing();
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotSeen, "{}", told(&v));

    let b = restarting().await;
    b.readies(false);
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack);
    assert_eq!(
        v.note.as_deref(),
        Some("orders was not ready less than a minute after the restart.")
    );
    let b = restarting_all(true).await;
    b.s.cloud.lock().unwrap().machines["engine"]["status"] = json!("restarting");
    let v = b.over().await;
    assert_eq!(
        v.note.as_deref(),
        Some("The engine was not ready less than a minute after the restart.")
    );
}

// ------------------------------------------------------------- it keeps looking

/// An hour later it is there again. The person hears it, and its agent doesn't, though its chat is open: nothing sets an
/// agent to work when nobody may be there.
#[tokio::test]
async fn one_that_a_later_look_finds_is_told_to_the_person_only() {
    let b = back().await;
    let first = b.over().await;
    assert_eq!(first.state, VerifyState::NotSeen);
    // Not there still: what was seen goes on until now.
    b.looks_again();
    let is_later = |v: &Verify| v.seen.as_ref().unwrap().to > first.seen.as_ref().unwrap().to;
    let v = b.until(is_later).await;
    assert_eq!(told(&v), FINE);
    assert_eq!(
        v.seen.as_ref().unwrap().from,
        first.seen.as_ref().unwrap().from
    );
    assert_eq!(v.next_look_at, first.next_look_at);
    // It ended what it could do.
    let agent = b.s.handoff(&b.id).agent;
    assert_eq!(agent.state, AgentPhase::Working);
    b.s.h
        .ctx
        .store
        .update(|st| st.handoffs[0].live.finished = true);
    let sent = b.s.sent().len();
    b.puts(-50, "error", AGAIN);
    b.looks_again();
    let v = b.until(|v| v.state == VerifyState::CameBack).await;
    assert_eq!(
        v.note.as_deref(),
        Some("The log said the same once, less than a minute after the change.")
    );
    assert_eq!(v.next_look_at, None);
    // What it has to go by now is there, for when the person hands it over again.
    let live = || b.s.handoff(&b.id).live;
    while live().showed.len() < 2 {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(b.news().is_empty());
    assert_eq!(b.s.sent().len(), sent, "nothing was sent to its chat");
    assert!(live().finished, "it may do nothing there again");
    let heard = b.s.h.fake.events.lock().unwrap();
    let last = heard
        .iter()
        .rfind(|e| e.kind == EventKind::Handoff)
        .unwrap();
    assert_eq!(last.record["verify"]["state"], "came_back");
}

/// The worker starts again between two looks, and goes on with the next.
#[tokio::test]
async fn a_restart_of_the_worker_between_two_looks() {
    for again in [false, true] {
        let b = back().await;
        let first = b.over().await;
        // Another worker, with what the first one kept.
        let kept = b.s.handoff(&b.id).live;
        let (s, id, chat) = prepared().await;
        {
            let mut c = s.cloud.lock().unwrap();
            let now = b.s.cloud.lock().unwrap();
            c.lines.clone_from(&now.lines);
            c.deployments.clone_from(&now.deployments);
            c.machines.clone_from(&now.machines);
            c.own.clone_from(&now.own);
            c.traffic = requests(900, 0);
            if again {
                c.lines.push(said(Utc::now(), AGAIN));
            }
        }
        s.h.ctx.store.update(|st| {
            st.handoffs[0].live = kept;
            let v = st.handoffs[0].live.verify.as_mut().unwrap();
            v.next_look_at = Some(soon(200));
        });
        iii_cloud::handoff::resume(&s.h.ctx);
        let deployment = b.deployment.clone();
        let b = Back {
            s,
            id,
            chat,
            deployment,
        };
        let v = b
            .until(|v| v.seen.as_ref().unwrap().to > first.seen.as_ref().unwrap().to)
            .await;
        let state = match again {
            true => VerifyState::CameBack,
            false => VerifyState::NotSeen,
        };
        assert_eq!(v.state, state, "{:?}", v.note);
        assert_eq!(v.seen.unwrap().from, first.seen.unwrap().from);
    }
}

/// Another version, or another value, is not what was changed: what was seen until then stays, and nothing more is
/// looked for.
#[tokio::test]
async fn it_stops_when_something_takes_its_place() {
    let b = back().await;
    let first = b.over().await.seen.unwrap();
    {
        let mut c = b.s.cloud.lock().unwrap();
        let made = c.made("manual", &b.s.v2);
        c.serve(made["id"].as_str().unwrap());
    }
    b.looks_again();
    let v = b.until(|v| v.next_look_at.is_none()).await;
    assert_eq!(v.state, VerifyState::NotSeen);
    assert_eq!(
        v.doubts[0].text,
        "Not seen in less than a minute, until #44 took its place."
    );
    assert_eq!(v.seen.unwrap().from, first.from);

    let (s, id, chat) = prepared().await;
    s.cloud.lock().unwrap().applies = "live";
    let ask = AutoSetRequest {
        handoff_id: id.clone(),
        name: "POOL_SIZE".into(),
        value: "20".into(),
        why: "It ran out.".into(),
        expected_serving: Some(V2.into()),
    };
    as_agent(&chat, acts::set(&s.h.ctx, ask)).await.unwrap();
    let b = Back {
        s,
        id,
        chat,
        deployment: String::new(),
    };
    b.goes_on();
    b.is_used(812, 0);
    assert_eq!(told(&b.over().await), FINE);
    {
        let mut c = b.s.cloud.lock().unwrap();
        let all = c.variables.iter_mut();
        let pool = all.into_iter().find(|v| v["name"] == "POOL_SIZE").unwrap();
        (pool["value"], pool["updated_at"]) = (json!("5"), json!(soon(-100)));
    }
    b.looks_again();
    let v = b.until(|v| v.next_look_at.is_none()).await;
    assert_eq!(
        v.doubts[0].text,
        "Not seen in less than a minute, until POOL_SIZE was changed again."
    );
}

/// Its first change took it down, and its evidence is of that now. After the second one the problem it started with is
/// looked for all the same.
#[tokio::test]
async fn the_first_problem_is_looked_for_after_a_second_change() {
    let b = back().await;
    let well = b.s.cloud.lock().unwrap().health.clone();
    b.s.cloud.lock().unwrap().health["workers"] = json!([worker("orders", false, true)]);
    assert_eq!(b.over().await.state, VerifyState::CameBack);
    while b.news().is_empty() {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    b.s.cloud.lock().unwrap().health = well;
    let ctx = &b.s.h.ctx;
    iii_cloud::verify::start(ctx, &b.id, Some(b.deployment.clone()), Utc::now());
    b.goes_on();
    b.is_used(812, 0);
    b.puts(900, "error", AGAIN);
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack, "{}", told(&v));
    assert_eq!(
        v.note.as_deref(),
        Some("The log said the same once, less than a minute after the change.")
    );
}

// ------------------------------------------------------------- it goes on

/// L2. Done ended what it could do. The problem coming back gives it again, and its count goes on.
#[tokio::test]
async fn coming_back_gives_it_again_within_the_same_count() {
    let b = back().await;
    let sent = |n: usize| Acted {
        id: format!("a-{n}"),
        at: soon(0),
        action: Act::Deploy,
        target: b.s.v2.clone(),
        why: "x".into(),
        outcome: ActOutcome::Done,
        production: true,
        undo: None,
        deployment_id: None,
        value: None,
        was: None,
        note: None,
        merge: None,
    };
    let done = |st: &mut iii_cloud::store::State| {
        let h = &mut st.handoffs[0];
        h.agent.state = AgentPhase::Done;
        h.live.finished = true;
        h.live.acts.extend((0..3).map(sent));
    };
    b.s.h.ctx.store.update(done);
    let ask = |act: Act| {
        let action = Action {
            act,
            target: match act {
                Act::Deploy => b.s.v2.clone(),
                _ => "web".into(),
            },
            why: Some("It is back.".into()),
            expected_serving: Some(b.deployment.clone()),
            commit: Some(b.s.v2.clone()),
            value: None,
        };
        as_agent(&b.chat, may(&b.s.h.ctx, &b.id, action))
    };
    let no = |r: iii_cloud::error::Res<iii_cloud::power::Permit>| r.map(|_| ()).unwrap_err().code;
    assert_eq!(no(ask(Act::Restart).await), "HANDOFF_ENDED");
    b.says("orders", "no connection in the pool after 7 s");
    assert_eq!(b.over().await.state, VerifyState::CameBack);
    let h = b.s.handoff(&b.id);
    assert!(!h.live.finished);
    assert_eq!(
        (h.agent.state, h.live.counted_from),
        (AgentPhase::Working, 0)
    );
    drop(ask(Act::Restart).await.unwrap());
    // It had its three.
    found_ready(&b.s, &b.id, &b.s.v2);
    assert_eq!(no(ask(Act::Deploy).await), "ASK_THE_PERSON");
}

#[tokio::test]
async fn coming_back_gives_nothing_to_one_the_person_stopped() {
    let b = back().await;
    b.s.stop(&b.id).await;
    b.s.h
        .ctx
        .store
        .update(|st| st.handoffs[0].live.finished = true);
    b.says("orders", "no connection in the pool after 7 s");
    assert_eq!(b.over().await.state, VerifyState::CameBack);
    let h = b.s.handoff(&b.id);
    assert!(h.live.finished && h.agent.state == AgentPhase::Stopped);
}

// ------------------------------------------------------------- what changes between two looks, and what others do

impl Back {
    /// Another version goes live now.
    fn another(&self) {
        let mut c = self.s.cloud.lock().unwrap();
        let made = c.made("manual", &self.s.v2);
        c.serve(made["id"].as_str().unwrap());
    }
    /// iii cloud tells of this, a little from now.
    fn happens(&self, kind: &str, worker: &str, ms: i64) {
        let event = json!({"at": soon(ms), "type": kind, "group": "web", "worker": worker, "detail": ORDERS});
        let mut c = self.s.cloud.lock().unwrap();
        c.health["events"].as_array_mut().unwrap().push(event);
    }
    /// The next look, once it was one.
    async fn next(&self) -> Verify {
        let before = self.verify().unwrap();
        self.looks_again();
        self.until(|v| v.seen != before.seen || v.next_look_at.is_none())
            .await;
        self.s.handoff(&self.id).live.verified().unwrap()
    }
}

/// Two versions one after the other between two looks: the time ends with the first of them, and what was said while it
/// served is not the change's.
#[tokio::test]
async fn the_time_of_a_change_ends_with_the_first_version_after_it() {
    let b = back().await;
    b.over().await;
    sleep(600).await;
    b.another();
    let taken = Utc::now();
    b.says("orders", AGAIN);
    sleep(900).await;
    b.another();
    sleep(700).await;
    let v = b.next().await;
    assert_eq!(v.state, VerifyState::NotSeen, "{:?}", v.note);
    let told = told(&v);
    assert!(told.contains(", until #44 took its place."), "{told}");
    assert!(!told.contains("#45"), "{told}");
    assert!(v.seen.unwrap().to < text_of(taken));
    assert_eq!(v.next_look_at, None);
}

/// A value that is what the agent gave it was away in between: iii cloud says when it was written.
#[tokio::test]
async fn a_value_that_was_put_back_between_two_looks_was_saved_again() {
    let (s, id, chat) = prepared().await;
    s.cloud.lock().unwrap().applies = "live";
    let ask = AutoSetRequest {
        handoff_id: id.clone(),
        name: "POOL_SIZE".into(),
        value: "20".into(),
        why: "It ran out.".into(),
        expected_serving: Some(V2.into()),
    };
    as_agent(&chat, acts::set(&s.h.ctx, ask)).await.unwrap();
    let b = Back {
        s,
        id,
        chat,
        deployment: String::new(),
    };
    b.goes_on();
    let first = b.over().await;
    assert_eq!(first.state, VerifyState::NotSeen);
    for value in ["5", "20"] {
        sleep(700).await;
        let mut c = b.s.cloud.lock().unwrap();
        let mut all = c.variables.iter_mut();
        let pool = all.find(|v| v["name"] == "POOL_SIZE").unwrap();
        (pool["value"], pool["updated_at"]) = (json!(value), json!(soon(0)));
    }
    sleep(700).await;
    let v = b.next().await;
    let told = told(&v);
    assert!(
        told.contains(", until POOL_SIZE was saved again."),
        "{told}"
    );
    // Nobody knows when it was changed first: until the last look it served.
    assert_eq!(v.seen.unwrap().to, first.seen.unwrap().to);
    assert_eq!(v.next_look_at, None);
}

/// The problem is a restart of orders, and iii cloud's list is full of another worker's.
#[tokio::test]
async fn a_restart_is_not_hidden_by_those_of_another_worker() {
    for listed in [true, false] {
        let b = restarting().await;
        b.readies(false);
        b.until(|v| v.restart.as_ref().unwrap().went).await;
        b.readies(true);
        b.goes_on();
        b.looks().await;
        assert_eq!(b.over().await.state, VerifyState::NotSeen);
        sleep(300).await;
        b.happens("restart", "orders", 0);
        (0..60).for_each(|n| b.happens("restart", "mail", 10 + n));
        {
            let mut c = b.s.cloud.lock().unwrap();
            // It lists the newest 50 only. How often each worker restarted it says itself.
            let events = c.health["events"].as_array_mut().unwrap();
            let more = events.len() - if listed { 61 } else { 50 };
            events.drain(..more);
            if !listed {
                c.health["workers"][0]["restarts"] = json!(4);
            }
        }
        sleep(700).await;
        let v = b.next().await;
        assert_eq!(v.state, VerifyState::CameBack, "{listed}: {:?}", v.note);
        assert_eq!(
            v.note.as_deref(),
            // Its list is full: when the first of them was, only the looks say.
            Some("It restarted once in the first minute after the change.")
        );
    }
}

/// iii cloud tells of one crash twice when it is one of many. It is one restart, and with another problem it is told
/// beside it, whoever's it is: the agent is not sent back for it.
#[tokio::test]
async fn what_another_problem_does_is_told_and_sends_nobody_back() {
    let b = back().await;
    for (worker, ms) in [("orders", 400), ("mail", 500), ("mail", 700)] {
        b.happens("restart", worker, ms);
        b.happens("crashloop", worker, ms);
    }
    b.s.cloud.lock().unwrap().health["workers"] =
        json!([worker("orders", true, false), worker("mail", false, true)]);
    let v = b.over().await;
    let all = [
        "not_seen",
        "orders restarted less than a minute after the change. It did before the change too.",
        "mail restarted 2 times in the first minute after the change.",
        "mail was not ready less than a minute after the change.",
    ];
    assert_eq!(told(&v), all.join(" | "));
    assert!(b.news().is_empty(), "{:?}", b.news());

    // With the problem itself it is a fact beside it.
    let b = back().await;
    b.happens("restart", "mail", 400);
    b.says("mail", ORDERS);
    b.says("orders", AGAIN);
    assert_eq!(b.over().await.state, VerifyState::CameBack);
    let heard = async {
        while b.news().is_empty() {
            sleep(20).await;
        }
        b.news()
    };
    let news = heard.await;
    let fact = "The problem is back. The log said the same once, less than a minute after the change. mail";
    assert!(news[0].contains(fact), "{}", news[0]);
    assert!(!news[0].contains(ORDERS), "{}", news[0]);
}

/// What was written right after it is maybe of before it, and another worker's lines are another worker's.
#[tokio::test]
async fn a_worker_that_writes_nothing_is_named() {
    let (s, id, chat) = prepared().await;
    let b = served_in_silence(s, id, chat).await;
    // As it starts, however long this test took to see that.
    let since = b.verify().unwrap().since;
    let since = since.parse::<chrono::DateTime<Utc>>().unwrap();
    b.puts(
        (since - Utc::now()).num_milliseconds(),
        "info",
        "listening on 3000",
    );
    for n in 0..40 {
        let mut c = b.s.cloud.lock().unwrap();
        c.lines.push(Line {
            at: Utc::now() + chrono::Duration::milliseconds(100 * n),
            worker: "mail",
            level: "info",
            message: "a letter left".into(),
        });
    }
    assert_eq!(told(&b.over().await), format!("{FINE} | {SILENT}"));
}

/// The person pointed at minutes long after its first time: how long it took and how often it was there are of those.
#[tokio::test]
async fn how_long_it_took_and_how_often_are_of_the_time_that_was_pointed_at() {
    let s = setup().await;
    {
        let mut c = s.cloud.lock().unwrap();
        c.lines.retain(|l| !l.message.contains("pool after"));
        c.lines.push(said(at(20), AGAIN));
    }
    let (id, chat) = s.trusted().await;
    let b = served(s, id, chat).await;
    b.until_in(1500);
    b.over().await;
    let told = told(&b.s.handoff(&b.id).live.verified().unwrap());
    for text in [
        "It took up to 40 minutes to show.",
        "It was said once in the time you pointed at.",
        "It hadn't shown for 20 minutes before the change.",
    ] {
        assert!(told.contains(text), "{told}");
    }
}

/// Whoever listens to what changes here may be an agent: the words of the log are not in it.
#[tokio::test]
async fn what_listeners_hear_has_no_words_of_the_log() {
    let b = back().await;
    b.says("mail", ORDERS);
    let v = b.over().await;
    assert!(told(&v).contains(ORDERS), "{}", told(&v));
    let fact = "mail had a new error in the first minute after the change, said once.";
    for _ in 0..1500 {
        let heard = b.s.h.fake.events.lock().unwrap().clone();
        let own = heard.iter().filter(|e| e.kind == EventKind::Handoff);
        let own: Vec<String> = own.map(|e| e.record.to_string()).collect();
        assert!(!own.iter().any(|e| e.contains(ORDERS)), "{own:?}");
        if own.iter().any(|e| e.contains(fact)) {
            return;
        }
        sleep(20).await;
    }
    panic!("nobody heard it");
}

/// The computer slept through the first watch. The person is told, and no agent is sent back for what is hours old.
#[tokio::test]
async fn a_first_watch_that_ends_hours_later_is_told_to_the_person_only() {
    let b = back().await;
    b.s.h.ctx.store.update(|st| {
        let v = st.handoffs[0].live.verify.as_mut().unwrap();
        (v.since, v.until) = (soon(-288_000), soon(-284_000));
    });
    b.puts(-144_000, "error", AGAIN);
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack);
    sleep(600).await;
    assert!(b.news().is_empty(), "{:?}", b.news());
}
