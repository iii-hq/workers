use crate::exec::error::ExecError;
use crate::functions::types::{
    KillRequest, KillResponse, KillSessionJobsRequest, KillSessionJobsResponse,
};
use crate::jobs::{self, JobStatus, StoppedBy};

pub async fn handle(req: KillRequest) -> Result<KillResponse, ExecError> {
    kill(req, None).await
}

/// `shell::stop-job`: the same, by a person. The job says so.
pub async fn handle_person(req: KillRequest) -> Result<KillResponse, ExecError> {
    kill(req, Some(StoppedBy::Person)).await
}

async fn kill(req: KillRequest, by: Option<StoppedBy>) -> Result<KillResponse, ExecError> {
    // Return the TYPED ExecError (not its JSON string): main.rs's
    // `.map_err(Error::from)` lifts it to `Error::Remote`, so the S-code
    // lands as the top-level wire `code` and an agent's single shell:: error
    // handler works here too. job-not-found maps to S211; operational kill
    // failures below use S216 (the exec/fs "other io" code).
    let handle = jobs::get(&req.job_id)
        .await
        .ok_or_else(|| crate::functions::status::no_such_job(&req.job_id))?;

    let mut h = handle.lock().await;
    if h.record.status != JobStatus::Running {
        return Ok(KillResponse {
            job_id: req.job_id,
            killed: false,
            status: h.record.status.clone(),
            reason: Some("not running".into()),
        });
    }
    // Every way below ends it.
    h.record.stopped_by = by;

    // Branch 1: the in-handle Child is still present (job spawned but its drain
    // task has not yet taken the Child). We still own the un-reaped Child, so
    // the pid cannot have been recycled — SIGKILL the whole process group
    // (it leads its session from spawn) so a command that already forked cannot leave
    // descendants running after we report killed: true. The group SIGKILL is
    // the authoritative kill; start_kill() is best-effort on the leader (it can
    // race the group signal and find the leader already a zombie — that error
    // is not a kill failure, so don't surface it). Reaping is left to the drain
    // task's wait().
    if let Some(child) = h.child.as_mut() {
        crate::exec::host::kill_process_group(child.id());
        let _ = child.start_kill();
        h.record.status = JobStatus::Killed;
        h.record.finished_at_ms = Some(jobs::now_ms());
        return Ok(KillResponse {
            job_id: req.job_id,
            killed: true,
            status: h.record.status.clone(),
            reason: None,
        });
    }

    // Branch 2: a RUNNING host bg job whose drain task already took the Child out
    // of the handle (the common case — child is None almost immediately after
    // spawn). We do NOT signal a bare pid here: the drain task may be between its
    // `wait()` reaping the child and acquiring the lock to flip status, so the pid
    // could already be free for OS reuse — signalling it could hit an unrelated
    // process (and the worker may run as root). Instead, mark the job Killed and
    // notify its kill-signal channel; the drain task, which still owns the
    // un-reaped Child, kills the process group safely while the pid is guaranteed
    // live, and its finalize-once guard preserves this Killed status + timestamp.
    if h.host_pid.is_some() {
        h.record.status = JobStatus::Killed;
        h.record.finished_at_ms = Some(jobs::now_ms());
        let status = h.record.status.clone();
        let notify = jobs::kill_signal_for(&req.job_id);
        // Release the handle lock BEFORE notifying so the woken drain task can
        // acquire it immediately to perform the group-kill and finalize.
        drop(h);
        if let Some(n) = notify {
            n.kill.notify_one();
        }
        return Ok(KillResponse {
            job_id: req.job_id,
            killed: true,
            status,
            reason: None,
        });
    }

    // Branch 3: true sandbox-backed job (host_pid None) — no host child process at
    // all. The in-VM process is reachable only through `sandbox::exec`, which has
    // no cancel hook. Mark the record Killed so shell::status / shell::list reflect
    // the cancellation; the late call response captures stdout/stderr but won't
    // overwrite this status (see the `already_killed` guard in
    // functions::exec_bg::spawn_sandbox_job).
    h.record.status = JobStatus::Killed;
    h.record.finished_at_ms = Some(jobs::now_ms());
    Ok(KillResponse {
        job_id: req.job_id,
        killed: true,
        status: h.record.status.clone(),
        reason: Some(
            "sandbox::exec has no cancel hook; the in-VM process will run \
             until its timeout_ms expires"
                .into(),
        ),
    })
}

