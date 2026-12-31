use crate::exec::error::ExecError;
use crate::functions::types::{StatusRequest, StatusResponse};
use crate::jobs;

pub async fn handle(req: StatusRequest) -> Result<StatusResponse, ExecError> {
    // Return the TYPED ExecError (not its JSON string): main.rs's
    // `.map_err(Error::from)` lifts it to `Error::Remote`, so the S-code
    // (S211 for job-not-found) lands as the top-level wire `code` — an agent
    // runs one error handler across every shell:: call instead of branching on
    // a plain-string contract for status/kill alone.
    let handle = jobs::get(&req.job_id)
        .await
        .ok_or_else(|| no_such_job(&req.job_id))?;
    let h = handle.lock().await;
    Ok(StatusResponse {
        note: h.record.note(),
        job: h.record.clone(),
    })
}

/// S211 for an unknown job id, shared with `shell::kill`. It names both ways a
/// record goes away, and never claims the job was killed: a worker that dies
/// without its clean stop leaves its jobs running.
pub(crate) fn no_such_job(job_id: &str) -> ExecError {
    ExecError::new(
        "S211",
        format!(
            "no such job: {job_id} (job records live in this worker's memory: a record is \
             forgotten job_retention_secs after its job ends, 1 h by default, and \
             when the worker restarts only those of host jobs that a chat's agent had running are kept)"
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::types::StatusRequest;

    #[tokio::test]
    async fn status_of_missing_job_returns_typed_s211() {
        let err = handle(StatusRequest {
            job_id: "job-does-not-exist".into(),
        })
        .await
        .expect_err("missing job must error");
        // Assert the TYPED ExecError carries the S-code (so `From<ExecError>`
        // can lift it to the wire `code`), not a stringified-JSON payload.
        assert_eq!(err.code, "S211");
        assert!(err.message.starts_with("no such job: job-does-not-exist ("));
        assert!(err.message.contains("job_retention_secs"));
        assert!(err.message.contains("when the worker restarts"));
        assert!(!err.message.contains("kill"), "{}", err.message);
    }

    /// Pin the wire contract: the handler's `Err` lifts to
    /// `Error::Remote { code: "S211", .. }`, which the engine SDK maps to
    /// the wire `code` verbatim — NOT the `invocation_failed`/Handler collapse.
    #[tokio::test]
    async fn status_missing_job_lifts_to_remote_s211() {
        let err = handle(StatusRequest {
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
