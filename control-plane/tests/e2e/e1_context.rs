//! E1: the context of a job survives every asynchronous hop between the agent
//! that asked for the work and the process that does it.
//!
//! A scripted agent turn calls `workflow::start`. The run has three agent
//! nodes in a row, each of which starts a background `sleep` through
//! `shell::exec_bg`. Each node is started by a different kind of tick:
//!
//! * `first`: the tick `workflow::start` enqueues (the queue);
//! * `second`: the tick of `workflow::resume`, after the run was paused and
//!   swept (no context of its own: only what the run stored);
//! * `third`: the tick the finished turn of `second` wakes.
//!
//! Two sessions do the same at once. Pass: for every job
//! `activities::explain(job).chain` runs job → node session → node → run →
//! the session that started the run, and each job names its own run and its
//! own root session, never the other one's.
//!
//! The brief expected job → node → run → session. A workflow *function* node
//! can only call `fp::*` transforms (`workflow/src/functions/start.rs`, rule
//! 8), so the job is started by the *session of an agent node*: the node's
//! session is one more link between the job and its node.

use serde_json::{Value, json};

use crate::support::router::{Reply, Router, Step};
use crate::support::*;

const ALLOW: &[&str] = &[
    "workflow::start",
    "workflow::on-run-completed",
    "harness::observe",
    "shell::exec_bg",
];

fn root_script(tag: &str) -> Vec<Step> {
    let node = |n: usize, reads: Option<&str>| {
        let mut node = json!({ "task": format!("E2E-TAG:{tag}-n{n} start the job of step {n}") });
        if let Some(reads) = reads {
            node["reads"] = json!(reads);
        }
        node
    };
    vec![
        Reply::call(
            "workflow::start",
            json!({
                "title": format!("e2e-{tag}"),
                "nodes": {
                    "first": node(1, None),
                    "second": node(2, Some("first")),
                    "third": node(3, Some("second")),
                }
            }),
        )
        .into(),
        Reply::text("the run is started").into(),
    ]
}

/// The node's session starts its job, then holds until the test lets it end.
fn node_script(router: &Router, tag: &str, n: usize) {
    router.script(
        &format!("{tag}-n{n}"),
        vec![
            Reply::call("shell::exec_bg", sleep_call(&format!("e2e-{tag}-j{n}"))).into(),
            Step::from(Reply::text("the job is started")).after_gate(&format!("g-{tag}-n{n}")),
        ],
    );
}

