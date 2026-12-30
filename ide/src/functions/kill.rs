use crate::exec::error::ExecError;
use crate::functions::types::{
    KillRequest, KillResponse, KillSessionJobsRequest, KillSessionJobsResponse,
};
use crate::jobs::{self, JobStatus, StoppedBy};

/// `shell::kill`: the agent's.
pub async fn handle(req: KillRequest) -> Result<KillResponse, ExecError> {
    kill(req, StoppedBy::Agent).await
}

async fn kill(req: KillRequest, by: StoppedBy) -> Result<KillResponse, ExecError> {
    let job_id = req.job_id.clone();
    let response = end(req, by).await?;
    if response.killed {
        crate::activities::changed(&job_id).await;
    }
    Ok(response)
}

async fn end(req: KillRequest, by: StoppedBy) -> Result<KillResponse, ExecError> {
    // Return the TYPED ExecError (not its JSON string): main.rs's
    // `.map_err(Error::from)` lifts it to `Error::Remote`, so the S-code
    // lands as the top-level wire `code` and an agent's single shell:: error
    // handler works here too. job-not-found maps to S211; operational kill
    // failures below use S216 (the exec/fs "other io" code).
    let handle = jobs::get(&req.job_id)
        .await
        .ok_or_else(|| crate::functions::status::no_such_job(&req.job_id))?;

    let mut h = handle.lock().await;
    if !h.runs() && h.record.status != JobStatus::Pending {
        return Ok(KillResponse {
            job_id: req.job_id,
            killed: false,
            status: h.record.status.clone(),
            reason: Some("not running".into()),
        });
    }

    // Branch 0: queued for admission, no process yet. It never starts: it is
    // over, and the lease is given back by the activity publication.
    if h.record.status == JobStatus::Pending {
        h.activity.launch = None;
        h.record.status = JobStatus::Killed;
        h.record.stopped_by = Some(by);
        h.record.finished_at_ms = Some(jobs::now_ms());
        // Nothing ever ran: there is nothing for the person's Chat to show.
        h.background = None;
        h.finalized = true;
        let finished = h.record.clone();
        drop(h);
        crate::job_events::fire(&finished).await;
        return Ok(KillResponse {
            job_id: req.job_id,
            killed: true,
            status: JobStatus::Killed,
            reason: None,
        });
    }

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
        h.killed(Some(by));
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
    if let Some(pid) = h.host_pid {
        let notify = jobs::kill_signal_for(&req.job_id);
        // The command ended, and what still holds its output left its group:
        // nothing here can be killed, and the job ends now.
        if !crate::exec::host::group_runs(pid).await {
            let status = h.record.status.clone();
            drop(h);
            if let Some(n) = notify {
                n.notify_one();
            }
            return Ok(KillResponse {
                job_id: req.job_id,
                killed: false,
                status,
                reason: Some("its command has already ended; the job ends now".into()),
            });
        }
        h.killed(Some(by));
        let status = h.record.status.clone();
        let left = status != JobStatus::Killed;
        // Release the handle lock BEFORE notifying so the woken drain task can
        // acquire it immediately to perform the group-kill and finalize.
        drop(h);
        if let Some(n) = notify {
            n.notify_one();
        }
        return Ok(KillResponse {
            job_id: req.job_id,
            killed: true,
            status,
            reason: left
                .then(|| "its command had already ended; what it left running is killed".into()),
        });
    }

    // Branch 3: true sandbox-backed job (host_pid None) — no host child process at
    // all. The in-VM process is reachable only through `sandbox::exec`, which has
    // no cancel hook. Mark the record Killed so shell::status / shell::list reflect
    // the cancellation; the late call response captures stdout/stderr but won't
    // overwrite this status (see the `already_killed` guard in
    // functions::exec_bg::spawn_sandbox_job).
    h.killed(Some(by));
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
/// sessions own, through the same per-job paths as `shell::kill`. The harness
/// calls it when the person stops a conversation, so the stop is theirs.
pub async fn handle_session(req: KillSessionJobsRequest) -> KillSessionJobsResponse {
    let mut killed = Vec::new();
    for job_id in jobs::running_owned_by(&req.session_ids).await {
        if req.except_job_ids.contains(&job_id) {
            continue;
        }
        // A job that finished or was pruned since the scan has nothing to kill.
        if let Ok(resp) = kill(KillRequest { job_id }, StoppedBy::User).await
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
                background: None,
                activity: Default::default(),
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
                Some(crate::background::Owner {
                    session_id: owner.to_string(),
                    ..Default::default()
                }),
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
            except_job_ids: vec![],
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

    /// `except_job_ids`: a job named there is not killed with its session, and
    /// a job queued for admission is (it must never start after the stop).
    #[cfg(unix)]
    #[tokio::test]
    async fn session_sweep_spares_the_excepted_jobs_and_drops_queued_ones() {
        use crate::jobs::{GAUGE_TEST_GUARD, HOST_SWEEP_TEST_GUARD};

        let _gauge_gate = GAUGE_TEST_GUARD.lock().await;
        let _guard = HOST_SWEEP_TEST_GUARD.lock().await;

        let mut cfg = open_cfg();
        cfg.max_timeout_ms = 60_000;
        cfg.max_concurrent_jobs = 64;
        let cfg = Arc::new(cfg);
        let owner = format!("session-{}", uuid::Uuid::new_v4());
        let owned = || crate::background::Owner {
            session_id: owner.clone(),
            function_call_id: None,
            description: None,
            vouched: true,
        };
        let spawn = || {
            crate::functions::exec_bg::spawn_host_job(
                Some(owned()),
                None,
                cfg.clone(),
                vec!["sleep".to_string(), "30".to_string()],
                ExecOverrides::default(),
            )
        };
        let kept = spawn().await.expect("spawn kept").job_id;
        let doomed = spawn().await.expect("spawn doomed").job_id;
        let queued = format!("job-{}", uuid::Uuid::new_v4());
        jobs::insert_pending(JobHandle {
            record: JobRecord {
                id: queued.clone(),
                argv: vec!["sleep".into(), "30".into()],
                started_at_ms: jobs::now_ms(),
                finished_at_ms: None,
                status: JobStatus::Pending,
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                stdout_truncated: false,
                stderr_truncated: false,
                stopped_by: None,
            },
            finalized: false,
            child: None,
            host_pid: None,
            background: Some(crate::background::Background::new(
                owned(),
                &queued,
                true,
                jobs::now_ms(),
                &[],
            )),
            activity: Default::default(),
        })
        .await
        .unwrap();

        let resp = handle_session(KillSessionJobsRequest {
            session_ids: vec![owner.clone()],
            except_job_ids: vec![kept.clone()],
        })
        .await;
        let mut killed = resp.killed.clone();
        killed.sort();
        let mut expected = vec![doomed.clone(), queued.clone()];
        expected.sort();
        assert_eq!(killed, expected);
        let queued_status = jobs::get(&queued)
            .await
            .unwrap()
            .lock()
            .await
            .record
            .status
            .clone();
        assert_eq!(queued_status, JobStatus::Killed);
        let kept_status = jobs::get(&kept)
            .await
            .unwrap()
            .lock()
            .await
            .record
            .status
            .clone();
        assert_eq!(kept_status, JobStatus::Running);

        handle(KillRequest {
            job_id: kept.clone(),
        })
        .await
        .unwrap();
        let mut map = jobs::JOBS.map.lock().await;
        for id in [kept, doomed, queued] {
            map.remove(&id);
        }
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
                background: None,
                activity: Default::default(),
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
