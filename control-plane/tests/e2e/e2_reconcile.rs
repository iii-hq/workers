//! E2: the inventory after the control plane was away is what the providers
//! say, and nothing that was alive was touched.
//!
//! 10 `FakeProvider` activities and 10 real `sleep` jobs; SIGKILL on the
//! control plane only. While it is down: 5 new jobs, 3 jobs killed through
//! `shell::kill`, 4 changes in the fake provider (two finished, one added,
//! one removed). Then it starts again.
//!
//! Variant: the ide is killed and started again while the control plane is up.
//! The old jobs are no longer the ide's to report; they stay `observed` with
//! an `orphan` attention item and none of them is stopped.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::support::fake::FakeProcess;
use crate::support::stack::{is_same_process, start_ticks};
use crate::support::*;

fn external_ids(rows: &[Value], provider: &str) -> BTreeSet<String> {
    let prefix = format!("default:{provider}:");
    rows.iter()
        .map(|r| {
            let id = r["id"].as_str().unwrap();
            // `<ns>:<provider>:<kind>:<external_id>`
            id.strip_prefix(&prefix)
                .and_then(|rest| rest.split_once(':'))
                .map(|(_, ext)| ext.to_owned())
                .unwrap_or_else(|| panic!("odd id {id}"))
        })
        .collect()
}

