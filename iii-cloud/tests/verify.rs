//! After what an agent changed serves: the worker reads the same sign again, for as long as the problem took to show.

mod support;

use chrono::Utc;
use iii_cloud::acts;
use iii_cloud::history::{HandoffResult, row};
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
            .filter(|m| m.contains("The problem is back"))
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