/// What one of the two sessions does, and what it must see.
async fn flow(iii: &iii_sdk::IIIClient, router: &Router, tag: &str) {
    let session = format!("root-{tag}");
    let (root_tag, root_id) = (format!("root-{tag}"), session_activity(&session));
    router.script(&root_tag, root_script(tag));
    for n in 1..=3 {
        node_script(router, tag, n);
    }
    // The tag a root is addressed by is its session name (see `send`).
    let sent = send(iii, &session, &root_tag, None, ALLOW).await;
    assert!(sent["turn_id"].is_string(), "{sent}");
    wait_turn_done(iii, &session, 60).await;

    let run_id = until(30, || async {
        let listed = call(
            iii,
            "workflow::list",
            json!({ "caller_session_id": session }),
        )
        .await
        .ok()?;
        listed["runs"][0]["run_id"].as_str().map(str::to_owned)
    })
    .await
    .expect("the root started a run");
    let run_activity = activity_id("workflow", "workflow.run", &run_id);

    let check = |n: usize, via: &'static str| {
        let (root_id, run_activity, run_id) =
            (root_id.clone(), run_activity.clone(), run_id.clone());
        async move {
            let job = job_activity(&format!("e2e-{tag}-j{n}"));
            let got = wait_activity(iii, &job, 60).await;
            let links = chain(iii, &job).await;
            if n == 1
                && tag == "A"
                && let Ok(dir) = std::env::var("E2E_WORK_DIR")
            {
                let explain = ok(
                    iii,
                    "control-plane::activities::explain",
                    json!({ "activity_id": job }),
                )
                .await;
                let _ = std::fs::write(
                    std::path::Path::new(&dir).join("explain-e1.json"),
                    serde_json::to_string_pretty(&explain).unwrap_or_default(),
                );
            }
            let ids: Vec<&str> = links.iter().map(|(id, _)| id.as_str()).collect();
            let kinds: Vec<&str> = links.iter().map(|(_, kind)| kind.as_str()).collect();
            let node_activity = activity_id(
                "workflow",
                "workflow.node",
                &format!("{run_id}:{}", ["first", "second", "third"][n - 1]),
            );
            // job -> node session -> node -> run -> root session
            assert_eq!(
                kinds,
                [
                    "agent.session",
                    "workflow.node",
                    "workflow.run",
                    "agent.session"
                ],
                "{tag} job {n} ({via}): the chain {links:?}"
            );
            assert_eq!(ids[1], node_activity, "{tag} job {n} ({via}): the node");
            assert_eq!(ids[2], run_activity, "{tag} job {n} ({via}): the run");
            assert_eq!(ids[3], root_id, "{tag} job {n} ({via}): the root session");
            assert_eq!(
                got["activity"]["workflow_run_id"],
                run_id.as_str(),
                "{tag} job {n} ({via}): the run in the job's context: {got}"
            );
            assert_eq!(
                got["activity"]["workflow_node_id"],
                ["first", "second", "third"][n - 1],
                "{tag} job {n} ({via}): the node in the job's context"
            );
            assert_eq!(
                got["activity"]["root_id"],
                root_id.as_str(),
                "{tag} job {n} ({via}): the root of the job"
            );
            assert_eq!(
                got["activity"]["parent_id"], ids[0],
                "{tag} job {n} ({via})"
            );
        }
    };

    // first: the tick the start enqueued.
    router.wait_gate(&format!("g-{tag}-n1"), 1, 60).await;
    check(1, "queue").await;

    // Pause, let the first node end, sweep: nothing starts while paused.
    ok(iii, "workflow::pause", json!({ "run_id": run_id })).await;
    router.release(&format!("g-{tag}-n1"));
    let first_done = until(60, || async {
        let status = call(iii, "workflow::status", json!({ "run_id": run_id }))
            .await
            .ok()?;
        (status["nodes"]["first"] == "done").then_some(status)
    })
    .await
    .expect("the first node ends while the run is paused");
    ok(iii, "workflow::sweep", json!({})).await;
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    assert!(
        get(iii, &job_activity(&format!("e2e-{tag}-j2")))
            .await
            .is_none(),
        "{tag}: the second node started on a paused run: {first_done}"
    );

    // second: the tick of resume.
    ok(iii, "workflow::resume", json!({ "run_id": run_id })).await;
    router.wait_gate(&format!("g-{tag}-n2"), 1, 60).await;
    check(2, "resume").await;

    // third: the tick the second node's finished turn wakes.
    router.release(&format!("g-{tag}-n2"));
    router.wait_gate(&format!("g-{tag}-n3"), 1, 60).await;
    check(3, "wake").await;
    router.release(&format!("g-{tag}-n3"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_names_its_run_and_session_through_queue_resume_and_wake() {
    let Some(mut stack) = Stack::start("e1", Parts::all()).await else {
        return;
    };
    let router_client = connect(&stack.url, "e2e-router").await;
    let router = Router::start(&router_client);
    let caller = stack.start_control_plane().await;

    // Two sessions at once, never crossed.
    tokio::join!(flow(&caller, &router, "A"), flow(&caller, &router, "B"));

    // Nobody got an answer the script did not plan.
    assert_eq!(router.unexpected(), Vec::<String>::new());

    // Both runs have their own jobs and no job carries the other's run.
    for (mine, other) in [("A", "B"), ("B", "A")] {
        let a = wait_activity(&caller, &job_activity(&format!("e2e-{mine}-j1")), 5).await;
        let b = wait_activity(&caller, &job_activity(&format!("e2e-{other}-j1")), 5).await;
        assert_ne!(
            a["activity"]["workflow_run_id"], b["activity"]["workflow_run_id"],
            "two sessions share a run in their jobs' context"
        );
    }
    let jobs: Vec<Value> = list_all(&caller, json!({ "provider": "shell", "state": "all" })).await;
    for job in &jobs {
        assert!(
            job["parent_id"].is_string(),
            "a job without a parent: {job}"
        );
    }
    router.release_all();
    // The jobs end with the stack (pids tracked), nothing else is left.
    for tag in ["A", "B"] {
        for n in 1..=3 {
            if let Some((pid, _)) = process_of(&caller, &format!("e2e-{tag}-j{n}")).await {
                stack.track_pid(pid);
            }
        }
    }
    drop(router);
}
