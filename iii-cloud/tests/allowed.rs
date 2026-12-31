//! The person lets any agent deploy to one environment (`agents::allow`): who can say it, where, and what it opens.

mod support;

use iii_cloud::allowed::{allow, may};
use iii_cloud::error::Res;
use iii_cloud::power::Reach;
use iii_cloud::types::*;
use iii_cloud::{auto, connect};
use serde_json::json;
use support::live::*;
use support::repo::{TEAM, git};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

fn code<T>(r: Res<T>) -> String {
    match r {
        Ok(_) => "ok".into(),
        Err(e) => e.code,
    }
}

fn of(environment: &str, deploy: bool) -> AgentsAllow {
    AgentsAllow {
        environment_id: environment.into(),
        deploy,
    }
}

fn by_check(id: &str) -> AutoDeployRequest {
    AutoDeployRequest {
        handoff_id: None,
        check_id: Some(id.into()),
        why: None,
        expected_serving: None,
    }
}

async fn lets(s: &Setup) {
    let said = as_person(allow(&s.h.ctx, of(STAGING, true))).await.unwrap();
    assert!(said.deploy);
}

fn is_let(s: &Setup) -> bool {
    s.h.ctx
        .store
        .read(|st| st.agents_deploy.contains_key(STAGING))
}

/// Staging is the environment in use, and an agent's commit was found ready there, in no hand-off.
async fn on_staging() -> (Setup, String, String) {
    let s = setup().await;
    let projects = json!({"projects": [s.cloud.lock().unwrap().project]});
    let me = json!({"user": {"id": "u-ana", "email": "ana@example.test", "name": "Ana"},
        "teams": [{"id": TEAM, "name": "acme", "slug": "acme", "role": "owner"}]});
    for (route, answer) in [
        (format!("/api/v1/teams/{TEAM}/projects"), projects),
        ("/api/v1/me".to_string(), me),
    ] {
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .mount(&s.server)
            .await;
    }
    let used = iii_cloud::project::use_project(
        &s.h.ctx,
        UseRequest {
            path: s.checkout.to_string_lossy().into(),
            environment_id: Some(STAGING.into()),
            mode: WorkspaceMode::Worktree,
            cloud_project_id: None,
            from: None,
            source: None,
        },
    )
    .await
    .unwrap();
    let work = used.workspace.unwrap();
    let ws = std::path::Path::new(&work.path);
    std::fs::write(ws.join("orders.js"), "pool(10)\n").unwrap();
    for (k, v) in [("user.name", "Ana"), ("user.email", "ana@example.test")] {
        git(ws, &["config", k, v]);
    }
    git(ws, &["commit", "-qam", "a pool of 10 again"]);
    git(ws, &["push", "-q", "origin", &work.branch]);
    let sha = git(ws, &["rev-parse", "HEAD"]);
    let check = check_of(&s, STAGING, None, &sha);
    (s, check, sha)
}