async fn start_job(iii: &iii_sdk::IIIClient, job: &str) {
    ok(iii, "shell::exec_bg", sleep_call(job)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_inventory_after_a_crash_is_the_providers_truth() {
    let Some(bins) = stack::bin_dir() else { return };
    let parts = Parts {
        agents: false,
        ide: true,
        system: true,
    };
    let Some(mut stack) = Stack::start("e2", parts).await else {
        return;
    };
    let mut fake = FakeProcess::start(&bins, &stack.url, "fake", 10).await;
    let caller = connect(&stack.url, "e2e-caller").await;

    let pre: Vec<String> = (0..10).map(|n| format!("e2e-pre-{n}")).collect();
    for job in &pre {
        start_job(&caller, job).await;
    }
    stack.spawn_control_plane();
    wait_ready(&caller, 60).await;
    let seen = until(60, || async {
        let jobs = list_all(&caller, json!({ "provider": "shell", "state": "active" })).await;
        let fakes = list_all(&caller, json!({ "provider": "fake", "state": "active" })).await;
        (jobs.len() == 10 && fakes.len() == 10).then_some(())
    })
    .await;
    assert!(
        seen.is_some(),
        "the control plane did not see the 20 activities"
    );

    // The processes that are alive now.
    let mut alive: Vec<(String, u32, u64)> = Vec::new();
    for job in &pre {
        let got = wait_activity(&caller, &job_activity(job), 10).await;
        let pid = got["activity"]["process"]["pid"].as_u64().expect("a pid") as u32;
        stack.track_pid(pid);
        alive.push((job.clone(), pid, start_ticks(pid).unwrap()));
    }

    // The control plane goes away without warning.
    stack.kill("control-plane");

    let new: Vec<String> = (0..5).map(|n| format!("e2e-new-{n}")).collect();
    for job in &new {
        start_job(&caller, job).await;
    }
    let killed: Vec<&String> = pre.iter().take(3).collect();
    for job in &killed {
        ok(&caller, "shell::kill", json!({ "job_id": job })).await;
    }
    let ids = fake.ids().await;
    fake.finish(&ids[0]).await;
    fake.finish(&ids[1]).await;
    let added = fake.add(1).await;
    fake.command(&format!("remove {}", ids[2])).await;
    let finished: BTreeSet<String> = ids[..2].iter().cloned().collect();
    let removed = ids[2].clone();

    // It comes back.
    stack.spawn_control_plane();
    wait_ready(&caller, 60).await;

    // Fake provider: the active set is the provider's, less what it finished.
    let truth: BTreeSet<String> = fake
        .ids()
        .await
        .into_iter()
        .filter(|id| !finished.contains(id))
        .collect();
    assert!(truth.contains(&added[0]) && !truth.contains(&removed));
    let converged = until(30, || async {
        let rows = list_all(&caller, json!({ "provider": "fake", "state": "active" })).await;
        (external_ids(&rows, "fake") == truth).then_some(())
    })
    .await;
    assert!(
        converged.is_some(),
        "fake inventory {:?} != truth {truth:?}",
        external_ids(
            &list_all(&caller, json!({ "provider": "fake", "state": "active" })).await,
            "fake"
        )
    );
    for id in finished.iter().chain([&removed]) {
        let got = get(&caller, &activity_id("fake", "fake.item", id))
            .await
            .expect("kept in history");
        assert!(
            matches!(
                got["activity"]["observed_state"].as_str(),
                Some("completed" | "stopped")
            ),
            "{id} should be terminal: {got}"
        );
    }

    // ide: what `shell::list` says is running is what the inventory shows.
    let listed = ok(&caller, "shell::list", json!({})).await;
    let running: BTreeSet<String> = listed["jobs"]
        .as_array()
        .unwrap_or_else(|| panic!("shell::list: {listed}"))
        .iter()
        .filter(|j| j["status"] == "running")
        .map(|j| j["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(running.len(), 7 + 5);
    let mut failures: Vec<String> = Vec::new();
    let jobs_ok = until(30, || async {
        let rows = list_all(&caller, json!({ "provider": "shell", "state": "active" })).await;
        (external_ids(&rows, "shell") == running).then_some(())
    })
    .await;
    if jobs_ok.is_none() {
        failures.push(format!(
            "after the restart the inventory shows {:?} active, the ide runs {running:?}: jobs killed while the control plane was away stay `running` (the ide's snapshot carries `revision: 0` for them, so the merge keeps the stored record)",
            external_ids(&list_all(&caller, json!({ "provider": "shell", "state": "active" })).await, "shell")
        ));
    }
    let everything = list_all(&caller, json!({ "provider": "shell", "state": "all" })).await;
    let all_ids: Vec<&str> = everything
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        all_ids.len(),
        all_ids.iter().collect::<BTreeSet<_>>().len(),
        "duplicate ids"
    );
    assert_eq!(all_ids.len(), 15, "10 old and 5 new jobs: {all_ids:?}");
    for job in &killed {
        let got = get(&caller, &job_activity(job)).await.unwrap();
        if !matches!(
            got["activity"]["observed_state"].as_str(),
            Some("stopped" | "failed" | "completed")
        ) {
            failures.push(format!(
                "{job} was killed while the control plane was down but is {}",
                got["activity"]["observed_state"]
            ));
        }
    }
    for job in &new {
        let got = get(&caller, &job_activity(job))
            .await
            .expect("a job started while it was away");
        assert_eq!(got["activity"]["observed_state"], "running");
        let pid = got["activity"]["process"]["pid"].as_u64().unwrap() as u32;
        stack.track_pid(pid);
        alive.push((job.clone(), pid, start_ticks(pid).unwrap()));
    }
    // Every process that was alive and was not killed still is, and the same.
    let survivors: Vec<&(String, u32, u64)> = alive
        .iter()
        .filter(|(job, _, _)| !killed.contains(&job))
        .collect();
    for (job, pid, ticks) in &survivors {
        assert!(is_same_process(*pid, *ticks), "{job} (pid {pid}) died");
    }

    // Variant: the ide restarts with the control plane up.
    stack.kill("ide");
    let lost = until(30, || async {
        let rows = list_all(&caller, json!({ "provider": "shell", "state": "active" })).await;
        rows.iter()
            .all(|r| r["observed_state"] == "unknown" || r["reason"] == "provider_lost")
            .then_some(())
    })
    .await;
    assert!(lost.is_some(), "the jobs of a dead ide stay running");
    stack.spawn_worker("ide");
    wait_function(&caller, "shell::exec_bg", 60).await;
    let orphaned = until(60, || async {
        let rows = list_all(&caller, json!({ "provider": "shell", "state": "active" })).await;
        (rows.len() == survivors.len()
            && rows.iter().all(|r| {
                r["observed_state"] == "running"
                    && r["management"] == "observed"
                    && r["reason"] == "provider_lost"
            }))
        .then_some(rows)
    })
    .await;
    let orphaned = orphaned.unwrap_or_else(|| panic!("old jobs are not observed orphans"));
    let attention = ok(
        &caller,
        "control-plane::attention::list",
        json!({ "state": "open" }),
    )
    .await;
    let orphan_items: BTreeSet<String> = attention["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["kind"] == "orphan")
        .map(|i| i["activity_id"].as_str().unwrap_or_default().to_owned())
        .collect();
    for row in &orphaned {
        assert!(
            orphan_items.contains(row["id"].as_str().unwrap()),
            "no orphan item for {}: {attention}",
            row["id"]
        );
    }
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    for (job, pid, ticks) in &survivors {
        assert!(
            is_same_process(*pid, *ticks),
            "{job} (pid {pid}) was stopped by the ide restart"
        );
    }
    fake.stop().await;
    assert!(
        failures.is_empty(),
        "E2 found:\n- {}",
        failures.join("\n- ")
    );
}
