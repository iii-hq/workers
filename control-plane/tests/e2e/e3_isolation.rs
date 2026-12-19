//! E3: stopping one project leaves another's work alone.
//!
//! Two sessions in two projects launch the same command (`sleep 600`). A
//! preview of `stop` on project P1 lists only P1's jobs; after the execute,
//! P1's processes are gone and P2's are alive and are the same processes
//! (pid and start time).

use serde_json::{Value, json};

use crate::support::router::Reply;
use crate::support::stack::{is_same_process, start_ticks};
use crate::support::*;

const ALLOW: &[&str] = &["shell::exec_bg"];

fn jobs(project: &str) -> Vec<String> {
    (1..=2).map(|n| format!("e2e-{project}-job{n}")).collect()
}

fn ids(items: &Value) -> Vec<String> {
    items
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {items}"))
        .iter()
        .map(|item| item["activity_id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_is_stopped_without_touching_the_other() {
    let Some(mut stack) = Stack::start("e3", Parts::all()).await else {
        return;
    };
    let router_client = connect(&stack.url, "e2e-router").await;
    let router = router::Router::start(&router_client);
    let caller = stack.start_control_plane().await;

    let projects = [("p1", "prj_E2E_ONE"), ("p2", "prj_E2E_TWO")];
    for (name, project) in projects {
        let mut steps: Vec<router::Step> = jobs(name)
            .iter()
            .map(|job| Reply::call("shell::exec_bg", sleep_call(job)).into())
            .collect();
        steps.push(Reply::text("the jobs are started").into());
        router.script(&format!("s-{name}"), steps);
        send(
            &caller,
            &format!("session-{name}"),
            &format!("s-{name}"),
            Some(project),
            ALLOW,
        )
        .await;
        wait_turn_done(&caller, &format!("session-{name}"), 60).await;
    }

    let mut alive: Vec<(String, u32, u64)> = Vec::new();
    for (name, project) in projects {
        for job in jobs(name) {
            let got = wait_activity(&caller, &job_activity(&job), 30).await;
            assert_eq!(got["activity"]["project_id"], project, "{job}: {got}");
            let pid = got["activity"]["process"]["pid"].as_u64().expect("a pid") as u32;
            let ticks = start_ticks(pid).expect("the process runs");
            stack.track_pid(pid);
            alive.push((name.to_owned(), pid, ticks));
        }
    }

    let preview = ok(
        &caller,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "project_id": "prj_E2E_ONE" } }),
    )
    .await;
    let will_apply = ids(&preview["will_apply"]);
    for job in jobs("p1") {
        assert!(
            will_apply.contains(&job_activity(&job)),
            "{job} is missing from {preview}"
        );
    }
    for job in jobs("p2") {
        let id = job_activity(&job);
        assert!(
            !will_apply.contains(&id),
            "P2's {job} is in the preview of P1: {preview}"
        );
        assert!(
            !ids(&preview["kept_shared"]).contains(&id) && !ids(&preview["impacted"]).contains(&id),
            "P2's {job} shows up in the preview of P1: {preview}"
        );
    }
    for id in &will_apply {
        let got = get(&caller, id).await.expect("a listed activity exists");
        assert_eq!(
            got["activity"]["project_id"], "prj_E2E_ONE",
            "{id} is not P1's"
        );
    }

    let executed = ok(
        &caller,
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": "e3" }),
    )
    .await;
    assert!(
        matches!(executed["status"].as_str(), Some("completed" | "accepted")),
        "{executed}"
    );

    for (name, pid, ticks) in &alive {
        if name == "p1" {
            let gone = until(15, || async {
                (!is_same_process(*pid, *ticks)).then_some(())
            })
            .await;
            assert!(gone.is_some(), "P1's process {pid} is still alive");
        }
    }
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    for (name, pid, ticks) in &alive {
        if name == "p2" {
            assert!(is_same_process(*pid, *ticks), "P2's process {pid} died");
        }
    }
    for job in jobs("p1") {
        let stopped = until(15, || async {
            let got = get(&caller, &job_activity(&job)).await?;
            matches!(
                got["activity"]["observed_state"].as_str(),
                Some("stopped" | "failed" | "completed")
            )
            .then_some(())
        })
        .await;
        assert!(stopped.is_some(), "{job} is not terminal in the inventory");
    }
    for job in jobs("p2") {
        let got = get(&caller, &job_activity(&job)).await.unwrap();
        assert_eq!(got["activity"]["observed_state"], "running", "{job}");
    }
    assert_eq!(router.unexpected(), Vec::<String>::new());
}
