//! `github::run::*` and `github::workflow::*` — GitHub Actions wrappers
//! (`gh run …`, `gh workflow …`).

use std::collections::BTreeMap;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::Deserialize;

use super::{argv, push_bool, push_opt};
use crate::reads::gh::failure;
use crate::repo::{Repo, Word};

pub const RUN_LIST_ID: &str = "github::run::list";
pub const RUN_LIST_DESC: &str = "List recent GitHub Actions runs (CI builds) in a repository. Filter by workflow, branch, or status.";
pub const RUN_JSON: &str = "databaseId,number,displayTitle,name,workflowName,headBranch,headSha,event,status,conclusion,attempt,createdAt,startedAt,updatedAt,url";

pub const RUN_VIEW_ID: &str = "github::run::view";
pub const RUN_VIEW_DESC: &str = "View one workflow run with its jobs and their steps.";

pub const RUN_RERUN_ID: &str = "github::run::rerun";
pub const RUN_RERUN_DESC: &str = "Rerun a workflow run. failed reruns only the failed jobs, job_id only that one and the jobs that need it.";

pub const RUN_CANCEL_ID: &str = "github::run::cancel";
pub const RUN_CANCEL_DESC: &str = "Cancel a workflow run that is still in progress.";

pub const WORKFLOW_LIST_ID: &str = "github::workflow::list";
pub const WORKFLOW_LIST_DESC: &str = "List the workflow definitions (.github/workflows files) in a repository. all includes disabled workflows.";
pub const WORKFLOW_JSON: &str = "id,name,path,state";

pub const WORKFLOW_RUN_ID: &str = "github::workflow::run";
pub const WORKFLOW_RUN_DESC: &str = "Trigger a workflow run (workflow_dispatch) on a branch or tag. inputs become -f key=value pairs.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RunListRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Filter by workflow (file name, e.g. "ci.yml").
    pub workflow: Option<String>,
    /// Filter by branch.
    pub branch: Option<String>,
    /// Filter by status (e.g. completed, in_progress, queued, failure, success).
    pub status: Option<String>,
    /// Maximum number of results (gh default: 20).
    pub limit: Option<u32>,
}

pub fn run_list_args(r: &RunListRequest) -> Vec<String> {
    let mut a = argv(["run", "list", "-R", r.repo.as_str(), "--json", RUN_JSON]);
    push_opt(&mut a, "--workflow", r.workflow.as_deref());
    push_opt(&mut a, "--branch", r.branch.as_deref());
    push_opt(&mut a, "--status", r.status.as_deref());
    push_opt(&mut a, "--limit", r.limit);
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RunViewRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Workflow run id (databaseId from github::run::list).
    pub run_id: u64,
}

pub fn run_view_args(r: &RunViewRequest) -> Vec<String> {
    let mut a = argv([
        "run",
        "view",
        r.run_id.to_string().as_str(),
        "-R",
        r.repo.as_str(),
        "--json",
    ]);
    a.push(format!("{RUN_JSON},jobs"));
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RunRerunRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Workflow run id. Not with `job_id`.
    pub run_id: Option<u64>,
    /// Rerun only the failed jobs. Not with `job_id`.
    pub failed: Option<bool>,
    /// Rerun one job, and the jobs that need it: the `databaseId` that
    /// github::run::view gives it, which is also the number of its check.
    pub job_id: Option<u64>,
}

pub fn run_rerun_args(r: &RunRerunRequest) -> Vec<String> {
    let mut a = argv(["run", "rerun"]);
    a.extend(r.run_id.map(|id| id.to_string()));
    push_opt(&mut a, "--job", r.job_id);
    push_opt(&mut a, "-R", Some(r.repo.as_str()));
    push_bool(&mut a, "--failed", r.failed);
    a
}

/// What of Actions a call is about, by its number.
pub(crate) enum Asked {
    Run(u64),
    Job(u64),
}

/// The one of the two that was given. A job says itself of which run it is, and gh
/// passes over a run beside it without a word.
pub(crate) fn run_or_job(run_id: Option<u64>, job_id: Option<u64>) -> Result<Asked, Error> {
    let why = match (run_id, job_id) {
        (Some(run), None) => return Ok(Asked::Run(run)),
        (None, Some(job)) => return Ok(Asked::Job(job)),
        (Some(_), Some(_)) => "give `run_id` or `job_id`, not both: a job is of one run",
        (None, None) => "give `run_id`, or `job_id` for one job",
    };
    Err(failure("invalid_request", why))
}