/// `shell::kill-session-jobs`: kill every running job the given harness
/// sessions own, through the same per-job paths as `shell::kill`.
pub async fn handle_session(req: KillSessionJobsRequest) -> KillSessionJobsResponse {
    let mut killed = Vec::new();
    for jobs::OwnedJob { job_id, .. } in jobs::running_owned_by(&req.session_ids).await {
        // A job that finished or was pruned since the scan has nothing to kill.
        if let Ok(resp) = handle(KillRequest { job_id }).await
            && resp.killed
        {
            killed.push(resp.job_id);
        }
    }
    KillSessionJobsResponse { killed }
}

#[cfg(test)]
mod missing_job_tests {
    use super::*;
    use crate::functions::types::KillRequest;

    #[tokio::test]
    async fn killing_missing_job_returns_typed_s211() {
        let err = handle(KillRequest {
            job_id: "job-does-not-exist".into(),
        })
        .await
        .expect_err("missing job must error");
        // Assert the TYPED ExecError carries the S-code, not a JSON string.
        assert_eq!(err.code, "S211");
        assert!(err.message.contains("no such job"));
        // Same text as shell::status: says where the record went.
        assert_eq!(
            err.message,
            crate::functions::status::no_such_job("job-does-not-exist").message
        );
    }

    /// Pin the wire contract: the handler's `Err` lifts to
    /// `Error::Remote { code: "S211", .. }`, which the engine SDK maps to
    /// the wire `code` verbatim — NOT the `invocation_failed`/Handler collapse.
    #[tokio::test]
    async fn killing_missing_job_lifts_to_remote_s211() {
        let err = handle(KillRequest {
            job_id: "job-does-not-exist".into(),
        })
        .await
        .expect_err("missing job must error");
        match iii_sdk::errors::Error::from(err) {
            iii_sdk::errors::Error::Remote { code, message, .. } => {
                assert_eq!(code, "S211");
                assert!(message.contains("no such job"));
            }
            other => panic!("expected Error::Remote, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod sandbox_kill_tests {
    use super::*;
    use crate::functions::types::KillRequest;
    use crate::jobs::{self, JobHandle, JobRecord};
    use std::sync::Arc;
    use tokio::sync::Mutex;

    #[tokio::test]
    async fn killing_sandbox_job_returns_caveat_reason() {
        // Insert a Running sandbox-backed job (child=None) directly into JOBS.
        let id = format!("job-{}", uuid::Uuid::new_v4());
        let record = JobRecord {
            id: id.clone(),
            argv: vec!["echo".into(), "x".into()],
            started_at_ms: jobs::now_ms(),
            finished_at_ms: None,
            status: JobStatus::Running,
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
            stopped_by: None,
        };
        jobs::JOBS.map.lock().await.insert(
            id.clone(),
            Arc::new(Mutex::new(JobHandle {
                record,
                finalized: false,
                child: None,
                host_pid: None,
                owner_session_id: None,
                started_for: None,
            })),
        );

        let resp = handle(KillRequest { job_id: id.clone() }).await.unwrap();
        assert!(resp.killed);
        assert_eq!(resp.status, JobStatus::Killed);
        let reason = resp
            .reason
            .expect("sandbox kill must include caveat reason");
        assert!(reason.contains("sandbox::exec"));
        assert!(reason.contains("timeout_ms"));

        // Cleanup.
        jobs::JOBS.map.lock().await.remove(&id);
    }
}

#[cfg(test)]
mod host_kill_tests {
    use super::*;
    use crate::config::ShellConfig;
    use crate::exec::host::build_command;
    use crate::exec::policy::ExecOverrides;
    use crate::functions::types::KillRequest;
    use crate::jobs::{self, JobHandle, JobRecord};
    use std::sync::Arc;
    use tokio::sync::Mutex;

    fn open_cfg() -> ShellConfig {
        let mut c = ShellConfig {
            env: crate::config::EnvConfig::inherit_all(),
            max_output_bytes: 4096,
            ..Default::default()
        };
        c.compile_denylist().unwrap();
        c
    }

    fn pid_alive(pid: u32) -> bool {
        // SAFETY: signal 0 only performs permission/existence checking.
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }

    /// A RUNNING host bg job whose drain task already owns the `Child`
    /// (`child: None` in the handle) is terminated by `shell::kill` through the
    /// kill-signal channel: `kill::handle` marks it Killed and notifies; the REAL
    /// drain task (driven here via `spawn_host_job`) group-kills the live process
    /// while it still owns the un-reaped Child. We assert the OS process dies
    /// within a tight 3s deadline and the response carries no sandbox caveat.
    /// (The previous bare-pid SIGKILL was removed: the pid could be reused after
    /// the drain task's `wait()` reaped the child, risking an unrelated kill.)
    #[cfg(unix)]
    #[tokio::test]
    async fn killing_running_host_job_terminates_the_real_child() {
        use crate::jobs::{GAUGE_TEST_GUARD, HOST_SWEEP_TEST_GUARD};
        use std::time::{Duration, Instant};

        // spawn_host_job() reserves a running slot and bumps RUNNING_JOBS, so
        // take the gauge guard FIRST (same order as exec_bg.rs host-path tests)
        // to serialize with the +1/-1 gauge assertions in jobs.rs, then the
        // sweep guard to serialize on the global JOBS map.
        let _gauge_gate = GAUGE_TEST_GUARD.lock().await;
        let _guard = HOST_SWEEP_TEST_GUARD.lock().await;

        let mut cfg = open_cfg();
        cfg.max_timeout_ms = 60_000; // hard cap well past the test window
        cfg.max_concurrent_jobs = 64;
        // Drive the REAL spawn path so a real drain task is listening on the
        // kill-signal channel (a faked handle cannot be killed — by design).
        let resp = crate::functions::exec_bg::spawn_host_job(
            None,
            None,
            Arc::new(cfg),
            vec!["sleep".to_string(), "30".to_string()],
            ExecOverrides::default(),
        )
        .await
        .expect("spawn host bg job");
        let id = resp.job_id;

        // The drain task records the child's pid on the handle (host_pid).
        let pid = jobs::get(&id)
            .await
            .expect("job exists")
            .lock()
            .await
            .host_pid
            .expect("host bg job has a pid");
        assert!(pid_alive(pid), "child should be alive before kill");

        let resp = handle(KillRequest { job_id: id.clone() }).await.unwrap();
        assert!(resp.killed, "running host job must report killed");
        assert_eq!(resp.status, JobStatus::Killed);
        assert!(
            resp.reason.is_none(),
            "host kill must NOT return the sandbox caveat reason"
        );

        // TIGHT deadline: the notified drain task group-kills the process; a
        // SIGKILL'd `sleep 30` dies within milliseconds.
        let start = Instant::now();
        loop {
            if !pid_alive(pid) {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "killed host child (pid {pid}) must die within 3s"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        // Record reflects the cancellation.
        {
            let h = jobs::get(&id).await.expect("job exists");
            let r = h.lock().await;
            assert_eq!(r.record.status, JobStatus::Killed);
            assert!(r.record.finished_at_ms.is_some());
        }

        jobs::JOBS.map.lock().await.remove(&id);
    }

    // Prevents: a job a person stopped taken for a crash, one an agent killed blamed on the
    // person, and one that ended by itself said to be stopped.
    #[cfg(unix)]
    #[tokio::test]
    async fn only_a_persons_stop_says_so() {
        use crate::jobs::{GAUGE_TEST_GUARD, HOST_SWEEP_TEST_GUARD};

        let _gauge_gate = GAUGE_TEST_GUARD.lock().await;
        let _guard = HOST_SWEEP_TEST_GUARD.lock().await;
        for (person, script, expected) in [
            (true, "sleep 30", Some(StoppedBy::Person)),
            (false, "sleep 30", None),
            (true, "exit 3", None),
        ] {
            let resp = crate::functions::exec_bg::spawn_host_job(
                None,
                None,
                Arc::new(open_cfg()),
                ["sh", "-c", script].map(str::to_string).to_vec(),
                ExecOverrides::default(),
            )
            .await
            .expect("spawn host bg job");
            let req = KillRequest {
                job_id: resp.job_id.clone(),
            };
            if script == "exit 3" {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            }
            match person {
                true => handle_person(req).await.unwrap(),
                false => handle(req).await.unwrap(),
            };
            let job = jobs::get(&resp.job_id).await.expect("job exists");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !job.lock().await.finalized {
                assert!(std::time::Instant::now() < deadline, "{script} never ends");
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            assert_eq!(job.lock().await.record.stopped_by, expected, "{script}");
            jobs::JOBS.map.lock().await.remove(&resp.job_id);
        }
    }

    /// MOT-5407: a session sweep kills only the jobs that session owns.
    #[cfg(unix)]
    #[tokio::test]
    async fn session_sweep_kills_only_the_owned_jobs() {
        use crate::jobs::{GAUGE_TEST_GUARD, HOST_SWEEP_TEST_GUARD};
        use std::time::{Duration, Instant};

        let _gauge_gate = GAUGE_TEST_GUARD.lock().await;
        let _guard = HOST_SWEEP_TEST_GUARD.lock().await;

        let mut cfg = open_cfg();
        cfg.max_timeout_ms = 60_000;
        cfg.max_concurrent_jobs = 64;
        let cfg = Arc::new(cfg);
        let spawn = |owner: &str| {
            crate::functions::exec_bg::spawn_host_job(
                Some(owner.to_string()),
                None,
                cfg.clone(),
                vec!["sleep".to_string(), "30".to_string()],
                ExecOverrides::default(),
            )
        };
        let stopped = spawn("session-a").await.expect("spawn a").job_id;
        let other = spawn("session-b").await.expect("spawn b").job_id;
        let pid = |id: String| async move {
            jobs::get(&id).await.unwrap().lock().await.host_pid.unwrap()
        };
        let (stopped_pid, other_pid) = (pid(stopped.clone()).await, pid(other.clone()).await);

        let resp = handle_session(KillSessionJobsRequest {
            session_ids: vec!["session-a".into()],
        })
        .await;
        assert_eq!(resp.killed, vec![stopped.clone()]);

        let start = Instant::now();
        while pid_alive(stopped_pid) {
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "the stopped session's job must die within 3s"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(pid_alive(other_pid), "another session's job must survive");

        handle(KillRequest {
            job_id: other.clone(),
        })
        .await
        .unwrap();
        let mut map = jobs::JOBS.map.lock().await;
        map.remove(&stopped);
        map.remove(&other);
    }

    /// Coverage for branch 1: a Running host job whose `Child` is still in the
    /// handle (drain task has not yet taken it) is terminated via `start_kill`.
    #[cfg(unix)]
    #[tokio::test]
    async fn killing_host_job_with_in_handle_child_uses_start_kill() {
        let cfg = open_cfg();
        let argv = vec!["sleep".to_string(), "30".to_string()];
        let mut command =
            build_command(&argv, &cfg, &ExecOverrides::default()).expect("build_command");
        let mut child = command.spawn().expect("spawn sleep");
        let pid = child.id().expect("child has pid");

        let _ = child.stdout.take();
        let _ = child.stderr.take();

        assert!(pid_alive(pid), "child should be alive before kill");

        let id = format!("job-{}", uuid::Uuid::new_v4());
        let record = JobRecord {
            id: id.clone(),
            argv,
            started_at_ms: jobs::now_ms(),
            finished_at_ms: None,
            status: JobStatus::Running,
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
            stopped_by: None,
        };
        jobs::JOBS.map.lock().await.insert(
            id.clone(),
            Arc::new(Mutex::new(JobHandle {
                record,
                finalized: false,
                child: Some(child),
                host_pid: Some(pid),
                owner_session_id: None,
                started_for: None,
            })),
        );

        let resp = handle(KillRequest { job_id: id.clone() }).await.unwrap();
        assert!(resp.killed, "running host job must report killed");
        assert_eq!(resp.status, JobStatus::Killed);
        assert!(resp.reason.is_none(), "host kill has no caveat reason");

        // Reap the killed child so the kernel releases the zombie, then prove the
        // pid is gone.
        if let Some(h) = jobs::get(&id).await {
            let mut g = h.lock().await;
            if let Some(child) = g.child.as_mut() {
                let _ = child.wait().await;
            }
        }
        assert!(!pid_alive(pid), "child (pid {pid}) must be dead after kill");

        jobs::JOBS.map.lock().await.remove(&id);
    }
}
