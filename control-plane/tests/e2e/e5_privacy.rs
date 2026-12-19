//! E5: what the control plane never stores, answers or logs.
//!
//! Shell jobs start with a sentinel (`SENTINEL-<uuid>`) in their arguments,
//! environment, stdin and working directory, in a project that is shared with
//! iii cloud and whose history is synced (turned on by a person, as a local
//! call without session baggage). One job is stopped, so history has more than
//! a start. Then no sentinel may appear in the bytes of `control-plane.db`,
//! `-wal` and `-shm` (read while the control plane runs and again after it is
//! killed), in `activities::history`, `resources::usage`, `federation::view`,
//! `federation::history`, `activities::get`, or in the control plane's log.
//!
//! Not covered: a browser tab's URL query and fragment (no browser in the
//! stack).

use std::path::Path;

use serde_json::{Value, json};

use crate::support::router::Reply;
use crate::support::*;

const JOBS: usize = 3;

fn sentinel(what: &str) -> String {
    format!("SENTINEL-{}-{what}", uuid::Uuid::new_v4().simple())
}

/// Every file of the control plane's data directory that is a database file.
fn db_bytes(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.contains(".db") {
            files.push((name, std::fs::read(entry.path()).unwrap_or_default()));
        }
    }
    files
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    let needle = needle.as_bytes();
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test(flavor = "multi_thread")]
async fn no_secret_of_a_job_is_stored_answered_or_logged() {
    let Some(mut stack) = Stack::start("e5", Parts::all()).await else {
        return;
    };
    let router_client = connect(&stack.url, "e2e-router").await;
    let router = router::Router::start(&router_client);
    let caller = stack.start_control_plane().await;

    let (arg, env, stdin, cwd_name) = (
        sentinel("arg"),
        sentinel("env"),
        sentinel("stdin"),
        sentinel("cwd"),
    );
    let sentinels = [&arg, &env, &stdin, &cwd_name];
    let cwd = stack.root.join("data/work").join(&cwd_name);
    std::fs::create_dir_all(&cwd).expect("the working directory");

    // A project of the harness, with its folder.
    let folder = stack.root.join("data/work");
    let created = ok(
        &caller,
        "harness::projects::create",
        json!({ "name": "e2e-privacy", "color": "teal", "folders": [folder.display().to_string()] }),
    )
    .await;
    let project = created["project"]["id"]
        .as_str()
        .or_else(|| created["id"].as_str())
        .unwrap_or_else(|| panic!("no project id in {created}"))
        .to_owned();

    // A person shares the project and turns the history sync on.
    ok(
        &caller,
        "control-plane::federation::set",
        json!({ "sharing": true, "history_sync": true, "projects": { project.clone(): true } }),
    )
    .await;

    let jobs: Vec<String> = (1..=JOBS).map(|n| format!("e2e-secret-{n}")).collect();
    let mut steps: Vec<router::Step> = jobs
        .iter()
        .map(|job| {
            Reply::call(
                "shell::exec_bg",
                json!({
                    "job_id": job,
                    "command": "sh",
                    "args": ["-c", "sleep 600", arg],
                    "env": { "E2E_SECRET": env },
                    "stdin": stdin,
                    "cwd": cwd.display().to_string(),
                }),
            )
            .into()
        })
        .collect();
    steps.push(Reply::text("the jobs are started").into());
    router.script("s-secret", steps);
    send(
        &caller,
        "session-secret",
        "s-secret",
        Some(&project),
        &["shell::exec_bg"],
    )
    .await;
    wait_turn_done(&caller, "session-secret", 60).await;

    for job in &jobs {
        let got = wait_activity(&caller, &job_activity(job), 30).await;
        assert_eq!(
            got["activity"]["project_id"],
            project.as_str(),
            "{job}: {got}"
        );
        let pid = got["activity"]["process"]["pid"].as_u64().expect("a pid") as u32;
        stack.track_pid(pid);
        // The sentinels did reach the job (so their absence below means something).
        let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let environ = std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
        assert!(contains(&cmdline, &arg), "{job} did not get its argument");
        assert!(
            contains(&environ, &env),
            "{job} did not get its environment"
        );
        let cwd_link = std::fs::read_link(format!("/proc/{pid}/cwd")).unwrap_or_default();
        assert!(
            cwd_link.to_string_lossy().contains(&cwd_name),
            "{job} is not in its cwd: {cwd_link:?}"
        );
    }
    // Something besides a start in the history.
    ok(&caller, "shell::kill", json!({ "job_id": jobs[0] })).await;
    until(30, || async {
        let got = get(&caller, &job_activity(&jobs[0])).await?;
        (got["activity"]["observed_state"] != "running").then_some(())
    })
    .await
    .expect("the stopped job is not running");

    // The answers that exist must not be vacuous: the shared view shows the
    // project and its jobs, and the history sync has entries.
    let view = ok(&caller, "control-plane::federation::view", json!({})).await;
    assert!(
        view.to_string().contains(&jobs[1]) || view.to_string().contains("e2e-privacy"),
        "the shared view shows nothing of the shared project: {view}"
    );
    let fed_history = until(30, || async {
        let h = ok(
            &caller,
            "control-plane::federation::history",
            json!({ "after_seq": 0 }),
        )
        .await;
        h["entries"]
            .as_array()
            .is_some_and(|e| !e.is_empty())
            .then_some(h)
    })
    .await
    .expect("the synced history has entries");

    let mut answers: Vec<(String, Value)> = vec![
        ("federation::view".into(), view),
        ("federation::history".into(), fed_history),
        (
            "resources::usage".into(),
            ok(
                &caller,
                "control-plane::resources::usage",
                json!({ "project_id": project, "window": "30m" }),
            )
            .await,
        ),
    ];
    for job in &jobs {
        let id = job_activity(job);
        answers.push((
            format!("activities::get {job}"),
            ok(
                &caller,
                "control-plane::activities::get",
                json!({ "activity_id": id }),
            )
            .await,
        ));
        answers.push((
            format!("activities::history {job}"),
            ok(
                &caller,
                "control-plane::activities::history",
                json!({ "activity_id": id }),
            )
            .await,
        ));
    }
    answers.push((
        "activities::list".into(),
        json!(list_all(&caller, json!({ "state": "all" })).await),
    ));
    let mut leaks: Vec<String> = Vec::new();
    for (name, answer) in &answers {
        let text = answer.to_string();
        for secret in sentinels {
            if text.contains(secret.as_str()) {
                leaks.push(format!("{name} answers with {secret}"));
            }
        }
    }

    let log = stack.log_text("control-plane");
    for secret in sentinels {
        if log.contains(secret.as_str()) {
            leaks.push(format!("the log has {secret}"));
        }
    }

    // The bytes on disk, while the control plane runs and after it is gone.
    let data = stack.root.join("data/control-plane");
    let mut seen_files = Vec::new();
    for phase in ["running", "killed"] {
        if phase == "killed" {
            stack.kill("control-plane");
        }
        let files = db_bytes(&data);
        seen_files = files
            .iter()
            .map(|(n, b)| format!("{n}:{}", b.len()))
            .collect();
        for (name, bytes) in &files {
            for secret in sentinels {
                if contains(bytes, secret) {
                    leaks.push(format!("{name} ({phase}) has {secret}"));
                }
            }
        }
    }
    assert!(
        seen_files
            .iter()
            .any(|f| f.starts_with("control-plane.db:")),
        "no control-plane.db in {data:?}: {seen_files:?}"
    );
    assert!(leaks.is_empty(), "E5 found:\n- {}", leaks.join("\n- "));
}