/// iii cloud deploys what lands on staging's branch by itself.
async fn pushed<T>(s: &Setup, deploy: impl Future<Output = T>) -> T {
    let head = || git(&s.origin, &["rev-parse", "iii-cloud/staging"]);
    let was = head();
    let lands = async {
        while head() == was {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        s.cloud.lock().unwrap().made("push", &head());
        std::future::pending::<()>().await
    };
    tokio::select! {
        out = deploy => out,
        () = lands => unreachable!(),
    }
}

#[tokio::test]
async fn where_the_person_lets_them_any_agent_deploys_with_nobody_there() {
    // iii's own agent, and one of another harness, whose calls don't say which chat they are from.
    for ours in [true, false] {
        let (s, check, sha) = on_staging().await;
        let ctx = &s.h.ctx;
        let deploy = async || match ours {
            true => as_agent("s-night", auto::deploy(ctx, by_check(&check))).await,
            false => as_caller("box:4242", auto::deploy(ctx, by_check(&check))).await,
        };
        let e = deploy().await.unwrap_err();
        assert_eq!(e.code, "AGENTS_NOT_ALLOWED");
        assert!(
            e.message.contains("Agents can deploy here"),
            "{}",
            e.message
        );
        assert_eq!(
            git(&s.origin, &["rev-parse", "iii-cloud/staging"]),
            s.v2,
            "nothing was sent"
        );
        assert!(!status(ctx).await.agents_deploy);

        lets(&s).await;
        assert!(status(ctx).await.agents_deploy);
        let d = pushed(&s, deploy()).await.unwrap();
        assert_eq!(d.commit.sha, sha);
        assert_eq!(git(&s.origin, &["rev-parse", "iii-cloud/staging"]), sha);
        // The person's list says that it was an agent.
        assert_eq!(d.by, Some(DeployBy { agent: None }));

        as_person(allow(ctx, of(STAGING, false))).await.unwrap();
        assert_eq!(code(deploy().await), "AGENTS_NOT_ALLOWED");
    }
}

async fn status(ctx: &std::sync::Arc<iii_cloud::ctx::Ctx>) -> Status {
    iii_cloud::status::status(ctx, StatusRequest::default())
        .await
        .unwrap()
}

#[tokio::test]
async fn only_a_screen_lets_them_and_never_in_production() {
    let s = setup().await;
    let ctx = &s.h.ctx;
    let yes = || allow(ctx, of(STAGING, true));
    assert_eq!(code(as_agent("s-1", yes()).await), "PERSON_ONLY");
    for name in ["cron", "queue", "code-runner", "box:4242"] {
        assert_eq!(code(as_caller(name, yes()).await), "PERSON_ONLY", "{name}");
    }
    assert_eq!(code(yes().await), "PERSON_ONLY");
    let production = as_person(allow(ctx, of(COURIER, true))).await;
    assert_eq!(code(production), "PRODUCTION_IS_THE_PERSONS");
    // What iii cloud says now, not what this machine kept.
    s.cloud.lock().unwrap().staging["production"] = json!(true);
    assert_eq!(code(as_person(yes()).await), "PRODUCTION_IS_THE_PERSONS");
    assert!(s.h.ctx.store.read(|st| st.agents_deploy.is_empty()));
}

#[tokio::test]
async fn one_that_became_production_is_the_persons() {
    let (s, check, _) = on_staging().await;
    lets(&s).await;
    let ctx = &s.h.ctx;
    let going = as_agent("s-1", may(ctx, &check)).await.unwrap();
    s.cloud.lock().unwrap().staging["production"] = json!(true);
    let e = as_agent("s-1", going.writing()).await.unwrap_err();
    assert_eq!(e.code, "PRODUCTION_IS_THE_PERSONS");
    drop(going);
    let again = as_agent("s-1", may(ctx, &check)).await;
    assert_eq!(code(again), "PRODUCTION_IS_THE_PERSONS");
}

#[tokio::test]
async fn what_the_person_takes_back_meanwhile_is_not_sent() {
    let (s, check, _) = on_staging().await;
    lets(&s).await;
    let ctx = &s.h.ctx;
    let going = as_agent("s-1", may(ctx, &check)).await.unwrap();
    as_agent("s-1", going.writing()).await.unwrap();
    // With no answer from iii cloud too: taking it back asks it nothing.
    s.cloud.lock().unwrap().down.insert("everything");
    let back = as_caller("box:4242", allow(ctx, of(STAGING, false))).await;
    assert!(!back.unwrap().deploy);
    let e = as_agent("s-1", going.writing()).await.unwrap_err();
    assert_eq!(e.code, "AGENTS_NOT_ALLOWED");
}

#[tokio::test]
async fn it_opens_a_ready_check_one_at_a_time_and_nothing_else() {
    let (s, check, sha) = on_staging().await;
    lets(&s).await;
    let ctx = &s.h.ctx;
    let ask = async |id: &str| code(as_agent("s-1", may(ctx, id)).await);
    assert_eq!(ask("chk-nope").await, "INVALID_REQUEST");
    // A check of the environment that nobody opened.
    let other = check_of(&s, COURIER, None, &s.v1);
    assert_eq!(ask(&other).await, "AGENTS_NOT_ALLOWED");
    // Two at once: the second waits for its turn.
    let first = as_agent("s-1", may(ctx, &check)).await.unwrap();
    assert_eq!(ask(&check).await, "DEPLOY_BUSY");
    drop(first);
    // iii cloud is at another one.
    s.cloud.lock().unwrap().made("push", &s.v1);
    assert_eq!(ask(&check).await, "DEPLOY_BUSY");
    s.cloud
        .lock()
        .unwrap()
        .deployments
        .retain(|d| d["status"] == "ready");
    assert_eq!(ask(&check).await, "ok");
    ctx.store.update(|st| {
        for c in st.check.iter_mut().chain(st.checks.iter_mut()) {
            c.ready &= c.commit != sha;
        }
    });
    assert_eq!(ask(&check).await, "NOT_READY");
    for (handoff_id, check_id) in [(None, None), (Some("h".into()), Some(check))] {
        let both = AutoDeployRequest {
            handoff_id,
            check_id,
            ..by_check("")
        };
        assert_eq!(code(auto::deploy(ctx, both).await), "INVALID_REQUEST");
    }
}

#[tokio::test]
async fn what_the_person_said_to_one_agent_goes_first() {
    let (s, free, sha) = on_staging().await;
    lets(&s).await;
    let ctx = &s.h.ctx;
    let made = s
        .start(HandoffRequest {
            environment_id: Some(STAGING.into()),
            ..fix()
        })
        .await;
    let chat = made.session_id.unwrap();
    let ask = async |chat: &str, id: &str| code(as_agent(chat, may(ctx, id)).await);
    let own = {
        let c = check_of(&s, STAGING, Some(&made.id), &s.v1);
        assert_ne!(c, free);
        c
    };
    assert_eq!(ask(&chat, &own).await, "ok");
    // It only looks: neither its own check nor another one, from its chat.
    as_person(says(ctx, to(&made.id, Reach::Look)))
        .await
        .unwrap();
    assert_eq!(ask(&chat, &own).await, "NOT_AUTHORIZED");
    assert_eq!(ask(&chat, &free).await, "NOT_AUTHORIZED");
    assert_eq!(ask("s-other", &own).await, "NOT_AUTHORIZED");
    // Another agent was told nothing.
    assert_eq!(ask("s-other", &free).await, "ok", "{sha}");
    // Done, its chat is free for other work, and what it checked while it only looked is still nobody's to deploy.
    let phase = |state: AgentPhase| {
        ctx.store.update(|st| {
            let h = st.handoffs.iter_mut().find(|h| h.id == made.id);
            h.unwrap().agent.state = state;
        })
    };
    phase(AgentPhase::Done);
    assert_eq!(ask(&chat, &free).await, "ok");
    assert_eq!(ask(&chat, &own).await, "NOT_AUTHORIZED");
    assert_eq!(ask("s-other", &own).await, "NOT_AUTHORIZED");
    phase(AgentPhase::Working);
}

#[tokio::test]
async fn an_agent_the_person_stopped_deploys_nothing_there_until_it_is_started_again() {
    let (s, free, _) = on_staging().await;
    lets(&s).await;
    let ctx = &s.h.ctx;
    let there = || HandoffRequest {
        environment_id: Some(STAGING.into()),
        ..fix()
    };
    let ask = async |chat: &str, id: &str| code(as_agent(chat, may(ctx, id)).await);
    let first = s.start(there()).await;
    let chat = first.session_id.unwrap();
    let own = check_of(&s, STAGING, Some(&first.id), &s.v1);
    assert_eq!(ask(&chat, &free).await, "ok");
    s.stop(&first.id).await;
    // Neither the check of its work, nor one it made without saying which work it was of.
    assert_eq!(ask(&chat, &own).await, "HANDOFF_ENDED");
    assert_eq!(ask(&chat, &free).await, "HANDOFF_ENDED");
    assert_eq!(ask("s-other", &free).await, "ok");
    // Another agent's start there takes its place on the record: it is stopped all the same.
    let second = s.start(there()).await;
    let other = second.session_id.unwrap();
    assert_ne!(other, chat);
    assert_eq!(ask(&chat, &free).await, "HANDOFF_ENDED");
    assert_eq!(ask(&other, &free).await, "ok");
    for who in [&chat, &other, "s-other"] {
        assert_ne!(
            ask(who, &own).await,
            "ok",
            "{who}: what the stopped one checked"
        );
    }
    // The person starts it again in the same chat: that is their last word.
    ctx.store.update(|st| {
        let h = st.handoffs.iter_mut().find(|h| h.id == second.id).unwrap();
        h.live.chat = Some(chat.clone());
        h.agent.session_id = Some(chat.clone());
    });
    assert_eq!(ask(&chat, &free).await, "ok");
}

#[tokio::test]
async fn what_can_not_be_written_down_is_said_and_agents_stay_out() {
    let (s, check, _) = on_staging().await;
    let ctx = &s.h.ctx;
    // The disk is full: the store writes next to its file first.
    let tmp = ctx.store.dir().join("state.json.tmp");
    let full = |on: bool| match on {
        true => std::fs::create_dir(&tmp).unwrap(),
        false => std::fs::remove_dir(&tmp).unwrap(),
    };
    full(true);
    let on = as_person(allow(ctx, of(STAGING, true))).await;
    assert_eq!(code(on), "NOT_SAVED");
    assert!(!is_let(&s));
    full(false);
    lets(&s).await;
    full(true);
    let off = as_person(allow(ctx, of(STAGING, false))).await;
    assert_eq!(code(off), "NOT_SAVED");
    let asked = as_agent("s-1", may(ctx, &check)).await;
    assert_eq!(code(asked), "AGENTS_NOT_ALLOWED");
    full(false);
}

#[tokio::test]
async fn it_ends_with_the_sign_in() {
    let s = setup().await;
    lets(&s).await;
    assert!(is_let(&s));
    connect::disconnect(&s.h.ctx, DisconnectRequest {})
        .await
        .unwrap();
    assert!(!is_let(&s));
    // Another iii cloud signs out too, and this one is not taken up again by going back to it.
    let s = setup().await;
    lets(&s).await;
    let was = s.h.ctx.cfg.read().await.clone();
    let mut other = (*was).clone();
    other.cloud_url = "http://other.test".into();
    *s.h.ctx.cfg.write().await = std::sync::Arc::new(other);
    assert_eq!(s.h.ctx.conn().await.status, ConnStatus::SignedOut);
    *s.h.ctx.cfg.write().await = was;
    assert!(!is_let(&s));
}

#[tokio::test]
async fn it_ends_with_the_project_on_this_machine() {
    let (s, _, _) = on_staging().await;
    lets(&s).await;
    // Another environment of the project, and one of another project.
    s.h.ctx.store.update(|st| {
        let project = st.agents_deploy[STAGING].clone();
        assert_eq!(project, COURIER_PROJECT);
        st.agents_deploy.insert("env-dev".into(), project);
        st.agents_deploy.insert("env-far".into(), "far".into());
    });
    // iii cloud can't say which environments the project has.
    s.cloud.lock().unwrap().down.insert("everything");
    let (path, cloud) = s.h.ctx.store.read(|st| {
        let p = st.project.as_ref().unwrap();
        (p.path.clone(), p.cloud_project.clone().unwrap().id)
    });
    let request = ProjectForget {
        path,
        cloud_project_id: cloud,
        confirm: Some(true),
    };
    iii_cloud::project::forget(&s.h.ctx, request).await.unwrap();
    let left = s.h.ctx.store.read(|st| st.agents_deploy.clone());
    assert_eq!(left.into_keys().collect::<Vec<_>>(), ["env-far"]);
}
