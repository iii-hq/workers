//! After what an agent changed serves: the worker reads the same sign again, for as long as the problem took to show.

mod support;

use chrono::Utc;
use iii_cloud::acts;
use iii_cloud::history::{HandoffResult, row};
use iii_cloud::power::{Act, ActOutcome, Acted, Action, may};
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

async fn served(s: Setup, id: String, chat: String) -> Back {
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
    s.cloud.lock().unwrap().serve(&d.id);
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
        for _ in 0..600 {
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
    /// The log says this, a little from now.
    fn says(&self, worker: &'static str, message: &str) {
        self.s.cloud.lock().unwrap().lines.push(Line {
            at: Utc::now() + chrono::Duration::milliseconds(700),
            worker,
            level: "error",
            message: message.into(),
        });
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

#[tokio::test]
async fn it_held_when_the_sign_stayed_away() {
    let b = back().await;
    let v = b.verify().unwrap();
    assert_eq!(v.deployment_id.as_deref(), Some(b.deployment.as_str()));
    // Another worker's words, and other words of the same worker, are not it.
    b.says("mail", "no connection in the pool after 3 s");
    b.says("orders", "the pool is ready after 3 s");
    let v = b.over().await;
    assert_eq!(
        (v.state, &v.note),
        (
            VerifyState::Held,
            &Some("Nobody used it in that time, so this says little.".into())
        )
    );
    assert!(Utc::now().to_rfc3339() >= v.until);
    assert!(b.news().is_empty());
    // Whoever listens hears it.
    let told =
        b.s.h
            .fake
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.kind == EventKind::Handoff && e.record["verify"]["state"] == "held");
    assert!(told);
    let mut h = b.s.handoff(&b.id);
    assert_eq!(row(&h).result, None, "its agent is still at it");
    h.agent.state = AgentPhase::Done;
    assert_eq!(row(&h).result, Some(HandoffResult::Held));
}

#[tokio::test]
async fn it_came_back_and_the_agent_hears_it_without_the_words_of_the_log() {
    let b = back().await;
    b.says("orders", "no connection in the pool after 7 s");
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack);
    assert_eq!(v.note.as_deref(), Some("The log said the same once."));
    for _ in 0..100 {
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

#[tokio::test]
async fn what_cannot_be_read_did_not_hold() {
    let b = back().await;
    b.s.cloud.lock().unwrap().down.insert("logs");
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::NotKnown);
    assert!(v.note.unwrap().starts_with("iii cloud could not be read"));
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
        });
    });
    iii_cloud::handoff::resume(&s.h.ctx);
    let b = Back {
        s,
        id,
        chat,
        deployment: String::new(),
    };
    assert_eq!(b.over().await.state, VerifyState::Held);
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
    for _ in 0..100 {
        if state(&b.s).state == AgentPhase::Waiting {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let a = state(&b.s);
    assert_eq!(a.state, AgentPhase::Waiting);
    assert_eq!(a.waiting_for.as_deref(), Some("the problem to stay gone"));
    b.over().await;
    for _ in 0..200 {
        if state(&b.s).state == AgentPhase::Done {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(row(&b.s.handoff(&b.id)).result, Some(HandoffResult::Held));
}

// ------------------------------------------------------------- held is more than the sign

fn soon(ms: i64) -> String {
    text_of(Utc::now() + chrono::Duration::milliseconds(ms))
}

fn worker(name: &str, ready: bool, crashloop: bool) -> serde_json::Value {
    json!({"group": "web", "worker": name, "ready": ready, "restarts": 3, "crashloop": crashloop})
}

fn requests(all: u64, failed: u64) -> serde_json::Value {
    json!({"period": "1h", "step_seconds": 300, "since": soon(-1000), "as_of": soon(3000),
        "buckets": [{"start": soon(1000), "requests": all, "errors": failed}]})
}

/// H2. An app that does not run writes no line: the sign alone would say that the fix held.
#[tokio::test]
async fn one_that_took_it_down_never_held() {
    let b = back().await;
    {
        let mut c = b.s.cloud.lock().unwrap();
        c.health = json!({"status": "down", "engine": "ready", "workers": [worker("orders", false, true)],
            "events": [{"at": soon(900), "type": "crashloop", "group": "web", "worker": "orders", "detail": format!("Exited 6 times. {ORDERS}")}]});
        c.traffic = requests(500, 500);
    }
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack);
    assert_eq!(v.note.as_deref(), Some("orders is crashing over and over."));
    // Its agent hears that it is worse, and nobody else's words.
    for _ in 0..100 {
        if !b.news().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let news = b.news();
    assert_eq!(news.len(), 1);
    assert!(news[0].contains("It is not well after your change. orders is crashing"));
    assert!(!news[0].contains("SYSTEM"), "{}", news[0]);
}

#[tokio::test]
async fn failed_requests_are_read_whatever_the_sign_was() {
    let b = back().await;
    b.s.cloud.lock().unwrap().traffic = requests(500, 400);
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack);
    assert_eq!(v.note.as_deref(), Some("400 of 500 requests failed."));

    // Fewer than when it was found: it held, and they are told.
    let b = back().await;
    b.s.cloud.lock().unwrap().traffic = requests(500, 5);
    let v = b.over().await;
    assert_eq!(
        (v.state, v.note.as_deref()),
        (VerifyState::Held, Some("5 of 500 requests failed."))
    );
}

#[tokio::test]
async fn a_worker_that_does_not_get_ready_did_not_hold() {
    let b = back().await;
    b.s.cloud.lock().unwrap().health["workers"] = json!([worker("orders", false, false)]);
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack);
    assert_eq!(v.note.as_deref(), Some("orders is not ready."));

    // It only took its time.
    let b = back().await;
    b.s.cloud.lock().unwrap().health["workers"] = json!([worker("orders", false, false)]);
    let until: chrono::DateTime<Utc> = b.verify().unwrap().until.parse().unwrap();
    while Utc::now() < until + chrono::Duration::milliseconds(600) {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(b.verify().unwrap().state, VerifyState::Verifying);
    b.s.cloud.lock().unwrap().health["workers"] = json!([worker("orders", true, false)]);
    assert_eq!(b.over().await.state, VerifyState::Held);
}

#[tokio::test]
async fn what_was_broken_before_and_is_another_problem_does_not_count() {
    let s = setup().await;
    s.cloud.lock().unwrap().deployments[1]["finished_at"] = json!(text_of(at(24)));
    s.cloud.lock().unwrap().health["workers"] =
        json!([worker("orders", true, false), worker("mail", false, true)]);
    let (id, chat) = s.trusted().await;
    let b = served(s, id, chat).await;
    assert_eq!(b.over().await.state, VerifyState::Held);
}

#[tokio::test]
async fn without_the_health_or_the_requests_nobody_says_it_held() {
    for what in ["health", "traffic"] {
        let b = back().await;
        b.s.cloud.lock().unwrap().down.insert(what);
        let v = b.over().await;
        assert_eq!(v.state, VerifyState::NotKnown, "{what}");
        assert!(v.note.unwrap().starts_with("iii cloud could not be read"));
        assert!(b.news().is_empty());
    }
}

// ------------------------------------------------------------- after a restart it asked for

/// The sign is a restart, and the agent restarted the group.
async fn restarting() -> Back {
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
        group: Some("web".into()),
        engine: None,
        why: "It ran out of connections.".into(),
        expected_serving: Some(V2.into()),
    };
    as_agent(&chat, acts::restart(&s.h.ctx, ask)).await.unwrap();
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
    b.restarts_at(soon(600));
    let v = b.over().await;
    assert_eq!(
        (
            v.state,
            v.note.as_deref().unwrap_or_default().contains("restarted")
        ),
        (VerifyState::Held, false),
        "{v:?}"
    );
    assert!(b.news().is_empty());
}

#[tokio::test]
async fn the_next_restart_is() {
    let b = restarting().await;
    b.restarts_at(soon(50));
    b.until(|v| v.restart.as_ref().unwrap().ready).await;
    b.restarts_at(soon(600));
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack);
    assert_eq!(v.note.as_deref(), Some("It restarted once."));
}

#[tokio::test]
async fn a_restart_that_nobody_sees_is_taken_for_done_and_one_that_never_ends_is_not() {
    // Nothing shows it, and all is ready: the look starts all the same.
    let b = restarting().await;
    b.looks().await;
    assert_eq!(b.over().await.state, VerifyState::Held);

    let b = restarting().await;
    b.readies(false);
    let v = b.over().await;
    assert_eq!(v.state, VerifyState::CameBack);
    assert_eq!(
        v.note.as_deref(),
        Some("orders is not ready since the restart.")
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