/// Refuses what gh would do in part.
pub(crate) fn may_rerun(r: &RunRerunRequest) -> Result<(), Error> {
    let asked = run_or_job(r.run_id, r.job_id)?;
    if matches!(asked, Asked::Job(_)) && r.failed == Some(true) {
        let why = "`failed` is for a whole run, and `job_id` names one job";
        return Err(failure("invalid_request", why));
    }
    Ok(())
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RunCancelRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Workflow run id.
    pub run_id: u64,
}

pub fn run_cancel_args(r: &RunCancelRequest) -> Vec<String> {
    argv([
        "run",
        "cancel",
        r.run_id.to_string().as_str(),
        "-R",
        r.repo.as_str(),
    ])
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WorkflowListRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Include disabled workflows.
    pub all: Option<bool>,
}

pub fn workflow_list_args(r: &WorkflowListRequest) -> Vec<String> {
    let mut a = argv([
        "workflow",
        "list",
        "-R",
        r.repo.as_str(),
        "--json",
        WORKFLOW_JSON,
    ]);
    push_bool(&mut a, "--all", r.all);
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WorkflowRunRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Workflow file name (e.g. "release.yml") or numeric id.
    pub workflow: Word,
    /// Branch or tag to run on (gh default: the repo default branch).
    #[serde(rename = "ref")]
    pub r#ref: Option<String>,
    /// workflow_dispatch inputs, each passed as `-f key=value`.
    pub inputs: Option<BTreeMap<String, String>>,
}

pub fn workflow_run_args(r: &WorkflowRunRequest) -> Vec<String> {
    let mut a = argv([
        "workflow",
        "run",
        r.workflow.as_str(),
        "-R",
        r.repo.as_str(),
    ]);
    push_opt(&mut a, "--ref", r.r#ref.as_deref());
    if let Some(inputs) = &r.inputs {
        for (k, v) in inputs {
            a.push("-f".to_string());
            a.push(format!("{k}={v}"));
        }
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn run_view_requests_jobs_too() {
        let r: RunViewRequest =
            serde_json::from_value(json!({ "repo": "o/r", "run_id": 42 })).unwrap();
        let a = run_view_args(&r);
        assert_eq!(a[..6], ["run", "view", "42", "-R", "o/r", "--json"]);
        assert!(a[6].ends_with(",jobs"));
    }

    // Prevents: a job run again with all of its run, or a run that is passed over.
    #[test]
    fn a_rerun_names_a_run_or_one_job() {
        let read = |mut r: serde_json::Value| -> RunRerunRequest {
            r["repo"] = json!("o/r");
            serde_json::from_value(r).unwrap()
        };
        for (r, line) in [
            (json!({ "run_id": 9 }), "run rerun 9 -R o/r"),
            (
                json!({ "run_id": 9, "failed": true }),
                "run rerun 9 -R o/r --failed",
            ),
            (json!({ "job_id": 71 }), "run rerun --job 71 -R o/r"),
        ] {
            let r = read(r);
            assert!(may_rerun(&r).is_ok(), "{line}");
            assert_eq!(run_rerun_args(&r).join(" "), line);
        }
        for r in [
            json!({}),
            json!({ "run_id": 9, "job_id": 71 }),
            json!({ "job_id": 71, "failed": true }),
        ] {
            assert!(may_rerun(&read(r.clone())).is_err(), "{r}");
        }
        // No name, and nothing that gh could take for a flag.
        for job in [json!("e2e phone"), json!("--failed"), json!(-7)] {
            let r = json!({ "repo": "o/r", "job_id": job });
            assert!(serde_json::from_value::<RunRerunRequest>(r).is_err());
        }
    }

    #[test]
    fn workflow_run_maps_ref_and_sorted_inputs() {
        let r: WorkflowRunRequest = serde_json::from_value(json!({
            "repo": "o/r", "workflow": "release.yml", "ref": "main",
            "inputs": { "worker": "github", "bump": "minor" }
        }))
        .unwrap();
        assert_eq!(
            workflow_run_args(&r),
            vec![
                "workflow",
                "run",
                "release.yml",
                "-R",
                "o/r",
                "--ref",
                "main",
                "-f",
                "bump=minor",
                "-f",
                "worker=github",
            ]
        );
    }
}
